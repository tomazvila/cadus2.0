//! Part of `tests/session_routes.rs`: the header of that file gives the
//! requirements and the rules.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::{BASE_US, SESSION, seed_open_session};

use common::sessions::*;

use std::collections::BTreeMap;

use cadus_core::event::{Event, KpProgress, SchemaVersion, SessionStart, Timestamp, TopicStatus};
use cadus_core::learner::{LearnerModel, TopicState};
use cadus_web::state::{TaskProgress, WebState};
use sqlx::types::chrono::Utc;

// --------------------------------------------------------------------------- //
// Acceptance 2: listing the plan writes nothing
// --------------------------------------------------------------------------- //

/// Trap W3. `GET /api/session/plan` appends no event, installs no
/// `TaskProgress`, and touches neither the `web_states` row nor the
/// `learner_models` row.
#[tokio::test]
async fn listing_the_plan_writes_nothing() {
    TestDb::with(|db| async move {
        let user = common::seed_learner(&db, "plan@example.com").await;
        let app = app(&db);
        seed_open_session(&db, user).await;
        seed_due_review(&db, user, 1).await;

        let scratch = WebState::for_session(SESSION);
        sqlx::query!(
            "INSERT INTO web_states (user_id, doc) VALUES ($1, $2)",
            user,
            scratch.to_doc()
        )
        .execute(&db.admin)
        .await
        .unwrap();

        let before = storage_snapshot(&db, user).await;

        let plan = plan_of(&app, user).await;
        assert_eq!(plan["session"].as_str().unwrap(), SESSION);
        assert!(
            plan["tasks"]
                .as_array()
                .is_some_and(|tasks| !tasks.is_empty()),
            "the plan composed no task: {plan}"
        );

        let after = storage_snapshot(&db, user).await;

        assert_eq!(before.events, 1);
        assert_eq!(after.events, 1, "the plan appended an event");
        assert_eq!(after.doc, before.doc, "the plan rewrote the D-S6 document");
        assert_eq!(
            after.touched, before.touched,
            "the plan touched the D-S6 row"
        );
        assert_eq!(
            after.built, before.built,
            "the plan rewrote the learner model"
        );
        assert_eq!(after.cursor, 1);
    })
    .await;
}

// --------------------------------------------------------------------------- //
// Acceptance 3: progress.done for a recomposed failed review
// --------------------------------------------------------------------------- //

/// Trap W3. A failed review stays DUE, so the composer builds it again under the
/// SAME task id while the state row still has it closed. The plan must report
/// `progress.done: true`, or a client that tracks completion itself asks to
/// serve a closed task and gets `409 task_complete` with nothing it can do.
#[tokio::test]
async fn progress_done_is_true_for_a_recomposed_failed_review() {
    TestDb::with(|db| async move {
        let user = common::seed_learner(&db, "recompose@example.com").await;
        let app = app(&db);
        seed_open_session(&db, user).await;
        // Enroll in `c1`, so `fractions` stays out of scope. An in-scope lesson
        // that encompasses `addition` at weight 0.8 would compress the review
        // out of the plan before this test could look at it.
        seed_event(&db, user, 2, &enrolled_c1()).await;
        seed_due_review(&db, user, 2).await;

        // The task id the composer assigns is `{session}-{type}-{topic}`
        // (`selector.rs`, `assign_ids`).
        let task_id = format!("{SESSION}-review-addition");
        let mut scratch = WebState::for_session(SESSION);
        scratch.tasks.insert(
            task_id.clone(),
            TaskProgress {
                task_id: task_id.clone(),
                task_type: "review".to_string(),
                total: 3,
                served: 3,
                answered: 3,
                done: true,
                current_kp: None,
            },
        );
        sqlx::query!(
            "INSERT INTO web_states (user_id, doc) VALUES ($1, $2)",
            user,
            scratch.to_doc()
        )
        .execute(&db.admin)
        .await
        .unwrap();

        let plan = plan_of(&app, user).await;

        let review = plan["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|task| task["task_id"] == json!(task_id.clone()))
            .unwrap_or_else(|| panic!("the failed review did not recompose: {plan}"));

        assert_eq!(review["task_type"], "review");
        assert_eq!(review["topic"]["id"], "addition");
        assert_eq!(review["topic"]["module"], "M1");
        assert_eq!(review["progress"]["done"], true);
        assert_eq!(review["progress"]["answered"], 3);

        // A task the plan merely LISTED and the state row does not know reports
        // the untouched pair, and no row was installed for it.
        let fresh = plan["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|task| task["task_id"] != json!(task_id.clone()));
        if let Some(task) = fresh {
            assert_eq!(task["progress"]["done"], false);
            assert_eq!(task["progress"]["answered"], 0);
        }
        let stored: Value = sqlx::query_scalar!(
            r#"SELECT doc AS "doc!" FROM web_states WHERE user_id = $1"#,
            user
        )
        .fetch_one(&db.admin)
        .await
        .unwrap();
        assert_eq!(
            WebState::from_doc(&stored).unwrap().tasks.len(),
            1,
            "the plan installed a TaskProgress row"
        );
    })
    .await;
}

// --------------------------------------------------------------------------- //
// Acceptance 4: the export round-trips
// --------------------------------------------------------------------------- //

/// `GET /api/export` streams one canonical event per line, and every line reads
/// back through `Event::from_json` as the event that was stored.
#[tokio::test]
async fn the_export_round_trips_through_the_event_reader() {
    TestDb::with(|db| async move {
        let user = common::seed_learner(&db, "export@example.com").await;
        let stranger = common::seed_learner(&db, "stranger@example.com").await;
        let app = app(&db);

        let written = vec![
            Event::SessionStart(SessionStart {
                ts: Timestamp::from_micros(BASE_US),
                session: Some(SESSION.to_string()),
                v: SchemaVersion::current(),
            }),
            enrolled_c1(),
        ];
        for (index, event) in written.iter().enumerate() {
            seed_event(&db, user, index as i64 + 1, event).await;
        }
        // The other tenant's log must never appear in this export (C3).
        seed_event(
            &db,
            stranger,
            1,
            &Event::SessionStart(SessionStart {
                ts: Timestamp::from_micros(BASE_US),
                session: Some("s_2026-01-01z".to_string()),
                v: SchemaVersion::current(),
            }),
        )
        .await;

        let (status, content_type, body) =
            call(&app, Method::GET, "/api/export", Some(user), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(content_type, "application/x-ndjson");

        let lines: Vec<&str> = body.lines().collect();
        assert_eq!(lines.len(), 2, "the export carried {} lines", lines.len());
        for (line, original) in lines.iter().zip(&written) {
            let parsed = Event::from_json(line).unwrap();
            assert_eq!(&parsed, original, "the export line did not round-trip");
        }
        assert!(
            !body.contains("s_2026-01-01z"),
            "the export carried another tenant's session"
        );

        // Nothing was written by the export.
        let total: i64 = sqlx::query_scalar!(r#"SELECT count(*) AS "n!" FROM events"#)
            .fetch_one(&db.admin)
            .await
            .unwrap();
        assert_eq!(total, 3);
    })
    .await;
}

// --------------------------------------------------------------------------- //
// The blocked frontier
// --------------------------------------------------------------------------- //

/// A frontier whose every lesson waits in a retry delay reports when the first
/// one reopens.
#[tokio::test]
async fn the_plan_reports_when_a_blocked_frontier_reopens() {
    TestDb::with(|db| async move {
        let user = common::seed_learner(&db, "blocked@example.com").await;
        let app = app(&db);
        seed_open_session(&db, user).await;
        seed_event(&db, user, 2, &enrolled_c1()).await;
        let mut topics: BTreeMap<String, TopicState> = BTreeMap::new();
        // `addition` is on the schedule, so `subtraction` is the whole frontier
        // of `c1`; its one point failed a moment ago, so its lesson waits.
        topics.insert(
            "addition".to_string(),
            TopicState {
                status: TopicStatus::Learning,
                rep_num: 1.0,
                memory_base: 1.0,
                t0: Some(Timestamp::from_micros(BASE_US)),
                interval_days: 400.0,
                ability: 0.6,
                ..TopicState::default()
            },
        );
        let mut failed = TopicState {
            t0: Some(Timestamp::from_micros(Utc::now().timestamp_micros())),
            ..TopicState::default()
        };
        failed
            .kp_progress
            .insert("kp1".to_string(), KpProgress::FailedOnce);
        topics.insert("subtraction".to_string(), failed);
        let model = LearnerModel {
            topics,
            ..LearnerModel::default()
        };
        common::seed_cached_model(&db, user, &model, 2).await;

        let plan = plan_of(&app, user).await;
        assert_eq!(
            plan["frontier_wait"]["topic"]["id"], "subtraction",
            "the plan names no waiting lesson: {plan}"
        );
        assert!(
            plan["frontier_wait"]["until"].is_string(),
            "the plan names no reopening: {plan}"
        );
    })
    .await;
}

/// D-L7. A penalty from the failed review of a prerequisite moves `t0` of the
/// failed frontier lesson, and the retry wait still starts at the lesson failure.
#[tokio::test]
async fn a_penalty_landing_on_a_failed_lesson_leaves_the_wait_unchanged() {
    TestDb::with(|db| async move {
        let user = common::seed_learner(&db, "penalty-wait@example.com").await;
        let app = app(&db);
        seed_open_session(&db, user).await;
        seed_event(&db, user, 2, &enrolled_c1()).await;
        let now_us = Utc::now().timestamp_micros();
        let half_day = 43_200_000_000_i64;
        let failed_at = now_us - half_day;
        let failure = Event::LessonResult(cadus_core::event::LessonResult {
            ts: Timestamp::from_micros(failed_at),
            session: Some(SESSION.to_string()),
            v: SchemaVersion::current(),
            topic: cadus_core::event::Slug::new("subtraction").unwrap(),
            passed: false,
            failed_at_kp: Some(cadus_core::event::Slug::new("kp1").unwrap()),
            xp: 0.0,
            quality_tier: cadus_core::event::WorkQuality::NearlyPassable,
            assisted: false,
        });
        seed_event(&db, user, 3, &failure).await;
        let mut topics: BTreeMap<String, TopicState> = BTreeMap::new();
        topics.insert(
            "addition".to_string(),
            TopicState {
                status: TopicStatus::Learning,
                rep_num: 1.0,
                memory_base: 1.0,
                t0: Some(Timestamp::from_micros(BASE_US)),
                interval_days: 400.0,
                ability: 0.6,
                ..TopicState::default()
            },
        );
        // The penalty of a later failed review stamped `t0` now, half a day after
        // the lesson failure.
        let mut failed = TopicState {
            t0: Some(Timestamp::from_micros(now_us)),
            ..TopicState::default()
        };
        failed
            .kp_progress
            .insert("kp1".to_string(), KpProgress::FailedOnce);
        topics.insert("subtraction".to_string(), failed);
        let model = LearnerModel {
            topics,
            ..LearnerModel::default()
        };
        common::seed_cached_model(&db, user, &model, 3).await;

        let plan = plan_of(&app, user).await;
        assert_eq!(
            plan["frontier_wait"]["topic"]["id"], "subtraction",
            "{plan}"
        );
        let until = sqlx::types::chrono::DateTime::parse_from_rfc3339(
            plan["frontier_wait"]["until"].as_str().unwrap(),
        )
        .unwrap()
        .timestamp_micros();
        let day = 86_400_000_000_i64;
        assert_eq!(until, failed_at + day, "the wait follows t0: {plan}");
    })
    .await;
}
