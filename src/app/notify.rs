//! 通知事件：轮询 `%LOCALAPPDATA%\wb-pet\events` 并弹出气泡 / 托盘提示。
//!
//! 协议见《workbuddy-whale-girl-Agent通知能力-设计清单 By WorkBuddy》§5 / §6：
//! - bridge 写 `<unix_ms>_<seq>_<pid>.json`（tmp + rename），这里每 250ms 扫一次；
//! - 消费后移入 `processed/`（保留最近 50 条）；
//! - 节流：全局 2 秒下限；完成/中断 10 秒冷却；同会话 30 秒合并；
//!   审批/失败不受完成冷却限制；
//! - 心跳与看门狗（§6.4）：`kind=activity` 只记时刻不弹气泡；仍在 working
//!   且距上次心跳超过阈值（默认 5 分钟）⇒ 弹一次「好像卡住了」，每轮最多一次；
//! - 托盘通知标题「鲸鱼娘 · <line>」，正文为会话标题（DB sessions.title，按
//!   session_id 前缀查）；每日任务会话（后台自动化 / cwd 末级为「每日任务」）不通知；
//! - 只读事件文件里的枚举与 ID，不碰任何正文（隐私红线）。

#![allow(unused_imports)]

use super::*;

pub(crate) fn events_dir() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("WORKBUDDY_PET_EVENTS") {
        if !p.is_empty() {
            return std::path::PathBuf::from(p);
        }
    }
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    std::path::PathBuf::from(local).join("wb-pet").join("events")
}

fn notify_on() -> bool {
    std::env::var("WORKBUDDY_PET_NOTIFY").map(|v| v != "0").unwrap_or(true)
}

fn toast_on() -> bool {
    std::env::var("WORKBUDDY_PET_TOAST").map(|v| v != "0").unwrap_or(true)
}

/// 弹通知的统一入口。WinRust 在跑时，它拦截 `Shell_NotifyIcon` 气泡画成自己的卡片，
/// 但点击卡片不回传 `NIN_BALLOONUSERCLICK` ⇒ 改发 WinRT 系统通知（WinRust 当 App 卡片展示，
/// 点击后按 AUMID 匹配置前桌宠窗口，由 `wndproc` 的 `WM_ACTIVATE` 触发切回 WorkBuddy；
/// 见 `platform/toast.rs`）。原生任务栏仍走托盘气泡。
fn send_notify_toast(
    app: &mut App,
    pose: &str,
    tray_tip: &str,
    title: &str,
    body: &str,
    flags: u32,
    now: i64,
) {
    if winrust_active() {
        update_tray(app.hwnd, pose, tray_tip);
        if show_toast(title, body) {
            app.winrust_toast_at = now;
            app.notify_switch_at = 0;
            logf(&format!(
                "notify: WinRust 环境改发系统通知 title={} body={}",
                title, body
            ));
            return;
        }
        logf("notify: 系统通知发送失败，回退托盘气泡");
    }
    toast_tray(app.hwnd, pose, tray_tip, title, body, flags);
}

/// 每 250ms 扫一次事件目录；有新文件就处理并归档。
pub(crate) fn poll_events(app: &mut App, now: i64) {
    if now - app.evt_last_scan < 250 {
        return;
    }
    app.evt_last_scan = now;
    let dir = events_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut files: Vec<std::path::PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().map(|x| x == "json").unwrap_or(false))
        .collect();
    if files.is_empty() {
        return;
    }
    files.sort();
    for f in files {
        let name = match f.file_name() {
            Some(n) => n.to_string_lossy().to_string(),
            None => continue,
        };
        if app.evt_seen.iter().any(|s| s == &name) {
            continue;
        }
        if let Ok(txt) = std::fs::read_to_string(&f) {
            handle_event(app, &txt, now);
        }
        // 归档：processed/ 保留最近 50 条
        let pdir = dir.join("processed");
        let _ = std::fs::create_dir_all(&pdir);
        if std::fs::rename(&f, pdir.join(&name)).is_err() {
            let _ = std::fs::remove_file(&f);
        }
        app.evt_seen.push(name);
        if app.evt_seen.len() > 64 {
            app.evt_seen.remove(0);
        }
    }
    trim_processed(&dir);
}

fn trim_processed(dir: &std::path::Path) {
    let pdir = dir.join("processed");
    let Ok(rd) = std::fs::read_dir(&pdir) else {
        return;
    };
    let mut names: Vec<std::path::PathBuf> = rd.flatten().map(|e| e.path()).collect();
    if names.len() <= 50 {
        return;
    }
    names.sort();
    let n = names.len() - 50;
    for p in names.into_iter().take(n) {
        let _ = std::fs::remove_file(p);
    }
}

/// 按 session_id 前缀查 DB：返回（会话标题, 是否每日任务会话）。
/// 每日任务 = 后台自动化会话（is_background_automation=1）或 cwd 末级目录为「每日任务」，
/// 这类会话完成/失败都不打扰。
fn lookup_session(session: &str, cwd_name: &str) -> (Option<String>, bool) {
    let mut title = None;
    let mut daily = cwd_name == "每日任务";
    if session.is_empty() {
        return (title, daily);
    }
    let Some(con) = open_db_ro() else {
        return (title, daily);
    };
    if let Ok(mut q) = con.prepare(
        "SELECT COALESCE(NULLIF(custom_title,''), NULLIF(title,''), ''), COALESCE(cwd,''), \
         COALESCE(is_background_automation,0) FROM sessions \
         WHERE substr(id,1,length(?1)) = ?1 LIMIT 1",
    ) {
        if let Ok(mut rows) = q.query([session]) {
            if let Ok(Some(r)) = rows.next() {
                let t: String = r.get(0).unwrap_or_default();
                let cwd: String = r.get(1).unwrap_or_default();
                let bg: i64 = r.get(2).unwrap_or(0);
                let t = t.trim();
                if !t.is_empty() {
                    title = Some(t.to_string());
                }
                let leaf = cwd.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("");
                if bg != 0 || leaf == "每日任务" {
                    daily = true;
                }
            }
        }
    }
    (title, daily)
}

/// 记下最近一次托盘通知对应的完整会话 ID（事件里只带 16 位前缀，按库补全）。
/// 点通知时 `wndproc` 用它切回对应任务标签；会话为空/查不到时清掉（只置前窗口）。
fn remember_click_target(app: &mut App, session_prefix: &str) {
    if session_prefix.is_empty() {
        app.notify_click_sid.clear();
        return;
    }
    match resolve_session_id(session_prefix) {
        Some(full) => app.notify_click_sid = full,
        None => app.notify_click_sid.clear(),
    }
}

/// 单条事件 → 姿势 / 气泡 / 托盘。
fn handle_event(app: &mut App, txt: &str, now: i64) {
    let v: serde_json::Value = match serde_json::from_str(txt) {
        Ok(v) => v,
        Err(_) => {
            logf("events: 坏 JSON，已跳过");
            return;
        }
    };
    let kind = v.get("kind").and_then(|k| k.as_str()).unwrap_or("");
    let session = v.get("session_id").and_then(|s| s.as_str()).unwrap_or("").to_string();
    let cwd = v.get("cwd_name").and_then(|s| s.as_str()).unwrap_or("");
    let ts = v.get("ts").and_then(|x| x.as_i64()).unwrap_or(0);
    let age_ms = if ts > 0 { now - ts } else { -1 };
    logf(&format!(
        "events: kind={} session={} cwd={} age_ms={}",
        kind, session, cwd, age_ms
    ));

    // 心跳事件（PreToolUse）：只记时刻，不弹气泡、不占节流额度
    if kind == "activity" {
        app.evt_activity_at = now;
        // 判活：按会话记最近一次心跳（DB updated_at 在长任务里不一定刷新）
        if !session.is_empty() {
            let sid: String = session.chars().take(16).collect();
            if let Some(e) = app.evt_sess_active.iter_mut().find(|(s, _)| *s == sid) {
                e.1 = now;
            } else {
                app.evt_sess_active.push((sid, now));
                if app.evt_sess_active.len() > 16 {
                    app.evt_sess_active.remove(0);
                }
            }
        }
        // 等待确认的会话恢复工具调用 = 已放行/已拒绝，待审批状态结束
        if sess_match(&app.evt_perm_sess, &session) {
            clear_perm_wait(app, now, "同会话恢复活动");
        }
        return;
    }

    let (pose, line, tray_title, flags): (&str, &str, &str, u32) = match kind {
        "awaiting_approval" => (
            "waiting",
            "需要你确认一下 ⚠️",
            "鲸鱼娘 · 等待确认",
            NIIF_WARNING.0,
        ),
        "failed" => ("failure", "哎呀，任务失败了 ❌", "鲸鱼娘 · 任务失败", NIIF_ERROR.0),
        "interrupted" => ("meme-shock", "任务中断了…", "鲸鱼娘 · 任务中断", NIIF_INFO.0),
        "completed" => ("success", "任务完成啦 ✅", "鲸鱼娘 · 任务完成", NIIF_INFO.0),
        _ => return, // 未知 kind：忽略
    };
    // 明确事件 = 心跳链中断：清零计时；终态事件（完成/失败/中断）= 本轮结束，
    // 允许下一轮再次提示（待确认只是暂停，不重置「每轮最多一次」）
    app.evt_activity_at = 0;
    if matches!(kind, "completed" | "failed" | "interrupted") {
        app.evt_stall_warned = false;
        // 终态事件：该会话本轮结束，立刻退出「心跳判活」（其余会话不受影响）
        if !session.is_empty() {
            let sid: String = session.chars().take(16).collect();
            app.evt_sess_active.retain(|(s, _)| {
                !sid.starts_with(s.as_str()) && !s.starts_with(sid.as_str())
            });
        }
        // 等待确认的会话直接结束（被取消/终止）⇒ 待审批状态结束
        if app.evt_perm_sess.is_empty() || sess_match(&app.evt_perm_sess, &session) {
            clear_perm_wait(app, now, "会话已结束");
        }
    }
    // 每日任务（后台自动化会话）不打扰：不弹气泡、不发系统通知
    let (sess_title, is_daily) = lookup_session(&session, cwd);
    if is_daily {
        logf(&format!("events: kind={} 每日任务会话，跳过通知", kind));
        return;
    }
    if !notify_on() {
        return;
    }

    // 节流（设计清单 §6.2）；测试通知（test=true）不受节流，也不占节流额度
    let is_test = v.get("test").and_then(|x| x.as_bool()).unwrap_or(false);
    if !is_test {
        let urgent = matches!(kind, "awaiting_approval" | "failed");
        if now - app.evt_last_fire < 2_000 {
            return;
        }
        if !urgent && now - app.evt_last_fire < 10_000 {
            return;
        }
        if matches!(kind, "completed" | "interrupted") {
            if let Some((_, t)) = app.evt_session_at.iter().find(|(s, _)| s == &session) {
                if now - *t < 30_000 {
                    return;
                }
            }
        }
        app.evt_last_fire = now;
        if let Some(e) = app.evt_session_at.iter_mut().find(|(s, _)| s == &session) {
            e.1 = now;
        } else {
            app.evt_session_at.push((session.clone(), now));
            if app.evt_session_at.len() > 16 {
                app.evt_session_at.remove(0);
            }
        }
    }

    // 表现：气泡 + 临时情绪立绘 + 托盘气泡
    // 托盘通知参照 WorkBuddy 的样式：标题「鲸鱼娘 · 任务完成啦 ✅」，下一行是会话名
    set_bubble(app, line, now);
    set_mood(app, pose, now + 3_000, true);
    let toast_title = format!("鲸鱼娘 · {}", line);
    let toast_body = if kind == "awaiting_approval" {
        // 待审批：第二行固定为「当前任务名」（与任务完成通知一致），不显示目录名
        perm_task_name(&session, cwd)
    } else {
        sess_title.unwrap_or_else(|| {
            if cwd.is_empty() {
                "测试通知".to_string()
            } else {
                cwd.to_string()
            }
        })
    };
    logf(&format!("events: toast title={} body={}", toast_title, toast_body));
    remember_click_target(app, &session);
    if toast_on() {
        send_notify_toast(app, pose, tray_title, &toast_title, &toast_body, flags, now);
    }
    // Hook 路的待审批（awaiting_approval）也走常驻：气泡 + 托盘通知等到会话恢复/结束才收
    if kind == "awaiting_approval" {
        set_perm_wait(app, &session, &toast_body, now);
    }
    app.st.touch();
}

/* ===================== 待审批兜底（WorkBuddy 会话日志尾随） ===================== */

// WorkBuddy 桌面版的「允许执行 Bash?」（AI 安全防护审核）确认卡片，只会让
// SessionRunStateMachine 进入 waiting_for_permission，**不会触发任何 Hook**
// （2026-12-24 02:53:27 进入等待 → 02:53:38 放行，期间 wb-pet-bridge 零调用）。
// 这里轻量尾随 ~/.workbuddy/logs 下的会话日志，捕捉这条状态迁移，补上
// 「需要你确认一下 ⚠️」气泡 + 托盘通知；离开等待时清除标记（tick 据此不再让
// 「工作完成」气泡把它盖掉）。
// 日志是 UTF-8 文本，只匹配固定英文枚举串，不读取/保存任何对话内容。

fn logs_root() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("WORKBUDDY_PET_LOGROOT") {
        if !p.is_empty() {
            return std::path::PathBuf::from(p);
        }
    }
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    std::path::PathBuf::from(home).join(".workbuddy").join("logs")
}

struct LogTail {
    /// 每个候选日志文件已读到的字节偏移
    pos: std::collections::HashMap<std::path::PathBuf, u64>,
}

static LOG_TAIL: std::sync::OnceLock<std::sync::Mutex<LogTail>> = std::sync::OnceLock::new();

/// 候选日志：`logs/<YYYY-MM-DD>/*.log`（WorkBuddy 日期目录按 UTC 命名，
/// 本地凌晨可能落在前一天，所以取最新的两个日期目录）；logs 根下的
/// daemon.log 等不参与。
fn candidate_logs() -> Vec<std::path::PathBuf> {
    let root = logs_root();
    let Ok(rd) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut dirs: Vec<std::path::PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.len() == 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-')
                .unwrap_or(false)
        })
        .collect();
    dirs.sort();
    let mut out = Vec::new();
    for d in dirs.into_iter().rev().take(2) {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_file() && p.extension().map(|x| x == "log").unwrap_or(false) {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// 取一行日志里 `key` 后面的值（到空格或 `|` 为止）
fn field_after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let i = line.find(key)?;
    let rest = &line[i + key.len()..];
    let end = rest.find([' ', '|']).unwrap_or(rest.len());
    Some(&rest[..end])
}

/// 每帧调用（内部 300ms 节流）：尾随 WorkBuddy 会话日志，侦测待审批状态。
pub(crate) fn poll_perm_wait(app: &mut App, now: i64) {
    if now - app.evt_perm_scan < 300 {
        return;
    }
    app.evt_perm_scan = now;

    // 兜底超时（15 分钟）：等待本身可以很长（通知常驻不自动消失），
    // 只有兜底日志漏行时才靠它清掉；正常离开靠 from=waiting_for_permission / 会话活动 / 终态事件
    if app.evt_perm_since > 0 && now - app.evt_perm_since > PERM_FALLBACK_MS {
        clear_perm_wait(app, now, "超时 15 分钟兜底");
    }

    let files = candidate_logs();
    let tail = LOG_TAIL.get_or_init(|| {
        std::sync::Mutex::new(LogTail {
            pos: std::collections::HashMap::new(),
        })
    });
    let Ok(mut t) = tail.lock() else {
        return;
    };
    for p in files {
        let Ok(meta) = std::fs::metadata(&p) else {
            continue;
        };
        let len = meta.len();
        let prev = match t.pos.get(&p).copied() {
            Some(v) => v,
            None => {
                // 首轮：已有文件从末尾开始不重放历史。
                // 运行中新出现的文件（轮转出的 .old.log、其他工作区新建的日志）同样
                // 从末尾起——否则会把历史里的 WAITING_FOR_PERMISSION 重放成假警报。
                t.pos.insert(p.clone(), len);
                logf_force(&format!(
                    "perm-wait: 开始尾随 {}（偏移 {}，从末尾起不重放历史）",
                    p.display(),
                    len
                ));
                continue;
            }
        };
        if len <= prev {
            if len < prev {
                t.pos.insert(p.clone(), len); // 文件被截断/轮转
                logf_force(&format!(
                    "perm-wait: {} 被截断/轮转，偏移重置为 {}",
                    p.display(),
                    len
                ));
            }
            continue;
        }
        let mut buf = Vec::new();
        {
            use std::io::{Read, Seek, SeekFrom};
            let Ok(mut f) = std::fs::File::open(&p) else {
                continue;
            };
            if f.seek(SeekFrom::Start(prev)).is_err() {
                continue;
            }
            let n = (len - prev).min(1 << 20) as usize;
            let mut chunk = vec![0u8; n];
            match f.read(&mut chunk) {
               Ok(got) if got > 0 => buf.extend_from_slice(&chunk[..got]),
                _ => continue,
            }
        }
        // 只消费到最后一个完整行，半行留到下次
        let Some(last_nl) = buf.iter().rposition(|b| *b == b'\n') else {
            continue;
        };
        let text = String::from_utf8_lossy(&buf[..=last_nl]).into_owned();
        t.pos.insert(p.clone(), prev + (last_nl + 1) as u64);
        for line in text.lines() {
            handle_wait_line(app, line, now);
        }
    }
}

fn short_id(s: &str) -> String {
    s.chars().take(8).collect()
}

/// 待审批气泡文案（托盘标题也拼它）；保持逻辑靠字符串比对，别在这里加变量
pub(crate) const PERM_LINE: &str = "需要你确认一下 ⚠️";
/// 兜底超时：留给「离开等待」日志行漏掉的情况
const PERM_FALLBACK_MS: i64 = 15 * 60_000;
/// 待审批期间托盘通知的重弹间隔（系统气球自身几秒就消失）
const PERM_TOAST_REPEAT_MS: i64 = 7_000;

fn sess_match(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && (a.starts_with(b) || b.starts_with(a))
}

/// 记录进入「等待确认」：会话前缀用于后续事件判离开，正文供托盘重弹复用
/// 待审批通知的「当前任务名」：与「任务完成」通知第二行同样取会话标题；
/// 按待确认会话查不到时退回当前活跃 working 会话的标题，最后才用 cwd 末级 / 会话短 ID。
fn perm_task_name(session: &str, cwd_name: &str) -> String {
    let (title, _) = lookup_session(session, "");
    if let Some(t) = title {
        return t;
    }
    if let Some(t) = active_task_title() {
        return t;
    }
    if !cwd_name.trim().is_empty() {
        return cwd_name.trim().to_string();
    }
    if session.is_empty() {
        "待确认操作".to_string()
    } else {
        short_id(session)
    }
}

/// 当前活跃（working）会话的标题，作为待审批通知第二行的兜底
fn active_task_title() -> Option<String> {
    let con = open_db_ro()?;
    let mut q = con
        .prepare(
            "SELECT COALESCE(NULLIF(custom_title,''), NULLIF(title,''), '') FROM sessions \
             WHERE deleted_at IS NULL AND status='working' \
             ORDER BY updated_at DESC LIMIT 1",
        )
        .ok()?;
    let mut rows = q.query([]).ok()?;
    let r = rows.next().ok()??;
    let t: String = r.get(0).unwrap_or_default();
    let t = t.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

fn set_perm_wait(app: &mut App, session: &str, body: &str, now: i64) {
    app.evt_perm_since = now;
    app.evt_perm_last_fire = now;
    app.evt_perm_toast_at = now;
    app.evt_perm_sess = session.chars().take(16).collect();
    app.evt_perm_body = body.to_string();
}

/// 离开等待确认：清标记，气泡留 1.8 秒再正常淡出（不硬切）
fn clear_perm_wait(app: &mut App, now: i64, why: &str) {
    if app.evt_perm_since <= 0 {
        return;
    }
    app.evt_perm_since = 0;
    app.evt_perm_sess.clear();
    logf_force(&format!("perm-wait: 已离开等待确认（{}）", why));
    if app.bubble.0 == PERM_LINE {
        app.bubble.1 = now + 1_800;
        app.bubble_out_at = 0;
    }
}

/// 每帧调用（仅等待期间）：让待审批通知「不自动消失」——
/// 气泡到期续命（被别的台词顶掉就等它过期后补回）、保持等待立绘、
/// 托盘通知每 7 秒静音补弹一次（系统托盘气球自己几秒后就会消失）。
pub(crate) fn keep_perm_wait(app: &mut App, now: i64) {
    if app.evt_perm_since <= 0 {
        return;
    }
    if app.bubble.0.is_empty() || app.bubble.1 <= now {
        set_bubble(app, PERM_LINE, now);
    } else if app.bubble.0 == PERM_LINE {
        app.bubble.1 = now + 5_000; // 续期，永不进入淡出
        app.bubble_out_at = 0;
    }
    // 等待立绘也常驻（不重播换装动画）
    let waiting_pose = matches!(&app.mood, Some((p, until, _)) if p == "waiting" && *until > now);
    if !waiting_pose {
        set_mood(app, "waiting", now + 3_000, false);
    }
    if now - app.evt_perm_toast_at >= PERM_TOAST_REPEAT_MS {
        app.evt_perm_toast_at = now;
        logf("perm-wait: 重弹托盘通知（通知常驻，系统气球自动消失后补弹）");
        let perm_sess = app.evt_perm_sess.clone();
        remember_click_target(app, &perm_sess);
        if toast_on() {
            let tray_title = "鲸鱼娘 · 等待确认";
            let toast_title = format!("鲸鱼娘 · {}", PERM_LINE);
            let body = if app.evt_perm_body.is_empty() {
                "待确认操作".to_string()
            } else {
                app.evt_perm_body.clone()
            };
            send_notify_toast(
                app,
                "waiting",
                tray_title,
                &toast_title,
                &body,
                NIIF_WARNING.0 | NIIF_NOSOUND.0,
                now,
            );
        }
    }
}

fn handle_wait_line(app: &mut App, line: &str, now: i64) {
    if !line.contains("SessionRunStateMachine") {
        return;
    }
    if line.contains("event=WAITING_FOR_PERMISSION") {
        let session = field_after(line, "sessionId=").unwrap_or("").to_string();
        on_perm_wait(app, &session, now);
    } else if line.contains("from=waiting_for_permission") {
        clear_perm_wait(app, now, "日志 from=waiting_for_permission");
    }
}

fn on_perm_wait(app: &mut App, session: &str, now: i64) {
    // 同一轮 2 秒内的重复迁移行只提示一次
    if app.evt_perm_since > 0 && now - app.evt_perm_last_fire < 2_000 {
        return;
    }
    let (_, is_daily) = lookup_session(session, "");
    if is_daily {
        logf_force(&format!(
            "perm-wait: session={} 每日任务会话，跳过提示",
            short_id(session)
        ));
        return;
    }
    let line = PERM_LINE;
    let tray_title = "鲸鱼娘 · 等待确认";
    let toast_title = format!("鲸鱼娘 · {}", line);
    let toast_body = perm_task_name(session, "");
    logf_force(&format!(
        "perm-wait: 检测到等待确认 session={} -> 提示（toast title={} body={}）",
        short_id(session),
        toast_title,
        toast_body
    ));
    set_perm_wait(app, session, &toast_body, now);
    if !notify_on() {
        return;
    }
    set_bubble(app, line, now);
    set_mood(app, "waiting", now + 3_000, true);
    remember_click_target(app, session);
    if toast_on() {
        send_notify_toast(app, "waiting", tray_title, &toast_title, &toast_body, NIIF_WARNING.0, now);
    }
    app.st.touch();
}

/* ============================ 静默挂起看门狗（§6.4） ============================ */

/// 距上次 PreToolUse 心跳超过这个时长且仍在 working ⇒ 提示「可能卡住」
const STALL_MS: i64 = 5 * 60_000;

/// 阈值可由 `WORKBUDDY_PET_STALL_MS` 覆盖（调试 / 隔离自测用）
fn stall_ms() -> i64 {
    std::env::var("WORKBUDDY_PET_STALL_MS")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(STALL_MS)
}

/// 每帧调用：仍在 working（DB 未判 stale）且本轮收到过心跳、超时未再收到
/// ⇒ 弹一次「好像卡住了，要不要看一眼？⏳」（只提示可能卡住，不写失败）
pub(crate) fn check_stalled(app: &mut App, now: i64) {
    if app.evt_stall_warned || app.evt_activity_at <= 0 || app.status.working_active <= 0 {
        return;
    }
    let limit = stall_ms();
    let silent = now - app.evt_activity_at;
    if silent < limit {
        return;
    }
    app.evt_stall_warned = true;
    logf(&format!(
        "events: stalled 距上次活动 {}ms（阈值 {}ms），本轮提示一次",
        silent, limit
    ));
    if !notify_on() {
        return;
    }
    let line = "好像卡住了，要不要看一眼？⏳";
    let title = "鲸鱼娘 · 可能卡住了";
    set_bubble(app, line, now);
    set_mood(app, "waiting", now + 3_000, true);
    app.notify_click_sid.clear(); // 看门狗提示不带具体会话：点击只置前窗口
    if toast_on() {
        send_notify_toast(app, "waiting", title, title, line, NIIF_WARNING.0, now);
    }
    app.st.touch();
}

/* ============================ 右键菜单集成项（S2.2） ============================ */

/// 与 bridge 相同的 settings.json 定位（支持 WORKBUDDY_SETTINGS 覆盖，便于隔离测试）
fn settings_path() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("WORKBUDDY_SETTINGS") {
        if !p.is_empty() {
            return std::path::PathBuf::from(p);
        }
    }
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    std::path::PathBuf::from(home).join(".workbuddy").join("settings.json")
}

/// 与 bridge 相同的本桥条目判据：command 含 `wb-pet-bridge` 或 `--source wb-pet`
fn is_ours_hook(h: &serde_json::Value) -> bool {
    h.get("command")
        .and_then(|c| c.as_str())
        .map(|c| c.contains("wb-pet-bridge") || c.contains("--source wb-pet"))
        .unwrap_or(false)
}

/// 5 个事件里已装本桥的个数；Err 为读/解析 settings.json 失败原因
fn hook_installed_events() -> Result<usize, String> {
    let p = settings_path();
    let raw = std::fs::read_to_string(&p).map_err(|e| format!("读不到 settings.json（{e}）"))?;
    let v: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("settings.json 解析失败（{e}）"))?;
    let mut n = 0usize;
    for ev in ["Stop", "StopFailure", "Notification", "PermissionRequest", "PreToolUse"] {
        let ours = v
            .get("hooks")
            .and_then(|h| h.get(ev))
            .and_then(|a| a.as_array())
            .map(|gs| {
                gs.iter().any(|g| {
                    g.get("hooks")
                        .and_then(|h| h.as_array())
                        .map(|hs| hs.iter().any(is_ours_hook))
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false);
        if ours {
            n += 1;
        }
    }
    Ok(n)
}

/// 事件目录摘要：(待处理数, 已归档数)
fn event_counts() -> (usize, usize) {
    let dir = events_dir();
    let pending = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| {
                    let p = e.path();
                    p.is_file() && p.extension().map(|x| x == "json").unwrap_or(false)
                })
                .count()
        })
        .unwrap_or(0);
    let archived = std::fs::read_dir(dir.join("processed")).map(|rd| rd.count()).unwrap_or(0);
    (pending, archived)
}

/// 菜单「集成状态」：一行摘要（气泡显示，完整信息写日志）
pub(crate) fn hook_status_line() -> String {
    let (pending, archived) = event_counts();
    match hook_installed_events() {
        Ok(0) => format!("Hook 未安装 0/5 · 待处理 {pending} · 已归档 {archived}"),
        Ok(n) => format!("Hook 已装 {n}/5 · 待处理 {pending} · 已归档 {archived}"),
        Err(e) => format!("{e}；待处理 {pending} · 已归档 {archived}"),
    }
}

/// 菜单「测试通知」：写一条 Stop/completed 事件（同 `wb-pet-bridge --test-notify`）
pub(crate) fn write_test_event() -> Result<String, String> {
    let dir = events_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败: {e}"))?;
    let ms = now_ms().max(0) as u64;
    let pid = std::process::id();
    let name = format!("{}_{}_{}.json", ms, 0, pid);
    let obj = serde_json::json!({
        "v": 1,
        "id": format!("{}-{}-{}", ms, pid, 0),
        "event": "Stop",
        "ts": ms,
        "session_id": "selftest",
        "cwd_name": "",
        "kind": "completed",
        "test": true,
    });
    let body = obj.to_string();
    let tmp = dir.join(format!(".{}.tmp", name));
    std::fs::write(&tmp, body.as_bytes()).map_err(|e| format!("写临时文件失败: {e}"))?;
    if std::fs::rename(&tmp, dir.join(&name)).is_err() {
        std::fs::write(dir.join(&name), body.as_bytes()).map_err(|e| format!("写事件失败: {e}"))?;
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(name)
}

/// 菜单「安装/卸载 Hook」：调用同目录 `wb-pet-bridge.exe`（隐藏窗口），返回输出首行
pub(crate) fn run_bridge(arg: &str) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .ok_or_else(|| "找不到自身路径".to_string())?;
    let bridge = dir.join("wb-pet-bridge.exe");
    if !bridge.exists() {
        return Err("同目录缺 wb-pet-bridge.exe".into());
    }
    let out = std::process::Command::new(&bridge)
        .arg(arg)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("启动 bridge 失败: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    logf(&format!(
        "bridge {arg}: exit={:?} out={} err={}",
        out.status.code(),
        text.trim(),
        err.trim()
    ));
    if !out.status.success() {
        return Err("bridge 退出异常".into());
    }
    Ok(text.lines().next().unwrap_or("").trim().to_string())
}
