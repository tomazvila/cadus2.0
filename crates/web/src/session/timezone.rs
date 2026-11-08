//! `PUT /api/settings/timezone`: the browser reports the time zone of the learner
//! (D-TZ1).
//!
//! The server stores the name in `user_settings.timezone`. Every later request of
//! the learner reads its day boundary from that name. The route accepts only a
//! name that `chrono_tz` parses. Any other body answers `400` and the stored zone
//! stays as it was. The route appends no event.

use axum::Json;
use axum::http::StatusCode;
use cadus_store::state::save_timezone;
use serde_json::{Value, json};

use super::store::{Ready, Reply, reply_committed};
use crate::error::ApiError;
use crate::zone::parse_zone;

/// The code of a body that names no time zone.
const INVALID_TIMEZONE: &str = "invalid_timezone";

/// The `timezone` field of the body, as a zone.
fn asked_zone(body: Option<&Json<Value>>) -> Option<crate::zone::LearnerZone> {
    body.and_then(|Json(value)| value.get("timezone"))
        .and_then(Value::as_str)
        .and_then(parse_zone)
}

/// Store the zone of the learner. `400 invalid_timezone` when the body names no
/// zone of the IANA database.
pub async fn set_timezone(req: Ready, body: Option<Json<Value>>) -> Reply {
    let Some(zone) = asked_zone(body.as_ref()) else {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            INVALID_TIMEZONE,
            "Send a time zone name such as Europe/Vilnius.",
        ));
    };
    let mut tx = req.open_locked().await?;
    req.store(save_timezone(&mut tx, req.user_id, zone.name()))
        .await?;
    reply_committed(tx, json!({"timezone": zone.name()})).await
}
