#![allow(unused_imports)]

use super::*;

/* ============================ 养成事件 ============================ */

/// 日常与养成功能已取消：以下三个入口保留空实现，调用点无需改动。
pub(crate) fn apply_event(_app: &mut App, _ev: Event, _now: i64, _delta_min: Option<f32>) {}

pub(crate) fn push_quest(_app: &mut App, _metric: &str, _amount: i32, _now: i64) {}

/// 用量类成就检测（已取消）
pub(crate) fn check_usage_achievements(_app: &mut App, _now: i64) {}

/* ============================ 主动关怀 ============================ */

pub(crate) fn maybe_proactive(app: &mut App, now: i64, busy: bool) {
    if !app.st.settings.proactive || now - app.proactive_last < core::Proactive::MIN_GAP_MS {
        return;
    }
    let mut fired: Option<&'static str> = None;
    if busy {
        if app.busy_since == 0 {
            app.busy_since = now;
        } else if now - app.busy_since > core::Proactive::LONG_WORK_MS {
            app.busy_since = now;
            fired = Some("long-work");
        }
        let hour = core::local_time(now).hour;
        if fired.is_none()
            && core::is_late_night(hour)
            && app.st.settings.night
            && app.busy_since > 0
            && now - app.busy_since > core::Proactive::NIGHT_WORK_MS
        {
            app.busy_since = now;
            fired = Some("late-night");
        }
    } else {
        app.busy_since = 0;
        if now - app.stuck_since > core::Proactive::STUCK_MS && app.state_name != "idle" {
            app.stuck_since = now;
            fired = Some("stuck");
        }
        if app.away_at > 0 && now - app.away_at > core::Proactive::AWAY_MS {
            let long = now - app.away_at > 2 * 3_600_000;
            app.away_at = 0;
            fired = Some("welcome-back");
            if long && !app.st.growth.achievements.iter().any(|a| a == "comeback") {
                app.st.growth.achievements.push("comeback".into());
                app.st.journal_add("achv", "解锁成就「欢迎回来」", now);
            }
        }
    }
    if let Some(kind) = fired {
        app.proactive_last = now;
        say(app, "proactive", kind, now);
        logf(&format!("主动关怀：{}", kind));
    }
}
