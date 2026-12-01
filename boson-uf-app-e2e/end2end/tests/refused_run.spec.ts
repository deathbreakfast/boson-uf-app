import type { Page } from "@playwright/test";
import { test, expect, seedAuth, waitForHydrated } from "./fixtures";

async function openRun(page: Page, runId: string) {
  await page.goto(`/boson/runs/${encodeURIComponent(runId)}`, { waitUntil: "domcontentloaded" });
  await waitForHydrated(page);
  await expect(page.getByTestId("run-info-grid")).toBeVisible({ timeout: 60_000 });
}

/** Retry the failed job from its last run's page and wait for the new job to queue. */
async function retryFromRun(page: Page, runId: string) {
  await openRun(page, runId);
  await page.getByTestId("run-detail-retry").locator("button").click({ timeout: 60_000 });
  await page.getByTestId("run-detail-retry-confirm").locator("button").click();
  await expect(page.getByTestId("run-detail-retried")).toContainText("is waiting to run", {
    timeout: 30_000,
  });
}

test.describe("e2e.refused", () => {
  test("e2e.refused.access_removed_after_retry", async ({ page }) => {
    test.setTimeout(120_000);
    const seeded = await seedAuth(page, "revoked", { refusedJob: true });
    const task = seeded.fixtures.refused_task;
    await retryFromRun(page, seeded.refused!.run_id);

    // Run is taken away while the retry waits; the worker then picks it up. Priya can't see
    // the task type's runs any more, so an owner (admin) looks at what happened.
    const ran = await seedAuth(page, "admin", { revokeRefusedRun: true, runRefusedQueue: true });
    const runs = ran.worker_runs ?? [];
    expect(runs).toHaveLength(1);
    expect(runs[0].status).toBe("refused");

    await openRun(page, runs[0].run_id);
    await expect(page.getByText("Refused", { exact: true }).first()).toBeVisible();
    const notice = page.getByTestId("run-detail-refused");
    await expect(notice).toContainText(`no longer has Run on ${task}`);
    await expect(notice).toContainText("It won't try again.");
    await expect(page.getByTestId("run-detail-attempt-line")).toContainText(
      /Attempt \d+ of \d+ · refused, it won't try again/,
    );
    await expect(page.getByTestId("run-error-text")).toContainText("missing action `Run`");

    // No retry: the job ended, so the worker finds nothing else to run.
    const again = await seedAuth(page, "admin", { runRefusedQueue: true });
    expect(again.worker_runs ?? []).toHaveLength(0);
  });

  test("e2e.refused.owner_retries_refused_job", async ({ page }) => {
    test.setTimeout(120_000);
    const seeded = await seedAuth(page, "revoked", { refusedJob: true });
    await retryFromRun(page, seeded.refused!.run_id);
    const ran = await seedAuth(page, "admin", { revokeRefusedRun: true, runRefusedQueue: true });
    const refused = (ran.worker_runs ?? [])[0];
    expect(refused?.status).toBe("refused");

    // An owner still holds Run: their retry of the refused job runs.
    await retryFromRun(page, refused.run_id);
    const rerun = await seedAuth(page, "admin", { runRefusedQueue: true });
    const runs = rerun.worker_runs ?? [];
    expect(runs).toHaveLength(1);
    expect(runs[0].status).toBe("success");
  });
});
