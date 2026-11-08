//! The learner time zone (D-TZ1): the column `user_settings.timezone`, its row
//! policy, and the cached model that a change of the zone drops.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use cadus_store::begin_tenant;
use cadus_store::state::{
    append_event, learner_zone, load_learner_model, load_timezone, project_and_save, save_timezone,
};
use cadus_store::test_support::TestDb;
use common::events::{Fixture, start};

#[tokio::test]
async fn the_zone_round_trips_and_a_second_save_of_the_same_zone_changes_nothing() {
    TestDb::with(|db| async move {
        let user = db.seed_user("tz-round@example.test").await;
        let mut tx = begin_tenant(&db.app, user).await.unwrap();
        assert_eq!(load_timezone(&mut tx, user).await.unwrap(), None);
        assert!(
            save_timezone(&mut tx, user, "Europe/Vilnius")
                .await
                .unwrap()
        );
        assert_eq!(
            load_timezone(&mut tx, user).await.unwrap().as_deref(),
            Some("Europe/Vilnius")
        );
        assert!(
            !save_timezone(&mut tx, user, "Europe/Vilnius")
                .await
                .unwrap()
        );
        assert!(save_timezone(&mut tx, user, "Asia/Tokyo").await.unwrap());
        tx.commit().await.unwrap();

        let mut tx = begin_tenant(&db.app, user).await.unwrap();
        assert_eq!(
            load_timezone(&mut tx, user).await.unwrap().as_deref(),
            Some("Asia/Tokyo")
        );
        tx.rollback().await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn the_row_policy_hides_the_zone_of_another_learner() {
    TestDb::with(|db| async move {
        let owner = db.seed_user("tz-owner@example.test").await;
        let other = db.seed_user("tz-other@example.test").await;
        let mut tx = begin_tenant(&db.app, owner).await.unwrap();
        save_timezone(&mut tx, owner, "Europe/Vilnius")
            .await
            .unwrap();
        tx.commit().await.unwrap();

        // The other tenant reads no row, and its write of the owner row is refused.
        let mut tx = begin_tenant(&db.app, other).await.unwrap();
        assert_eq!(load_timezone(&mut tx, owner).await.unwrap(), None);
        let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM user_settings")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(rows, 0);
        assert!(save_timezone(&mut tx, owner, "Asia/Tokyo").await.is_err());
        tx.rollback().await.unwrap();

        let stored: Option<String> =
            sqlx::query_scalar("SELECT timezone FROM user_settings WHERE user_id = $1")
                .bind(owner)
                .fetch_one(&db.admin)
                .await
                .unwrap();
        assert_eq!(stored.as_deref(), Some("Europe/Vilnius"));
    })
    .await;
}

#[tokio::test]
async fn the_column_refuses_an_empty_name() {
    TestDb::with(|db| async move {
        let user = db.seed_user("tz-empty@example.test").await;
        let mut tx = begin_tenant(&db.app, user).await.unwrap();
        assert!(save_timezone(&mut tx, user, "").await.is_err());
        tx.rollback().await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn a_change_of_zone_deletes_the_cached_model() {
    TestDb::with(|db| async move {
        let user = db.seed_user("tz-model@example.test").await;
        let fixture = Fixture::micro();
        let input = fixture.input();
        let mut tx = begin_tenant(&db.app, user).await.unwrap();
        append_event(&mut tx, user, &start("s_2026-01-01a"), None)
            .await
            .unwrap();
        project_and_save(&mut tx, user, &input, None).await.unwrap();
        tx.commit().await.unwrap();

        let mut tx = begin_tenant(&db.app, user).await.unwrap();
        assert!(load_learner_model(&mut tx, user).await.unwrap().is_some());
        save_timezone(&mut tx, user, "Europe/Vilnius")
            .await
            .unwrap();
        assert!(load_learner_model(&mut tx, user).await.unwrap().is_none());
        tx.commit().await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn the_learner_zone_reads_the_stored_zone_then_the_configured_zone_then_utc() {
    TestDb::with(|db| async move {
        let user = db.seed_user("tz-rule@example.test").await;
        let mut tx = begin_tenant(&db.app, user).await.unwrap();
        let none = learner_zone(&mut tx, user, None).await.unwrap();
        assert_eq!(none.name(), "UTC");
        let configured = learner_zone(&mut tx, user, Some("America/New_York"))
            .await
            .unwrap();
        assert_eq!(configured.name(), "America/New_York");
        save_timezone(&mut tx, user, "Europe/Vilnius")
            .await
            .unwrap();
        let stored = learner_zone(&mut tx, user, Some("America/New_York"))
            .await
            .unwrap();
        assert_eq!(stored.name(), "Europe/Vilnius");
        assert_eq!(stored.stored_name(), Some("Europe/Vilnius"));
        tx.rollback().await.unwrap();
    })
    .await;
}
