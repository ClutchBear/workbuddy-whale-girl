#![allow(unused_imports)]

use super::*;

pub(crate) fn save_pos(app: &mut App) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(app.hwnd, &mut r);
    }
    app.st.float_x = Some(r.left);
    app.st.float_y = Some(r.top);
    app.st.touch();
}

pub(crate) fn toggle_visible(app: &mut App) {
    app.visible = !app.visible;
    unsafe {
        let _ = ShowWindow(app.hwnd, if app.visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}

/* ============================ 点击分发 ============================ */

pub(crate) fn on_click_point(app: &mut App, x: i32, y: i32, now: i64) {
    // 输入框打开时：点框内 = 不动（光标继续）；点框外 = 先保存（同回车）
    // 再照常处理这次点击——比如直接点「测试连接」就是保存+测试一步到位。
    if app.editing != Editing::None {
        let s = app.scale;
        let m = |v: i32| -> i32 { (v as f32 * s) as i32 };
        // 框几何与 draw_edit_box 保持一致：bw 276 / bh 96 居中
        let (bx, by, bw, bh) = (m((WIN_W - 276) / 2), m((WIN_H - 96) / 2), m(276), m(96));
        if x >= bx && x < bx + bw && y >= by && y < by + bh {
            return;
        }
        commit_edit(app, now);
        redraw(app);
    }
    // lparam 客户区坐标是物理像素；命中矩形（draw_* 内经 m() 缩放）也是物理像素。
    // 直接用，勿再乘 scale（双重换算会导致永远落不进任何分区 → 拍拍失效）。
    let sx = x;
    let sy = y;
    app.st.last_interaction = now;

    // 「返回」最高优先级：列表页标题栏最后画（sticky 置顶），back 命中区排在
    // hits 尾部；滚动中的条目命中区可能与它重叠，必须先判 back 防误触条目。
    if let Some(h) = app.hits.iter().find(|h| h.id == "back") {
        if h.contains(sx, sy) {
            app.page = match app.page {
                Page::Achievements | Page::Journal => Page::Settings,
                _ => Page::Pet,
            };
            app.scroll = 0;
            return;
        }
    }

    for h in app.hits.clone().iter() {
        if !h.contains(sx, sy) {
            continue;
        }
        match h.id.as_str() {
            "mascot" => {
                // 原版 frame click：先播 dsh-whale-react 弹跳（650ms），再进 patMascot
                app.react_at = now;
                let mx = (WIN_W - 200) / 2;
                // 立绘分区表按逻辑像素（WIN_W=300），先把物理坐标除回 scale
                let lx = (x as f32 / app.scale) as i32;
                let ly = (y as f32 / app.scale) as i32;
                let nx = (lx - mx) as f32 / 200.0;
                let ny = (ly - 76) as f32 / 200.0;
                on_click_mascot(app, nx, ny, now);
                return;
            }
            "back" => {
                // 返回 = 回上一级：成就墙/日记从设置页进入，返回设置页；设置页返回宠物主页
                app.page = match app.page {
                    Page::Achievements | Page::Journal | Page::Quests => Page::Settings,
                    _ => Page::Pet,
                };
                app.scroll = 0;
                return;
            }
            "again" => {
                app.st.game = Some(core::game_new_state(now));
                return;
            }
            _ => {}
        }
        if let Some(rest) = h.id.strip_prefix("cell:") {
            if let Ok(i) = rest.parse::<usize>() {
                if let Some(g) = app.st.game.as_mut() {
                    let r = core::game_pop(g, i, now);
                    if r.hit {
                        match r.kind {
                            Some(core::Bubble::Bomb) => spawn_particles(app, 6, 2, 2),
                            Some(core::Bubble::Star) => spawn_particles(app, 8, 1, 1),
                            _ => spawn_particles(app, 4, 2, 2),
                        }
                    }
                }
            }
            return;
        }
        if let Some(rest) = h.id.strip_prefix("claim:") {
            let r = core::claim_quest(app.st.quests.as_ref(), rest, now, &mut app.rng);
            if r.claimed {
                apply_event(app, Event::Quest, now, None);
                app.st.growth.affinity = (app.st.growth.affinity + r.affinity as f32).min(10_000.0);
                app.st.growth.mood = (app.st.growth.mood + r.mood as f32).min(100.0);
                burst(app, 0x1f3af, now); // 原版 claimQuestById burst("🎯")
                set_bubble(app, "谢谢你的奖励～", now);
                if app.state_name != "tool" {
                    set_mood(app, "daily-done", now + 3_200, true); // 原版 showMood("daily-done",3200,true)
                }
                if r.newly_all {
                    apply_event(app, Event::QuestAll, now, None);
                    set_mood(app, "celebrate", now + 3_400, true);
                }
                app.st.quests = Some(r.quests);
                app.st.touch();
            }
            return;
        }
        match h.id.as_str() {
            "bubble" => app.st.settings.bubble = !app.st.settings.bubble,
            "particles" => app.st.settings.particles = !app.st.settings.particles,
            "night" => app.st.settings.night = !app.st.settings.night,
            "weather_fx" => app.st.settings.weather_fx = !app.st.settings.weather_fx,
            "tool_pose" => app.st.settings.tool_pose = !app.st.settings.tool_pose,
            "proactive" => app.st.settings.proactive = !app.st.settings.proactive,
            "a11y" => app.st.settings.a11y = !app.st.settings.a11y,
            "autostart" => {
                let target = !app.st.settings.autostart;
                match crate::platform::autostart::set_enabled(target) {
                    Ok(()) => {
                        app.st.settings.autostart = target;
                        set_bubble(
                            app,
                            if target { "好嘞，下次登录我会自己醒来～" } else { "开机自启关掉啦～" },
                            now,
                        );
                    }
                    Err(e) => {
                        logf_force(&format!("autostart: 设置失败: {e}"));
                        set_bubble(app, "自启设置没成功，详情看日志", now);
                    }
                }
            }
            "weather_city" => {
                app.editing = Editing::City;
                app.edit_buf = app.st.settings.weather_city.clone();
                grab_focus(app);
            }
            "weather_test" => {
                let city = app.st.settings.weather_city.clone();
                // 同步 fetch 会卡 UI 线程十几秒（geocode+forecast 两个 8s 超时），
                // 改后台线程跑，窗口先气泡告知，完成后 WM_TEST_DONE 回填
                set_bubble(app, "正在测天气，等一下哈～", now);
                redraw(app);
                let hwnd_val = app.hwnd.0 as isize;
                logf_force(&format!("weather_test: start city={city}"));
                std::thread::spawn(move || {
                    let t0 = now_ms();
                    let r = match crate::weather::test_connection(&city) {
                        Ok(w) => Ok(format!("连上了：{} {}", w.place, w.summary())),
                        Err(e) => Err(e),
                    };
                    logf_force(&format!(
                        "weather_test: done in {}ms -> {}",
                        now_ms() - t0,
                        match &r { Ok(s) => s.as_str(), Err(e) => e.as_str() }
                    ));
                    if let Ok(mut slot) = TEST_OUT.lock() {
                        *slot = Some(r);
                    }
                    unsafe {
                        let _ = PostMessageW(Some(HWND(hwnd_val as *mut _)), WM_TEST_DONE, WPARAM(0), LPARAM(0));
                    }
                });
            }
            "auto_update" => app.st.settings.auto_update = !app.st.settings.auto_update,
            "check_update" => {
                if app.update_busy {
                    set_bubble(app, "正在检查更新，稍等一下～", now);
                } else {
                    spawn_update_check(app, now, true);
                }
            }
            "github" => {
                if crate::platform::open_url(crate::update::REPO_URL) {
                    set_bubble(app, "已在浏览器打开 GitHub 仓库～", now);
                } else {
                    logf_force("github: 打开浏览器失败");
                    set_bubble(app, "打开浏览器失败，地址：github.com/ClutchBear/workbuddy-whale-girl", now);
                }
            }
            _ => {}
        }
        app.st.touch();
        return;
    }
}

/// 启动一次检查更新（后台线程，结果经 UPDATE_OUT + WM_UPDATE_DONE 回填）
pub(crate) fn spawn_update_check(app: &mut App, now: i64, manual: bool) {
    app.update_busy = true;
    if manual {
        set_bubble(app, "正在检查更新，等一下哈～", now);
        redraw(app);
    }
    let hwnd_val = app.hwnd.0 as isize;
    logf_force(&format!("update: check start (manual={manual})"));
    std::thread::spawn(move || {
        let r = match crate::update::check_latest() {
            Ok(v) => {
                if crate::update::is_newer(&v, crate::update::CURRENT) {
                    UpdateCheck::Newer(v)
                } else {
                    UpdateCheck::Latest(v)
                }
            }
            Err(e) => UpdateCheck::Failed(e),
        };
        logf_force(&format!(
            "update: check done -> {}",
            match &r {
                UpdateCheck::Newer(v) => format!("newer {v}"),
                UpdateCheck::Latest(v) => format!("latest {v}"),
                UpdateCheck::Failed(e) => format!("failed: {e}"),
            }
        ));
        if let Ok(mut slot) = UPDATE_OUT.lock() {
            *slot = Some((r, manual));
        }
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd_val as *mut _)), WM_UPDATE_DONE, WPARAM(0), LPARAM(0));
        }
    });
}

/// UI 线程消费检查更新结果：自动检查只在「首次发现新版」时气泡，手动检查总有反馈
pub(crate) fn apply_update_result(app: &mut App, now: i64) {
    let got = UPDATE_OUT.lock().ok().and_then(|mut g| g.take());
    let Some((r, manual)) = got else { return };
    app.update_busy = false;
    match r {
        UpdateCheck::Newer(v) => {
            let first = app.update_notified != v;
            app.update_notified = v.clone();
            if manual || first {
                set_bubble(app, &format!("发现新版本 v{v}！点「GitHub 地址」去下载～"), now);
            }
        }
        UpdateCheck::Latest(_) => {
            if manual {
                set_bubble(app, &format!("已是最新版 v{} ✓", crate::update::CURRENT), now);
            }
        }
        UpdateCheck::Failed(e) => {
            if manual {
                set_bubble(app, &format!("检查更新失败：{e}"), now);
            }
        }
    }
}
