import { writeFile } from "node:fs/promises";
import { join } from "node:path";
import { setTimeout } from "node:timers/promises";

import type { Locator, Page } from "@playwright/test";

import { expect, type Home, openLive, test } from "./coordinator.ts";

const DAY = 24 * 60 * 60;

const row = (page: Page, task: number): Locator => page.locator(`#task-${task.toString()}`);
const panel = (page: Page): Locator => page.getByRole("complementary", { name: "Picked Task" });
const fold = (page: Page): Locator => page.getByRole("link", { name: /ended more than/ });
const listScroll = (page: Page): Promise<number> =>
  page.locator("main").evaluate((main) => main.scrollTop);

async function openTasks(home: Home, page: Page): Promise<void> {
  await home.signIn(page);
  await page.getByRole("link", { name: "All Tasks" }).click();
  await expect(page.locator("h1")).toHaveText("All Tasks");
}

function countLoads(page: Page): () => number {
  let loads = 0;
  page.on("load", () => (loads += 1));
  return () => loads;
}

test("a Task added with brig task add appears without a reload", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  await openTasks(home, page);
  await openLive(page, `${url}/tasks`);
  await expect(page.getByText("There are no Tasks yet.")).toBeVisible();
  const loads = countLoads(page);
  await home.brig("project", "add", "web");
  const add = ["task", "add", "--project", "web", "--kind", "report", "--description", "Why?"];
  await home.brig(...add, "--title", "Look into caching");
  await expect(row(page, 1)).toContainText("Look into caching");
  await expect(row(page, 1)).toContainText("Ready");
  await expect(page.getByRole("link", { name: "Ready 1" })).toBeVisible();
  await expect(page.getByText("There are no Tasks yet.")).toBeHidden();
  expect(loads()).toBe(0);
});

test.describe("with Tasks in every state", () => {
  test.use({ scenario: "all-tasks" });

  test("every Task is listed with its state in words", async ({ home, page }) => {
    await home.startCoordinator();
    await openTasks(home, page);
    const rows = await page.locator(".row").evaluateAll((rows) =>
      rows.map((row) => {
        const text = (part: string) => row.querySelector(part)?.textContent.trim();
        const depth = row.closest("li")?.dataset["depth"];
        return [row.id, depth, text(".tag"), text(".detail"), text(".worker")].join("|");
      }),
    );
    expect(rows).toEqual([
      "task-3|0|Complete||",
      "task-4|1|In progress|Investigate|ada",
      "task-5|2|Blocked|after #4|",
      "task-6|3|Blocked|after #4, #5|",
      "task-7|0|Waiting for you|review first|shop-1",
      "task-10|1|Blocked|after #7|",
      "task-8|0|Waiting for you|stuck, has a question|shop-2",
      "task-9|0|In progress|Checks, round 1|shop-3",
      "task-11|0|Ready|for any shop Worker|",
      "task-12|0|Cancelled||",
      "task-13|1|Blocked|by cancelled #12|",
    ]);
    for (const [filter, tasks] of [
      ["Waiting for you 2", ["task-7", "task-8"]],
      ["In progress 2", ["task-4", "task-9"]],
      ["Ready 1", ["task-11"]],
      ["Blocked 4", ["task-5", "task-6", "task-10", "task-13"]],
      ["Complete 2", ["task-3"]],
    ] as const) {
      const link = page.getByRole("link", { name: filter });
      await link.click();
      await expect(link).toHaveAttribute("aria-current", "true");
      const ids = page.locator(".row").evaluateAll((rows) => rows.map((row) => row.id));
      expect(await ids).toEqual(tasks);
    }
    await expect(fold(page)).toHaveText("1 Task ended more than 14 days ago");
  });

  test("the panel is always there and says a Worker's words only as that Worker's", async ({ home, page }) => {
    const { url } = await home.startCoordinator();
    await openTasks(home, page);
    const box = await panel(page).boundingBox();
    expect(box?.width).toBeCloseTo(1280 * 0.4, 0);
    const written = /written by a worker|named-by-a-worker/i;
    for (let task = 1; task <= 13; task += 1) {
      await openLive(page, `${url}/tasks?unfolded=1&task=${task.toString()}`);
      await expect(panel(page).getByRole("heading", { name: "History" })).toBeVisible();
      const attachments = page.locator("#attachments");
      if (await attachments.isVisible()) await expect(attachments).toContainText("by Worker");
      if (await page.locator("table.changes").isVisible()) {
        await expect(panel(page)).toContainText("the own account of Worker shop-");
      }
      const causes = page.locator(".causes");
      if (await causes.isVisible()) {
        await expect(causes).toContainText("said by Worker shop-1");
        await expect(causes.locator("[data-untrusted]")).toHaveText([
          "Written by a Worker",
          "Written by a Worker",
        ]);
      }
      const heldUp = page.locator("#held-up");
      if (await heldUp.isVisible()) await expect(heldUp).toContainText("Worker shop-2 wrote at");
      const decision = page.locator("#decision");
      if (await decision.locator(".covered").isVisible()) {
        await expect(decision).toContainText("as Worker shop-1 reports it");
      }
      const rest = await page.evaluate(() => {
        const copy = document.documentElement.cloneNode(true) as HTMLElement;
        const marked = copy.querySelectorAll(
          "#attachments, table.changes, .causes, #decision, #held-up .said",
        );
        for (const part of marked) part.remove();
        return copy.outerHTML;
      });
      expect(rest).not.toMatch(written);
    }
    expect(await home.brig("task", "show", "9")).toMatch(written);
  });

  test("a live update keeps the picked Task, the filter, the fold, the scroll and the focus", async ({
    home,
    page,
  }) => {
    const { url } = await home.startCoordinator();
    await openTasks(home, page);
    await page.setViewportSize({ width: 1280, height: 300 });
    await openLive(page, `${url}/tasks?task=2&unfolded=1`);
    await row(page, 11).focus();
    const scroll = await listScroll(page);
    expect(scroll).toBeGreaterThan(0);
    const loads = countLoads(page);

    await home.brig("task", "edit", "13", "--title", "Translate it");
    await expect(row(page, 13)).toContainText("Translate it");
    await home.brig("project", "rename", "research", "queues");
    await expect(page.getByRole("heading", { name: "queues" })).toBeAttached();

    expect(await listScroll(page)).toBe(scroll);
    await expect(row(page, 11)).toBeFocused();
    await expect(fold(page)).toHaveAttribute("aria-expanded", "true");
    await expect(row(page, 2)).toHaveAttribute("aria-current", "true");
    await expect(panel(page)).toContainText("Task 2 in queues");
    expect(page.url()).toBe(`${url}/tasks?task=2&unfolded=1`);
    expect(loads()).toBe(0);
  });

  test("a focused Task that leaves the list leaves the focus on its Project's name", async ({
    home,
    page,
  }) => {
    const { url } = await home.startCoordinator();
    await openTasks(home, page);
    await openLive(page, `${url}/tasks?filter=blocked`);
    await row(page, 10).focus();
    await home.brig("task", "cancel", "10");
    await expect(row(page, 10)).toHaveCount(0);
    await expect(page.getByRole("heading", { name: "shop" })).toBeFocused();
    await row(page, 13).focus();
    await home.brig("task", "cancel", "13");
    await expect(page.locator("main")).toBeFocused();
  });

  test("a live update keeps the filter", async ({ home, page }) => {
    const { url } = await home.startCoordinator();
    await openTasks(home, page);
    await openLive(page, `${url}/tasks?filter=ready&task=11`);
    await expect(page.locator(".row")).toHaveCount(1);
    await home.brig("task", "cancel", "11", "--reason", "Not worth it");
    await expect(page.locator(".row")).toHaveCount(0);
    await expect(page.getByText("No Task matches this filter.")).toBeVisible();
    await expect(page.getByRole("link", { name: "Ready 0" })).toHaveAttribute(
      "aria-current",
      "true",
    );
    await expect(panel(page)).toContainText("Cancelled: Not worth it");
    await expect(panel(page)).toContainText("through the socket");
  });

  test("a Task folds away as time passes", async ({ home, page }) => {
    const coordinator = await home.startCoordinatorWithSetClock();
    await openTasks(home, page);
    await openLive(page, `${coordinator.url}/tasks`);
    await expect(row(page, 3)).toBeVisible();
    await expect(fold(page)).toHaveText("2 Tasks ended more than 14 days ago");
    coordinator.moveClock(5 * DAY);
    await expect(row(page, 3)).toHaveCount(0);
    await expect(row(page, 12)).toHaveCount(0);
    await expect(fold(page)).toHaveText([
      "3 Tasks ended more than 14 days ago",
      "1 Task ended more than 14 days ago",
    ]);
    await expect(row(page, 4).locator("..")).toHaveAttribute("data-depth", "0");
    await expect(page.getByRole("link", { name: "All 13" })).toBeVisible();
    const listed = await home.brig("task", "list");
    const ids = listed.split("\n").flatMap((line) => /^ *(\d+) /.exec(line)?.[1] ?? []);
    const rows = page.locator(".row").evaluateAll((rows) => rows.map((row) => row.id.slice(5)));
    expect((await rows).sort()).toEqual(ids.sort());
  });

  test("the board is used from the keyboard", async ({ home, page }) => {
    const { url } = await home.startCoordinator();
    await openTasks(home, page);
    await openLive(page, `${url}/tasks`);
    const loads = countLoads(page);

    await fold(page).focus();
    await page.keyboard.press("Enter");
    await expect(fold(page)).toHaveAttribute("aria-expanded", "true");
    await expect(fold(page)).toBeFocused();
    await page.keyboard.press("Tab");
    await expect(row(page, 1)).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(panel(page)).toBeFocused();
    await expect(panel(page)).toContainText("Measure how many webhooks fail");
    await page.keyboard.press("Tab");
    await expect(page.getByRole("link", { name: "Close" })).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(panel(page)).toContainText("Pick a Task to see it here.");
    await expect(row(page, 1)).toBeFocused();
    await page.keyboard.press("Shift+Tab");
    await page.keyboard.press("Enter");
    await expect(row(page, 1)).toHaveCount(0);
    await expect(fold(page)).toBeFocused();

    await page.goBack();
    await expect(row(page, 1)).toBeVisible();
    expect(loads()).toBe(0);
  });

  test("picking a Task leaves the list where it was", async ({ home, page }) => {
    const { url } = await home.startCoordinator();
    await openTasks(home, page);
    await page.setViewportSize({ width: 1280, height: 300 });
    await openLive(page, `${url}/tasks`);
    await row(page, 11).focus();
    const scroll = await listScroll(page);
    expect(scroll).toBeGreaterThan(0);
    await page.keyboard.press("Enter");
    await expect(panel(page)).toContainText("Shrink the bundle");
    expect(await listScroll(page)).toBe(scroll);
  });

  test("the panel leads to the Tasks it names", async ({ home, page }) => {
    const { url } = await home.startCoordinator();
    await openTasks(home, page);
    await page.goto(`${url}/tasks?task=4`);
    const link = (name: string) => panel(page).getByRole("link", { name });
    await expect(link("#1 Measure how many webhooks fail")).toBeVisible();
    await expect(link("#6 Write up the choice")).toBeVisible();
    await link("#5 Prototype the chosen queue").click();
    await expect(panel(page)).toContainText("Task 5 in research");
    await expect(panel(page)).toContainText("In progress: Investigate");
  });

  test("in a narrow window the picked Task takes the place of the list", async ({ home, page }) => {
    await page.setViewportSize({ width: 600, height: 700 });
    await home.startCoordinator();
    await openTasks(home, page);
    await expect(panel(page)).toBeHidden();
    await row(page, 11).click();
    await expect(panel(page)).toBeVisible();
    await expect(page.locator("main")).toBeHidden();
    await page.getByRole("link", { name: "Close" }).click();
    await expect(row(page, 11)).toBeInViewport();
    await expect(row(page, 11)).toBeFocused();
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(overflow).toBe(0);
  });

  test("a lost connection keeps what is shown, and what was missed comes with it back", async ({
    home,
    page,
  }) => {
    const first = await home.startCoordinator();
    await openTasks(home, page);
    await openLive(page, `${first.url}/tasks?task=10&unfolded=1`);
    await first.kill();
    const banner = page.getByRole("alert");
    await expect(banner).toBeVisible();
    await row(page, 11).click();
    await page.getByRole("link", { name: "Ready 1" }).click();
    await page.getByRole("link", { name: "All Tasks" }).click();
    await expect(panel(page)).toContainText("Alert when a webhook gives up");
    await expect(page.locator(".row")).toHaveCount(13);

    const { port } = new URL(first.url);
    await writeFile(join(home.path, "config.toml"), `board_port = ${port}`);
    await home.startCoordinator();
    await home.brig("task", "edit", "10", "--title", "Say when it gives up");
    await expect(banner).toBeHidden({ timeout: 20_000 });
    await expect(row(page, 10)).toContainText("Say when it gives up");
    await expect(panel(page)).toContainText("Say when it gives up");
    await expect(fold(page)).toHaveAttribute("aria-expanded", "true");
    await row(page, 11).click();
    await expect(panel(page)).toContainText("Shrink the bundle");
  });

  test("going back while the connection is lost waits until it is there again", async ({
    home,
    page,
  }) => {
    let isCut = false;
    const cut: (() => Promise<void>)[] = [];
    await page.routeWebSocket(/./, (socket) => {
      if (isCut) void socket.close();
      else {
        socket.connectToServer();
        cut.push(() => socket.close());
      }
    });
    const first = await home.startCoordinator();
    await openTasks(home, page);
    const loads = countLoads(page);
    await row(page, 10).click();
    await expect(panel(page)).toContainText("Alert when a webhook gives up");
    await row(page, 11).click();
    await expect(panel(page)).toContainText("Shrink the bundle");
    const banner = page.getByRole("alert");

    isCut = true;
    for (const close of cut) await close();
    await expect(banner).toBeVisible();
    await first.kill();
    await page.goBack();
    await expect(page).toHaveURL(/task=10/);
    await setTimeout(300);
    await expect(banner).toBeVisible();
    await expect(panel(page)).toContainText("Shrink the bundle");

    const { port } = new URL(first.url);
    await writeFile(join(home.path, "config.toml"), `board_port = ${port}`);
    await home.startCoordinator();
    await page.goBack();
    await expect(page).toHaveURL(/tasks$/);
    await page.goForward();
    await setTimeout(300);
    await expect(banner).toBeVisible();
    await expect(panel(page)).toContainText("Shrink the bundle");

    isCut = false;
    await expect(banner).toBeHidden({ timeout: 20_000 });
    await expect(panel(page)).toContainText("Alert when a webhook gives up");
    await page.goForward();
    await expect(panel(page)).toContainText("Shrink the bundle");
    await row(page, 8).click();
    await expect(panel(page)).toContainText("Drop the CSV importer");
    expect(loads()).toBe(0);
  });

  test("the panel starts at the top for another Task and stays put for the same one", async ({
    home,
    page,
  }) => {
    const { url } = await home.startCoordinator();
    await openTasks(home, page);
    await page.setViewportSize({ width: 1280, height: 300 });
    await openLive(page, `${url}/tasks?task=10`);
    const scrollToTheEnd = () =>
      panel(page).evaluate((panel) => {
        panel.scrollTop = panel.scrollHeight;
        return panel.scrollTop;
      });
    const scroll = () => panel(page).evaluate((panel) => panel.scrollTop);

    const end = await scrollToTheEnd();
    expect(end).toBeGreaterThan(0);
    await home.brig("task", "edit", "10", "--title", "Say when it gives up");
    await expect(panel(page)).toContainText("Say when it gives up");
    expect(await scroll()).toBe(end);
    await row(page, 11).click();
    await expect(panel(page)).toContainText("Shrink the bundle");
    await expect.poll(scroll).toBe(0);
    await scrollToTheEnd();
    await page.goBack();
    await expect(panel(page)).toContainText("Say when it gives up");
    await expect.poll(scroll).toBe(0);
  });

  test("a title can be read in a window of any width", async ({ home, page }) => {
    const { url } = await home.startCoordinator();
    await openTasks(home, page);
    await page.goto(`${url}/tasks?unfolded=1`);
    for (const width of [390, 600, 900, 901, 960, 1024, 1100, 1200, 1240, 1280, 1920]) {
      await page.setViewportSize({ width, height: 800 });
      const widths = await page.locator(".row .title").evaluateAll((titles) =>
        titles.map((title) => {
          const { paddingLeft } = getComputedStyle(title);
          return title.clientWidth - Number.parseFloat(paddingLeft);
        }),
      );
      expect(widths).toHaveLength(13);
      expect(Math.min(...widths), `in ${width.toString()}px`).toBeGreaterThanOrEqual(100);
    }
  });

  test("closing a Task that is not in the list leaves the focus near where it is", async ({
    home,
    page,
  }) => {
    const { url } = await home.startCoordinator();
    await openTasks(home, page);
    const close = page.getByRole("link", { name: "Close" });
    await openLive(page, `${url}/tasks?task=1`);
    await close.click();
    await expect(fold(page)).toBeFocused();
    await expect(fold(page)).toHaveAttribute("aria-expanded", "false");
    for (const task of ["8", "1", "99"]) {
      await openLive(page, `${url}/tasks?filter=ready&task=${task}`);
      await close.click();
      await expect(page.getByRole("link", { name: "Ready 1" })).toBeFocused();
    }
  });
});
