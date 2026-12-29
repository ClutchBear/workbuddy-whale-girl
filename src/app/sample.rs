#![allow(unused_imports)]

use super::*;

/* ============================ WorkBuddy 采样 ============================ */

/// 数据库里一条 status='working' 的会话（判活前）
#[derive(Clone, Default)]
pub(crate) struct WorkingSess {
    pub(crate) id: String,
    pub(crate) updated_at: i64,
}

#[derive(Clone, Default)]
pub(crate) struct Status {
    /// 数据库里 status='working' 的总数（不含每日任务；含已悬挂的幽灵行）
    pub(crate) working: i32,
    /// 活跃 working 数（DB 心跳新鲜 或 Hook 心跳新鲜；由 refresh_active 在 tick 里算）
    pub(crate) working_active: i32,
    /// DB 里的 working 会话明细（判活输入）
    pub(crate) working_sessions: Vec<WorkingSess>,
    pub(crate) total: i32,
    pub(crate) title: String,
    pub(crate) db_ok: bool,
    pub(crate) sampled_at: i64,
    pub(crate) latest: i64,
    pub(crate) stale: bool,
}

/// 判活：一条 working 会话算不算「还在干活」。
/// 长任务跑超过 10 分钟时 WorkBuddy 常常不刷新 sessions.updated_at（实测本会话
/// 04:30:55 开场后工具调用不断、updated_at 一直冻在 04:30:55），只靠它会把真在跑
/// 的任务误判成悬挂 ⇒ 一个任务完成、另一个长任务还在跑时，宠物直接切 afk 睡觉。
/// 所以再加一路：该会话 2 分钟内有过 Hook 心跳（PreToolUse / activity 事件）。
/// 崩溃残留的幽灵行两路都没有（updated_at 很旧、也从不发心跳）⇒ 仍被正确排除。
pub(crate) fn refresh_active(app: &mut App, now: i64) {
    let mut active = 0;
    for ws in &app.status.working_sessions {
        let fresh_db = ws.updated_at > 0 && now - ws.updated_at <= STALE_MS;
        let fresh_hook = !ws.id.is_empty()
            && app
                .evt_sess_active
                .iter()
                .any(|(s, t)| ws.id.starts_with(s.as_str()) && now - *t <= HOOK_ALIVE_MS);
        if fresh_db || fresh_hook {
            active += 1;
        }
    }
    app.status.working_active = active;
}

pub(crate) fn db_path() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("WORKBUDDY_DB") {
        return std::path::PathBuf::from(p);
    }
    let base = std::env::var("USERPROFILE").unwrap_or_default();
    std::path::PathBuf::from(base).join(".workbuddy").join("workbuddy.db")
}

/// 只读打开 DB：WAL 模式下先试 mode=ro，失败再退到 immutable（尽量不干扰宿主进程）
pub(crate) fn open_db_ro() -> Option<rusqlite::Connection> {
    let p = db_path();
    let s = p.to_string_lossy().replace('\\', "/");
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI;
    rusqlite::Connection::open_with_flags(format!("file:{}?mode=ro", s), flags)
        .or_else(|_| rusqlite::Connection::open_with_flags(format!("file:{}?immutable=1", s), flags))
        .ok()
}

/// 按会话 ID 前缀（事件里只带前 16 位）反查数据库里的完整 36 位 ID；
/// 用于点通知时定位要切回的任务标签（`workbuddy://chat/<完整 ID>`）。
pub(crate) fn resolve_session_id(prefix: &str) -> Option<String> {
    if prefix.is_empty() {
        return None;
    }
    let con = open_db_ro()?;
    let mut q = con
        .prepare("SELECT id FROM sessions WHERE substr(id,1,length(?1)) = ?1 LIMIT 1")
        .ok()?;
    let mut rows = q.query([prefix]).ok()?;
    let row = rows.next().ok()??;
    row.get::<_, String>(0).ok()
}

pub(crate) fn sample() -> Status {
    let now = now_ms();
    let mut st = Status { sampled_at: now, db_ok: false, ..Default::default() };
    // 只读打开；WAL 模式下再退到 immutable，尽量不干扰宿主进程
    let Some(con) = open_db_ro() else {
        return st;
    };
    st.db_ok = true;
    // working 会话明细（updated_at 倒序）：计数 / 标题 / 判活输入一次查完
    if let Ok(mut q) = con.prepare(
        "SELECT id, COALESCE(title,''), COALESCE(cwd,''), COALESCE(is_background_automation,0), updated_at \
         FROM sessions WHERE deleted_at IS NULL AND status='working' ORDER BY updated_at DESC",
    ) {
        if let Ok(mut rows) = q.query([]) {
            while let Ok(Some(r)) = rows.next() {
                let id: String = r.get::<_, String>(0).unwrap_or_default();
                let t: String = r.get::<_, String>(1).unwrap_or_default();
                let c: String = r.get::<_, String>(2).unwrap_or_default();
                let bg: i64 = r.get::<_, i64>(3).unwrap_or(0);
                let up: i64 = r.get::<_, i64>(4).unwrap_or(0);
                let leaf = c.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("");
                // 每日任务（后台自动化 / cwd 末级「每日任务」）对宠物完全不可见：
                // 不进 working_sessions、不计数、不当标题，状态机永远看不到它
                if bg != 0 || leaf == "每日任务" {
                    continue;
                }
                st.working += 1;
                if up > st.latest {
                    st.latest = up;
                }
                // 活跃会话标题：取 updated_at 最新的一条，缺标题回落 cwd 末级
                if st.title.is_empty() {
                    if !t.trim().is_empty() {
                        st.title = t.trim().to_string();
                    } else if !c.is_empty() {
                        st.title = leaf.to_string();
                    }
                }
                st.working_sessions.push(WorkingSess { id, updated_at: up });
            }
        }
    }
    if let Ok(mut q) = con.prepare("SELECT COUNT(*) FROM sessions WHERE deleted_at IS NULL") {
        if let Ok(mut rows) = q.query([]) {
            if let Ok(Some(r)) = rows.next() {
                st.total = r.get::<_, i32>(0).unwrap_or(0);
            }
        }
    }
    st.stale = st.working > 0 && st.latest > 0 && (now - st.latest) > STALE_MS;
    st
}
