//! The three writes of unit U6: `POST /api/enroll`, `POST /api/session/start`
//! and `POST /api/session/end`. Each one is ONE transaction under the tenant's
//! advisory lock.

use axum::Json;
use axum::http::StatusCode;
use cadus_core::event::{Event, SchemaVersion, SessionEnd, SessionStart};
use cadus_store::state::{
    Projection, clear_web_state, load_session_plan, project_and_save, save_session_plan,
};
use serde_json::{Value, json};

use super::dashboard::due_counts;
use super::plan::compose_plan;
use super::rollover::{Rollover, session_day};
use super::store::{
    Ready, Reply, Tx, enrolled_event, event_slug, json_of, no_open_session, readiness_of,
    reply_committed, store, unknown_course,
};
use super::today::{frozen_json, local_date};
use super::zone_read::zone_in;
use crate::AppState;
use crate::error::ApiError;
use crate::state::{Content, INVALID_REQUEST};
use cadus_core::event::Timestamp;
use sqlx::types::Uuid;

/// The `course` field of an enroll body, or an empty text when it has none.
fn asked_course(body: Option<&Json<Value>>) -> String {
    body.and_then(|Json(value)| value.get("course"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The `minutes` field of a session-end body.
fn asked_minutes(body: Option<&Json<Value>>) -> Option<f64> {
    body.and_then(|Json(value)| value.get("minutes"))
        .and_then(Value::as_f64)
}

// --------------------------------------------------------------------------- //
// POST /api/enroll
// --------------------------------------------------------------------------- //

/// Switch the enrolled course (`api.py:824-846`).
///
/// The append, the re-projection, and the scratch clear are ONE transaction
/// under the tenant's advisory lock, so a course switch never commits against a
/// stale learner model or a stale served problem.
pub async fn enroll(req: Ready, body: Option<Json<Value>>) -> Reply {
    let course = asked_course(body.as_ref());
    if course.is_empty() {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            INVALID_REQUEST,
            "enroll requires a course id.",
        ));
    }
    let graph = req.graph();
    let Some(found) = graph.course(&course) else {
        return Err(unknown_course(&course));
    };
    let slug = event_slug(&found.id);

    let input = req.input();
    let (mut tx, projection) = req.locked_projection(&input).await?;
    let event = enrolled_event(req.now, projection.view.current_session.clone(), slug);
    req.append_and_fold(&mut tx, &event, &input).await?;
    // A new course makes every in-flight served problem stale.
    req.store(clear_web_state(&mut tx, req.user_id)).await?;

    let mut floor: Vec<&str> = graph
        .mastery_floor(&course)
        .unwrap_or_default()
        .into_iter()
        .map(|idx| graph.id_of(idx))
        .collect();
    floor.sort_unstable();
    let body = json!({
        "enrolled": course,
        "mastery_floor": floor,
        "floor_size": floor.len(),
    });
    reply_committed(tx, body).await
}

/// Freeze the set of the local day in `session_plans` (D-DP1).
///
/// The row stays when its `day` is today. Otherwise the plan of the new session
/// replaces it. No event is appended, so the log does not change.
pub(super) async fn freeze_day(
    state: &AppState,
    content: &Content,
    user_id: Uuid,
    now: Timestamp,
    tx: &mut Tx,
    projection: &Projection,
    session: &str,
) -> Result<(), ApiError> {
    let zone = zone_in(state, content, tx, user_id).await?;
    let day = local_date(now, zone.tz());
    let held = store(state, load_session_plan(tx, user_id)).await?;
    if held.is_some_and(|(_, plan)| plan["day"].as_str() == Some(day.to_string().as_str())) {
        return Ok(());
    }
    let readiness = readiness_of(state, content, tx).await?;
    let plan = compose_plan(
        content,
        zone.tz(),
        &projection.view,
        &projection.model,
        session,
        now,
        &readiness,
    );
    let frozen = frozen_json(&content.curriculum, &plan, day);
    store(state, save_session_plan(tx, user_id, session, &frozen)).await
}

// --------------------------------------------------------------------------- //
// POST /api/session/start
// --------------------------------------------------------------------------- //

/// Open a session, or resume the open one (`api.py:860-881`).
///
/// The scan, the decision, and the append are ONE transaction under the tenant's
/// advisory lock. `session_start` carries no `attempt_id`, so the FR-14 index
/// cannot dedup a second append out of an append-only log: the lock is the whole
/// idempotence argument (1.0 BUG-2).
pub async fn session_start(req: Ready) -> Reply {
    let input = req.input();
    let (mut tx, before) = req.locked_projection(&input).await?;

    let mut open = before.view.current_session.clone();
    // The day rollover: a session left open on an earlier day ends here, and
    // the branch below opens today's session.
    if let Some(stale) = open.as_deref() {
        let scratch = req.read_state(&mut tx).await?;
        let rollover = Rollover {
            state: &req.state,
            content: &req.content,
            zone: &req.zone,
            user_id: req.user_id,
            view: &before.view,
            session: stale,
            scratch: &scratch,
            now: req.now,
        };
        if rollover.is_due(&mut tx).await? {
            rollover.end(&mut tx).await?;
            open = None;
        }
    }
    let reopened = open.is_some();
    let session = match open {
        Some(session) => session,
        None => {
            // Named by the local day the rollover reads (UTC when no zone is set).
            let day = session_day(req.now.micros(), req.zone.tz());
            let session = before.view.new_session_id(day);
            let event = Event::SessionStart(SessionStart {
                ts: req.now,
                session: Some(session.clone()),
                v: SchemaVersion::current(),
            });
            req.append(&mut tx, &event).await?;
            session
        }
    };
    let projection = req
        .store(project_and_save(&mut tx, req.user_id, &input, None))
        .await?;

    // D-DP1: the first new session of the local day freezes the set of the day.
    // A reopened session and a second session of the same day keep the row.
    if !reopened {
        freeze_day(
            &req.state,
            &req.content,
            req.user_id,
            req.now,
            &mut tx,
            &projection,
            &session,
        )
        .await?;
    }

    // (Re)bind the scratch to this session. The bind resets it on a drift.
    let mut scratch = req.read_state(&mut tx).await?;
    scratch.bind(&session);
    req.write_state(&mut tx, &scratch).await?;

    let model = projection.model;
    let course = projection.view.enrollment_stack.last().map(String::as_str);
    let (front, due_count, _) = due_counts(
        &model,
        req.graph(),
        &req.content.cfg,
        req.now.micros(),
        course,
        &projection.view.lesson_failed_at,
    );
    let body = json!({
        "session": session,
        "reopened": reopened,
        "xp": json_of(&model.xp),
        "frontier": front.available,
        "due_reviews": due_count,
    });
    reply_committed(tx, body).await
}

// --------------------------------------------------------------------------- //
// POST /api/session/end
// --------------------------------------------------------------------------- //

/// Close the open session (`api.py:884-925`). `409 no_open_session` when none is.
pub async fn session_end(req: Ready, body: Option<Json<Value>>) -> Reply {
    let asked = asked_minutes(body.as_ref());
    let input = req.input();
    let (mut tx, before) = req.locked_projection(&input).await?;
    let session = before
        .view
        .current_session
        .clone()
        .ok_or_else(no_open_session)?;

    let scratch = req.read_state(&mut tx).await?;
    let minutes = asked.unwrap_or_else(|| (scratch.active_secs / 60.0 * 100.0).round() / 100.0);
    let xp_earned = before.view.xp_in_session(&session);
    let event = Event::SessionEnd(SessionEnd {
        ts: req.now,
        session: Some(session.clone()),
        v: SchemaVersion::current(),
        xp_earned,
        minutes,
    });
    let projection = req.append_and_fold(&mut tx, &event, &input).await?;
    req.store(clear_web_state(&mut tx, req.user_id)).await?;

    let body = json!({
        "session": session,
        "xp_earned": xp_earned,
        "minutes": minutes,
        "xp": json_of(&projection.model.xp),
        // The Anki route family defers past M5 (spec section 2), so nothing
        // fills `anki_queue` yet and the count is 0.
        "anki": {"pending": 0},
    });
    reply_committed(tx, body).await
}
