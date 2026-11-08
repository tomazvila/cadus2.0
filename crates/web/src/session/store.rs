//! The request plumbing every route of the crate shares: the query bound, the
//! tenant transaction, the projection, the D-S6 document, and the envelopes of
//! the refusals more than one route gives.

use std::sync::Arc;

use axum::Json;
use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;
use cadus_core::event::{Enrolled, Event, SchemaVersion, Slug, TaskType, Timestamp};
use cadus_core::projector::ProjectionInput;
use cadus_core::readiness::ReadinessSet;
use cadus_store::content::approved_index_current;
use cadus_store::state::{
    EventRow, Projection, SessionView, append_event, load_events_after, load_web_state,
    lock_web_state, project_and_save, project_current, save_web_state,
};
use cadus_store::{Db, StoreError, begin_tenant, bounded};
use serde::Serialize;
use serde_json::Value;
use sqlx::types::Uuid;
use sqlx::types::chrono::{DateTime, Utc};
use sqlx::{Postgres, Transaction};

use super::INTERNAL_ERROR;
use super::zone_read::{projection_input, zone_of};
use crate::AppState;
use crate::error::ApiError;
use crate::state::{
    CURRICULUM_UNAVAILABLE, Content, NO_OPEN_SESSION, STATE_UNAVAILABLE, Tenant, UNKNOWN_COURSE,
    WebState,
};
use crate::zone::LearnerZone;

/// A tenant transaction.
pub(crate) type Tx = Transaction<'static, Postgres>;

/// The answer of a JSON route.
pub(crate) type Reply = Result<Json<Value>, ApiError>;

/// Run a store call under the client-side query bound of `db` (L1, R4).
pub(crate) async fn bound<T>(
    db: &Db,
    call: impl Future<Output = Result<T, StoreError>>,
) -> Result<T, StoreError> {
    bounded(db, async { Ok(call.await) }).await?
}

/// Map a store failure onto the envelope. The cause goes to the log, never to
/// the client: it names table and column text.
pub(crate) fn failed(err: &StoreError) -> ApiError {
    tracing::error!(error = %err, "cadus-web: a state operation failed");
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        INTERNAL_ERROR,
        "The server could not complete this request.",
    )
}

/// The envelope of a store failure.
fn store_failed(err: StoreError) -> ApiError {
    failed(&err)
}

/// The envelope of a commit or a rollback that failed.
pub(crate) fn db_failed(err: sqlx::Error) -> ApiError {
    failed(&err.into())
}

/// Run one store call under the client-side query bound (L1, R4), and map its
/// failure onto the envelope.
pub(crate) async fn store<T>(
    state: &AppState,
    call: impl Future<Output = Result<T, StoreError>>,
) -> Result<T, ApiError> {
    bound(&state.db, call).await.map_err(store_failed)
}

/// Commit the transaction and answer `body`.
pub(crate) async fn reply_committed(tx: Tx, body: Value) -> Result<Json<Value>, ApiError> {
    tx.commit().await.map(|()| Json(body)).map_err(db_failed)
}

/// Release a read-only transaction and answer `body`.
pub(crate) async fn reply_read(tx: Tx, body: Value) -> Result<Json<Value>, ApiError> {
    tx.rollback().await.map(|()| Json(body)).map_err(db_failed)
}

/// Open a tenant-bound transaction under the client-side query bound.
///
/// `begin_tenant` runs `set_config('app.user_id', $1, true)`, which is a
/// statement like any other, so it takes the bound of `DB_CLIENT_TIMEOUT_MS`
/// too (R4, L1).
pub(crate) async fn begin(state: &AppState, user_id: Uuid) -> Result<Tx, ApiError> {
    store(state, begin_tenant(state.db.pool(), user_id)).await
}

/// The curriculum of this process, or `503` when the binary loaded none.
pub(crate) fn content(state: &AppState) -> Result<&Content, ApiError> {
    state.content.as_deref().ok_or_else(curriculum_unavailable)
}

/// The `503` of a process with no curriculum.
fn curriculum_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        CURRICULUM_UNAVAILABLE,
        "This deployment has no curriculum loaded.",
    )
}

/// The `now` of one request, as the core spells it.
pub(crate) fn now_pair() -> (DateTime<Utc>, Timestamp) {
    let now = Utc::now();
    (now, Timestamp::from_micros(now.timestamp_micros()))
}

/// What a learner route reads before it opens its transaction: the tenant,
/// the curriculum, and the clock of the request.
///
/// The extractor answers `401 unauthorized` with no live credential, then
/// `503 curriculum_unavailable` when the binary loaded no curriculum, in that
/// order.
pub struct Ready {
    /// The shared state of the process.
    pub state: AppState,
    /// The request tenant.
    pub user_id: Uuid,
    /// The curriculum and the config of this process.
    pub content: Arc<Content>,
    /// The zone of the learner: every day computation of the request reads it.
    pub zone: LearnerZone,
    /// The wall clock of the request.
    pub wall: DateTime<Utc>,
    /// The same instant, as the core spells it.
    pub now: Timestamp,
}

impl FromRequestParts<AppState> for Ready {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let Tenant(user_id) = Tenant::from_request_parts(parts, state).await?;
        let content = state.content.clone().ok_or_else(curriculum_unavailable)?;
        let (wall, now) = now_pair();
        let zone = zone_of(state, &content, user_id).await?;
        Ok(Self {
            state: state.clone(),
            user_id,
            content,
            zone,
            wall,
            now,
        })
    }
}

impl Ready {
    /// The projection inputs of the request.
    pub(crate) fn input(&self) -> ProjectionInput<'_> {
        projection_input(&self.content, &self.zone, self.now)
    }

    /// The curriculum of this process.
    pub(crate) fn graph(&self) -> &cadus_core::curriculum::Curriculum {
        &self.content.curriculum
    }

    /// Run one store call for this request. See [`store`].
    pub(crate) async fn store<T>(
        &self,
        call: impl Future<Output = Result<T, StoreError>>,
    ) -> Result<T, ApiError> {
        store(&self.state, call).await
    }

    /// Open the tenant transaction. See [`begin`].
    pub(crate) async fn begin(&self) -> Result<Tx, ApiError> {
        begin(&self.state, self.user_id).await
    }

    /// Open a read transaction and fold the learner projection at this request's instant.
    pub(crate) async fn begin_projection(&self) -> Result<(Tx, Projection), ApiError> {
        let input = self.input();
        let mut tx = self.begin().await?;
        let projection = self
            .store(project_current(&mut tx, self.user_id, &input))
            .await?;
        Ok((tx, projection))
    }

    /// Open the tenant transaction and take the advisory lock. See
    /// [`open_locked`].
    pub(crate) async fn open_locked(&self) -> Result<Tx, ApiError> {
        open_locked(&self.state, self.user_id).await
    }

    /// Open the locked transaction and fold the model. See
    /// [`locked_projection`].
    pub(crate) async fn locked_projection(
        &self,
        input: &ProjectionInput<'_>,
    ) -> Result<(Tx, Projection), ApiError> {
        locked_projection(&self.state, self.user_id, input).await
    }

    /// Fold the model in a read-only transaction. See [`read_projection`].
    pub(crate) async fn read_projection(
        &self,
        input: &ProjectionInput<'_>,
    ) -> Result<Projection, ApiError> {
        read_projection(&self.state, self.user_id, input).await
    }

    /// Append one event. See [`append`].
    pub(crate) async fn append(&self, tx: &mut Tx, event: &Event) -> Result<Option<i64>, ApiError> {
        append(&self.state, tx, self.user_id, event).await
    }

    /// Append one event and fold it into the saved model. See
    /// [`append_and_fold`].
    pub(crate) async fn append_and_fold(
        &self,
        tx: &mut Tx,
        event: &Event,
        input: &ProjectionInput<'_>,
    ) -> Result<Projection, ApiError> {
        append_and_fold(&self.state, tx, self.user_id, event, input).await
    }

    /// Read the D-S6 document of the tenant. See [`read_state`].
    pub(crate) async fn read_state(&self, tx: &mut Tx) -> Result<WebState, ApiError> {
        read_state(&self.state.db, tx, self.user_id).await
    }

    /// Write the D-S6 document of the tenant. See [`write_state`].
    pub(crate) async fn write_state(
        &self,
        tx: &mut Tx,
        scratch: &WebState,
    ) -> Result<(), ApiError> {
        write_state(&self.state.db, tx, self.user_id, scratch).await
    }

    /// The readiness of every knowledge point of this process (D-F5). See
    /// [`readiness_of`].
    pub(crate) async fn readiness(&self, tx: &mut Tx) -> Result<ReadinessSet, ApiError> {
        readiness_of(&self.state, &self.content, tx).await
    }

    /// Read the window of the open session and repair the drill cadence. See
    /// [`view_for_open_session`].
    pub(crate) async fn view_for_open_session(
        &self,
        tx: &mut Tx,
        view: &mut SessionView,
        session: &str,
    ) -> Result<Vec<EventRow>, ApiError> {
        view_for_open_session(&self.state, tx, self.user_id, view, session).await
    }
}

/// The readiness of every knowledge point, in the caller's transaction (D-F5).
///
/// The curriculum half stands in [`Content`] from boot. This adds the store
/// half: ONE grouped read of the approved rows of `content_store`, then map
/// lookups. The read runs inside the caller's transaction, so the plan a route
/// composes and the state it validates against see one content store.
pub(crate) async fn readiness_of(
    state: &AppState,
    content: &Content,
    tx: &mut Tx,
) -> Result<ReadinessSet, ApiError> {
    let index = store(
        state,
        approved_index_current(
            &mut **tx,
            &content.curriculum,
            content.curriculum_context_digest()?,
            content.review_engine_digest(),
        ),
    )
    .await?;
    Ok(content.readiness.resolve(&index))
}

/// Open the tenant transaction and take the tenant's advisory lock.
pub(crate) async fn open_locked(state: &AppState, user_id: Uuid) -> Result<Tx, ApiError> {
    let mut tx = begin(state, user_id).await?;
    store(state, lock_web_state(&mut tx, user_id)).await?;
    Ok(tx)
}

/// Open the tenant transaction, take the tenant's advisory lock, and fold the
/// model to the head of the log.
pub(crate) async fn locked_projection(
    state: &AppState,
    user_id: Uuid,
    input: &ProjectionInput<'_>,
) -> Result<(Tx, Projection), ApiError> {
    let mut tx = open_locked(state, user_id).await?;
    let projection = store(state, project_current(&mut tx, user_id, input)).await?;
    Ok((tx, projection))
}

/// Fold the model to the head of the log in a transaction of its own, and
/// release it. The fold is a pure read.
pub(crate) async fn read_projection(
    state: &AppState,
    user_id: Uuid,
    input: &ProjectionInput<'_>,
) -> Result<Projection, ApiError> {
    let mut tx = begin(state, user_id).await?;
    let projection = store(state, project_current(&mut tx, user_id, input)).await?;
    tx.rollback().await.map(|()| projection).map_err(db_failed)
}

/// Append one event inside the caller's transaction. The answer is the `seq`
/// the row took, or `None` when the FR-14 index made the INSERT a no-op.
pub(crate) async fn append(
    state: &AppState,
    tx: &mut Tx,
    user_id: Uuid,
    event: &Event,
) -> Result<Option<i64>, ApiError> {
    store(state, append_event(tx, user_id, event, None)).await
}

/// Append one event and fold it into the saved model.
pub(crate) async fn append_and_fold(
    state: &AppState,
    tx: &mut Tx,
    user_id: Uuid,
    event: &Event,
    input: &ProjectionInput<'_>,
) -> Result<Projection, ApiError> {
    append(state, tx, user_id, event).await?;
    store(state, project_and_save(tx, user_id, input, None)).await
}

/// The `409 no_open_session` of a route that needs an open session.
pub(crate) fn no_open_session() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, NO_OPEN_SESSION, "No session is open.")
}

/// The `404 unknown_course` of a course id the curriculum does not hold.
pub(crate) fn unknown_course(course: &str) -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        UNKNOWN_COURSE,
        format!("No course {course:?} is in the curriculum."),
    )
}

/// The event-side slug of a curriculum id.
///
/// A curriculum slug is trimmed and non-empty, which is the one rule the event
/// slug checks, so the parse always reads and the fallback never runs.
pub(crate) fn event_slug(id: &cadus_core::curriculum::Slug) -> Slug {
    Slug::new(id.as_str()).unwrap_or_default()
}

/// The `enrolled` event of `course`, the same append `POST /api/enroll` makes.
pub(crate) fn enrolled_event(now: Timestamp, session: Option<String>, course: Slug) -> Event {
    Event::Enrolled(Enrolled {
        ts: now,
        session,
        v: SchemaVersion::current(),
        course,
        reason: None,
        return_to: None,
    })
}

/// The JSON of a model field, or `null` when it does not serialize.
pub(crate) fn json_of<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// The `500 state_unavailable` of a D-S6 document that did not read.
fn state_unreadable(reason: String) -> ApiError {
    tracing::error!(error = %reason, "cadus-web: the D-S6 document did not read");
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        STATE_UNAVAILABLE,
        "The stored session state is not readable.",
    )
}

/// Read the D-S6 document of this tenant. An absent row gives an empty one.
pub(crate) async fn read_state(
    db: &Db,
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> Result<WebState, ApiError> {
    let doc = bound(db, load_web_state(tx, user_id))
        .await
        .map_err(store_failed)?;
    let Some(doc) = doc else {
        return Ok(WebState::default());
    };
    WebState::from_doc(&doc).map_err(state_unreadable)
}

/// Write the D-S6 document of this tenant, inside the caller's transaction.
pub(crate) async fn write_state(
    db: &Db,
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    scratch: &WebState,
) -> Result<(), ApiError> {
    bound(db, save_web_state(tx, user_id, &scratch.to_doc()))
        .await
        .map_err(store_failed)
}

// --------------------------------------------------------------------------- //
// The ONE view of the open session (M5 review 2, findings V3 and V9)
// --------------------------------------------------------------------------- //

/// Take the drills the OPEN session itself served out of the cadence map.
///
/// [`cadus_core::selector::schedule_drills`] drops a topic whose last drill is
/// inside the 3.5-day window, and [`crate::serve::record_first_serve`] stamps
/// that instant at the FIRST serve of the drill. Without this step the drill
/// task leaves the plan while the learner still works through its 20 questions.
///
/// The cadence therefore reads "no NEW drill of this topic for 3.5 days", and a
/// drill the open session already works on stays in that session's plan. The
/// rule is the queue stability of `_reserve_open_plan` (`selector.py:1630`): a
/// task the session already serves keeps its id and its place.
fn forget_own_drills(view: &mut SessionView, events: &[EventRow], session: &str) {
    for row in events {
        if let Event::TaskServed(body) = &row.event
            && body.session.as_deref() == Some(session)
            && body.task_type == TaskType::Drill
            && let Some(topic) = body.topic.as_ref()
        {
            view.last_drill_at.remove(topic.as_str());
        }
    }
}

/// Read the events of the OPEN SESSION and repair the drill cadence of `view`.
///
/// It is the ONE view every route composes from: `POST /api/task/{id}/serve`
/// (through [`crate::serve::open`]), `GET /api/session/plan`, and
/// `GET /api/status`. Before M5 review 2 the repair lived inside the serve
/// alone, so the first serve of a drill took that drill out of the plan listing
/// and turned `drill_due` false while the serve route still handed out its
/// questions 2 to 20 (findings V3 and V9). Three derivations of one view drift
/// apart; one derivation cannot.
///
/// The answer is the window itself, in `seq` order and `session_start` first,
/// because the serve route reads it again for the tasks this session served.
/// The window starts AT the `session_start` that opened the session, so the read
/// asks for the events after the line before it. It is NOT the whole log (F15,
/// F18): a task id is `{session}-{task_type}-{topic}`, so every event of a task
/// of the open session stands in this window.
pub(crate) async fn view_for_open_session(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    view: &mut SessionView,
    session: &str,
) -> Result<Vec<EventRow>, ApiError> {
    let after = view.session_start_seq.unwrap_or(0).saturating_sub(1);
    let events = store(state, load_events_after(tx, user_id, after)).await?;
    forget_own_drills(view, &events, session);
    Ok(events)
}
