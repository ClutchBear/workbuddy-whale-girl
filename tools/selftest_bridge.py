"""wb-pet-bridge 自测：对应设计清单 §9.1 三用例，无需 WorkBuddy 宿主。

用法：python tools/selftest_bridge.py [--exe <wb-pet-bridge.exe>]

用例 1  喂 JSON：Stop(completed/cancelled/未知值) / StopFailure / Notification(permission_prompt/idle_prompt) /
        PermissionRequest / PreToolUse(activity 心跳) → 检查事件文件字段、隐私字段不落盘、
        原子写无 .tmp 残留、文件 ACL 不含普通用户组；另验心跳 30 秒节流与明确事件后复位
用例 2  畸形输入：非法 JSON / 空 stdin / null / 数组 → 仍落最小事件且退出码 0
用例 3  settings.json 隔离副本：基线 → --install-hook（5 事件每事件 +1、原条目不动、二次运行幂等、有备份）
        → --uninstall-hook（JSON 复原如初、二次运行无副作用）

隔离方式：事件目录与 settings 副本都放在 %LOCALAPPDATA%\\wb-pet\\selftest\\ 下
（与生产 %LOCALAPPDATA%\\wb-pet\\events 同源 ACL，权限检查才有意义），
通过 WORKBUDDY_PET_EVENTS / WORKBUDDY_SETTINGS 注入，**不读写真实的 settings.json 与事件目录**。
"""
import glob
import json
import os
import re
import shutil
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EVENTS_ALL = ["Stop", "StopFailure", "Notification", "PermissionRequest", "PreToolUse"]

# 工作目录：镜像生产位置（%LOCALAPPDATA%\wb-pet），继承用户目录 ACL
WORK = os.path.join(os.environ.get("LOCALAPPDATA") or os.path.join(os.environ.get("USERPROFILE", ""), "AppData", "Local"),
                    "wb-pet", "selftest")
EVENTS = os.path.join(WORK, "events")
SETTINGS = os.path.join(WORK, "settings.json")

now_ms = lambda: int(time.time() * 1000)
FAILS = []
PASSES = 0


def check(cond, msg, detail=""):
    global PASSES
    if cond:
        PASSES += 1
        print("    [OK]   %s" % msg)
    else:
        FAILS.append(msg)
        print("    [FAIL] %s%s" % (msg, ("  <- " + str(detail)) if detail else ""))


def run_bridge(exe, args, stdin_bytes=b"", timeout=20):
    env = dict(os.environ)
    env["WORKBUDDY_PET_EVENTS"] = EVENTS
    env["WORKBUDDY_SETTINGS"] = SETTINGS
    p = subprocess.run([exe] + args, input=stdin_bytes, capture_output=True, timeout=timeout, env=env)
    return p.returncode, p.stdout.decode("utf-8", "replace"), p.stderr.decode("utf-8", "replace")


def reset_events():
    if os.path.isdir(EVENTS):
        shutil.rmtree(EVENTS)
    os.makedirs(EVENTS, exist_ok=True)
    # 心跳节流戳（与事件目录同级）也一起清，保证用例间互不影响
    stamp = os.path.join(WORK, ".activity-stamp")
    if os.path.exists(stamp):
        os.remove(stamp)


def event_files():
    if not os.path.isdir(EVENTS):
        return []
    return sorted(f for f in os.listdir(EVENTS) if f.endswith(".json"))


def tmp_leftovers():
    if not os.path.isdir(EVENTS):
        return []
    return sorted(f for f in os.listdir(EVENTS) if f.endswith(".tmp") or f.startswith("."))


def acl_principals(path):
    """解析 icacls 输出的授权主体列表（Windows 权限检查用）。"""
    p = subprocess.run(["icacls", path], capture_output=True, timeout=20)
    txt = p.stdout.decode("mbcs", "replace") if os.name == "nt" else p.stdout.decode("utf-8", "replace")
    txt = txt.replace(path, "")
    return re.findall(r"([^\r\n:]+?):((?:\([A-Za-z,]+\))+)", txt)


def check_acl(path):
    entries = acl_principals(path)
    principals = [x[0].strip() for x in entries]
    bad = [x for x in principals if re.search(r"(?i)everyone|builtin\\users|authenticated users|所有人|用户组", x)]
    check(bool(principals), "ACL 可读取（%d 条）" % len(principals), principals)
    check(not bad, "ACL 不含 Everyone / Users / Authenticated Users", bad)
    user = os.environ.get("USERNAME", "")
    ok_user = any(("\\" + user).lower() in x.lower() or x.lower() == user.lower() or "system" in x.lower()
                  for x in principals)
    check(ok_user, "ACL 仅限当前用户/系统/管理员（当前用户 %s 在列）" % user, principals)


# ---------------------------- 用例 1：喂 JSON ----------------------------

def case1(exe):
    print("\n=== 用例 1：喂 JSON，检查事件字段 / 隐私 / 原子写 / 权限 ===")
    long_tool = "mcp__very_long_tool_name_" + "x" * 30          # > 32 字符
    long_cwd = "D:\\proj\\" + "d" * 50                           # 末级目录名 > 40 字符
    cases = [
        dict(name="Stop + completed（带隐私字段）", ev="Stop", expect="completed",
             payload={"session_id": "abcdef0123456789EXTRA_TAIL", "cwd": "D:\\proj\\secret-folder\\",
                      "stop_reason": "completed",
                      "transcript_path": "C:\\secret\\SECRET_TRANSCRIPT_7b1c.jsonl",
                      "last_assistant_message": "SECRET_LAST_MSG_9f3a",
                      "prompt": "SECRET_PROMPT_2d8e", "message": "SECRET_MSG_0011"},
             session="abcdef0123456789", cwd_name="secret-folder", tool=None,
             secrets=["SECRET_TRANSCRIPT_7b1c", "SECRET_LAST_MSG_9f3a", "SECRET_PROMPT_2d8e", "SECRET_MSG_0011"]),
        dict(name="Stop + cancelled", ev="Stop", expect="interrupted",
             payload={"session_id": "sess-cancel-01", "cwd": "D:\\proj\\doc", "stop_reason": "cancelled"},
             session="sess-cancel-01", cwd_name="doc", tool=None, secrets=[]),
        dict(name="Stop + 未知 stop_reason（按中断兜底）", ev="Stop", expect="interrupted",
             payload={"session_id": "sess-unknown-1", "cwd": "D:\\proj\\doc", "stop_reason": "max_turns"},
             session="sess-unknown-1", cwd_name="doc", tool=None, secrets=[]),
        dict(name="StopFailure（带 error_message）", ev="StopFailure", expect="failed",
             payload={"session_id": "sess-fail-0001", "cwd": "E:\\work\\deploy\\",
                      "error_message": "SECRET_ERR_4c2d"},
             session="sess-fail-0001", cwd_name="deploy", tool=None, secrets=["SECRET_ERR_4c2d"]),
        dict(name="Notification + permission_prompt", ev="Notification", expect="awaiting_approval",
             payload={"session_id": "sess-noti-0001", "notification_type": "permission_prompt",
                      "message": "SECRET_MSG_0011"},
             session="sess-noti-0001", cwd_name="", tool=None, secrets=["SECRET_MSG_0011"]),
        dict(name="Notification + idle_prompt（按设计忽略）", ev="Notification", expect=None,
             payload={"session_id": "sess-idle-0001", "notification_type": "idle_prompt"},
             session="", cwd_name="", tool=None, secrets=[]),
        dict(name="PermissionRequest（带 tool_input.command）", ev="PermissionRequest", expect="awaiting_approval",
             payload={"session_id": "sess-perm-0001", "cwd": "D:\\proj\\doc", "tool_name": "Bash",
                      "tool_input": {"command": "SECRET_CMD_5a6f"}},
             session="sess-perm-0001", cwd_name="doc", tool="Bash", secrets=["SECRET_CMD_5a6f"]),
        dict(name="PermissionRequest（超长 tool_name / cwd 截断）", ev="PermissionRequest", expect="awaiting_approval",
             payload={"session_id": "sess-perm-0002", "cwd": long_cwd, "tool_name": long_tool},
             session="sess-perm-0002", cwd_name="d" * 40, tool=long_tool[:32], secrets=[]),
        dict(name="PreToolUse（activity 心跳，带 tool_input.command）", ev="PreToolUse", expect="activity",
             payload={"session_id": "sess-pre-0001", "cwd": "D:\\proj\\doc", "tool_name": "Bash",
                      "tool_input": {"command": "SECRET_CMD_5a6f"},
                      "transcript_path": "C:\\secret\\SECRET_TRANSCRIPT_7b1c.jsonl"},
             session="sess-pre-0001", cwd_name="doc", tool=None, secrets=["SECRET_CMD_5a6f", "SECRET_TRANSCRIPT_7b1c"]),
    ]

    for c in cases:
        print("  -- %s" % c["name"])
        reset_events()
        body = json.dumps(c["payload"], ensure_ascii=False).encode("utf-8")
        rc, out, err = run_bridge(exe, ["--source", "wb-pet", "--event", c["ev"]], body)
        check(rc == 0, "退出码 0", rc)
        check(out == "", "hook 模式 stdout 为空", repr(out[:80]))
        files = event_files()
        if c["expect"] is None:
            check(len(files) == 0, "不写事件文件（忽略）", files)
            check(not tmp_leftovers(), "无 .tmp 残留")
            continue
        check(len(files) == 1, "恰好 1 个事件文件", files)
        if len(files) != 1:
            continue
        name = files[0]
        path = os.path.join(EVENTS, name)
        check(re.fullmatch(r"\d+_\d+_\d+\.json", name) is not None, "文件名格式 <ms>_<seq>_<pid>.json", name)
        raw = open(path, "rb").read()
        try:
            obj = json.loads(raw.decode("utf-8"))
        except Exception as e:  # noqa: BLE001
            check(False, "事件文件是合法 JSON（原子写完整）", e)
            continue
        check(True, "事件文件是合法 JSON（原子写完整）")
        allowed = {"v", "id", "event", "ts", "session_id", "cwd_name", "kind", "tool"}
        extra = set(obj) - allowed
        check(not extra, "仅含白名单字段", sorted(extra))
        check(obj.get("v") == 1, "v == 1", obj.get("v"))
        check(obj.get("event") == c["ev"], "event == %s" % c["ev"], obj.get("event"))
        check(obj.get("kind") == c["expect"], "kind == %s" % c["expect"], obj.get("kind"))
        ts = obj.get("ts")
        check(isinstance(ts, int) and abs(now_ms() - ts) < 10_000, "ts 为当前毫秒时间戳", ts)
        check(isinstance(obj.get("id"), str) and obj["id"].startswith(str(ts) + "-"), "id 以 <ts>- 开头", obj.get("id"))
        check(obj.get("session_id") == c["session"], "session_id == %r" % c["session"], obj.get("session_id"))
        check(obj.get("cwd_name") == c["cwd_name"], "cwd_name == %r" % c["cwd_name"], obj.get("cwd_name"))
        check(len(obj.get("session_id", "")) <= 16 and len(obj.get("cwd_name", "")) <= 40, "session_id≤16 / cwd_name≤40")
        check(obj.get("tool") == c["tool"], "tool == %r" % c["tool"], obj.get("tool"))
        for s in c["secrets"]:
            check(s.encode("utf-8") not in raw, "隐私串未落盘：%s" % s)
        check(not tmp_leftovers(), "无 .tmp 残留")
        check_acl(path)

    # PreToolUse 心跳 30 秒节流：30s 内重复心跳只落第一个；明确事件（Stop）到达后复位
    print("  -- PreToolUse 心跳节流与明确事件复位")
    reset_events()
    pre = json.dumps({"session_id": "sess-throttle-1", "cwd": "D:\\proj\\doc", "tool_name": "Bash"},
                     ensure_ascii=False).encode("utf-8")
    rc, out, err = run_bridge(exe, ["--source", "wb-pet", "--event", "PreToolUse"], pre)
    check(rc == 0 and len(event_files()) == 1, "首次 PreToolUse 落盘 1 个事件", (rc, event_files()))
    rc, out, err = run_bridge(exe, ["--source", "wb-pet", "--event", "PreToolUse"], pre)
    check(rc == 0, "30s 内二次 PreToolUse 退出码 0", rc)
    check(len(event_files()) == 1, "30s 内二次 PreToolUse 被节流（事件数仍 1）", event_files())
    check(os.path.exists(os.path.join(WORK, ".activity-stamp")), "节流戳 .activity-stamp 已生成")
    stop = json.dumps({"session_id": "sess-throttle-1", "stop_reason": "completed"}).encode("utf-8")
    rc, out, err = run_bridge(exe, ["--source", "wb-pet", "--event", "Stop"], stop)
    check(rc == 0 and len(event_files()) == 2, "Stop 明确事件正常落盘", (rc, event_files()))
    rc, out, err = run_bridge(exe, ["--source", "wb-pet", "--event", "PreToolUse"], pre)
    check(rc == 0 and len(event_files()) == 3, "Stop 后 PreToolUse 节流已复位（再落 1 个）", event_files())
    kinds = []
    for f in event_files():
        with open(os.path.join(EVENTS, f), encoding="utf-8") as fh:
            kinds.append(json.load(fh).get("kind"))
    check(kinds == ["activity", "completed", "activity"], "事件顺序 activity → completed → activity", kinds)


# ---------------------------- 用例 2：畸形输入 ----------------------------

def case2(exe):
    print("\n=== 用例 2：畸形 JSON / 空 stdin，仍落最小事件且退出码 0 ===")
    inputs = [
        ("非法 JSON", b"{not json"),
        ("空 stdin", b""),
        ("null", b"null"),
        ("JSON 数组", b"[1,2,3]"),
    ]
    for name, body in inputs:
        print("  -- %s" % name)
        reset_events()
        rc, out, err = run_bridge(exe, ["--source", "wb-pet", "--event", "Stop"], body)
        check(rc == 0, "退出码 0", rc)
        check(out == "", "stdout 为空", repr(out[:80]))
        files = event_files()
        check(len(files) == 1, "恰好 1 个事件文件", files)
        if len(files) != 1:
            continue
        raw = open(os.path.join(EVENTS, files[0]), "rb").read()
        try:
            obj = json.loads(raw.decode("utf-8"))
        except Exception as e:  # noqa: BLE001
            check(False, "事件文件是合法 JSON", e)
            continue
        check(obj.get("kind") == "completed", "最小事件 kind == completed", obj.get("kind"))
        check(obj.get("v") == 1 and obj.get("event") == "Stop", "v == 1 / event == Stop", obj)
        check(obj.get("session_id") == "" and obj.get("cwd_name") == "", "session_id / cwd_name 为空串", obj)
        check("tool" not in obj, "无 tool 字段")
        check(not tmp_leftovers(), "无 .tmp 残留")


# ---------------------------- 用例 3：装卸 hook ----------------------------

def is_ours(cmd):
    return ("wb-pet-bridge" in cmd) or ("--source wb-pet" in cmd)


def hook_stats(path):
    with open(path, encoding="utf-8") as f:
        v = json.load(f)
    res = {}
    for ev in EVENTS_ALL:
        cmds = []
        for g in v.get("hooks", {}).get(ev, []) or []:
            for h in (g.get("hooks") or []):
                cmds.append(h.get("command", ""))
        res[ev] = dict(total=len(cmds), ours=sum(1 for c in cmds if is_ours(c)),
                       others=[c for c in cmds if not is_ours(c)])
    return res


def make_baseline():
    """从真实 settings.json 剥掉本桥条目得到「未安装」基线；没有则用同形夹具（AgentBro 4 事件 + tdrive 仅 Stop）。"""
    real = os.path.join(os.environ.get("USERPROFILE", ""), ".workbuddy", "settings.json")
    v = None
    src = "合成夹具"
    if os.path.exists(real):
        try:
            with open(real, encoding="utf-8") as f:
                v = json.load(f)
            src = real
        except Exception:  # noqa: BLE001
            v = None
    if v is None:
        v = {"hooks": {}}
    hooks = v.setdefault("hooks", {})
    if not isinstance(hooks, dict):
        hooks = v["hooks"] = {}
    for ev in EVENTS_ALL:
        arr = hooks.get(ev)
        if not isinstance(arr, list):
            arr = []
        kept = []
        for g in arr:
            hs = [h for h in (g.get("hooks") or []) if not is_ours(h.get("command", ""))]
            if hs:
                g2 = dict(g)
                g2["hooks"] = hs
                kept.append(g2)
        if not kept and src == "合成夹具":
            if ev == "Stop":
                kept = [{"matcher": "", "hooks": [
                    {"type": "command", "command": "C:/dummy/agentbro-bridge.exe --source workbuddy", "timeout": 8},
                    {"type": "command", "command": "powershell -File C:\\dummy\\tdrive_stop.ps1", "timeout": 8}]}]
            else:
                kept = [{"matcher": "*", "hooks": [
                    {"type": "command", "command": "C:/dummy/agentbro-bridge.exe --source workbuddy", "timeout": 8}]}]
        hooks[ev] = kept
    return v, src


def case3(exe):
    print("\n=== 用例 3：settings.json 隔离副本装卸 hook（条数对比） ===")
    baseline, src = make_baseline()
    print("  基线来源：%s（已剥离本桥条目）" % src)
    raw_baseline = json.dumps(baseline, ensure_ascii=False, indent=2) + "\n"
    with open(SETTINGS, "w", encoding="utf-8", newline="\n") as f:
        f.write(raw_baseline)

    base = hook_stats(SETTINGS)
    print("  基线条数：" + "  ".join("%s=%d" % (e, base[e]["total"]) for e in EVENTS_ALL))
    for ev in EVENTS_ALL:
        check(base[ev]["ours"] == 0, "基线 %s 无本桥条目" % ev, base[ev]["ours"])

    # hook-status 应报未安装
    rc, out, err = run_bridge(exe, ["--hook-status"])
    check(rc == 0, "--hook-status 退出码 0", rc)
    check(out.count("未安装") >= len(EVENTS_ALL), "--hook-status 五个事件均报未安装",
          out.count("未安装"))

    # 第一次安装
    rc, out, err = run_bridge(exe, ["--install-hook"])
    check(rc == 0, "--install-hook 退出码 0", rc)
    check("已追加" in out, "输出含「已追加」", out[:120].strip())
    raw_installed = open(SETTINGS, encoding="utf-8").read()
    inst = hook_stats(SETTINGS)
    print("  安装后条数：" + "  ".join("%s=%d" % (e, inst[e]["total"]) for e in EVENTS_ALL))
    for ev in EVENTS_ALL:
        check(inst[ev]["ours"] == 1, "%s 本桥条目 = 1" % ev, inst[ev]["ours"])
        check(inst[ev]["total"] == base[ev]["total"] + 1, "%s 总条数 = 基线 + 1（%d -> %d）"
              % (ev, base[ev]["total"], inst[ev]["total"]), inst[ev]["total"])
        check(inst[ev]["others"] == base[ev]["others"], "%s 原有条目原样保留" % ev)
    baks = sorted(glob.glob(SETTINGS + ".wb-pet-bak-*"))
    check(len(baks) == 1, "生成 1 个备份", baks)
    if baks:
        check(open(baks[0], encoding="utf-8").read() == raw_baseline, "备份内容 == 安装前原文")
    check(not os.path.exists(SETTINGS + ".wb-pet-tmp"), "无 .wb-pet-tmp 残留")

    # 二次安装幂等
    rc, out, err = run_bridge(exe, ["--install-hook"])
    check(rc == 0, "二次 --install-hook 退出码 0", rc)
    check("已安装过" in out, "二次安装提示已安装过", out[:120].strip())
    inst2 = hook_stats(SETTINGS)
    check(all(inst2[e]["total"] == inst[e]["total"] for e in EVENTS_ALL), "二次安装条数不变")
    check(len(sorted(glob.glob(SETTINGS + ".wb-pet-bak-*"))) == 1, "二次安装不产生新备份")

    # 卸载（等 1 秒让备份文件名不撞车）
    time.sleep(1.1)
    rc, out, err = run_bridge(exe, ["--uninstall-hook"])
    check(rc == 0, "--uninstall-hook 退出码 0", rc)
    check("已移除 5 条" in out, "输出含「已移除 5 条」", out[:120].strip())
    un = hook_stats(SETTINGS)
    print("  卸载后条数：" + "  ".join("%s=%d" % (e, un[e]["total"]) for e in EVENTS_ALL))
    for ev in EVENTS_ALL:
        check(un[ev]["ours"] == 0, "%s 本桥条目已清空" % ev, un[ev]["ours"])
        check(un[ev]["total"] == base[ev]["total"], "%s 总条数恢复基线（%d）" % (ev, base[ev]["total"]), un[ev]["total"])
        check(un[ev]["others"] == base[ev]["others"], "%s 原有条目原样保留" % ev)
    with open(SETTINGS, encoding="utf-8") as f:
        restored = json.load(f)
    check(restored == baseline, "卸载后 JSON 与基线完全相等")
    baks = sorted(glob.glob(SETTINGS + ".wb-pet-bak-*"))
    check(len(baks) == 2, "共 2 个备份（安装前 / 卸载前）", baks)
    if len(baks) == 2:
        check(open(baks[1], encoding="utf-8").read() == raw_installed, "第二个备份 == 卸载前原文")

    # 二次卸载无副作用
    rc, out, err = run_bridge(exe, ["--uninstall-hook"])
    check(rc == 0, "二次 --uninstall-hook 退出码 0", rc)
    check("没有找到本桥条目" in out, "二次卸载提示无条目", out[:120].strip())
    check(len(sorted(glob.glob(SETTINGS + ".wb-pet-bak-*"))) == 2, "二次卸载不产生新备份")


def main():
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    except Exception:  # noqa: BLE001
        pass
    argv = sys.argv[1:]
    if "--exe" in argv:
        exe = os.path.abspath(argv[argv.index("--exe") + 1])
    else:
        cands = [os.path.join(ROOT, "target", "release", "wb-pet-bridge.exe"),
                 os.path.join(ROOT, "dist", "wb-pet-bridge.exe")]
        exe = next((p for p in cands if os.path.exists(p)), cands[0])
    if not os.path.exists(exe):
        sys.exit("找不到待测产物：%s（先 cargo build --release，或 --exe 指定）" % exe)
    print("待测产物 = %s" % exe)
    print("隔离目录 = %s" % WORK)

    if os.path.isdir(WORK):
        shutil.rmtree(WORK)
    os.makedirs(EVENTS, exist_ok=True)

    case1(exe)
    case2(exe)
    case3(exe)

    print("\n================ 结果 ================")
    print("通过 %d 项，失败 %d 项" % (PASSES, len(FAILS)))
    if FAILS:
        for m in FAILS:
            print("  FAIL: %s" % m)
        print("隔离目录保留供排查：%s" % WORK)
        sys.exit(1)
    print("三项用例全部通过")
    shutil.rmtree(WORK, ignore_errors=True)


if __name__ == "__main__":
    main()
