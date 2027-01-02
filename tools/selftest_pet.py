"""workbuddy-pet 隔离自测：用假库驱动状态迁移，验证 idle / working / stale / error 四态。

用法：python selftest_pet.py
"""
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import time

# 项目根 = 本文件所在 tools/ 的上一级。
# （原先写死成搬家前的 D:\work\demo\workbuddy-pet-native，项目搬走后这脚本就废了。）
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TDIR = os.path.join(ROOT, "_selftest")
DB = os.path.join(TDIR, "fake.db")
EXE = os.path.join(TDIR, "workbuddy-pet.exe")
LOG = os.path.join(TDIR, "workbuddy-pet.log")
# 待测产物，可用 --exe 覆盖（做「重构前 vs 重构后」对照自测时用得上）
EXE_SRC = os.path.join(ROOT, "target", "release", "workbuddy-pet.exe")

now_ms = lambda: int(time.time() * 1000)


def kill():
    # errors="replace"：taskkill 在本机以 GBK 输出，别让解码失败打断整个测试
    # 两个进程名都杀：旧名 workbuddy-pet.exe 与现役 wb-pet.exe（单实例互斥体会拦住自测）
    for name in ("workbuddy-pet.exe", "wb-pet.exe"):
        subprocess.run(["taskkill", "/F", "/IM", name],
                       capture_output=True, text=True, errors="replace")


def make_db(rows):
    """rows: [(id, status, deleted_at, updated_at_delta_ms, title, cwd)]

    原地事务更新，不删除 DB 文件：删文件重建会留下「文件已建、表还没建」的空窗，
    采样线程读到空库会误判成全部完成，把上一轮状态清零。
    """
    con = sqlite3.connect(DB, timeout=5)
    con.execute(
        "CREATE TABLE IF NOT EXISTS sessions (id TEXT, status TEXT, deleted_at INTEGER,"
        " updated_at INTEGER, title TEXT, cwd TEXT, is_background_automation INTEGER)"
    )
    now = now_ms()
    with con:
        con.execute("DELETE FROM sessions")
        for row in rows:
            sid, status, deleted, delta = row[:4]
            title = row[5 - 1] if len(row) > 4 else ""
            cwd = row[5] if len(row) > 5 else ""
            bg = row[6] if len(row) > 6 else 0
            con.execute(
                "INSERT INTO sessions VALUES (?,?,?,?,?,?,?)",
                (sid, status, None if deleted is None else now + deleted, now + delta, title, cwd, bg),
            )
    con.close()


EVT = os.path.join(TDIR, "events")
EVT_SEQ = 0


def emit(kind, session, cwd=""):
    """直接写一条事件文件模拟 bridge（kind=activity 即 PreToolUse 心跳）"""
    global EVT_SEQ
    EVT_SEQ += 1
    ts = now_ms()
    with open(os.path.join(EVT, f"{ts}_{EVT_SEQ}.json"), "w", encoding="utf-8") as f:
        json.dump({"v": 1, "kind": kind, "session_id": session, "cwd_name": cwd,
                   "ts": ts, "test": True}, f)


def log_text():
    with open(LOG, encoding="utf-8", errors="replace") as f:
        return f.read()


def step(title, rows, wait):
    print(f"\n--- {title} ---")
    make_db(rows)
    time.sleep(wait)


def main():
    global EXE_SRC
    argv = sys.argv[1:]
    if "--exe" in argv:
        EXE_SRC = os.path.abspath(argv[argv.index("--exe") + 1])
    if not os.path.exists(EXE_SRC):
        sys.exit("找不到待测产物：%s（先 cargo build --release）" % EXE_SRC)
    print("待测产物 = %s" % EXE_SRC)

    kill()
    time.sleep(1)
    # _selftest/ 整体是运行期产物（.gitignore 已忽略）：每次重建 assets 夹具，统一从根 assets/ 复制
    kill()
    time.sleep(1)
    shutil.rmtree(os.path.join(TDIR, "assets"), ignore_errors=True)
    os.makedirs(os.path.join(TDIR, "assets"), exist_ok=True)
    for f in (DB, DB + "-wal", DB + "-shm", LOG):
        if os.path.exists(f):
            os.remove(f)
    shutil.copy(EXE_SRC, TDIR)
    # 夹具：只复制自测会用到的几张立绘（根 assets/ 是唯一来源）
    missing = []
    for n in ("idle-cute.webp", "running.webp", "sleep.webp"):
        src = os.path.join(ROOT, "assets", n)
        if not os.path.exists(src):
            missing.append(n)
            continue
        shutil.copy(src, os.path.join(TDIR, "assets", n))
    if missing:
        sys.exit("自测夹具缺失：%s（应在根 assets/ 里）" % ", ".join(missing))

    env = dict(os.environ)
    env["WORKBUDDY_DB"] = DB
    # 待审批兜底（日志尾随）用隔离的 WorkBuddy 日志根
    WLOGS = os.path.join(TDIR, "wlogs")
    WDAY = os.path.join(WLOGS, "2026-12-24")
    WLOG = os.path.join(WDAY, "space__selftest.log")
    shutil.rmtree(WLOGS, ignore_errors=True)
    os.makedirs(WDAY, exist_ok=True)
    open(WLOG, "w", encoding="utf-8").close()
    env["WORKBUDDY_PET_LOGROOT"] = WLOGS
    # 隔离事件目录：别让自测宠物把真实通知事件吃掉/被真实心跳干扰
    shutil.rmtree(EVT, ignore_errors=True)
    os.makedirs(EVT, exist_ok=True)
    env["WORKBUDDY_PET_EVENTS"] = EVT
    # 开 trace：四态迁移的判定日志走 logf（默认关闭），不开的话日志是空的
    env["WORKBUDDY_PET_TRACE"] = "1"
    # 自测的假会话不能往用户桌面弹真实 Windows 托盘通知（否则会看到 body=u 之类的假提醒）
    env["WORKBUDDY_PET_TOAST"] = "0"
    # 假装 WorkBuddy 主进程 30 分钟前启动：updated_at 晚于它 = 本次运行的任务；
    # 早于它 = 上次崩溃残留的幽灵行（判定不依赖机器上真实 WorkBuddy 是否在跑）
    env["WORKBUDDY_PET_WB_START_MS"] = str(now_ms() - 30 * 60 * 1000)
    proc = subprocess.Popen([EXE], cwd=TDIR, env=env)
    print(f"已启动 pid={proc.pid} WORKBUDDY_DB={DB}")

    step("① 只有已完成会话 → 期望 idle",
         [("a", "completed", None, -600_000, "", r"D:\proj\a"),
          ("b", "archived", None, -900_000, "", r"D:\proj\b")], 5)

    step("② 两条 working（心跳新鲜）+ 一条已删除的 working → 期望 working / active=2 / 标题=写文档",
         [("a", "completed", None, -600_000, "", r"D:\proj\a"),
          ("c", "working", None, -2_000, "写文档", r"D:\proj\doc"),
          ("d", "working", None, -300, "", r"D:\proj\deploy"),
          ("e", "working", -5_000, -1_000, "已删", r"D:\proj\dead")], 5)

    step("③ working 且属于上次运行残留（2 小时前，早于本次 WorkBuddy 启动时刻）→ 期望 stale（悬挂保护）",
         [("c", "working", None, -2 * 3600 * 1000, "卡住了", r"D:\proj\stuck")], 5)

    step("④ 库里没有任何会话 → 期望 idle", [], 5)

    print("\n--- ⑤ 删掉库文件 → 期望 error ---")
    for f in (DB, DB + "-wal", DB + "-shm"):
        if os.path.exists(f):
            os.remove(f)
    time.sleep(5)

    step("⑥ 重建库，回到 working → 期望恢复 working（标题取 cwd 末段）",
         [("c", "working", None, -500, "", ROOT)], 5)

    # ⑦⑧ 每日任务（后台自动化 / cwd 末级「每日任务」）对宠物完全不可见：
    # 不切工作状态、不弹气泡、不播动作、不留任何日志
    print("\n--- ⑦ 先回到空闲 ---")
    make_db([("a", "completed", None, -600_000, "", r"D:\proj\a")])
    time.sleep(4)
    p_d = len(log_text())
    print("\n--- ⑦ 每日任务 working（is_background_automation=1）→ 期望仍空闲、无工作日志 ---")
    make_db([("t", "working", None, -500, "每日任务·测试", r"D:\workbuddy\space\每日任务", 1)])
    time.sleep(5)
    tail = log_text()[p_d:]
    ticks = [l for l in tail.splitlines() if "tick alive" in l]
    last = ticks[-1] if ticks else ""
    print("⑦a 期望 base=idle-cute ->", "OK" if "base=idle-cute" in last else "BAD: " + last)
    print("⑦b 不应出现「工作完成」/每日任务日志 ->",
          "OK" if ("工作完成" not in tail and "每日任务" not in tail) else "BAD")

    p_d = len(log_text())
    print("\n--- ⑧ 每日任务完成 → 期望仍空闲、无完成动作、无日志 ---")
    make_db([("t", "completed", None, -100, "每日任务·测试", r"D:\workbuddy\space\每日任务", 1)])
    time.sleep(5)
    tail = log_text()[p_d:]
    ticks = [l for l in tail.splitlines() if "tick alive" in l]
    last = ticks[-1] if ticks else ""
    print("⑧a 期望 base=idle-cute ->", "OK" if "base=idle-cute" in last else "BAD: " + last)
    print("⑧b 不应出现 mood=success / 工作完成 ->",
          "OK" if ("mood=success@" not in tail and "工作完成" not in tail) else "BAD")

    # ⑨ 对照：普通会话完成应走「已提示」分支
    step("⑨ 普通会话 working",
         [("u", "working", None, -500, "普通任务", r"D:\workbuddy\space", 0)], 4)
    step("⑩ 普通会话完成 → 期望日志出现「工作完成（1 个会话），已提示」",
         [("u", "completed", None, -100, "普通任务", r"D:\workbuddy\space", 0)], 4)

    # ⑪⑫ 待审批兜底：模拟 WorkBuddy 会话日志进入/离开 waiting_for_permission
    step("⑪ 普通会话 working（准备触发待确认日志）",
         [("u", "working", None, -500, "普通任务", r"D:\workbuddy\space", 0)], 3)
    with open(WLOG, "a", encoding="utf-8") as f:
        f.write("[2026/12/24 02:53:27.379] [Info] [pid=1] [SessionRunStateMachine] transition"
                " | sessionId=u | event=WAITING_FOR_PERMISSION | from=tool_executing"
                " | to=waiting_for_permission | lifecycle=waiting | busy=true"
                " | queueBusy=true | elapsedSinceLastTransitionMs=1440 | toolName=Bash\n")
    # 等 8 秒（超过气泡 4.5 秒寿命与 7 秒重弹间隔）：气泡应常驻、托盘通知应重弹
    time.sleep(8)
    mid = log_text()
    ticks = [l for l in mid.splitlines() if "tick alive" in l]
    last_tick = ticks[-1] if ticks else ""
    print("⑪ 期望日志出现「perm-wait: 检测到等待确认」 ->",
          "OK" if "perm-wait: 检测到等待确认 session=u" in mid else "MISSING")
    print("⑪b 等待超过气泡寿命后气泡仍在 ->",
          "OK" if "bubble=" in last_tick and "bubble=0/0" not in last_tick else "BAD: " + last_tick)
    print("⑪c 托盘通知重弹 ->",
          "OK" if "perm-wait: 重弹托盘通知" in mid else "MISSING")
    with open(WLOG, "a", encoding="utf-8") as f:
        f.write("[2026/12/24 02:53:38.741] [Info] [pid=1] [SessionRunStateMachine] transition"
                " | sessionId=u | event=TOOL_STARTED | from=waiting_for_permission"
                " | to=tool_executing | lifecycle=running | busy=true\n")
    time.sleep(3)
    with open(LOG, encoding="utf-8", errors="replace") as f:
        txt = f.read()
    print("⑫ 期望日志出现「perm-wait: 已离开等待确认」 ->",
          "OK" if "perm-wait: 已离开等待确认" in txt else "MISSING")

    # ⑬⑭⑮ 多任务判活：DB updated_at 冻结的长任务靠 Hook 心跳保持 working
    print("\n--- ⑬ 多任务：B 的 DB 时间戳在 3 小时前，但有 Hook 心跳 → 应保持 running ---")
    p0 = len(log_text())
    make_db([
        ("a1-task_session", "working", None, -500, "挂机破坏神", ROOT, 0),
        ("b2-long_task_sess", "working", None, -3 * 3600 * 1000, "长任务", ROOT, 0),
    ])
    emit("activity", "b2-long_task_s")
    time.sleep(6)
    tail = log_text()[p0:]
    print("⑬ 期望 base=running ->", "OK" if "base=running" in tail else "MISSING")

    print("\n--- ⑭ A 完成（Stop+DB completed），B 仍在跑 → 不应弹完成、应保持 running ---")
    p1 = len(log_text())
    make_db([
        ("a1-task_session", "completed", None, -100, "挂机破坏神", ROOT, 0),
        ("b2-long_task_sess", "working", None, -3 * 3600 * 1000, "长任务", ROOT, 0),
    ])
    emit("completed", "a1-task_sessio")
    time.sleep(6)
    tail = log_text()[p1:]
    print("⑭a 期望 base=running ->", "OK" if "base=running" in tail else "MISSING")
    print("⑭b 不应出现「工作完成」 ->", "OK" if "工作完成" not in tail else "BAD")

    print("\n--- ⑮ B 也完成（Stop+DB completed）→ 应走「工作完成（1 个会话），已提示」 ---")
    p2 = len(log_text())
    make_db([
        ("a1-task_session", "completed", None, -100, "挂机破坏神", ROOT, 0),
        ("b2-long_task_sess", "completed", None, -100, "长任务", ROOT, 0),
    ])
    emit("completed", "b2-long_task_s")
    time.sleep(5)
    tail = log_text()[p2:]
    print("⑮ 期望「工作完成（1 个会话），已提示」 ->",
          "OK" if "工作完成（1 个会话），已提示" in tail else "MISSING")

    print("\n--- ⑯ 幽灵每日任务行（updated 3 小时前、无心跳）+ 普通任务 → 完成应照常提示 ---")
    p3 = len(log_text())
    make_db([
        ("z-ghost_daily", "working", None, -3 * 3600 * 1000, "备份", ROOT + r"\每日任务", 1),
        ("t2-real_task", "working", None, -500, "普通任务", ROOT, 0),
    ])
    time.sleep(5)
    tail = log_text()[p3:]
    print("⑯a 期望 base=running ->", "OK" if "base=running" in tail else "MISSING")
    p4 = len(log_text())
    make_db([
        ("z-ghost_daily", "working", None, -3 * 3600 * 1000, "备份", ROOT + r"\每日任务", 1),
        ("t2-real_task", "completed", None, -100, "普通任务", ROOT, 0),
    ])
    time.sleep(5)
    tail = log_text()[p4:]
    print("⑯b 期望「工作完成（1 个会话），已提示」 ->",
          "OK" if "工作完成（1 个会话），已提示" in tail else "MISSING")
    print("⑯c 不应出现每日任务日志 ->", "OK" if "每日任务" not in tail else "BAD")

    # ⑲⑳ 其他会话在工作时，每日任务开始/完成也不应干扰：不触发开工/完成动作
    print("\n--- ⑲ 普通会话工作中，每日任务开始 → 期望不触发开工动作（保持 running） ---")
    make_db([
        ("t2-real_task", "working", None, -500, "普通任务", ROOT, 0),
    ])
    time.sleep(4)
    p5 = len(log_text())
    make_db([
        ("t2-real_task", "working", None, -500, "普通任务", ROOT, 0),
        ("d3-daily_job", "working", None, -500, "每日任务·测试", ROOT + r"\每日任务", 1),
    ])
    time.sleep(5)
    tail = log_text()[p5:]
    ticks = [l for l in tail.splitlines() if "tick alive" in l]
    last = ticks[-1] if ticks else ""
    print("⑲a 期望 base=running ->", "OK" if "base=running" in last else "BAD: " + last)
    print("⑲b 不应出现「工作完成」/每日任务日志 ->",
          "OK" if ("工作完成" not in tail and "每日任务" not in tail) else "BAD")

    print("\n--- ⑳ 每日任务完成（普通会话仍在工作）→ 无完成动作；普通任务完成仍只提示一次 ---")
    p6 = len(log_text())
    make_db([
        ("t2-real_task", "working", None, -500, "普通任务", ROOT, 0),
        ("d3-daily_job", "completed", None, -100, "每日任务·测试", ROOT + r"\每日任务", 1),
    ])
    time.sleep(5)
    tail = log_text()[p6:]
    print("⑳a 不应出现「工作完成」/mood=success ->",
          "OK" if ("工作完成" not in tail and "mood=success@" not in tail) else "BAD")
    p7 = len(log_text())
    make_db([
        ("t2-real_task", "completed", None, -100, "普通任务", ROOT, 0),
        ("d3-daily_job", "completed", None, -100, "每日任务·测试", ROOT + r"\每日任务", 1),
    ])
    time.sleep(5)
    tail = log_text()[p7:]
    print("⑳b 期望「工作完成（1 个会话），已提示」 ->",
          "OK" if "工作完成（1 个会话），已提示" in tail else "MISSING")
    print("⑳c 不应出现每日任务日志 ->", "OK" if "每日任务" not in tail else "BAD")

    # ㉑㉒ 长命令判活：updated_at 是本轮开跑时刻，长命令跑十几分钟也不刷新；
    # 只要晚于本次 WorkBuddy 启动时刻（且没有 hook 心跳），仍应保持 working
    print("\n--- ㉑ 长任务：updated_at 在 20 分钟前（> STALE_MS）但晚于本次 WorkBuddy 启动时刻、无 Hook 心跳 → 期望保持 running ---")
    make_db([("l1-long_cmd_sess", "working", None, -20 * 60 * 1000, "长命令", ROOT, 0)])
    time.sleep(5)
    ticks = [l for l in log_text().splitlines() if "tick alive" in l]
    last = ticks[-1] if ticks else ""
    # 标题「长命令」含工具关键词「命令」→ 工具细分姿势 work-slack-phone 也算工作态
    ok_work = "base=running" in last or "base=work-" in last
    print("㉑ 期望工作态（base=running 或工具细分姿势）->", "OK" if ok_work else "BAD: " + last)
    p8 = len(log_text())
    print("\n--- ㉒ 长任务结束（DB completed + Stop）→ 应走「工作完成（1 个会话），已提示」 ---")
    make_db([("l1-long_cmd_sess", "completed", None, -100, "长命令", ROOT, 0)])
    emit("completed", "l1-long_cmd_s")
    time.sleep(5)
    tail = log_text()[p8:]
    print("㉒ 期望「工作完成（1 个会话），已提示」 ->",
          "OK" if "工作完成（1 个会话），已提示" in tail else "MISSING")

    # ⑰⑱ 日志轮转（旧文件改名 .old.log + 新建同名 .log）：新出现的 .old.log 不能
    # 把历史里的等待行重放成假警报；轮转后的新文件仍要能侦测
    shutil.move(WLOG, WLOG + ".old.log")
    open(WLOG, "w", encoding="utf-8").close()
    n0 = log_text().count("检测到等待确认")
    time.sleep(3)
    n1 = log_text().count("检测到等待确认")
    print("⑰ 轮转后不重放旧文件历史 ->", "OK" if n1 == n0 else "BAD")

    with open(WLOG, "a", encoding="utf-8") as f:
        f.write("[2026/12/24 04:00:00.000] [Info] [pid=1] [SessionRunStateMachine] transition"
                " | sessionId=u | event=WAITING_FOR_PERMISSION | from=tool_executing"
                " | to=waiting_for_permission | lifecycle=waiting | busy=true\n")
    time.sleep(3)
    n2 = log_text().count("检测到等待确认")
    print("⑱ 轮转后的新日志文件仍能侦测 ->", "OK" if n2 == n1 + 1 else "MISSING")

    print("\n================ 日志 ================")
    with open(LOG, encoding="utf-8", errors="replace") as f:
        print(f.read())
    kill()


if __name__ == "__main__":
    os.environ["WORKBUDDY_DB"] = DB
    main()
