import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";

import type { Locator, Page } from "@playwright/test";

import { expect, type Home, openLive, test } from "./coordinator.ts";
import { at, card, decisionsOn, listens, panel, said } from "./verdicts.ts";

test.use({
  scenario: "verdicts",
  launchOptions: { ignoreDefaultArgs: ["--hide-scrollbars"] },
});

const OLD =
  "The Usage could not be read just now, so these figures may be old. This page tries again by itself.";
const NOT_READ =
  "The Usage of this Task could not be read. This page tries again by itself, and nothing else depends on it.";
const ADDING_UP = "Adding up what this Task used\u2026";

const section = (page: Page): Locator => page.locator("#used");
const requests = (page: Page): Locator => page.locator("#usage-total td").first();
const button = (page: Page): Locator => page.locator("button[data-sends]");
const opener = (page: Page): Locator => page.getByRole("link", { name: /^Approve\u2026/ });
const isReady = (page: Page): Promise<void> =>
  expect(button(page)).toHaveAttribute("aria-disabled", "false");

function change(home: Home, statement: string): void {
  const database = new DatabaseSync(join(home.path, "data/brig.db"), { timeout: 5_000 });
  database.exec(statement);
  database.close();
}

const fills = (home: Home, rows: number): void => {
  change(
    home,
    `WITH RECURSIVE numbers(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM numbers WHERE n < ${rows.toString()})
     INSERT INTO usage_rows (worker_id, requested_at_ms, arrived_at_ms, session_id, request_id, model,
       effort, speed, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
       duration_ms, estimate_usd_micros)
     SELECT worker_id, requested_at_ms, arrived_at_ms, session_id, 'filled_' || n, model, effort,
       speed, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, duration_ms,
       estimate_usd_micros
     FROM numbers, (SELECT * FROM usage_rows ORDER BY id DESC LIMIT 1)`,
  );
};

const DAMAGES = "UPDATE usage_rows SET duration_ms = -1 - duration_ms WHERE id = 1";

interface Frame {
  readonly left: number;
  readonly top: number;
  readonly isReady: boolean;
}

async function watchesEveryFrame(page: Page): Promise<() => Promise<Frame[]>> {
  await page.evaluate(() => {
    const frames: Frame[] = [];
    Object.assign(window, { frames });
    const look = (): void => {
      const button = document.querySelector("button[data-sends]");
      if (button !== null) {
        const { left, top } = button.getBoundingClientRect();
        frames.push({ left, top, isReady: button.getAttribute("aria-disabled") === "false" });
      }
      requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  });
  return () => page.evaluate(() => (window as unknown as { frames: Frame[] }).frames);
}

const movedWhileReady = (frames: Frame[]): Frame[] =>
  frames.filter((frame, index) => {
    const before = frames[index - 2];
    if (before === undefined || !frame.isReady) return false;
    return Math.abs(before.left - frame.left) >= 1 || Math.abs(before.top - frame.top) >= 1;
  });

test("figures that cannot be read take nothing else with them, and come back", async ({
  home,
  page,
}) => {
  const first = await home.startCoordinator();
  await home.signIn(page);
  await home.spend("shop-2", { rows: 2 });
  await openLive(page, at(first.url, 2));
  await expect(requests(page)).toHaveText("2");
  change(home, DAMAGES);
  await home.spend("shop-2");
  await expect(section(page)).toContainText(OLD);
  await expect(requests(page)).toHaveText("2");
  await page.reload();
  await expect(section(page)).toContainText(OLD);
  await expect(opener(page)).toBeVisible();
  await page.close();

  await first.kill();
  await home.keepBoardOn(first.url);
  const { url } = await home.startCoordinator();
  const again = await page.context().newPage();
  const answer = await again.goto(at(url, 2));
  expect(answer?.status()).toBe(200);
  await expect(section(again)).toContainText(NOT_READ);
  await expect(again.getByRole("table", { name: "Usage" })).toHaveCount(0);
  change(home, DAMAGES);
  await expect(requests(again)).toHaveText("3", { timeout: 15_000 });
  await expect(section(again)).not.toContainText("could not be read");

  change(home, DAMAGES);
  await home.spend("shop-2");
  await expect(section(again)).toContainText(OLD);
  await listens(home, "shop-2", 2);
  await opener(again).click();
  await isReady(again);
  await button(again).click();
  await expect(again.locator("#decided")).toBeVisible();
  expect(await decisionsOn(home, 2)).toHaveLength(1);
});

for (const [width, height, scrolled, before] of [
  [1280, 1700, 250, "nothing"],
  [1280, 1700, 250, "a Task of the same height"],
  [1280, 2200, 100, "the focus in the table"],
  [1280, 900, 250, "nothing"],
  [900, 1700, 250, "nothing"],
  [640, 1200, 250, "nothing"],
  [320, 900, 250, "nothing"],
] as const) {
  const size = `${width.toString()}x${height.toString()} after ${before}`;
  test(`a restart and a slow reading leave a ready button where it is at ${size}`, async ({
    home,
    page,
  }) => {
    const first = await home.startCoordinator();
    for (const worker of ["shop-3", "shop-2"]) {
      await home.spend(worker, { rows: 1 });
      fills(home, 60_000);
    }
    await page.setViewportSize({ width, height });
    await home.signIn(page);
    if (before === "a Task of the same height") {
      const kept = await page.context().newPage();
      await openLive(kept, at(first.url, 2));
      await expect(requests(kept)).toHaveText("60,001", { timeout: 15_000 });
      await page.bringToFront();
      await openLive(page, at(first.url, 3));
      await expect(requests(page)).toHaveText("60,001", { timeout: 15_000 });
      const other = await section(page).boundingBox();
      await card(page, 2).click();
      await expect(section(page)).toHaveAttribute("data-usage-of", "2");
      await expect(requests(page)).toHaveText("60,001", { timeout: 15_000 });
      expect((await section(page).boundingBox())?.height).toBe(other?.height);
    } else await openLive(page, at(first.url, 2));
    await expect(requests(page)).toHaveText("60,001", { timeout: 15_000 });
    await opener(page).click();
    await isReady(page);
    if (before === "the focus in the table") {
      await page.locator("#usage-table").evaluate((table) => {
        table.focus({ preventScroll: true });
      });
    }
    const scrollTop = (): Promise<number> => panel(page).evaluate((panel) => panel.scrollTop);
    await panel(page).evaluate((panel, scrolled) => {
      panel.scrollTop = scrolled;
    }, scrolled);
    expect(await scrollTop()).toBe(scrolled);
    await isReady(page);
    const frames = await watchesEveryFrame(page);
    const whole = await section(page).boundingBox();
    await first.kill();
    await expect(page.locator("#lost-connection")).toBeVisible();
    await home.keepBoardOn(first.url);
    await home.startCoordinator();
    await expect(section(page)).toContainText(ADDING_UP, { timeout: 20_000 });
    expect((await section(page).boundingBox())?.height).toBeCloseTo(whole?.height ?? 0, 0);
    expect(await scrollTop()).toBe(scrolled);
    await expect(requests(page)).toHaveText("60,001", { timeout: 15_000 });
    await expect(section(page)).not.toContainText(ADDING_UP);
    await expect(section(page)).not.toHaveAttribute("style", /min-height/);
    await isReady(page);
    expect(await scrollTop()).toBe(scrolled);
    expect(movedWhileReady(await frames())).toEqual([]);
  });
}

for (const width of [1280, 901, 900, 700, 320]) {
  test(`the first figures do not move a ready button at ${width.toString()}px with scrollbars`, async ({
    home,
    page,
  }) => {
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await page.setViewportSize({ width, height: 2_400 });
    await openLive(page, at(url, 2));
    await opener(page).click();
    await isReady(page);
    const free = await panel(page).evaluate((panel) => {
      const last = panel.lastElementChild?.getBoundingClientRect().bottom ?? 0;
      return panel.getBoundingClientRect().bottom - last;
    });
    await page.setViewportSize({ width, height: Math.ceil(2_400 - free + 100) });
    await isReady(page);
    const room = (): Promise<number> => panel(page).evaluate((panel) => panel.clientWidth);
    const overflow = (): Promise<number> =>
      panel(page).evaluate((panel) => panel.scrollHeight - panel.clientHeight);
    expect(await overflow()).toBe(0);
    const before = await room();
    const frames = await watchesEveryFrame(page);
    await home.spend("shop-2", { rows: 3 });
    await expect(requests(page)).toHaveText("3");
    expect(await overflow()).toBeGreaterThan(0);
    if (width > 900) expect(await room()).toBe(before);
    else expect(await room()).toBeLessThan(before);
    await isReady(page);
    const seen = await frames();
    expect(movedWhileReady(seen)).toEqual([]);
    if (width > 900) expect(seen.filter(({ isReady }) => !isReady)).toEqual([]);
  });
}

test("a button thrown about in the window as the page changes its size has to stand still again", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await page.setViewportSize({ width: 1280, height: 700 });
  await openLive(page, at(url, 2));
  await opener(page).click();
  await isReady(page);
  const stopsAfter = (grows: boolean, scrolls: boolean): Promise<boolean> =>
    page.evaluate(
      async ({ grows, scrolls }) => {
        const panel = document.getElementById("panel");
        const button = document.querySelector("button[data-sends]");
        if (panel === null || button === null) throw new Error("the box is not open");
        const frame = (): Promise<unknown> => new Promise(requestAnimationFrame);
        if (grows) panel.append(document.createElement("hr"));
        await frame();
        if (scrolls) panel.scrollTop += 30;
        await frame();
        await frame();
        return button.getAttribute("aria-disabled") === "true";
      },
      { grows, scrolls },
    );
  expect(await stopsAfter(false, true), "the Operator's own scroll").toBe(false);
  expect(await stopsAfter(true, false), "what moves nothing").toBe(false);
  await page.waitForTimeout(100);
  expect(await stopsAfter(true, true)).toBe(true);
  await button(page).click({ force: true });
  await expect(said(page)).toContainText("Not sent: the button");
  expect(await decisionsOn(home, 2)).toEqual([]);
  await isReady(page);
});

test("a ready button has to stand still again when the page puts it elsewhere and keeps its size", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await page.setViewportSize({ width: 1280, height: 2_400 });
  await openLive(page, at(url, 2));
  await opener(page).click();
  await isReady(page);
  const [moved, isStopped] = await page.evaluate(async () => {
    const panel = document.getElementById("panel");
    const button = document.querySelector("button[data-sends]");
    if (panel === null || button === null) throw new Error("the box is not open");
    const block = document.createElement("div");
    const end = panel.lastElementChild?.getBoundingClientRect().bottom ?? 0;
    const spare = panel.getBoundingClientRect().bottom - end;
    if (spare < 200) throw new Error("the panel is too long for this window");
    block.style.height = `${(spare + 100).toString()}px`;
    panel.append(block);
    const frame = (): Promise<unknown> => new Promise(requestAnimationFrame);
    await frame();
    panel.scrollTop = 100;
    for (let count = 0; count < 60; count += 1) await frame();
    if (button.getAttribute("aria-disabled") !== "false") throw new Error("it is not ready");
    const before = button.getBoundingClientRect().top;
    block.remove();
    panel.getBoundingClientRect();
    panel.append(block);
    const moved = button.getBoundingClientRect().top - before;
    await Promise.resolve();
    return [moved, button.getAttribute("aria-disabled") === "true"];
  });
  expect(moved).toBeGreaterThan(50);
  expect(isStopped).toBe(true);
});

test("a ready button that a taller window moves has to stand still again", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await page.setViewportSize({ width: 1280, height: 700 });
  await openLive(page, at(url, 2));
  await opener(page).click();
  await isReady(page);
  await panel(page).evaluate((panel) => {
    panel.scrollTop = panel.scrollHeight;
  });
  await isReady(page);
  await page.waitForTimeout(100);
  const before = await button(page).boundingBox();
  const frames = await watchesEveryFrame(page);
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect.poll(async () => (await button(page).boundingBox())?.y).not.toBe(before?.y);
  await expect.poll(async () => (await frames()).some(({ isReady }) => !isReady)).toBe(true);
  await isReady(page);
  expect(movedWhileReady(await frames())).toEqual([]);
});
