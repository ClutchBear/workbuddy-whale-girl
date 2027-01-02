# workbuddy-whale-girl（鲸鱼娘桌宠 · Rust 原生版 · 非官方移植）

[![构建状态](https://github.com/ClutchBear/workbuddy-whale-girl/actions/workflows/build.yml/badge.svg)](https://github.com/ClutchBear/workbuddy-whale-girl/actions/workflows/build.yml)

WorkBuddy 桌宠「小鲸鱼娘」的 **非官方 Rust 原生移植版**，逐项对齐原版 Web 桌宠（[dsh-whale-musume](https://github.com/Sutera-Diffusus/dsh-whale-musume)）的动画、交互与玩法，但不依赖 WebView2 / 浏览器 / 任何运行时——一个约 2 MB 的单文件 exe + 一目录 WEBP 立绘。

> **与上游的关系**：本项目由第三方（ClutchBear）独立开发，**非上游官方发布，与 dsh-whale-musume 作者无隶属关系**。「鲸鱼娘」为上游自创角色名，本项目沿用仅为说明移植来源。项目名、图标、立绘均取自上游（MIT），完整归属见 [第八节](#八许可与致谢)。

- 技术栈：Rust + Win32 GDI（`UpdateLayeredWindow` 逐像素透明分层窗口）+ SQLite 直读
- 平台：Windows 10/11（x64），自动适配 DPI（Per-Monitor V2）
- 角色：`assets/*.webp` 全套立绘 90+ 张（待机 / 工作 / 表情包 / 节日 / 天气 / 日常），运行时直接读文件、**换图不用重编译**

---

## 预览

![鲸鱼娘工作态：抱着笔记本电脑，身后一圈淡蓝呼吸辉光](preview.png)

> **真实截图，不是效果图。** 由本项目 exe 在 Windows 11 上实际运行时抓取的窗口画面 —— 当前是**工作态**（检测到 WorkBuddy 在运行时自动切换，对齐原版的淡蓝呼吸辉光），其余状态见[功能总览](#一功能总览)。

---

## 直接下载（免编译）

不想装 Rust 工具链的话，直接拿现成的包：

**→ 到 [Releases 页面](https://github.com/ClutchBear/workbuddy-whale-girl/releases) 下载 `workbuddy-whale-girl-*-win64.zip`**

1. 解压到任意位置（例如 `D:\wb-pet\`）
2. 双击 `wb-pet.exe`
3. 立绘上**右键**打开菜单（透明空白处是点击穿透的）

> ⚠️ 别只解压 exe —— `assets\` 目录必须和 exe 在同一层，否则立绘不显示。

压缩包由 GitHub Actions 在 `windows-latest` 上从源码自动构建，见 [`.github/workflows/build.yml`](.github/workflows/build.yml)，产物可复现。想自己编译见 [第三节](#三构建与部署)。

> 没有 Release 时，也可以在 [Actions 页面](https://github.com/ClutchBear/workbuddy-whale-girl/actions/workflows/build.yml) 找最近一次成功构建，下载 artifact（需登录 GitHub）。

---

## 一、功能总览

> **已精简**：原版的成长与养成（今日任务 / 周签到 / 成就墙 / 成长日记 / 羁绊数值）与小游戏入口已从设置页和右键菜单移除，后台也不再累计；相关代码保留备用。

### 1. 桌宠本体
| 能力 | 说明 |
|---|---|
| 透明置顶 | 分层窗口逐像素 alpha，立绘无白底；**透明区域点击穿透**，不挡底下窗口 |
| 多显示器 | 停在鼠标所在显示器工作区右下角，拖过去会自动重新贴边 |
| 状态感知 | 直读 `%USERPROFILE%\.workbuddy\workbuddy.db`（只读）+ Hook 心跳判活：`working > 0` 且该会话满足任一——DB 心跳 10 分钟内、2 分钟内有 Hook 心跳、或该行属于本次 WorkBuddy 运行（`updated_at` 不早于主进程启动时刻）⇒ 工作态；长命令（如跑十几分钟的 bash）期间既无心跳也不刷新 `updated_at`，仍保持工作态不会误切睡觉；三路都没有的崩溃残留行判悬挂切睡觉态（多任务时其中一个完成不会误睡） |
| 工作光晕 | 工作中角色身后一圈淡蓝色呼吸辉光（对齐原版） |
| 呼吸/摇摆 | 待机呼吸 3.4s + 左右摇摆 6s，微动作（hop/squint）每 18–28s 随机触发 |
| 待机大动作 | 35–60s 随机触发 teasing / 天气姿势等，停留 4.2–5.8s 回落 |
| 互动 | 摸头 / 拍肚 / 戳尾巴 / 点击弹跳 / 三连旋转；投喂🍰、夸夸✨、戳💢等有对应头顶表情与台词气泡 |
| 气泡 | pop 220ms 弹出、整体平滑淡出（无空心字伪影）、光标闪烁 |

### 2. 天气系统
- 城市配置（设置页 → 城市，留空 = 零联网）
- 数据源：[Open-Meteo](https://open-meteo.com) 免费接口（geocoding + forecast，无需 API Key）
- 特效：雨 / 雪 / 雷电 / 伞 / 高温热浪 / 晴暖光晕 / 阴云 / 寒潮，配套天气立绘
- 每 10 分钟后台刷新；**测试连接**按钮异步检测（约 1 秒内回显结果）

### 3. 界面
- 右键菜单（宠物窗口右键与托盘图标右键共用，共 11 项）：

| 菜单项 | 功能 |
|---|---|
| 投喂小点心 | 冒 🍰、切「吃」表情并说一句台词，约 3 秒 |
| 戳一下 | 冒 💢、切「生气」表情和台词，约 3 秒 |
| 夸夸她 | 冒 ✨、切「摇尾巴」表情和台词，约 3 秒 |
| 设置 | 打开设置页（「陪伴表现」7 个开关 / 「系统」开机自启 / 「天气」城市、测试连接 / 「关于」版本号、自动更新、检查更新、GitHub 地址） |
| 集成状态 | 气泡显示「Hook 已装 N/5 · 待处理 X · 已归档 Y」：5 个 hook 事件命中几个、事件目录待处理数、已消费归档数（最多留 50 条） |
| 测试通知 | 写一条带 `"test": true` 的 Stop/completed 假事件（`session_id=selftest`）：约 1 秒内弹「任务完成啦 ✅」气泡 + 托盘通知（正文「测试通知」）；不受节流，连点都弹且不占额度 |
| 安装 Hook | 调同目录 `wb-pet-bridge.exe --install-hook`：往 `settings.json` 追加 5 个事件 hook（幂等、改写前备份）；气泡「Hook 已安装 ✓」/「Hook 本来就在，没动它」/「安装失败，看日志」 |
| 卸载 Hook | 调 `--uninstall-hook`：只删 command 含 `wb-pet-bridge` 或 `--source wb-pet` 的本桥条目，其它 hook 不动；气泡「Hook 已卸载 ✓」/「本来就没装 Hook」/「卸载失败，看日志」 |
| 回到原位 | 清掉拖动位置，挪回当前显示器工作区右下角的默认位置 |
| 隐藏 / 显示 | 切换宠物显示/隐藏（隐藏后点托盘图标左键也能叫回） |
| 退出 | 退出程序（设置与位置自动存档） |
- 设置页固定**浅色白底主题**（与系统右键菜单风格一致，不透明）；「陪伴表现」「系统」「天气」「关于」四组
- 开机自启：设置页 →「系统」→ 开机自启（写当前用户注册表 `Run` 键 `WorkBuddyPet`，无需管理员权限；启动时以注册表实际状态为准）
- 关于：设置页 →「关于」→ 显示当前版本号；「自动更新」开关默认开（启动 8 秒后及每 24 小时查一次 GitHub Releases 最新版本，发现新版气泡提示一次，不自动下载替换 exe）；「检查更新」按钮随时手动检查并即时回显（已是最新版 / 发现新版本 / 失败原因）；「GitHub 地址」点击用默认浏览器打开仓库主页
- 城市输入弹窗：淡蓝输入框 + 27% 轻遮罩，点框外自动保存
- 列表页标题栏 sticky 置顶，滚动内容从其下方穿过；「返回」回上一级
- exe 内嵌 idle-cute 立绘图标（`tools/pet.ico`，五档尺寸）

### 4. Agent 通知（可选）
- 配合 `wb-pet-bridge.exe` 监听 WorkBuddy Hook：任务**完成 / 失败 / 中断 / 待确认**时弹气泡 + 切对应立绘 + 系统托盘通知（实测事件写入到气泡 96~245ms）
- 托盘通知标题为「鲸鱼娘 · 任务完成啦 ✅」（失败 / 中断 / 待确认同格式），下一行是**任务对话的名字**（DB 会话标题，如「检查本地Rust环境」）
- **点击通知切回 WorkBuddy**：点托盘通知（完成 / 失败 / 中断 / 待确认都生效）会恢复并前置 WorkBuddy 主窗口——切去浏览器等软件时，点通知即可回到任务窗口（最小化也会恢复）；多个任务标签同时开着时，还会**直接切到这条通知对应的那个任务标签**（不再停在最后打开的那个）
- **WinRust 任务栏兼容**：WinRust 会把托盘气泡收进它自己的通知卡片，但点击卡片**不会回传**托盘气泡回调（`0x0405`）。桌宠检测到 WinRust（存在可见的 `topbar` 窗口）后自动改发 **WinRT 系统通知**（AUMID `wb-pet`，启动时自动写 `HKCU\Software\Classes\AppUserModelId\wb-pet`）；WinRust 以 App 卡片展示，点击后按窗口匹配把桌宠置前，桌宠随即切回 WorkBuddy 并选中对应任务标签——效果与原生任务栏下点气泡一致。没装 WinRust 时仍走原来的托盘气泡
- **右键菜单入口**：「安装 Hook」「卸载 Hook」「集成状态」「测试通知」四项直接操作，不必敲命令行（安装 / 卸载幂等、改写 `settings.json` 前自动备份）
- **测试通知不受节流**：右键「测试通知」写一条带 `"test": true` 的假完成事件，约 1 秒内弹「任务完成啦 ✅」气泡 + 托盘通知（正文「测试通知」）；连点每次都弹，不占通知冷却额度
- **每日任务完全不影响宠物**：后台自动化会话（`每日任务` 空间）在采样阶段就被过滤掉（不进状态机、不计数、不当标题），宠物不切工作状态、不弹气泡、不播动作、不弹托盘通知，也不占用量/任务统计
- **静默挂起看门狗**：每次工具调用（`PreToolUse`）刷新心跳；仍在工作且 5 分钟无心跳时弹一次「好像卡住了，要不要看一眼？⏳」+ 托盘提示
- 不装 bridge 时宠物照旧运行（原有 DB 轮询仍在，只是没有事件级实时提醒）
- 安装 / 卸载 / 静音开关与隐私边界见 [第五节 · Agent 通知](#五agent-通知)

---

## 二、环境创建

### 1. 前置依赖（唯一硬要求）
- **Rust（MSVC 工具链）**：安装 [rustup](https://rustup.rs)，选 `x86_64-pc-windows-msvc`
  - 需要 Visual Studio Build Tools（含 Windows SDK，`link.exe` 与 `rc.exe` 来自这里）
- 无需 Node / Python / WebView2；SQLite 已通过 `rusqlite` 的 `bundled` feature 编进二进制

### 2. 克隆与依赖
```powershell
git clone https://github.com/ClutchBear/workbuddy-whale-girl.git
cd workbuddy-whale-girl
```
首次 `cargo build` 会自动拉取 crates.io 依赖（windows 0.61 / image 0.25 / rusqlite 0.40 / serde 1），无需手动安装。

### 3. 环境变量（全部可选）
| 变量 | 默认 | 说明 |
|---|---|---|
| `WORKBUDDY_DB` | `%USERPROFILE%\.workbuddy\workbuddy.db` | WorkBuddy 会话库路径；不存在也能跑（显示为空闲） |
| `WORKBUDDY_PET_STATE` | exe 同目录 `whale-state.json` | 设置与运行状态存档位置 |
| `WORKBUDDY_PET_THEME` | 跟随系统深浅色 | 宠物页主题：`light` / `dark` |
| `WORKBUDDY_PET_TRACE` | 关 | 设为 `1` 打开详细日志（排查问题用） |
| `WORKBUDDY_PET_NOTIFY` | 开 | 设为 `0` 关闭 Hook 事件气泡与立绘切换（事件仍会被消费归档），见[第五节](#五agent-通知) |
| `WORKBUDDY_PET_TOAST` | 开 | 设为 `0` 关闭系统托盘通知（保留宠物气泡） |
| `WORKBUDDY_PET_EVENTS` | `%LOCALAPPDATA%\wb-pet\events` | 事件目录（bridge 写、桌宠读；调试 / 隔离自测用） |
| `WORKBUDDY_SETTINGS` | `%USERPROFILE%\.workbuddy\settings.json` | bridge 读写的 Hook 配置路径（隔离自测用，避免动真实配置） |
| `WORKBUDDY_PET_STALL_MS` | `300000`（5 分钟） | 静默挂起看门狗阈值：working 状态下距上次 `PreToolUse` 心跳超过该毫秒数弹一次「可能卡住」；调试 / 隔离自测用 |

---

## 三、构建与部署

### 1. 编译
```powershell
cargo build --release
# 产物：target\release\workbuddy-pet.exe（约 2 MB，图标已内嵌）
```

### 2. 组装运行目录（dist 布局）
exe 要求 `assets/` 在**自己所在目录**下：
```
dist/
├── wb-pet.exe          ← 复制自 target\release\workbuddy-pet.exe
├── wb-pet-bridge.exe   ← 复制自 target\release\wb-pet-bridge.exe（可选，Agent 通知桥）
└── assets/             ← 仓库根 assets/ 全部内容 + assets/emoji/（Twemoji 头像）
```
```powershell
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item target\release\workbuddy-pet.exe dist\wb-pet.exe
Copy-Item target\release\wb-pet-bridge.exe dist\wb-pet-bridge.exe
Copy-Item -Recurse -Force assets dist\assets
```
> **为什么叫 `wb-pet.exe`**：WorkBuddy 主程序会按进程名 `workbuddy-pet.exe` 定期强杀同名进程；改名后即可共存。

### 3. 更换 exe 图标（可选）
exe 图标通过 `build.rs` 链接 `tools/app.res` 实现。**`app.res` 已入库**，所以即便没装 Windows SDK 也能正常构建（否则全新 clone / CI 会因链接器报 `LNK1181` 直接失败）。

流程：改 `tools/pet.ico` 或 `tools/app.rc` → 用 SDK 的 `rc.exe` **手动重新生成 `app.res`** → 重新编译。

```powershell
# 1) 换图标源图：从立绘生成 pet.ico（或直接替换 tools/pet.ico）
cargo run --release --example gen_icon   # 从 dist/assets/idle-cute.webp 重新生成 tools/pet.ico

# 2) 重新编译资源（需要 Windows SDK 的 rc.exe；版本号按本机实际路径调整）
& "C:\Program Files (x86)\Windows Kits\10\bin\10.0.22621.0\x64\rc.exe" /nologo /fo tools\app.res tools\app.rc

# 3) 重新构建
cargo build --release
```
> `build.rs` 只负责把 `app.res` 路径传给链接器，**不会**替你编译 `.rc` —— 漏了第 2 步图标不会更新。
> 万一 `app.res` 被删，构建会给出 cargo 警告并降级为「无图标的 exe」，不会直接失败。

### 4. 重新生成静态数据（可选）
`src/data.rs` 由 `tools/gen-data.mjs`（Node）从原版数据生成；日常改动直接编辑 `src/data.rs` 即可，不跑 Node。其中任务 / 成就 / 小游戏相关数据在入口移除后已不再使用。

### 5. 自动构建与发布（GitHub Actions）
`.github/workflows/build.yml` 会在推送到 `main` 或手动触发时编译打包，并上传为 artifact。推一个 `v*` 标签（如 `v0.3.0`）则会额外把 zip 挂到 Release 上：

```powershell
git tag v0.3.0
git push origin v0.3.0
```

打出的 zip 结构等于 `dist/` 布局，外加许可声明与使用说明：

```
workbuddy-whale-girl-v0.3.0-win64.zip
├── wb-pet.exe
├── wb-pet-bridge.exe            (Hook 通知桥，见第五节)
├── assets/                      (92 立绘 + 236 emoji)
├── 使用说明.txt
├── LICENSE / LICENSE-upstream / THIRD-PARTY-LICENSES.md
```

发布前会自动做三重校验：exe 体积与立绘/emoji 数量是否正常、有无运行期产物（`whale-state.json` / `*.log`）混入、zip 条目名是否全为正斜杠。

---

## 四、本地运行

```powershell
cd dist
.\wb-pet.exe        # 或直接双击
```
- **单实例**：重复双击会被命名互斥体拦下，第二个进程自动退出（日志记「已有 wb-pet 实例运行」）
- 立绘上**右键**打开菜单；透明空白处点击会穿透到下层窗口（设计如此）
- 左键点立绘 = 立即刷新一次状态
- 日志：exe 同目录 `workbuddy-pet.log`，每次启动重写

---

## 五、Agent 通知

桌宠可以监听 WorkBuddy 的 Hook 事件，在任务结束 / 失败 / 中断 / 待确认时第一时间弹气泡 + 切对应立绘 + 弹系统托盘通知。

链路：`WorkBuddy Hook → wb-pet-bridge.exe 写事件文件 → 桌宠每 250ms 扫描并消费`。**不装 bridge 时桌宠照旧运行**（原有 DB 轮询仍在，只是没有事件级实时提醒）。

### 1. 安装

**最省事**：右键桌宠（或托盘图标）→「安装 Hook」；同一菜单里还有「卸载 Hook」「集成状态」「测试通知」，效果与下面的命令行完全一致。

也可以手动跑命令：把 `wb-pet-bridge.exe` 与 `wb-pet.exe` 放同一目录（发布 zip 已带），在该目录打开终端：

```powershell
.\wb-pet-bridge.exe --install-hook
```

- 往 `%USERPROFILE%\.workbuddy\settings.json` 的 `hooks` 追加 5 个事件：`Stop`、`StopFailure`、`Notification`、`PermissionRequest`、`PreToolUse`；command 为 `"<本目录>\wb-pet-bridge.exe" --source wb-pet --event <事件>`，timeout 8s。`PreToolUse` 只作心跳（不弹气泡，30 秒内重复调用由 bridge 节流跳过）。
- 改写前自动备份为 `settings.json.wb-pet-bak-<yyyymmdd-hhmmss>`；按 command 中的 `wb-pet-bridge` / `--source wb-pet` 标记判断是否已装，**重复运行幂等**，不会重复添加。
- **与其它 hook 共存**：同一事件下 AgentBro 等工具的条目原样保留、各占一组，互不影响；卸载只删本桥标记的条目。
- 改完 hook 后建议重启一次 WorkBuddy（或新开窗口）让配置生效。

### 2. 事件 → 表现

| Hook 事件 | 条件 | 立绘 | 气泡文案 |
|---|---|---|---|
| `Stop` | `stop_reason=completed`（或缺省） | `success` | 任务完成啦 ✅ |
| `Stop` | `stop_reason=cancelled` 或其他非空值 | `meme-shock` | 任务中断了… |
| `StopFailure` | — | `failure` | 哎呀，任务失败了 ❌ |
| `PermissionRequest` | — | `waiting` | 需要你确认一下 ⚠️ |
| `Notification` | 仅 `permission_prompt` | `waiting` | 需要你确认一下 ⚠️ |
| `Notification` | `idle_prompt` 等 | 忽略 | — |
| `PreToolUse` | 每次工具调用（bridge 30 秒节流） | — | 心跳 `kind=activity`，不弹气泡；只给看门狗计时 |
| 看门狗（无 Hook 事件） | 仍在 working 且距上次心跳 > 5 分钟 | `waiting` | 好像卡住了，要不要看一眼？⏳ |
| 待审批兜底（无 Hook 事件） | 尾随 WorkBuddy 会话日志出现 `event=WAITING_FOR_PERMISSION` | `waiting` | 需要你确认一下 ⚠️ |

- **节流**：全局 2 秒下限；完成 / 中断 10 秒冷却；同一会话 30 秒内合并；审批 / 失败不受完成冷却限制。
- **托盘通知样式**（参照 WorkBuddy 通知）：标题为「鲸鱼娘 · <气泡文案>」（完成即「鲸鱼娘 · 任务完成啦 ✅」），正文下一行是任务对话的名字——按事件里的 `session_id` 前缀查 `workbuddy.db` 的 `sessions` 标题（优先 `custom_title`）；查不到标题时退回 `cwd` 末级目录名，测试通知显示「测试通知」。
- **点击通知切回 WorkBuddy 窗口**：点击托盘通知气泡（`WM_TRAY` 的 lParam=`TRAY_BALLOON_CLICK`=0x0405）调用 `platform/focus.rs` `activate_workbuddy`：枚举顶层窗口，按「exe 名含 workbuddy 且非桌宠自己 + 类 `Chrome_WidgetWin_1` + 非空标题（优先 `WorkBuddy`）」找主窗口，`IsIconic` 则 `ShowWindow(SW_RESTORE)`，再 `AttachThreadInput` + `SetForegroundWindow` 置前；仍被 Windows 前台锁挡住时用 Alt 轻敲解除锁定 + `SwitchToThisWindow` 兜底。处理前先释放 APP 锁（跨进程置前会同步等目标线程）。**切到对应任务标签**：通知弹出时 `notify.rs` 记下该会话完整 ID（事件里只有 16 位前缀，按 DB 反查）到 `notify_click_sid`；点击时 `focus.rs` 用最小 WebSocket 客户端连 WorkBuddy 的远程调试端口 `127.0.0.1:9222`（仅回环），发 `Runtime.evaluate` 派发官方深链事件 `workbuddy:internal-deeplink`（`workbuddy://chat/<会话ID>`），与 WorkBuddy 自己任务通知的跳转路径一致；连不上/失败只记日志并保留「仅置前窗口」兜底。**WinRust 外壳下**：WinRust 拦截 `Shell_NotifyIcon` 气泡并显示成自己的 `TrayBalloon` 卡片，点击只滚展长文本、**从不回传 `0x0405`**；因此 `notify.rs` 的 `send_notify_toast` 在检测到 WinRust 时改调 `platform/toast.rs` 的 `show_toast`（WinRT `ToastNotification` + AUMID `wb-pet`，启动时 `register_aumid` 写 HKCU）。WinRust 把 Toast 当 App 卡片显示，点击走其 `run_activation`：按「exe 名 == AUMID」唯一匹配到桌宠窗口并 `force_restore` 置前 → 桌宠 `wndproc` 的 `WM_ACTIVATE`（有 30 分钟有效期 + 排除编辑态自身激活）安排 280ms 后执行同一个 `activate_workbuddy(&notify_click_sid)`。
- **每日任务完全不参与状态机**：会话属于后台自动化（`is_background_automation=1`）或 `cwd` 末级目录为 `每日任务` 时，DB 采样（`sample.rs`）直接跳过该行——不计数、不进 `working_sessions`、不参与标题选取，宠物不会因此切工作状态、不播任何动作、不弹气泡；Hook 路径（`notify.rs`）同样跳过通知（日志记「每日任务会话，跳过通知」）且不占节流额度。其他会话正常工作 / 完成不受影响。
- **长任务保持工作态**：`sessions.updated_at` 是「本轮开跑时刻」，长命令跑十几分钟也不刷新；执行期间没有新的工具调用，Hook 心跳也会断档。判活因此增加第三路：`updated_at` 不早于本次 WorkBuddy 主进程启动时刻（`platform/focus.rs` `workbuddy_start_ms()`，同一枚举拿主窗口 pid → `GetProcessTimes`）——即认定是本次运行中正在跑的任务，不切 afk。崩溃残留的幽灵行来自上一次进程，其 `updated_at` 必然早于本次启动，仍被排除。
- **测试通知不受节流**：右键「测试通知」与 `wb-pet-bridge --test-notify` 写的事件带 `"test": true`，连点每次都弹，也不占节流额度。
- **静默挂起看门狗**：断网或模型无响应时 WorkBuddy 不会发出任何 Hook 事件（`StopFailure` 仅在宿主明确报错时触发）。`PreToolUse` 心跳在每次工具调用时刷新计时；桌宠在 DB 仍为 `working` 且距上次心跳超过 5 分钟（`WORKBUDDY_PET_STALL_MS` 可调）时，弹一次「好像卡住了，要不要看一眼？⏳」+ `waiting` 立绘 + 托盘提示（`NIIF_WARNING`），**每轮最多一次**（收到 `Stop`/`StopFailure` 或本轮结束复位）。只提示「可能卡住」，不断定为失败——模型长思考或长工具调用也会静默。
- **待审批兜底（尾随 WorkBuddy 日志）**：WorkBuddy 桌面版的「允许执行 Bash?」（AI 安全防护确认卡片）只让会话状态机进入 `waiting_for_permission`，**不会触发任何 Hook**（2026-12-24 实测）。桌宠每 300ms 尾随 `%USERPROFILE%\.workbuddy\logs` 最新两个日期目录里的 `*.log`：看到 `SessionRunStateMachine ... event=WAITING_FOR_PERMISSION` 就弹「需要你确认一下 ⚠️」气泡 + `waiting` 立绘 + 托盘通知（正文=会话标题，每日任务跳过），**待审批通知常驻不自动消失**：气泡到期自动续期、被别的台词顶掉后过期即补回，`waiting` 立绘保持；托盘通知每 7 秒静音补弹一次（系统托盘气球自己几秒就消失）。看到 `from=waiting_for_permission`、同会话恢复工具活动、或该会话完成/失败/中断时自动清除（15 分钟兜底超时）。等待期间 `tick` 不再弹「工作完成」等台词、主动关怀/闲聊气泡，避免把待确认气泡盖掉（日志记「等待确认中，跳过工作完成气泡」）。只匹配固定英文状态枚举，不读对话正文；`WORKBUDDY_PET_LOGROOT` 可覆盖日志根（隔离自测用）。

### 3. 关闭与卸载（三条路径）

**① 只想静音，不卸 hook** —— 设环境变量后重启桌宠：

| 变量 | 效果 |
|---|---|
| `WORKBUDDY_PET_NOTIFY=0` | 关掉事件气泡与立绘切换（事件仍被消费并归档到 `processed\`） |
| `WORKBUDDY_PET_TOAST=0` | 只关系统托盘通知，保留宠物气泡 |
| 两个都设 `0` | 完全静默 |

**② 彻底卸载 hook**：

```powershell
.\wb-pet-bridge.exe --uninstall-hook
```

只删 command 含 `wb-pet-bridge` 或 `--source wb-pet` 的条目，其余 hook 不动；改写前同样自动备份。实测卸载后 `settings.json` 与安装前 JSON 完全相等。

**③ 应急还原**：用 `settings.json.wb-pet-bak-*` 备份覆盖回去，或手动删除 5 个事件下含 `wb-pet-bridge` 的 hook 组。

### 4. 诊断与测试

```powershell
.\wb-pet-bridge.exe --hook-status   # 各事件 hook 条数（含本桥几条）、事件目录待处理/已归档数、最近 5 条事件
.\wb-pet-bridge.exe --test-notify   # 写一条测试事件；桌宠应在 1 秒内弹「任务完成啦 ✅」
```

- 事件目录：`%LOCALAPPDATA%\wb-pet\events\`（消费后移入 `processed\`，保留最近 50 条）
- bridge 日志：`%LOCALAPPDATA%\wb-pet\wb-pet-bridge.log`（每行 `event=... kind=... -> 文件名`）
- 桌宠日志：exe 同目录 `workbuddy-pet.log` 的 `events:` 行，`age_ms` 为事件写入到处理的耗时
- 排查「点了允许但没气泡」：先看 `wb-pet-bridge.log` 有无 `event=PermissionRequest` 行；没有就是宿主没调用该 hook（例如「AI 安全防护」的内容拦截弹窗不触发 `PermissionRequest`）
- 排查「有气泡但没有系统通知」：Windows 设置 → 系统 → 通知 里确认**「通知」总开关**和 **`wb-pet.exe`** 两项都开着（注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\PushNotifications\ToastEnabled` 为 `1`）；总开关关闭时通知只被系统丢弃，宠物侧日志不会有任何报错。前台为全屏应用时系统也可能只把通知收进通知中心而不弹横幅
- 离线自测（不需要 WorkBuddy 宿主）：`python tools\selftest_bridge.py`——在 `%LOCALAPPDATA%\wb-pet\selftest\` 隔离跑三项：喂 JSON 验事件字段/隐私/原子写/ACL、畸形输入仍落最小事件且退出码 0、隔离副本上装卸 hook 的条数对比；不读写真实 `settings.json` 与事件目录，跑完自动清理

### 5. 隐私边界

`wb-pet-bridge.exe` 只读取 Hook stdin JSON 里的枚举与 ID。事件文件仅含：`v`、`id`、`event`、`ts`、`session_id`（截前 16 位）、`cwd_name`（路径末级目录名，≤40 字）、`kind`，以及 `PermissionRequest` 时的 `tool`（工具名，≤32 字）；`PreToolUse` 心跳只记 `kind=activity`，连 `tool_name` 都不落盘。

**不读取、不落盘**：`transcript_path`、`last_assistant_message`、`message`、`prompt`、`tool_input`（含 `command` / `description`）、`error_message` 等任何正文。事件文件只写在本机 `%LOCALAPPDATA%` 下，不上传网络；bridge 恒以退出码 0 结束、stdout 为空，不干预宿主对 hook 结果的判断。

---

## 六、常见问题（FAQ）

**Q：一定要自己装 Rust 编译吗？**
不用。到 [Releases](https://github.com/ClutchBear/workbuddy-whale-girl/releases) 下载现成的 zip，解压双击即可，见[开头的下载说明](#直接下载免编译)。

**Q1：启动后什么都没有 / 立绘不显示？**
确认 exe 旁边有 `assets/` 目录且非空。日志里会写「扫描到 N 张立绘」；为 0 就是路径不对。

**Q2：桌宠被莫名杀掉？**
exe 必须改名（如 `wb-pet.exe`）。WorkBuddy 主程序会按进程名强杀 `workbuddy-pet.exe`。

**Q3：右键没反应？**
要点在立绘**不透明**的地方（透明区域是穿透的）。换装后体型变化会改变可点区域。

**Q4：天气测试连接一直没结果？**
1) 看日志 `weather_test:` 行（强制输出，不受 trace 开关限制）；2) 检查网络能否访问 `geocoding-api.open-meteo.com`；3) 城市名支持中文/拼音（Open-Meteo geocoding）。

**Q5：宠物后面出现灰色方框 / 跳动的线？**
这是天气特效，旧版本有「半透明色被预乘管线吃成灰」的渲染 bug，当前版本已修复。若仍复现请带 `WORKBUDDY_PET_TRACE=1` 的日志提 issue。

**Q6：任务栏/资源管理器里图标没更新？**
Windows 图标缓存，换个目录看或重启资源管理器即可。

**Q7：设置页文字发虚 / 看不清？**
旧版本存在 GDI 文字 alpha 重建 bug，重新拉取最新代码构建即可。

**Q8：怎么彻底退出？**
右键菜单「退出」，或点过窗口后按 ESC。

**Q9：Agent 通知怎么装 / 怎么关？**
装：`.\wb-pet-bridge.exe --install-hook`；静音：设 `WORKBUDDY_PET_NOTIFY=0` 或 `WORKBUDDY_PET_TOAST=0`；卸载：`.\wb-pet-bridge.exe --uninstall-hook`。详见[第五节 · Agent 通知](#五agent-通知)。

---

## 七、代码结构

> 每个文件的职责、想改 X 该动哪个文件、改代码铁律见 [ARCHITECTURE.md](ARCHITECTURE.md)。

```
src/
├── main.rs         # 只做装配：crate 属性 + mod 声明 + fn main()
├── bin/
│   └── bridge.rs   # wb-pet-bridge：Hook stdin → 事件文件；--install-hook / --uninstall-hook / --hook-status / --test-notify
├── log.rs          # 日志（写 exe 同目录 workbuddy-pet.log）
├── platform/       # 平台原语（Win32），**不认识 App**
│   ├── mod.rs      #   时间 / 显示器工作区 / 默认落点
│   ├── menu.rs     #   右键菜单与菜单项 id（M_*）
│   └── tray.rs     #   托盘图标（添加 / 更新 / 移除 / HICON 生成 / NIF_INFO 通知气泡）
├── app/            # 应用层（App 定义在 mod.rs）
│   ├── mod.rs      #   App 结构体、消息常量、全局槽、子模块装配
│   ├── boot.rs     #   单实例 / 建窗 / 起线程 / 开场与跨日
│   ├── sample.rs   #   WorkBuddy 会话库只读采样
│   ├── notify.rs   #   Hook 事件轮询 → 气泡 / 立绘 / 托盘通知（节流、归档）
│   ├── speech.rs   #   气泡打字机 / 台词挑选 / 姿势与情绪
│   ├── events.rs   #   养成事件入口（已停用为空实现）/ 主动关怀
│   ├── fx.rs       #   粒子与头顶大表情
│   ├── interact.rs #   点击吉祥物 / 菜单命令 / 键盘与文本编辑
│   ├── pointer.rs  #   拖动 / 甩动惯性 / 点击分发 / 窗口显隐
│   ├── game.rs     #   小游戏（入口已移除，保留备用）
│   ├── tick.rs     #   主循环（状态机推进与各项定时）
│   ├── paint.rs    #   重绘 / 贴屏（UpdateLayeredWindow）/ 列表页滚动上限
│   ├── physics.rs  #   速度采样 / 缓动 / 松手回弹
│   └── wndproc.rs  #   窗口过程与消息分发（含同线程重入守卫）
├── render.rs       # Canvas（预乘 alpha 软光栅）/ 主题 / 各页面绘制 / 天气特效
├── core.rs         # 动画状态机（姿态 / 情绪 / 气泡 / 换装时序）
├── assets.rs       # 立绘 / emoji 资源加载
├── state.rs        #   设置与运行状态存档（serde JSON）
├── data.rs         #   台词 / 任务 / 成就等静态数据（任务与成就已停用）
├── weather.rs      # Open-Meteo 客户端（WinHTTP，5s/10s 超时，后台线程）
├── update.rs       # 检查更新：GitHub Releases 最新 tag 与当前版本比对（只提示不自动替换）
tools/              # 图标资源、自测脚本（selftest_pet.py / selftest_bridge.py）、数据生成
examples/           # gen_icon.rs（ico 生成）、alpha_check.rs（alpha 通道验证）
```

分层约定：`platform/` 只依赖 Win32，不依赖应用状态；`app/` 的各子模块都是
`App` 定义处的**后代模块**——按 Rust 的可见性规则天然能访问它的私有字段，
所以 `App` 的 70+ 个字段不必逐个 `pub`，字段访问路径保持扁平（`app.pose` 而非
`app.anim.pose`）。收益是：改气泡动画时，`speech.rs` / `paint.rs` 里的函数
不再和拖拽惯性、主动关怀挤在同一个 2531 行文件里。

## 八、许可与致谢

本项目以 **MIT 许可**发布，见 [`LICENSE`](LICENSE)。这是一个**非官方移植版**，与上游作者无隶属关系。

**上游**：[dsh-whale-musume](https://github.com/Sutera-Diffusus/dsh-whale-musume)（MIT，Copyright (c) 2026 Sutera-Diffusus）。

本项目复用了上游的以下内容，其原始版权声明已完整保留于 [`LICENSE-upstream`](LICENSE-upstream)：

| 复用什么 | 位置 |
|---|---|
| 全套立绘（92 张 WEBP，字节级同源） | `assets/*.webp`（唯一来源）、`dist/assets/*`（运行时副本，不入库）；自测夹具 `_selftest/assets/*.webp` 每次跑自测时从根 `assets/` 复制（不入库） |
| 预览截图（`preview.png` 实拍自本项目运行画面，画面中的立绘版权归上游） | `preview.png` |
| 任务 / 成就 / 称号 / 台词数据（由 `tools/gen-data.mjs` 从上游 `whale-moe-core.js` 原样导出） | `src/data.rs`（文件头已标注上游仓库地址） |
| 状态机语义与交互设计（Rust 重实现） | `src/core.rs` |

**其他第三方素材**：

- emoji 图标（236 张 PNG）来自 [Twemoji](https://github.com/jdecked/twemoji)（MIT）。
- exe 图标（`tools/pet.ico`）由上游立绘 `assets/idle-cute.webp` 裁剪生成。

**依赖库**：`windows` / `image` / `serde` / `serde_json`（MIT OR Apache-2.0）、`rusqlite` / `libsqlite3-sys`（MIT，内含 Public Domain 的 SQLite）。全部与 MIT 兼容，无 copyleft 传染。

**完整依赖许可清单**（69 个 crate 逐项列出，含运行时/构建期分类）见 [`THIRD-PARTY-LICENSES.md`](THIRD-PARTY-LICENSES.md)。


