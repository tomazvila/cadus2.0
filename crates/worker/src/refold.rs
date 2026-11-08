//! The refold of a worker write (D-TZ1).
//!
//! A job of the worker appends a `regraded` event and folds the model again in
//! the same transaction. The fold reads the day boundary of the learner, so the
//! worker loads the zone of the learner from `user_settings` and passes it to
//! the projection. The web service builds its input from the same rule
//! (`cadus_store::state::learner_zone`), so a write of the worker never differs
//! from a read of the web.

use cadus_core::config::Config;
use cadus_core::curriculum::Curriculum;
use cadus_core::event::Timestamp;
use cadus_core::projector::ProjectionInput;
use cadus_store::state::{LearnerZone, learner_zone, project_and_save};
use sqlx::types::Uuid;
use sqlx::{Postgres, Transaction};

use crate::WorkerError;

/// The projection input of a refold in the day of `zone`.
///
/// The config is the default scheduler constants, so the config hash of the
/// refold matches the hash the web tier builds.
pub(crate) fn refold_input<'a>(
    curriculum: &'a Curriculum,
    cfg: &'a Config,
    zone: &'a LearnerZone,
    now: Timestamp,
) -> ProjectionInput<'a> {
    ProjectionInput::new(curriculum, cfg, now).with_timezone(Some(zone.name()))
}

/// Fold the model of `user_id` again and save it, in the day of the learner.
pub(crate) async fn refold(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    curriculum: &Curriculum,
    now: Timestamp,
) -> Result<(), WorkerError> {
    let cfg = Config::default();
    let zone = learner_zone(tx, user_id, cfg.timezone.as_deref()).await?;
    let input = refold_input(curriculum, &cfg, &zone, now);
    project_and_save(tx, user_id, &input, None).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadus_core::curriculum::{Catalog, RawCurriculum};
    use cadus_store::state::effective_zone;

    #[test]
    fn the_input_carries_the_zone_of_the_learner() {
        let curriculum = Curriculum::build(RawCurriculum {
            catalog: Catalog {
                courses: Vec::new(),
            },
            units: Vec::new(),
        })
        .expect("an empty curriculum builds");
        let cfg = Config::default();
        let now = Timestamp::from_micros(0);
        let zone = effective_zone(Some("Pacific/Kiritimati"), cfg.timezone.as_deref());
        let input = refold_input(&curriculum, &cfg, &zone, now);
        assert_eq!(input.tz, Some("Pacific/Kiritimati"));
        // A learner with no stored zone reads UTC, as the web does.
        let utc = effective_zone(None, cfg.timezone.as_deref());
        assert_eq!(refold_input(&curriculum, &cfg, &utc, now).tz, Some("UTC"));
    }
}
