//! The time zone of one learner (D-TZ1).
//!
//! The type and the rule live in `cadus_store::state`, so the web service and the
//! worker share one rule. [`effective_zone`] gives the zone of a learner: the stored
//! zone, else the configured zone, else UTC. It never fails.

pub use cadus_store::state::{LearnerZone, effective_zone, parse_zone};
