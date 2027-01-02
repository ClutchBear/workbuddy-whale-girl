//! 应用层：窗口、输入、调度与绘制入口。
//!
//! 分工：
//!
//! | 文件 | 职责 |
//! |---|---|
//! | `boot.rs`     | 进程启动（单实例 / 建窗 / 起线程）与开场、跨日 |
//! | `sample.rs`   | 只读采样 WorkBuddy 的 SQLite 会话库 |
//! | `speech.rs`   | 气泡打字机、台词库挑选、姿势与情绪切换 |
//! | `events.rs`   | 业务事件 → 成长值 / 任务 / 成就 / 主动行为 |
//! | `fx.rs`       | 粒子与头顶大表情 |
//! | `interact.rs` | 点击吉祥物、菜单命令、键盘与文本编辑 |
//! | `pointer.rs`  | 拖动、甩动惯性、右键点击分发、窗口显隐 |
//! | `tick.rs`     | 主循环：状态机推进与各项定时 |
//! | `paint.rs`    | 重绘、贴屏（UpdateLayeredWindow）、列表页滚动上限 |
//! | `physics.rs`  | 速度采样、缓动、松手回弹 |
//! | `wndproc.rs`  | 窗口过程与消息分发（含同线程重入守卫） |
//!
//! `App` 的字段保持扁平：各子模块都是它的**后代模块**，天然可访问私有字段，
//! 不必给 71 个字段逐个加 `pub`。子模块统一 `use super::*;` 即可拿到全部名字。

#![allow(unused_imports)]

mod boot;
mod events;
mod fx;
mod game;
mod interact;
mod notify;
mod paint;
mod physics;
mod pointer;
mod sample;
mod speech;
mod tick;
mod wndproc;

pub(crate) use boot::*;
pub(crate) use events::*;
pub(crate) use fx::*;
pub(crate) use game::*;
pub(crate) use interact::*;
pub(crate) use notify::*;
pub(crate) use paint::*;
pub(crate) use physics::*;
pub(crate) use pointer::*;
pub(crate) use sample::*;
pub(crate) use speech::*;
pub(crate) use tick::*;
pub(crate) use wndproc::*;

use std::sync::{Mutex, OnceLock};

use crate::assets;
use crate::core;
use crate::core::{Event, Rng, Signals};
use crate::data;
use crate::log::*;
use crate::platform::*;
use crate::render;
use crate::render::{Canvas, HitRect, Page, Particle, Theme, WIN_H, WIN_W};
use crate::state;
use crate::state::AppState;
use crate::weather;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub(crate) const CLASS: PCWSTR = w!("WorkBuddyPetNative");
pub(crate) const WM_STATUS_UPDATE: u32 = 0x8000 + 1; // WM_APP + 1
const WM_TEST_DONE: u32 = 0x8000 + 4; // 测试连接后台线程完成（0x8002 已被 WM_TRAY 占用）
const WM_WEATHER_DONE: u32 = 0x8000 + 3; // 定时天气刷新后台线程完成
const WM_UPDATE_DONE: u32 = 0x8000 + 5; // 检查更新后台线程完成

/// 「测试连接」后台线程的结果槽（UI 线程收 WM_TEST_DONE 后取走）
static TEST_OUT: std::sync::Mutex<Option<Result<String, String>>> = std::sync::Mutex::new(None);
/// 定时天气刷新后台线程的结果槽
pub(crate) static WX_OUT: std::sync::Mutex<Option<crate::weather::Weather>> = std::sync::Mutex::new(None);

/// 检查更新的结果（自动/手动共用；bool = 是否手动触发）
#[derive(Clone)]
pub(crate) enum UpdateCheck {
    Newer(String),
    Latest(String),
    Failed(String),
}
pub(crate) static UPDATE_OUT: std::sync::Mutex<Option<(UpdateCheck, bool)>> = std::sync::Mutex::new(None);

pub(crate) const POLL_MS: u64 = 1500;
/// 心跳超过这个时长没更新就判为悬挂（崩溃残留的 working 记录）
pub(crate) const STALE_MS: i64 = 10 * 60_000;
/// Hook 心跳（PreToolUse）在这么久内出现过 ⇒ 该会话仍在干活（DB updated_at 在长任务里
/// 不一定刷新，不能只靠它判活）；桥侧全局 30s 节流，多会话时单个会话可能 >60s 才轮到一次
pub(crate) const HOOK_ALIVE_MS: i64 = 120_000;

/* ============================ 应用状态 ============================ */

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Editing {
    None,
    City,
}

pub(crate) struct App {
    hwnd: HWND,
    canvas: Canvas,
    hits: Vec<HitRect>,
    scale: f32,
    st: AppState,
    rng: Rng,

    status: Status,
    prev_working: i32,
    prev: core::PrevState,
    state_name: &'static str,

    pose: String,
    /// 当前实际画出来的姿势（换装动画的目标态，对齐原版 layerState）
    shown_pose: String,
    /// 换装两段动画（原版 motion-hide swap：下压 140ms → 换图 → 弹起 480ms）
    swap: Option<Swap>,
    /// 临时情绪立绘 (姿势, 到期, animate)——animate=false 时切姿势不播动画
    /// （对齐原版 showMood(kind,duration,animate)，feed/poke/praise/star 不传 animate）
    mood: Option<(String, i64, bool)>,
    /// 待机微动作 (0=hop 1=squint, 开始时刻)，对齐原版 18-28s 随机
    micro: Option<(u8, i64)>,
    next_micro_at: i64,
    /// 点击 react 弹跳（原版 dsh-whale-react，每次点击必播）
    react_at: i64,
    /// 三连击一次性旋转（原版 dsh-whale-spin 850ms，非持续自转）
    spin_at: i64,
    /// 头顶大表情 burst（原版 burst("🍰") 等，wm-burst 900ms）
    bursts: Vec<(u32, i64)>,
    boot_at: i64,
    bubble: (String, i64),
    // 对齐原版打字机气泡：.0 全文 / .1 气泡到期（开播 +4500ms）
    bubble_shown: usize,        // 已逐字显示的字符数（按 char 计，中文安全）
    bubble_next_char_at: i64,   // 下一字揭示时刻
    bubble_pending: String,     // 打字中来新台词：先补全当前句，160ms 后播这条
    bubble_pending_at: i64,
    particles: Vec<Particle>,

    page: Page,
    scroll: i32,
    focus_row: i32,
    editing: Editing,
    edit_buf: String,

    dragging: bool,
    moved: bool,
    drag_origin: POINT,
    win_origin: POINT,
    drag_angle: f32,
    pos_samples: Vec<(i32, i32, i64)>,
    inertia: (f32, f32, f32),

    weather: Option<weather::Weather>,
    fx_t: f32,
    cursor_cell: usize,

    busy_since: i64,
    stuck_since: i64,
    away_at: i64,
    proactive_last: i64,
    next_chat_at: i64,
    next_action_at: i64,
    next_weather_at: i64,
    /// 定时刷新已在后台线程跑（防重复 spawn）
    weather_busy: bool,
    next_save_at: i64,
    last_redraw_at: i64,
    tray_sig: String,
    last_click_at: i64,
    // 对齐原版 patMascot 的连击/节流状态
    pat_history: Vec<i64>,
    last_triple_at: i64,
    celebrate_until: i64,
    last_pat_at: i64,
    last_pat_speech_at: i64,
    // 对齐原版 applyReleasePhysics：拖动最后事件的位移(px) 与松手动画
    drag_last: (i32, i32),
    drag_last_delta: (i32, i32),
    released: bool,
    move_dbg_n: u32,
    release_squash: Option<(i64, i64)>, // 轻放 squash 回弹 (开始时刻, 时长ms=300)
    angle_anim: Option<(f32, i64, i64)>, // (起始角度, 开始时刻, 时长ms)
    // 气泡 pop（出现 220ms）与 out（消失前 200ms 淡出），对齐原版 wm-pop / dsh-whale-out
    bubble_pop_at: i64,
    bubble_out_at: i64,
    click_count: i32,
    timer_count: u64,
    visible: bool,
    last_day: String,

    // Hook 通知事件消费（notify.rs）：目录扫描时刻 / 已处理文件名 / 上次弹出时刻 / 同会话节流
    evt_last_scan: i64,
    evt_seen: Vec<String>,
    evt_last_fire: i64,
    evt_session_at: Vec<(String, i64)>,
    /// 心跳事件里的会话前缀 → 最近一次活动时刻（判活：DB updated_at 不可靠时兜底）
    evt_sess_active: Vec<(String, i64)>,
    // 静默挂起看门狗（notify.rs）：最后一次 PreToolUse 心跳时刻 / 本轮是否已提示
    evt_activity_at: i64,
    evt_stall_warned: bool,
    // 待审批兜底（notify.rs 日志尾随）：扫描时刻 / 进入 waiting_for_permission 的时刻(0=未等待) / 上次提示时刻
    evt_perm_scan: i64,
    evt_perm_since: i64,
    evt_perm_last_fire: i64,
    /// 待审批期间：上次（重）弹托盘通知的时刻 / 等待中的会话前缀 / 托盘正文（会话标题）
    evt_perm_toast_at: i64,
    evt_perm_sess: String,
    evt_perm_body: String,
    /// 最近一次托盘通知对应的完整会话 ID；点通知时据此切回对应任务标签
    notify_click_sid: String,
    /// 最近一次在 WinRust 环境下发出系统通知的时刻（其卡片被点击时 WinRust 会置前桌宠窗口，据此识别）
    winrust_toast_at: i64,
    /// WinRust 置前桌宠窗口后延迟切回 WorkBuddy 的时刻（0 = 无待处理）
    notify_switch_at: i64,
    /// 编辑态点击宠物放行自身激活的时刻（用于排除「点了通知」的误判）
    self_activate_at: i64,

    /// 下次自动检查更新的时刻（启动后延迟 + 每 24h）
    next_update_at: i64,
    update_busy: bool,
    /// 已提示过的新版本号（同一版本不重复气泡）
    update_notified: String,
}

pub(crate) static APP: OnceLock<Mutex<App>> = OnceLock::new();

/// App 里全是本窗口的句柄，只在创建窗口的那个线程上用；
/// 静态量要求 Send，这里明确声明（HWND / HDC 是裸指针，编译器推不出来）。
unsafe impl Send for App {}

thread_local! {
    static WND_PROC_IN: std::cell::Cell<bool> = std::cell::Cell::new(false);
}
