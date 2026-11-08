//! The learner sets the daily XP goal (D-XP1).
//!
//! The latest valid `goal_set` event sets the current goal. With no such event, the
//! goal is `ProjectionInput.goal`. A value outside 10 to 100 is ignored. The streak
//! judges each local day against the goal in force at the end of that day (D-L7).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use cadus_core::event::Event;
use cadus_core::event::Timestamp;
use cadus_core::learner::LearnerModel;
use cadus_core::projector::{PROJECTOR_VERSION, ProjectionInput, project, project_incremental};
use common::events;
use common::events::event;

/// The oracle input with the clock one day after the last review (2026-05-04).
///
/// The tests below count a streak from the day before "today". The old fold read
/// "today" off the last event. The new fold reads the clock, and one idle day keeps
/// a streak, so the counts stay the same.
fn input() -> ProjectionInput<'static> {
    let base = events::input();
    ProjectionInput::new(
        base.graph,
        base.cfg,
        Timestamp::parse("2026-05-05T12:00:00Z").unwrap(),
    )
}

/// One review result worth 50 XP on `day` (May 2026).
fn review_50(day: u32, topic: &str) -> Event {
    event(&format!(
        r#"{{"assisted":false,"passed":true,"quality_tier":"perfect","session":"s-goal","topic":"{topic}","ts":"2026-05-{day:02}T10:00:00Z","type":"review_result","v":1,"weighted_score":0.9,"xp":50.0}}"#
    ))
}

/// One review result worth `xp` XP on `day` (May 2026).
fn review_xp(day: u32, topic: &str, xp: u32) -> Event {
    event(&format!(
        r#"{{"assisted":false,"passed":true,"quality_tier":"perfect","session":"s-goal","topic":"{topic}","ts":"2026-05-{day:02}T10:00:00Z","type":"review_result","v":1,"weighted_score":0.9,"xp":{xp}.0}}"#
    ))
}

/// One `goal_set` event on `day` (May 2026) with the value `goal`.
fn goal_set(day: u32, goal: i64) -> Event {
    event(&format!(
        r#"{{"goal":{goal},"session":"s-goal","ts":"2026-05-{day:02}T11:00:00Z","type":"goal_set","v":1}}"#
    ))
}

/// Two days of 50 XP each.
fn two_days() -> Vec<Event> {
    vec![
        review_50(3, "absolute-value"),
        review_50(4, "adding-integers"),
    ]
}

fn fold(events: &[Event]) -> LearnerModel {
    project(events, &input()).expect("the fold succeeds")
}

#[test]
fn a_goal_set_of_60_sets_the_goal_and_a_50_xp_day_misses() {
    let mut events = two_days();
    events.push(goal_set(4, 60));
    let model = fold(&events);
    assert_eq!(model.xp.goal, 60);
    assert_eq!(model.xp.total, 100);
    assert_eq!(model.xp.streak_days, 0);
    assert_eq!(model.projector_version, Some(PROJECTOR_VERSION));
}

#[test]
fn the_same_days_hit_at_the_default_goal_of_40() {
    let model = fold(&two_days());
    assert_eq!(model.xp.goal, 40);
    assert_eq!(model.xp.streak_days, 2);
}

#[test]
fn a_new_goal_does_not_judge_the_days_before_it() {
    // Two days of 30 XP miss the default goal of 40. The goal_set of 20 sits after
    // both days. Each day keeps the goal of its own day, so the streak stays 0.
    let mut events = vec![
        review_xp(3, "absolute-value", 30),
        review_xp(4, "adding-integers", 30),
    ];
    events.push(goal_set(5, 20));
    let model = fold(&events);
    assert_eq!(model.xp.goal, 20);
    assert_eq!(model.xp.streak_days, 0);
}

#[test]
fn a_raised_goal_keeps_the_streak_earned_under_the_old_goal() {
    // Two days of 50 XP meet the goal of 40. The learner raises the goal to 100 on
    // day 4 after the work. The clock is on day 5 with no work yet.
    let mut events = two_days();
    events.push(goal_set(4, 100));
    let model = fold(&events);
    assert_eq!(model.xp.goal, 100);
    // Day 4 ends under the goal of 100 and 50 XP miss it, so the streak is 0.
    assert_eq!(model.xp.streak_days, 0);

    // The same raise on day 5 leaves days 3 and 4 under the goal of 40.
    let mut later = two_days();
    later.push(goal_set(5, 100));
    let model = fold(&later);
    assert_eq!(model.xp.goal, 100);
    assert_eq!(model.xp.streak_days, 2);
}

#[test]
fn a_day_under_the_new_goal_after_the_raise_breaks_the_streak() {
    // Days 3 and 4 meet the goal of 40. The goal rises to 100 on day 5 at 11:00.
    // Day 5 brings 50 XP, which misses the new goal of 100. The clock is on day 6.
    let mut events = two_days();
    events.push(goal_set(5, 100));
    events.push(review_50(5, "absolute-value"));
    let base = input();
    let on_day_6 = ProjectionInput::new(
        base.graph,
        base.cfg,
        Timestamp::parse("2026-05-06T12:00:00Z").unwrap(),
    );
    let model = project(&events, &on_day_6).expect("the fold succeeds");
    assert_eq!(model.xp.goal, 100);
    assert_eq!(model.xp.streak_days, 0);

    // With 100 XP on day 5 the streak holds: 3 days.
    let mut met = two_days();
    met.push(goal_set(5, 100));
    met.push(review_xp(5, "absolute-value", 100));
    let model = project(&met, &on_day_6).expect("the fold succeeds");
    assert_eq!(model.xp.streak_days, 3);
}

#[test]
fn the_incremental_fold_keeps_the_per_day_goal() {
    let mut events = two_days();
    events.push(goal_set(5, 100));
    events.push(review_xp(5, "absolute-value", 100));
    let base = input();
    let full = project(&events, &base).expect("the fold succeeds");
    for split in 0..=events.len() {
        let (prior, new) = events.split_at(split);
        let cached = project(prior, &base).expect("the prior fold succeeds");
        let resumed = project_incremental(&cached, prior, new, &base).expect("the resume succeeds");
        assert_eq!(resumed.xp, full.xp, "split {split}");
    }
}

#[test]
fn the_latest_of_two_goal_set_events_wins() {
    let mut events = two_days();
    events.push(goal_set(4, 60));
    events.push(goal_set(4, 30));
    assert_eq!(fold(&events).xp.goal, 30);
    assert_eq!(fold(&events).xp.streak_days, 2);
}

#[test]
fn a_value_outside_10_to_100_keeps_the_earlier_goal() {
    let mut events = two_days();
    events.push(goal_set(4, 60));
    events.push(goal_set(4, 5));
    events.push(goal_set(4, 500));
    assert_eq!(fold(&events).xp.goal, 60);

    let mut only_bad = two_days();
    only_bad.push(goal_set(4, 5));
    assert_eq!(fold(&only_bad).xp.goal, 40);
}

#[test]
fn the_bounds_10_and_100_are_valid() {
    let mut low = two_days();
    low.push(goal_set(4, 10));
    assert_eq!(fold(&low).xp.goal, 10);
    let mut high = two_days();
    high.push(goal_set(4, 100));
    assert_eq!(fold(&high).xp.goal, 100);
}

#[test]
fn a_stream_with_no_goal_set_keeps_the_input_goal() {
    let base = input();
    let with_goal = ProjectionInput::new(base.graph, base.cfg, base.now).with_goal(25);
    let model = project(&two_days(), &with_goal).expect("the fold succeeds");
    assert_eq!(model.xp.goal, 25);
}

#[test]
fn the_incremental_fold_equals_the_full_fold_for_a_goal_set_in_either_half() {
    let mut events = two_days();
    events.push(goal_set(4, 60));
    events.push(review_50(5, "absolute-value"));
    let full = fold(&events);
    let base = input();
    for split in 0..=events.len() {
        let (prior, new) = events.split_at(split);
        let cached = project(prior, &base).expect("the prior fold succeeds");
        let resumed = project_incremental(&cached, prior, new, &base).expect("the resume succeeds");
        assert_eq!(resumed.xp, full.xp, "split {split}");
        assert_eq!(resumed.xp.goal, 60);
    }
}

#[test]
fn the_wire_form_round_trips_and_names_its_type() {
    let source = goal_set(4, 60);
    assert_eq!(source.type_name(), "goal_set");
    let text = serde_json::to_string(&source).expect("the event serializes");
    let back = Event::from_json(&text).expect("the event reads");
    assert_eq!(back, source);
    assert!(Event::TYPE_NAMES.contains(&"goal_set"));
}
