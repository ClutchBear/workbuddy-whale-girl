//! 激活 WorkBuddy 主窗口：点击托盘通知（`NIN_BALLOONUSERCLICK`）后切回任务窗口。
//!
//! WorkBuddy 桌面版是 Electron 应用：主窗口属于 `WorkBuddy-app.exe`，顶层类名
//! `Chrome_WidgetWin_1`、标题 `WorkBuddy`。这里按「进程名 + 类名 + 非空标题」
//! 在所有顶层窗口里找它（最小化或隐藏到托盘时也能找到），再恢复并置前。

use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::log::logf;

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
unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let st = &mut *(lparam.0 as *mut (HWND, bool));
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
        st.1 = true;
        return BOOL(0); // 精确命中，提前结束枚举
    }
    if st.0.0.is_null() {
        st.0 = hwnd;
    }
    BOOL(1)
}

/// 把 WorkBuddy 主窗口恢复并置前。返回是否确实切了过去（用于日志/自测）。
pub(crate) fn activate_workbuddy() -> bool {
    unsafe {
        let mut st: (HWND, bool) = (HWND::default(), false);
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
            return true;
        }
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
}
