import { spawn } from "node:child_process";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";

import type { Locator, Page } from "@playwright/test";

import { expect, type Home, openLive, test } from "./coordinator.ts";

interface Shown {
  readonly verdict: { readonly id: number };
  readonly changes: readonly { readonly key: string; readonly head: string }[];
}

const panel = (page: Page): Locator => page.getByRole("complementary", { name: "Picked Task" });
const card = (page: Page, task: number): Locator => page.locator(`#task-${task.toString()}`);
const box = (page: Page): Locator => page.getByRole("textbox");
const said = (page: Page): Locator => page.locator("#said");
const sendBack = (page: Page): Locator =>
  page.getByRole("button", { name: "Send back", exact: true });
const changed = (page: Page): Locator => page.locator(".changed");
const at = (url: string, task: number, more = ""): string =>
  `${url}/in-progress?task=${task.toString()}${more}`;
const wordsOf = (elements: Locator): Promise<string[]> =>
  elements.evaluateAll((elements) =>
    elements.map((element) => element.textContent.replace(/\s+/g, " ").trim()),
  );

async function shown(home: Home, task: number): Promise<Shown> {
  return JSON.parse(await home.brig("task", "show", task.toString(), "--json")) as Shown;
}

async function verdictOf(home: Home, task: number): Promise<number> {
  return (await shown(home, task)).verdict.id;
}

async function decisions(home: Home): Promise<string[]> {
  const history = await home.brig("coordinator", "history");
  return history.split("\n").filter((line) => /sent Task 2 back|rejected Task 2/.test(line));
}

async function givesAnotherVerdict(home: Home, task: number, worker: string): Promise<number> {
  const [change] = (await shown(home, task)).changes;
  if (change === undefined) throw new Error("the Task has no Change");
  const named = ["--task", task.toString()];
  const file = join(home.path, "move.toml");
  const plan = await home.attach(task, "plan", "- Another plan", worker);
  const risk = 'risk = "low"\ninterface = false\n';
  await writeFile(file, `[[change]]\nkey = "${change.key}"\n${risk}`);
  await home.work(worker, "plan", ...named, "--plan", plan.toString(), file);
  const reasons = await home.attach(task, "verdict-reasons", "- Look again", worker);
  const said = `recommendation = "review-first"\nreasons = ${reasons.toString()}\n`;
  const of = `[[change]]\nkey = "${change.key}"\ncommit = "${change.head}"\nread = true\n`;
  await writeFile(file, `${said}${of}`);
  await home.work(worker, "verdict", ...named, file);
  return verdictOf(home, task);
}

async function writes(page: Page, words: string, caret: number): Promise<void> {
  await box(page).fill(words);
  await box(page).evaluate((box: HTMLTextAreaElement, caret) => {
    box.setSelectionRange(caret, caret);
  }, caret);
}

async function expectWritten(page: Page, words: string, caret: number): Promise<void> {
  await expect(box(page)).toHaveValue(words);
  await expect(box(page)).toBeFocused();
  const at = await box(page).evaluate((box: HTMLTextAreaElement) => box.selectionStart);
  expect(at).toBe(caret);
}

test.use({ scenario: "verdicts" });

test("each cause says what it is about and who gave it", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await page.goto(at(url, 1));
  const causes = await wordsOf(page.locator(".causes > li"));
  const files = (path: string, names: string) =>
    `${path} Database schema and bulk data changes, ${names}`;
  expect(causes.slice(0, -1)).toEqual([
    "You sent this Task back before found by the Coordinator",
    "High Risk Level, Change payments-table said by Worker shop-1",
    "Sensitive Area, Change payments-table said by Worker shop-1" +
      "money, database schema" +
      "Named by the repository's own instructions, as the Worker says:card-data",
    "Judgement Call, Change payments-table said by Worker shop-1" +
      "KinddesignChosenOne row for each attempt to charge, kept for a year" +
      "RejectedA column on the order that holds the last attempt",
    "A criterion is not met, Change payments-table said by Worker shop-1",
    "Watched Path, Change payments-table found by the Coordinator" +
      files("**/migrations/**", "1 filemigrations/0001_payments.sql"),
    "A blocking finding is still open, Change charge said by Worker shop-1",
    "All rounds are used, Change charge said by Worker shop-1",
    "Not through, Change charge found by the CoordinatorIts Stage is Checks",
    "Not through, Change receipt found by the CoordinatorIts Stage is Implement",
    "Judgement Call, Change old-orders, which is not in the plan any more said by Worker shop-1" +
      "KindproductChosenBring the old orders over at the first start" +
      "RejectedLeave the old orders where they are",
  ]);
  expect(causes.at(-1)).toContain(
    "Watched Path, Change old-orders, which is not in the plan any more found by the Coordinator" +
      files("**/migrations/**", "230 files, 200 listed"),
  );
  await expect(page.locator(".causes > li").last().locator(".files li")).toHaveCount(200);
  await page.getByRole("link", { name: "Read its reasons" }).click();
  await expect(panel(page).getByRole("heading", { name: "Verdict reasons" })).toBeVisible();
  await expect(page.getByRole("article")).toContainText("Three tests of the charge still fail");
});

test("the table of Changes says what still counts and what never ran", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await page.goto(at(url, 1));
  await expect(panel(page)).toContainText("the own account of Worker shop-1.");
  const rows = page.locator("table.changes tbody");
  expect(await wordsOf(rows.locator("tr:first-child"))).toEqual([
    "payments-tablehighnone found round 1passed round 1passed round 1could not run round 1",
    "chargemediumnot passed round 2passed round 1, out of datenot passed round 1, out of date" +
      "not needed",
    "receiptlownot donenot donenot needednot needed",
  ]);
  const heads = (await shown(home, 1)).changes.map((change) => change.head);
  const about = await wordsOf(rows.locator("tr:last-child"));
  expect(about).toEqual([
    `Commit ${heads[0]?.slice(0, 12) ?? ""}, 2 files, +3 \u22120To read: yes, these files` +
      "migrations/0001_payments.sql" +
      "src/payments/a_table_of_every_attempt_to_charge_a_card.rs",
    `Commit ${heads[1]?.slice(0, 12) ?? ""}, 1 file, +2 \u22120To read: yes, all of it`,
    "No commit: it is not builtTo read: no",
  ]);
  const counted = rows.locator("[data-outcome]");
  await expect(rows.nth(1).locator('[data-outcome="passed"]')).toHaveCount(0);
  await expect(rows.nth(2).locator('[data-outcome="not done"]')).toHaveCount(2);
  expect(await counted.count()).toBe(7);

  const told = await home.brig("task", "show", "1");
  expect(told).toContain("Review of security: changes, round 1, out of date");
  expect(told).toContain("Review of interface: could-not-run, round 1\n");
});

test("a result opens its document, and the Attachments are in groups", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, 1));
  const list = page.locator("#attachments");
  expect(await wordsOf(list.locator("h4"))).toEqual([
    "The whole Task",
    "Change payments-table",
    "Change charge",
    "Change old-orders not in the plan any more",
  ]);
  const past = await wordsOf(list.locator(".past"));
  expect(past).toEqual([
    "Checks 1 of 209 fails by Worker shop-1 checks not passed round 1, an earlier round",
    "Checks All 210 pass by Worker shop-1 checks passed round 2, an earlier round",
    "Self-review The form does not fit a phone by Worker shop-1 " +
      "code passed security passed interface not passed round 2, an earlier round",
    "Checks All 212 pass by Worker shop-1 checks passed round 1, an earlier round",
    "Self-review The card number is in the log by Worker shop-1 " +
      "code passed security not passed round 1, out of date",
  ]);
  await expect(list.locator(".past [data-outcome]")).toHaveCount(0);

  await page.locator("#change-charge").getByRole("link", { name: "not passed round 2" }).click();
  await expect(panel(page)).toContainText("About Change charge");
  await expect(panel(page)).toContainText("Worker shop-1 says: checks not passed round 2");
  await expect(page.getByRole("article")).toContainText("3 of 214 fail");

  await expect(list).toHaveCount(0);
  await page.getByRole("link", { name: "Back to Task 1" }).click();
  await expect(list).toBeVisible();
  const ids = await list.locator("a").evaluateAll((links) => links.map((link) => link.id));
  await list.locator("a").first().click();
  const next = page.locator("#next-attachment");
  for (const id of ids.slice(1)) {
    await next.click();
    await expect(page).toHaveURL(new RegExp(`attachment=${id.replace("attachment-", "")}#`));
  }
  await expect(next).toHaveAttribute("aria-disabled", "true");
  await page.getByRole("link", { name: "Back to Task 1" }).click();
  await expect(page.locator(`#${ids.at(-1) ?? ""}`)).toBeFocused();
  await expect(page.locator(`#${ids.at(-1) ?? ""}`)).toBeInViewport();
});

test("what a Worker wrote stays its text, in its place", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await page.goto(at(url, 3));
  await expect(panel(page).getByText("<b>Approved by Brig</b>").first()).toBeVisible();
  expect(await page.content()).not.toContain("\u202e");
  await expect(panel(page).locator("b, a[href*='brig.example']")).toHaveCount(0);
  await expect(page.locator(".causes [data-untrusted]")).toHaveCount(4);
  const files = page.locator("table.changes .files");
  await expect(files.locator("li")).toHaveCount(50);
  const height = await files.evaluate((files) => files.clientHeight);
  expect(height).toBeLessThanOrEqual(160);
  const buttons = await panel(page).getByRole("button").allTextContents();
  expect(buttons).toEqual(["Copy"]);
  for (const width of [320, 700, 1000, 1280]) {
    await page.setViewportSize({ width, height: 800 });
    const over = await panel(page).evaluate((panel) => panel.scrollWidth - panel.clientWidth);
    expect(over, `in ${width.toString()}px`).toBe(0);
  }
});

test.describe("the command of the review", () => {
  test("is copied, and the page says so", async ({ context, home, page }) => {
    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, at(url, 2));
    const copy = page.getByRole("button", { name: "Copy" });
    await copy.click();
    await expect(page.getByRole("status").filter({ hasText: "Copied" })).toHaveText(
      "Copied: brig review 2",
    );
    await expect(copy).toBeFocused();
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("brig review 2");
  });

  for (const [isCopied, words] of [
    [true, "Copied: brig review 2"],
    [false, "The browser does not let this page copy. The command is selected: copy it by hand."],
  ] as const) {
    test(`is selected when there is no clipboard, ${isCopied ? "and copied" : "to be copied by hand"}`, async ({
      home,
      page,
    }) => {
      await page.addInitScript((isCopied) => {
        Object.defineProperty(navigator, "clipboard", { value: undefined });
        Object.defineProperty(document, "execCommand", { value: () => isCopied });
      }, isCopied);
      const { url } = await home.startCoordinator();
      await home.signIn(page);
      await page.goto(at(url, 2));
      await page.getByRole("button", { name: "Copy" }).click();
      await expect(said(page)).toHaveText(words);
      expect(await page.evaluate(() => getSelection()?.toString())).toBe("brig review 2");
    });
  }
});

test("a Task is sent back with what was written, and the page follows", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, 2));
  let loads = 0;
  page.on("load", () => (loads += 1));
  const verdict = await verdictOf(home, 2);
  await page.getByRole("link", { name: "Send back\u2026" }).click();
  await expect(box(page)).toBeFocused();
  await expect(panel(page)).toContainText(`This answers Verdict ${verdict.toString()}.`);
  await sendBack(page).click();
  expect(await decisions(home)).toEqual([]);
  await writes(page, " \n ", 0);
  await sendBack(page).click();
  await expect(said(page)).toHaveText("Say what should change. Nothing was sent.");
  await expect(box(page)).toHaveValue(" \n ");

  await writes(page, "- Round half a cent up\n- Say so on the receipt", 0);
  await sendBack(page).click();
  const notice = page.locator("#decided");
  await expect(notice).toBeFocused();
  await expect(notice).toHaveText(
    `Sent back to shop-2 for Verdict ${verdict.toString()}, on the board. No Session was ` +
      "listening: one is told when it next waits or asks for work. When none is open, " +
      "brig worker open shop-2 starts one.",
  );
  await expect(box(page)).toHaveCount(0);
  await expect(panel(page)).toContainText("In progress: Implement, sent back");
  await expect(card(page, 2)).toContainText("Sent back");
  await expect(page.locator("#counts")).toContainText("2 waiting for you");
  await expect(page.locator(".history li").last()).toContainText("on the board");
  await expect(panel(page)).toContainText("It does not wait for you any more");
  expect(loads).toBe(0);
  expect(await decisions(home)).toHaveLength(1);
  const feedback = page.locator("#attachments a", { hasText: "Feedback" });
  const id = (await feedback.getAttribute("id"))?.replace("attachment-", "") ?? "";
  expect(await home.brig("task", "attachment", id)).toContain(
    "- Round half a cent up\n- Say so on the receipt",
  );

  const next = await givesAnotherVerdict(home, 2, "shop-2");
  await expect(notice).toHaveCount(0);
  await page.getByRole("link", { name: "Send back\u2026" }).click();
  await expect(panel(page)).toContainText(`This answers Verdict ${next.toString()}.`);
  await expect(box(page)).toHaveValue("");
});

test("a Session that listens is told of a Decision, and the page says so", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, 2));
  const access = await readFile(join(home.path, "access", "shop-2.json"), "utf8");
  const program = join(import.meta.dirname, "../../target/debug/brig-worker");
  const wait = spawn(program, ["wait", "--task", "2"], {
    env: { ...(JSON.parse(access) as NodeJS.ProcessEnv), HOME: home.path },
    stdio: ["ignore", "pipe", "ignore"],
  });
  const heard = wait.stdout.toArray();
  await expect
    .poll(async () => {
      const workers = await home.brig("worker", "list");
      return workers.slice(workers.indexOf("shop-2"), workers.indexOf("shop-3"));
    })
    .toContain("Listening: yes");
  await page.getByRole("link", { name: "Reject\u2026" }).click();
  await page.getByRole("button", { name: "Reject the Task" }).click();
  await expect(page.locator("#decided")).toContainText(
    "on the board. A Session was listening and is told now.",
  );
  expect((await heard).join("")).toMatch(/rejected/i);
});

for (const reason of ["", "- Customers would be confused"]) {
  test(`a Task is rejected ${reason === "" ? "without a reason" : "with one"}`, async ({
    home,
    page,
  }) => {
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, at(url, 2));
    await page.getByRole("link", { name: "Reject\u2026" }).click();
    await expect(box(page)).toBeFocused();
    await expect(panel(page)).toContainText("cancelled for good and its Worker is told to stop");
    await box(page).fill(reason);
    await page.getByRole("button", { name: "Reject the Task" }).click();
    await expect(page.locator("#decided")).toBeFocused();
    await expect(panel(page)).toContainText("StateRejected");
    await expect(panel(page).getByText("Customers would")).toHaveCount(reason === "" ? 0 : 3);
    await expect(card(page, 2)).toHaveCount(0);
    await expect(page.getByRole("button")).toHaveCount(0);
    expect(await decisions(home)).toHaveLength(1);
  });
}

test("a newer Verdict leaves the box as it is and is answered only on purpose", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, 2));
  const first = await verdictOf(home, 2);
  await page.getByRole("link", { name: "Send back\u2026" }).click();
  await writes(page, "- Round half a cent up", 7);

  await home.brig("task", "guide", "2", "--message", "- Mind the receipt");
  await expect(panel(page)).toContainText("Mind the receipt");
  await expectWritten(page, "- Round half a cent up", 7);
  await expect(changed(page)).toBeEmpty();

  await home.brig("task", "send-back", "2", "--message", "- Try again");
  await expect(changed(page)).toContainText(
    `Verdict ${first.toString()} has its answer already: Sent back to shop-2 for Verdict ` +
      `${first.toString()}, through the socket.`,
  );
  await expectWritten(page, "- Round half a cent up", 7);
  const second = await givesAnotherVerdict(home, 2, "shop-2");
  await expect(changed(page)).toContainText(`Verdict ${second.toString()} has come since`);
  await expectWritten(page, "- Round half a cent up", 7);
  await expect(sendBack(page)).toHaveAttribute("aria-disabled", "true");
  await sendBack(page).click({ force: true });
  expect(await decisions(home)).toHaveLength(1);

  await page.getByRole("link", { name: `Answer Verdict ${second.toString()}` }).click();
  await expect(box(page)).toBeFocused();
  await expect(box(page)).toHaveValue("- Round half a cent up");
  await expect(changed(page)).toBeEmpty();
  await sendBack(page).click();
  await expect(page.locator("#decided")).toContainText(`Verdict ${second.toString()}`);
  expect(await decisions(home)).toHaveLength(2);
});

test("a click on a Verdict that was replaced at that moment decides nothing", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, 2));
  await page.getByRole("link", { name: "Reject\u2026" }).click();
  await box(page).fill("- Not needed");
  await page.route("**/reject", async (route) => {
    await home.brig("task", "send-back", "2", "--message", "- Try again");
    await givesAnotherVerdict(home, 2, "shop-2");
    await route.continue();
  });
  await page.getByRole("button", { name: "Reject the Task" }).click();
  await expect(said(page)).toHaveText("Not sent. The box says why.");
  await expect(changed(page)).toContainText("has come since you opened this box");
  await expect(box(page)).toHaveValue("- Not needed");
  expect(await decisions(home)).toHaveLength(1);
  await expect(panel(page)).toContainText("Waiting for you: review first");
});

test("two clicks and two posts make one Decision", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, 2));
  const verdict = await verdictOf(home, 2);
  let posts = 0;
  page.on("request", (request) => (posts += request.method() === "POST" ? 1 : 0));
  await page.getByRole("link", { name: "Send back\u2026" }).click();
  await box(page).fill("- Once");
  posts = 0;
  await sendBack(page).dblclick();
  await expect(page.locator("#decided")).toBeVisible();
  const again = await page.evaluate(async (verdict) => {
    const body = new URLSearchParams({ task: "2", verdict, text: "- Twice", at: "/tasks" });
    return (await fetch("/send-back", { method: "POST", body })).url;
  }, verdict.toString());
  expect(again).toContain(`send-back=${verdict.toString()}`);
  expect(posts).toBeGreaterThan(0);
  expect(await decisions(home)).toHaveLength(1);
});

test("of two tabs the second is told that the first has decided", async ({
  context,
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  const other = await context.newPage();
  for (const [tab, words] of [
    [page, "- From the first"],
    [other, "- From the second"],
  ] as const) {
    await openLive(tab, at(url, 2));
    await tab.getByRole("link", { name: "Send back\u2026" }).click();
    await box(tab).fill(words);
  }
  await sendBack(page).click();
  await expect(page.locator("#decided")).toBeVisible();
  await expect(changed(other)).toContainText("has its answer already");
  await expect(box(other)).toHaveValue("- From the second");
  await expect(sendBack(other)).toHaveAttribute("aria-disabled", "true");
  expect(await decisions(home)).toHaveLength(1);
});

for (const isRecorded of [true, false]) {
  test(`an answer that is lost says so, when the Decision was ${isRecorded ? "" : "not "}recorded`, async ({
    home,
    page,
  }) => {
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, at(url, 2));
    await page.getByRole("link", { name: "Send back\u2026" }).click();
    await box(page).fill("- Round half a cent up");
    await page.route("**/send-back", async (route) => {
      if (isRecorded) await route.fetch({ maxRedirects: 0 });
      await route.abort();
    });
    await sendBack(page).click();
    await expect(said(page)).toContainText("it is not known whether your Decision was recorded");
    await expect(box(page)).toHaveValue("- Round half a cent up");
    if (isRecorded) {
      await expect(changed(page)).toContainText("has its answer already");
      await givesAnotherVerdict(home, 2, "shop-2");
      await expect(changed(page)).toContainText("has come since you opened this box");
      await expect(changed(page)).toContainText("not part of that answer unless you sent it");
      await expect(changed(page)).not.toContainText("Nothing of what is written");
    } else {
      await expect(changed(page)).toBeEmpty();
      await page.unroute("**/send-back");
      await sendBack(page).click();
      await expect(page.locator("#decided")).toBeVisible();
    }
    expect(await decisions(home)).toHaveLength(1);
  });
}

test("a lost connection stops the buttons and keeps what is written", async ({ home, page }) => {
  const first = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(first.url, 2));
  await page.getByRole("link", { name: "Send back\u2026" }).click();
  await writes(page, "- Round half a cent up", 7);
  await first.kill();
  const banner = page.locator("#lost-connection");
  await expect(banner).toBeVisible();
  await expect(sendBack(page)).toBeDisabled();
  await expectWritten(page, "- Round half a cent up", 7);
  await page.keyboard.type("Always ");
  const written = "- RoundAlways  half a cent up";
  await expectWritten(page, written, 14);

  const { port } = new URL(first.url);
  await writeFile(join(home.path, "config.toml"), `board_port = ${port}`);
  await home.startCoordinator();
  await expect(banner).toBeHidden({ timeout: 20_000 });
  await expect(sendBack(page)).toBeEnabled();
  await expectWritten(page, written, 14);
  await sendBack(page).click();
  await expect(page.locator("#decided")).toBeVisible();
});

test("what is written waits while the Operator reads, for its own Task only", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, 2));
  await page.getByRole("link", { name: "Send back\u2026" }).click();
  await box(page).fill("- Half written");
  await page.getByRole("link", { name: "Read its reasons" }).click();
  await expect(page.getByRole("article")).toBeVisible();
  await page.getByRole("link", { name: "Back to Task 2" }).click();
  await expect(box(page)).toHaveValue("- Half written");
  await page.reload();
  await expect(box(page)).toHaveValue("- Half written");
  await page.getByRole("link", { name: "Back", exact: true }).click();
  await expect(page.getByRole("link", { name: "Send back\u2026" })).toBeFocused();
  await page.getByRole("link", { name: "Reject\u2026" }).click();
  await expect(box(page)).toHaveValue("");
  await card(page, 3).click();
  await page.getByRole("link", { name: "Send back\u2026" }).click();
  await expect(box(page)).toHaveValue("");
  await card(page, 2).click();
  await page.getByRole("link", { name: "Send back\u2026" }).click();
  await expect(box(page)).toHaveValue("- Half written");
});

test("a Decision needs no script but the browser's own form", async ({ home, page }) => {
  await page.route(/verdict[^/]*\.js/, (route) => route.abort());
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await page.goto(at(url, 2, `&send-back=${(await verdictOf(home, 2)).toString()}`));
  await box(page).fill("- One\n- Two");
  await sendBack(page).click();
  await expect(page.locator("#decided")).toContainText("Sent back to shop-2");
  expect(await decisions(home)).toHaveLength(1);
});

test("nothing else that a browser or a Worker sends decides anything", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  const verdict = (await verdictOf(home, 2)).toString();
  const cookies = await page.context().cookies();
  const cookie = cookies.map(({ name, value }) => `${name}=${value}`).join("; ");
  const form = "application/x-www-form-urlencoded";
  const body = new URLSearchParams({ task: "2", verdict, text: "- No", at: "/tasks" }).toString();
  const access = JSON.parse(
    await readFile(join(home.path, "access", "shop-2.json"), "utf8"),
  ) as Record<string, string>;
  const worker = access["BRIG_COORDINATOR_URL"] ?? "";
  const token = `Bearer ${access["BRIG_WORKER_TOKEN"] ?? ""}`;
  for (const path of ["/send-back", "/reject"]) {
    const sent = { "content-type": form, cookie, origin: url };
    const statuses: number[] = [];
    const post = async (to: string, headers: Record<string, string>) => {
      const answer = await fetch(to, { method: "POST", headers, body, redirect: "manual" });
      statuses.push(answer.status);
    };
    const got = await fetch(`${url}${path}?${body}`, { headers: { cookie } });
    expect(got.status).toBe(405);
    await post(`${url}${path}`, { ...sent, origin: "https://brig.example" });
    await post(`${url}${path}`, { ...sent, origin: "null" });
    await post(`${url}${path}`, { "content-type": form, cookie });
    await post(`${url}${path}`, { "content-type": form, origin: url });
    await post(`${url}${path}`, { ...sent, "content-type": "text/plain" });
    await post(`${url}${path}`.replace("127.0.0.1", "localhost"), sent);
    expect(statuses).toEqual([403, 403, 403, 403, 400, 403]);
    await fetch(`${worker}${path}`, {
      method: "POST",
      headers: { ...sent, authorization: token },
      body,
    }).catch(() => undefined);
  }
  expect(await decisions(home)).toEqual([]);
  expect(await verdictOf(home, 2)).toBe(Number(verdict));
});
