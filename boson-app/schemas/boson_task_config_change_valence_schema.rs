use valence::prelude::*;
use valence::privacy_policies::common::{AUTHENTICATED, SYSTEM_ONLY};

/// Who last saved a task type's settings, one row per task type (id = `task-<hex of the task name>`).
valence_schema! {
    BosonTaskConfigChange {
        repository: "https://github.com/unified-field-dev/boson-uf-app",
        table: "boson_task_config_change",
        version: "0.1.0",
        database: crate::config_changes::STORAGE,
        description: "Who last saved a task type's settings and when. One row per task type, id = `task-<hex of the task name>`; a save deletes the previous row and creates its own. Writer: boson_app::server::update_task_config. Reader: boson_app::server::get_task_detail.",

        policies: {
            // The server fns check Gauge first: View on the task type to read, Edit to write.
            read:   { allow: [AUTHENTICATED] },
            // A person can only record a save as themselves (changed_by == actor).
            create: { allow: [CHANGED_BY_VIEWER] },
            // Valence checks updates against the stored row; only System rewrites one (the
            // SetNull when the user is deleted).
            update: { allow: [SYSTEM_ONLY] },
            // A save deletes the previous saver's row before creating its own.
            delete: { allow: [AUTHENTICATED] },
        },

        fields: [
            id: { r#type: FieldType::String, primary_key: true, required: true },
            changed_by: { r#type: FieldType::Record("user"), required: false },
            changed_at: { r#type: FieldType::DateTime, required: true },
        ],

        connections: [
            changed_by: {
                table: "user",
                cardinality: HasOne,
                required: false,
                // Deleting the user clears their id; the page then says "Changed on <date>".
                on_delete: SetNull,
                model: "lepton::generated::User",
            },
        ],
    }
}
