//! Harness-only seed endpoint for Playwright.

use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;

use crate::e2e_valence::{
    approve_pending_requests, e2e_fixtures, media_queue_edit, refresh_queue_job,
    reset_requester_access, revoke_refused_run, run_refused_queue, seed_failed_job,
    seed_failed_jobs, seed_filter_runs, seed_limited_task, seed_ops, seed_paging_jobs,
    seed_refused_job, seed_yours_first, store_fixtures, OpsSeed, E2E_INVOICE_TASK_NAME,
    E2E_LIMITED_ACTIVE, E2E_LIMITED_TASK_NAME, E2E_MEDIA_POOL, E2E_MEDIA_TASK_NAME,
    E2E_REFUSED_TASK_NAME, E2E_SETTINGS_TASK_NAME,
};
use crate::gate_demos::{write_e2e_auth_kind, E2eAuthKind};

#[derive(Debug, Deserialize)]
pub struct SeedRequest {
    /// `anonymous` | `admin` | `outsider` | `unverified` | `runner` | `requester` | `kenji` |
    /// `ada` | `revoked`
    #[serde(default = "default_auth")]
    pub auth: String,
    /// When true, enqueue a fresh queued job for cancel specs.
    #[serde(default)]
    pub refresh_job: bool,
    /// When true, upsert the jobs the jobs-table paging spec pages through.
    #[serde(default)]
    pub paging_jobs: bool,
    /// When true, upsert two failed jobs (with failed runs) for the failed-jobs spec.
    #[serde(default)]
    pub failed_jobs: bool,
    /// When true, upsert a recent failed run and a three-day-old run for the Runs spec.
    #[serde(default)]
    pub filter_runs: bool,
    /// When true, upsert the failed job (three failed attempts) the run detail spec opens.
    #[serde(default)]
    pub failed_job: bool,
    /// When true, fill the limited task type to its "most at once" limit.
    #[serde(default)]
    pub at_limit: bool,
    /// When set, upsert jobs and runs into one pool for the dashboard and Queues specs.
    #[serde(default)]
    pub ops: Option<OpsSeed>,
    /// When true, approve every pending access request as `admin`, as an owner would in
    /// Gauge's Requests page.
    #[serde(default)]
    pub approve_requests: bool,
    /// When true, take back the requester's access to the settings task type first.
    #[serde(default)]
    pub reset_requester: bool,
    /// When true, upsert the jobs and runs of the two team-owned task types.
    #[serde(default)]
    pub yours_first: bool,
    /// When set, make Runs and Jobs loads filtered to this task type fail until the next seed
    /// call (an empty string turns it off).
    #[serde(default)]
    pub fail_list_loads: Option<String>,
    /// When set, give (`true`) or take back (`false`) the media team's Can edit on its queue.
    #[serde(default)]
    pub media_queue_edit: Option<bool>,
    /// When true, give Priya back Can run on the refused-story task type and upsert a failed
    /// job of it that she queued.
    #[serde(default)]
    pub refused_job: bool,
    /// When true, take back Priya's Can run on the refused-story task type.
    #[serde(default)]
    pub revoke_refused_run: bool,
    /// When true, run every queued job in the refused-story pool (after `revoke_refused_run`).
    #[serde(default)]
    pub run_refused_queue: bool,
}

fn default_auth() -> String {
    E2eAuthKind::Anonymous.as_str().to_string()
}

pub async fn seed_data(
    session: tower_sessions::Session,
    Json(body): Json<SeedRequest>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    let kind = E2eAuthKind::parse(&body.auth);
    write_e2e_auth_kind(&session, kind)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // Lab seam: skip lepton-auth Backend for task-config server fns.
    match kind {
        E2eAuthKind::Anonymous => boson_app::e2e_lab::set_email_verified_override(None),
        E2eAuthKind::Admin
        | E2eAuthKind::Outsider
        | E2eAuthKind::Runner
        | E2eAuthKind::Requester
        | E2eAuthKind::Kenji
        | E2eAuthKind::Ada
        | E2eAuthKind::Revoked => {
            boson_app::e2e_lab::set_email_verified_override(Some(true));
        }
        E2eAuthKind::Unverified => {
            boson_app::e2e_lab::set_email_verified_override(Some(false));
        }
    }

    if body.reset_requester {
        reset_requester_access().await.map_err(|e| {
            log::error!("seed reset_requester failed: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    }

    // A seed call without `fail_list_loads` turns the failure off, so no spec leaks it.
    boson_app::e2e_lab::set_fail_list_loads(body.fail_list_loads.clone().filter(|t| !t.is_empty()));
    if let Some(edit) = body.media_queue_edit {
        media_queue_edit(edit).await.map_err(|e| {
            log::error!("seed media_queue_edit failed: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    }
    if body.yours_first {
        seed_yours_first().await.map_err(|e| {
            log::error!("seed yours_first failed: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    }

    let mut fixtures = e2e_fixtures();
    if body.refresh_job {
        fixtures = refresh_queue_job().await.map_err(|e| {
            log::error!("seed refresh_job failed: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        store_fixtures(fixtures.clone());
    }

    if body.paging_jobs {
        seed_paging_jobs().await.map_err(|e| {
            log::error!("seed paging_jobs failed: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    }

    let failed_run_id = if body.failed_job {
        Some(seed_failed_job().await.map_err(|e| {
            log::error!("seed failed_job failed: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?)
    } else {
        None
    };

    if body.at_limit {
        seed_limited_task().await.map_err(|e| {
            log::error!("seed at_limit failed: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    }

    let failed = if body.failed_jobs {
        Some(seed_failed_jobs().await.map_err(|e| {
            log::error!("seed failed_jobs failed: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?)
    } else {
        None
    };
    let runs = if body.filter_runs {
        Some(seed_filter_runs().await.map_err(|e| {
            log::error!("seed filter_runs failed: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?)
    } else {
        None
    };
    if let Some(ops) = &body.ops {
        if ops.pool.trim().is_empty() {
            return Err(StatusCode::BAD_REQUEST);
        }
        seed_ops(ops).await.map_err(|e| {
            log::error!("seed ops failed: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    }

    let refused = if body.refused_job {
        Some(seed_refused_job().await.map_err(|e| {
            log::error!("seed refused_job failed: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?)
    } else {
        None
    };
    if body.revoke_refused_run {
        revoke_refused_run().await.map_err(|e| {
            log::error!("seed revoke_refused_run failed: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    }
    let worker_runs = if body.run_refused_queue {
        Some(run_refused_queue().await.map_err(|e| {
            log::error!("seed run_refused_queue failed: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?)
    } else {
        None
    };

    let approved = if body.approve_requests {
        approve_pending_requests().await.map_err(|e| {
            log::error!("seed approve_requests failed: {e:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
    } else {
        0
    };

    Ok(Json(serde_json::json!({
        "ok": true,
        "approved": approved,
        "failed": failed,
        "runs": runs,
        "refused": refused,
        "worker_runs": worker_runs,
        "auth": kind.as_str(),
        "fixtures": {
            "task_name": fixtures.task_name,
            "job_id": fixtures.job_id,
            "run_id": fixtures.run_id,
            "failed_run_id": failed_run_id,
            "settings_task": E2E_SETTINGS_TASK_NAME,
            "limited_task": E2E_LIMITED_TASK_NAME,
            "limited_active": E2E_LIMITED_ACTIVE,
            "media_task": E2E_MEDIA_TASK_NAME,
            "invoice_task": E2E_INVOICE_TASK_NAME,
            "media_pool": E2E_MEDIA_POOL,
            "refused_task": E2E_REFUSED_TASK_NAME,
        }
    })))
}
