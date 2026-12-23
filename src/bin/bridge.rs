//! wb-pet-bridge：把 WorkBuddy Hook 的 stdin JSON 变成事件文件，供桌宠消费。
//!
//! 设计要点（见《workbuddy-whale-musume-Agent通知能力-设计清单 By WorkBuddy》§4/§5）：
//! - `windows_subsystem = "windows"`：GUI 宿主 spawn 控制台程序会闪黑窗。
//! - 自包含：只用 serde_json + std，不依赖主程序模块（项目无 lib target，bin 间不能共享模块）。
//! - 隐私红线：只取枚举与 ID（`session_id` 截前 16 位、`cwd` 只取末级目录名），
//!   绝不读/写 `transcript_path`、`last_assistant_message`、`message`、`prompt`、
//!   `tool_input.command`。
//! - 恒退 0：不阻断宿主对 hook 结果的解释（空 stdout = 无决策）。
//!
//! 用法：
//!   wb-pet-bridge.exe --source wb-pet --event Stop          hook 调用：读 stdin，写事件
//!   wb-pet-bridge.exe --install-hook                        往 ~/.workbuddy/settings.json 追加 hook
//!   wb-pet-bridge.exe --uninstall-hook                      只删本桥标记条目
//!   wb-pet-bridge.exe --hook-status                         诊断输出
//!   wb-pet-bridge.exe --test-notify                         写一条 Stop/completed/selftest 事件

#![windows_subsystem = "windows"]

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

const EVENTS: [&str; 5] = ["Stop", "StopFailure", "Notification", "PermissionRequest", "PreToolUse"];
/// 卸载标记：command 含其一即视为本桥条目
const MARK_BIN: &str = "wb-pet-bridge";
const MARK_SRC: &str = "--source wb-pet";
/// stdin 最长等待：PermissionRequest 场景宿主不一定立刻关管道（抓包脚本同样用了 3s 超时）
const STDIN_TIMEOUT_MS: u64 = 1500;
/// PreToolUse 心跳节流：每次工具调用都会触发，30 秒内只落一个事件文件
const ACTIVITY_THROTTLE_MS: u64 = 30_000;

const USAGE: &str = "\
wb-pet-bridge —— WorkBuddy Hook 到桌宠事件文件的桥

  wb-pet-bridge.exe --source wb-pet --event <Stop|StopFailure|Notification|PermissionRequest|PreToolUse>
  wb-pet-bridge.exe --install-hook      安装（追加到 ~/.workbuddy/settings.json，自动备份）
  wb-pet-bridge.exe --uninstall-hook    卸载（只删本桥标记条目）
  wb-pet-bridge.exe --hook-status       查看安装状态与最近事件
  wb-pet-bridge.exe --test-notify       写一条测试事件（完成）
";

/* ============================ 时间 / 目录 ============================ */

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 东八区 `yyyymmdd-hhmmss`（中国无夏令时，直接 +8h）
fn local_stamp(ms: u64) -> String {
    let secs = (ms / 1000 + 8 * 3600) as i64;
    let days = secs / 86400;
    let sod = secs % 86400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        y,
        m,
        d,
        sod / 3600,
        (sod % 3600) / 60,
        sod % 60
    )
}

/// Howard Hinnant 的 civil_from_days：自 1970-01-01 起的天数 → (年, 月, 日)
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 事件目录：`%LOCALAPPDATA%\wb-pet\events`，可用 `WORKBUDDY_PET_EVENTS` 覆盖
fn base_dir() -> PathBuf {
    if let Ok(p) = std::env::var("WORKBUDDY_PET_EVENTS") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    PathBuf::from(local).join("wb-pet").join("events")
}

/// 桥自己的日志：与事件目录同级的 `wb-pet-bridge.log`（append）
fn log_line(msg: &str) {
    let dir = base_dir();
    let parent = dir.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let _ = fs::create_dir_all(&parent);
    let p = parent.join("wb-pet-bridge.log");
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = writeln!(f, "[{}] {}", local_stamp(now_ms()), msg);
    }
}

/// 终端输出：GUI 子系统进程默认没有控制台，直接运行时附着到父控制台；
/// 重定向到文件/管道时 GetStdHandle 本身就是有效的重定向句柄。
fn out(s: &str) {
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(pid: u32) -> i32;
        fn GetStdHandle(which: u32) -> *mut core::ffi::c_void;
        fn WriteFile(
            h: *mut core::ffi::c_void,
            buf: *const u8,
            n: u32,
            written: *mut u32,
            ov: *mut core::ffi::c_void,
        ) -> i32;
        fn SetConsoleOutputCP(cp: u32) -> i32;
    }
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const ATTACH_PARENT_PROCESS: u32 = -1i32 as u32;
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        let _ = SetConsoleOutputCP(65001);
        let h = GetStdHandle(STD_OUTPUT_HANDLE);
        if h.is_null() || h as isize == -1 {
            return;
        }
        let mut w = 0u32;
        let _ = WriteFile(h, s.as_ptr(), s.len() as u32, &mut w, std::ptr::null_mut());
    }
}

/* ============================ 事件写入 ============================ */

fn cwd_leaf(cwd: &str) -> String {
    let s = cwd.trim_end_matches(['\\', '/']);
    s.rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .chars()
        .take(40)
        .collect()
}

/// 事件 → kind。`None` = 按设计忽略（如 Notification 的 idle_prompt）。
fn classify(event: &str, v: &Value) -> Option<&'static str> {
    match event {
        "Stop" => match v.get("stop_reason").and_then(|x| x.as_str()) {
            Some("completed") => Some("completed"),
            Some("cancelled") => Some("interrupted"),
            // 其他非空值按中断兜底（设计清单 §10）
            Some(other) if !other.is_empty() => Some("interrupted"),
            // 缺字段：最小事件仍保「完成」提醒（设计清单 §4.3 宽容解析）
            _ => Some("completed"),
        },
        "StopFailure" => Some("failed"),
        "Notification" => match v.get("notification_type").and_then(|x| x.as_str()) {
            Some("permission_prompt") => Some("awaiting_approval"),
            // idle_prompt 等：不是完成也不是审批，明确忽略
            _ => None,
        },
        "PermissionRequest" => Some("awaiting_approval"),
        // 心跳事件：不弹气泡，只让宠物知道「还在干活」（§6.4 看门狗）
        "PreToolUse" => Some("activity"),
        _ => None,
    }
}

/// 心跳节流戳：与事件目录同级的 `.activity-stamp`（mtime = 上次落盘时刻）
fn activity_stamp() -> PathBuf {
    base_dir()
        .parent()
        .map(|d| d.join(".activity-stamp"))
        .unwrap_or_else(|| PathBuf::from(".activity-stamp"))
}

/// true = 30 秒内已写过心跳，本次跳过（不更新戳）
fn activity_throttled() -> bool {
    let p = activity_stamp();
    if let Ok(md) = fs::metadata(&p) {
        if let Ok(m) = md.modified() {
            let age = SystemTime::now()
                .duration_since(m)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(u64::MAX);
            if age < ACTIVITY_THROTTLE_MS {
                return true;
            }
        }
    }
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&p, b"");
    false
}

/// 明确事件（完成/失败/中断/待确认）到达 = 新一轮或本轮暂停：清掉节流戳，
/// 让下一轮第一个 PreToolUse 必定落盘
fn clear_activity_stamp() {
    let _ = fs::remove_file(activity_stamp());
}

/// 写一条事件文件（tmp + rename 原子写）。返回文件名。
fn write_event(
    event: &str,
    kind: &str,
    session: &str,
    cwd_name: &str,
    tool: Option<&str>,
    test: bool,
) -> Result<String, String> {
    let dir = base_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("建目录失败: {e}"))?;
    let ms = now_ms();
    let pid = std::process::id();
    let mut seq = 0u32;
    let name = loop {
        let n = format!("{}_{}_{}.json", ms, seq, pid);
        if !dir.join(&n).exists() {
            break n;
        }
        seq += 1;
        if seq > 100 {
            return Err("事件文件名冲突".into());
        }
    };
    let sid: String = session.chars().take(16).collect();
    let mut obj = json!({
        "v": 1,
        "id": format!("{}-{}-{}", ms, pid, seq),
        "event": event,
        "ts": ms,
        "session_id": sid,
        "cwd_name": cwd_name,
        "kind": kind,
    });
    if let Some(t) = tool {
        obj["tool"] = Value::String(t.chars().take(32).collect());
    }
    if test {
        // 测试通知标记：宠物侧据此跳过节流，连点每次都能弹
        obj["test"] = Value::Bool(true);
    }
    let body = serde_json::to_string(&obj).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".{}.tmp", name));
    fs::write(&tmp, body.as_bytes()).map_err(|e| format!("写临时文件失败: {e}"))?;
    if fs::rename(&tmp, dir.join(&name)).is_err() {
        // rename 失败（极少见）降级直接写主文件
        fs::write(dir.join(&name), body.as_bytes()).map_err(|e| format!("写事件失败: {e}"))?;
        let _ = fs::remove_file(&tmp);
    }
    Ok(name)
}

fn read_stdin_timeout(ms: u64) -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = std::io::stdin().read_to_end(&mut buf);
        let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
    });
    rx.recv_timeout(Duration::from_millis(ms)).unwrap_or_default()
}

/* ============================ settings.json ============================ */

fn settings_path() -> PathBuf {
    if let Ok(p) = std::env::var("WORKBUDDY_SETTINGS") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    PathBuf::from(home).join(".workbuddy").join("settings.json")
}

fn is_ours(h: &Value) -> bool {
    h.get("command")
        .and_then(|c| c.as_str())
        .map(|c| c.contains(MARK_BIN) || c.contains(MARK_SRC))
        .unwrap_or(false)
}

/// 备份 + 自检 + 原子替换（失败降级直接写：宿主占用时 os.replace 会报 WinError 5）
fn save_settings(p: &Path, raw_old: &str, v: &Value) -> Result<PathBuf, String> {
    let bak = PathBuf::from(format!(
        "{}.wb-pet-bak-{}",
        p.display(),
        local_stamp(now_ms())
    ));
    fs::write(&bak, raw_old).map_err(|e| format!("写备份失败: {e}"))?;
    let s = serde_json::to_string_pretty(v).map_err(|e| e.to_string())? + "\n";
    let tmp = PathBuf::from(format!("{}.wb-pet-tmp", p.display()));
    fs::write(&tmp, &s).map_err(|e| format!("写临时文件失败: {e}"))?;
    // 写前自检：能解析回来才替换
    let check = fs::read_to_string(&tmp).map_err(|e| e.to_string())?;
    serde_json::from_str::<Value>(&check).map_err(|e| format!("临时文件自检失败: {e}"))?;
    match fs::rename(&tmp, p) {
        Ok(_) => {}
        Err(_) => {
            fs::write(p, &s).map_err(|e| format!("写回 settings.json 失败: {e}"))?;
            let _ = fs::remove_file(&tmp);
        }
    }
    Ok(bak)
}

fn install_hook() -> Result<String, String> {
    let p = settings_path();
    let raw = fs::read_to_string(&p).map_err(|e| format!("读取 {} 失败: {e}", p.display()))?;
    let mut v: Value =
        serde_json::from_str(&raw).map_err(|e| format!("settings.json 不是合法 JSON: {e}"))?;
    if !v.get("hooks").map(|h| h.is_object()).unwrap_or(false) {
        v["hooks"] = json!({});
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_s = exe.to_string_lossy().replace('\\', "/");
    let hooks = v["hooks"].as_object_mut().ok_or("hooks 不是对象")?;
    let mut added: Vec<&str> = Vec::new();
    for ev in EVENTS {
        let arr = hooks
            .entry(ev.to_string())
            .or_insert_with(|| json!([]));
        if !arr.is_array() {
            *arr = json!([]);
        }
        let groups = arr.as_array_mut().unwrap();
        let exists = groups.iter().any(|g| {
            g.get("hooks")
                .and_then(|h| h.as_array())
                .map(|hs| hs.iter().any(is_ours))
                .unwrap_or(false)
        });
        if exists {
            continue;
        }
        let matcher = if ev == "Stop" || ev == "StopFailure" { "" } else { "*" };
        let cmd = format!("\"{}\" --source wb-pet --event {}", exe_s, ev);
        groups.push(json!({
            "matcher": matcher,
            "hooks": [{ "type": "command", "command": cmd, "timeout": 8 }]
        }));
        added.push(ev);
    }
    if added.is_empty() {
        return Ok("已安装过，无需重复添加。\n".to_string());
    }
    let bak = save_settings(&p, &raw, &v)?;
    let mut s = format!("已追加: {}\n备份: {}\n", added.join(", "), bak.display());
    for ev in EVENTS {
        let n = v["hooks"][ev]
            .as_array()
            .map(|gs| gs.iter().filter_map(|g| g.get("hooks").and_then(|h| h.as_array())).map(|hs| hs.len()).sum::<usize>())
            .unwrap_or(0);
        s.push_str(&format!("  {:<18} {} 条\n", ev, n));
    }
    Ok(s)
}

fn uninstall_hook() -> Result<String, String> {
    let p = settings_path();
    let raw = fs::read_to_string(&p).map_err(|e| format!("读取 {} 失败: {e}", p.display()))?;
    let mut v: Value =
        serde_json::from_str(&raw).map_err(|e| format!("settings.json 不是合法 JSON: {e}"))?;
    let hooks = match v.get_mut("hooks").and_then(|h| h.as_object_mut()) {
        Some(h) => h,
        None => return Ok("settings.json 里没有 hooks，无需卸载。\n".to_string()),
    };
    let mut removed = 0usize;
    for ev in EVENTS {
        let Some(arr) = hooks.get_mut(ev).and_then(|a| a.as_array_mut()) else {
            continue;
        };
        for g in arr.iter_mut() {
            if let Some(hs) = g.get_mut("hooks").and_then(|h| h.as_array_mut()) {
                let before = hs.len();
                hs.retain(|h| !is_ours(h));
                removed += before - hs.len();
            }
        }
        // 空 group 删掉；空事件数组保留 key（不删事件 key）
        arr.retain(|g| {
            g.get("hooks")
                .and_then(|h| h.as_array())
                .map(|hs| !hs.is_empty())
                .unwrap_or(true)
        });
    }
    if removed == 0 {
        return Ok("没有找到本桥条目，无需卸载。\n".to_string());
    }
    let bak = save_settings(&p, &raw, &v)?;
    Ok(format!("已移除 {} 条本桥 hook。\n备份: {}\n", removed, bak.display()))
}

fn hook_status() -> String {
    let mut s = String::new();
    let sp = settings_path();
    s.push_str(&format!("settings: {}\n", sp.display()));
    match fs::read_to_string(&sp) {
        Ok(raw) => match serde_json::from_str::<Value>(&raw) {
            Ok(v) => {
                for ev in EVENTS {
                    let (mut total, mut ours) = (0usize, 0usize);
                    if let Some(gs) = v.get("hooks").and_then(|h| h.get(ev)).and_then(|a| a.as_array()) {
                        for g in gs {
                            if let Some(hs) = g.get("hooks").and_then(|h| h.as_array()) {
                                for h in hs {
                                    total += 1;
                                    if is_ours(h) {
                                        ours += 1;
                                    }
                                }
                            }
                        }
                    }
                    s.push_str(&format!(
                        "  {:<18} {} 条（本桥 {}）{}\n",
                        ev,
                        total,
                        ours,
                        if ours > 0 { "" } else { "  <- 未安装" }
                    ));
                }
            }
            Err(e) => s.push_str(&format!("  settings.json 解析失败: {e}\n")),
        },
        Err(e) => s.push_str(&format!("  读取失败: {e}\n")),
    }

    let dir = base_dir();
    s.push_str(&format!("events: {}\n", dir.display()));
    let mut names: Vec<String> = Vec::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() && p.extension().map(|x| x == "json").unwrap_or(false) {
                names.push(e.file_name().to_string_lossy().to_string());
            }
        }
    }
    names.sort();
    let processed = fs::read_dir(dir.join("processed")).map(|rd| rd.count()).unwrap_or(0);
    s.push_str(&format!(
        "  待处理 {} 个，processed {} 个\n",
        names.len(),
        processed
    ));
    if !names.is_empty() {
        s.push_str("最近事件:\n");
        for n in names.iter().rev().take(5) {
            let detail = fs::read_to_string(dir.join(n))
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .map(|v| {
                    format!(
                        "{} / {}  session={}  cwd={}",
                        v.get("event").and_then(|x| x.as_str()).unwrap_or("?"),
                        v.get("kind").and_then(|x| x.as_str()).unwrap_or("?"),
                        v.get("session_id").and_then(|x| x.as_str()).unwrap_or(""),
                        v.get("cwd_name").and_then(|x| x.as_str()).unwrap_or("")
                    )
                })
                .unwrap_or_else(|| "(坏 JSON)".to_string());
            s.push_str(&format!("  {}  {}\n", n, detail));
        }
    }
    s
}

/* ============================ 入口 ============================ */

fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut event: Option<String> = None;
    let mut install = false;
    let mut uninstall = false;
    let mut status = false;
    let mut test_notify = false;
    let mut help = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--event" => {
                if i + 1 < args.len() {
                    event = Some(args[i + 1].clone());
                    i += 1;
                }
            }
            "--source" => {
                if i + 1 < args.len() {
                    i += 1;
                }
            }
            "--install-hook" => install = true,
            "--uninstall-hook" => uninstall = true,
            "--hook-status" => status = true,
            "--test-notify" => test_notify = true,
            "-h" | "--help" => help = true,
            _ => {}
        }
        i += 1;
    }

    if help {
        out(USAGE);
        return;
    }
    if install {
        match install_hook() {
            Ok(s) => out(&s),
            Err(e) => {
                log_line(&format!("install 失败: {e}"));
                out(&format!("安装失败: {e}\n"));
            }
        }
        return;
    }
    if uninstall {
        match uninstall_hook() {
            Ok(s) => out(&s),
            Err(e) => {
                log_line(&format!("uninstall 失败: {e}"));
                out(&format!("卸载失败: {e}\n"));
            }
        }
        return;
    }
    if status {
        out(&hook_status());
        return;
    }
    if test_notify {
        match write_event("Stop", "completed", "selftest", "", None, true) {
            Ok(f) => out(&format!("已写入测试事件: {f}\n")),
            Err(e) => out(&format!("写入失败: {e}\n")),
        }
        return;
    }

    let Some(ev) = event else {
        out(USAGE);
        return;
    };

    // hook 模式：读 stdin（宽容解析：畸形/空都落最小事件），恒退 0
    let raw = read_stdin_timeout(STDIN_TIMEOUT_MS);
    let v: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    let kind = classify(&ev, &v);
    if kind == Some("activity") && activity_throttled() {
        log_line(&format!("event={} 节流跳过（30s 内已有心跳）", ev));
        return;
    }
    let session = v
        .get("session_id")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let cwd = cwd_leaf(v.get("cwd").and_then(|x| x.as_str()).unwrap_or(""));
    let tool = if ev == "PermissionRequest" {
        v.get("tool_name")
            .and_then(|x| x.as_str())
            .map(|s| s.chars().take(32).collect::<String>())
    } else {
        None
    };
    match kind {
        Some(k) => match write_event(&ev, k, &session, &cwd, tool.as_deref(), false) {
            Ok(f) => {
                log_line(&format!(
                    "event={} kind={} session={} cwd={} -> {}",
                    ev,
                    k,
                    session.chars().take(8).collect::<String>(),
                    cwd,
                    f
                ));
                if k != "activity" {
                    clear_activity_stamp();
                }
            }
            Err(e) => log_line(&format!("event={} 写事件失败: {}", ev, e)),
        },
        None => log_line(&format!("event={} 忽略（无映射 kind）", ev)),
    }
}

fn main() {
    // 恒退 0：任何 panic 都不阻断宿主
    let _ = std::panic::catch_unwind(run);
}
