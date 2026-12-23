//! 通知事件：轮询 `%LOCALAPPDATA%\wb-pet\events` 并弹出气泡 / 托盘提示。
//!
//! 协议见《workbuddy-whale-musume-Agent通知能力-设计清单 By WorkBuddy》§5 / §6：
//! - bridge 写 `<unix_ms>_<seq>_<pid>.json`（tmp + rename），这里每 250ms 扫一次；
//! - 消费后移入 `processed/`（保留最近 50 条）；
//! - 节流：全局 2 秒下限；完成/中断 10 秒冷却；同会话 30 秒合并；
//!   审批/失败不受完成冷却限制；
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
    if !notify_on() {
        return;
    }

    // 节流（设计清单 §6.2）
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
        app.evt_session_at.push((session, now));
        if app.evt_session_at.len() > 16 {
            app.evt_session_at.remove(0);
        }
    }

    // 表现：气泡 + 临时情绪立绘 + 托盘气泡
    set_bubble(app, line, now);
    set_mood(app, pose, now + 3_000, true);
    if toast_on() {
        toast_tray(app.hwnd, pose, tray_title, tray_title, line, flags);
    }
    app.st.touch();
}
