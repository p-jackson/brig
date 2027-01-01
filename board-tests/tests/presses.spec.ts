import type { Locator, Page } from "@playwright/test";

import { expect, type Home, openLive, test } from "./coordinator.ts";
import {
  anotherPort,
  at,
  decisionsOn,
  expectNotFromElsewhere,
  postsOf,
  said,
} from "./verdicts.ts";

const choice = (page: Page, name: string): Locator =>
  page.getByRole("link", { name: new RegExp(`^${name}\u2026`) });
const button = (page: Page): Locator => page.locator("button[data-sends]");
const decided = (page: Page): Locator => page.locator("#decided");
const READY = "Not sent: the button was not ready. It is ready now: press it once.";

async function expectReady(page: Page): Promise<void> {
  await expect(button(page)).toHaveAttribute("aria-disabled", "false");
}

async function opens(home: Home, page: Page, name: string): Promise<string> {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, 2));
  await choice(page, name).click();
  await expect(button(page)).toBeVisible();
  return url;
}

async function middleOf(element: Locator): Promise<[number, number]> {
  const box = await element.boundingBox();
  if (box === null) throw new Error("the element is not shown");
  return [box.x + box.width / 2, box.y + box.height / 2];
}

async function clicksNow(page: Page, clickCount: number): Promise<void> {
  await page.mouse.down({ clickCount });
  await page.mouse.up({ clickCount });
}

const stopsTheClock = async (page: Page): Promise<void> => {
  const now = await page.evaluate(() => Date.now());
  await page.clock.pauseAt(now + 60_000);
};

const watchesTheButton = (page: Page): Promise<void> =>
  page.evaluate(() => {
    const look = (): void => {
      const button = document.querySelector("button[data-sends]");
      const isReady = button?.getAttribute("aria-disabled") === "false";
      if (!isReady) document.documentElement.dataset["stopped"] = "";
      requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  });

const hasStopped = (page: Page): Promise<boolean> =>
  page.evaluate(() => "stopped" in document.documentElement.dataset);

test.use({ scenario: "verdicts" });

for (const name of ["Approve", "Send back", "Reject"]) {
  test(`a tab from before a new brig board catches up, and one more press of ${name} is taken`, async ({
    context,
    home,
    page,
  }) => {
    await opens(home, page, name);
    const text = page.getByRole("textbox");
    const isWritten = name !== "Approve";
    if (isWritten) await text.fill("- Round half a cent up");
    await home.signIn(await context.newPage());
    await page.bringToFront();
    await expectReady(page);
    await button(page).click();
    await expect(said(page)).toHaveText(
      "Nothing was recorded: you signed in to the board again after this page was opened. The " +
        "page has caught up: press the button once more." +
        (isWritten ? " What you wrote is kept." : ""),
    );
    await expect(page.locator("#lost-connection")).toBeHidden();
    if (isWritten) await expect(text).toHaveValue("- Round half a cent up");
    expect(await decisionsOn(home, 2)).toEqual([]);
    await button(page).click();
    await expect(decided(page)).toBeVisible();
    expect(await decisionsOn(home, 2)).toHaveLength(1);
  });
}

test("a tab that cannot catch up says to reload, and that works", async ({
  context,
  home,
  page,
}) => {
  let isCut = false;
  await page.routeWebSocket(/./, (socket) => {
    if (!isCut) socket.connectToServer();
  });
  await opens(home, page, "Send back");
  await page.getByRole("textbox").fill("- Round half a cent up");
  await home.signIn(await context.newPage());
  await page.bringToFront();
  isCut = true;
  await expectReady(page);
  await button(page).click();
  await expect(said(page)).toHaveText(
    "Nothing was recorded: you signed in to the board again after this page was opened. Reload " +
      "this page, and then open the box again. What you wrote is kept.",
    { timeout: 12_000 },
  );
  isCut = false;
  await page.reload();
  await expect(choice(page, "Send back")).toHaveText("Send back\u2026 What you wrote is kept");
  await expect(choice(page, "Reject")).toHaveText("Reject\u2026 What you wrote is kept");
  await expect(choice(page, "Send back").locator(".kept")).toBeVisible();
  await expect(choice(page, "Reject").locator(".kept")).toBeHidden();
  await choice(page, "Send back").click();
  await expect(page.getByRole("textbox")).toHaveValue("- Round half a cent up");
  await button(page).click();
  await expect(decided(page)).toBeVisible();
  await expect(page.locator(".kept")).toHaveCount(0);
});

test("updates that leave the button in its place never stop it", async ({ home, page }) => {
  await opens(home, page, "Approve");
  await expectReady(page);
  await watchesTheButton(page);
  for (let note = 0; note < 12; note += 1) {
    await home.brig("task", "guide", "2", "--message", `- Guidance ${note.toString()}`);
  }
  await expect(page.getByText("Guidance 11").first()).toBeAttached();
  expect(await hasStopped(page)).toBe(false);

  await page.mouse.move(...(await middleOf(button(page))));
  await page.mouse.down();
  await home.brig("task", "guide", "2", "--message", "- While it is pressed");
  await expect(page.getByText("While it is pressed").first()).toBeAttached();
  await page.mouse.up();
  await expect(decided(page)).toBeVisible();
  expect(await decisionsOn(home, 2)).toHaveLength(1);
});

test("one click is taken while the Task is updated all the time", async ({ home, page }) => {
  await opens(home, page, "Approve");
  const work = { isOver: false };
  const updates = (async () => {
    for (let note = 0; !work.isOver; note += 1) {
      await home.brig("task", "guide", "2", "--message", `- Guidance ${note.toString()}`);
    }
  })();
  await expectReady(page);
  await page.waitForTimeout(1_000);
  await page.mouse.move(...(await middleOf(button(page))));
  await clicksNow(page, 1);
  await expect(decided(page)).toBeVisible();
  work.isOver = true;
  await updates;
  expect(await decisionsOn(home, 2)).toHaveLength(1);
});

test("the first press after the text box was made taller is taken", async ({ home, page }) => {
  await page.clock.install();
  await opens(home, page, "Send back");
  const text = page.getByRole("textbox");
  await text.fill("- Round half a cent up");
  await expectReady(page);
  await stopsTheClock(page);
  const before = await text.boundingBox();
  if (before === null) throw new Error("the text box is not shown");
  const [x, y] = [before.x + before.width - 4, before.y + before.height - 4];
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x, y + 50, { steps: 5 });
  await expect(button(page)).toHaveAttribute("aria-disabled", "true");
  await page.mouse.up();
  const after = await text.boundingBox();
  expect(after?.height).toBeGreaterThan(before.height + 30);
  await page.clock.runFor(500);
  await expectReady(page);
  await page.mouse.move(...(await middleOf(button(page))));
  await clicksNow(page, 1);
  await page.clock.resume();
  await expect(decided(page)).toBeVisible();
});

async function clicksAsItOpens(home: Home, page: Page): Promise<void> {
  await page.clock.install();
  await opens(home, page, "Approve");
  const middle = await middleOf(button(page));
  await page.getByRole("link", { name: "Back", exact: true }).click();
  await choice(page, "Approve").focus();
  await stopsTheClock(page);
  await page.keyboard.press("Enter");
  await expect(button(page)).toBeVisible();
  await page.mouse.move(...middle);
  await clicksNow(page, 1);
  await expect(said(page)).toHaveText(
    "Not sent: the button had only just come into its place. It is ready in a moment.",
  );
  await expect(button(page)).toHaveAttribute("aria-disabled", "true");
}

test("a press that comes too early is explained, and the next one is taken", async ({
  home,
  page,
}) => {
  const posts = postsOf(page);
  await clicksAsItOpens(home, page);
  await page.clock.runFor(499);
  await expect(button(page)).toHaveAttribute("aria-disabled", "true");
  await page.clock.runFor(1);
  await expect(said(page)).toHaveText(READY);
  await expectReady(page);
  expect(posts).toEqual([]);
  await clicksNow(page, 2);
  await page.clock.resume();
  await expect(decided(page)).toBeVisible();
  expect(await decisionsOn(home, 2)).toHaveLength(1);
});

test("quick clicks are not taken, and the first one after a pause is", async ({ home, page }) => {
  const posts = postsOf(page);
  await clicksAsItOpens(home, page);
  for (let click = 2; click < 12; click += 1) {
    await page.clock.runFor(260);
    await clicksNow(page, click);
  }
  await expect(said(page)).toHaveText(
    "Not sent: that was one of several quick clicks. Wait a moment, and then press the button once.",
  );
  expect(posts).toEqual([]);
  expect(await decisionsOn(home, 2)).toEqual([]);
  await page.clock.runFor(500);
  await clicksNow(page, 12);
  await page.clock.resume();
  await expect(decided(page)).toBeVisible();
  expect(await decisionsOn(home, 2)).toHaveLength(1);
});

test("a filter that is selected already leaves the box open, and no fragment focuses its button", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  const posts = postsOf(page);
  await openLive(page, `${url}/tasks?task=2`);
  await choice(page, "Approve").click();
  await expectReady(page);
  await page.locator("#filter-all").click();
  await expect(page).toHaveURL(/#filter-all$/);
  await expectReady(page);
  await expect(page.locator(".unopened")).toBeHidden();

  for (const id of ["approve-2-text-sends", "approve-2", "approve-2-text"]) {
    await page.evaluate((id) => (location.hash = id), id);
    await expect(page).toHaveURL(new RegExp(`#${id}$`));
    await expect(button(page)).not.toBeFocused();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Space");
  }
  const named = await button(page).evaluate((button) => [button.id, button.getAttribute("name")]);
  expect(named).toEqual(["", null]);
  expect(posts).toEqual([]);
  expect(await decisionsOn(home, 2)).toEqual([]);
  await expectReady(page);
  await button(page).click();
  await expect(decided(page)).toBeVisible();
});

const FAR = "https://far.example/";
for (const [from, to] of [
  ["another port", "the Task"],
  ["another port", "the board"],
  ["another port", "the sign-in page"],
  ["another port", "a redirect"],
  ["another site", "the Task"],
  ["another site", "the sign-in page"],
  ["another site", "a redirect"],
] as const) {
  test(`two slow clicks in a window that ${from} opened at ${to} decide nothing`, async ({
    context,
    home,
    page,
  }) => {
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    const size = { width: 520, height: 620 };
    const board = at(url, 4, "#panel");
    await page.setViewportSize(size);
    await openLive(page, board);
    const link = await choice(page, "Approve").boundingBox();
    await choice(page, "Approve").click();
    await expectReady(page);
    const sends = await button(page).boundingBox();
    if (link === null || sends === null) throw new Error("the Decision is not shown");
    const [x, top] = [link.x + 20, Math.max(link.y, sends.y)];
    const y = (top + Math.min(link.y + link.height, sends.y + sends.height)) / 2;
    expect(y, "one place is on the link and then on the button").toBeGreaterThan(top);

    const other = await anotherPort();
    const leads = await anotherPort(board);
    await context.route(`${FAR}**`, (route) =>
      route.fulfill({ contentType: "text/html", body: "<!doctype html><p>Far away</p>" }),
    );
    await page.goto(from === "another port" ? other.url : FAR);
    const opening = page.waitForEvent("popup");
    await page.evaluate(
      (to) => {
        window.open(to, "board", "width=520,height=620");
      },
      {
        "the Task": board,
        "the board": `${url}/`,
        "the sign-in page": `${url}/sign-in#nothing`,
        "a redirect": leads.url,
      }[to],
    );
    const popup = await opening;
    const posts = postsOf(popup);
    await popup.setViewportSize(size);
    await popup.waitForURL((address) => address.href.startsWith(url));
    await popup.waitForLoadState();
    await popup.waitForTimeout(500);
    await popup.mouse.click(x, y);
    await popup.waitForTimeout(1_000);
    await popup.mouse.click(x, y);
    await expectNotFromElsewhere(popup);
    await popup.reload();
    await expectNotFromElsewhere(popup);
    expect(posts).toEqual([]);
    expect(await decisionsOn(home, 4)).toEqual([]);
    other.close();
    leads.close();
  });
}

test("an address that is typed opens the board, and a window of another page loses it", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  const other = await anotherPort();
  await page.goto(other.url);
  const opening = page.waitForEvent("popup");
  await page.evaluate((to) => {
    Object.assign(window, { held: window.open(to, "board") });
  }, other.url);
  const popup = await opening;
  const isClosed = (): Promise<boolean> =>
    page.evaluate(() => (window as unknown as { held: Window }).held.closed);
  expect(await isClosed()).toBe(false);
  await openLive(popup, at(url, 4));
  await expect(choice(popup, "Approve")).toBeVisible();
  expect(await popup.evaluate(() => window.opener === null)).toBe(true);
  expect(await isClosed()).toBe(true);
  other.close();
});
