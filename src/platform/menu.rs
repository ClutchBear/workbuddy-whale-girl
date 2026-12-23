//! 右键菜单：菜单项 id（`M_*`）与弹出逻辑。

#![allow(unused_imports)]

use super::*;

/* 菜单命令 id（4/5/6 原为小游戏×2 与成长面板，已从菜单移除，编号不再复用） */
pub(crate) const M_FEED: usize = 1;
pub(crate) const M_POKE: usize = 2;
pub(crate) const M_PRAISE: usize = 3;
pub(crate) const M_SETTINGS: usize = 7;
pub(crate) const M_HOME: usize = 8;
pub(crate) const M_QUIT: usize = 9;
pub(crate) const M_SHOW: usize = 10;
pub(crate) const M_HOOK_STATUS: usize = 11;
pub(crate) const M_TEST_NOTIFY: usize = 12;
pub(crate) const M_HOOK_INSTALL: usize = 13;
pub(crate) const M_HOOK_UNINSTALL: usize = 14;

/* ============================ 右键菜单 ============================ */

pub(crate) fn show_menu(hwnd: HWND, x: i32, y: i32) -> u32 {
    unsafe {
        let menu = match CreatePopupMenu() {
            Ok(m) => m,
            Err(_) => return 0,
        };
        let _ = AppendMenuW(menu, MF_STRING, M_FEED, w!("投喂小点心"));
        let _ = AppendMenuW(menu, MF_STRING, M_POKE, w!("戳一下"));
        let _ = AppendMenuW(menu, MF_STRING, M_PRAISE, w!("夸夸她"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, M_SETTINGS, w!("设置"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, M_HOOK_STATUS, w!("集成状态"));
        let _ = AppendMenuW(menu, MF_STRING, M_TEST_NOTIFY, w!("测试通知"));
        let _ = AppendMenuW(menu, MF_STRING, M_HOOK_INSTALL, w!("安装 Hook"));
        let _ = AppendMenuW(menu, MF_STRING, M_HOOK_UNINSTALL, w!("卸载 Hook"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, M_HOME, w!("回到原位"));
        let _ = AppendMenuW(menu, MF_STRING, M_SHOW, w!("隐藏 / 显示"));
        let _ = AppendMenuW(menu, MF_STRING, M_QUIT, w!("退出"));

        // 菜单要先拿到前台，否则 ESC / 点外部不会关闭（菜单残留挡下一次右键）。
        // 若激活失败（NOACTIVATE/TOPMOST 工具窗）也无妨：菜单仍能弹出，只是靠点选项关闭。
        let _ = SetForegroundWindow(hwnd);
        logf("menu: enter TrackPopupMenu");
        let r = TrackPopupMenu(menu, TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD, x, y, Some(0), hwnd, None);
        let r = r.0 as u32;
        logf(&format!("menu: TrackPopupMenu returned {r}"));
        let _ = DestroyMenu(menu);
        // MSDN KB135788：TrackPopupMenu 后补发 WM_NULL，防止菜单在无前台时残留
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        r
    }
}
