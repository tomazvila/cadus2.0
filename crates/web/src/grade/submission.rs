//! The request body and its caps (spec section 5.7), the answer kind of a
//! served problem, and the `attempt` event one submission builds.

use super::*;

/// What the client sends. Every field is read defensively: the handler must not
/// panic on ANY body (the no-panic rule).
pub(super) struct Submission {
    /// The id of the problem the learner answers.
    pub(super) problem_id: String,
    /// The answer text. An absent field is a blank answer.
    pub(super) answer: String,
    /// The learner's written work.
    pub(super) work: Option<String>,
    /// Whether the client flags the attempt reference-assisted (H3).
    pub(super) assisted: bool,
    /// Whether the learner chose "I don't know. Show the solution." (D-L5).
    pub(super) gave_up: bool,
}

/// Read the body, or the `422`/`413` that refuses it.
pub(super) fn submission(body: Option<&Value>) -> Result<Submission, ApiError> {
    let field = |name: &str| body.and_then(|value| value.get(name));
    let problem_id = field("problem_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if problem_id.is_empty() {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            INVALID_REQUEST,
            "answer requires a problem_id.",
        ));
    }
    let answer = text_field(field("answer"), "answer")?.unwrap_or_default();
    let work = text_field(field("work"), "work")?;
    // The caps bound the checker's CPU on hostile input (spec section 5.7). The
    // count is in CHARACTERS, so a multi-byte answer is not refused for its
    // encoding.
    if answer.chars().count() > MAX_ANSWER_CHARS
        || work
            .as_ref()
            .is_some_and(|text| text.chars().count() > MAX_WORK_CHARS)
    {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            ANSWER_TOO_LARGE,
            "Your answer is too long. Shorten it, then send it again.",
        ));
    }
    Ok(Submission {
        problem_id,
        answer,
        work,
        assisted: field("assisted").and_then(Value::as_bool).unwrap_or(false),
        gave_up: field("gave_up").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// One optional text field of the body, or the `422` that refuses a non-string.
fn text_field(value: Option<&Value>, name: &str) -> Result<Option<String>, ApiError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            INVALID_REQUEST,
            format!("{name} must be a string."),
        )),
    }
}

/// `500 state_unavailable`: the stored D-S6 row names something the arena does
/// not hold, so the request cannot be graded honestly.
pub(super) fn broken_state(reason: &str) -> ApiError {
    tracing::error!(reason = %reason, "answer: the served problem is not gradable");
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        STATE_UNAVAILABLE,
        "The stored session state is not usable for this answer.",
    )
}

/// The answer kind of a served problem, in the checker's spelling.
pub(super) fn answer_kind(served: &ServedProblem) -> Option<AnswerKind> {
    match served.answer_kind.as_deref() {
        Some("numeric") => Some(AnswerKind::Numeric),
        Some("expression") => Some(AnswerKind::Expression),
        Some("multi-step") => Some(AnswerKind::MultiStep),
        Some("proof") => Some(AnswerKind::Proof),
        _ => None,
    }
}

/// The event spelling of an answer kind.
const fn event_kind(kind: AnswerKind) -> cadus_core::event::AnswerKind {
    match kind {
        AnswerKind::Numeric => cadus_core::event::AnswerKind::Numeric,
        AnswerKind::Expression => cadus_core::event::AnswerKind::Expression,
        AnswerKind::MultiStep => cadus_core::event::AnswerKind::MultiStep,
        AnswerKind::Proof => cadus_core::event::AnswerKind::Proof,
    }
}

/// The 1-based position of THIS attempt inside its task, read from the log.
///
/// It counts the `attempt` events the task already holds and adds one. An id of
/// the task is `{task_id}-{n}`, so the count takes the ids that carry the
/// `{task_id}-` prefix AND a digit after it. A topic id may hold a hyphen, so
/// one task id can be the prefix of another; the digit keeps the attempts of
/// task `{task}-{other}` out of the count of task `{task}`. The H3 re-solve id
/// `{task_id}-{n}-rework` passes both tests, so a re-solve counts as the one
/// attempt it records.
///
/// `events` is the OPEN SESSION's window, and a task id carries its session id,
/// so every attempt of the task is inside it (F15).
///
/// The caller holds the tenant's advisory lock and reads the log inside the same
/// transaction as the INSERT, so no second request of this tenant computes the
/// same number.
pub(super) fn attempt_index(events: &[EventRow], task_id: &str) -> i64 {
    let prefix = format!("{task_id}-");
    let recorded = events
        .iter()
        .filter(|row| match &row.event {
            Event::Attempt(attempt) => attempt
                .attempt_id
                .strip_prefix(&prefix)
                .is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_digit())),
            _ => false,
        })
        .count();
    i64::try_from(recorded)
        .unwrap_or(i64::MAX)
        .saturating_add(1)
}

/// The attempt the log already holds under `attempt_id`.
///
/// Step 6 appends nothing when that row stands, so this is the "state read" the
/// [`STATUS_ALREADY_RECORDED`] reply answers with.
pub(super) fn stored_attempt<'a>(events: &'a [EventRow], attempt_id: &str) -> Option<&'a Attempt> {
    events.iter().find_map(|row| match &row.event {
        Event::Attempt(attempt) if attempt.attempt_id == attempt_id => Some(attempt),
        _ => None,
    })
}

/// The verdict one submission got, with the clock beside it.
pub(super) struct Graded<'a> {
    /// The policy reading of the server clock.
    pub(super) timing: cadus_core::timing::SpeedReading,
    /// The deterministic verdict.
    pub(super) grade: &'a Grade,
    /// The verdict's tags and the timing tags, in that order.
    pub(super) error_tags: &'a [String],
    /// The server-measured solve time.
    pub(super) secs: i64,
    /// The answer grammar the checker read.
    pub(super) kind: AnswerKind,
    /// Whether the attempt is reference-assisted (H3).
    pub(super) assisted: bool,
}

/// Build the `attempt` event of one submission (`_graded_answer`), and the
/// JSON form the H3 stash keeps of it.
///
/// The stash is built here, beside the event, so one function owns the two
/// spellings of one attempt and the route never serializes on its own.
pub(super) fn build_attempt(
    task: &Task,
    served: &ServedProblem,
    submitted: &Submission,
    graded: &Graded<'_>,
    session: Option<&str>,
    now: Timestamp,
    index: i64,
) -> Result<(Attempt, Value), ApiError> {
    if let Some(stash) = &served.rework
        && stash.get("digest").and_then(Value::as_str).is_none()
        && serde_json::from_value::<Attempt>(stash.clone()).is_err()
    {
        return Err(broken_state("the feedback state is invalid"));
    }
    let Some(topic) = served.topic.as_deref().and_then(|id| Slug::new(id).ok()) else {
        return Err(broken_state("the served problem names no topic"));
    };
    let secs = Secs::new(graded.secs).map_err(|err| broken_state(&format!("secs: {err}")))?;
    let attempt = Attempt {
        ts: now,
        session: session.map(str::to_string),
        v: SchemaVersion::current(),
        attempt_id: format!("{}-{index}", task.task_id),
        task_id: task.task_id.clone(),
        topic,
        kp: served.kp.as_deref().and_then(|id| Slug::new(id).ok()),
        task_type: task.task_type,
        problem: AttemptProblem {
            answer_contract: served.expected.answer_contract.clone().map(Box::new),
            text: served.text.clone(),
            expected: served.expected.answer.clone(),
        },
        given_answer: submitted.answer.clone(),
        work: submitted.work.clone().filter(|text| !text.is_empty()),
        answer_kind: Some(event_kind(graded.kind)),
        correct: graded.grade.correct,
        outcome: graded.grade.outcome.clone(),
        item_digest: Some(served.handoff.as_ref().map_or_else(
            || problem_text_hash(&served.text),
            |handoff| handoff.item_digest.clone(),
        )),
        item_source: served.handoff.as_ref().map(|handoff| handoff.item_source),
        exposure: served.handoff.as_ref().map(|handoff| handoff.exposure),
        timing_reliable: Some(graded.timing.ratio.is_some()),
        timing: Some(graded.timing),
        skills: served
            .kp
            .iter()
            .map(|kp| format!("{}/{kp}", served.serving_topic().unwrap_or_default()))
            .collect(),
        feedback_practice: served
            .rework
            .as_ref()
            .and_then(|value| value.get("digest"))
            .and_then(Value::as_str)
            .is_some(),
        independent_after_feedback: !graded.assisted
            && served
                .rework
                .as_ref()
                .and_then(|value| value.get("digest"))
                .and_then(Value::as_str)
                .is_some_and(|digest| digest != problem_text_hash(&served.text)),
        secs,
        error_tags: graded.error_tags.to_vec(),
        work_quality: graded.grade.work_quality,
        grader_note: Some(GRADER_NOTE.to_string()),
        assisted: graded.assisted,
    };
    let stash = serde_json::to_value(&attempt)
        .map_err(|err| broken_state(&format!("the attempt does not serialize: {err}")))?;
    Ok((attempt, stash))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// A served problem of `kind`, read from its D-S6 document.
    fn served(kind: Option<&str>) -> ServedProblem {
        serde_json::from_value(json!({
            "problem_id": "p1",
            "task_id": "s-lesson-addition",
            "topic": "addition",
            "kp": "kp1",
            "answer_kind": kind,
            "text": "Compute 8 + 5.5.",
            "expected": {"v": 1, "answer": "13.5"},
            "started_at": 0.0,
        }))
        .unwrap()
    }

    /// The lesson task the served problem belongs to.
    ///
    /// `Task::default()` writes the other twelve fields. The default of
    /// `task_type` is `TaskType::Lesson`, and the line below states it, because
    /// the kind of the task is what this fixture is about.
    fn lesson() -> Task {
        Task {
            task_id: "s-lesson-addition".to_string(),
            task_type: TaskType::Lesson,
            topic: Some("addition".to_string()),
            ..Task::default()
        }
    }

    /// One wrong numeric submission, `secs` seconds after the hand-off.
    fn miss() -> Submission {
        Submission {
            problem_id: "p1".to_string(),
            answer: "14".to_string(),
            work: Some(String::new()),
            assisted: false,
            gave_up: false,
        }
    }

    /// The four spellings the D-S6 row uses, and the absent one.
    #[test]
    fn the_answer_kind_reads_the_checker_spelling() {
        assert_eq!(
            answer_kind(&served(Some("numeric"))),
            Some(AnswerKind::Numeric)
        );
        assert_eq!(
            answer_kind(&served(Some("expression"))),
            Some(AnswerKind::Expression)
        );
        assert_eq!(
            answer_kind(&served(Some("multi-step"))),
            Some(AnswerKind::MultiStep)
        );
        assert_eq!(answer_kind(&served(Some("proof"))), Some(AnswerKind::Proof));
        assert_eq!(answer_kind(&served(Some("essay"))), None);
        assert_eq!(answer_kind(&served(None)), None);
    }

    /// The event spelling is the same word for every kind.
    #[test]
    fn the_event_kind_keeps_the_word() {
        use cadus_core::event::AnswerKind as Wire;
        assert_eq!(event_kind(AnswerKind::Numeric), Wire::Numeric);
        assert_eq!(event_kind(AnswerKind::Expression), Wire::Expression);
        assert_eq!(event_kind(AnswerKind::MultiStep), Wire::MultiStep);
        assert_eq!(event_kind(AnswerKind::Proof), Wire::Proof);
    }

    /// The error code `build_attempt` refuses `live` with, for a miss graded
    /// as `graded` at the instant `now`.
    fn refusal(live: &ServedProblem, graded: &Graded<'_>, now: Timestamp) -> Option<&'static str> {
        build_attempt(&lesson(), live, &miss(), graded, Some("s"), now, 1)
            .err()
            .map(|err| err.code)
    }

    #[test]
    fn the_attempt_copies_the_server_owned_handoff_classification() {
        let mut live = served(Some("numeric"));
        live.handoff = Some(crate::state::ProblemHandoff {
            item_digest: "semantic-render-digest".to_owned(),
            item_source: cadus_core::event::ItemSource::Template,
            source_content_digest: Some("reviewed-template".to_owned()),
            source_curriculum_digest: Some("curriculum-v1".to_owned()),
            source_review_engine_digest: Some("engine-v1".to_owned()),
            finite_case_id: Some("case-a".to_owned()),
            finite_case_role: Some(cadus_core::curriculum::FiniteCaseRole::PracticeFresh),
            exposure: cadus_core::event::Exposure::Repeat,
        });
        let grade = Grade {
            correct: false,
            outcome: AttemptOutcome::Incorrect,
            work_quality: WorkQuality::NearlyPassable,
            error_tags: Vec::new(),
        };
        let graded = Graded {
            timing: cadus_core::timing::read(&cadus_core::timing::TimingFacts::new(0, 0, false)),
            grade: &grade,
            error_tags: &[],
            secs: 20,
            kind: AnswerKind::Numeric,
            assisted: false,
        };
        let (attempt, stash) = build_attempt(
            &lesson(),
            &live,
            &miss(),
            &graded,
            Some("s"),
            Timestamp::from_micros(0),
            1,
        )
        .unwrap();
        assert_eq!(
            attempt.item_digest.as_deref(),
            Some("semantic-render-digest")
        );
        assert_eq!(
            attempt.item_source,
            Some(cadus_core::event::ItemSource::Template)
        );
        assert_eq!(attempt.exposure, Some(cadus_core::event::Exposure::Repeat));
        assert_eq!(stash["item_digest"], "semantic-render-digest");
        assert_eq!(stash["item_source"], "template");
        assert_eq!(stash["exposure"], "repeat");
    }

    /// A negative solve time is not an event field, a problem with no topic
    /// names no attempt topic, and an instant outside the wire range does not
    /// serialize: each one is `state_unavailable`, never a panic.
    #[test]
    fn an_attempt_the_event_grammar_refuses_is_state_unavailable() {
        let grade = Grade {
            correct: false,
            outcome: AttemptOutcome::of_correct(false),
            work_quality: WorkQuality::NearlyPassable,
            error_tags: Vec::new(),
        };
        let mut graded = Graded {
            timing: cadus_core::timing::read(&cadus_core::timing::TimingFacts::new(0, 0, false)),
            grade: &grade,
            error_tags: &[],
            secs: -1,
            kind: AnswerKind::Numeric,
            assisted: false,
        };
        let live = served(Some("numeric"));
        let start = Timestamp::from_micros(0);
        assert_eq!(refusal(&live, &graded, start), Some(STATE_UNAVAILABLE));

        graded.secs = 20;
        let mut orphan = served(Some("numeric"));
        orphan.topic = None;
        assert_eq!(refusal(&orphan, &graded, start), Some(STATE_UNAVAILABLE));

        let never = Timestamp::from_micros(i64::MAX);
        assert_eq!(refusal(&live, &graded, never), Some(STATE_UNAVAILABLE));

        let (attempt, stash) = build_attempt(
            &lesson(),
            &served(Some("numeric")),
            &miss(),
            &graded,
            None,
            Timestamp::from_micros(0),
            3,
        )
        .unwrap();
        assert_eq!(attempt.attempt_id, "s-lesson-addition-3");
        assert_eq!(attempt.session, None);
        // An empty work field is no work at all.
        assert_eq!(attempt.work, None);
        assert_eq!(stash["attempt_id"], "s-lesson-addition-3");
    }
}
