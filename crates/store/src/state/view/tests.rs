//! The unit tests of the session view: the literal values of the whole-log
//! fold, the forward-fold property, the failure map, and the JSON round trip.

use cadus_core::event::{
    Attempt, AttemptOutcome, AttemptProblem, DiagnosticPlaced, EnrollReason, Enrolled, Event,
    LessonResult, QuizResult, ReviewResult, SchemaVersion, Secs, SessionEnd, SessionStart, Slug,
    TaskServed, TaskType, Timestamp, WorkQuality,
};

use std::collections::BTreeSet;

use cadus_core::numeric::Tz;

use sqlx::types::chrono::{DateTime, Utc};

use super::{SESSION_VIEW_VERSION, SessionView};
use crate::state::EventRow;

/// The Unix microsecond instant of 2026-01-01T00:00:00Z.
const BASE_US: i64 = 1_767_225_600_000_000;

/// One event at line `seq`.
fn row(seq: i64, event: Event) -> EventRow {
    EventRow { seq, event }
}

/// The instant `minutes` minutes after [`BASE_US`].
fn at(minutes: i64) -> Timestamp {
    Timestamp::from_micros(BASE_US + minutes * 60_000_000)
}

/// A slug of a test fixture.
fn slug(id: &str) -> Slug {
    Slug::new(id).expect("the fixture slug is valid")
}

/// One correct lesson attempt of `adding-integers` at `ts`.
fn attempt_event(ts: Timestamp, session: Option<&str>, attempt_id: &str, task_id: &str) -> Event {
    Event::Attempt(Attempt {
        ts,
        session: session.map(str::to_string),
        v: SchemaVersion::current(),
        attempt_id: attempt_id.to_string(),
        task_id: task_id.to_string(),
        topic: slug("adding-integers"),
        kp: None,
        task_type: TaskType::Lesson,
        problem: AttemptProblem {
            answer_contract: None,
            text: "Compute $1 + 1$.".to_string(),
            expected: "2".to_string(),
        },
        given_answer: "2".to_string(),
        work: None,
        answer_kind: None,
        correct: true,
        outcome: AttemptOutcome::Correct,
        item_digest: None,
        item_source: None,
        exposure: None,
        timing_reliable: None,
        timing: None,
        skills: Vec::new(),
        independent_after_feedback: false,
        secs: Secs::new(9).expect("nine seconds"),
        error_tags: Vec::new(),
        work_quality: WorkQuality::NearlyPerfect,
        grader_note: None,
        assisted: false,
        feedback_practice: false,
    })
}

/// A log that touches every branch of [`SessionView::apply`].
fn sample_log() -> Vec<EventRow> {
    vec![
        row(
            1,
            Event::Enrolled(Enrolled {
                ts: at(0),
                session: None,
                v: SchemaVersion::current(),
                course: slug("algebra-1"),
                reason: None,
                return_to: None,
            }),
        ),
        row(
            2,
            Event::SessionStart(SessionStart {
                ts: at(1),
                session: Some("s_2026-01-01a".to_string()),
                v: SchemaVersion::current(),
            }),
        ),
        row(
            3,
            Event::TaskServed(TaskServed {
                ts: at(2),
                session: Some("s_2026-01-01a".to_string()),
                v: SchemaVersion::current(),
                task_id: "s_2026-01-01a-drill-adding-integers".to_string(),
                task_type: TaskType::Drill,
                topic: Some(slug("adding-integers")),
                kp: None,
                problems: Vec::new(),
                component_topics: Vec::new(),
                seed: None,
                probe_delay_days: None,
                confirm: false,
            }),
        ),
        row(
            4,
            attempt_event(
                at(3),
                Some("s_2026-01-01a"),
                "s_2026-01-01a-lesson-adding-integers-1",
                "s_2026-01-01a-lesson-adding-integers",
            ),
        ),
        row(
            5,
            Event::LessonResult(LessonResult {
                ts: at(4),
                session: Some("s_2026-01-01a".to_string()),
                v: SchemaVersion::current(),
                topic: slug("adding-integers"),
                passed: true,
                failed_at_kp: None,
                xp: 5.5,
                quality_tier: WorkQuality::NearlyPerfect,
                assisted: false,
            }),
        ),
        row(
            6,
            Event::QuizResult(QuizResult {
                inconclusive: false,
                ts: at(5),
                session: Some("s_2026-01-01a".to_string()),
                v: SchemaVersion::current(),
                quiz_id: "q1".to_string(),
                score: 0.95,
                per_topic: Vec::new(),
                xp: 0.0,
            }),
        ),
        row(
            7,
            Event::DiagnosticPlaced(DiagnosticPlaced {
                ts: at(6),
                session: Some("s_2026-01-01a".to_string()),
                v: SchemaVersion::current(),
                balances: Default::default(),
                conditional: Vec::new(),
                refresh: false,
            }),
        ),
        row(
            8,
            Event::SessionEnd(SessionEnd {
                ts: at(7),
                session: Some("s_2026-01-01a".to_string()),
                v: SchemaVersion::current(),
                xp_earned: 5.5,
                minutes: 7.0,
            }),
        ),
        row(
            9,
            Event::SessionStart(SessionStart {
                ts: at(1441),
                session: Some("s_2026-01-02a".to_string()),
                v: SchemaVersion::current(),
            }),
        ),
        row(
            10,
            Event::Enrolled(Enrolled {
                ts: at(1442),
                session: Some("s_2026-01-02a".to_string()),
                v: SchemaVersion::current(),
                course: slug("pre-algebra"),
                reason: Some(EnrollReason::GapFill),
                return_to: None,
            }),
        ),
        row(
            11,
            Event::ReviewResult(ReviewResult {
                ts: at(1443),
                session: Some("s_2026-01-02a".to_string()),
                v: SchemaVersion::current(),
                topic: slug("adding-integers"),
                passed: true,
                weighted_score: 1.0,
                xp: 2.25,
                quality_tier: WorkQuality::NearlyPerfect,
                assisted: false,
                task_id: Some("s_2026-01-02a-review-adding-integers".to_string()),
                inconclusive: false,
                confirmation_skills: Vec::new(),
                variety_waived: false,
            }),
        ),
        row(
            12,
            Event::LessonResult(LessonResult {
                ts: at(1444),
                session: Some("s_2026-01-02a".to_string()),
                v: SchemaVersion::current(),
                topic: slug("adding-integers"),
                passed: false,
                failed_at_kp: Some(slug("kp2")),
                xp: 0.0,
                quality_tier: WorkQuality::NearlyPassable,
                assisted: false,
            }),
        ),
    ]
}

/// The view of the whole log holds the literal values of the 1.0 scans.
#[test]
fn the_whole_log_fold_holds_its_literal_values() {
    let view = SessionView::of_log(&sample_log());
    assert_eq!(view.v, SESSION_VIEW_VERSION);
    assert_eq!(view.current_session.as_deref(), Some("s_2026-01-02a"));
    assert_eq!(view.session_start_seq, Some(9));
    assert_eq!(
        view.enrollment_stack,
        vec!["algebra-1".to_string(), "pre-algebra".to_string()]
    );
    assert_eq!(
        view.learned_at.get("adding-integers"),
        Some(&at(4).micros())
    );
    assert_eq!(
        view.last_drill_at.get("adding-integers"),
        Some(&at(2).micros())
    );
    assert!(
        view.closed_task_ids
            .contains("s_2026-01-02a-review-adding-integers")
    );
    // The failed lesson of line 12 folds into the map; the passed lesson of
    // line 5 folds into `learned_at` and never here (V2).
    assert_eq!(view.lesson_failures.len(), 1);
    assert_eq!(
        view.lesson_failures.get("adding-integers"),
        Some(&BTreeSet::from(["kp2".to_string()]))
    );
    assert_eq!(view.study_days_in(Tz::UTC).len(), 1);
    assert_eq!(view.active_study_hours.len(), 1);
    assert_eq!(view.quiz_high_score_streak, 1);
    assert!(view.has_diagnostic);
    // The lesson XP falls inside session a and the review XP inside b.
    assert_eq!(view.xp_in_session("s_2026-01-01a"), 5.5);
    assert_eq!(view.xp_in_session("s_2026-01-02a"), 2.25);
    assert_eq!(view.xp_in_session("s_2026-01-09z"), 0.0);
}

/// The forward fold from ANY cut equals the fold of the whole log.
///
/// This is the property [`project_current`] rests on: a request that adds no
/// event reads the cached view, and a request that adds events folds only
/// those events into it (F15, F18).
#[test]
fn the_forward_fold_equals_the_whole_log_fold() {
    let log = sample_log();
    let whole = SessionView::of_log(&log);
    for cut in 0..=log.len() {
        let mut resumed = SessionView::of_log(&log[..cut]);
        resumed.fold(&log[cut..]);
        assert_eq!(
            resumed, whole,
            "the fold resumed at line {cut} left another document"
        );
    }
}

/// One failed lesson, with and without a knowledge point.
fn failed_lesson(topic: &str, kp: Option<&str>) -> Event {
    Event::LessonResult(LessonResult {
        ts: at(8),
        session: Some("s_2026-01-01a".to_string()),
        v: SchemaVersion::current(),
        topic: slug(topic),
        passed: false,
        failed_at_kp: kp.map(slug),
        xp: 0.0,
        quality_tier: WorkQuality::NearlyPassable,
        assisted: false,
    })
}

/// The map folds every FAILED `lesson_result` that names a knowledge point,
/// and [`SessionView::already_failed`] answers the repeat test from it (V2).
#[test]
fn the_failure_map_holds_every_failed_knowledge_point() {
    let log = vec![
        row(1, failed_lesson("adding-integers", Some("kp1"))),
        row(2, failed_lesson("adding-integers", Some("kp2"))),
        row(3, failed_lesson("adding-integers", Some("kp1"))),
        row(4, failed_lesson("fractions", None)),
    ];
    let view = SessionView::of_log(&log);

    assert_eq!(view.lesson_failures.len(), 1);
    assert_eq!(
        view.lesson_failures.get("adding-integers"),
        Some(&BTreeSet::from(["kp1".to_string(), "kp2".to_string()]))
    );
    assert!(view.already_failed("adding-integers", Some("kp1")));
    assert!(view.already_failed("adding-integers", Some("kp2")));
    assert!(!view.already_failed("adding-integers", Some("kp3")));
    // A result with no knowledge point folds nothing, so it never repeats.
    assert!(!view.already_failed("adding-integers", None));
    assert!(!view.already_failed("fractions", Some("kp1")));
    assert!(!view.already_failed("subtracting-integers", Some("kp1")));
}

/// A failed lesson at `minutes` after the base instant.
fn failed_lesson_at(topic: &str, kp: Option<&str>, minutes: i64) -> Event {
    let Event::LessonResult(mut body) = failed_lesson(topic, kp) else {
        unreachable!("failed_lesson builds a lesson_result");
    };
    body.ts = at(minutes);
    Event::LessonResult(body)
}

/// The map of failure instants holds the newest failed lesson of each topic,
/// with or without a knowledge point, and a pass changes nothing in it (D-L7).
#[test]
fn the_failure_instant_map_holds_the_newest_failed_lesson_of_each_topic() {
    let passed = |minutes| {
        let Event::LessonResult(mut body) = failed_lesson("adding-integers", None) else {
            unreachable!("failed_lesson builds a lesson_result");
        };
        body.passed = true;
        body.ts = at(minutes);
        Event::LessonResult(body)
    };
    let log = vec![
        row(1, failed_lesson_at("adding-integers", Some("kp1"), 10)),
        row(2, failed_lesson_at("fractions", None, 20)),
        row(3, failed_lesson_at("adding-integers", Some("kp1"), 30)),
        row(4, passed(40)),
    ];
    let view = SessionView::of_log(&log);
    assert_eq!(view.lesson_failed_at.len(), 2);
    assert_eq!(
        view.lesson_failed_at.get("adding-integers"),
        Some(&at(30).micros())
    );
    assert_eq!(
        view.lesson_failed_at.get("fractions"),
        Some(&at(20).micros())
    );
    let mut resumed = SessionView::of_log(&log[..2]);
    resumed.fold(&log[2..]);
    assert_eq!(resumed, view);
}

/// The last quiz instant follows the newest scored quiz. An inconclusive quiz
/// leaves it alone (D-L7).
#[test]
fn the_last_quiz_instant_follows_the_newest_scored_quiz() {
    let quiz = |minutes, inconclusive| {
        Event::QuizResult(QuizResult {
            inconclusive,
            ts: at(minutes),
            session: None,
            v: SchemaVersion::current(),
            quiz_id: "q".to_string(),
            score: 0.5,
            per_topic: Vec::new(),
            xp: 0.0,
        })
    };
    let mut view = SessionView::default();
    assert_eq!(view.last_quiz_ts, None);
    view.apply(1, &quiz(5, false));
    assert_eq!(view.last_quiz_ts, Some(at(5).micros()));
    view.apply(2, &quiz(9, true));
    assert_eq!(view.last_quiz_ts, Some(at(5).micros()));
    view.apply(3, &quiz(12, false));
    assert_eq!(view.last_quiz_ts, Some(at(12).micros()));
}

/// The document round-trips through the `session_view` column shape.
#[test]
fn the_view_round_trips_through_json() {
    let view = SessionView::of_log(&sample_log());
    let doc = serde_json::to_value(&view).expect("the view serializes");
    let back: SessionView = serde_json::from_value(doc).expect("the view reads back");
    assert_eq!(back, view);
}

/// The branches the sample log leaves out: a session start and end with no
/// id, a gap return that pops the stack and one that keeps a lone base, a
/// served task that is not a drill, a review with no task id, and a quiz
/// under the high score that resets the streak.
#[test]
fn the_other_branches_of_the_fold_fold_nothing_or_reset() {
    let mut view = SessionView::default();
    view.apply(
        1,
        &Event::SessionStart(SessionStart {
            ts: at(0),
            session: None,
            v: SchemaVersion::current(),
        }),
    );
    assert_eq!(view.current_session, None);
    assert!(view.session_ids.is_empty());
    view.apply(
        2,
        &Event::SessionEnd(SessionEnd {
            ts: at(1),
            session: None,
            v: SchemaVersion::current(),
            xp_earned: 0.0,
            minutes: 1.0,
        }),
    );
    assert!(view.open_sessions.is_empty());

    let enroll = |reason| {
        Event::Enrolled(Enrolled {
            ts: at(2),
            session: None,
            v: SchemaVersion::current(),
            course: slug("algebra-1"),
            reason,
            return_to: None,
        })
    };
    view.apply(3, &enroll(Some(EnrollReason::GapReturn)));
    assert!(view.enrollment_stack.is_empty());
    view.apply(4, &enroll(None));
    view.apply(5, &enroll(Some(EnrollReason::GapFill)));
    view.apply(6, &enroll(Some(EnrollReason::GapReturn)));
    assert_eq!(view.enrollment_stack, vec!["algebra-1".to_string()]);
    view.apply(7, &enroll(Some(EnrollReason::GapReturn)));
    assert_eq!(view.enrollment_stack, vec!["algebra-1".to_string()]);

    view.apply(
        8,
        &Event::TaskServed(TaskServed {
            ts: at(3),
            session: None,
            v: SchemaVersion::current(),
            task_id: "lesson".to_string(),
            task_type: TaskType::Lesson,
            topic: Some(slug("adding-integers")),
            kp: None,
            problems: Vec::new(),
            component_topics: Vec::new(),
            seed: None,
            probe_delay_days: None,
            confirm: false,
        }),
    );
    assert!(view.last_drill_at.is_empty());

    view.apply(
        9,
        &Event::ReviewResult(ReviewResult {
            ts: at(4),
            session: None,
            v: SchemaVersion::current(),
            topic: slug("adding-integers"),
            passed: true,
            weighted_score: 1.0,
            xp: 1.0,
            quality_tier: WorkQuality::NearlyPerfect,
            assisted: false,
            task_id: None,
            inconclusive: false,
            confirmation_skills: Vec::new(),
            variety_waived: false,
        }),
    );
    assert!(view.closed_task_ids.is_empty());

    let quiz = |score| {
        Event::QuizResult(QuizResult {
            inconclusive: false,
            ts: at(5),
            session: None,
            v: SchemaVersion::current(),
            quiz_id: "q".to_string(),
            score,
            per_topic: Vec::new(),
            xp: 0.0,
        })
    };
    view.apply(10, &quiz(0.95));
    view.apply(11, &quiz(0.95));
    assert_eq!(view.quiz_high_score_streak, 2);
    view.apply(12, &quiz(0.5));
    assert_eq!(view.quiz_high_score_streak, 0);
}

/// An attempt whose instant is outside the representable range adds no study
/// day, and an event this view folds nothing for leaves the view unchanged.
#[test]
fn an_unrepresentable_attempt_and_an_ignored_event_change_nothing() {
    use cadus_core::event::ProfileReset;

    let mut view = SessionView::default();
    view.apply(
        1,
        &attempt_event(Timestamp::from_micros(i64::MAX), None, "a1", "t1"),
    );
    assert!(view.active_study_hours.is_empty());
    assert!(view.study_days_in(Tz::UTC).is_empty());

    view.apply(
        2,
        &Event::ProfileReset(ProfileReset {
            ts: at(0),
            session: None,
            v: SchemaVersion::current(),
            topics: Vec::new(),
        }),
    );
    assert_eq!(view, SessionView::default());
}

/// The next session id of a day takes the first unused letter, wraps to two
/// letters after `z`, and never reuses an id of the same day.
#[test]
fn the_next_session_id_takes_the_first_unused_letter() {
    let today = DateTime::<Utc>::from_timestamp(1_767_225_600, 0).expect("the instant");
    let mut view = SessionView::default();
    assert_eq!(view.new_session_id(today), "s_2026-01-01a");
    view.session_ids.insert("s_2026-01-01a".to_string());
    view.session_ids.insert("s_2026-01-01b".to_string());
    assert_eq!(view.new_session_id(today), "s_2026-01-01c");
    for letter in "abcdefghijklmnopqrstuvwxyz".chars() {
        view.session_ids.insert(format!("s_2026-01-01{letter}"));
    }
    // The single letters are exhausted: the next id wraps, it does not reuse
    // `z` — a reused id collides task ids across sessions (F-grind-9).
    assert_eq!(view.new_session_id(today), "s_2026-01-01aa");
    view.session_ids.insert("s_2026-01-01aa".to_string());
    assert_eq!(view.new_session_id(today), "s_2026-01-01ab");
}

/// The view stores the hours of the attempts, not dates (D-TZ1). Two attempts in one hour are
/// one entry, and the version is 3.
#[test]
fn the_fold_stores_attempt_hours_and_the_version_is_three() {
    assert_eq!(SESSION_VIEW_VERSION, 3);
    let mut view = SessionView::default();
    // 23:10 and 23:50 on 2026-01-01, then 00:20 on 2026-01-02 (UTC).
    for (seq, minutes) in [(1, 23 * 60 + 10), (2, 23 * 60 + 50), (3, 24 * 60 + 20)] {
        view.apply(seq, &attempt_event(at(minutes), None, "a", "t"));
    }
    let first_hour = BASE_US / 3_600_000_000 + 23;
    assert_eq!(
        view.active_study_hours,
        BTreeSet::from([first_hour, first_hour + 1])
    );
}

/// The reader maps each hour to a local day. An evening in Los Angeles is the next UTC date, and a
/// night across 00:00 UTC is one day in Vilnius.
#[test]
fn the_hours_map_to_the_local_days_of_the_zone() {
    let mut view = SessionView::default();
    // 23:30 UTC on 2026-01-01 is 01:30 on 2026-01-02 in Vilnius (UTC+2).
    // 00:30 UTC on 2026-01-02 is 02:30 on 2026-01-02 in Vilnius.
    view.apply(1, &attempt_event(at(23 * 60 + 30), None, "a", "t"));
    view.apply(2, &attempt_event(at(24 * 60 + 30), None, "b", "t"));
    let day = |y, m, d| sqlx::types::chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap();
    assert_eq!(
        view.study_days_in(Tz::UTC),
        vec![day(2026, 1, 1), day(2026, 1, 2)]
    );
    assert_eq!(
        view.study_days_in(Tz::Europe__Vilnius),
        vec![day(2026, 1, 2)]
    );
    // In Los Angeles (UTC-8) both attempts are on 2026-01-01.
    assert_eq!(
        view.study_days_in(Tz::America__Los_Angeles),
        vec![day(2026, 1, 1)]
    );
}
