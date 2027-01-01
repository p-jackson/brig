import { writeFile } from "node:fs/promises";
import { join } from "node:path";

import type { Locator, Page } from "@playwright/test";

import { expect, expectSeen, type Home, openLive, test } from "./coordinator.ts";

const card = (page: Page, task: number): Locator => page.locator(`#task-${task.toString()}`);
const column = (page: Page, task: number): Locator =>
  page.locator(".column", { has: card(page, task) });
const panel = (page: Page): Locator => page.getByRole("complementary", { name: "Picked Task" });
const counts = (page: Page): Locator => page.locator("#counts");
const scrollOf = (page: Page): Promise<number> =>
  page.locator("main").evaluate((main) => main.scrollTop);

async function plans(home: Home, worker: string, task: number, ...keys: string[]): Promise<void> {
  const plan = await home.attach(task, "plan", "- A plan", worker);
  const file = join(home.path, "plan.toml");
  const tables = keys.map((key) => `[[change]]\nkey = "${key}"\nrisk = "low"\ninterface = false\n`);
  await writeFile(file, tables.join("\n"));
  await home.work(worker, "plan", "--task", task.toString(), "--plan", plan.toString(), file);
}

async function reports(home: Home, worker: string, task: number): Promise<void> {
  const report = await home.attach(task, "report", "- A report", worker);
  await home.work(worker, "report", "--task", task.toString(), "--report", report.toString());
}

test("with no Tasks the first view says how to add one", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  expect(page.url()).toBe(`${url}/in-progress`);
  await expect(page.getByText("There are no Tasks yet.")).toBeVisible();
  await expect(page.locator(".heads")).toHaveCount(0);
  await expect(counts(page)).toHaveText("Nothing is waiting for you No Worker is free");
});

test.describe("with a card in every column", () => {
  test.use({ scenario: "in-progress" });

  test("each card is under the Stage it shows, and says how far it is", async ({ home, page }) => {
    await home.startCoordinator();
    await home.signIn(page);
    const cards = await page.locator(".card").evaluateAll((cards) =>
      cards.map((card) => {
        const text = (part: string) =>
          card.querySelector(part)?.textContent.replace(/\s+/g, " ").trim() ?? "";
        const name = card.closest(".column")?.querySelector("h3")?.textContent;
        return [card.id, name, text(".place"), text(".marks")].join("|");
      }),
    );
    expect(cards).toEqual([
      "task-2|Implement|Investigate|",
      "task-3|Plan||",
      "task-4|Implement|Change csv-importer|",
      "task-5|Checks and Self-review|Change cart-bundle, round 1|checks not passed",
      "task-10|Checks and Self-review|Verdict|checks passed code passed",
      "task-6|Waiting for you||checks not passed code not done security passed",
      "task-9|Opening||checks none found code passed interface could not run",
    ]);
    await expect(card(page, 6)).toContainText("Review first: a Change is not through");
    await expect(card(page, 6)).toContainText("Holds up #7, #8");
    for (const [words, isSeen] of [
      ["checks none found", true],
      ["interface could not run", true],
      ["code passed", false],
    ] as const) {
      const mark = card(page, 9).locator(".marks > span", { hasText: words });
      await expect(mark.locator(".said")).toHaveCount(isSeen ? 1 : 0);
    }
    await expect(card(page, 6)).toContainText("#6 \u00b7 shop-4 \u00b7 ada/shop#12");
    const docs = page.locator(".project", { hasText: "docs" });
    await expect(docs).toContainText("Nothing in progress.");
    await expect(docs.locator(".column")).toHaveCount(0);
    await expect(counts(page)).toHaveText("1 waiting for you Free: grace");
    expect(await page.content()).not.toMatch(/written by a worker/i);
  });

  test("a card moves as its Worker's Moves are accepted", async ({ home, page }) => {
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, url);
    let loads = 0;
    page.on("load", () => (loads += 1));

    await expect(column(page, 3)).toHaveAttribute("data-column", "plan");
    await plans(home, "shop-1", 3, "saved-carts");
    await expect(column(page, 3)).toHaveAttribute("data-column", "implement");
    await expect(card(page, 3)).toContainText("Change saved-carts");
    await expect(page.locator(".card")).toHaveCount(7);

    await reports(home, "ada", 2);
    await expect(card(page, 2)).toHaveCount(0);
    const research = page.locator(".project", { hasText: "research" });
    await expect(research).toContainText("0 ready, 0 blocked, 2 complete");
    await expect(research).toContainText("Nothing in progress.");
    await expect(counts(page)).toContainText("Free: ada, grace");

    await home.brig("task", "cancel", "6", "--reason", "Not worth it");
    await expect(card(page, 6)).toHaveCount(0);
    await expect(counts(page)).toContainText("Nothing is waiting for you");
    await expect(counts(page)).toContainText("Free: ada, grace, shop-4");
    expect(loads).toBe(0);
  });

  test("the counts are live in the list of Tasks, and lead to those that wait", async ({
    home,
    page,
  }) => {
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, `${url}/tasks`);
    await reports(home, "ada", 2);
    await expect(counts(page)).toHaveText("1 waiting for you Free: ada, grace");
    await home.work("shop-3", "stuck", "--task", "5", "--reason", "Which one?");
    await expect(counts(page)).toContainText("2 waiting for you");
    await page.getByRole("link", { name: "2 waiting for you" }).click();
    await expect(page.locator(".row")).toHaveCount(2);
    await expect(page.getByRole("link", { name: "Waiting for you 2" })).toBeFocused();
  });

  for (const [way, task, key] of [
    ["to a later column", 3, "saved-carts"],
    ["out of a column with another card", 10, "another"],
  ] as const) {
    test(`a card that moves ${way} keeps the focus, the scroll and the panel`, async ({
      home,
      page,
    }) => {
      const { url } = await home.startCoordinator();
      await home.signIn(page);
      await page.setViewportSize({ width: 1280, height: 400 });
      await openLive(page, `${url}/in-progress?task=${task.toString()}`);
      await card(page, task).evaluate((card) => {
        card.focus({ preventScroll: true });
      });
      await page.locator("main").evaluate((main) => {
        main.scrollTop = 100;
      });
      const was = await column(page, task).getAttribute("data-column");
      await plans(home, task === 3 ? "shop-1" : "shop-6", task, key);
      await expect(card(page, task)).toContainText(`Change ${key}`);
      await expect(column(page, task)).toHaveAttribute("data-column", "implement");
      expect(was).not.toBe("implement");
      await expect(card(page, task)).toBeFocused();
      expect(await scrollOf(page)).toBe(100);
      await expect(card(page, task)).toHaveAttribute("aria-current", "true");
      await expect(panel(page)).toContainText("In progress: Implement");
    });
  }

  test("picking a card opens the panel, and closing it leads back to the card", async ({
    home,
    page,
  }) => {
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, url);
    const close = page.getByRole("link", { name: "Close" });
    await card(page, 6).focus();
    await page.keyboard.press("Enter");
    await expect(panel(page)).toBeFocused();
    await expect(panel(page)).toContainText("Task 6 in shop");
    await expect(card(page, 6)).toBeVisible();
    await panel(page).getByRole("link", { name: "#7 Alert when a webhook gives up" }).click();
    await expect(page).toHaveURL(`${url}/in-progress?task=7#panel`);
    await close.click();
    const shop = page.getByRole("link", { name: "0 ready, 2 blocked, 0 complete" });
    await expect(shop).toBeFocused();
    await card(page, 6).click();
    await close.click();
    await expect(page).toHaveURL(`${url}/in-progress#task-6`);
    await expect(card(page, 6)).toBeFocused();
    await openLive(page, `${url}/in-progress?task=99`);
    await close.click();
    await expect(page.getByRole("link", { name: "In progress" })).toBeFocused();
  });

  test("what has the focus after a close is not behind the names of the columns", async ({
    home,
    page,
  }) => {
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await page.setViewportSize({ width: 1280, height: 400 });
    for (const [task, focused] of [
      [7, "counts-3"],
      [3, "task-3"],
    ] as const) {
      await openLive(page, `${url}/in-progress?task=${task.toString()}`);
      await page.locator("main").evaluate((main) => {
        main.scrollTop = main.scrollHeight;
      });
      await page.getByRole("link", { name: "Close" }).click();
      const link = page.locator(`#${focused}`);
      await expect(link).toBeFocused();
      await expectSeen(link);
    }
  });

  test("a focused card that goes away leaves the focus on its Project's name", async ({
    home,
    page,
  }) => {
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await page.setViewportSize({ width: 1280, height: 400 });
    await openLive(page, url);
    await page.locator("main").evaluate((main) => {
      main.scrollTop = 100;
    });
    const name = (project: string) => page.getByRole("heading", { name: project });
    for (const [task, project] of [
      [5, "shop"],
      [6, "shop"],
      [2, "research"],
    ] as const) {
      await card(page, task).evaluate((card) => {
        card.focus({ preventScroll: true });
      });
      await home.brig("task", "cancel", task.toString());
      await expect(card(page, task)).toHaveCount(0);
      await expect(name(project)).toBeFocused();
      expect(await scrollOf(page)).toBe(100);
    }
    await page.keyboard.press("Tab");
    await expect(page.getByRole("link", { name: "0 ready, 0 blocked, 1 complete" })).toBeFocused();
  });

  test("a card that is sent back is in Implement at once, and has no marks", async ({
    home,
    page,
  }) => {
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, url);
    await home.brig("task", "send-back", "6", "--message", "- Try again");
    await expect(column(page, 6)).toHaveAttribute("data-column", "implement");
    await expect(card(page, 6)).toContainText("Sent back");
    await expect(card(page, 6).locator(".marks")).toHaveCount(0);
    await expect(counts(page)).toContainText("Nothing is waiting for you");
  });

  test("the counts of a Project lead to its Tasks in the list", async ({ home, page }) => {
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await page.setViewportSize({ width: 1280, height: 300 });
    await openLive(page, `${url}/in-progress?task=6`);
    await page.getByRole("link", { name: "0 ready, 2 blocked, 0 complete" }).click();
    await expect(page.locator("h1")).toHaveText("All Tasks");
    await expect(page.getByRole("heading", { name: "shop" })).toBeInViewport();
    await expect(panel(page)).toContainText("Task 6 in shop");
  });

  test("a lost connection keeps the cards, and they move once it is back", async ({
    home,
    page,
  }) => {
    const first = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, first.url);
    await first.kill();
    const banner = page.getByRole("alert");
    await expect(banner).toBeVisible();
    await card(page, 6).click();
    await expect(panel(page)).toContainText("Pick a Task to see it here.");
    await expect(page.locator(".card")).toHaveCount(7);
    const { port } = new URL(first.url);
    await writeFile(join(home.path, "config.toml"), `board_port = ${port}`);
    await home.startCoordinator();
    await home.brig("task", "release", "3");
    await expect(banner).toBeHidden({ timeout: 20_000 });
    await expect(card(page, 3)).toHaveCount(0);
    await expect(counts(page)).toContainText("shop-1");
    await card(page, 6).click();
    await expect(panel(page)).toContainText("Task 6 in shop");
  });

  test("the cards fit a window of any width", async ({ home, page }) => {
    await home.startCoordinator();
    await home.signIn(page);
    for (const width of [320, 390, 700, 900, 901, 1100, 1240, 1280, 1920]) {
      await page.setViewportSize({ width, height: 800 });
      const widths = await page.locator(".card .title").evaluateAll((titles) =>
        titles.map((title) => title.clientWidth),
      );
      expect(Math.min(...widths), `in ${width.toString()}px`).toBeGreaterThanOrEqual(90);
      const overflow = await page.locator("main").evaluate((main) => [
        main.scrollWidth - main.clientWidth,
        document.documentElement.scrollWidth - document.documentElement.clientWidth,
      ]);
      expect(overflow, `in ${width.toString()}px`).toEqual([0, 0]);
    }
    await page.setViewportSize({ width: 600, height: 700 });
    await expect(page.locator(".heads")).toBeHidden();
    await expect(page.getByRole("heading", { name: "Waiting for you" })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Plan" })).toHaveCount(1);
  });

  test("the columns keep their names at the top as the cards scroll", async ({ home, page }) => {
    await home.startCoordinator();
    await home.signIn(page);
    await page.setViewportSize({ width: 1280, height: 400 });
    await card(page, 10).scrollIntoViewIfNeeded();
    expect(await scrollOf(page)).toBeGreaterThan(0);
    await expect(page.locator(".heads")).toBeInViewport({ ratio: 1 });
  });
});

test.describe("with Tasks that folded away and a stuck Worker", () => {
  test.use({ scenario: "all-tasks" });

  test("the counts agree with the list of Tasks", async ({ home, page }) => {
    await home.startCoordinator();
    await home.signIn(page);
    const research = page.locator(".project", { hasText: "research" });
    await expect(research).toContainText("0 ready, 2 blocked, 2 complete");
    const shop = page.locator(".project", { hasText: "shop" });
    await expect(shop).toContainText("1 ready, 2 blocked, 0 complete");
    await expect(column(page, 8)).toHaveAttribute("data-column", "waiting");
    await expect(page.locator(".card")).toHaveCount(4);
    await expect(counts(page)).toContainText("2 waiting for you");
    await expect(page.locator("[data-column=waiting] .card")).toHaveCount(2);
    await page.getByRole("link", { name: "2 waiting for you" }).click();
    await expect(page.locator(".row")).toHaveCount(2);
  });
});
