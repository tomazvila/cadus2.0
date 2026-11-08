//! The day rollover (D-F11 step 6): a session left open on an earlier day
//! closes at the learner's next request, and today's session opens.
//!
//! Every fixture seeds the open session `s_2026-01-01a` at 2026-01-01, so any
//! real clock reads a later day. The router turns the rollover ON; the shared
//! test router keeps it off.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use axum::Router;
use axum::http::{Method, StatusCode};
use cadus_store::test_support::TestDb;
use common::sessions::call;
use common::{
    LESSON, PROBLEM_ID, SESSION, addition_curriculum, answer_task, events_of_type,
    learner_with_kp1, parse, seed_learner, seed_open_session, state_with_content,
};
use serde_json::json;
use sqlx::types::Uuid;

/// The lesson router with the day rollover on.
fn rollover_app(db: &TestDb) -> Router {
    cadus_web::create_app(
        state_with_content(db, addition_curriculum(Vec::new())).with_day_rollover(true),
    )
}

/// The `session` field of every event of `kind`, oldest first.
async fn sessions_of(db: &TestDb, user: Uuid, kind: &str) -> Vec<String> {
    events_of_type(db, user, kind)
        .await
        .iter()
        .map(|payload| payload["session"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[tokio::test]
async fn the_first_start_of_a_new_day_ends_the_stale_session_and_opens_todays() {
    TestDb::with(|db| async move {
        let user = seed_learner(&db, "rollover-start@example.com").await;
        seed_open_session(&db, user).await;
        let app = rollover_app(&db);

        let (status, _, body) =
            call(&app, Method::POST, "/api/session/start", Some(user), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let started = parse(&body);
        assert_eq!(started["reopened"], false);
        let today = started["session"].as_str().unwrap().to_owned();
        assert_ne!(today, SESSION);

        assert_eq!(sessions_of(&db, user, "session_end").await, [SESSION]);
        assert_eq!(
            sessions_of(&db, user, "session_start").await,
            [SESSION.to_owned(), today.clone()]
        );

        // A second start the same day resumes today's session and writes nothing.
        let (status, _, body) =
            call(&app, Method::POST, "/api/session/start", Some(user), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(parse(&body)["reopened"], true);
        assert_eq!(parse(&body)["session"], today.as_str());
        assert_eq!(sessions_of(&db, user, "session_end").await.len(), 1);
    })
    .await;
}

#[tokio::test]
async fn an_answer_to_yesterdays_problem_is_graded_and_then_today_opens() {
    TestDb::with(|db| async move {
        // The live problem went on screen a day before the answer.
        let user = learner_with_kp1(&db, "rollover-answer@example.com", 86_400.0).await;
        let app = rollover_app(&db);

        let (status, body) = answer_task(
            &app,
            user,
            LESSON,
            json!({"problem_id": PROBLEM_ID, "answer": "13.5"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["correct"], true, "{body}");
        assert_eq!(body["rolled_over"], true);
        assert_eq!(
            body["rolled_over_notice"],
            "A new day started. Your answer is graded. The plan of today loads next."
        );

        // The attempt stands in the OLD session, and no day-long solve time
        // reaches the log.
        let attempts = events_of_type(&db, user, "attempt").await;
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0]["session"], SESSION);
        let ended = events_of_type(&db, user, "session_end").await;
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0]["session"], SESSION);
        // The attempt precedes the `session_end`, so the XP the log credits to
        // the session lands in it. One answer does not close the lesson, so
        // that XP is the sum of the result events of the session: none yet.
        assert!(attempts[0]["ts"].as_str() <= ended[0]["ts"].as_str());
        let credited: f64 = events_of_type(&db, user, "lesson_result")
            .await
            .iter()
            .map(|row| row["xp"].as_f64().unwrap_or(0.0))
            .sum();
        assert!((ended[0]["xp_earned"].as_f64().unwrap() - credited).abs() < 1e-9);
        let starts = sessions_of(&db, user, "session_start").await;
        assert_eq!(starts.len(), 2);
        let today = starts[1].clone();
        assert_ne!(today, SESSION);
        assert!(attempts[0]["secs"].as_i64().unwrap() < 86_400);

        // The Today card of the new day is frozen.
        let (status, _, body) = call(&app, Method::GET, "/api/status", Some(user), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(parse(&body)["today"]["frozen"], true);

        // The plan the client loads next is today's.
        let (status, _, body) =
            call(&app, Method::GET, "/api/session/plan", Some(user), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(parse(&body)["session"], today.as_str());

        // The old problem id names nothing any more.
        let (status, body) = answer_task(
            &app,
            user,
            LESSON,
            json!({"problem_id": PROBLEM_ID, "answer": "13.5"}),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(events_of_type(&db, user, "attempt").await.len(), 1);
        assert_eq!(sessions_of(&db, user, "session_end").await.len(), 1);
    })
    .await;
}

#[tokio::test]
async fn a_serve_for_yesterdays_session_still_answers_409() {
    TestDb::with(|db| async move {
        let user = learner_with_kp1(&db, "rollover-serve@example.com", 86_400.0).await;
        let app = rollover_app(&db);
        let (status, _, body) = call(
            &app,
            Method::POST,
            &format!("/api/task/{LESSON}/serve"),
            Some(user),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(parse(&body)["error"]["code"], "session_rolled_over");
        assert!(events_of_type(&db, user, "attempt").await.is_empty());
        assert_eq!(sessions_of(&db, user, "session_end").await, [SESSION]);
        assert_eq!(sessions_of(&db, user, "session_start").await.len(), 2);
    })
    .await;
}

#[tokio::test]
async fn the_status_of_a_stale_session_rolls_over_and_freezes_the_day() {
    TestDb::with(|db| async move {
        let user = seed_learner(&db, "rollover-status@example.com").await;
        seed_open_session(&db, user).await;
        let app = rollover_app(&db);

        let (status, _, body) = call(&app, Method::GET, "/api/status", Some(user), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let first = parse(&body);
        assert_eq!(first["session_open"], false, "{body}");
        assert_eq!(first["today"]["frozen"], true, "{body}");
        assert_eq!(sessions_of(&db, user, "session_end").await, [SESSION]);
        assert_eq!(sessions_of(&db, user, "session_start").await.len(), 1);

        // A second read changes nothing, and the first click keeps the frozen set.
        let (_, _, body) = call(&app, Method::GET, "/api/status", Some(user), None).await;
        assert_eq!(parse(&body)["today"]["frozen"], true);
        assert_eq!(sessions_of(&db, user, "session_end").await.len(), 1);
        let (status, _, body) =
            call(&app, Method::POST, "/api/session/start", Some(user), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(parse(&body)["reopened"], false);
        let (_, _, body) = call(&app, Method::GET, "/api/status", Some(user), None).await;
        let topics = |card: &serde_json::Value| -> Vec<serde_json::Value> {
            card["set"]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| entry["topic"].clone())
                .collect()
        };
        assert_eq!(topics(&parse(&body)["today"]), topics(&first["today"]));
        assert_eq!(parse(&body)["session_open"], true);
    })
    .await;
}

#[tokio::test]
async fn the_status_of_a_fresh_session_changes_nothing() {
    TestDb::with(|db| async move {
        let user = seed_learner(&db, "rollover-fresh@example.com").await;
        seed_open_session(&db, user).await;
        let app = rollover_app(&db);
        let (status, _, body) =
            call(&app, Method::POST, "/api/session/start", Some(user), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let before = events_of_type(&db, user, "session_end").await.len();
        let (status, _, body) = call(&app, Method::GET, "/api/status", Some(user), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(parse(&body)["session_open"], true);
        assert_eq!(events_of_type(&db, user, "session_end").await.len(), before);
        assert_eq!(sessions_of(&db, user, "session_start").await.len(), 2);
    })
    .await;
}

#[tokio::test]
async fn the_shared_router_keeps_the_rollover_off() {
    TestDb::with(|db| async move {
        let user = seed_learner(&db, "rollover-off@example.com").await;
        seed_open_session(&db, user).await;
        let app = common::sessions::app(&db);
        let (status, _, body) =
            call(&app, Method::POST, "/api/session/start", Some(user), None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(parse(&body)["reopened"], true);
        assert_eq!(parse(&body)["session"], SESSION);
        assert!(events_of_type(&db, user, "session_end").await.is_empty());
    })
    .await;
}
