import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { setTimeout } from "node:timers/promises";

import type { Page } from "@playwright/test";

import { expect, openLive, test } from "./coordinator.ts";

async function expectSignedOut(page: Page): Promise<void> {
  await expect(page.locator("body")).toHaveText(
    /^\s*Brig\s*You are signed out\. To open the board, run brig board in a terminal on this computer\.\s*$/,
  );
}

test("without a session the board says to run brig board and nothing else", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  for (const path of ["/", "/no-such-page", "/sign-in"]) {
    await page.goto(`${url}${path}`);
    await expectSignedOut(page);
  }
});

test("the link signs in once, and leaves no secret in the address", async ({
  browser,
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  const link = await home.openBoard();
  await page.goto(link);
  await expect(page.locator("#status")).toBeVisible();
  expect(page.url()).toBe(`${url}/in-progress`);
  const [cookie] = await page.context().cookies();
  expect(cookie).toMatchObject({
    name: `brig-session-${new URL(url).port}`,
    httpOnly: true,
    sameSite: "Strict",
  });
  expect(link).not.toContain(cookie?.value);

  const elsewhere = await browser.newContext();
  const another = await elsewhere.newPage();
  await another.goto(link);
  await another.waitForURL(`${url}/`);
  await expectSignedOut(another);
  await elsewhere.close();
});

test("signing out empties an open board at once, and signing in brings it back", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinatorWithSetClock();
  await home.signIn(page);
  await openLive(page, url);
  await home.brig("board", "sign-out");
  await expectSignedOut(page);
  await home.signIn(page);
});

test("going back to the board after signing out does not show it again", async ({ home, page }) => {
  await home.startCoordinator();
  await home.signIn(page);
  await page.goto("about:blank");
  await home.brig("board", "sign-out");
  await page.goBack();
  await expectSignedOut(page);
});

test("a board left open for 30 days is signed out", async ({ home, page }) => {
  const coordinator = await home.startCoordinatorWithSetClock();
  await home.signIn(page);
  await openLive(page, coordinator.url);
  coordinator.moveClock(29 * 24 * 60 * 60);
  await expect(page.locator("#status")).toContainText("up for 29d");
  coordinator.moveClock(24 * 60 * 60);
  await expectSignedOut(page);
});

test("a board that was signed out while it had no connection is emptied when it is back", async ({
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
  await home.startCoordinator();
  await home.signIn(page);
  await expect.poll(() => cut.length).toBe(1);
  isCut = true;
  for (const close of cut) await close();
  await expect(page.getByRole("alert")).toBeVisible();
  await home.brig("board", "sign-out");
  isCut = false;
  await expectSignedOut(page);
});

test("an open board carries on once sessions can be read again", async ({ home, page }) => {
  const coordinator = await home.startCoordinatorWithSetClock();
  await home.signIn(page);
  await openLive(page, coordinator.url);
  const database = new DatabaseSync(join(home.path, "data", "brig.db"));
  database.exec("ALTER TABLE board_sessions RENAME TO away");
  coordinator.moveClock(60);
  await setTimeout(500);
  await expect(page.locator("#status")).toContainText("up for less than a minute");
  database.exec("ALTER TABLE away RENAME TO board_sessions");
  database.close();
  await expect(page.locator("#status")).toContainText("up for 1m");
});
