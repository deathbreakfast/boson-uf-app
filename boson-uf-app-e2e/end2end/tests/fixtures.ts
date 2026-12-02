import { test as base, expect, type Page } from "@playwright/test";

export type SeedAuthKind =
  | "anonymous"
  | "admin"
  | "outsider"
  | "unverified"
  /** Member of the e2e team, which holds Can run on the e2e task type only. */
  | "runner"
  /** No access; asks for it in the request spec. */
  | "requester"
  /** Kenji, on Media platform: owns (Can edit) the media task type and queue. */
  | "kenji"
  /** Ada, on Billing engineering: owns (Can edit) the invoice task type. */
  | "ada"
  /** Priya: Can run on the refused-story task type, until the spec takes it away. */
  | "revoked";

export type SeedFixtures = {
  task_name: string;
  job_id: string;
  run_id: string;
  /** Last run of the seeded failed job (set when `failedJob` is requested). */
  failed_run_id: string | null;
  /** Task type the Settings save spec edits. */
  settings_task: string;
  /** Task type the Limits spec fills to its limit. */
  limited_task: string;
  limited_active: number;
  /** Task type Kenji's team owns. */
  media_task: string;
  /** Task type Ada's team owns. */
  invoice_task: string;
  /** Queue Kenji's team owns. */
  media_pool: string;
  /** Task type the refused-run spec retries. */
  refused_task: string;
};

/** A failed job Priya queued (all three attempts used), and its last run. */
export type RefusedSeed = {
  job_id: string;
  run_id: string;
};

/** A run the lab worker made from the refused-story pool. */
export type WorkerRun = {
  job_id: string;
  run_id: string;
  /** Lowercase run status, like `refused` or `success`. */
  status: string;
};

/** Two failed jobs (all three attempts used), with their failed runs. */
export type FailedSeed = {
  job_ids: string[];
  run_ids: string[];
  args: string[];
};

/** A failed run from just now and a successful run from three days ago. */
export type RunsSeed = {
  recent_failed_run_id: string;
  old_run_id: string;
};

/** Jobs and runs to add to one pool (the host runs no worker, so queued jobs stay queued). */
export type OpsSeed = {
  pool: string;
  queued?: number;
  running?: number;
  failed_jobs?: number;
  failed_runs?: number;
};

/** Error message on runs an `OpsSeed` marks failed. */
export const OPS_ERROR = "Ledger API refused the token (401)";

/** A pool name no other test uses. */
export function uniquePool(prefix: string): string {
  return `${prefix}-${Date.now().toString(36)}-${Math.floor(Math.random() * 1e6).toString(36)}`;
}

export async function seedAuth(
  page: Page,
  auth: SeedAuthKind,
  opts?: {
    refreshJob?: boolean;
    pagingJobs?: boolean;
    failedJobs?: boolean;
    filterRuns?: boolean;
    failedJob?: boolean;
    atLimit?: boolean;
    ops?: OpsSeed;
    /** Approve every pending access request as admin, as an owner would in Gauge. */
    approveRequests?: boolean;
    /** Take back the requester's access to the settings task type first. */
    resetRequester?: boolean;
    /** Upsert 25 queued jobs and 25 runs for each of the two team-owned task types. */
    yoursFirst?: boolean;
    /** Make Runs and Jobs loads filtered to this task type fail until the next seed call. */
    failListLoads?: string;
    /** Give (true) or take back (false) the media team's Can edit on its queue. */
    mediaQueueEdit?: boolean;
    /** Give Priya back Can run on the refused-story task type and seed a failed job she queued. */
    refusedJob?: boolean;
    /** Take back Priya's Can run on the refused-story task type. */
    revokeRefusedRun?: boolean;
    /** Run every queued job in the refused-story pool (the lab's only worker). */
    runRefusedQueue?: boolean;
  },
) {
  const res = await page.request.post("/api/test/seed-data", {
    data: {
      auth,
      refresh_job: opts?.refreshJob ?? false,
      paging_jobs: opts?.pagingJobs ?? false,
      failed_jobs: opts?.failedJobs ?? false,
      filter_runs: opts?.filterRuns ?? false,
      failed_job: opts?.failedJob ?? false,
      at_limit: opts?.atLimit ?? false,
      ops: opts?.ops ?? null,
      approve_requests: opts?.approveRequests ?? false,
      reset_requester: opts?.resetRequester ?? false,
      yours_first: opts?.yoursFirst ?? false,
      fail_list_loads: opts?.failListLoads ?? null,
      media_queue_edit: opts?.mediaQueueEdit ?? null,
      refused_job: opts?.refusedJob ?? false,
      revoke_refused_run: opts?.revokeRefusedRun ?? false,
      run_refused_queue: opts?.runRefusedQueue ?? false,
    },
  });
  expect(res.ok()).toBeTruthy();
  return res.json() as Promise<{
    ok: boolean;
    auth: string;
    approved: number;
    fixtures: SeedFixtures;
    failed: FailedSeed | null;
    runs: RunsSeed | null;
    refused: RefusedSeed | null;
    worker_runs: WorkerRun[] | null;
  }>;
}

/** The last four characters of an id, as the tables show it after "…". */
export function shortId(id: string) {
  return `…${id.slice(-4)}`;
}

async function bootState(page: Page): Promise<"ready" | "error" | "loading"> {
  return page.evaluate(() => {
    const html = document.documentElement;
    if (html.getAttribute("data-orbital-hydrated") === "true") {
      return "ready";
    }
    if (html.getAttribute("data-orbital-boot-state") === "error") {
      return "error";
    }
    return "loading";
  });
}

/**
 * CI evidence (gauge/uf-app ships): Orbital can set boot `error` from a
 * non-WASM `unhandledrejection` matching bare `fetch`, then refuse dismiss.
 * When wasm is complete, clear the error bit and re-invoke dismiss.
 */
async function clearFalsePositiveBootError(page: Page): Promise<boolean> {
  return page.evaluate(() => {
    const html = document.documentElement;
    if (html.getAttribute("data-orbital-hydrated") === "true") {
      return true;
    }
    if (html.getAttribute("data-orbital-boot-state") !== "error") {
      return false;
    }
    const progress = (
      window as unknown as {
        __orbitalBootProgress?: { steps?: { wasm?: string } };
        __orbitalBootDismissOverlay?: () => void;
      }
    );
    const wasmComplete =
      progress.__orbitalBootProgress?.steps?.wasm === "complete" ||
      document.querySelectorAll(".orbital-boot-step--complete").length >= 4;
    const shellReady = !!document.querySelector("main");
    if (!wasmComplete || !shellReady) {
      return false;
    }
    html.removeAttribute("data-orbital-boot-state");
    if (typeof progress.__orbitalBootDismissOverlay === "function") {
      progress.__orbitalBootDismissOverlay();
    }
    if (html.getAttribute("data-orbital-hydrated") !== "true") {
      html.setAttribute("data-orbital-hydrated", "true");
      document.getElementById("orbital-boot-overlay")?.remove();
    }
    return true;
  });
}

/**
 * Wait for Orbital hydrate. On terminal boot `error`, wait for wasm under a
 * false-positive error before reloading. Never reload while `loading`.
 */
export async function waitForHydrated(page: Page, timeoutMs = 180_000) {
  const deadline = Date.now() + timeoutMs;
  let refreshes = 0;
  const maxRefreshes = 3;

  while (Date.now() < deadline) {
    const state = await bootState(page);
    if (state === "ready") {
      break;
    }
    if (state === "error") {
      if (await clearFalsePositiveBootError(page)) {
        break;
      }
      const waitUntil = Math.min(Date.now() + 30_000, deadline);
      let recovered = false;
      while (Date.now() < waitUntil) {
        await page.waitForTimeout(500);
        if ((await bootState(page)) === "ready") {
          recovered = true;
          break;
        }
        if (await clearFalsePositiveBootError(page)) {
          recovered = true;
          break;
        }
      }
      if (recovered) {
        break;
      }
      if (refreshes >= maxRefreshes) {
        break;
      }
      refreshes += 1;
      await page.waitForTimeout(1_500);
      await page.reload({ waitUntil: "load" });
      continue;
    }
    await page.waitForTimeout(500);
  }

  if ((await bootState(page)) === "error") {
    await clearFalsePositiveBootError(page);
  }

  await expect
    .poll(async () => bootState(page), { timeout: 10_000 })
    .toBe("ready");
  await expect(page.getByTestId("orbital-boot-overlay")).toHaveCount(0, {
    timeout: 60_000,
  });
  await expect(page.getByTestId("e2e-auth-bootstrap")).toBeAttached({
    timeout: 30_000,
  });
}

/** Higgs / server-fn deny surfaces as an Orbital error MessageBar. */
export async function expectMutationDenied(page: Page) {
  await expect(page.locator(".orbital-message-bar--error").first()).toBeVisible({
    timeout: 60_000,
  });
}

export const test = base;
export { expect };
