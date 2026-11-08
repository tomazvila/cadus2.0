//! `POST /api/task/{task_id}/serve`: one transaction, the `task_served` event,
//! and the one place that installs a served problem.

#[cfg(test)]
use super::exposure::exposure_of;
use super::exposure::{
    HandoffRequest, ProbeCandidate, record_handoff, repeats_feedback, repeats_probe,
};
use super::*;

/// The task ids this session already served (`served_task_ids`,
/// `service.py:1078`).
///
/// `events` is the window of the OPEN SESSION, and the filter still reads the
/// session field of every row, because a log whose `session_start` names no
/// session gives a window over the WHOLE log.
fn served_task_ids(events: &[EventRow], session: &str) -> BTreeSet<String> {
    events
        .iter()
        .filter_map(|row| match &row.event {
            Event::TaskServed(body) if body.session.as_deref() == Some(session) => {
                Some(body.task_id.clone())
            }
            _ => None,
        })
        .collect()
}

/// The slug of one topic or knowledge point id, or `None` for a malformed id.
fn slug_of(id: &str) -> Option<Slug> {
    Slug::new(id).ok()
}

/// Append `task_served` the first time this session serves `task` (D-M5-8).
///
/// It is the ONE source of `SessionView::last_drill_at`, and so of the 3.5-day
/// drill cadence: no other 2.0 path writes the event (M5 review 1, finding
/// F17). 1.0 appends it at plan composition (`service.py:1302-1321`); 2.0
/// appends it here, because `GET /api/session/plan` stays a pure read (trap W3).
///
/// It is idempotent per task id: a re-serve, the next question of a running
/// task, and a second browser tab all find the id in `events` and write nothing.
/// The caller holds the advisory lock, so the read of the window and the append
/// cannot interleave with another append of this learner.
///
/// The event carries the fields 1.0 records. `problems` stays empty: 1.0 emits
/// the event before it draws a statement, and no 2.0 code reads the stubs.
///
/// The answer is `true` when the append went in. The caller folds and saves on a
/// `true`, so the log head and the fold cursor leave the transaction together
/// (M5 review 2, findings V1 and V8).
pub(crate) async fn record_first_serve(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    task: &Task,
    session: &str,
    events: &[EventRow],
    now: Timestamp,
) -> Result<bool, ApiError> {
    if served_task_ids(events, session).contains(&task.task_id) {
        return Ok(false);
    }
    let event = Event::TaskServed(TaskServed {
        ts: now,
        session: Some(session.to_owned()),
        v: SchemaVersion::current(),
        task_id: task.task_id.clone(),
        task_type: task.task_type,
        // A quiz task spans many topics and names none of its own, so its event
        // carries no topic (`service.py:1307-1310`, trap D2).
        topic: task.topic.as_deref().and_then(slug_of),
        kp: task.start_at_kp.as_deref().and_then(slug_of),
        problems: Vec::new(),
        component_topics: task
            .component_topics
            .iter()
            .map(String::as_str)
            .filter_map(slug_of)
            .collect(),
        seed: None,
        // f19-retention: the marker the fold counts the SESSION probe by, and the
        // grade route writes the measurement event from (D-F11).
        probe_delay_days: task.probe_delay_days,
        confirm: task.confirm,
    });
    store(state, append_event(tx, user_id, &event, None)).await?;
    Ok(true)
}

/// Serve this task's problem, taking one from the D-S5 pool (`api.py:1014-1060`).
///
/// The whole route is ONE transaction. A problem that is already live is handed
/// straight back with a fresh `started_at` and the same `problem_id`.
///
/// The attempts the session's event window already holds for one task
/// (F-grind-6). Mirrors the count `grade::submission::attempt_index` derives
/// its attempt ids from: the durable answer record of the task.
fn attempts_in_window(events: &[EventRow], task_id: &str) -> i64 {
    let prefix = format!("{task_id}-");
    events
        .iter()
        .filter(|row| match &row.event {
            Event::Attempt(attempt) => attempt
                .attempt_id
                .strip_prefix(&prefix)
                .is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_digit())),
            _ => false,
        })
        .count() as i64
}

pub async fn serve(
    State(state): State<AppState>,
    Tenant(user_id): Tenant,
    ApiPath(task_id): ApiPath<String>,
) -> Result<Json<Value>, ApiError> {
    let (_, now) = now_pair();
    let content = content(&state)?;
    let started_at = unix_seconds(now.micros());

    let opened = open(&state, content, user_id, now, true).await?;
    serve_one(&state, content, opened, user_id, task_id, now, started_at).await
}

/// The body of one serve request over an open transaction.
///
/// Split from [`serve`] so the quiz reconciliation (F-grind-6) can commit its
/// corrected scratch state and reopen cleanly before the problem is drawn.
#[allow(clippy::too_many_arguments)]
async fn serve_one(
    state: &AppState,
    content: &Content,
    opened: Open,
    user_id: Uuid,
    task_id: String,
    now: Timestamp,
    started_at: f64,
) -> Result<Json<Value>, ApiError> {
    let graph = &content.curriculum;

    let Open {
        mut tx,
        mut scratch,
        plan,
        events,
        readiness,
    } = opened;
    if find(&plan, &task_id)?.integrated_assessment_of.is_some() {
        return Err(conflict(
            "integrated_task_required",
            "This assessment is one whole integrated scenario.",
        ));
    }
    // The mixed review block: a review of a block serves the block's live
    // problem, or the question the interleaving rule picks next. The payload
    // names the task it belongs to.
    let requested = task_id.clone();
    let task_id = super::mixed::serve_target(&plan, &scratch, &events, &task_id).unwrap_or(task_id);
    let task = find(&plan, &task_id)?;

    // F-grind-6: a QUIZ's position lives in the scratch state (`answered`),
    // while the attempts live in the session's event window. The two can
    // diverge — a scratch state rebuilt under a live session (a cleared
    // `web_states` row, a reopened session, a reused session id) resets
    // `answered` to zero while the window keeps the attempts. The serve then
    // re-installs question 1 forever and every answer dedups as
    // `already_recorded`, so the quiz can never finish. The window is the
    // durable record: raise the scratch cursor to it before anything reads
    // progress.
    if matches!(task.task_type, TaskType::Quiz | TaskType::Review) {
        let recorded = attempts_in_window(&events, &task_id);
        let (stale, done) = {
            let progress = progress_for(&mut scratch, task, graph);
            let stale = recorded > progress.answered;
            if stale {
                progress.answered = recorded;
                progress.served = progress.served.max(recorded);
                if progress.total > 0 && progress.answered >= progress.total {
                    progress.done = true;
                }
            }
            (stale, progress.done)
        };
        if stale {
            // A live served problem below the reconciled cursor is one the log
            // already holds; drop it so the draw below installs the first
            // un-answered question instead of handing the stale one back.
            scratch.served.remove(&task_id);
            write_state(&state.db, &mut tx, user_id, &scratch).await?;
            tx.commit().await.map_err(db_failed)?;
            if done {
                // Every question the log holds is answered: the quiz finished
                // under the attempts the window already carries.
                return Err(conflict(TASK_COMPLETE, "This task is already complete."));
            }
            let reopened = open(state, content, user_id, now, true).await?;
            return Box::pin(serve_one(
                state, content, reopened, user_id, task_id, now, started_at,
            ))
            .await;
        }
    }

    if progress_for(&mut scratch, task, graph).done {
        return Err(conflict(TASK_COMPLETE, "This task is already complete."));
    }

    // The WHOLE-quiz clock, stamped by the first serve of the quiz and read by
    // every later one (QUIZ-budget, V6). It stands before the branch below,
    // because a re-serve of a live question is exactly the reload that must
    // resume the running clock.
    let elapsed = quiz_elapsed(&mut scratch, &task_id, task.task_type, started_at);

    // A problem is already live for this task: a reload, or the problem the last
    // answer installed. Re-stamp the PER-PROBLEM clock and hand the SAME one
    // back (`_serve_live`, section 5.6).
    let mut payload = match scratch.served.get_mut(&task_id) {
        Some(live) => {
            live.timing_interrupted = true;
            live.started_at = started_at;
            let mut payload =
                serve_payload(live, task, graph, content.cfg.drill.target_secs, elapsed);
            stamp_hint_availability(&mut payload, &readiness, task, live);
            let live = live.clone();
            crate::proof_grading::lesson::stamp(state, &mut tx, task, &live, &mut payload).await?;
            payload
        }
        None => {
            let installed = install_next(
                state,
                content,
                &mut tx,
                user_id,
                task,
                &mut scratch,
                &readiness,
                now,
            )
            .await;
            match installed {
                Ok(payload) => payload,
                // D-F11: a probe that finds no unseen item serves nothing. It
                // stands first in the plan, so a refusal here would stop the
                // whole session; the probe closes instead and the learner goes
                // on to the next task.
                Err(error) if task.probe_delay_days.is_some() => {
                    let moved = task_id != requested;
                    let refusal =
                        set_probe_aside(state, tx, user_id, scratch, task, graph, error).await;
                    // The block moved the request onto this probe. The client
                    // did not ask for the probe, so a `409` for it would send
                    // the client to the wrong task. Pick again inside the block.
                    if moved && refusal.code == TASK_COMPLETE {
                        let reopened = open(state, content, user_id, now, true).await?;
                        return Box::pin(serve_one(
                            state, content, reopened, user_id, requested, now, started_at,
                        ))
                        .await;
                    }
                    return Err(refusal);
                }
                Err(error) => return Err(error),
            }
        }
    };
    super::mixed::stamp(&mut payload, &plan, &scratch, &task_id);
    // The hand-off happened, so the task is served. The event goes in once per
    // task and per session, and it is what fills the drill cadence (D-M5-8).
    let appended =
        record_first_serve(state, &mut tx, user_id, task, &plan.session, &events, now).await?;
    // An append moves the head of the log, so the fold cursor moves with it in
    // the SAME transaction (V1, V8). A cursor one line behind takes every later
    // request of this learner out of the "nothing new" branch of
    // `project_current` and into the incremental branch, which reads the WHOLE
    // log. A serve that appends nothing leaves the cursor where it stands, so
    // the common re-serve writes no `learner_models` row at all.
    if appended {
        let zone = zone_in(state, content, &mut tx, user_id).await?;
        let input = projection_input(content, &zone, now);
        store(state, project_and_save(&mut tx, user_id, &input, None)).await?;
    }
    write_state(&state.db, &mut tx, user_id, &scratch).await?;
    tx.commit().await.map_err(db_failed)?;
    Ok(Json(payload))
}

/// Mark a retention probe done in the scratch state after its draw failed.
///
/// The serve route and the answer route share this close. No event records a
/// probe that never reached the learner.
pub(crate) fn mark_probe_aside(
    scratch: &mut WebState,
    task: &Task,
    graph: &Curriculum,
    error: &ApiError,
) {
    tracing::info!(task = %task.task_id, code = %error.code, "retention probe set aside: no unseen item");
    progress_for(scratch, task, graph).done = true;
}

/// Close a retention probe whose draw found nothing to serve, and answer the
/// `409 task_complete` that sends the client to the next task (D-F11).
///
/// The close is a scratch row only: no event records a probe that never
/// reached the learner, so the report counts nothing for it. When the scratch
/// write fails, the draw's own refusal stands.
async fn set_probe_aside(
    state: &AppState,
    mut tx: Transaction<'_, Postgres>,
    user_id: Uuid,
    mut scratch: WebState,
    task: &Task,
    graph: &Curriculum,
    error: ApiError,
) -> ApiError {
    mark_probe_aside(&mut scratch, task, graph, &error);
    if write_state(&state.db, &mut tx, user_id, &scratch)
        .await
        .is_err()
        || tx.commit().await.is_err()
    {
        return error;
    }
    conflict(TASK_COMPLETE, "This task is already complete.")
}

/// The knowledge point a lesson at `current` serves next (notes 84 b and 101 b).
///
/// The search starts AT `current` and never retreats behind it: a lesson the pass
/// rule already advanced to kp2 must serve kp2, or the serve re-serves kp1, the
/// pass rule passes kp1 again every two answers, and the lesson cycles forever
/// without reaching its last point (the staging probe of 2026-09-24, topic
/// `characteristic-polynomial`: 4,000 correct kp1 answers, zero `lesson_result`).
/// A point that AUTHORS (it has exemplars, verdict-capable or all-`none`) wins;
/// a short practice pool (`PRACTICE_MINIMUM` unmet) is a practice-pool rule and
/// never stops the lesson serve. When nothing at or after `current` authors, the
/// first such point the readiness unblocks completes with its teach page.
fn choose_serving_kp<'a, A, U>(
    points: &'a [cadus_core::curriculum::KnowledgePoint],
    current: &str,
    authors: A,
    unblocked: U,
) -> Option<&'a cadus_core::curriculum::KnowledgePoint>
where
    A: Fn(&str) -> bool,
    U: Fn(&str) -> bool,
{
    let start = points
        .iter()
        .position(|point| point.id.as_str() == current)
        .unwrap_or(0);
    let forward = &points[start..];
    forward
        .iter()
        .find(|point| authors(point.id.as_str()))
        .or_else(|| forward.iter().find(|point| unblocked(point.id.as_str())))
}

/// Draw the next problem of `task`, install it in the D-S6 row, and give back
/// its client-safe payload.
///
/// It is the ONE place that installs a served problem. `serve` calls it when no
/// problem is live, and the grade path of unit U8 calls it after the attempt
/// commits, so the `next` of a grade reply and a later serve cannot disagree.
///
/// The caller owns the transaction: this writes into `scratch` and into the
/// pool, and it commits nothing.
#[expect(
    clippy::too_many_arguments,
    reason = "the draw reads the content, the task, the scratch, the readiness and the transaction"
)]
pub(crate) async fn install_next(
    state: &AppState,
    content: &Content,
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    task: &Task,
    scratch: &mut WebState,
    readiness: &ReadinessSet,
    handoff_at: Timestamp,
) -> Result<Value, ApiError> {
    let started_at = unix_seconds(handoff_at.micros());
    let graph = &content.curriculum;
    let task_id = task.task_id.clone();
    let progress = progress_for(scratch, task, graph).clone();
    let index = next_serve_index(task.task_type, &progress);
    // The grade path installs the next quiz question through here, so the clock
    // of a quiz whose first question arrives on this path is stamped too. The
    // stamp is written ONCE per task, so this call cannot restart a clock the
    // serve route already started (V6).
    let elapsed = quiz_elapsed(scratch, &task_id, task.task_type, started_at);

    let feedback = scratch.feedback_practice.get(&task_id).cloned();
    let mut target = match feedback.as_ref() {
        Some(pending) => Target::new(
            pending["record_topic"]
                .as_str()
                .or(pending["topic"].as_str())
                .unwrap_or_default()
                .to_owned(),
            pending["topic"].as_str().unwrap_or_default().to_owned(),
            pending["kp"].as_str().unwrap_or_default().to_owned(),
        ),
        None => target_of(task, index, &progress, graph)?,
    };
    // Note 84 (b): the plan's START point may lack practice while a LATER point of the
    // topic serves. The pool skips the points that serve nothing (one line each — they
    // complete with their teach page, never a 409 to the learner) and serves the first
    // point that can. The CHOICE persists: `current_kp` carries the serving point so the
    // KP sequence advances and the next serve continues where this one is (note 93 a —
    // the 91 finding: without the write the lesson served kp1 forever).
    // Note 101 b: the choice AUTHORS first — a point with verdict-capable exemplars or
    // an all-`none` list (self-check rows) preempts a zero-exemplar one, whose teach
    // page completes it and whose template pool (if any) never serves the lesson.
    // D-VBE3: a paper round names the item it serves, so no sibling point stands in.
    let paper_index = (task.task_type == TaskType::Quiz && feedback.is_none())
        .then(|| usize::try_from(index).ok())
        .flatten()
        .and_then(|position| task.mix.get(position))
        .and_then(|entry| cadus_core::selector::parse_paper_entry(entry))
        .map(|(_, _, item)| item);
    let current_authors = ReadinessGate::authors_practice(readiness, &target.serve, &target.kp);
    if paper_index.is_none()
        && (!ReadinessGate::lesson_blockers(readiness, &target.serve, &target.kp).is_empty()
            || !current_authors)
        && let Some(idx) = graph.idx_of(&target.serve)
    {
        let points: &[cadus_core::curriculum::KnowledgePoint] = graph.knowledge_points(idx);
        let authors =
            |point: &str| ReadinessGate::authors_practice(readiness, &target.serve, point);
        let unblocked = |point: &str| {
            ReadinessGate::lesson_blockers(readiness, &target.serve, point).is_empty()
        };
        let chosen = choose_serving_kp(points, &target.kp, authors, unblocked);
        if let Some(point) = chosen {
            if target.kp != point.id.as_str() {
                target.kp = point.id.as_str().to_owned();
                target.key = cadus_core::pool::kp_key(&target.serve, point.id.as_str());
                progress_for(scratch, task, graph).current_kp = Some(target.kp.clone());
            }
        } else {
            for point in points {
                tracing::info!(
                    kp = %point.id,
                    "serve: the point serves no practice; it completes with its teach page (note 84 b)"
                );
            }
        }
    }
    // D-PR1: a proof-gated point whose written proof is due serves it — the
    // open chain's own problem, or the point's proof exemplar — and draws
    // nothing from the pool.
    if task.task_type == TaskType::Lesson && feedback.is_none() {
        let due = crate::proof_grading::lesson::due_item(
            state,
            tx,
            graph,
            &target.serve,
            &target.kp,
            &task.task_id,
        )
        .await?;
        if let Some(item) = due {
            let request = ProofServe {
                task,
                target: &target,
                item,
                index,
                started_at,
                handoff_at,
                elapsed,
            };
            return install_proof(state, content, tx, user_id, scratch, readiness, request).await;
        }
    }
    // Audit finding (j), the server half. A lesson practices a knowledge point
    //
    // The plan gate of D-F5 stops an unteachable lesson at the START knowledge
    // point. A lesson whose LATER point has no page cannot be stopped there:
    // the learner already began the task and has the earlier point open. Serve
    // therefore degrades to practice-only for that point (the teach route still
    // reports `no_instruction`, and the SPA falls through to practice) so the
    // task can reach `done` instead of dead-ending on `no_instruction` (ISSUE-5).
    //
    let windows = (scratch.ring(&target.serve), scratch.memory(&task_id));
    let policy = FreshPolicy {
        feedback: feedback.as_ref(),
        probe_seen: task
            .probe_delay_days
            .map(|_| task.recent_problem_hashes.as_slice()),
        prefer_new_in_task: task.task_type == TaskType::Review && task.n_problems.unwrap_or(0) >= 2,
    };
    let drawn_for = target.kp.clone();
    let (row, previously_claimed) = match paper_index {
        Some(item) => (
            super::draw::paper_row(graph, &target, item)
                .ok_or_else(|| no_problem(&target.serve))?,
            false,
        ),
        None => {
            super::fallback::draw_servable(
                state,
                tx,
                user_id,
                content,
                &mut target,
                windows,
                policy,
            )
            .await?
        }
    };
    if target.kp != drawn_for && task.task_type == TaskType::Lesson && feedback.is_none() {
        // The fallback moved to a sibling point; the lesson stands there from now on.
        progress_for(scratch, task, graph).current_kp = Some(target.kp.clone());
    }
    let solution_sketch = solution_of(state, tx, content, &target, &row).await?;
    let expected = answer_of(graph, &target, &row);
    let (problem_id, handoff) = record_handoff(
        tx,
        HandoffRequest {
            state,
            content,
            user_id,
            task_id: &task_id,
            target: &target,
            scratch,
            row: &row,
            expected: &expected,
            previously_claimed,
            at: handoff_at,
        },
    )
    .await?;

    let served = ServedProblem {
        timing_interrupted: false,
        problem_id,
        task_id: task_id.clone(),
        topic: Some(target.record.clone()),
        serve_topic: Some(target.serve.clone()),
        kp: Some(target.kp.clone()),
        answer_kind: answer_kind_of(graph, &target.serve),
        text: row.problem.text.clone(),
        expected,
        solution_sketch,
        started_at,
        hints_given: Vec::new(),
        index,
        rework: feedback.clone(),
        handoff: Some(handoff),
    };
    let mut payload = serve_payload(&served, task, graph, content.cfg.drill.target_secs, elapsed);
    stamp_hint_availability(&mut payload, readiness, task, &served);
    crate::proof_grading::lesson::stamp(state, tx, task, &served, &mut payload).await?;
    scratch.record_served(&target.serve, &task_id, &row.instance_hash);
    scratch.served.insert(task_id, served);
    let row = progress_for(scratch, task, graph);
    if feedback.is_none() || task.task_type == TaskType::Lesson {
        row.served = row.served.saturating_add(1);
    }
    Ok(payload)
}

/// The written proof one lesson serve installs (D-PR1).
struct ProofServe<'a> {
    task: &'a Task,
    target: &'a Target,
    item: crate::proof_grading::lesson::DueItem,
    index: i64,
    started_at: f64,
    handoff_at: Timestamp,
    elapsed: Option<i64>,
}

/// Install the written proof a lesson owes, with the hand-off record every
/// served problem gets, and give back its client-safe payload. The payload
/// carries the chain state and never the solution.
async fn install_proof(
    state: &AppState,
    content: &Content,
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    scratch: &mut WebState,
    readiness: &ReadinessSet,
    request: ProofServe<'_>,
) -> Result<Value, ApiError> {
    let ProofServe {
        task,
        target,
        item,
        index,
        started_at,
        handoff_at,
        elapsed,
    } = request;
    let graph = &content.curriculum;
    let row = PoolRow {
        id: Uuid::nil(),
        source: Source::Exemplar,
        content_digest: None,
        generation_context: None,
        problem: cadus_core::pool::PoolProblem {
            v: cadus_core::pool::POOL_ROW_VERSION,
            text: item.text.clone(),
            bindings: BTreeMap::new(),
            seed: 0,
        },
        expected_answer: cadus_core::pool::PoolAnswer {
            v: cadus_core::pool::POOL_ROW_VERSION,
            answer_contract: Some(if item.written {
                cadus_core::answer::AnswerContract::Written
            } else {
                cadus_core::answer::AnswerContract::None
            }),
            answer: item.answer.clone(),
        },
        instance_hash: problem_text_hash(&item.text),
    };
    let (problem_id, handoff) = record_handoff(
        tx,
        HandoffRequest {
            state,
            content,
            user_id,
            task_id: &task.task_id,
            target,
            scratch,
            row: &row,
            expected: &row.expected_answer,
            previously_claimed: false,
            at: handoff_at,
        },
    )
    .await?;
    let served = ServedProblem {
        timing_interrupted: false,
        problem_id,
        task_id: task.task_id.clone(),
        topic: Some(target.record.clone()),
        serve_topic: Some(target.serve.clone()),
        kp: Some(target.kp.clone()),
        answer_kind: answer_kind_of(graph, &target.serve),
        text: item.text,
        expected: row.expected_answer.clone(),
        solution_sketch: item.solution,
        started_at,
        hints_given: Vec::new(),
        index,
        rework: None,
        handoff: Some(handoff),
    };
    let mut payload = serve_payload(&served, task, graph, content.cfg.drill.target_secs, elapsed);
    stamp_hint_availability(&mut payload, readiness, task, &served);
    crate::proof_grading::lesson::stamp(state, tx, task, &served, &mut payload).await?;
    scratch.record_served(&target.serve, &task.task_id, &row.instance_hash);
    scratch.served.insert(task.task_id.clone(), served);
    let progress = progress_for(scratch, task, graph);
    progress.served = progress.served.saturating_add(1);
    Ok(payload)
}

/// An explicit block preserves the saved answer and the outstanding practice.
fn fresh_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "fresh_practice_unavailable",
        "No fresh problem is available for this skill. Your answer is saved.",
    )
}

/// Extra exclusions applied while drawing one fresh problem.
#[derive(Clone, Copy)]
pub(super) struct FreshPolicy<'a> {
    pub(super) feedback: Option<&'a Value>,
    pub(super) probe_seen: Option<&'a [String]>,
    /// A review of two or more questions prefers a problem outside the task
    /// memory. A repeat still serves when no other problem is left (D-RV1).
    pub(super) prefer_new_in_task: bool,
}

/// Draw within a bounded freshness window, preserving an explicit block when exhausted.
pub(super) async fn draw_fresh(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    content: &Content,
    target: &Target,
    windows: (cadus_core::pool::Ring, cadus_core::pool::TaskMemory),
    policy: FreshPolicy<'_>,
) -> Result<(PoolRow, bool), ApiError> {
    let graph = &content.curriculum;
    let (mut ring, memory) = windows;
    let mut selected = None;
    let mut fallback_row = None;
    for _ in 0..8 {
        let avoid = Avoid::new(&ring, &memory);
        let drawn = draw(state, tx, user_id, content, target, &avoid).await;
        let (row, previously_claimed) = match drawn {
            Ok(drawn) => drawn,
            // A repeat is a smaller failure than no problem (D-RV1).
            Err(_) if fallback_row.is_some() => break,
            Err(error) => {
                return Err(
                    if policy.feedback.is_some() && error.code == POOL_UNAVAILABLE {
                        fresh_unavailable()
                    } else {
                        error
                    },
                );
            }
        };
        let digest = cadus_core::learner::problem_text_hash(&row.problem.text);
        let repeated_probe = match policy.probe_seen {
            Some(recent) => {
                repeats_probe(
                    tx,
                    ProbeCandidate {
                        state,
                        user_id,
                        graph,
                        target,
                        row: &row,
                        previously_claimed,
                        recent,
                        digest: &digest,
                    },
                )
                .await?
            }
            None => false,
        };
        // A question the learner set aside, or the owner retired, never serves (D-RP2).
        let set_aside = crate::problem_reports::is_set_aside(tx, user_id, &digest).await?;
        if !repeated_probe && !set_aside && !repeats_feedback(policy.feedback, &digest) {
            if policy.prefer_new_in_task
                && (memory.contains(&row.instance_hash) || memory.contains(&digest))
            {
                ring.push(&row.instance_hash);
                fallback_row.get_or_insert((row, previously_claimed));
                continue;
            }
            selected = Some((row, previously_claimed));
            break;
        }
        ring.push(&row.instance_hash);
    }
    selected.or(fallback_row).ok_or_else(|| {
        if policy.feedback.is_some() {
            fresh_unavailable()
        } else {
            no_problem(&target.serve)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The topic-23 stall (probe 2, 2026-09-24): kp1 authors and is unblocked;
    /// kp2 and kp3 author (3 and 2 decidable exemplars) but each holds one out,
    /// so their practice pools sit below `PRACTICE_MINIMUM` and their readiness
    /// carries the `Practicable` blocker. A lesson the pass rule advanced to kp2
    /// must serve kp2 — the old pick retreated to kp1 and the lesson cycled on
    /// kp1 forever (4,000 correct answers, zero `lesson_result`).
    #[test]
    fn the_serving_choice_never_retreats_behind_the_lessons_point() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../curriculum");
        let (graph, _findings) =
            cadus_core::curriculum::load_curriculum(&root).expect("the tree loads");
        let points = graph.knowledge_points(
            graph
                .idx_of("characteristic-polynomial")
                .expect("the topic loads"),
        );
        assert_eq!(
            points.len(),
            3,
            "the topic-23 shape: three knowledge points"
        );
        let authors = |kp: &str| !kp.is_empty(); // every point of this topic authors
        let unblocked = |kp: &str| kp == "kp1"; // kp2, kp3 carry the Practicable blocker
        let chosen = choose_serving_kp(points, "kp2", authors, unblocked)
            .expect("a lesson at kp2 with authoring points serves one");
        assert_eq!(
            chosen.id.as_str(),
            "kp2",
            "the serve stays at the advanced point"
        );
        let start =
            choose_serving_kp(points, "kp1", authors, unblocked).expect("the start point authors");
        assert_eq!(start.id.as_str(), "kp1", "the start pick is unchanged");
    }

    /// A lesson whose current point authors nothing falls FORWARD to the next
    /// authoring point; behind it nothing is ever read again.
    #[test]
    fn a_point_that_authors_nothing_hands_the_serve_to_a_later_point() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../curriculum");
        let (graph, _findings) =
            cadus_core::curriculum::load_curriculum(&root).expect("the tree loads");
        let points = graph.knowledge_points(
            graph
                .idx_of("characteristic-polynomial")
                .expect("the topic loads"),
        );
        let authors = |kp: &str| kp == "kp1"; // kp2 is zero-exemplar, kp3 has none here either
        let unblocked = |kp: &str| kp == "kp2"; // its teach page completes it
        let chosen = choose_serving_kp(points, "kp2", authors, unblocked)
            .expect("the teach-page pick exists");
        assert_eq!(
            chosen.id.as_str(),
            "kp2",
            "the fallback never retreats to kp1"
        );
        let none = choose_serving_kp(points, "kp2", authors, |_kp| false);
        assert!(none.is_none(), "nothing authors and nothing unblocks");
    }

    #[test]
    fn fresh_practice_is_first_only_without_prior_exposure() {
        assert_eq!(
            exposure_of(Some(FiniteCaseRole::PracticeFresh), false, false),
            Exposure::First
        );
        assert_eq!(
            exposure_of(Some(FiniteCaseRole::PracticeFresh), true, false),
            Exposure::Repeat
        );
        assert_eq!(
            exposure_of(Some(FiniteCaseRole::PracticeFresh), false, true),
            Exposure::Repeat
        );
    }

    #[test]
    fn taught_rehearsal_and_prior_ordinary_items_are_repeats() {
        assert_eq!(
            exposure_of(Some(FiniteCaseRole::TaughtRehearsal), false, false),
            Exposure::Repeat
        );
        assert_eq!(exposure_of(None, true, false), Exposure::Repeat);
        assert_eq!(exposure_of(None, false, true), Exposure::Repeat);
        assert_eq!(exposure_of(None, false, false), Exposure::First);
    }
}
