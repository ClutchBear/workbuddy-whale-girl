# ARCHITECTURE.md —— workbuddy-whale-girl 架构地图与 AI 维护指南

> 本文件是项目的**代码认知地图**与**修改入口索引**。
> `README.md` 讲「为什么这么设计 / 怎么跑起来 / 怎么用」（用户视角）；
> **本文件只回答两个问题：某个文件负责什么？想改 X 该动哪个文件？**
>
> 形态借鉴自同类项目 batbar 的 `ARCHITECTURE.md`（模块职责表 + 功能路由表 + 改代码铁律 + 考古区），
> 目的是让改动前不必通读全仓（`src/` 约 8.1k 行 Rust，截至 2026-12-23）。

---

## 1. 双进程架构（一图看全）

```
┌──────────────── WorkBuddy 宿主（外部）────────────────┐
│  任务结束 / 失败 / 待确认 / 每次工具调用              │
│  → 按 ~/.workbuddy/settings.json 的 hooks 拉起 bridge │
└───────────────────────┬──────────────────────────────┘
                        │ stdin JSON（只读枚举与 ID）
                        ▼
┌───────────── wb-pet-bridge.exe（短命进程，每次事件跑一次）─────────────┐
│  src/bin/bridge.rs（597 行，自包含：只用 serde_json + std）           │
│  ├── classify()   事件 → kind（completed/interrupted/failed/          │
│  │                awaiting_approval/activity）                       │
│  ├── 30s 节流     PreToolUse 心跳写 %LOCALAPPDATA%\wb-pet\.activity-stamp│
│  ├── write_event() tmp + rename 原子写 <ms>_<seq>_<pid>.json          │
│  └── --install-hook / --uninstall-hook / --hook-status / --test-notify│
└───────────────────────┬───────────────────────────────────────────────┘
                        │ 事件文件（仅枚举与截断 ID，无正文）
                        ▼
┌────────────────── wb-pet.exe（常驻主进程，单实例）───────────────────┐
│  src/main.rs → app::run()（boot.rs）                                 │
│  ├── UI 主线程   消息循环 + WM_TIMER(33ms) → tick() → redraw()       │
│  │               wndproc.rs 处理鼠标/键盘/托盘/自定义消息             │
│  ├── 采样线程    每 1.5s 只读 SQLite sessions → WM_STATUS_UPDATE     │
│  ├── 天气线程    每 10 分钟 + 「测试连接」→ WM_WEATHER_DONE / WM_TEST_DONE│
│  └── 预取线程    assets.rs 后台解码其余立绘（每 120ms 一张）          │
│                                                                      │
│  数据来源（互不干扰，各自有判据）：                                    │
│   ① WorkBuddy 会话库（只读）   → app/sample.rs（working_sessions → 判活）│
│   ② Hook 事件目录（每 250ms）  → app/notify.rs（气泡/立绘/托盘 + 看门狗）│
│   ③ 系统输入消息（鼠标/键盘）  → wndproc.rs → pointer.rs / interact.rs │
│   ④ Open-Meteo（可选，默认零联网）→ weather.rs（WinHTTP）             │
│   ⑤ 本地存档 whale-state.json  → state.rs（设置与运行状态）            │
│                                                                      │
│  分层：platform/*（Win32 原语，不认识 App）                            │
│        render.rs（Canvas + GDI 绘制）  core.rs（纯函数状态机）         │
│        app/*（编排：窗口、输入、调度、绘制入口）                       │
└──────────────────────────────────────────────────────────────────────┘
```

**为什么是两个进程**：bridge 由 WorkBuddy 宿主按 hook 配置**逐次拉起**，生命周期只有几十毫秒，不能依赖主程序在跑；两者只用事件文件解耦（不设端口、不走 IPC），bridge 挂了也不影响桌宠。
**为什么主进程是单进程**：分层窗口、GDI 绘制、托盘、SQLite 全在本机，不需要任何 IPC；拆进程只会多一层故障面。
**分层原则（改代码时守住）**：
- `platform/` 只碰 Win32，**不认识 `App`**；需要应用状态的逻辑一律留在 `app/`。
- `core.rs` 是纯函数状态机（输入上一状态 + 信号 + 时间 → 新状态），**不碰窗口、不碰存储**。
- `render.rs` 只负责把状态画进 Canvas，**不改状态**。
- 两个 bin 之间**不能共享模块**（项目没有 lib target）——bridge 保持自包含。

---

## 2. 模块认知地图（每个文件一句话职责）

> 行数为 2027-01-01 实测（`wc -l`），会随改动漂移，仅作规模参考。

### 2.1 入口与构建

| 文件 | 行数 | 唯一职责 | 关键约束 |
|---|---:|---|---|
| `src/main.rs` | 37 | 只做装配：`#![windows_subsystem = "windows"]` + `mod` 声明 + `fn main()` | 不放业务逻辑；模块依赖图写在文件头 |
| `build.rs` | 30 | 把 `tools/app.res`（exe 图标资源）传给链接器 | `app.res` 缺失只给 cargo 警告并降级为无图标 exe，**不编译 `.rc`** |
| `Cargo.toml` | — | 两个 `[[bin]]`：`workbuddy-pet` / `wb-pet-bridge`；release 开 `lto`、`opt-level="s"`、`strip` | 版本号是 CI label 的来源（推 tag 时用 tag 名） |

### 2.2 平台原语层 `src/platform/`（只依赖 Win32，不认识 App）

| 文件 | 行数 | 唯一职责 | 关键约束 |
|---|---:|---|---|
| `platform/mod.rs` | 87 | 时间 `now_ms`、显示器工作区 `work_area`、默认落点 `default_pos`、用默认浏览器打开链接 `open_url`（`ShellExecuteW`）、单实例互斥体等基础工具 | 业务代码里仍有直接 Win32 `unsafe` 块，下沉属下一档重构 |
| `platform/menu.rs` | 55 | 右键菜单 `show_menu` 与菜单项 id（`M_*`） | `TrackPopupMenu` 前 `SetForegroundWindow`、后 `PostMessage(WM_NULL)`；返回选中 id（0=取消） |
| `platform/autostart.rs` | 102 | 开机自启：读写 `HKCU\...\Run` 的 `WorkBuddyPet` 值（`is_enabled` / `set_enabled`） | 只写 HKCU（免管理员）；值带引号存当前 exe 路径；开关状态以注册表实际为准（`AppState::load` 同步） |
| `platform/tray.rs` | 143 | 托盘图标：`add_tray` / `update_tray` / `toast_tray`（`NIF_INFO`）/ 从 `assets/emoji/*.png` 生成 HICON | 只吃姿势名等纯参数；`WM_TRAY = 0x8002`；`TRAY_BALLOON_CLICK = 0x0405`（点通知气泡时 `WM_TRAY` 的 lParam） |
| `platform/toast.rs` | 164 | WinRT 系统通知：`register_aumid()` 写 `HKCU\Software\Classes\AppUserModelId\wb-pet`（DisplayName/IconUri）、`winrust_active()`（枚举可见 `topbar*` 窗口；`WORKBUDDY_PET_WINRUST=1/0` 强制）、`show_toast()`（`XmlDocument` + `ToastNotification` `ToastText02`） | AUMID 固定 `wb-pet`＝exe 名 stem（WinRust 的 UniqueStem 档按它唯一匹配桌宠窗口并置前）；仅在 WinRust 环境启用，发送失败回退托盘气泡 |
| `platform/focus.rs` | 404 | 激活 WorkBuddy 主窗口 `activate_workbuddy(session_id)`：枚举顶层窗找 `WorkBuddy-app.exe` 的 `Chrome_WidgetWin_1`（标题优先 `WorkBuddy`），最小化/隐藏则恢复，再 `AttachThreadInput`+`SetForegroundWindow` 置前；`session_id` 非空时再切到对应任务标签：最小 WebSocket 客户端连 `127.0.0.1:9222`（WorkBuddy 主进程的 `--remote-debugging-port`），`Runtime.evaluate` 派发 `workbuddy:internal-deeplink` 自定义事件（`workbuddy://chat/<会话ID>`）；另提供 `workbuddy_start_ms()`（同一枚举拿主窗口 pid → `GetProcessTimes` 取本次主进程启动时刻，判活用） | 点击托盘通知时调用；被前台锁挡住时 Alt 轻敲 + `SwitchToThisWindow` 兜底；找不到窗口只记日志 `notify-click: 未找到 WorkBuddy 主窗口`；CDP 失败只记 `notify-click: 切换任务标签失败（…），仅置前窗口`，不影响窗口置前；`WORKBUDDY_PET_WB_START_MS` 可覆盖启动时刻（隔离自测用） |

### 2.3 应用层 `src/app/`（App 定义在 `mod.rs`，子模块 `use super::*`）

| 文件 | 行数 | 唯一职责 | 关键约束 |
|---|---:|---|---|
| `app/mod.rs` | 237 | `App` 结构体（约 80 个字段，保持扁平）、消息常量、`APP: OnceLock<Mutex<App>>`、`UPDATE_OUT` 更新检查结果槽、重入守卫 `WND_PROC_IN` | 子模块是 `App` 定义处的后代模块，天然能访问私有字段，**不要给字段逐个加 `pub`** |
| `app/boot.rs` | 248 | `run()`：panic 钩子 → 单实例互斥体 → DPI 感知 → 资源/窗口/托盘 → 采样线程 + 33ms 定时器 → 消息循环；`on_startup` 开场问候与节日换装 | 互斥体句柄刻意不关闭（进程活着 = 持锁）；`WS_EX_LAYERED \| WS_EX_TOPMOST \| WS_EX_TOOLWINDOW`，**不加 `WS_EX_NOACTIVATE`** |
| `app/sample.rs` | 158 | 只读采样 `%USERPROFILE%\.workbuddy\workbuddy.db` 的 `sessions` 表 → `Status`（`working_sessions` 明细 / `working_active` / `wb_start_ms`）；`refresh_active(app, now)` 判活；`open_db_ro()` 供 notify 复用 | `SQLITE_OPEN_READ_ONLY`，连不上降级 `immutable=1`；**绝不写库**；`WORKBUDDY_DB` 可覆盖；判活 = 单条 working 会话满足任一：「DB `updated_at` 在 10 分钟内」/「该会话 2 分钟内（`HOOK_ALIVE_MS`）有 Hook 心跳」/「`updated_at` 不早于本次 WorkBuddy 主进程启动时刻（`wb_start_ms`，来自 `platform::workbuddy_start_ms`）」——长命令跑超过 10 分钟时 `updated_at`（本轮开跑时刻）不再刷新、执行期间也无工具调用心跳，第三路保证仍算工作态；崩溃残留的幽灵行来自上一次进程，`updated_at` 必早于本次启动仍被排除；**每日任务（`is_background_automation!=0` 或 cwd 末级「每日任务」）在采样时直接跳过**：不计数、不进 `working_sessions`、不当标题，对状态机完全不可见 |
| `app/notify.rs` | 779 | Hook 事件消费：每 250ms 扫事件目录 → 节流 → 气泡/立绘/托盘；静默挂起看门狗；待审批兜底（尾随 WorkBuddy 会话日志读 `WAITING_FOR_PERMISSION` / `from=waiting_for_permission`）；菜单「集成状态/测试通知/安装 Hook/卸载 Hook」的后端 | 只读事件文件的枚举与 ID；`processed/` 保留 50 条；看门狗每轮最多一次；托盘通知标题「鲸鱼娘 · <文案>」+ 正文会话标题（`lookup_session`）；每日任务会话跳过；日志轮转（`.old.log`）按新文件从末尾接入、不重放历史；`perm-wait` 关键行不受 TRACE 开关影响；待审批通知常驻（`keep_perm_wait`：气泡续期、`waiting` 立绘保持、托盘通知每 7 秒静音补弹），离开条件=日志离开行 / 同会话恢复活动 / 会话终态 / 15 分钟兜底；待审批托盘通知改为与任务完成同构——标题「鲸鱼娘 · 需要你确认一下 ⚠️」+ 正文当前任务名（`perm_task_name`：待确认会话标题 → 活跃 working 会话标题 → cwd → 短 ID）；`WORKBUDDY_PET_NOTIFY/TOAST/STALL_MS/LOGROOT` 可调；`activity` 事件按 `session_id` 记 `evt_sess_active` 供判活，终态事件（`completed`/`failed`/`interrupted`）把该会话移出 |
| `app/speech.rs` | 78 | 台词挑选、打字机气泡（`type_delay` / `start_typing`）、姿势与情绪切换（`set_pose` / `set_mood`）、换装动画状态 `Swap` | `set_bubble` 立即整句显示，`start_typing` 才逐字；换装两段 140ms + 480ms |
| `app/events.rs` | 60 | 养成事件入口（`apply_event` / `push_quest` / `check_usage_achievements` 已停用为空实现）+ **主动关怀** `maybe_proactive` | 养成三函数保留空实现，调用点无需改动；主动关怀仍生效 |
| `app/fx.rs` | 35 | 头顶大表情 `burst` 与粒子 `spawn_particles` | 粒子受 `settings.particles` 开关控制；burst 最多 6 个 |
| `app/interact.rs` | 261 | 点击吉祥物 `on_click_mascot`（分区 / 连击 / 庆祝）、`feed` / `poke` / `praise`、键盘 `on_key`、文本编辑 `commit_edit`、菜单命令 `on_command`、`bridge_cmd` | 菜单 id 到行为的唯一映射处；`bridge_cmd` 用 `CREATE_NO_WINDOW` 调同目录 bridge |
| `app/pointer.rs` | 265 | 点击命中区分发 `on_click_point`（设置页开关/输入框/页面跳转）、窗口显隐 `toggle_visible`、位置存档 `save_pos`、天气测试线程、检查更新 `spawn_update_check` / `apply_update_result` | 设置页新增开关要**同时**改 `render.rs` 的列表与这里的 `match`，缺一处点了没反应；更新检查后台线程 + `UPDATE_OUT` / `WM_UPDATE_DONE` 回填，手动必回显、自动仅首次发现新版气泡 |
| `app/game.rs` | 61 | 小游戏结算 `finish_game`（入口已移除，保留备用） | 无 UI 入口；`Page::Game` 已标 `dead_code` |
| `app/tick.rs` | 367 | 主循环 `tick`：气泡/粒子/情绪到期、状态机推进、工作开始/完成、待机大动作、主动关怀、天气定时、自动检查更新定时（`auto_update` 开时每 24h）、自动存档 | 33ms 一帧；只做轻量活，重活（网络/解码）甩后台线程；每日任务在采样层已过滤，状态机只见普通会话；`waiting`/`work-pat`/`work-ram` 心情可在 `tool` 状态盖过工作姿势；临时心情生效时不触发待机随机大动作；待确认期间（`evt_perm_since>0`）跳过状态机/完成/闲聊气泡 |
| `app/paint.rs` | 255 | `redraw`：按 `Page` 分派绘制、`present`（`UpdateLayeredWindow`）、`is_light`、`max_scroll` | 列表页固定浅色主题，宠物页跟随系统深浅色；重绘时重建 `hits` |
| `app/physics.rs` | 108 | 拖拽速度采样 `velocity`、惯性步进 `step_inertia`、松手回弹 `apply_release`、缓动函数 | 拖拽位移只记非零 delta（松手瞬间系统会补同位置 move） |
| `app/wndproc.rs` | 432 | 窗口过程：重入守卫 `wnd_proc`、消息分发 `wnd_proc_dispatch` / `wnd_proc_locked`、`show_menu_and_dispatch` | 任何 `on_command` / 模态菜单相关改动必读 §3.2 与铁律 8、9；`WM_TRAY`：左键显隐、右键菜单、`TRAY_BALLOON_CLICK` → 先取 `notify_click_sid` 再放 APP 锁，调 `activate_workbuddy(&sid)`；`WM_ACTIVATE`：WinRust 点击系统通知卡片后置前桌宠窗口的识别（`winrust_toast_at` 30 分钟内 + 排除 `self_activate_at` 编辑态自身激活）→ 置 `notify_switch_at=now+280ms`，`WM_TIMER` 到点放锁调 `activate_workbuddy(&sid)`；`WM_UPDATE_DONE` 消费更新检查结果 |

### 2.4 领域与数据层

| 文件 | 行数 | 唯一职责 | 关键约束 |
|---|---:|---|---|
| `src/render.rs` | 1363 | `Canvas`（32bpp DIB + 预乘 alpha 软光栅）、`Theme`、`Page` 枚举、宠物页/设置页/各列表页绘制、气泡覆盖层、输入框、天气特效；`#[cfg(test)]` 离屏渲染设置页「关于」分组测试 | **GDI 文字会清 alpha**：文字画完后在矩形内补 alpha 再统一预乘（`finish()`）；`Page::Achievements/Journal/Quests/Game` 已无入口 |
| `src/core.rs` | 1226 | 状态机与规则：`compute_state`、`Signals`、`pick_dialogue`、时间/节日/分时工具、`Rng`、`compute_growth` 等 | 纯函数、不碰窗口与存储；已停用的养成/任务/小游戏函数保留备用，文件头 `#![allow(dead_code)]` |
| `src/data.rs` | 853 | 台词库、任务/成就/称号等静态大表 | 由 `tools/gen-data.mjs` 从上游导出，日常**直接改本文件**；任务/成就/小游戏数据已不再使用 |
| `src/state.rs` | 256 | `AppState` 与 `Settings` 的 serde JSON 读写（`whale-state.json`）、默认值、`rel_time` | 读不到就用默认；`WORKBUDDY_PET_STATE` 可覆盖；旧字段（growth/quests/game）保留不读写；`Settings.auto_update` 用 `#[serde(default = "default_true")]` 默认开 |
| `src/assets.rs` | 146 | 立绘解码/缩放/缓存（目标 360px）与后台预取；emoji 加载 | 首屏 6 张同步解码，其余 120ms 一张；未解好先给透明占位 |
| `src/weather.rs` | 252 | Open-Meteo 客户端（WinHTTP，5s/10s 超时）：geocoding + forecast、`test_connection` | **城市留空 = 零联网**；失败一律静默；`REFRESH_MS = 10 分钟`；`https_get` / `to_wide` 供 `update.rs` 复用 |
| `src/update.rs` | 67 | 检查更新：GET `api.github.com/repos/ClutchBear/workbuddy-whale-girl/releases/latest` 取最新 tag（`check_latest`）、与编译版本 `CURRENT` 比较（`is_newer`）；常量 `REPO_URL` / `CHECK_MS` | 复用 `weather::https_get`（WinHTTP）；**只提示不自动下载替换 exe**；`is_newer` 按数字段比较、解析失败返回 false；单元测试覆盖版本比较 |
| `src/log.rs` | 42 | 日志：`logf`（受 `WORKBUDDY_PET_TRACE=1` 控制）、`logf_force` / `log_always`（强制） | 写 exe 同目录 `workbuddy-pet.log`；启动、panic、单实例退出走强制日志 |
| `src/bin/bridge.rs` | 597 | 见 §1 图；Hook stdin JSON → 事件文件；装卸 hook 与诊断子命令 | 恒退 0、stdout 为空；`#![windows_subsystem = "windows"]` 防闪黑窗；隐私字段不落盘 |

### 2.5 工具、测试与示例

| 文件 | 行数 | 唯一职责 | 关键约束 |
|---|---:|---|---|
| `tools/selftest_bridge.py` | 412 | bridge 离线自测：喂 JSON / 畸形输入 / 隔离副本装卸 hook（**258 项断言**） | 隔离目录 `%LOCALAPPDATA%\wb-pet\selftest\`，经 `WORKBUDDY_PET_EVENTS` / `WORKBUDDY_SETTINGS` 注入，不碰真实配置，跑完清理 |
| `tools/selftest_pet.py` | 366 | 隔离自测：假库驱动 idle / working / stale / error 四态 + 每日任务完全不影响（⑦⑧ 只有每日任务时保持空闲无日志；⑲⑳ 其他会话工作时每日任务开始/完成不触发任何动作）+ 待审批日志（含气泡常驻 / 托盘重弹 ⑪b⑪c）+ 多任务心跳判活 / 幽灵行（⑬~⑯）+ 长命令无心跳保持工作态（㉑㉒，用 `WORKBUDDY_PET_WB_START_MS` 固定启动时刻）+ 日志轮转不重放（⑰⑱） | 需停掉真实实例（单实例互斥体）；事件目录也隔离到 `_selftest/events`；夹具每次从根 `assets/` 复制到 `_selftest/assets/`；`make_db` 原地事务更新（不删库文件，避免采样线程读到空库误判完成）；③ 用 2 小时前的行当「上次运行残留」 |
| `tools/interact_test.py` | 189 | 真机交互测试：合成鼠标/键盘事件走系统输入队列（右键弹菜单、左键刷新、ESC 退出） | **不用** `SendMessage` 走后门，必须 `mouse_event` / `keybd_event` |
| `tools/menu_stability_test.py` | 171 | 右键菜单稳定性：连点 5 次都要弹出 `#32768` | 用 `WindowFromPoint` 选点 + 点击前二次确认（旧 `WM_NCHITTEST` 判据已过时） |
| `tools/make_icon.py` | 159 | 纯标准库绘制 512px 超采样 icon → 多档 ICO | 无 Pillow 依赖 |
| `tools/gen-data.mjs` | — | 从上游 `whale-moe-core.js` 导出 `src/data.rs` | 只在同步上游数据时用（Node） |
| `tools/app.rc` / `app.res` | — | exe 图标资源（`app.res` 已入库） | 改图标后需用 SDK 的 `rc.exe` 重新生成 `app.res`，`build.rs` 不代劳 |
| `tools/_patch1..4.py` | — | 历史遗留的一次性补丁脚本（写死旧路径 `D:\work\demo\...`） | **已失效，可删**；不要拿它当工具用 |
| `examples/gen_icon.rs` | — | 从 `dist/assets/idle-cute.webp` 生成 `tools/pet.ico` | `cargo run --release --example gen_icon` |
| `examples/alpha_check.rs` | — | 诊断立绘 alpha 通道 | 一次性诊断用 |
| `_selftest/` | — | 自测运行目录，整体不入库（假库/exe/日志/事件；夹具由自测脚本每次从根 `assets/` 复制） | 不入发布包 |
| `.github/workflows/build.yml` | — | CI：编译 → 组装 dist → 冒烟 → 手写 zip → 核对 → artifact；tag 触发 Release | 维护须知 4 条写在文件头注释里（纯 ASCII、UTF8 写 GITHUB_ENV、zip 正斜杠等） |
| `.github/dist-extra/` | — | 打进 zip 根目录的附加文件（`使用说明.txt`） | 整目录复制，避免中文文件名进 `run` 块正文 |

### 2.6 已停用 / 已移除模块（细节见 §8）

| 模块 | 现状 | 说明 |
|---|---|---|
| 成长与养成（任务/签到/成就/日记/羁绊数值） | **已停用**：设置页与右键菜单入口删除，后台推进改空实现 | `app/events.rs` 三个空函数；`Page::Achievements/Journal/Quests` 保留但无入口 |
| 小游戏（戳泡泡/接零食/成长面板） | **已移除入口**：右键菜单与设置页均无入口 | `app/game.rs`、`render.rs` 的 `GameView`、`core.rs` 的 `Game*`/`Catch*` 保留备用 |
| 单文件 `main.rs`（2531 行） | 已拆成模块树（提交 `4578e14`） | 不要再把逻辑堆回 `main.rs` |
| 临时 `PreToolUse` 抓包 hook | 已卸载，配置复原 | 抓包脚本在 `space/_tmp/hook-capture/`，不在本仓库 |

---

## 3. 运行模型

### 3.1 线程模型

| 线程 | 启动处 | 职责 | 约束 |
|---|---|---|---|
| **UI 主线程** | `boot.rs` 消息循环 | 窗口过程、`WM_TIMER`（33ms）→ `tick()` → 按需 `redraw()`、菜单模态循环、托盘刷新 | 所有 `App` 状态只在这里改（采样线程写 `status` 是唯一例外） |
| 采样线程 | `boot.rs` | 每 1500ms 调 `sample()` 写 `g.status`，然后 `PostMessage(WM_STATUS_UPDATE)` | 只读 SQLite；只写 `status` 一个字段 |
| 天气线程 | `tick.rs` 定时刷新 / `pointer.rs` 测试连接 | 调 `weather::current` / `test_connection`，结果放静态槽后 `PostMessage(WM_WEATHER_DONE / WM_TEST_DONE)` | 结果槽 `WX_OUT` / `TEST_OUT`；UI 线程收到消息再取走 |
| 预取线程 | `assets.rs` `start_prefetch` | 按 `priority_list()` 先同步 6 张，再每 120ms 解一张 | 只碰 `assets` 自己的缓存，不碰 `App` |
| bridge 进程 | 宿主按 hook 配置拉起 | 读 stdin → 写一个事件文件 → 退出 | 不常驻、无窗口、恒退 0 |

### 3.2 消息与重入守卫（改动前必读）

- **`APP` 是 `Mutex<App>`，同线程不可重入**。`wnd_proc` 用 `thread_local` 的 `WND_PROC_IN` 挡同步重入（如 `ReleaseCapture` 同步发 `WM_CAPTURECHANGED`），重入消息直接走 `DefWindowProcW`。
- **右键菜单是模态循环**：`TrackPopupMenu` 期间系统会继续投递 `WM_TIMER` 并重入 `wnd_proc`。所以 `show_menu_and_dispatch` 先**释放 `APP` 锁**、把 `WND_PROC_IN` 重置为 `false`，选完命令后**恢复 `true` 再持锁派发 `on_command`**——不恢复的话，`on_command` 里 `ShowWindow` / `SetWindowPos` 同步发消息重入时会二次 `lock()` 自死锁（隐藏/显示、回到原位实测挂死）。
- **宠物窗口右键与托盘图标右键共用 `show_menu_and_dispatch`**。曾漏掉托盘分支的派发（菜单能弹、点了没反应，提交 `af9bf81`），不要再分叉。
- **`WM_MOUSEACTIVATE` 返回 `MA_NOACTIVATE`（3）**（编辑态返回 `MA_ACTIVATE`）——本机实测对 TOPMOST 工具窗走激活舞步会死锁（AppHangB1）。
- **`WM_NCHITTEST`**：按 Canvas 对应像素 alpha `< 10` 返回 `HTTRANSPARENT(-1)` 实现点击穿透，其余返回 `HTCLIENT(1)` 手动拖拽；**不能用 `HTCAPTION`**（系统 `SC_MOVE` 依赖激活流程，同样死锁），也**不能加 `WS_EX_NOACTIVATE`**。
- **自定义消息编号**：`WM_STATUS_UPDATE = 0x8001`、`WM_TRAY = 0x8002`（托盘回调占用）、`WM_WEATHER_DONE = 0x8003`、`WM_TEST_DONE = 0x8004`。新增后台→UI 消息别撞 `0x8002`（提交 `a741161` 修过一处）。
- **托盘只在 `shown_pose|state_name` 变化时刷新**（`tray_sig`），否则 30fps 空转 `Shell_NotifyIcon`。
- **重绘节流**：有动画（粒子/换装/打字/拖拽/天气特效…）才按帧重绘，静止时 500ms 一次。

### 3.3 Agent 通知链路

```
宿主 hook → bridge（classify + 30s 节流 + 原子写）→ events/<ms>_<seq>_<pid>.json
  → notify.rs poll_events（250ms 扫描）
  → handle_event：kind → 姿势 / 气泡 / 托盘（节流：全局 2s、完成/中断 10s、同会话 30s）
  → 归档 processed/（保留 50 条）
```

- `kind=activity`（`PreToolUse` 心跳）**只记 `evt_activity_at`** 并按 `session_id` 记 `evt_sess_active`（判活用），不弹气泡、不占节流。
- 看门狗 `check_stalled`：`working_active > 0` 且距上次心跳超过阈值（默认 5 分钟，`WORKBUDDY_PET_STALL_MS` 可调）⇒ 弹一次「好像卡住了，要不要看一眼？⏳」+ `waiting` 立绘 + `NIIF_WARNING`，**每轮最多一次**（`Stop`/`StopFailure`/本轮结束复位）。
- `WORKBUDDY_PET_NOTIFY=0` 静音气泡与立绘切换；`WORKBUDDY_PET_TOAST=0` 只关托盘通知。
- 待审批兜底 `poll_perm_wait`（`notify.rs`）：WorkBuddy 桌面版「允许执行 Bash?」确认卡片只让会话状态机进入 `waiting_for_permission`，**不发任何 Hook**；这里每 300ms 尾随 `%USERPROFILE%\.workbuddy\logs\<date>\*.log`（最新两个日期目录），见到 `event=WAITING_FOR_PERMISSION` 弹「需要你确认一下 ⚠️」+ `waiting` 立绘 + `NIIF_WARNING`，见到 `from=waiting_for_permission` 清除；同会话恢复工具活动（`activity`）或收到该会话 `completed`/`failed`/`interrupted` 也清除；15 分钟兜底超时；**等待期间通知常驻**：`keep_perm_wait` 每帧续期气泡（被顶掉后过期即补回）、保持 `waiting` 立绘、每 7 秒以 `NIIF_NOSOUND` 静音重弹托盘通知（系统气球自己几秒就收，重弹保证「不自动消失」）；Hook 路 `awaiting_approval` 同样走这套常驻；`WORKBUDDY_PET_LOGROOT` 可覆盖日志根（隔离自测用）；等待期间 `tick` 跳过完成/状态机/闲聊气泡，避免「工作完成」台词盖掉提示。
- 托盘通知受系统总开关 `HKCU\...\PushNotifications\ToastEnabled` 控制，关掉时宠物侧日志**不会有任何报错**。

### 3.4 绘制链路

```
redraw() → Canvas::clear → 按 Page 分派绘制（draw_pet / draw_settings / …）并收集 hits
        → Canvas::finish（文字区补 alpha + 预乘）→ present()（UpdateLayeredWindow）
```

`WM_NCHITTEST` 读的也是同一块 Canvas 的 alpha，所以**穿透与可见画面永远一致**。

---

## 4. 功能路由直达表

> 想改什么 → 直接跳到对应文件。

| 目标 | 直达文件 | 备注 |
|---|---|---|
| **状态机 / 状态切换条件** | `core.rs` `compute_state` + `Signals`；调用在 `tick.rs` | `tick.rs` 里组装 `Signals`（`tool = working_active > 0`、`error = !db_ok`…） |
| **台词库 / 台词挑选** | `data.rs`（静态表）+ `core.rs` `pick_dialogue` | 改台词直接编辑 `data.rs`，不跑 Node |
| **工作/待机/睡觉/失败四态判定** | `app/sample.rs` `sample()` / `refresh_active()` + `platform/focus.rs` `workbuddy_start_ms()` + `app/mod.rs` `POLL_MS` / `STALE_MS` / `HOOK_ALIVE_MS` | 单条 working 会话：DB `updated_at` 在 10 分钟内，**或**该会话 2 分钟内无 Hook 心跳的空档里仍「属于本次 WorkBuddy 运行」（`updated_at >= 主进程启动时刻`），**或**有 Hook 心跳 ⇒ 活跃；三路都不满足才判悬挂；`working_active` 决定工作态 |
| **立绘姿势映射** | `core.rs` `pose_for_state` / `tool_pose`；`speech.rs` `set_pose` / `set_mood` | 换装动画在 `Swap`（140ms + 480ms） |
| **立绘资源加载/缓存/预取** | `assets.rs` | 目标尺寸 360px；未解好给透明占位；`assets/` 必须在 exe 同目录 |
| **气泡样式 / 打字机节奏 / 淡出** | `render.rs` `draw_bubble_overlay` + `speech.rs` `type_delay` + `tick.rs` 气泡到期逻辑 | pop 220ms、out 200ms；每第 5 字 130ms、标点 260ms |
| **粒子 / 头顶大表情** | `app/fx.rs` + `render.rs` 粒子绘制 | 粒子受 `settings.particles` 控制 |
| **点击分区（头/肚/尾）与连击** | `app/interact.rs` `on_click_mascot` + `core.rs` `hit_zone` | 三连 2s 滑动窗、2600ms 冷却、2200ms 庆祝期 |
| **投喂 / 戳 / 夸夸 的台词与表情** | `app/interact.rs` `feed` / `poke` / `praise` | 对应菜单 id `M_FEED/M_POKE/M_PRAISE` |
| **右键菜单项 / 顺序 / 文案** | `platform/menu.rs`（`M_*` 与 `AppendMenuW`）+ `app/interact.rs` `on_command` | 两边必须同步改；菜单 id 4/5/6 已弃用不复用 |
| **托盘图标 / 提示文案 / 托盘通知** | `platform/tray.rs`（`update_tray` / `tray_label` / `toast_tray`）+ `platform/toast.rs` + `app/notify.rs` `send_notify_toast` | 原生任务栏：`NIF_INFO` 托盘气泡，点击气泡（`TRAY_BALLOON_CLICK`）→ `platform/focus.rs` `activate_workbuddy(&notify_click_sid)`。WinRust 环境（`winrust_active`）：改发 WinRT 系统通知（AUMID `wb-pet`）；WinRust 点击卡片不回调 `0x0405`，而是置前桌宠窗口 → `wndproc` `WM_ACTIVATE` 延迟 280ms 调同一个 `activate_workbuddy`。`notify.rs` 弹通知时把会话完整 ID 存进 `notify_click_sid`（事件里只有 16 位前缀按 DB 反查）；标签跳转走 CDP 派发 `workbuddy://chat/<ID>` 深链事件 |
| **设置页开关项 / 分组 / 布局** | `render.rs` `draw_settings`（`groups` 数组：陪伴表现 / 系统 / 天气）+ `app/pointer.rs` 的 `match` | 两处都要改，缺一处开关点了没反应；`is_switch` 列表同步；新增分组后 `app/paint.rs` `max_scroll` 的内容底要重算 |
| **开机自启** | `platform/autostart.rs`（`is_enabled` / `set_enabled`）+ `state.rs` `Settings.autostart` + `pointer.rs` 的 `autostart` 分支 | 写 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 值 `WorkBuddyPet`；`AppState::load` 时用注册表实际状态覆盖存档值 |
| **设置项默认值 / 新增字段** | `state.rs` `Settings`（`Default` 实现） | **新字段必须加 `#[serde(default)]`**（`Settings` 没有容器级默认，缺字段会让整个存档反序列化失败退回默认）；改完在设置页加行时同步 `render.rs` |
| **关于 / 检查更新** | `src/update.rs`（查最新 tag + 版本比较）+ `render.rs` `draw_settings`「关于」组 + `pointer.rs` 的 `auto_update` / `check_update` / `github` 分支 + `tick.rs` 定时 | 默认开：启动 8s 后首次 + 每 24h 查一次；`UPDATE_OUT` + `WM_UPDATE_DONE` 回填，手动检查总有气泡反馈、自动检查只在首次发现新版时提示；只提示不下载替换 exe；`GitHub 地址` 调 `platform::open_url` |
| **存档位置 / 存档字段** | `state.rs`（`state_path`、`AppState`） | `WORKBUDDY_PET_STATE` 可覆盖；写盘走 `touch()` 标记、`tick.rs` 定时保存 |
| **城市输入框** | `render.rs` `draw_edit_box` + `interact.rs` `on_key` / `commit_edit` + `pointer.rs` | 点框外自动保存；`Editing::City` |
| **天气请求 / 城市解析 / 测试连接** | `weather.rs`（`fetch` / `current` / `test_connection`） | 留空 = 零联网；测试连接走后台线程 + `WM_TEST_DONE` |
| **天气特效（雨/雪/雷/伞/热浪…）** | `render.rs` 天气特效绘制 + `core.rs` `weather_text` / `WeatherFx` | 受 `settings.weather_fx` 控制 |
| **拖动 / 惯性 / 松手回弹 / 倾斜** | `wndproc.rs`（`WM_LBUTTONDOWN/MOUSEMOVE/LBUTTONUP`）+ `physics.rs` | 位移只记非零 delta；松手 squash 300ms |
| **透明穿透失效 / 鼠标消息收不到** | `wndproc.rs` `WM_NCHITTEST` / `WM_MOUSEACTIVATE` | 先看 §3.2 与铁律 9 |
| **菜单点了没反应** | `wndproc.rs` `show_menu_and_dispatch` + `interact.rs` `on_command` | 两条右键路径必须共用；检查是否忘了恢复重入守卫 |
| **键盘：ESC 退出 / Tab 焦点 / 方向键移动** | `app/interact.rs` `on_key` | ESC 逐级返回（列表页→设置页→宠物页→退出）；无障碍模式才有 Tab/方向键 |
| **窗口显示/隐藏 / 回到原位** | `pointer.rs` `toggle_visible`；`interact.rs` `on_command` `M_HOME` | 默认落点 `platform::default_pos`（鼠标所在显示器工作区右下角） |
| **多显示器 / 工作区贴边** | `platform/mod.rs` `work_area`（按窗口所在显示器）+ `physics.rs` | 不要按光标取工作区（多屏会钳到别的屏） |
| **隐藏/显示或命令导致卡死** | `wndproc.rs` 重入守卫 + `show_menu_and_dispatch` | 同线程二次 `lock()` 自死锁，见 §3.2 |
| **Hook 事件 → 表现映射** | `bin/bridge.rs` `classify` + `app/notify.rs` `handle_event` | 两边 kind 取值要对齐：`completed/interrupted/failed/awaiting_approval/activity` |
| **事件节流参数（2s/10s/30s）** | `app/notify.rs` `handle_event` | 审批/失败不受完成冷却限制；同会话 30s 合并；`test=true` 的测试事件不受节流也不占额度 |
| **托盘通知标题 / 正文（会话名）** | `app/notify.rs` `handle_event` + `lookup_session` | 标题「鲸鱼娘 · <line>」；正文按 `session_id` 前缀查 DB `sessions` 标题；每日任务（`is_background_automation=1` 或 cwd 末级 `每日任务`）跳过 |
| **静默挂起看门狗 / 阈值** | `app/notify.rs` `check_stalled` / `stall_ms` | 文案只能写「可能卡住」，不能写「失败」；`WORKBUDDY_PET_STALL_MS` 调试用 |
| **PreToolUse 心跳节流（30s）** | `bin/bridge.rs` `activity_throttled` / `clear_activity_stamp` | 戳文件 `%LOCALAPPDATA%\wb-pet\.activity-stamp`；明确事件落盘后清戳复位 |
| **事件文件格式 / 隐私字段 / 截断长度** | `bin/bridge.rs` `write_event`（`session_id` 16 / `cwd_name` 40 / `tool` 32） | 不落任何正文；改完跑 `tools/selftest_bridge.py` |
| **安装 / 卸载 Hook、备份、幂等** | `bin/bridge.rs` `install_hook` / `uninstall_hook` / `is_ours` | 判据 `wb-pet-bridge` 或 `--source wb-pet`；备份 `settings.json.wb-pet-bak-<stamp>` |
| **右键菜单「集成状态 / 测试通知 / 装卸 Hook」** | `app/notify.rs` `hook_status_line` / `write_test_event` / `run_bridge` + `interact.rs` `bridge_cmd` | 集成状态显示 `x/5` 事件 |
| **`settings.json` 被占用（os error 5）** | `bin/bridge.rs` `save_settings` | 写临时文件 → JSON 自检 → `rename`；`rename` 失败降级直接写。宿主瞬时占用导致的失败重跑一次即可（实测重试 1~2 次成功） |
| **日志开关 / 日志内容** | `src/log.rs` | `WORKBUDDY_PET_TRACE=1` 才出 `logf`；启动/panic/单实例/天气测试用强制日志 |
| **单实例 / 重复双击** | `app/boot.rs`（`Local\wb-pet-single-instance`） | 句柄不关闭；第二个进程日志记「已有 wb-pet 实例运行」并退出 |
| **exe 图标 / 版本信息** | `tools/app.rc` + `tools/app.res` + `examples/gen_icon.rs` + `tools/make_icon.py` | 改完必须用 `rc.exe` 重新生成 `app.res` |
| **CI / 打包 / 发版** | `.github/workflows/build.yml` + `.github/dist-extra/` + `.github/release-notes.md` | 推 tag 出 Release；维护须知见文件头 |
| **自测脚本** | `tools/selftest_bridge.py`（258 项）、`tools/selftest_pet.py`、`tools/interact_test.py`、`tools/menu_stability_test.py` | 隔离环境变量见 §5 铁律 19 |
| **页面代码（成就墙/日记/任务/小游戏）** | `render.rs` `draw_achievements` / `draw_journal` / `draw_quests` / `GameView`；`core.rs` 对应函数 | 已无入口，仅保留备用；恢复入口时见 §8.1 |

---

## 5. 改代码前必守的铁律

从踩过的坑里提炼，违反任一条大概率引入回归：

1. **单实例互斥体不可绕过**：`Local\wb-pet-single-instance` 重复启动直接退出；互斥体句柄**不关闭**（进程活着 = 持锁）。隔离自测前必须先停掉真实实例，否则假库实例会被顶掉、消息会打到真实实例上。
2. **交付 exe 必须叫 `wb-pet.exe`**：WorkBuddy 主程序会按进程名 `workbuddy-pet.exe` 定期强杀同名进程；`dist/` 与 CI 都用 `wb-pet.exe`。
3. **`platform/` 不认识 `App`**：需要应用状态的一律留在 `app/`；`App` 字段保持扁平，子模块 `use super::*`，不要为字段加 `pub`。
4. **两个 bin 之间不能共享模块**（没有 lib target）：`bridge.rs` 自包含，只用 `serde_json` + `std`；别在 bridge 里 `use crate::...`。
5. **bridge 恒退 0、stdout 为空**：不阻断宿主对 hook 结果的解释；`#![windows_subsystem = "windows"]` 防 GUI 宿主 spawn 时闪黑窗；宠物调 bridge 用 `CREATE_NO_WINDOW`。
6. **隐私红线**：事件文件只含 `v`、`id`、`event`、`ts`、`session_id`（前 16）、`cwd_name`（末级目录名 ≤40）、`kind`，以及 `PermissionRequest` 的 `tool`（≤32）；**不读不写** `transcript_path`、`last_assistant_message`、`message`、`prompt`、`tool_input`（含 `command`/`description`）、`error_message`；`PreToolUse` 心跳连 `tool_name` 都不落盘。
7. **事件文件原子写**：`.<name>.tmp` 写完再 `rename`；`processed/` 只保留最近 50 条；`evt_seen` 上限 64。新增字段要同步 `tools/selftest_bridge.py` 的白名单断言。
8. **菜单相关：`APP` 锁不可重入**：`TrackPopupMenu` 模态循环前必须放锁 + 重置 `WND_PROC_IN`，选完恢复守卫再持锁调 `on_command`；宠物窗口右键与托盘右键统一走 `show_menu_and_dispatch`；`TrackPopupMenu` 前 `SetForegroundWindow`、后 `PostMessage(WM_NULL)`。
9. **窗口样式与命中测试**：`WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW`，**不加 `WS_EX_NOACTIVATE`**；`WM_MOUSEACTIVATE` 返回 `MA_NOACTIVATE`（编辑态 `MA_ACTIVATE`）；`WM_NCHITTEST` 按 Canvas alpha `< 10` 返回 `HTTRANSPARENT`，其余 `HTCLIENT` 手动拖拽，**不用 `HTCAPTION`**。违反任一条 = 激活舞步死锁（AppHangB1）。
10. **后台线程不碰 `App` 的 UI 状态**：采样线程只写 `status` 一个字段；天气/测试连接结果放静态槽，用 `PostMessage`（`WM_STATUS_UPDATE` / `WM_WEATHER_DONE` / `WM_TEST_DONE`）通知 UI 线程取。**新增自定义消息别撞 `WM_TRAY = 0x8002`**。
11. **GDI 文字会清 alpha**：`render.rs` 里文字画完必须在文字矩形内补 alpha 再统一预乘（`Canvas::finish`）；半透明色要按预乘管线处理，否则出现灰框/跳线（旧 bug 已修，别回退）。
12. **重绘与托盘都要节流**：动画中才按帧重绘，静止 500ms 一次；托盘只在 `shown_pose|state_name` 变化时 `Shell_NotifyIcon`。
13. **资源与存档路径**：`assets/` 必须在 exe 同目录（`assets::dir()`）；存档 `whale-state.json` 默认 exe 同目录，`WORKBUDDY_PET_STATE` 可覆盖；日志写 exe 同目录 `workbuddy-pet.log`。
14. **hook 安装/卸载幂等**：按 `command` 含 `wb-pet-bridge` 或 `--source wb-pet` 判本桥条目；只增删自己的条目，原有条目（AgentBro 等）原样保留；改写前备份 `settings.json.wb-pet-bak-<stamp>`；`save_settings` 顺序是「写 `.wb-pet-tmp` → 解析自检 → `rename`，失败降级直接写」；实测宿主瞬时占用会报 `os error 5`，重跑一次即可，不要改成无备份直写。
15. **Windows 侧脚本编码纪律**：CI 的 `run` 块正文**纯 ASCII**（中文只进 YAML 注释）；写 `GITHUB_ENV` 用 `[System.IO.File]::AppendAllText` + `UTF8Encoding($false)`（PS 5.1 的 `>>` 是 UTF-16LE）；zip 条目名用正斜杠；打包进 zip 的中文名文件放 `.github/dist-extra/` 整目录复制。
16. **dist 不许混入运行期产物**：`whale-state.json` / `*.log` / `*.db` 绝不能进 zip（CI 冒烟步骤会拦截）；CI 组装前先清空 `dist`。
17. **版本号与发版**：`Cargo.toml` 的 `version` 是 CI label 来源；推 `v*` tag 才出 Release（已有同名 Release 只覆盖附件）；改动推 `main` 出 artifact。
18. **取消功能要删干净，两头一起停**：只删入口不删后台，会出现「设置页没了、气泡还在弹」（提交 `6dfb416`：删完入口后仍弹「解锁成就啦」）。保留备用代码要加 `dead_code` 注解并在本文件 §2.6 / §8 写明，避免后来者误以为还在用。
19. **测试与隔离**：改 bridge 跑 `python tools/selftest_bridge.py`（258 项）；改交互跑 `tools/selftest_pet.py` / `interact_test.py` / `menu_stability_test.py`。隔离靠环境变量：`WORKBUDDY_DB`、`WORKBUDDY_PET_STATE`、`WORKBUDDY_PET_EVENTS`、`WORKBUDDY_SETTINGS`、`WORKBUDDY_PET_STALL_MS`、`WORKBUDDY_PET_TOAST`、`WORKBUDDY_PET_TRACE`；**隔离测试前先 `taskkill` 真实 `wb-pet.exe`**。
20. **文档随改动同步**：用户约定每次功能增删同步 `README.md` 与 `.github/dist-extra/使用说明.txt`；本文件 §2/§4 的职责与路由也要跟着改，别让它变成过期地图。
21. **看门狗文案只写「可能卡住」**：模型长思考或长工具调用也会静默，不能断定为失败；`StopFailure` 只在宿主明确报错时触发，断网时 WorkBuddy 不发任何 Hook 事件。
22. **`src/data.rs` 日常直接改**：`tools/gen-data.mjs` 只在同步上游 `whale-moe-core.js` 数据时用；别为改一句台词去跑 Node。
23. **不要盲目照抄旧写法**：`tools/_patch*.py` 是历史遗留一次性补丁（写死旧路径），`examples/alpha_check.rs` 是一次性诊断；参考思路即可，别当工具调用。

---

## 6. 已知待办 / 可改进方向

| 方向 | 现状 | 建议 |
|---|---|---|
| GitHub Actions 弃用警告 | `actions/checkout@v4`、`actions/cache@v4`、`actions/upload-artifact@v4` 被强制跑在 Node 24 | 统一升级到 v5，消除警告 |
| 无入口页面代码 | `Page::Achievements/Journal/Quests/Game`、`draw_achievements/draw_journal/draw_quests`、`GameView`、`core.rs` 的养成/任务/小游戏函数、`app/game.rs` 均保留 | 确认不再恢复后整套删除（同时清 `state.rs` 的 `growth/quests/game` 字段与 `data.rs` 对应表）；删前先搜全仓引用 |
| `tools/_patch1..4.py` | 写死旧路径 `D:\work\demo\...`，已失效 | 直接删除 |
| Release | 版本 0.4.0，尚未打 tag | 版本累积到一定程度后打 `v0.4.0` 发 Release |

---

## 7. 参考

| 文档 / 目录 | 内容 |
|---|---|
| `README.md` | 功能总览、构建与部署、Agent 通知、FAQ、代码结构 |
| `ARCHITECTURE.md`（本文件） | 模块职责、运行模型、功能路由、改代码铁律、待办、考古区 |
| `SECURITY.md` | 数据与隐私边界、只读数据库、网络请求说明 |
| `THIRD-PARTY-LICENSES.md` | 依赖许可清单 |
| `tools/` | 自测脚本（`selftest_bridge.py` / `selftest_pet.py` / `interact_test.py` / `menu_stability_test.py`）、图标与数据生成 |
| `_selftest/` | 自测运行目录（不入库） |
| `Obsidian · 技术笔记/AI工具/` | 外部设计文档：《workbuddy-whale-girl-Agent通知能力-设计清单 By WorkBuddy》《…实施待办清单 By WorkBuddy》（协议、抓包样本、验收记录，不在本仓库） |

---

## 8. 已移除 / 已停用的架构（考古区）

> 记录**已经不存在**的东西，防止有人「顺手抄回旧代码」。每条写清它为什么死、死前惹过什么祸。

### 8.1 成长与养成 + 小游戏（2026-12-23，提交 `8b7feca`、`6dfb416`）

**曾经是什么**：设置页有「小游戏」开关与「日常与养成」整组（今日任务 / 周签到 / 成就墙 / 成长日记 / 重置悬浮位置 / 重置养成数据）；右键菜单有「小游戏：戳泡泡 / 接零食」「成长面板」；后台 `events.rs` 累计羁绊/心情、`boot.rs` 每日/周签到与任务刷新、`tick.rs` 每 60 秒 `compute_growth` 推进；解锁成就、任务可领取时弹气泡。

**为什么死**：用户要求精简桌宠，只保留陪伴表现与天气。

**死前/死时惹的祸**：第一轮只删了设置页入口与菜单项，后台推进还在跑 ⇒ 启动时仍弹「解锁成就啦！」气泡（隔离截屏时发现）。第二轮才把 `apply_event` / `push_quest` / `check_usage_achievements` 改成空实现、去掉签到与定时推进。

**现在还剩什么**：`render.rs` 的成就/日记/任务/小游戏绘制、`Page` 对应变体、`core.rs` 的 `Growth`/`Quests`/`Game*`/`Catch*`、`app/game.rs`、`data.rs` 的任务/成就表——**全部无入口、已标 `dead_code`**；`state.rs` 旧存档字段保留但不读写。

**不要做的事**：
- 不要只恢复入口而不恢复后台（会得到一个永远不动的页面），也不要只恢复后台而不恢复入口（会凭空弹气泡）。
- 不要因为「代码还在」就以为功能还在——以本文件 §2.6 与 `git log` 为准。

### 8.2 单文件 `main.rs`（2531 行 → 模块树，提交 `4578e14`）

**曾经是什么**：所有逻辑挤在一个 `main.rs` 里。
**为什么改**：拆成 `platform/` + `app/` + 领域模块，改气泡动画不必再和拖拽惯性、主动关怀挤在同一个文件里。
**不要做的事**：不要再把新逻辑堆回 `main.rs`（它只做装配）。

### 8.3 双 `WM_APP` 消息号冲突与不可达分支（提交 `a741161`）

**曾经是什么**：游戏页的接物跟随被前面一个整值匹配的 `WM_MOUSEMOVE` 分支吃掉成死代码；天气「测试连接」完成消息的编号与 `WM_TRAY`（`0x8002`）冲突。
**为什么死**：消息编号撞车、匹配顺序吃掉分支。
**不要做的事**：新增 `WM_APP + N` 自定义消息前先看 `app/mod.rs` 顶部常量表；`match msg` 里不要放会吃掉后续分支的整值/通配模式。
