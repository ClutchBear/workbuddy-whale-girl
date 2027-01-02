//! 激活 WorkBuddy 主窗口，并切到托盘通知对应的会话标签。
//!
//! WorkBuddy 桌面版是 Electron 应用：主窗口属于 `WorkBuddy-app.exe`，顶层类名
//! `Chrome_WidgetWin_1`、标题 `WorkBuddy`。这里按「进程名 + 类名 + 非空标题」
//! 在所有顶层窗口里找它（最小化或隐藏到托盘时也能找到），再恢复并置前。
//!
//! 多个任务标签同时存在时，只置前窗口会停在最后打开的那个标签；所以置前后
//! 还要切到通知对应的会话。WorkBuddy 主进程带 `--remote-debugging-port=9222`
//! （仅监听 127.0.0.1），这里用最小 WebSocket 客户端连它，在渲染进程派发官方
//! 深链事件 `workbuddy:internal-deeplink`（`workbuddy://chat/<会话ID>`）——
//! 与 WorkBuddy 自己任务通知的跳转路径一致，不依赖坐标/侧栏可见性。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::log::logf;

/// WorkBuddy 主进程的远程调试端口（只监听 127.0.0.1）
const CDP_ADDR: &str = "127.0.0.1:9222";

/// 取进程 exe 文件名（不含目录）。
unsafe fn exe_name(pid: u32) -> Option<String> {
    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 520];
    let mut n = buf.len() as u32;
    let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
    let _ = CloseHandle(h);
    r.ok()?;
    let full = String::from_utf16_lossy(&buf[..n as usize]);
    Some(full.rsplit(['\\', '/']).next().unwrap_or("").to_string())
}

/// 枚举回调：找标题为 `WorkBuddy` 的主窗口；没有精确命中时退而取第一个
/// 「进程名含 workbuddy、类名 Chrome_WidgetWin_1、标题非空」的窗口。
/// 结果 `(hwnd, pid, exact)`；pid 供取主进程启动时刻用。
unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let st = &mut *(lparam.0 as *mut (HWND, u32, bool));
    let mut cbuf = [0u16; 64];
    let cn = GetClassNameW(hwnd, &mut cbuf);
    if cn <= 0 {
        return BOOL(1);
    }
    if String::from_utf16_lossy(&cbuf[..cn as usize]) != "Chrome_WidgetWin_1" {
        return BOOL(1);
    }
    let mut tbuf = [0u16; 256];
    let tn = GetWindowTextW(hwnd, &mut tbuf);
    if tn <= 0 {
        return BOOL(1);
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let Some(exe) = exe_name(pid) else {
        return BOOL(1);
    };
    let low = exe.to_ascii_lowercase();
    // 排除桌宠自己（workbuddy-pet / wb-pet）
    if !low.contains("workbuddy") || low.contains("pet") {
        return BOOL(1);
    }
    let exact = String::from_utf16_lossy(&tbuf[..tn as usize]).eq_ignore_ascii_case("workbuddy");
    if exact {
        st.0 = hwnd;
        st.1 = pid;
        st.2 = true;
        return BOOL(0); // 精确命中，提前结束枚举
    }
    if st.0.0.is_null() {
        st.0 = hwnd;
        st.1 = pid;
    }
    BOOL(1)
}

/// 本次 WorkBuddy 运行的主进程启动时刻（Unix ms）；WorkBuddy 没开或取不到返回 None。
///
/// 判活用途：`sessions.updated_at` 是「本轮开跑时刻」，长命令跑十几分钟也不会再刷新；
/// 只要它不早于本次进程启动时刻，就说明这行属于当前这次运行（任务确实在跑），
/// 不是崩溃残留的幽灵行——幽灵行来自上一次进程，updated_at 必然早于本次启动时刻。
/// `WORKBUDDY_PET_WB_START_MS` 可覆盖（隔离自测用）。
pub(crate) fn workbuddy_start_ms() -> Option<i64> {
    if let Ok(v) = std::env::var("WORKBUDDY_PET_WB_START_MS") {
        return v.parse::<i64>().ok().filter(|x| *x > 0);
    }
    unsafe {
        let mut st: (HWND, u32, bool) = (HWND::default(), 0, false);
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut st as *mut _ as isize));
        if st.1 == 0 {
            return None;
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, st.1).ok()?;
        let mut c = FILETIME::default();
        let mut e = FILETIME::default();
        let mut k = FILETIME::default();
        let mut u = FILETIME::default();
        let r = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u);
        let _ = CloseHandle(h);
        r.ok()?;
        let ft = ((c.dwHighDateTime as u64) << 32) | c.dwLowDateTime as u64;
        // FILETIME 100ns 计数 → Unix ms（与 platform::now_ms 同一换算）
        let ms = (ft / 10_000) as i64 - 11_644_473_600_000;
        (ms > 0).then_some(ms)
    }
}

/// 把 WorkBuddy 主窗口恢复并置前；`session_id` 非空时再切到该会话标签。
/// 返回是否确实把窗口切到了前台（用于日志/自测）。
pub(crate) fn activate_workbuddy(session_id: &str) -> bool {
    let ok = unsafe {
        let mut st: (HWND, u32, bool) = (HWND::default(), 0, false);
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut st as *mut _ as isize));
        let hwnd = st.0;
        if hwnd.0.is_null() {
            logf("notify-click: 未找到 WorkBuddy 主窗口");
            return false;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        } else if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
        let fg = GetForegroundWindow();
        if fg == hwnd {
            let _ = BringWindowToTop(hwnd);
            logf("notify-click: WorkBuddy 窗口已在最前");
            true
        } else {
            // 前台锁：把本线程输入队列临时挂到当前前台线程上，SetForegroundWindow 才放行
            let cur_tid = GetCurrentThreadId();
            let fg_tid = if !fg.0.is_null() { GetWindowThreadProcessId(fg, None) } else { 0 };
            let attached = fg_tid != 0 && fg_tid != cur_tid
                && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            if attached {
                let _ = AttachThreadInput(cur_tid, fg_tid, false);
            }
            if GetForegroundWindow() != hwnd {
                // 仍被前台锁挡住：轻敲一次 Alt 解除锁定后再置前，最后用 SwitchToThisWindow 兜底
                keybd_event(VK_MENU.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
                keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
                let _ = SetForegroundWindow(hwnd);
                if GetForegroundWindow() != hwnd {
                    SwitchToThisWindow(hwnd, true);
                }
            }
            let ok = GetForegroundWindow() == hwnd;
            logf(&format!(
                "notify-click: 切回 WorkBuddy 窗口{}",
                if ok { "成功" } else { "失败" }
            ));
            ok
        }
    };

    // 多个任务标签时只置前窗口会停在最后打开的那个标签 ⇒ 切到通知对应的会话
    if !session_id.is_empty() {
        let short: String = session_id.chars().take(8).collect();
        match cdp_open_chat(session_id) {
            Ok(()) => logf(&format!("notify-click: 已切换到任务标签（会话 {short}…）")),
            Err(e) => logf(&format!(
                "notify-click: 切换任务标签失败（{e}），仅置前窗口（会话 {short}…）"
            )),
        }
    }
    ok
}

/* ============================ CDP（最小 WebSocket 客户端） ============================ */

fn io_err(what: &str, e: std::io::Error) -> String {
    format!("{what}: {e}")
}

fn find_sub(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// `GET /json/list` 取第一个 page 目标的 WebSocket 路径（如 `/devtools/page/xxxx`）。
fn cdp_page_ws_path() -> Result<String, String> {
    let mut s = TcpStream::connect_timeout(
        &CDP_ADDR.parse().map_err(|_| "地址无效".to_string())?,
        Duration::from_millis(400),
    )
    .map_err(|e| io_err("连 CDP 端口失败", e))?;
    let _ = s.set_read_timeout(Some(Duration::from_millis(800)));
    let _ = s.set_write_timeout(Some(Duration::from_millis(800)));
    s.write_all(b"GET /json/list HTTP/1.1\r\nHost: 127.0.0.1:9222\r\nConnection: close\r\n\r\n")
        .map_err(|e| io_err("请求 /json/list 失败", e))?;
    // 读响应：头 + Content-Length 或直到对端关闭
    let mut buf: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 4096];
    let deadline = Instant::now() + Duration::from_millis(1200);
    loop {
        match s.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(hend) = find_sub(&buf, b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..hend]);
                    let cl = head.lines().find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.eq_ignore_ascii_case("content-length") {
                            v.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    });
                    if let Some(cl) = cl {
                        if buf.len() >= hend + 4 + cl {
                            break;
                        }
                    }
                }
                if Instant::now() > deadline || buf.len() > 512 * 1024 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let hend = find_sub(&buf, b"\r\n\r\n").ok_or_else(|| "CDP 响应不完整".to_string())?;
    let body = &buf[hend + 4..];
    let v: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| format!("解析 /json/list 失败: {e}"))?;
    let arr = v.as_array().ok_or_else(|| "CDP 目标列表为空".to_string())?;
    let page = arr
        .iter()
        .find(|t| t.get("type").and_then(|x| x.as_str()) == Some("page"))
        .or_else(|| arr.first())
        .ok_or_else(|| "没有可用的页面目标".to_string())?;
    let ws_url = page
        .get("webSocketDebuggerUrl")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "页面没有调试地址".to_string())?;
    let path = ws_url
        .split_once("://")
        .and_then(|(_, rest)| rest.find('/').map(|i| &rest[i..]))
        .ok_or_else(|| "调试地址格式异常".to_string())?;
    Ok(path.to_string())
}

/// 连上渲染进程的 WebSocket 并发送 `Runtime.evaluate`，派发官方深链事件切会话。
fn cdp_open_chat(session_id: &str) -> Result<(), String> {
    // 会话 ID 是数据库里的 UUID；只放行安全字符，避免拼进 JS 出问题
    if session_id.is_empty() || !session_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("会话 ID 异常".to_string());
    }
    let path = cdp_page_ws_path()?;
    let mut ws = TcpStream::connect_timeout(
        &CDP_ADDR.parse().map_err(|_| "地址无效".to_string())?,
        Duration::from_millis(400),
    )
    .map_err(|e| io_err("连 CDP WebSocket 失败", e))?;
    let _ = ws.set_read_timeout(Some(Duration::from_millis(1500)));
    let _ = ws.set_write_timeout(Some(Duration::from_millis(1000)));
    // WebSocket 握手（本地回环用固定 Key 即可）
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:9222\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    ws.write_all(req.as_bytes()).map_err(|e| io_err("WS 握手发送失败", e))?;
    // 读到握手响应头结束；多读的字节可能已是帧数据
    let mut inbox: Vec<u8> = Vec::new();
    let mut tmp = [0u8; 1024];
    let hend = loop {
        if let Some(i) = find_sub(&inbox, b"\r\n\r\n") {
            break i;
        }
        let n = ws.read(&mut tmp).map_err(|e| io_err("WS 握手读取失败", e))?;
        if n == 0 {
            return Err("WS 握手被关闭".to_string());
        }
        inbox.extend_from_slice(&tmp[..n]);
        if inbox.len() > 8192 {
            return Err("WS 握手响应异常".to_string());
        }
    };
    let head = String::from_utf8_lossy(&inbox[..hend]);
    let status_ok = head.lines().next().map(|l| l.contains(" 101 ")).unwrap_or(false);
    if !status_ok {
        return Err(format!("WS 握手失败（{}）", head.lines().next().unwrap_or("")));
    }
    let mut pending: Vec<u8> = inbox[hend + 4..].to_vec();

    // 在渲染进程派发 WorkBuddy 官方深链事件（等价于点 WorkBuddy 自己的任务通知）
    let js = format!(
        "(function(){{try{{window.dispatchEvent(new CustomEvent('workbuddy:internal-deeplink',{{detail:{{url:'workbuddy://chat/{session_id}'}}}}));return 'ok';}}catch(e){{return 'err:'+e;}}}})()"
    );
    let msg = serde_json::json!({
        "id": 1,
        "method": "Runtime.evaluate",
        "params": { "expression": js, "returnByValue": true }
    })
    .to_string();
    write_ws_frame(&mut ws, 0x1, msg.as_bytes())?;

    // 读帧直到收到 id=1 的响应（期间可能夹杂事件帧）
    let deadline = Instant::now() + Duration::from_millis(1500);
    let mut text: Vec<u8> = Vec::new();
    loop {
        let (fin, opcode, payload) = read_ws_frame(&mut ws, &mut pending)?;
        match opcode {
            0x1 => {
                text.clear();
                text.extend_from_slice(&payload);
            }
            0x0 => text.extend_from_slice(&payload),
            0x8 => return Err("CDP 已断开".to_string()),
            _ => continue, // ping/pong 等忽略
        }
        if fin && !text.is_empty() {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&text) {
                if v.get("id").and_then(|x| x.as_i64()) == Some(1) {
                    if let Some(err) = v.get("error") {
                        return Err(format!("CDP 返回错误: {err}"));
                    }
                    let res = v.get("result");
                    if res.and_then(|r| r.get("exceptionDetails")).is_some() {
                        return Err("渲染进程执行异常".to_string());
                    }
                    let val = res
                        .and_then(|r| r.pointer("/result/value"))
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    if val == "ok" {
                        return Ok(());
                    }
                    return Err(format!("深链事件派发结果: {val}"));
                }
            }
            text.clear();
        }
        if Instant::now() > deadline {
            return Err("等待 CDP 响应超时".to_string());
        }
    }
}

/// 客户端 → 服务端帧（必须掩码）
fn write_ws_frame(ws: &mut TcpStream, opcode: u8, payload: &[u8]) -> Result<(), String> {
    let mut f: Vec<u8> = Vec::with_capacity(payload.len() + 14);
    f.push(0x80 | (opcode & 0x0f));
    let len = payload.len();
    if len < 126 {
        f.push(0x80 | len as u8);
    } else if len <= 0xFFFF {
        f.push(0x80 | 126);
        f.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        f.push(0x80 | 127);
        f.extend_from_slice(&(len as u64).to_be_bytes());
    }
    let mask = [0x27u8, 0x5a, 0x91, 0xc3];
    f.extend_from_slice(&mask);
    f.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    ws.write_all(&f).map_err(|e| io_err("WS 发送失败", e))
}

/// 读一个完整帧（处理 `pending` 里握手多读的字节；服务端帧通常不带掩码）
fn read_ws_frame(ws: &mut TcpStream, pending: &mut Vec<u8>) -> Result<(bool, u8, Vec<u8>), String> {
    fn take(ws: &mut TcpStream, pending: &mut Vec<u8>, n: usize) -> Result<Vec<u8>, String> {
        let mut tmp = [0u8; 4096];
        while pending.len() < n {
            let got = ws.read(&mut tmp).map_err(|e| io_err("WS 读取失败", e))?;
            if got == 0 {
                return Err("WS 连接已关闭".to_string());
            }
            pending.extend_from_slice(&tmp[..got]);
        }
        let out = pending[..n].to_vec();
        pending.drain(..n);
        Ok(out)
    }
    let h = take(ws, pending, 2)?;
    let fin = (h[0] & 0x80) != 0;
    let opcode = h[0] & 0x0f;
    let masked = (h[1] & 0x80) != 0;
    let mut len = (h[1] & 0x7f) as usize;
    if len == 126 {
        let b = take(ws, pending, 2)?;
        len = u16::from_be_bytes([b[0], b[1]]) as usize;
    } else if len == 127 {
        let b = take(ws, pending, 8)?;
        len = u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as usize;
    }
    if len > 1024 * 1024 {
        return Err("WS 帧过大".to_string());
    }
    let key = if masked { Some(take(ws, pending, 4)?) } else { None };
    let mut body = take(ws, pending, len)?;
    if let Some(k) = key {
        for (i, b) in body.iter_mut().enumerate() {
            *b ^= k[i % 4];
        }
    }
    Ok((fin, opcode, body))
}
