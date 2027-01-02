//! WinRT 系统通知（Toast）。
//!
//! 背景：WinRust（第三方任务栏/通知外壳）会拦截 `Shell_NotifyIcon` 的托盘气泡，改用
//! 自己的 `TrayBalloon` 卡片显示，但点击卡片时**不会**向应用回传
//! `NIN_BALLOONUSERCLICK(0x0405)`（v0.9.1 实测：点击只滚展长文本）。于是走系统通知渠道：
//! WinRust 用 `UserNotificationListener` 读到 Toast 后当 App 卡片展示，点击时按 AUMID
//! 匹配目标窗口（本模块把 AUMID 定为 `wb-pet`，与 exe 名同 stem ⇒ WinRust 的 UniqueStem
//! 档唯一命中桌宠窗口）并置前；桌宠在 `wndproc` 的 `WM_ACTIVATE` 里识别这次外部激活，
//! 延迟约 280ms 后切回 WorkBuddy 对应任务标签。
//!
//! 原生任务栏（没有 WinRust）下通知仍走托盘气泡（点击有 0x0405 回调），本模块不参与。

use windows::core::{HSTRING, PCWSTR};
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, IsWindowVisible};

use super::*;
use windows::core::BOOL;

/// AppUserModelID：必须与 exe 名（`wb-pet.exe` 的 stem）一致 —— WinRust 点击 App 卡片时
/// 先按「exe 名 == AUMID」唯一匹配窗口并置前（notify_activate.rs 的 UniqueStem 档）。
pub(crate) const AUMID: &str = "wb-pet";
const AUMID_KEY: &str = "Software\\Classes\\AppUserModelId\\wb-pet";
const DISPLAY_NAME: &str = "鲸鱼娘桌宠";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn reg_set_sz(hkey: HKEY, name: &str, value: &str) {
    let wname = wide(name);
    let wval = wide(value);
    unsafe {
        let bytes = std::slice::from_raw_parts(wval.as_ptr() as *const u8, wval.len() * 2);
        let _ = RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), None, REG_SZ, Some(bytes));
    }
}

/// 注册 AUMID 到 `HKCU\Software\Classes\AppUserModelId\wb-pet`（DisplayName / IconUri）。
/// 每次启动覆盖写，幂等；失败不影响主流程（发 Toast 时若缺注册会回退托盘气泡）。
pub(crate) fn register_aumid() {
    unsafe {
        let sub = wide(AUMID_KEY);
        let mut hkey = HKEY::default();
        let r = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        );
        if r != ERROR_SUCCESS {
            return;
        }
        reg_set_sz(hkey, "DisplayName", DISPLAY_NAME);
        if let Ok(exe) = std::env::current_exe() {
            reg_set_sz(hkey, "IconUri", &exe.to_string_lossy());
        }
        let _ = RegCloseKey(hkey);
    }
}

/// 是否处于 WinRust 外壳环境：存在 WinRust topbar 的可见窗口（类名 `topbar*`，实测主窗 `topbar`）。
/// `WORKBUDDY_PET_WINRUST=1/0` 可强制开关（调试 / 自测用）。
pub(crate) fn winrust_active() -> bool {
    if let Ok(v) = std::env::var("WORKBUDDY_PET_WINRUST") {
        match v.as_str() {
            "1" => return true,
            "0" => return false,
            _ => {}
        }
    }
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let found = &mut *(lp.0 as *mut bool);
        let mut buf = [0u16; 64];
        let n = GetClassNameW(h, &mut buf);
        if n > 0 {
            let cls = String::from_utf16_lossy(&buf[..n as usize]);
            if cls.starts_with("topbar") && IsWindowVisible(h).as_bool() {
                *found = true;
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut found = false;
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut found as *mut bool as isize));
    }
    found
}

fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            _ => o.push(c),
        }
    }
    o
}

/// 发一条 WinRT Toast（ToastText02：标题 + 正文）。成功返回 true。
pub(crate) fn show_toast(title: &str, body: &str) -> bool {
    unsafe {
        // 首次使用 WinRT 需初始化；S_FALSE（已初始化）为 Ok；已是 STA（RPC_E_CHANGED_MODE）也继续
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
        let xml = format!(
            "<toast><visual><binding template=\"ToastText02\"><text id=\"1\">{}</text><text id=\"2\">{}</text></binding></visual></toast>",
            xml_escape(title),
            xml_escape(body)
        );
        let doc = match XmlDocument::new() {
            Ok(d) => d,
            Err(_) => return false,
        };
        if doc.LoadXml(&HSTRING::from(xml)).is_err() {
            return false;
        }
        let toast = match ToastNotification::CreateToastNotification(&doc) {
            Ok(t) => t,
            Err(_) => return false,
        };
        let notifier = match ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID)) {
            Ok(n) => n,
            Err(_) => return false,
        };
        notifier.Show(&toast).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_escape_covers_special_chars() {
        assert_eq!(xml_escape("a&b<c>d\"e'f"), "a&amp;b&lt;c&gt;d&quot;e&apos;f");
        assert_eq!(xml_escape("任务完成啦 ✅"), "任务完成啦 ✅");
    }

    #[test]
    fn aumid_matches_exe_stem_for_winrust_unique_match() {
        // WinRust 按「exe 名 stem == AUMID」唯一匹配窗口；改 AUMID 前必须同步改 Cargo 的 bin 名
        let stem = "wb-pet";
        assert_eq!(AUMID, stem);
    }
}
