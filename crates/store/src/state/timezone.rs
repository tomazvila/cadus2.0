//! The time zone of a learner (D-TZ1).
//!
//! The zone lives in the column `user_settings.timezone`. The browser reports the
//! name. The web service and the worker read it, and both build the day boundary
//! of the learner from it. A model that the fold cached under another zone is
//! wrong for the new zone, so a change of the zone deletes the cached model.

use cadus_core::numeric::{Tz, resolve_timezone};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::StoreError;

/// Read the stored zone name of the learner. `None` means no zone is stored.
///
/// # Errors
///
/// Returns [`StoreError::Db`] when the statement fails.
pub async fn load_timezone(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
) -> Result<Option<String>, StoreError> {
    let row: Option<Option<String>> =
        sqlx::query_scalar("SELECT timezone FROM user_settings WHERE user_id = $1")
            .bind(user_id)
            .fetch_optional(&mut **tx)
            .await?;
    Ok(row.flatten())
}

/// Store the zone name of the learner. The caller checks that the name is a
/// zone. Returns whether the stored zone changed.
///
/// A change deletes the cached learner model of the learner. The next read then
/// folds the whole log in the new zone.
///
/// # Errors
///
/// Returns [`StoreError::Db`] when a statement fails.
pub async fn save_timezone(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    zone: &str,
) -> Result<bool, StoreError> {
    if load_timezone(tx, user_id).await?.as_deref() == Some(zone) {
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO user_settings (user_id, settings, timezone) \
         VALUES ($1, '{}'::jsonb, $2) \
         ON CONFLICT (user_id) DO UPDATE SET timezone = $2, updated_at = now()",
    )
    .bind(user_id)
    .bind(zone)
    .execute(&mut **tx)
    .await?;
    sqlx::query("DELETE FROM learner_models WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut **tx)
        .await?;
    Ok(true)
}

/// The zone that a request uses for every day computation.
///
/// The name is the canonical IANA name of the zone, so it is always a name that
/// `chrono_tz` parses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LearnerZone {
    name: String,
    tz: Tz,
    stored: bool,
}

impl LearnerZone {
    /// The UTC zone.
    #[must_use]
    pub fn utc() -> Self {
        Self::of(Tz::UTC)
    }

    /// The zone `tz`.
    #[must_use]
    pub fn of(tz: Tz) -> Self {
        Self {
            name: tz.name().to_owned(),
            tz,
            stored: false,
        }
    }

    /// The canonical IANA name of the zone.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The name of the zone the learner stored, or `None` when the zone comes from
    /// the configuration or from UTC.
    #[must_use]
    pub fn stored_name(&self) -> Option<&str> {
        self.stored.then_some(self.name.as_str())
    }

    /// The resolved zone.
    #[must_use]
    pub const fn tz(&self) -> Tz {
        self.tz
    }
}

/// The zone of a learner: the stored zone of the learner, else the configured
/// zone, else UTC.
///
/// A name that `chrono_tz` does not know is skipped with one `tracing::warn!`
/// per name. So a bad name never fails a request.
#[must_use]
pub fn effective_zone(stored: Option<&str>, configured: Option<&str>) -> LearnerZone {
    for (source, name) in [("stored", stored), ("configured", configured)] {
        let Some(name) = name else { continue };
        match resolve_timezone(Some(name)) {
            Ok(tz) => {
                return LearnerZone {
                    stored: source == "stored",
                    ..LearnerZone::of(tz)
                };
            }
            Err(_) => tracing::warn!(
                source,
                zone = name,
                "cadus-store: an unknown time zone name; the next source answers"
            ),
        }
    }
    LearnerZone::utc()
}

/// Whether `name` is a zone that `chrono_tz` parses. Returns the zone.
#[must_use]
pub fn parse_zone(name: &str) -> Option<LearnerZone> {
    resolve_timezone(Some(name)).ok().map(LearnerZone::of)
}

/// The zone of a learner, read in the caller's transaction (D-TZ1).
///
/// The stored zone wins, then `configured`, then UTC. A name that is not a zone
/// never fails the call. The web service and the worker both build their day
/// boundary here, so a write of the worker never differs from a read of the web.
///
/// # Errors
///
/// Returns [`StoreError::Db`] when the statement fails.
pub async fn learner_zone(
    tx: &mut Transaction<'_, Postgres>,
    user_id: Uuid,
    configured: Option<&str>,
) -> Result<LearnerZone, StoreError> {
    let stored = load_timezone(tx, user_id).await?;
    Ok(effective_zone(stored.as_deref(), configured))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stored_zone_wins_over_the_configured_zone() {
        let zone = effective_zone(Some("Europe/Vilnius"), Some("America/New_York"));
        assert_eq!(zone.name(), "Europe/Vilnius");
    }

    #[test]
    fn the_configured_zone_answers_when_no_zone_is_stored() {
        assert_eq!(
            effective_zone(None, Some("America/New_York")).name(),
            "America/New_York"
        );
    }

    #[test]
    fn only_the_stored_zone_reports_a_stored_name() {
        assert_eq!(
            effective_zone(Some("Europe/Vilnius"), None).stored_name(),
            Some("Europe/Vilnius")
        );
        assert_eq!(
            effective_zone(None, Some("Europe/Vilnius")).stored_name(),
            None
        );
        assert_eq!(effective_zone(None, None).stored_name(), None);
    }

    #[test]
    fn no_source_gives_utc() {
        assert_eq!(effective_zone(None, None), LearnerZone::utc());
    }

    #[test]
    fn an_unknown_name_falls_through_to_the_next_source() {
        assert_eq!(
            effective_zone(Some("Nowhere/City"), Some("Europe/Vilnius")).name(),
            "Europe/Vilnius"
        );
        assert_eq!(
            effective_zone(Some("Nowhere/City"), Some("Also/Nowhere")),
            LearnerZone::utc()
        );
    }

    #[test]
    fn parse_zone_refuses_a_bad_name() {
        assert!(parse_zone("Europe/Vilnius").is_some());
        assert!(parse_zone("Mars/Base").is_none());
        assert!(parse_zone("").is_none());
    }
}
