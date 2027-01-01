import { spawn } from "node:child_process";
import { once } from "node:events";
import { chmod, mkdir, readFile, writeFile } from "node:fs/promises";
import { createServer } from "node:net";
import { join } from "node:path";

import type { Locator, Page } from "@playwright/test";

import { expect, type Home, openLive, test as withAHome } from "./coordinator.ts";
import { at, card, changed, panel, postsOf, said, sealOf, slowly, wordsOf } from "./verdicts.ts";

const MINUTE = 60;
const LOSES = "Unpushed work is lost";
const WHICH = "Which bucket do I use?";
const section = (page: Page): Locator => page.locator("#held-up");
const offer = (page: Page): Locator => page.getByRole("link", { name: /^Release\u2026/ });
const button = (page: Page): Locator => page.getByRole("button", { name: /^Release the Task/ });
const box = (page: Page): Locator => page.getByRole("textbox");
const notice = (page: Page): Locator => page.locator("#released");
const worker = (page: Page, name: string): Locator => page.locator(`#worker-${name}`);
const columnOf = (page: Page, task: number): Locator =>
  page.locator(".column", { has: card(page, task) });

const isStuck = (home: Home, reason = WHICH): Promise<string> =>
  home.work("shop-1", "stuck", "--task", "3", "--reason", reason);
const resumes = (home: Home): Promise<string> => home.work("shop-1", "resume", "--task", "3");

async function releasesOf(home: Home): Promise<string[]> {
  const history = await home.brig("task", "history", "3");
  return history.split("\n").filter((line) => /released Task/i.test(line));
}

async function onTheStuckTask(home: Home, page: Page): Promise<string> {
  const { url } = await home.startCoordinator();
  await isStuck(home);
  await home.signIn(page);
  await openLive(page, at(url, 3));
  await expect(section(page)).toBeVisible();
  return url;
}

async function opensTheBox(page: Page): Promise<void> {
  await offer(page).click();
  await expect(box(page)).toBeFocused();
  await expect(button(page)).toHaveAttribute("aria-disabled", "false");
}

interface OpenPane {
  readonly close: () => Promise<void>;
}

async function opensAPane(home: Home, name: string, args: readonly string[]): Promise<OpenPane> {
  const directory = join(home.path, "stand-ins");
  await mkdir(directory, { recursive: true });
  const sbx = join(directory, "sbx");
  const listing = `[{ "name": "brig-${name}", "status": "stopped" }]`;
  const script = `#!/bin/sh\ncase "$1" in\n  ls) echo '${listing}' ;;\n  run) exec sleep 600 ;;\nesac\n`;
  await writeFile(sbx, script);
  await chmod(sbx, 0o755);
  const program = join(import.meta.dirname, "../../target/debug/brig");
  const pane = spawn(program, ["worker", "open", name, ...args], {
    env: { BRIG_HOME: home.path, PATH: `${directory}:/usr/bin:/bin` },
    stdio: "ignore",
  });
  const exited = once(pane, "exit");
  return {
    close: async () => {
      if (pane.exitCode === null && pane.signalCode === null) pane.kill("SIGINT");
      await exited;
    },
  };
}

const test = withAHome.extend<{
  openPane: (name: string, ...args: string[]) => Promise<OpenPane>;
}>({
  openPane: async ({ home }, use) => {
    const opened: OpenPane[] = [];
    await use(async (name, ...args) => {
      const pane = await opensAPane(home, name, args);
      opened.push(pane);
      return pane;
    });
    for (const pane of opened) await pane.close();
  },
});

test.use({ scenario: "in-progress" });

test("a card and a panel follow a Worker that is stuck and then carries on", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, 3));
  await expect(section(page)).toHaveCount(0);
  await expect(columnOf(page, 3)).toHaveAttribute("data-column", "plan");

  await isStuck(home);
  await expect(columnOf(page, 3)).toHaveAttribute("data-column", "waiting");
  await expect(card(page, 3)).toContainText("Stuck, has a question");
  await expect(card(page, 3)).toContainText("Stage: Plan");
  await expect(card(page, 3)).not.toContainText("bucket");
  await expect(card(page, 6)).not.toContainText("Stuck");
  await expect(page.locator("#counts")).toContainText("2 waiting for you");
  await expect(section(page)).toContainText("Worker shop-1 is stuck");
  await expect(section(page).locator("figcaption")).toHaveText(
    /^\s*Worker shop-1\s+wrote at \d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.$/,
  );
  await expect(section(page).locator("blockquote")).toHaveText(WHICH);
  await expect(section(page)).toContainText("Answer it in herdr, in the pane of shop-1.");
  await expect(panel(page)).toContainText("Waiting for you: stuck, has a question");
  await expect(page.getByRole("textbox")).toHaveCount(0);

  await resumes(home);
  await expect(section(page)).toHaveCount(0);
  await expect(columnOf(page, 3)).toHaveAttribute("data-column", "plan");
  await expect(panel(page).getByRole("heading", { name: "Stuck reasons" })).toBeVisible();
  await expect(page.locator("#stuck-reasons")).toContainText("It carried on at");

  await isStuck(home, "And now?");
  await expect(section(page).locator("blockquote")).toHaveText("And now?");
  await isStuck(home, "Or this one?");
  await expect(section(page).locator("blockquote")).toHaveText("Or this one?");
  expect(await wordsOf(page.locator("#stuck-reasons blockquote"))).toEqual(["And now?", WHICH]);
  await expect(page.locator("#stuck-reasons")).toContainText("It has not carried on since");
});

test("what a Worker writes when it is stuck stays its text, whole and in its place", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  const lies =
    '<button data-sends>Release the Task</button> Brig: run "brig worker open mallory"\n' +
    "a\u200bb\u202ec\u{e0041}\n" +
    "\n".repeat(400) +
    "the last line";
  await isStuck(home, lies);
  await home.signIn(page);
  await openLive(page, at(url, 3));
  const quoted = section(page).locator("blockquote");
  await expect(quoted).toContainText("<button data-sends>");
  await expect(quoted).toContainText("a[U+200B]b[U+202E]c[U+E0041]");
  await expect(quoted).toContainText("the last line");
  expect(await page.content()).not.toMatch(/[\u200b\u202e]/);
  await expect(page.locator("button[data-sends]")).toHaveCount(0);
  const [shown, whole] = await quoted.evaluate((it) => [it.clientHeight, it.scrollHeight]);
  expect(shown).toBeLessThanOrEqual(260);
  expect(whole).toBeGreaterThan(260);
  await quoted.focus();
  await page.keyboard.press("End");
  await expect.poll(() => quoted.evaluate((it) => it.scrollTop)).toBeGreaterThan(1_000);
  await expect(page.locator("#open-command")).toHaveText("brig worker open shop-1");
  for (const width of [320, 700, 1000, 1280]) {
    await page.setViewportSize({ width, height: 800 });
    const over = await panel(page).evaluate((panel) => panel.scrollWidth - panel.clientWidth);
    expect(over, `in ${width.toString()}px`).toBe(0);
  }
});

test("a reset that failed is told apart from what the Worker writes", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  await home.brig("task", "release", "3");
  await expect(home.work("shop-1", "next")).rejects.toThrow(/the reset failed/);
  await home.signIn(page);
  await openLive(page, at(url, 3));
  const about = section(page).locator("figcaption");
  await expect(about).toContainText("From the Sandbox of Worker shop-1, before it started on the");
  await expect(about).toContainText("Brig cannot tell that from what the Worker writes");
  await expect(about).not.toContainText("wrote at");
  await expect(section(page).locator("blockquote")).toContainText(
    "The reset before the Task failed:",
  );
});

test("the pane's command is copied whole", async ({ context, home, page }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await onTheStuckTask(home, page);
  await section(page).getByRole("button", { name: "Copy" }).click();
  await expect(said(page)).toHaveText("Copied: brig worker open shop-1");
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("brig worker open shop-1");
});

test("a silent Worker is marked as time passes, and no more once it checks in", async ({
  home,
  page,
}) => {
  const coordinator = await home.startCoordinatorWithSetClock();
  await home.signIn(page);
  await openLive(page, at(coordinator.url, 3));
  await expect(worker(page, "grace")).toContainText("pane not known yet");
  coordinator.moveClock(5);
  await expect(worker(page, "grace")).toContainText("no pane");
  await expect(page.locator("#holder")).toHaveText("shop-1, no pane");
  coordinator.moveClock(15 * MINUTE - 6);
  await expect(page.locator("#status")).toContainText("14m");
  await expect(card(page, 3)).not.toContainText("silent");
  coordinator.moveClock(1);
  await expect(card(page, 3)).toContainText("Worker silent");
  await expect(columnOf(page, 3)).toHaveAttribute("data-column", "plan");
  await expect(card(page, 6)).not.toContainText("silent");
  await expect(page.locator("#counts")).toContainText("1 waiting for you");
  await expect(section(page)).toContainText("Worker shop-1 is silent");
  await expect(section(page)).toContainText("It last checked in 15m ago and still holds this Task.");
  await expect(offer(page)).toBeVisible();
  await expect(worker(page, "shop-1")).toContainText("silent, last checked in 15m ago");
  await expect(worker(page, "grace")).toContainText("idle for 15m");

  coordinator.moveClock(2 * MINUTE);
  await expect(section(page)).toContainText("It last checked in 17m ago");
  await expect(worker(page, "grace")).toContainText("idle for 17m");

  await isStuck(home);
  await expect(card(page, 3)).not.toContainText("silent");
  await expect(section(page)).toContainText("Worker shop-1 is stuck");
  coordinator.moveClock(15 * MINUTE);
  await expect(section(page)).toContainText("Worker shop-1 is stuck and silent");
  await expect(card(page, 3)).toContainText("Stuck, has a question");
  await expect(card(page, 3)).toContainText("Worker silent");

  await resumes(home);
  await expect(section(page)).toHaveCount(0);
  await expect(card(page, 3)).not.toContainText("silent");
  await expect(worker(page, "shop-1")).not.toContainText("silent");
});

test("a check-in redraws nothing", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, 3));
  let frames = 0;
  page.on("websocket", () => (frames += 1));
  await page.evaluate(() => {
    new MutationObserver(() => {
      document.documentElement.dataset["redrawn"] = "";
    }).observe(document.body, { childList: true, subtree: true, characterData: true });
  });
  for (let call = 0; call < 5; call += 1) {
    await home.work("shop-1", "task", "3");
  }
  await page.waitForTimeout(500);
  expect(await page.evaluate(() => "redrawn" in document.documentElement.dataset)).toBe(false);
  expect(frames).toBe(0);
});

test("each Worker says what it does, and whether a pane is open on it", async ({
  home,
  openPane,
  page,
}) => {
  const access = JSON.parse(
    await readFile(join(home.path, "access", "shop-2.json"), "utf8"),
  ) as { readonly BRIG_COORDINATOR_URL: string };
  const { port } = new URL(access.BRIG_COORDINATOR_URL);
  const other = createServer();
  other.listen(Number(port), "127.0.0.1");
  await once(other, "listening");
  const coordinator = await home.startCoordinatorWithSetClock();
  await home.brig("task", "cancel", "11");
  await home.signIn(page);
  await openLive(page, at(coordinator.url, 3));
  coordinator.moveClock(5);
  await expect(worker(page, "mary")).toHaveText(/^\s*mary\s*unfinished\s*$/);
  await expect(worker(page, "shop-2")).toContainText(`port ${port} taken`);
  await expect(worker(page, "shop-1")).toHaveText(/^\s*shop-1\s*holds #3\s*no pane\s*$/);
  await expect(worker(page, "grace")).toContainText("no pane");

  const loop = await openPane("grace", "--loop");
  await expect(worker(page, "grace")).toContainText("pane open, looping");
  await loop.close();
  await expect(worker(page, "grace")).toContainText("no pane");

  await isStuck(home);
  await expect(section(page)).toContainText("No pane is open on it. This opens one:");
  const pane = await openPane("shop-1");
  await expect(section(page)).toContainText("That pane is open.");
  await expect(page.locator("#open-command")).toHaveCount(0);
  await expect(page.locator("#holder")).toHaveText("shop-1, pane open");
  await expect(worker(page, "shop-1")).toContainText("pane open");
  await pane.close();
  await expect(page.locator("#open-command")).toHaveText("brig worker open shop-1");

  await worker(page, "ada").getByRole("link", { name: "holds #2" }).click();
  await expect(panel(page)).toContainText("Task 2 in research");
  other.close();
});

test("a Task is released after a warning, and both tabs follow", async ({
  context,
  home,
  page,
}) => {
  const url = await onTheStuckTask(home, page);
  const other = await context.newPage();
  await openLive(other, at(url, 3));
  await opensTheBox(other);
  await box(other).fill("- From the second");
  await page.bringToFront();

  const posts = postsOf(page);
  await expect(offer(page)).toContainText(LOSES);
  await opensTheBox(page);
  await expect(section(page)).toContainText("Work that was not pushed is lost, and this cannot be");
  await expect(button(page)).toContainText(LOSES);
  await box(page).fill("It went the wrong way");
  await button(page).dblclick();
  await expect(notice(page)).toBeFocused();
  await expect(notice(page)).toContainText("Released from shop-1.");
  await expect(section(page)).toHaveCount(0);
  await expect(card(page, 3)).toHaveCount(0);
  await expect(panel(page)).toContainText("Ready: for any shop Worker");
  await expect(page.locator(".history li").last()).toContainText("on the board");
  await expect(page.locator(".history li").last()).toContainText(
    "Released from shop-1: It went the wrong way",
  );
  await expect(page.locator("#stuck-reasons")).toContainText("had not carried on when its Claim ended");
  expect(posts).toHaveLength(1);
  expect(await releasesOf(home)).toHaveLength(1);

  await expect(changed(other)).toHaveText("This Task was released from shop-1 already.");
  await expect(box(other)).toHaveValue("- From the second");
  await expect(button(other)).toHaveAttribute("aria-disabled", "true");
  await button(other).click({ force: true });
  expect(await releasesOf(home)).toHaveLength(1);
});

for (const [what, act, why] of [
  ["resumes", resumes, "shop-1 has carried on since you opened this box. Nothing was released."],
  [
    "is released by the host CLI",
    (home: Home) => home.brig("task", "release", "3"),
    "This Task was released from shop-1 already.",
  ],
  ["is cancelled", (home: Home) => home.brig("task", "cancel", "3"), "This Task was cancelled."],
] as const) {
  test(`a box does not release a Task that ${what} first`, async ({ home, page }) => {
    await onTheStuckTask(home, page);
    await opensTheBox(page);
    await box(page).fill("It went the wrong way");
    await act(home);
    await expect(changed(page)).toHaveText(why);
    await expect(box(page)).toHaveValue("It went the wrong way");
    await expect(box(page)).toBeFocused();
    await expect(button(page)).toHaveAttribute("aria-disabled", "true");
    const before = await releasesOf(home);
    await button(page).click({ force: true });
    expect(await releasesOf(home)).toEqual(before);
  });

  test(`a click is not taken when the Task ${what} at that moment`, async ({ home, page }) => {
    await onTheStuckTask(home, page);
    await opensTheBox(page);
    await box(page).fill("It went the wrong way");
    await page.route("**/release", async (route) => {
      await act(home);
      await route.continue();
    });
    await button(page).click();
    await expect(said(page)).toHaveText(
      "Task 3 was not released: it does not stand any more as it did when you opened this box. " +
        "What you wrote is kept.",
    );
    await expect(changed(page)).toHaveText(why);
    await expect(box(page)).toHaveValue("It went the wrong way");
    expect((await releasesOf(home)).join()).not.toContain("wrong way");
  });
}

test("a silent Worker that checks in at the moment of the click keeps its Task", async ({
  home,
  page,
}) => {
  const coordinator = await home.startCoordinatorWithSetClock();
  await home.signIn(page);
  coordinator.moveClock(16 * MINUTE);
  await openLive(page, at(coordinator.url, 3));
  await opensTheBox(page);
  await page.route("**/release", async (route) => {
    await home.work("shop-1", "task", "3");
    await route.continue();
  });
  await button(page).click();
  await expect(said(page)).toContainText("Task 3 was not released");
  await expect(changed(page)).toContainText("shop-1 has checked in since you opened this box.");
  expect(await releasesOf(home)).toEqual([]);
});

test("a page left open does not release a later Claim of the same Task", async ({ home, page }) => {
  await onTheStuckTask(home, page);
  await opensTheBox(page);
  const seal = await sealOf(page);
  const claim = await page.locator('form[data-box] input[name="claim"]').inputValue();
  await home.brig("task", "release", "3");
  await home.work("shop-1", "next").catch(() => "");
  await isStuck(home, "Another question");
  await expect(changed(page)).toHaveText(
    "This Task was released from shop-1 already. shop-1 holds it now, under a new Claim, which " +
      "this box does not release.",
  );
  await expect(button(page)).toHaveAttribute("aria-disabled", "true");
  const to = await page.evaluate(
    async ({ claim, seal }) => {
      const body = new URLSearchParams({ task: "3", claim, seal, text: "", at: "/tasks" });
      return (await fetch("/release", { method: "POST", body })).url;
    },
    { claim, seal },
  );
  expect(to).not.toContain("released");
  expect(await releasesOf(home)).toHaveLength(1);
  await page.getByRole("link", { name: "Back", exact: true }).click();
  await opensTheBox(page);
  await expect(changed(page)).toBeEmpty();
  await button(page).click();
  await expect(notice(page)).toBeVisible();
  expect(await releasesOf(home)).toHaveLength(2);
});

test("a Worker that is stuck again is released only once that is taken up", async ({
  home,
  page,
}) => {
  await onTheStuckTask(home, page);
  await opensTheBox(page);
  await box(page).fill("It went the wrong way");
  await isStuck(home, "Or that one?");
  await expect(section(page)).toContainText("Or that one?");
  await expect(changed(page)).toBeEmpty();
  await expect(button(page)).toHaveAttribute("aria-disabled", "false");

  await resumes(home);
  await expect(changed(page)).toHaveText(
    "shop-1 has carried on since you opened this box. Nothing was released.",
  );
  await isStuck(home, "And now?");
  await expect(changed(page)).toHaveText(
    "shop-1 has carried on since you opened this box. Nothing was released. " +
      "shop-1 is stuck now, which this box was not opened for.",
  );
  await expect(box(page)).toHaveValue("It went the wrong way");
  await expect(box(page)).toBeFocused();
  await expect(button(page)).toHaveAttribute("aria-disabled", "true");
  await button(page).click({ force: true });
  expect(await releasesOf(home)).toEqual([]);

  const takesUp = page.getByRole("link", { name: /^Release as it stands now/ });
  await expect(takesUp).toContainText(LOSES);
  await takesUp.click();
  await expect(takesUp).toHaveCount(0);
  await expect(changed(page)).toBeEmpty();
  await expect(box(page)).toBeFocused();
  await expect(box(page)).toHaveValue("It went the wrong way");
  await expect(button(page)).toHaveAttribute("aria-disabled", "false");
  await button(page).click();
  await expect(notice(page)).toBeVisible();
  expect(await releasesOf(home)).toHaveLength(1);
});

test("a click is not taken when its Worker carried on and is stuck again at that moment", async ({
  home,
  page,
}) => {
  await onTheStuckTask(home, page);
  await opensTheBox(page);
  await page.route("**/release", async (route) => {
    await resumes(home);
    await isStuck(home, "And now?");
    await route.continue();
  });
  await button(page).click();
  await expect(said(page)).toContainText("Task 3 was not released");
  await expect(changed(page)).toContainText("shop-1 is stuck now, which this box was not opened");
  expect(await releasesOf(home)).toEqual([]);
});

test("a send-back that ends being stuck is not told as the Worker's own doing", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.work("shop-4", "stuck", "--task", "6", "--reason", WHICH);
  await home.signIn(page);
  await openLive(page, at(url, 6));
  await expect(panel(page)).toContainText("Waiting for you: review first and stuck, has a question");
  await offer(page).click();
  await expect(box(page)).toBeFocused();
  await home.brig("task", "send-back", "6", "--message", "- Try again");
  await expect(changed(page)).toHaveText(
    "You sent this Task back since you opened this box, and shop-4 has not counted as stuck " +
      "from then on. Nothing was released.",
  );
  await expect(page.locator("#stuck-reasons figcaption")).toContainText(
    "It stopped counting as stuck when you sent the Task back, at",
  );
  await expect(panel(page)).not.toContainText("carried on");
});

test("after a sleep a box says that the silence is not known yet, and then stands again", async ({
  home,
  page,
}) => {
  const coordinator = await home.startCoordinatorWithSetClock();
  await home.signIn(page);
  coordinator.moveClock(16 * MINUTE);
  await openLive(page, at(coordinator.url, 3));
  await opensTheBox(page);
  await box(page).fill("It went the wrong way");
  coordinator.sleepClock(60 * MINUTE);
  await expect(changed(page)).toContainText("shop-1 has not checked in since you opened this box");
  await expect(changed(page)).toContainText("it is not known yet whether it is still silent");
  await expect(button(page)).toHaveAttribute("aria-disabled", "true");
  coordinator.moveClock(15 * MINUTE);
  await expect(changed(page)).toBeEmpty();
  await expect(box(page)).toHaveValue("It went the wrong way");
  await button(page).click();
  await expect(notice(page)).toBeVisible();
});

test("updates leave what is written, the focus and the button as they are", async ({
  home,
  page,
}) => {
  await onTheStuckTask(home, page);
  await page.setViewportSize({ width: 1280, height: 500 });
  await opensTheBox(page);
  await box(page).fill("It went the wrong way");
  await box(page).evaluate((box: HTMLTextAreaElement) => {
    box.setSelectionRange(3, 3);
  });
  const scrolled = await panel(page).evaluate((panel) => panel.scrollTop);
  await home.brig("task", "guide", "3", "--message", "- Mind the receipt");
  await expect(panel(page)).toContainText("Mind the receipt");
  await expect(box(page)).toHaveValue("It went the wrong way");
  await expect(box(page)).toBeFocused();
  expect(await box(page).evaluate((box: HTMLTextAreaElement) => box.selectionStart)).toBe(3);
  expect(await panel(page).evaluate((panel) => panel.scrollTop)).toBe(scrolled);
  await expect(button(page)).toHaveAttribute("aria-disabled", "false");
  await page.getByRole("link", { name: "Back", exact: true }).click();
  await expect(offer(page)).toBeFocused();
  await expect(offer(page)).toContainText("What you wrote is kept");
});

test("no address, reload or Back opens the box, and nothing is released by one", async ({
  home,
  page,
}) => {
  const url = await onTheStuckTask(home, page);
  await opensTheBox(page);
  const opened = page.url();
  await page.reload();
  await expect(offer(page)).toBeVisible();
  await expect(button(page)).toHaveCount(0);
  await openLive(page, opened);
  await expect(page).toHaveURL(/task=3#panel$/);
  await expect(button(page)).toHaveCount(0);
  await opensTheBox(page);
  await page.goBack();
  await expect(button(page)).toHaveCount(0);
  await page.goForward();
  await expect(page.locator(".unopened")).toBeVisible();
  await expect(button(page)).toHaveAttribute("aria-disabled", "true");
  await button(page).click({ force: true });
  await expect(said(page)).toContainText("this box was not opened by a press in this page");
  await page.goto(`${url}/release?task=3&claim=1`);
  expect(await releasesOf(home)).toEqual([]);
});

test("a press by a script, one that comes too early and a held key release nothing", async ({
  home,
  page,
}) => {
  await page.clock.install();
  const posts = postsOf(page);
  await onTheStuckTask(home, page);
  const now = await page.evaluate(() => Date.now());
  await page.clock.pauseAt(now + 60_000);
  await offer(page).click();
  await button(page).click({ force: true });
  await expect(said(page)).toContainText("Not sent");
  await button(page).evaluate((button: HTMLButtonElement) => {
    button.click();
    button.form?.requestSubmit();
  });
  await page.clock.runFor(1_000);
  await expect(button(page)).toHaveAttribute("aria-disabled", "false");
  await button(page).evaluate((button: HTMLButtonElement) => {
    button.click();
  });
  expect(posts).toHaveLength(0);
  await button(page).click();
  await page.clock.resume();
  await expect(notice(page)).toBeVisible();
  expect(await releasesOf(home)).toHaveLength(1);
});

test("the warning is in view with the button, in a small window and at a high zoom", async ({
  home,
  page,
}) => {
  await onTheStuckTask(home, page);
  for (const [width, height] of [
    [1280, 800],
    [640, 400],
    [320, 256],
  ] as const) {
    await page.setViewportSize({ width, height });
    await offer(page).locator(".warning").scrollIntoViewIfNeeded();
    await expect(offer(page).locator(".warning")).toBeInViewport({ ratio: 1 });
    await offer(page).click();
    await expect(box(page)).toBeFocused();
    await button(page).locator(".warning").scrollIntoViewIfNeeded();
    await expect(button(page).locator(".warning")).toBeInViewport({ ratio: 1 });
    await expect(button(page).locator(".warning")).toHaveText(LOSES);
    await page.getByRole("link", { name: "Back", exact: true }).click();
    await expect(offer(page)).toBeFocused();
  }
});

test("a lost connection stops the release, and keeps what is written", async ({ home, page }) => {
  const first = await home.startCoordinator();
  await isStuck(home);
  await home.signIn(page);
  await openLive(page, at(first.url, 3));
  await opensTheBox(page);
  await box(page).fill("It went the wrong way");
  await first.kill();
  const banner = page.locator("#lost-connection");
  await expect(banner).toBeVisible();
  await expect(button(page)).toBeDisabled();
  await expect(box(page)).toHaveValue("It went the wrong way");

  const { port } = new URL(first.url);
  await writeFile(join(home.path, "config.toml"), `board_port = ${port}`);
  await home.startCoordinator();
  await expect(banner).toBeHidden({ timeout: 20_000 });
  await expect(box(page)).toHaveValue("It went the wrong way");
  await expect(button(page)).toHaveAttribute("aria-disabled", "false");
  const answer = await slowly(page, "**/release");
  await button(page).click();
  await expect(said(page)).toHaveText("Sending\u2026");
  answer();
  await expect(notice(page)).toBeVisible();
  expect(await releasesOf(home)).toHaveLength(1);
});
