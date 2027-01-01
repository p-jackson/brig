import { once } from "node:events";
import { execFile } from "node:child_process";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { createServer, type Server } from "node:net";
import { join } from "node:path";
import { promisify } from "node:util";

import type { Locator, Page } from "@playwright/test";

import { expect, expectSeen, type Home, openLive, test } from "./coordinator.ts";
import { panel, postsOf, said } from "./verdicts.ts";

const MARKED = "What was shown is marked as seen. A row counts again when there is a new Refusal in it.";
const VIEWS = ["in-progress", "tasks", "follow-ups", "refusals"];
const SIZES = [
  { width: 1280, height: 800 },
  { width: 901, height: 500 },
  { width: 640, height: 360 },
  { width: 400, height: 500 },
  { width: 320, height: 256 },
];

const count = (page: Page): Locator => page.locator("#refusal-count");
const button = (page: Page): Locator => page.getByRole("button", { name: "Mark all seen" });
const heading = (page: Page): Locator => page.locator("#refusals h2");
const row = (page: Page, worker: string, kind: string): Locator =>
  page.locator(".refusals > li", { hasText: `Worker ${worker}: ` }).filter({ hasText: kind });
const NOT_ALLOWED = "this Worker may not name";
const TOKEN = "Failed token check";

async function accessOf(home: Home, worker: string): Promise<Record<string, string>> {
  const file = join(home.path, "access", `${worker}.json`);
  return JSON.parse(await readFile(file, "utf8")) as Record<string, string>;
}

async function portOf(home: Home, worker: string): Promise<number> {
  return Number(new URL((await accessOf(home, worker))["BRIG_COORDINATOR_URL"] ?? "").port);
}

async function takes(port: number): Promise<Server> {
  const other = createServer();
  other.listen(port, "127.0.0.1");
  await once(other, "listening");
  return other;
}

async function asksForAnotherTask(home: Home): Promise<void> {
  await expect(home.work("grace", "task", "4242")).rejects.toThrow();
}

async function guessesTheToken(home: Home, worker: string): Promise<void> {
  const access = { ...(await accessOf(home, worker)), BRIG_WORKER_TOKEN: "a-guess" };
  await writeFile(join(home.path, "access", "guess.json"), JSON.stringify(access));
  await expect(home.work("guess", "next")).rejects.toThrow();
}

async function removes(home: Home, worker: string): Promise<void> {
  const standIns = join(home.path, "stand-ins");
  await mkdir(standIns);
  for (const [program, answer] of [
    ["sbx", 'test "$1" = ls'],
    ["herdr", "exit 1"],
  ] as const) {
    await writeFile(join(standIns, program), `#!/bin/sh\n${answer}\n`, { mode: 0o755 });
  }
  const program = join(import.meta.dirname, "../../target/debug/brig");
  const env = { BRIG_HOME: home.path, PATH: `${standIns}:/usr/bin:/bin` };
  await promisify(execFile)(program, ["worker", "remove", worker, "--force"], { env });
}

async function opens(home: Home, page: Page, more = ""): Promise<string> {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, `${url}/refusals${more}`);
  return url;
}

async function expectReady(page: Page): Promise<void> {
  await expect(button(page)).toHaveAttribute("aria-disabled", "false");
}

async function expectNothingWider(page: Page): Promise<void> {
  const over = await page.evaluate(() => {
    const main = document.querySelector("main");
    const { scrollWidth, clientWidth } = document.documentElement;
    return Math.max(scrollWidth - clientWidth, (main?.scrollWidth ?? 0) - (main?.clientWidth ?? 0));
  });
  expect(over).toBe(0);
}

test.use({ scenario: "refusals" });

test("Mark all seen clears the count in every view, and a new Refusal counts again", async ({
  context,
  home,
  page,
}) => {
  let loads = 0;
  const url = await opens(home, page);
  page.on("load", () => (loads += 1));
  const others: Page[] = [];
  for (const view of VIEWS) {
    const other = await context.newPage();
    await openLive(other, `${url}/${view}`);
    await expect(count(other)).toHaveText("1");
    others.push(other);
  }
  await page.bringToFront();
  await expect(heading(page)).toHaveText("1 row of Refusals that you have not seen");
  await expect(page.locator(".refusals > li").first()).toContainText(TOKEN);
  await expect(row(page, "linus", TOKEN)).toContainText("2 times, first at ");
  await expect(row(page, "linus", TOKEN)).toContainText("Not seen");
  await expect(row(page, "grace, removed since", "did not fit where the Worker stood")).toHaveCount(1);
  await button(page).click();
  await expect(said(page)).toHaveText(MARKED);
  await expect(count(page)).toHaveCount(0);
  await expect(button(page)).toHaveCount(0);
  await expect(heading(page)).toBeFocused();
  await expect(heading(page)).toHaveText("No Refusals that you have not seen");
  for (const other of others) await expect(count(other)).toHaveCount(0);

  await asksForAnotherTask(home);
  await expect(count(page)).toHaveText("1");
  await expect(row(page, "grace", NOT_ALLOWED).filter({ hasText: "Not seen" })).toContainText(
    "2 times, first at ",
  );
  await guessesTheToken(home, "linus");
  for (const other of others) await expect(count(other)).toHaveText("2");
  expect(loads).toBe(0);
  await expect(page.locator("main")).not.toContainText("a-guess");
  await expect(page.locator("main")).not.toContainText("4242");
});

test("a Refusal that comes between the page and the click still counts", async ({ home, page }) => {
  await opens(home, page);
  await page.route("**/mark-refusals-seen", async (route) => {
    await guessesTheToken(home, "linus");
    await route.continue();
  });
  await button(page).click();
  await expect(said(page)).toHaveText(MARKED);
  await expect(row(page, "linus", TOKEN)).toContainText("3 times");
  await expect(row(page, "linus", TOKEN)).toContainText("Not seen");
  await expect(count(page)).toHaveText("1");
});

test("a row that comes just before the click stops it once", async ({ home, page }) => {
  await opens(home, page);
  const posts = postsOf(page);
  await expectReady(page);
  await page.evaluate(() => {
    const form = document.querySelector<HTMLFormElement>("form[data-seen]");
    const button = form?.querySelector("button");
    if (!form || !button) throw new Error("there is no button");
    button.addEventListener("pointerdown", () => (form.dataset["seen"] = "3.rate"), {
      once: true,
    });
  });
  await button(page).click();
  await expect(said(page)).toContainText("Not sent: the button");
  expect(posts).toEqual([]);
  await expect(count(page)).toHaveText("1");
  await expectReady(page);
  await button(page).dblclick();
  await expect(said(page)).toHaveText(MARKED);
  expect(posts).toHaveLength(1);
});

test("more Refusals of a row that is not seen never stop the button", async ({ home, page }) => {
  await opens(home, page);
  await expectReady(page);
  await page.evaluate(() => {
    const button = document.querySelector("form[data-seen] button");
    if (!button) throw new Error("there is no button");
    new MutationObserver(() => {
      requestAnimationFrame(() => {
        if (button.getAttribute("aria-disabled") !== "false") {
          document.documentElement.dataset["stopped"] = "";
        }
      });
    }).observe(document, { attributes: true, childList: true, characterData: true, subtree: true });
  });
  for (let call = 3; call < 6; call += 1) {
    await guessesTheToken(home, "linus");
    await expect(row(page, "linus", TOKEN)).toContainText(`${call.toString()} times`);
  }
  expect(await page.evaluate(() => "stopped" in document.documentElement.dataset)).toBe(false);
});

test("a Worker that is removed is told of in an open view, and so is its port", async ({
  home,
  page,
}) => {
  const other = await takes(await portOf(home, "linus"));
  await opens(home, page);
  await expect(row(page, "linus", TOKEN)).toHaveCount(1);
  await expect(page.locator("#port-of-linus")).toBeVisible();
  await removes(home, "linus");
  await expect(row(page, "linus, removed since", TOKEN)).toContainText("2 times");
  await expect(row(page, "linus", TOKEN)).toHaveCount(0);
  await expect(page.locator("#port-of-linus")).toHaveCount(0);
  await expect(count(page)).toHaveText("1");
  other.close();
});

test("a press within half a second of a new row is not taken", async ({ home, page }) => {
  await page.clock.install();
  await opens(home, page);
  const posts = postsOf(page);
  await expectReady(page);
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
  const box = await button(page).boundingBox();
  if (box === null) throw new Error("the button is not shown");
  await page.mouse.move(box.x + 20, box.y + box.height / 2);
  await guessesTheToken(home, "grace");
  await expect(count(page)).toHaveText("2");
  await page.clock.runFor(499);
  await page.mouse.down();
  await page.mouse.up();
  await expect(said(page)).toContainText("Not sent: the button");
  await page.clock.runFor(500);
  await expectReady(page);
  expect(posts).toEqual([]);
  await page.mouse.down();
  await page.mouse.up();
  await page.clock.resume();
  await expect(said(page)).toHaveText(MARKED);
  expect(posts).toHaveLength(1);
});

test("a press under a newer sign-in marks nothing, and the next one does", async ({
  context,
  home,
  page,
}) => {
  await opens(home, page);
  await home.signIn(await context.newPage());
  await page.bringToFront();
  await expectReady(page);
  await button(page).click();
  await expect(said(page)).toHaveText(
    "Nothing was marked: you signed in to the board again after this page was opened. The page " +
      "has caught up: press the button once more.",
  );
  await expect(count(page)).toHaveText("1");
  await button(page).click();
  await expect(said(page)).toHaveText(MARKED);
});

test("updates keep the focus and the place in the list, and a Task shows nothing of them", async ({
  home,
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 300 });
  await opens(home, page);
  const link = page.locator("#leftovers").getByRole("link", { name: /Retry failed webhooks/ });
  await link.focus();
  const scrolled = await page.locator("main").evaluate((main) => main.scrollTop);
  expect(scrolled).toBeGreaterThan(0);
  await guessesTheToken(home, "linus");
  await expect(row(page, "linus", TOKEN)).toContainText("3 times");
  await expect(link).toBeFocused();
  expect(await page.locator("main").evaluate((main) => main.scrollTop)).toBe(scrolled);

  await page.locator(".refusals").getByRole("link", { name: "Task 1" }).first().click();
  await expect(panel(page)).toContainText("Measure how long a search takes");
  await expect(panel(page)).not.toContainText(/refus/i);
  await expect(page).toHaveURL(/\/refusals\?task=1#panel$/);
});

test("Leftovers come and go by themselves, with a command to paste", async ({
  context,
  home,
  page,
}) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await opens(home, page);
  const title = page.locator("#leftovers h2");
  const worktree = page.locator(".leftovers > li", { hasText: "A review worktree" });
  const prototype = page.locator(".leftovers > li", { hasText: "A prototype commit" });
  await expect(title).toHaveText("2 Leftovers");
  await expect(worktree).toContainText("Retry failed webhooks");
  await expect(worktree).toContainText(join("review", "3"));
  await expect(prototype.getByText("brig review 2", { exact: true }).first()).toBeVisible();
  await worktree.getByRole("button", { name: /^Copy brig leftover delete/ }).click();
  const command = await page.evaluate(() => navigator.clipboard.readText());
  await expect(said(page)).toHaveText(`Copied: ${command}`);
  expect(command).toMatch(/^brig leftover delete \d+$/);
  await home.brig(...command.split(" ").slice(1));
  await expect(title).toHaveText("1 Leftover");
  await expect(worktree).toHaveCount(0);

  const path = /\n(\/.+)\n/.exec(`\n${await home.brig("review", "2")}\n`)?.[1];
  if (path === undefined) throw new Error("brig review named no path");
  await writeFile(join(path.trim(), "change.txt"), "Mine\n");
  const id = /commit/.test(await prototype.innerText()) ? await prototype.getAttribute("id") : "";
  await home.brig("leftover", "delete", id?.replace("leftover-", "") ?? "");
  await expect(prototype).toHaveCount(0);
  await expect(worktree).toContainText("Try out a queue for the webhooks");
});

test("an Alert command that fails has a line until it works, and so has a taken port", async ({
  home,
  page,
}) => {
  const script = join(home.path, "alert.sh");
  const file = join(home.path, "config.toml");
  const config = await readFile(file, "utf8");
  const command = JSON.stringify(["sh", script, "{title}", "{body}"]);
  await writeFile(file, config.replace(/^alert_command = .*$/m, `alert_command = ${command}`));
  const port = await portOf(home, "grace");
  const other = await takes(port);
  await opens(home, page);
  const taken = page.locator("#port-of-grace");
  const alerts = page.locator("#alert-command");
  await expect(taken).toContainText(`Worker grace: port ${port.toString()} taken`);
  await expect(alerts).toHaveCount(0);

  await expect(home.brig("alert", "test")).rejects.toThrow(/`sh` failed/);
  await expect(alerts).toContainText("The last Alert did not reach you: `sh` failed with exit status");
  await expect(alerts).toContainText("brig alert test");
  await expectReady(page);
  await writeFile(script, "exit 0\n");
  await home.brig("alert", "test");
  await expect(alerts).toHaveCount(0);
  await expect(taken).toBeVisible();
  other.close();
});

test("with Alerts turned off there is no line about them", async ({ home, page }) => {
  const file = join(home.path, "config.toml");
  const config = await readFile(file, "utf8");
  await writeFile(file, config.replace(/^alert_command = .*$/m, "alert_command = []"));
  await opens(home, page);
  await expect(home.brig("alert", "test")).rejects.toThrow(/Alerts are off/);
  await guessesTheToken(home, "linus");
  await expect(row(page, "linus", TOKEN)).toContainText("3 times");
  await expect(page.locator("#troubles")).toHaveCount(0);
});

test("a lost connection stops the button, and it is back with the Coordinator", async ({
  home,
  page,
}) => {
  const coordinator = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, `${coordinator.url}/refusals`);
  await expectReady(page);
  await coordinator.kill();
  await expect(page.locator("#lost-connection")).toBeVisible();
  await expect(button(page)).toBeDisabled();
  await home.keepBoardOn(coordinator.url);
  await home.startCoordinator();
  await expect(page.locator("#lost-connection")).toBeHidden({ timeout: 20_000 });
  await expect(button(page)).toBeEnabled();
  await button(page).click();
  await expect(said(page)).toHaveText(MARKED);
});

test("the view fits every size, with a Task beside it or not", async ({ home, page }) => {
  const url = await opens(home, page);
  for (const size of SIZES) {
    await page.setViewportSize(size);
    await openLive(page, `${url}/refusals`);
    await expectNothingWider(page);
    await button(page).scrollIntoViewIfNeeded();
    await expect(button(page)).toBeInViewport({ ratio: 1 });
    await expectSeen(button(page));
    for (const view of await page.locator("nav a").all()) {
      await expect(view).toBeInViewport({ ratio: 1 });
    }
    await openLive(page, `${url}/refusals?task=1`);
    await expectNothingWider(page);
    await expect(panel(page)).toBeVisible();
  }
});
