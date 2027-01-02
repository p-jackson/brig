import type { Page } from "@playwright/test";

import { expect, type Home, test } from "./coordinator.ts";

const QUIET = 16 * 60;

interface Status {
  readonly needs_you: {
    readonly tasks: readonly { readonly id: number; readonly is_holder_silent: boolean }[];
    readonly all_tasks: number;
    readonly silent_workers: readonly { readonly name: string; readonly task_id: number }[];
    readonly unavailable_workers: readonly { readonly name: string }[];
    readonly unseen_refusals: number;
  };
  readonly counts: {
    readonly waiting_for_you: number;
    readonly free_workers: readonly string[];
    readonly unseen_refusals: number;
  };
}

const statusOf = async (home: Home): Promise<Status> =>
  JSON.parse(await home.brig("status", "--json")) as Status;

async function numbersOf(page: Page, selector: string): Promise<number[]> {
  const ids = await page
    .locator(selector)
    .evaluateAll((elements) => elements.map((element) => Number(/\d+$/.exec(element.id)?.[0])));
  return ids.sort((one, other) => one - other);
}

async function expectTheSame(home: Home, page: Page, url: string): Promise<Status> {
  const status = await statusOf(home);
  const { needs_you: needsYou, counts } = status;
  const waiting = needsYou.tasks.map((task) => task.id).sort((one, other) => one - other);
  expect(counts.waiting_for_you).toBe(needsYou.all_tasks);

  await page.goto(`${url}/tasks?filter=waiting-for-you`);
  expect(await numbersOf(page, ".row")).toEqual(waiting);
  const words =
    counts.waiting_for_you === 0
      ? "Nothing is waiting for you"
      : `${counts.waiting_for_you.toString()} waiting for you`;
  const free =
    counts.free_workers.length === 0
      ? "No Worker is free"
      : `Free: ${counts.free_workers.join(", ")}`;
  await expect(page.locator("#counts")).toHaveText(`${words} ${free}`);
  const refusals = page.locator("#refusal-count");
  if (counts.unseen_refusals === 0) await expect(refusals).toHaveCount(0);
  else await expect(refusals).toHaveText(counts.unseen_refusals.toString());
  expect(needsYou.unseen_refusals).toBe(counts.unseen_refusals);

  await page.goto(`${url}/in-progress`);
  expect(await numbersOf(page, '[data-column="waiting"] .card')).toEqual(waiting);
  const silent = needsYou.silent_workers.map((worker) => worker.task_id);
  const marked = await numbersOf(page, '.card:has-text("Worker silent")');
  expect(marked).toEqual(silent.sort((one, other) => one - other));
  const unfinished = page.locator("#workers li", { hasText: /unfinished|port taken/ });
  await expect(unfinished).toHaveCount(needsYou.unavailable_workers.length);
  return status;
}

for (const scenario of ["empty", "all-tasks", "in-progress", "refusals", "verdicts"]) {
  test.describe(`in the scenario ${scenario}`, () => {
    test.use({ scenario });

    test("brig status and the board agree on what needs the Operator", async ({ home, page }) => {
      const coordinator = await home.startCoordinatorWithSetClock();
      await home.signIn(page);
      await expectTheSame(home, page, coordinator.url);
      if (scenario === "in-progress") {
        await home.work("shop-3", "stuck", "--task", "5", "--reason", "Which one?");
        await home.work("shop-4", "stuck", "--task", "6", "--reason", "Which one?");
      }
      coordinator.moveClock(QUIET);
      await expect.poll(async () => (await home.brig("status")).includes("Up for: 16m")).toBe(true);
      const status = await expectTheSame(home, page, coordinator.url);
      if (scenario === "in-progress") {
        expect(status.needs_you.tasks.map((task) => task.is_holder_silent)).toEqual([false, true]);
        expect(status.needs_you.silent_workers).toHaveLength(6);
      }
    });
  });
}
