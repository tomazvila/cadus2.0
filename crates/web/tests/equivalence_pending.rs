//! D-L6: an answer that goes to the background equivalence check is PENDING,
//! not a miss, until the verdict lands.
//!
//! The grade route stores it as `ungraded`, so no miss rule reads it. The poll
//! route runs the miss rules once, when a REFUSED verdict lands.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;

use axum::Router;
use cadus_core::curriculum::{Slug, review_context_digest};
use cadus_core::event::{
    AttemptOutcome, Event, Regraded, RegradedAttempt, SchemaVersion, Timestamp, WorkQuality,
};
use cadus_store::equivalence::{self, JOB_CAPPED, JOB_DONE, NOTE_ACCEPTED, NOTE_REFUSED, Verdict};
use cadus_store::test_support::TestDb;
use cadus_web::state::WebState;
use common::*;
use serde_json::{Value, json};
use sqlx::types::Uuid;

/// The wrong-looking answer the background check decides.
const CHECKED: &str = "13";

/// The router with `subtraction` a KEY prerequisite of `addition/kp1`.
fn app_with_key_prereq(db: &TestDb) -> Router {
    cadus_web::create_app(
        state_with_content(
            db,
            addition_curriculum(vec![Slug::new("subtraction").unwrap()]),
        )
        .with_background_check(true),
    )
}

/// A learner whose lesson stands at `kp1` with one decided miss behind it.
async fn lesson_with_one_miss(db: &TestDb, email: &str) -> Uuid {
    let user = seed_learner(db, email).await;
    seed_open_session(db, user).await;
    seed_attempt(db, user, 2, &format!("{LESSON}-seed-0"), a_miss()).await;
    put_state(
        db,
        user,
        &lesson_state(lesson_problem(20.0, "kp1", Vec::new()), 1, false),
    )
    .await;
    user
}

fn verdict(equivalent: bool) -> Verdict {
    Verdict {
        equivalent,
        reason: if equivalent {
            "the same value in other words".to_owned()
        } else {
            "the value differs from the key".to_owned()
        },
        model: "test-model".to_owned(),
    }
}

/// What the worker does with a verdict: the cache row, the `regraded` event
/// (none for a cap) and the settle.
async fn worker_lands(db: &TestDb, user: Uuid, reply: &Value, equivalent: bool) {
    let job = Uuid::parse_str(reply["equivalence"]["id"].as_str().unwrap()).unwrap();
    let detail = equivalence::detail(&db.admin, job).await.unwrap().unwrap();
    let payload: equivalence::JobPayload = serde_json::from_value(detail.payload).unwrap();
    let verdict = verdict(equivalent);
    let mut tx = db.admin.begin().await.unwrap();
    equivalence::cache_put(
        &mut *tx,
        &payload.item_digest,
        &equivalence::cache_key(&payload.given_answer),
        &verdict,
    )
    .await
    .unwrap();
    let event = Event::Regraded(Regraded {
        ts: Timestamp::from_micros(sqlx::types::chrono::Utc::now().timestamp_micros()),
        session: None,
        v: SchemaVersion::current(),
        task_id: payload.task_id.clone(),
        topic: cadus_core::event::Slug::new(&payload.topic).unwrap(),
        attempts: vec![RegradedAttempt {
            attempt_id: reply["attempt_id"].as_str().unwrap().to_owned(),
            outcome: Some(if equivalent {
                AttemptOutcome::Correct
            } else {
                AttemptOutcome::Incorrect
            }),
            work_quality: WorkQuality::NearlyPassable,
            error_tags: Vec::new(),
            grader_note: Some(
                if equivalent {
                    NOTE_ACCEPTED
                } else {
                    NOTE_REFUSED
                }
                .to_owned(),
            ),
        }],
        quality_tier: None,
        xp: None,
        reason: "test".to_owned(),
    });
    cadus_store::state::append_event(&mut tx, user, &event, None)
        .await
        .unwrap();
    equivalence::settle(
        &mut *tx,
        job,
        JOB_DONE,
        Some(&serde_json::to_value(&verdict).unwrap()),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

fn poll_uri(reply: &Value) -> String {
    format!(
        "/api/equivalence/{}",
        reply["equivalence"]["id"].as_str().unwrap()
    )
}

/// The pending reply claims nothing: no verdict, no solution, no follow-up.
fn assert_pending_reply(reply: &Value) {
    assert_eq!(reply["outcome"], "ungraded", "{reply}");
    assert_eq!(reply["reason"], "equivalence check pending", "{reply}");
    assert!(reply.get("correct").is_none(), "{reply}");
    assert!(reply.get("solution").is_none(), "{reply}");
    assert!(reply.get("re_solve").is_none(), "{reply}");
    assert!(reply.get("teach_first").is_none(), "{reply}");
    assert!(reply.get("checker_text").is_none(), "{reply}");
    assert_eq!(reply["remediation"], json!([]), "{reply}");
    assert_eq!(reply["task_status"], "continue", "{reply}");
    assert_eq!(reply["equivalence"]["status"], "pending", "{reply}");
    assert!(reply["next"].is_object(), "the task continues: {reply}");
}

/// (a) The owner's sequence: a miss, then an answer that waits for the check.
/// The check accepts it. No remediation is ever written, and the point
/// passes as the pass rule says.
#[tokio::test]
async fn a_pending_answer_that_the_check_accepts_never_remediates() {
    TestDb::with(|db| async move {
        let app = app_with_key_prereq(&db);
        let user = lesson_with_one_miss(&db, "pending-accept@example.test").await;
        let reply = answer_lesson_ok(&app, user, CHECKED).await;
        assert_pending_reply(&reply);
        assert!(
            events_of_type(&db, user, "remediation_triggered")
                .await
                .is_empty()
        );
        let stored = events_of_type(&db, user, "attempt").await;
        assert_eq!(
            stored[1]["outcome"],
            json!({"ungraded": {"reason": "equivalence check pending"}})
        );
        assert_eq!(stored[1]["correct"], false);
        assert_eq!(stored[1]["grader_note"], "equivalence check pending");

        worker_lands(&db, user, &reply, true).await;
        let landed = get_ok(&app, user, &poll_uri(&reply)).await;
        assert_eq!(landed["verdict"]["status"], "accepted", "{landed}");
        assert!(landed["verdict"].get("teach_first").is_none());
        assert!(
            events_of_type(&db, user, "remediation_triggered")
                .await
                .is_empty()
        );
        assert!(events_of_type(&db, user, "lesson_result").await.is_empty());

        // One miss, the accepted answer, then a right answer: the pass rule
        // reads the corrected answer as right, so the point passes.
        let live = stored_state(&db, user).await.served[LESSON].clone();
        let (status, next) = answer_task(
            &app,
            user,
            LESSON,
            json!({"problem_id": live.problem_id, "answer": live.expected.answer}),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK, "{next}");
        assert_eq!(next["correct"], true, "{next}");
        assert_eq!(next["task_status"], "kp_advance", "{next}");
        assert!(
            events_of_type(&db, user, "remediation_triggered")
                .await
                .is_empty()
        );
    })
    .await;
}

/// (b) The same sequence, and the check refuses. The refusal makes the answer a
/// decided miss: the poll carries the solution and `teach_first`, and the
/// in-sitting prerequisite step is written once.
#[tokio::test]
async fn a_refused_check_lands_the_miss_rules_once() {
    TestDb::with(|db| async move {
        let app = app_with_key_prereq(&db);
        let user = lesson_with_one_miss(&db, "pending-refuse@example.test").await;
        let reply = answer_lesson_ok(&app, user, CHECKED).await;
        assert_pending_reply(&reply);
        assert!(
            events_of_type(&db, user, "remediation_triggered")
                .await
                .is_empty()
        );

        worker_lands(&db, user, &reply, false).await;
        let first = get_ok(&app, user, &poll_uri(&reply)).await;
        let view = &first["verdict"];
        assert_eq!(view["status"], "refused", "{first}");
        assert_eq!(view["solution"], SOLUTION, "{first}");
        assert_eq!(view["reason"], "the value differs from the key");
        assert_eq!(
            view["teach_first"],
            json!({"topic": "addition", "kp": "kp1"})
        );
        assert_eq!(view["task_status"], "continue");
        assert_eq!(
            view["remediation"],
            json!([{"kind": "in_sitting_prereq", "targets": ["subtraction"]}])
        );
        let queued = events_of_type(&db, user, "remediation_triggered").await;
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0]["kind"], "in_sitting_prereq");

        // A repeat poll runs nothing again and writes nothing again.
        let again = get_ok(&app, user, &poll_uri(&reply)).await;
        assert_eq!(again["verdict"]["status"], "refused");
        assert!(again["verdict"].get("teach_first").is_none());
        assert_eq!(
            events_of_type(&db, user, "remediation_triggered")
                .await
                .len(),
            1
        );
        let regraded = events_of_type(&db, user, "regraded").await;
        assert_eq!(regraded.len(), 1);
        assert_eq!(regraded[0]["attempts"][0]["outcome"], "incorrect");
    })
    .await;
}

/// A review at its learner, with the pool the corrective loop draws from.
async fn review_learner(db: &TestDb, email: &str) -> Uuid {
    let user = seed_learner(db, email).await;
    seed_open_session(db, user).await;
    seed_due_review(db, user).await;
    put_state(db, user, &WebState::for_session(SESSION)).await;
    let digest = review_context_digest(&addition_curriculum(Vec::new())).unwrap();
    for kp in ["kp1", "kp2"] {
        for index in 0..8 {
            seed_pool_row(
                db,
                user,
                &format!("addition/{kp}"),
                &format!("Give {kp} value {index}."),
                &index.to_string(),
                &format!("pending-{kp}-{index}"),
                (&digest, cadus_core::review_engine::DIGEST),
            )
            .await;
        }
    }
    user
}

async fn review_answer(app: &Router, db: &TestDb, user: Uuid, extra: Value) -> Value {
    let live = stored_state(db, user).await.served[REVIEW].clone();
    let mut body = json!({ "problem_id": live.problem_id });
    for (key, value) in extra.as_object().unwrap() {
        body[key] = value.clone();
    }
    let (status, reply) = answer_task(app, user, REVIEW, body).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{reply}");
    reply
}

/// (c) Two decided misses, then an answer that waits. The refusal is the third
/// miss in a row, so the corrective loop ends and the review closes as failed.
#[tokio::test]
async fn a_refused_check_that_reaches_the_loop_limit_closes_the_review() {
    TestDb::with(|db| async move {
        let app = checked_app(&db);
        let user = review_learner(&db, "pending-loop@example.test").await;
        serve_ok(&app, user, REVIEW).await;
        for _ in 0..2 {
            let miss = review_answer(&app, &db, user, json!({"answer": "", "gave_up": true})).await;
            assert_eq!(miss["outcome"], "incorrect");
        }
        let reply = review_answer(&app, &db, user, json!({"answer": "99999"})).await;
        assert_eq!(reply["outcome"], "ungraded", "{reply}");
        assert_eq!(reply["task_status"], "continue");
        assert!(reply.get("teach_first").is_none());
        assert!(events_of_type(&db, user, "review_result").await.is_empty());

        worker_lands(&db, user, &reply, false).await;
        let landed = get_ok(&app, user, &poll_uri(&reply)).await;
        assert_eq!(landed["verdict"]["status"], "refused", "{landed}");
        assert_eq!(landed["verdict"]["task_status"], "task_failed", "{landed}");
        let closes = events_of_type(&db, user, "review_result").await;
        assert_eq!(closes.len(), 1);
        assert_eq!(closes[0]["passed"], false);
        assert_eq!(closes[0]["task_id"], REVIEW);
        assert!(stored_state(&db, user).await.tasks[REVIEW].done);
    })
    .await;
}

/// (d) The daily cap refuses the call. The job ends `capped`; the attempt stays
/// ungraded, and nothing fires: an outage is never a miss (D-F2).
#[tokio::test]
async fn a_capped_check_leaves_the_attempt_ungraded_and_fires_nothing() {
    TestDb::with(|db| async move {
        let app = app_with_key_prereq(&db);
        let user = lesson_with_one_miss(&db, "pending-cap@example.test").await;
        let reply = answer_lesson_ok(&app, user, CHECKED).await;
        let job = Uuid::parse_str(reply["equivalence"]["id"].as_str().unwrap()).unwrap();
        equivalence::settle(&db.admin, job, JOB_CAPPED, None)
            .await
            .unwrap();

        let polled = get_ok(&app, user, &poll_uri(&reply)).await;
        assert_eq!(polled["verdict"]["status"], "failed", "{polled}");
        assert!(polled["verdict"].get("teach_first").is_none());
        assert!(
            events_of_type(&db, user, "remediation_triggered")
                .await
                .is_empty()
        );
        assert!(events_of_type(&db, user, "regraded").await.is_empty());
        assert!(events_of_type(&db, user, "lesson_result").await.is_empty());
        let stored = events_of_type(&db, user, "attempt").await;
        assert_eq!(
            stored[1]["outcome"]["ungraded"]["reason"],
            "equivalence check pending"
        );
    })
    .await;
}
