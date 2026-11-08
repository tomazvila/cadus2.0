//! The request-tier half of Amendment K (steer note 114, the owner's design).
//!
//! The web tier never calls a model (L6, a build guard). It does three local
//! things:
//!
//! 1. **The cache lookup.** On a deterministic wrong or unparseable answer,
//!    the normalized learner text is looked up in `equivalence_cache`. A hit
//!    answers at once: an EQUIVALENT verdict counts as correct for the topic
//!    and for mastery (note 114, point 4), and a NOT verdict leaves the
//!    deterministic wrong with the model's one-line reason beside it.
//! 2. **The enqueue.** A miss with no cached verdict writes one
//!    `equivalence_jobs` row inside the grade transaction (the A4 pattern).
//!    The reply carries `equivalence: {id, status: "pending"}` and the
//!    deterministic verdict stands until the background verdict lands.
//! 3. **The poll route.** `GET /api/equivalence/{id}` answers the standing
//!    verdict of one job, tenant-scoped by the row's policy.
//!
//! The worker does the rest: one claim, one local-model call, the cache
//! write, the settle, and — for an accepted verdict — the `regraded` event
//! that folds the correct answer into the learner's log.
//!
//! # The daily cap
//!
//! The cap counts in the worker ([`DAILY_CAP`]), at claim time: the request
//! tier does no counting queries on its hot path.

use axum::Json;
use axum::extract::{Path as ApiPath, State};
use cadus_store::equivalence::{self, JOB_CAPPED, JOB_DONE, JOB_PENDING, Verdict};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::types::Uuid;

use crate::AppState;
use crate::error::ApiError;
use crate::session::{Tx, begin, store};
use crate::state::{ServedProblem, Tenant};

/// The reply key of the equivalence field.
pub const FIELD: &str = "equivalence";

/// The `status` value of a cache hit that flipped the answer to correct.
pub const STATUS_ACCEPTED: &str = "accepted";

/// The `status` value of a cache hit that kept the answer wrong.
pub const STATUS_REFUSED: &str = "refused";

/// The `status` value of a fresh enqueue (the background check is running).
pub const STATUS_PENDING: &str = "pending";

/// The `status` value of a job the worker could not decide.
pub const STATUS_FAILED: &str = "failed";

/// The one grader note an accepted verdict stamps on the attempt.
pub const ACCEPTED_NOTE: &str = "equivalence (cached background verdict)";

/// The reason field of a refused verdict's reply line.
pub const REFUSED_PREFIX: &str = "A background check of this answer read: ";

/// The normalized cache key of one learner answer (shared with the worker,
/// so the write and the lookup use one key).
pub use cadus_store::equivalence::cache_key;

/// The item digest a served problem is keyed by in the cache.
///
/// The hand-off digest is the stable semantic identity; a problem drawn
/// before hand-offs records one carries none, and the problem-text hash is
/// the fallback the attempt event itself uses.
#[must_use]
pub fn item_digest(served: &ServedProblem) -> String {
    served.handoff.as_ref().map_or_else(
        || cadus_core::learner::problem_text_hash(&served.text),
        |handoff| handoff.item_digest.clone(),
    )
}

/// The cache namespace for equivalence verdicts on structured unit answers.
/// A versioned prefix keeps model interpretations made before unit contracts
/// distinct while leaving general hand-off identity unchanged.
const UNIT_CACHE_NAMESPACE: &str = "cadus/equivalence-cache/unit/v1";

/// The identity used only by the equivalence cache and its worker jobs.
///
/// Unit policy adds meaning that the hand-off digest deliberately omits. Hash
/// a structured JSON tuple so the statement digest, expected key, and complete
/// unit contract cannot collide through ambiguous string concatenation. Other
/// contracts retain the historical text-only cache identity.
#[must_use]
pub fn cache_item_digest(served: &ServedProblem) -> String {
    let base = item_digest(served);
    if !matches!(
        served.expected.answer_contract,
        Some(cadus_core::answer::AnswerContract::Unit { .. })
    ) {
        return base;
    }
    let identity = json!([
        UNIT_CACHE_NAMESPACE,
        base,
        served.expected.answer,
        served.expected.answer_contract,
    ]);
    format!("{:x}", Sha256::digest(identity.to_string().as_bytes()))
}

/// The outcome the cached verdict turns the deterministic grade into.
pub enum Cached {
    /// The model accepted the answer: correct, with the equivalence note.
    Accepted(Verdict),
    /// The model refused it: the deterministic wrong stands, with the reason.
    Refused(Verdict),
}

/// Look one answer up in the cache, inside the caller's transaction.
///
/// # Errors
///
/// Returns [`ApiError`] when the statement fails or the bound expires.
pub async fn lookup(
    state: &AppState,
    tx: &mut Tx,
    served: &ServedProblem,
    answer: &str,
) -> Result<Option<Cached>, ApiError> {
    let hit = store(
        state,
        equivalence::cache_hit(&mut **tx, &cache_item_digest(served), &cache_key(answer)),
    )
    .await?;
    tracing::info!(
        hit = hit.is_some(),
        equivalent = hit.as_ref().map(|verdict| verdict.equivalent),
        "equivalence: cache lookup"
    );
    Ok(hit.map(|verdict| {
        if verdict.equivalent {
            Cached::Accepted(verdict)
        } else {
            Cached::Refused(verdict)
        }
    }))
}

/// Put one job on the background queue, inside the grade transaction.
///
/// The insert is idempotent per attempt, so a retried request names one job.
///
/// # Errors
///
/// Returns [`ApiError`] when the statement fails; the caller decides whether
/// a failed enqueue stops the grade (it must not: the deterministic verdict
/// stands without the background check).
pub async fn enqueue(
    state: &AppState,
    tx: &mut Tx,
    user_id: Uuid,
    attempt_id: &str,
    served: &ServedProblem,
    answer: &str,
) -> Result<Option<Uuid>, ApiError> {
    let payload = equivalence::JobPayload {
        v: equivalence::PAYLOAD_VERSION,
        task_id: served.task_id.clone(),
        topic: served.serving_topic().unwrap_or_default().to_owned(),
        item_digest: cache_item_digest(served),
        problem: served.text.clone(),
        expected: served.expected.answer.clone(),
        answer_contract: served
            .expected
            .answer_contract
            .as_ref()
            .map(|contract| serde_json::to_string(contract).unwrap_or_default()),
        given_answer: answer.to_owned(),
        solution: served.solution_sketch.clone(),
    };
    let document =
        serde_json::to_value(&payload).map_err(|_| ApiError::internal("equivalence payload"))?;
    let write = equivalence::enqueue(tx, user_id, attempt_id, &document);
    match store(state, write).await {
        Ok(id) => Ok(Some(id)),
        // A failed enqueue never stops the grade: the deterministic verdict
        // stands, and the next attempt of the same answer re-enqueues.
        Err(_) => {
            tracing::warn!(attempt_id, "equivalence: the enqueue failed");
            Ok(None)
        }
    }
}

/// The lines a cached verdict shows: the same lines a worked job would carry.
fn cached_steps(served: &ServedProblem, answer: &str, verdict: &Verdict) -> Vec<Value> {
    let reason = equivalence::clip(&verdict.reason);
    let result = if verdict.equivalent {
        format!("Result: correct. {reason}")
    } else {
        format!("Result: not the same answer. {reason}")
    };
    vec![
        json!({ "text": format!("Reading your answer: `{}`", equivalence::clip(answer)) }),
        json!({ "text": format!(
            "Comparing it with the expected answer: `{}`",
            equivalence::clip(&served.expected.answer)
        ) }),
        json!({ "text": result }),
    ]
}

/// The short form of an accepted answer whose form differed, when one exists.
fn accepted_form(served: &ServedProblem, answer: &str) -> Option<String> {
    let contract = served
        .expected
        .answer_contract
        .as_ref()
        .and_then(|contract| serde_json::to_string(contract).ok());
    equivalence::shorter_form(&served.expected.answer, contract.as_deref(), answer)
}

/// The reply field of one submission: the cache verdict, or the pending job.
#[must_use]
pub fn reply_field(
    hit: Option<&Cached>,
    job: Option<Uuid>,
    served: &ServedProblem,
    answer: &str,
) -> Value {
    match (hit, job) {
        (Some(Cached::Accepted(verdict)), _) => {
            let mut field = json!({
                "status": STATUS_ACCEPTED,
                "reason": verdict.reason,
                "model": verdict.model,
                "steps": cached_steps(served, answer, verdict),
            });
            if let Some(form) = accepted_form(served, answer) {
                field["accepted_form"] = json!(form);
            }
            field
        }
        (Some(Cached::Refused(verdict)), _) => json!({
            "status": STATUS_REFUSED,
            "reason": verdict.reason,
            "model": verdict.model,
            "steps": cached_steps(served, answer, verdict),
        }),
        (None, Some(id)) => json!({
            "id": id.to_string(),
            "status": STATUS_PENDING,
            "steps": Vec::<Value>::new(),
        }),
        (None, None) => Value::Null,
    }
}

/// Read one job row into the poll reply (the tenant policy scopes the read).
///
/// The reply derives from the stored job and the stored attempt: the status
/// from the settled result, the lines from the job's steps, the XP from the
/// rewrite of the attempt.
#[must_use]
pub fn poll_view(
    row: &equivalence::JobRow,
    detail: Option<&equivalence::JobDetail>,
    xp: Option<f64>,
    refused: Option<&crate::grade::RefusedLanding>,
) -> Value {
    let steps: Vec<Value> = detail
        .map(|detail| {
            detail
                .steps
                .iter()
                .map(|step| json!({ "text": step.text }))
                .collect()
        })
        .unwrap_or_default();
    let mut status = match row.status.as_str() {
        JOB_DONE => {
            let verdict: Option<Verdict> = row
                .result
                .as_ref()
                .and_then(|doc| serde_json::from_value(doc.clone()).ok());
            match verdict {
                Some(verdict) if verdict.equivalent => json!({
                    "status": STATUS_ACCEPTED,
                    "reason": verdict.reason,
                    "model": verdict.model,
                }),
                Some(verdict) => json!({
                    "status": STATUS_REFUSED,
                    "reason": verdict.reason,
                    "model": verdict.model,
                }),
                None => json!({ "status": STATUS_FAILED }),
            }
        }
        JOB_PENDING => json!({ "status": STATUS_PENDING }),
        "running" => json!({ "status": STATUS_PENDING }),
        equivalence::JOB_FAILED => json!({ "status": STATUS_FAILED }),
        JOB_CAPPED => json!({ "status": STATUS_FAILED }),
        other => json!({ "status": other }),
    };
    status["steps"] = json!(steps);
    if status["status"] == STATUS_ACCEPTED {
        if let Some(payload) = detail.and_then(|detail| {
            serde_json::from_value::<equivalence::JobPayload>(detail.payload.clone()).ok()
        }) && let Some(form) = equivalence::shorter_form(
            &payload.expected,
            payload.answer_contract.as_deref(),
            &payload.given_answer,
        ) {
            status["accepted_form"] = json!(form);
        }
        if let Some(xp) = xp {
            status["xp"] = json!(xp);
        }
    }
    if status["status"] == STATUS_REFUSED {
        refused_fields(&mut status, detail, refused);
    }
    json!({
        "id": row.id,
        "attempt_id": row.attempt_id,
        "verdict": status,
    })
}

/// The parts of a refused verdict (D-L6): the solution of the item, and what
/// the miss rules decided when this poll landed the refusal.
fn refused_fields(
    status: &mut Value,
    detail: Option<&equivalence::JobDetail>,
    landing: Option<&crate::grade::RefusedLanding>,
) {
    let solution = detail
        .and_then(|detail| {
            serde_json::from_value::<equivalence::JobPayload>(detail.payload.clone()).ok()
        })
        .and_then(|payload| payload.solution);
    if let Some(solution) = solution {
        status["solution"] = json!(solution);
    }
    let Some(landing) = landing else {
        return;
    };
    if let Some(task_status) = landing.task_status {
        status["task_status"] = json!(task_status);
    }
    if !landing.remediation.is_empty() {
        status["remediation"] = json!(landing.remediation);
    }
    if let Some(page) = &landing.teach_first {
        status["teach_first"] = page.clone();
    }
}

/// `GET /api/equivalence/{id}`: the standing verdict of one job.
///
/// The read runs inside `begin_tenant`, and the statement names no `user_id`:
/// the `tenant_isolation` policy scopes it, so another tenant's id answers
/// `404`.
pub(crate) async fn poll(
    State(state): State<AppState>,
    Tenant(user_id): Tenant,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let mut tx = begin(&state, user_id).await?;
    let row = store(&state, equivalence::job(&mut *tx, id)).await?;
    let detail = store(&state, equivalence::detail(&mut *tx, id)).await?;
    drop(tx);
    let Some(row) = row else {
        return Err(ApiError::not_found());
    };
    let accepted = row.status == JOB_DONE
        && row
            .result
            .as_ref()
            .and_then(|doc| serde_json::from_value::<Verdict>(doc.clone()).ok())
            .is_some_and(|verdict| verdict.equivalent);
    let refused = row.status == JOB_DONE
        && row
            .result
            .as_ref()
            .and_then(|doc| serde_json::from_value::<Verdict>(doc.clone()).ok())
            .is_some_and(|verdict| !verdict.equivalent);
    let mut landing = None;
    if refused && detail.as_ref().is_some_and(|detail| !detail.landed) {
        // The first poll that reads a refused job runs the miss rules the grade
        // route skipped while the answer was pending (D-L6). A failure leaves
        // the job un-landed, and the next poll tries again.
        match crate::grade::land_refused(&state, user_id, id, &row.attempt_id).await {
            Ok(landed) => landing = landed,
            Err(_) => tracing::warn!(job = %id, "equivalence: the refusal did not land"),
        }
    }
    let mut xp = detail.as_ref().and_then(|detail| detail.landed_xp);
    if accepted && detail.as_ref().is_some_and(|detail| !detail.landed) {
        // The first poll that reads an accepted job rewrites the stored
        // attempt. A failure leaves the job un-landed, and the next poll
        // tries again; the reply still tells the truth about the verdict.
        match crate::grade::land_accepted(&state, user_id, id, &row.attempt_id).await {
            Ok(landed) => xp = landed.or(xp),
            Err(_) => tracing::warn!(job = %id, "equivalence: the rewrite did not land"),
        }
    }
    Ok(Json(poll_view(&row, detail.as_ref(), xp, landing.as_ref())))
}

/// The router of the poll route.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new().route("/api/equivalence/{id}", axum::routing::get(poll))
}
