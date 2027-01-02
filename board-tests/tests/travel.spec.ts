import type { Locator, Page, WebSocketRoute } from "@playwright/test";

import { expect, type Home, openLive, test } from "./coordinator.ts";
import { at, panel, postsOf, said } from "./verdicts.ts";

const ALERT = "Alert when a webhook gives up";
const SHRINK = "Shrink the bundle";
const IMPORTER = "Drop the CSV importer";

const row = (page: Page, task: number): Locator => page.locator(`#task-${task.toString()}`);
const filter = (page: Page, name: RegExp): Locator => page.locator("main").getByRole("link", { name });
const banner = (page: Page): Locator => page.locator("#lost-connection");

interface Line {
  readonly cut: () => Promise<void>;
  readonly mend: () => void;
  readonly hold: () => void;
  readonly holdOpening: () => void;
  readonly letGo: () => void;
  readonly fail: (path: string, frame: object) => void;
  readonly asked: () => number;
  readonly drawn: () => number;
}

async function lineOf(page: Page): Promise<Line> {
  const open = new Set<WebSocketRoute>();
  const held: (() => void)[] = [];
  let isCut = false;
  let isHeld = false;
  let isOpeningHeld = false;
  let asked = 0;
  let drawn = 0;
  let failing: { readonly path: string; readonly frame: object } | undefined;
  await page.routeWebSocket(/./, async (socket) => {
    if (isCut) {
      void socket.close();
      return;
    }
    if (isOpeningHeld) await new Promise<void>((resolve) => held.push(resolve));
    open.add(socket);
    const server = socket.connectToServer();
    socket.onMessage((message) => {
      asked += 1;
      const { run, path } = JSON.parse(message.toString()) as { run?: number; path?: string };
      if (path !== undefined && path === failing?.path) {
        socket.send(JSON.stringify({ run, frame: failing.frame }));
      } else server.send(message);
    });
    server.onMessage((message) => {
      if (isHeld) held.push(() => { socket.send(message); });
      else socket.send(message);
      if (message.toString().includes('"t":"snapshot"')) drawn += 1;
    });
  });
  return {
    cut: async () => {
      isCut = true;
      for (const socket of open) await socket.close();
      open.clear();
      await expect(banner(page)).toBeVisible();
    },
    mend: () => (isCut = false),
    hold: () => (isHeld = true),
    holdOpening: () => (isOpeningHeld = true),
    letGo: () => {
      isHeld = false;
      isOpeningHeld = false;
      for (const go of held.splice(0)) go();
    },
    fail: (path, frame) => (failing = { path, frame }),
    asked: () => asked,
    drawn: () => drawn,
  };
}

async function slowly(
  page: Page,
  asked: string | RegExp,
): Promise<{ readonly isAsked: () => boolean; readonly letGo: () => void }> {
  const held: (() => void)[] = [];
  let isHeld = true;
  await page.route(
    asked instanceof RegExp ? asked : (url) => url.search === asked,
    async (route) => {
      if (isHeld) await new Promise<void>((resolve) => held.push(resolve));
      await route.continue().catch(() => undefined);
    },
  );
  return {
    isAsked: () => held.length > 0,
    letGo: () => {
      isHeld = false;
      for (const go of held.splice(0)) go();
    },
  };
}

async function picksTwo(home: Home, page: Page): Promise<string> {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, `${url}/tasks`);
  await row(page, 10).click();
  await expect(panel(page)).toContainText(ALERT);
  await row(page, 11).click();
  await expect(panel(page)).toContainText(SHRINK);
  return url;
}

async function expectShown(page: Page, task: number, title: string): Promise<void> {
  await expect(page).toHaveURL(new RegExp(`[?&]task=${task.toString()}\\b`));
  await expect(panel(page)).toContainText(title);
  await expect(row(page, task)).toHaveAttribute("aria-current", "true");
}

test.describe("the panel shows the Task that the address names", () => {
  test.use({ scenario: "all-tasks" });

  test("after going forward while the board catches up", async ({ home, page }) => {
    const line = await lineOf(page);
    await picksTwo(home, page);
    await line.cut();
    await page.goBack();
    const answer = await slowly(page, "?task=10");
    line.mend();
    await expect(banner(page)).toBeHidden({ timeout: 20_000 });
    await expect.poll(answer.isAsked).toBe(true);
    await page.goForward();
    answer.letGo();
    await expectShown(page, 11, SHRINK);
    await home.brig("task", "edit", "11", "--title", "Halve the bundle");
    await expectShown(page, 11, "Halve the bundle");
    await page.goBack();
    await expectShown(page, 10, ALERT);
  });

  test("after going forward before the board draws again", async ({ home, page }) => {
    const line = await lineOf(page);
    await picksTwo(home, page);
    await line.cut();
    await page.goBack();
    const before = line.asked();
    line.hold();
    line.mend();
    await expect.poll(line.asked, { timeout: 20_000 }).toBeGreaterThan(before);
    await page.goForward();
    line.letGo();
    await expect(banner(page)).toBeHidden();
    await expectShown(page, 11, SHRINK);
  });

  test("after going back and forward before a page is connected", async ({ home, page }) => {
    await picksTwo(home, page);
    const line = await lineOf(page);
    line.holdOpening();
    await page.reload();
    const answer = await slowly(page, "?task=10");
    await page.goBack();
    await expect.poll(answer.isAsked).toBe(true);
    line.letGo();
    await expect.poll(line.drawn).toBeGreaterThan(0);
    await page.goForward();
    answer.letGo();
    await home.brig("task", "edit", "11", "--title", "Halve the bundle");
    await expectShown(page, 11, "Halve the bundle");
  });

  for (const script of ["lost-connection", "topcoat"]) {
    test(`after going back in a reload before ${script}.js runs`, async ({ home, page }) => {
      await picksTwo(home, page);
      const loaded = await slowly(page, new RegExp(`/${script}-[0-9a-f]+\\.js$`));
      await page.evaluate(() => {
        setTimeout(() => {
          location.reload();
        });
      });
      await expect.poll(loaded.isAsked).toBe(true);
      await page.evaluate(() => {
        history.back();
      });
      await expect(page).toHaveURL(/task=10/);
      loaded.letGo();
      await expectShown(page, 10, ALERT);
      await home.brig("task", "edit", "10", "--title", "Say when it gives up");
      await expectShown(page, 10, "Say when it gives up");
      await page.goForward();
      await expectShown(page, 11, SHRINK);
    });
  }

  for (const frame of [
    { t: "error", status: 500 },
    { t: "redirect", location: "/tasks?task=8" },
  ]) {
    test(`after going back from a page that answers with ${frame.t} later`, async ({ home, page }) => {
      const line = await lineOf(page);
      await picksTwo(home, page);
      await line.cut();
      await page.goBack();
      line.fail("/tasks?task=11", frame);
      line.mend();
      await expect(banner(page)).toBeHidden({ timeout: 20_000 });
      await expectShown(page, 10, ALERT);
      await row(page, 8).click();
      await expectShown(page, 8, IMPORTER);
    });
  }

  test("and the list the filter, after going forward while the board catches up", async ({
    home,
    page,
  }) => {
    const line = await lineOf(page);
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, `${url}/tasks?task=10`);
    const isShown = async (name: RegExp, rows: number): Promise<void> => {
      await expect(filter(page, name)).toHaveAttribute("aria-current", "true");
      await expect(page.locator(".row")).toHaveCount(rows);
    };
    await filter(page, /^Ready/).click();
    await isShown(/^Ready/, 1);
    await filter(page, /^All/).click();
    await isShown(/^All/, 11);
    await line.cut();
    await page.goBack();
    const answer = await slowly(page, "?filter=ready&task=10");
    line.mend();
    await expect.poll(answer.isAsked, { timeout: 20_000 }).toBe(true);
    await page.goForward();
    answer.letGo();
    await expect(page).toHaveURL(/\/tasks\?task=10#filter-all$/);
    await isShown(/^All/, 11);
  });
});

test.describe("where the Operator goes while the board catches up", () => {
  test.use({ scenario: "all-tasks" });

  test("a click while the board catches up is followed", async ({ home, page }) => {
    const line = await lineOf(page);
    await picksTwo(home, page);
    await line.cut();
    await page.goBack();
    const answer = await slowly(page, "?task=10");
    line.mend();
    await expect.poll(answer.isAsked, { timeout: 20_000 }).toBe(true);
    await row(page, 8).click();
    await expectShown(page, 8, IMPORTER);
    answer.letGo();
    await page.goBack();
    await expectShown(page, 10, ALERT);
    await page.goForward();
    await expectShown(page, 8, IMPORTER);
  });

  test("going forward in a second loss is followed", async ({ home, page }) => {
    const line = await lineOf(page);
    await picksTwo(home, page);
    await line.cut();
    await page.goBack();
    const answer = await slowly(page, "?task=10");
    line.mend();
    await expect.poll(answer.isAsked, { timeout: 20_000 }).toBe(true);
    await line.cut();
    await page.goForward();
    line.mend();
    await expect(banner(page)).toBeHidden({ timeout: 20_000 });
    answer.letGo();
    await expectShown(page, 11, SHRINK);
    await page.goBack();
    await expectShown(page, 10, ALERT);
  });
});

test.describe("with Verdicts", () => {
  test.use({ scenario: "verdicts" });

  test("going back to a box while the connection is lost leaves it shut", async ({ home, page }) => {
    const line = await lineOf(page);
    const posts = postsOf(page);
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, at(url, 2));
    await page.getByRole("link", { name: /^Approve\u2026/ }).click();
    const box = page.locator("form[data-box]");
    await expect(box).toHaveAttribute("data-opened");
    await box.getByRole("link").click();
    await expect(box).toHaveCount(0);
    await line.cut();
    await page.goBack();
    await expect(page).toHaveURL(/approve=/);
    await panel(page).locator("button[data-copies]").first().click();
    await expect(said(page)).not.toBeEmpty();
    line.mend();
    await expect(banner(page)).toBeHidden({ timeout: 20_000 });
    await expect(box).toBeVisible();
    await box.getByRole("button", { name: /^Approve/ }).click({ force: true });
    await expect(said(page)).toContainText("this box was not opened by a press in this page");
    await expect(box).not.toHaveAttribute("data-opened");
    expect(posts).toEqual([]);
  });
  test("going back and forward while the connection is lost shuts a box", async ({ home, page }) => {
    const line = await lineOf(page);
    const posts = postsOf(page);
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, at(url, 2));
    await page.getByRole("link", { name: /^Approve\u2026/ }).click();
    const box = page.locator("form[data-box]");
    const button = box.getByRole("button", { name: /^Approve/ });
    await expect(button).toHaveAttribute("aria-disabled", "false");
    await line.cut();
    await page.goBack();
    await expect(page).not.toHaveURL(/approve=/);
    await page.goForward();
    await expect(page).toHaveURL(/approve=/);
    line.mend();
    await expect(banner(page)).toBeHidden({ timeout: 20_000 });
    await expect(box).not.toHaveAttribute("data-opened");
    await button.click({ force: true });
    await expect(said(page)).toContainText("this box was not opened by a press in this page");
    expect(posts).toEqual([]);
  });
});
