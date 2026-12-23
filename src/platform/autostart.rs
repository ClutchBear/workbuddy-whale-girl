//! 开机自启：写当前用户注册表 Run 键（HKCU，无需管理员权限）。
//!
//! 值名固定 `WorkBuddyPet`，值为带引号的当前 exe 路径。开关状态以注册表
//! 实际内容为准（启动时同步），避免用户手动删过 Run 项或移动过 exe 后
//! 界面显示与实际不符。

use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, REG_VALUE_TYPE,
};

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "WorkBuddyPet";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 读 Run 值（字符串）。不存在 / 读失败 → None
fn read_value() -> Option<String> {
    unsafe {
        let sub = wide(RUN_KEY);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr()), None, KEY_QUERY_VALUE, &mut hkey)
            != ERROR_SUCCESS
        {
            return None;
        }
        let name = wide(VALUE_NAME);
        let mut ty = REG_VALUE_TYPE::default();
        let mut len: u32 = 0;
        let r = RegQueryValueExW(hkey, PCWSTR(name.as_ptr()), None, Some(&mut ty), None, Some(&mut len));
        if r != ERROR_SUCCESS || len == 0 {
            let _ = RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u8; len as usize];
        let r = RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr()),
            Some(&mut len),
        );
        let _ = RegCloseKey(hkey);
        if r != ERROR_SUCCESS || ty != REG_SZ {
            return None;
        }
        let u16s: Vec<u16> = buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let end = u16s.iter().position(|&c| c == 0).unwrap_or(u16s.len());
        String::from_utf16(&u16s[..end]).ok()
    }
}

/// 注册表里的启动命令是否指向当前 exe（路径比较忽略大小写与引号）
pub(crate) fn is_enabled() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(cmd) = read_value() else {
        return false;
    };
    let cmd_path = cmd.trim().trim_matches('"');
    cmd_path.to_lowercase() == exe.to_string_lossy().to_lowercase()
}

/// 开 / 关开机自启。成功返回 Ok(())，失败返回可读错误原因。
pub(crate) fn set_enabled(on: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("取不到 exe 路径（{e}）"))?;
    unsafe {
        let sub = wide(RUN_KEY);
        let mut hkey = HKEY::default();
        let r = RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr()), None, KEY_SET_VALUE, &mut hkey);
        if r != ERROR_SUCCESS {
            return Err(format!("打开注册表 Run 键失败（错误码 {}）", r.0));
        }
        let name = wide(VALUE_NAME);
        let res = if on {
            let cmd = format!("\"{}\"", exe.to_string_lossy());
            let data = wide(&cmd);
            let bytes = std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
            let r = RegSetValueExW(hkey, PCWSTR(name.as_ptr()), None, REG_SZ, Some(bytes));
            if r == ERROR_SUCCESS {
                Ok(())
            } else {
                Err(format!("写注册表失败（错误码 {}）", r.0))
            }
        } else {
            let r = RegDeleteValueW(hkey, PCWSTR(name.as_ptr()));
            if r == ERROR_SUCCESS || r == ERROR_FILE_NOT_FOUND {
                Ok(())
            } else {
                Err(format!("删注册表值失败（错误码 {}）", r.0))
            }
        };
        let _ = RegCloseKey(hkey);
        res
    }
}
