//! The zone of the learner (D-TZ1): `PUT /api/settings/timezone`, and the day the
//! status reply, the Today card and the study days read.
//!
//! The service reads the real clock, so a test cannot pick the instant of "now".
//! The tests pick two zones that never share a calendar date at one instant:
//! Kiritimati (UTC+14) and Pago Pago (UTC-11) are 25 hours apart. Each expected value
//! is computed from the zone rule of the core, never copied from the reply.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::sync::Arc;

use cadus_core::config::Config;
use cadus_core::learner::LearnerModel;
use cadus_core::numeric::local_day;
use cadus_store::{DEFAULT_CLIENT_TIMEOUT_MS, Db};
use cadus_web::{AppState, create_app};
use common::parse;
use common::sessions::*;
use sqlx::types::chrono::Utc;

const KIRITIMATI: &str = "Pacific/Kiritimati";
const PAGO_PAGO: &str = "Pacific/Pago_Pago";
const HOUR_US: i64 = 3_600_000_000;

/// `PUT /api/settings/timezone` as `user`.
async fn put_zone(app: &Router, user: Uuid, body: Value) -> (StatusCode, Value) {
    let (status, _, text) = call(
        app,
        Method::PUT,
        "/api/settings/timezone",
        Some(user),
        Some(body),
    )
    .await;
    (status, parse(&text))
}

/// `GET /api/status` as `user`.
async fn status_of(app: &Router, user: Uuid) -> Value {
    let (status, _, text) = call(app, Method::GET, "/api/status", Some(user), None).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    parse(&text)
}

/// The zone column of `user`, read as the superuser.
async fn stored_zone(db: &TestDb, user: Uuid) -> Option<String> {
    sqlx::query_scalar::<_, Option<String>>("SELECT timezone FROM user_settings WHERE user_id = $1")
        .bind(user)
        .fetch_optional(&db.admin)
        .await
        .unwrap()
        .flatten()
}

fn now_us() -> i64 {
    Utc::now().timestamp_micros()
}

/// The instant at which the current calendar day of Kiritimati started.
fn kiritimati_midnight_us() -> i64 {
    let day = local_day(now_us(), Some(KIRITIMATI)).unwrap();
    let utc_midnight = day
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_micros();
    utc_midnight - 14 * HOUR_US
}

/// A learner enrolled in `c1`, with one passed lesson (40 points) and one attempt at `at_us`.
async fn learner_with_work_at(db: &TestDb, email: &str, at_us: i64) -> Uuid {
    let user = common::seed_learner(db, email).await;
    seed_event(db, user, 1, &enrolled_c1()).await;
    let offset = at_us - common::BASE_US;
    seed_event(db, user, 2, &common::graded("tz-a1", offset)).await;
    seed_event(
        db,
        user,
        3,
        &common::lesson("s_2026-01-01a", "addition", 40.0, true, offset),
    )
    .await;
    user
}

#[tokio::test]
async fn a_bad_zone_name_answers_400_and_the_stored_zone_stays() {
    TestDb::with(|db| async move {
        let app = app(&db);
        let user = common::seed_learner(&db, "tz-bad@example.com").await;
        assert_eq!(status_of(&app, user).await["timezone"], Value::Null);

        let (status, body) = put_zone(&app, user, json!({"timezone": "Europe/Vilnius"})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["timezone"], "Europe/Vilnius");
        assert_eq!(
            stored_zone(&db, user).await.as_deref(),
            Some("Europe/Vilnius")
        );
        assert_eq!(status_of(&app, user).await["timezone"], "Europe/Vilnius");
        let (started, _, text) =
            call(&app, Method::POST, "/api/session/start", Some(user), None).await;
        assert_eq!(started, StatusCode::OK, "{text}");
        assert_eq!(plan_of(&app, user).await["timezone"], "Europe/Vilnius");

        for bad in [
            json!({"timezone": "Mars/Base"}),
            json!({"timezone": ""}),
            json!({"timezone": 5}),
            json!({"zone": "Europe/Vilnius"}),
        ] {
            let (status, body) = put_zone(&app, user, bad).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert_eq!(body["error"]["code"], "invalid_timezone");
            assert_eq!(
                body["error"]["message"],
                "Send a time zone name such as Europe/Vilnius."
            );
        }
        let (status, _, _) = call(
            &app,
            Method::PUT,
            "/api/settings/timezone",
            Some(user),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            stored_zone(&db, user).await.as_deref(),
            Some("Europe/Vilnius")
        );
    })
    .await;
}

#[tokio::test]
async fn a_change_of_zone_drops_the_cached_model_and_the_same_zone_keeps_it() {
    TestDb::with(|db| async move {
        let app = app(&db);
        let user = cached_learner(&db, "tz-cache@example.com").await;
        let rows = || async {
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM learner_models WHERE user_id = $1")
                .bind(user)
                .fetch_one(&db.admin)
                .await
                .unwrap()
        };
        assert_eq!(rows().await, 1);
        put_zone(&app, user, json!({"timezone": "Europe/Vilnius"})).await;
        assert_eq!(rows().await, 0);
        // The same zone again changes nothing, so a model saved after the first change stays.
        common::seed_cached_model(&db, user, &LearnerModel::default(), 1).await;
        let (status, _) = put_zone(&app, user, json!({"timezone": "Europe/Vilnius"})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(rows().await, 1, "the same zone changes nothing");
    })
    .await;
}

#[tokio::test]
async fn the_zone_of_the_learner_decides_the_day_of_the_card_and_the_points() {
    TestDb::with(|db| async move {
        let app = app(&db);
        let at = kiritimati_midnight_us();
        let east = learner_with_work_at(&db, "tz-east@example.com", at).await;
        let west = learner_with_work_at(&db, "tz-west@example.com", at).await;
        let bare = learner_with_work_at(&db, "tz-bare@example.com", at).await;
        put_zone(&app, east, json!({"timezone": KIRITIMATI})).await;
        put_zone(&app, west, json!({"timezone": PAGO_PAGO})).await;

        let (east_body, west_body, bare_body) = (
            status_of(&app, east).await,
            status_of(&app, west).await,
            status_of(&app, bare).await,
        );
        // The card date is the local date of the zone of the learner.
        let date_in = |zone: Option<&str>| local_day(now_us(), zone).unwrap().to_string();
        assert_eq!(east_body["today"]["date"], date_in(Some(KIRITIMATI)));
        assert_eq!(west_body["today"]["date"], date_in(Some(PAGO_PAGO)));
        assert_eq!(bare_body["today"]["date"], date_in(None));
        assert_ne!(east_body["today"]["date"], west_body["today"]["date"]);

        // The work stands on the first instant of the Kiritimati day. It is "today" there.
        // In Pago Pago it is "today" only in the first hour of that day, and "yesterday"
        // after it. The rule of the core gives the expected values for both zones.
        assert_eq!(east_body["xp"]["today"], 40);
        assert_eq!(east_body["xp"]["streak_days"], 1);
        assert_eq!(east_body["today"]["day_number"], 1);
        let on_today = local_day(at, Some(PAGO_PAGO)).unwrap()
            == local_day(now_us(), Some(PAGO_PAGO)).unwrap();
        assert_eq!(west_body["xp"]["today"], if on_today { 40 } else { 0 });
        assert_eq!(
            west_body["today"]["day_number"],
            if on_today { 1 } else { 2 }
        );
        assert_eq!(west_body["xp"]["streak_days"], 1);
    })
    .await;
}

#[tokio::test]
async fn a_sitting_across_midnight_utc_is_one_study_day_in_vilnius() {
    TestDb::with(|db| async move {
        let app = app(&db);
        // Yesterday's UTC midnight: 30 minutes before it and 30 minutes after it.
        let midnight = Utc::now()
            .date_naive()
            .pred_opt()
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_micros();
        let sit = |email: &'static str| {
            let db = &db;
            async move {
                let user = common::seed_learner(db, email).await;
                seed_event(db, user, 1, &enrolled_c1()).await;
                for (seq, at) in [(2, midnight - HOUR_US / 2), (3, midnight + HOUR_US / 2)] {
                    let offset = at - common::BASE_US;
                    seed_event(
                        db,
                        user,
                        seq,
                        &common::graded(&format!("tz-s{seq}"), offset),
                    )
                    .await;
                }
                user
            }
        };
        let vilnius = sit("tz-sit-vilnius@example.com").await;
        let utc = sit("tz-sit-utc@example.com").await;
        put_zone(&app, vilnius, json!({"timezone": "Europe/Vilnius"})).await;

        let in_zone = status_of(&app, vilnius).await;
        let in_utc = status_of(&app, utc).await;
        assert_eq!(in_zone["today"]["week"]["study_days"], 1);
        assert_eq!(in_utc["today"]["week"]["study_days"], 2);
        // One past study day, and none today: the day number is 2 against 3.
        assert_eq!(in_zone["today"]["day_number"], 2);
        assert_eq!(in_utc["today"]["day_number"], 3);
    })
    .await;
}

#[tokio::test]
async fn a_bad_configured_zone_still_answers_200() {
    TestDb::with(|db| async move {
        let content = common::open_content_with(
            graph(),
            Config {
                timezone: Some("Nowhere/City".to_owned()),
                ..Config::default()
            },
        );
        let app = create_app(
            AppState::new(Db::new(db.app.clone(), DEFAULT_CLIENT_TIMEOUT_MS))
                .with_content(Arc::new(content)),
        );
        let user = common::seed_learner(&db, "tz-config@example.com").await;
        seed_event(&db, user, 1, &enrolled_c1()).await;
        let body = status_of(&app, user).await;
        assert_eq!(body["today"]["date"], Utc::now().date_naive().to_string());
        assert_eq!(body["timezone"], Value::Null);
        // The write routes answer too.
        let (status, _, text) =
            call(&app, Method::POST, "/api/session/start", Some(user), None).await;
        assert_eq!(status, StatusCode::OK, "{text}");
    })
    .await;
}

#[tokio::test]
async fn a_bad_stored_zone_falls_back_to_the_configured_zone_then_utc() {
    TestDb::with(|db| async move {
        let app = app(&db);
        let user = common::seed_learner(&db, "tz-stored-bad@example.com").await;
        sqlx::query(
            "INSERT INTO user_settings (user_id, settings, timezone) VALUES ($1, '{}'::jsonb, $2)",
        )
        .bind(user)
        .bind("Nowhere/City")
        .execute(&db.admin)
        .await
        .unwrap();
        let body = status_of(&app, user).await;
        assert_eq!(body["today"]["date"], Utc::now().date_naive().to_string());
        assert_eq!(body["timezone"], Value::Null);
    })
    .await;
}
