//! Who last saved a task type's settings, for the task page's "Changed by … on …" sentence.
//!
//! [`crate::server::update_task_config`] calls [`record_change`] with the session user, then
//! saves the config with the same time. There's one row per task type ([`row_id`]), so
//! Boson keeps only the latest saver. [`crate::server::get_task_detail`] calls [`changed_by`],
//! which names the person only when the row's time matches the config's `updated_at`;
//! otherwise (the settings changed some other way, such as at host boot) the page says
//! "Changed on <date>". A row stores a `user` record id, never a name, and deleting that user
//! clears it (`on_delete: SetNull`).
//!
//! A save replaces the row: it deletes the previous saver's row, then creates its own.
//! Creating needs `changed_by` to be the signed-in user ([`CHANGED_BY_VIEWER`]), so no caller
//! can credit a save to someone else. Valence checks updates against the stored row, so
//! updates are left to System (the SetNull on user delete).
//!
//! Both run as the request's session actor. The server fns check Gauge first: View on the
//! task type to read, Edit to write.

use chrono::{DateTime, SubsecRound, Utc};
use valence::{Model, RecordId, Valence};

use crate::generated::BosonTaskConfigChange;

/// Logical database for Boson's own tables (embedded SQLite `default`).
pub const STORAGE: valence::DatabaseFromEngine =
    valence::Database::from_engine("default", valence::SQLITE_ENGINE_ID);

/// True when `viewer` is the user the record credits (`changed_by`), or System.
fn changed_by_is_viewer(record: &serde_json::Value, viewer: &valence::Actor) -> bool {
    valence::privacy_policies::owner::check_owner_by_field(record, viewer, "changed_by")
}

/// Create / update gate for `boson_task_config_change`: a person can only record a save as
/// themselves, so no Valence caller can credit a save to someone else.
pub const CHANGED_BY_VIEWER: valence::PrivacyRule = valence::PrivacyRule {
    name: "boson::CHANGED_BY_VIEWER",
    description: Some("The row's changed_by is the signed-in user"),
    check: changed_by_is_viewer,
};

/// Row id for `task_name`: `task-` and the name's bytes in hex.
///
/// Valence's deletion path only takes ASCII letters, digits, `_`, `-` and `:` in an id, and
/// task names can hold dots and more, so the name is hex-encoded.
#[must_use]
pub fn row_id(task_name: &str) -> String {
    use std::fmt::Write as _;
    task_name.bytes().fold(String::from("task-"), |mut id, b| {
        let _ = write!(id, "{b:02x}");
        id
    })
}

/// `now` cut to whole milliseconds, so the change row and the task config carry the same
/// time in any store that keeps milliseconds.
#[must_use]
pub fn change_time(now: DateTime<Utc>) -> DateTime<Utc> {
    now.trunc_subsecs(3)
}

/// Bare user id from a session id (`user:<id>` or `<id>`).
fn bare_user_id(session_user_id: &str) -> &str {
    session_user_id
        .strip_prefix("user:")
        .unwrap_or(session_user_id)
}

/// Record that `session_user_id` saved `task_name`'s settings at `at`, replacing the previous
/// saver's row.
///
/// # Errors
///
/// Valence errors: an actor other than `session_user_id` (the create policy refuses it; the
/// previous row is already gone by then, so the page falls back to the date), or a failed
/// read, delete or write.
pub async fn record_change(
    v: &Valence,
    task_name: &str,
    session_user_id: &str,
    at: DateTime<Utc>,
) -> valence::Result<()> {
    let id = row_id(task_name);
    let by = RecordId::new("user", bare_user_id(session_user_id));
    let row = BosonTaskConfigChange::new(Some(by), at)?;
    let previous = BosonTaskConfigChange::get(&id, v, valence::use_!(r"When someone **saves a task type's settings**, we first **check whether Boson holds a record of who saved them before**, so we can remove it. Only whether that record exists is used here."))
    .await?;
    if previous.is_some() {
        BosonTaskConfigChange::delete_now(&id, v, valence::use_!(r"When someone **saves a task type's settings** again, we **delete the record of who saved them before**: that person's user id and save time. Boson keeps only the latest saver, the one the task page names."))
        .await?;
    }
    BosonTaskConfigChange::upsert(&id, row, v, valence::use_!(r#"When someone **saves a task type's settings** on the Boson task page, we **save who saved them and when**: their user id and the time, nothing else. People who can view that task type see the person's name next to the settings, as "Changed by … on …". Deleting the person's account clears their id from this record."#))
        .await?;
    Ok(())
}

/// User id of whoever saved `task_name`'s settings at `updated_at`, if Boson recorded it.
///
/// `None` when there's no row, the row's time differs (the settings changed some other way
/// since, such as at host boot), or the person's account was deleted.
///
/// # Errors
///
/// Valence read errors.
pub async fn changed_by(
    v: &Valence,
    task_name: &str,
    updated_at: DateTime<Utc>,
) -> valence::Result<Option<String>> {
    let Some(row) = BosonTaskConfigChange::get(&row_id(task_name), v, valence::use_!(r#"On a Boson **task type page**, we **load who last saved the task's settings**: a user id and a time. If its time matches the settings on screen, we look up that person's name and **show it to people who can view the task type**, as "Changed by … on …". Otherwise the page shows only the date."#))
    .await?
    else {
        return Ok(None);
    };
    if row.changed_at().timestamp_millis() != updated_at.timestamp_millis() {
        return Ok(None);
    }
    Ok(row.changed_by().map(|id| id.id().to_string()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use std::sync::Arc;

    use valence::{
        register_backend_logical_names, Actor, DatabaseBackend, DatabaseRouter,
        RegisterBackendLogicalNamesOptions, SqliteBackend, SQLITE_ENGINE_ID,
    };

    use super::*;

    const TASK: &str = "orders.sync";

    /// In-memory SQLite Valence (System actor) with the linked schemas synced.
    async fn system_valence() -> Valence {
        valence::deletion::register_noop_deletion_dispatcher_for_tests();
        valence::clear_for_test();
        let _ = std::any::type_name::<BosonTaskConfigChange>();
        if std::env::var_os("VALENCE_OWNERSHIP_UNIFIED_FETCH").is_none() {
            // SAFETY: test harness only; Valence reads this once, before the first ownership
            // get. The SQLite test backend can't run the unified ownership fetch query.
            unsafe {
                std::env::set_var("VALENCE_OWNERSHIP_UNIFIED_FETCH", "0");
            }
        }
        let backend: Arc<dyn DatabaseBackend> = Arc::new(
            SqliteBackend::connect_memory()
                .await
                .expect("SqliteBackend::connect_memory"),
        );
        let mut router = DatabaseRouter::new();
        register_backend_logical_names(
            &mut router,
            backend,
            &["default"],
            RegisterBackendLogicalNamesOptions::default(),
        );
        let v = Valence::builder()
            .database_router(Arc::new(router))
            .default_backend_key(valence::router_key("default", SQLITE_ENGINE_ID))
            .with_actor(Actor::System {
                operation: "boson_config_changes_test".to_string(),
            })
            .build()
            .expect("build valence");
        v.sync_typed_tables_from_registry()
            .await
            .expect("sync_typed_tables_from_registry");
        v
    }

    fn as_user(v: &Valence, id: &str) -> Valence {
        v.with_actor(Actor::User {
            user_id: id.to_string(),
        })
    }

    fn at() -> DateTime<Utc> {
        change_time("2026-11-18T09:00:00.123456789Z".parse().unwrap())
    }

    #[test]
    fn row_id_is_safe_for_any_task_name() {
        assert_eq!(row_id("orders.sync"), "task-6f72646572732e73796e63");
        assert_ne!(row_id("a.b"), row_id("a_b"));
        for name in ["orders.sync", "billing/run now", "ünïcode"] {
            let id = row_id(name);
            assert!(
                id.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == ':'),
                "{id}"
            );
        }
    }

    #[test]
    fn change_time_keeps_milliseconds() {
        assert_eq!(at().timestamp_subsec_nanos(), 123_000_000);
    }

    #[tokio::test]
    async fn saved_change_names_the_saver_happy_path() {
        let system = system_valence().await;
        let ines = as_user(&system, "ines");
        record_change(&ines, TASK, "user:ines", at())
            .await
            .expect("record");
        assert_eq!(
            changed_by(&ines, TASK, at()).await.expect("read"),
            Some("ines".to_string())
        );

        // A later save by someone else replaces Ines's row; a bare session id works too.
        let later = change_time(at() + chrono::Duration::minutes(5));
        let kenji = as_user(&system, "kenji");
        record_change(&kenji, TASK, "kenji", later)
            .await
            .expect("record");
        assert_eq!(
            changed_by(&ines, TASK, later).await.expect("read"),
            Some("kenji".to_string())
        );
        // Only the latest saver is kept: Ines's row is gone.
        assert_eq!(changed_by(&ines, TASK, at()).await.expect("read"), None);
        let row = BosonTaskConfigChange::get(&row_id(TASK), &system, valence::use_!(r"**Test:** Load the task's change record so the config_changes tests can check only the latest saver is kept. CI and developers running the suite only."))
        .await
        .expect("get")
        .expect("row");
        assert_eq!(
            row.changed_by().map(|id| id.id().to_string()),
            Some("kenji".to_string())
        );
    }

    #[tokio::test]
    async fn no_row_or_other_time_names_nobody_sad_path() {
        let system = system_valence().await;
        let ines = as_user(&system, "ines");
        assert_eq!(changed_by(&ines, TASK, at()).await.expect("read"), None);

        record_change(&ines, TASK, "ines", at())
            .await
            .expect("record");
        // The settings changed since (host boot, a code change): don't credit Ines.
        let other = change_time(at() + chrono::Duration::seconds(1));
        assert_eq!(changed_by(&ines, TASK, other).await.expect("read"), None);
    }

    #[tokio::test]
    async fn cannot_credit_a_save_to_someone_else_sad_path() {
        let system = system_valence().await;
        let ines = as_user(&system, "ines");
        assert!(record_change(&ines, TASK, "kenji", at()).await.is_err());
        assert_eq!(changed_by(&ines, TASK, at()).await.expect("read"), None);

        // Replacing a recorded save with someone else's name fails too. The old row is gone
        // by then, so the page names nobody instead of the wrong person.
        record_change(&ines, TASK, "ines", at())
            .await
            .expect("record");
        let later = change_time(at() + chrono::Duration::minutes(1));
        assert!(record_change(&ines, TASK, "kenji", later).await.is_err());
        assert_eq!(changed_by(&ines, TASK, later).await.expect("read"), None);
    }

    #[tokio::test]
    async fn anonymous_cannot_record_or_read_sad_path() {
        let system = system_valence().await;
        let anon = system.with_actor(Actor::Anonymous);
        assert!(record_change(&anon, TASK, "ines", at()).await.is_err());

        record_change(&as_user(&system, "ines"), TASK, "ines", at())
            .await
            .expect("record");
        assert!(!matches!(changed_by(&anon, TASK, at()).await, Ok(Some(_))));
    }

    #[test]
    fn deleting_the_user_clears_changed_by() {
        let schema = valence::SchemaRegistry::auto_discover()
            .get_full_schema("boson_task_config_change")
            .expect("schema registered");
        let conn = schema
            .connections
            .iter()
            .find(|c| c.from_field == "changed_by")
            .expect("changed_by connection");
        assert_eq!(conn.to_table, "user");
        assert_eq!(conn.on_delete, "SetNull");
    }
}
