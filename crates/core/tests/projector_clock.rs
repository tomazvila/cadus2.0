//! "Today", the streak, and the velocity window read the request clock (`now`).
//!
//! 1.0 read them off the last event, so an idle learner kept a stale "today".
//! The 2.0 fold reads `now` on purpose. These tests move `now` away from the
//! last event and check each derived field.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use cadus_core::event::{Event, Timestamp};
use cadus_core::learner::LearnerModel;
use cadus_core::projector::{ProjectionInput, project};
use common::events::{cfg, event, tree};

/// One review result worth `xp` XP at `ts`.
fn review(ts: &str, xp: f64) -> Event {
    event(&format!(
        r#"{{"assisted":false,"passed":true,"quality_tier":"perfect","session":"s-clock","topic":"absolute-value","ts":"{ts}","type":"review_result","v":1,"weighted_score":0.9,"xp":{xp:.1}}}"#
    ))
}

/// The enrolment that turns the velocity window on.
fn enrolled() -> Event {
    event(r#"{"course":"foundations","ts":"2026-05-01T08:00:00Z","type":"enrolled","v":1}"#)
}

/// Fold `events` at the clock `now` in `tz`.
fn fold_at(events: &[Event], now: &str, tz: Option<&str>) -> LearnerModel {
    let input = ProjectionInput::new(tree(), cfg(), Timestamp::parse(now).unwrap())
        .with_timezone(tz)
        .with_goal(40);
    project(events, &input).expect("the fold succeeds")
}

/// Two goal days (05-03 and 05-04), the last event at 2026-05-04 10:00 UTC.
fn two_goal_days() -> Vec<Event> {
    vec![
        review("2026-05-03T10:00:00Z", 46.5),
        review("2026-05-04T10:00:00Z", 46.5),
    ]
}

#[test]
fn on_the_day_of_the_last_event_today_holds_that_days_xp() {
    let model = fold_at(&two_goal_days(), "2026-05-04T10:00:00Z", None);
    assert_eq!(model.xp.today, 46);
    assert_eq!(model.xp.streak_days, 2);
}

#[test]
fn one_idle_day_shows_zero_today_and_keeps_the_streak() {
    let model = fold_at(&two_goal_days(), "2026-05-05T09:00:00Z", None);
    assert_eq!(model.xp.today, 0);
    // Today is below the goal, so the count starts from yesterday.
    assert_eq!(model.xp.streak_days, 2);
    assert_eq!(model.xp.total, 93);
}

#[test]
fn two_idle_days_drop_the_streak() {
    let model = fold_at(&two_goal_days(), "2026-05-06T09:00:00Z", None);
    assert_eq!(model.xp.today, 0);
    assert_eq!(model.xp.streak_days, 0);
}

#[test]
fn the_local_day_of_the_zone_decides_the_idle_day() {
    // 2026-05-05 03:00 UTC is still 2026-05-04 in New York: the learner's day has
    // not changed there.
    let model = fold_at(
        &two_goal_days(),
        "2026-05-05T03:00:00Z",
        Some("America/New_York"),
    );
    assert_eq!(model.xp.today, 46);
    assert_eq!(model.xp.streak_days, 2);
}

#[test]
fn the_velocity_window_moves_with_the_clock() {
    let mut events = vec![enrolled()];
    events.extend(two_goal_days());
    let pace = |now: &str| fold_at(&events, now, None).velocity.xp_per_day_28d;
    let at_last_event = pace("2026-05-04T10:00:00Z");
    let after_idle_days = pace("2026-05-20T10:00:00Z");
    let after_the_window = pace("2026-07-01T10:00:00Z");
    assert!(at_last_event > 0.0);
    assert!(
        after_idle_days < at_last_event,
        "{after_idle_days} < {at_last_event}"
    );
    assert_eq!(after_the_window, 0.0);
}

#[test]
fn the_date_of_the_last_quiz_is_a_local_date_of_the_zone() {
    // 2026-05-04 23:30 UTC is 01:30 on 2026-05-05 in Vilnius (UTC+3) and 19:30 on
    // 2026-05-04 in New York (UTC-4).
    let quiz = event(
        r#"{"inconclusive":false,"per_topic":[],"quiz_id":"q1","score":0.9,"session":"s-clock","ts":"2026-05-04T23:30:00Z","type":"quiz_result","v":1,"xp":0.0}"#,
    );
    let events = vec![enrolled(), quiz];
    let last = |tz| {
        fold_at(&events, "2026-05-06T09:00:00Z", tz)
            .quiz
            .last_at
            .map(|day| day.to_string())
    };
    assert_eq!(last(None).as_deref(), Some("2026-05-04"));
    assert_eq!(last(Some("Europe/Vilnius")).as_deref(), Some("2026-05-05"));
    assert_eq!(
        last(Some("America/New_York")).as_deref(),
        Some("2026-05-04")
    );
}
