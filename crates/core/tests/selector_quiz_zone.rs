//! D-TZ1: the quiz cadence counts the local days of the zone of the learner.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use chrono::NaiveDate;

use cadus_core::numeric::Tz;
use cadus_core::selector::{StudyCalendar, quiz_is_due};
use common::selector::{cfg, quiz_last_on, ten_learned};

/// D-TZ1: the quiz cadence counts local days. At 23:00 UTC in July it is 02:00 of the next
/// day in Vilnius (UTC+3), so the quiz is due there one UTC day sooner.
#[test]
fn quiz_cadence_counts_the_local_days_of_the_zone() {
    let (graph, states) = ten_learned();
    let cfg = cfg();
    let last = NaiveDate::from_ymd_opt(2026, 7, 1).unwrap();
    let quiz = quiz_last_on(last);
    // The last UTC day before the cadence is full, at 23:00.
    let day = u32::try_from(cfg.quiz.cadence_days).unwrap();
    let now = common::noon_us(2026, 7, 1 + day - 1) + 11 * 3_600_000_000;
    let due = |zone: Tz, days: Option<&[NaiveDate]>| {
        quiz_is_due(
            Some(&quiz),
            &states,
            &graph,
            &cfg,
            now,
            StudyCalendar::new(zone, days),
            None,
        )
    };
    assert!(!due(Tz::UTC, None));
    assert!(due(Tz::Europe__Vilnius, None));
    // With study days, the days after `last` up to the local today count.
    let studied: Vec<NaiveDate> = (2..2 + day)
        .map(|d| NaiveDate::from_ymd_opt(2026, 7, d).unwrap())
        .collect();
    assert!(!due(Tz::UTC, Some(&studied)));
    assert!(due(Tz::Europe__Vilnius, Some(&studied)));
}
