//! The zone of a request (D-TZ1): the projection input in the day of the learner, and the
//! reads of the zone.

use cadus_core::event::Timestamp;
use cadus_core::projector::ProjectionInput;
use cadus_store::state::learner_zone;
use sqlx::types::Uuid;
use sqlx::{Postgres, Transaction};

use super::store::{begin, db_failed, store};
use crate::AppState;
use crate::error::ApiError;
use crate::state::Content;
use crate::zone::LearnerZone;

/// The projection inputs of one request, in the day of `zone` (D-TZ1).
pub(crate) fn projection_input<'a>(
    content: &'a Content,
    zone: &'a LearnerZone,
    now: Timestamp,
) -> ProjectionInput<'a> {
    ProjectionInput::new(&content.curriculum, &content.cfg, now).with_timezone(Some(zone.name()))
}

/// The zone of the learner, read in the caller's transaction (D-TZ1).
///
/// The stored zone wins, then the configured zone, then UTC. A name that is not a
/// zone never fails the call.
pub(crate) async fn zone_in(
    state: &AppState,
    content: &Content,
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> Result<LearnerZone, ApiError> {
    store(
        state,
        learner_zone(tx, user_id, content.cfg.timezone.as_deref()),
    )
    .await
}

/// The zone of the learner, read in a transaction of its own.
pub(crate) async fn zone_of(
    state: &AppState,
    content: &Content,
    user_id: Uuid,
) -> Result<LearnerZone, ApiError> {
    let mut tx = begin(state, user_id).await?;
    let zone = zone_in(state, content, &mut tx, user_id).await?;
    tx.rollback().await.map_err(db_failed)?;
    Ok(zone)
}
