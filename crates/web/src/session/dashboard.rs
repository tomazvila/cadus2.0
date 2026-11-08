//! The four pure reads of unit U6: `GET /api/status`, `GET /api/graph`,
//! `GET /api/modules` and `GET /api/export`. No route here appends an event
//! or writes a row.

use std::collections::{BTreeMap, BTreeSet};

use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use cadus_core::config::Config;
use cadus_core::curriculum::{Curriculum, TopicIdx};
use cadus_core::event::{QuizResult, Timestamp, TopicStatus};
use cadus_core::learner::{LearnerModel, TopicState};
use cadus_core::selector::{
    FrontierReport, FrontierWait, SessionPlan, StudyCalendar, confirmations, course_scope,
    due_reviews, exam_sets, form_key, frontier_report, is_known, nearly_due, newest_paper_results,
    paper_exam_points, part_of, quiz_is_due, schedule_drills,
};
use cadus_core::xp::{CourseCounts, course_counts};
use cadus_store::state::{EventRow, latest_graded_topic, load_raw_events, load_session_plan};
use serde_json::{Map, Value, json};
use sqlx::types::chrono::{DateTime, Utc};

use super::EXPORT_MEDIA_TYPE;
use super::plan::compose_plan;
use super::store::{Ready, Reply, begin, json_of, reply_read, store, unknown_course};
use crate::AppState;
use crate::error::ApiError;
use crate::state::Tenant;

/// The `{id, name}` view of a course. `None` means the learner enrolled in none.
fn course_view(graph: &Curriculum, course: Option<&str>) -> Value {
    match course.and_then(|id| graph.course(id)) {
        Some(found) => json!({"id": found.id.as_str(), "name": found.name}),
        None => json!({"id": course, "name": Value::Null}),
    }
}

/// The ordered course journey with the enrolled one flagged (`api.py:784-787`).
///
/// A course with `exam_weights` lists its exam sets. Each set carries its part,
/// its form key and the points of its newest finished paper (D-VBE4).
fn journey(graph: &Curriculum, course: Option<&str>, papers: &[QuizResult]) -> Value {
    let newest = newest_paper_results(papers);
    let mut courses: Vec<_> = graph.courses().iter().collect();
    courses.sort_by_key(|item| item.order);
    Value::Array(
        courses
            .into_iter()
            .map(|item| {
                let mut view = json!({
                    "id": item.id.as_str(),
                    "name": item.name,
                    "current": Some(item.id.as_str()) == course,
                });
                // A course with `exam_weights` lists its exam sets (D-VBE3).
                if item.exam_weights.is_some() {
                    view["exam_sets"] = exam_sets(graph, item.id.as_str())
                        .into_iter()
                        .map(|id| {
                            let name = graph
                                .idx_of(&id)
                                .and_then(|idx| graph.topic(idx))
                                .map(|topic| topic.name.clone());
                            let part = part_of(graph, &id);
                            let points = newest
                                .get(&id)
                                .and_then(|result| paper_exam_points(graph, &id, result));
                            json!({"id": id, "name": name, "part": part.number(),
                                "form": form_key(&id), "max_points": part.max_points(),
                                "target_points": part.target_points(), "points": points})
                        })
                        .collect();
                }
                view
            })
            .collect(),
    )
}

/// The dashboard counts: the open frontier report, the due reviews, and the
/// nearly-due reviews (`due_counts`, `service.py:1382-1418`).
///
/// The frontier report counts the lessons the plan serves now. A lesson in the
/// retry wait is not one of them, so the dashboard and the plan agree.
pub(super) fn due_counts(
    model: &LearnerModel,
    graph: &Curriculum,
    cfg: &Config,
    t_us: i64,
    course: Option<&str>,
    lesson_failed_at: &BTreeMap<String, i64>,
) -> (FrontierReport, usize, usize) {
    let states = &model.topics;
    let report = frontier_report(states, graph, cfg, t_us, course, Some(lesson_failed_at));
    let no_test_prep: BTreeSet<String> = BTreeSet::new();
    let due = due_reviews(states, graph, cfg, t_us, &no_test_prep);
    let due_set: BTreeSet<&str> = due.iter().map(String::as_str).collect();
    let nearly = nearly_due(states, graph, cfg, t_us)
        .into_iter()
        .filter(|id| !due_set.contains(id.as_str()))
        .count();
    (report, due.len(), nearly)
}

/// The `frontier_wait` of the status and the plan: the lesson that opens first
/// and when, or null when a lesson is open now or the course has none left.
pub(super) fn frontier_wait_json(graph: &Curriculum, wait: Option<&FrontierWait>) -> Value {
    wait.map_or(Value::Null, |wait| {
        let name = graph
            .idx_of(&wait.topic)
            .and_then(|idx| graph.topic(idx))
            .map(|topic| topic.name.as_str());
        json!({
            "topic": {"id": wait.topic, "name": name},
            "until": DateTime::<Utc>::from_timestamp_micros(wait.until_us).map(|at| at.to_rfc3339()),
        })
    })
}

/// The three honest mastery numbers of the dashboard (D-F6).
///
/// `practiced` counts the topics the learner passed, `inferred` counts the
/// placed and floor topics that carry no direct answer, and `to_confirm` lists
/// the inferred topics the next session confirms. A learner with no enrolled
/// course gets zeros and an empty list.
fn mastery_view(
    model: &LearnerModel,
    graph: &Curriculum,
    cfg: &Config,
    t_us: i64,
    course: Option<&str>,
) -> Value {
    let counts = course.map_or_else(CourseCounts::default, |id| {
        course_counts(&model.topics, graph, id)
    });
    let busy: BTreeSet<String> = BTreeSet::new();
    let to_confirm = confirmations(&model.topics, graph, cfg, t_us, course, &busy);
    json!({
        "practiced": counts.practiced,
        "inferred": counts.inferred,
        "total": counts.total,
        "to_confirm": to_confirm,
    })
}

/// The `last_topic` and `last_active_at` values of the dashboard.
///
/// A topic the curriculum no longer holds gives a null name, and an instant outside the
/// range `chrono` writes gives a null instant.
fn last_studied(graph: &Curriculum, last: Option<(String, i64)>) -> (Value, Value) {
    let Some((topic, at_us)) = last else {
        return (Value::Null, Value::Null);
    };
    let name = graph
        .idx_of(&topic)
        .and_then(|idx| graph.topic(idx))
        .map(|found| found.name.as_str());
    let at = Timestamp::from_micros(at_us)
        .to_wire_string()
        .map_or(Value::Null, Value::String);
    (json!({"id": topic, "name": name}), at)
}

/// The summed time budget and the first topic of a plan, for the dashboard.
fn plan_preview(graph: &Curriculum, plan: &SessionPlan) -> Value {
    let budgets: Vec<i64> = plan
        .tasks
        .iter()
        .filter_map(|task| task.time_budget_secs)
        .collect();
    let total: Option<i64> = if budgets.is_empty() {
        None
    } else {
        Some(budgets.iter().sum())
    };
    let first_topic = plan
        .tasks
        .first()
        .and_then(|task| task.topic.as_deref())
        .and_then(|id| {
            graph
                .idx_of(id)
                .and_then(|idx| graph.topic(idx))
                .map(|found| json!({"id": id, "name": found.name}))
        });
    json!({"budget_secs": total, "first_topic": first_topic})
}

/// Whether one topic state counts as placed on the dashboard.
fn is_placed(topic: &TopicState) -> bool {
    matches!(topic.status, TopicStatus::Placed | TopicStatus::Learning)
}

/// The ungraded-attempt count of each topic that has one (D-F2).
///
/// A topic with no ungraded attempt is absent, so the map holds only what the
/// learner and the operator need to see.
fn ungraded_attempts(model: &LearnerModel) -> Map<String, Value> {
    model
        .topics
        .iter()
        .filter(|(_, state)| state.ungraded_attempts > 0)
        .map(|(tid, state)| (tid.clone(), json!(state.ungraded_attempts)))
        .collect()
}

// --------------------------------------------------------------------------- //
// GET /api/status
// --------------------------------------------------------------------------- //

/// The dashboard payload (`api.py:749-800`).
///
/// It reads and writes nothing, with one exception: a session left open on an
/// earlier day rolls over first (see [`super::rollover`]), so the dashboard never
/// reports yesterday's session as open.
pub async fn status(req: Ready) -> Reply {
    let (tx, projection) = req.begin_projection().await?;
    let (mut tx, projection) = super::rollover::settle_for_status(&req, tx, projection).await?;
    let model = projection.model;
    let mut view = projection.view;
    // The dashboard reads `drill_due` off the same repaired view the plan and
    // the serve read (V3, V9). A learner with no open session has no window to
    // read, and no drill of an open session to forget.
    if let Some(session) = view.current_session.clone() {
        req.view_for_open_session(&mut tx, &mut view, &session)
            .await?;
    }

    let graph = req.graph();
    let cfg = &req.content.cfg;
    let t_us = req.now.micros();
    let course = view.enrollment_stack.last().map(String::as_str);
    let (front, due_count, nearly_count) =
        due_counts(&model, graph, cfg, t_us, course, &view.lesson_failed_at);
    let placed = model.topics.values().any(is_placed) || view.has_diagnostic;
    let quiz_due = quiz_is_due(
        Some(&model.quiz),
        &model.topics,
        graph,
        cfg,
        t_us,
        StudyCalendar::new(req.zone.tz(), Some(&view.study_days_in(req.zone.tz()))),
        view.last_quiz_ts,
    );
    let drill_due =
        !schedule_drills(&model.topics, graph, t_us, Some(&view.last_drill_at)).is_empty();

    let readiness = req.readiness(&mut tx).await?;
    let session_open = view.current_session.is_some();
    let preview_session = view.current_session.as_deref().unwrap_or("preview");
    let plan = compose_plan(
        &req.content,
        req.zone.tz(),
        &view,
        &model,
        preview_session,
        req.now,
        &readiness,
    );
    let scratch = req.read_state(&mut tx).await?;
    let papers = super::round_paper::paper_results(&req, &mut tx).await?;
    // The set frozen at the first session start of the local day (D-DP1).
    let frozen = req
        .store(load_session_plan(&mut tx, req.user_id))
        .await?
        .map(|(_, plan)| plan);
    let today = super::today::today_json(
        graph,
        &view,
        &plan,
        &scratch,
        req.now,
        req.zone.tz(),
        frozen.as_ref(),
    );
    let last = req.store(latest_graded_topic(&mut tx, req.user_id)).await?;
    let (last_topic, last_active_at) = last_studied(graph, last);

    // D-RL1: the reading list of the enrolled course, only here. The key is
    // absent for an empty list and for a learner with no course.
    let mut course_json = course_view(graph, course);
    if let Some(id) = course {
        let reading = graph.reading_of_course(id);
        if !reading.is_empty() {
            course_json["reading"] = json!(reading);
        }
    }
    let body = json!({
        "course": course_json,
        "placed": placed,
        // The latest graded answer: its topic as `{id, name}` and its instant.
        // Both are null for a learner with no graded answer.
        "last_topic": last_topic,
        // True when a session is open, so "Continue studying" reopens unfinished work.
        "session_open": session_open,
        // What "Continue studying" brings: the summed time budget of the planned
        // tasks, and the topic of the first one. Both are null for an empty plan.
        "plan_preview": plan_preview(graph, &plan),
        // D-DP1: the Today card. No statement, no answer, no solution.
        "today": today,
        // D-TZ1: the zone the learner stored, or null before the browser reports one.
        "timezone": req.zone.stored_name(),
        "last_active_at": last_active_at,
        "courses": journey(graph, course, &papers),
        // The F6 test-prep set lives on the `profiles` row, and no M5 unit
        // writes that row. The key stays on the wire with its "off" value.
        "test_prep": Value::Null,
        "xp": json_of(&model.xp),
        "velocity": json_of(&model.velocity),
        "quiz": json_of(&model.quiz),
        "pending_remediation": json_of(&model.pending_remediation),
        "quiz_due": quiz_due,
        "drill_due": drill_due,
        // The lessons open now. When every open lesson waits, `frontier_wait`
        // names the one that opens first and when.
        "frontier": front.available,
        "frontier_wait": frontier_wait_json(graph, front.wait.as_ref()),
        "due_reviews": due_count,
        "nearly_due": nearly_count,
        // D-F6: the progress bar reads `velocity.course_progress`, which counts
        // the practiced topics alone. These three numbers say what stands
        // behind it.
        "mastery": mastery_view(&model, graph, cfg, t_us, course),
        "ungraded_attempts": ungraded_attempts(&model),
        "ungraded": model.ungraded.len(),
    });
    reply_read(tx, body).await
}

// --------------------------------------------------------------------------- //
// GET /api/graph
// --------------------------------------------------------------------------- //

/// The `?scope=` query of `GET /api/graph`.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct GraphQuery {
    /// `all`, a course id, or absent for the enrolled course.
    pub scope: Option<String>,
}

/// The topics the `?scope=` query selects: the whole arena for `all`, a named
/// course, or the enrolled course.
fn scoped_topics(
    graph: &Curriculum,
    scope: Option<&str>,
    enrolled: Option<&str>,
) -> Result<Vec<TopicIdx>, ApiError> {
    let course = match scope {
        Some("all") => None,
        Some(course) => {
            if graph.course(course).is_none() {
                return Err(unknown_course(course));
            }
            Some(course)
        }
        None => enrolled,
    };
    Ok(course_scope(graph, course).indices().collect())
}

/// The nodes, the edges, the module list and the mastered count of one scope.
struct GraphView<'a> {
    modules: Vec<&'a str>,
    nodes: Vec<Value>,
    edges: Vec<Value>,
    mastered: usize,
}

/// Join the selected topics with the learner's per-topic state.
fn graph_view<'a>(
    graph: &'a Curriculum,
    model: &LearnerModel,
    selected: &[TopicIdx],
) -> GraphView<'a> {
    let inside: BTreeSet<TopicIdx> = selected.iter().copied().collect();
    let default = TopicState::default();
    let mut view = GraphView {
        modules: Vec::new(),
        nodes: Vec::with_capacity(selected.len()),
        edges: Vec::new(),
        mastered: 0,
    };
    for idx in selected {
        let id = graph.id_of(*idx);
        let module = graph.module_of(*idx);
        if !view.modules.contains(&module) {
            view.modules.push(module);
        }
        let topic_state = model.topics.get(id).unwrap_or(&default);
        if is_known(topic_state) {
            view.mastered += 1;
        }
        view.nodes.push(json!({
            "id": id,
            "name": graph.topic(*idx).map(|topic| topic.name.as_str()),
            "module": module,
            "course": graph.course_of(*idx),
            "status": json_of(&topic_state.status),
            "ability": topic_state.ability,
        }));
        for prereq in graph.prerequisites(*idx) {
            if inside.contains(&prereq) {
                view.edges
                    .push(json!({"from": graph.id_of(prereq), "to": id}));
            }
        }
    }
    view
}

/// The curriculum map joined with this learner's per-topic state (`api.py:803`).
///
/// It is a pure read. The scope is a VIEW FILTER only: the learner whose state
/// joins is always the request tenant, so a scope can never select another one.
pub async fn graph(req: Ready, Query(query): Query<GraphQuery>) -> Reply {
    let projection = req.read_projection(&req.input()).await?;
    let graph = req.graph();
    let enrolled = projection.view.enrollment_stack.last().map(String::as_str);
    let scope = query.scope.as_deref();
    let selected = scoped_topics(graph, scope, enrolled)?;
    let view = graph_view(graph, &projection.model, &selected);

    Ok(Json(json!({
        "now": req.wall.to_rfc3339(),
        "scope": scope,
        "courses": journey(graph, enrolled, &[]),
        "modules": view.modules,
        "counts": {
            "nodes": view.nodes.len(),
            "edges": view.edges.len(),
            "mastered": view.mastered,
        },
        "nodes": view.nodes,
        "edges": view.edges,
    })))
}

// --------------------------------------------------------------------------- //
// GET /api/modules
// --------------------------------------------------------------------------- //

/// The enrolled course's module names, in curriculum order (`api.py:2291-2305`).
pub async fn modules(req: Ready) -> Reply {
    let projection = req.read_projection(&req.input()).await?;
    let graph = req.graph();
    let course = projection.view.enrollment_stack.last().map(String::as_str);
    let mut seen: Vec<&str> = Vec::new();
    for idx in course_scope(graph, course).indices() {
        let module = graph.module_of(idx);
        if !module.is_empty() && !seen.contains(&module) {
            seen.push(module);
        }
    }
    Ok(Json(json!({
        "course": course_view(graph, course),
        "modules": seen,
    })))
}

// --------------------------------------------------------------------------- //
// GET /api/export
// --------------------------------------------------------------------------- //

/// The JSONL body of the log, one canonical event per line.
///
/// Every event of the log read through `Event::from_json`, and the canonical
/// writer serializes each variant of `Event` in full: every key is a string
/// and no value refuses. The default stands for a line that cannot occur.
fn export_body(events: &[EventRow]) -> String {
    let mut body = String::new();
    for row in events {
        body.push_str(&row.event.to_canonical_json().unwrap_or_default());
        body.push('\n');
    }
    body
}

/// The learner's whole log as JSONL, one canonical event per line
/// (`api.py:2245-2269`).
///
/// The bytes are the ones `Event::from_json` reads, so the export round-trips
/// back through the event reader unchanged. Read-only: nothing is written.
pub async fn export(
    State(state): State<AppState>,
    Tenant(user_id): Tenant,
) -> Result<Response, ApiError> {
    let mut tx = begin(&state, user_id).await?;
    let events = store(&state, load_raw_events(&mut tx, user_id)).await?;
    drop(tx);
    let body = export_body(&events);

    let disposition = format!("attachment; filename=\"cadus-export-{user_id}.jsonl\"");
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(EXPORT_MEDIA_TYPE),
    );
    // A uuid is ASCII, so the disposition always reads as a header value.
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition).unwrap_or(HeaderValue::from_static("attachment")),
    );
    Ok(response)
}
