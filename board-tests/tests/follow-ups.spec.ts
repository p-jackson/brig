import { writeFile } from "node:fs/promises";
import { join } from "node:path";

import type { Locator, Page } from "@playwright/test";

import { expect, expectSeen, type Home, openLive, test } from "./coordinator.ts";
import { changed, postsOf, said, slowly } from "./verdicts.ts";

const entry = (page: Page, text: string): Locator =>
  page.locator(".follow-ups > li", { hasText: text });
const title = (page: Page): Locator => page.getByRole("textbox", { name: "Title" });
const description = (page: Page): Locator => page.getByRole("textbox", { name: "Description" });
const pick = (page: Page, name: string): Locator => page.getByRole("combobox", { name });
const sends = (page: Page): Locator => page.getByRole("button", { name: /^Add the Task/ });
const count = (page: Page): Locator => page.locator("#follow-up-count");
const opener = (page: Page, text: string): Locator =>
  entry(page, text).getByRole("link", { name: /^Add as Task/ });
const dealtWith = (page: Page, text: string): Locator =>
  entry(page, text).getByRole("button", { name: /^Dealt with/ });
const fold = (page: Page): Locator => page.locator("#dealt-with");

async function idOf(page: Page, text: string): Promise<number> {
  const id = await entry(page, text).getAttribute("id");
  return Number(id?.replace("item-", ""));
}

async function opens(home: Home, page: Page): Promise<string> {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, `${url}/follow-ups`);
  return url;
}

async function tasks(home: Home): Promise<string> {
  return home.brig("task", "list", "--all");
}

async function expectToDealWith(home: Home, id: number): Promise<void> {
  expect(await home.brig("follow-up", "list")).toMatch(
    new RegExp(`^ *${id.toString()} +not dealt with`, "m"),
  );
}

async function fills(page: Page, name: string): Promise<void> {
  await title(page).fill(name);
  await pick(page, "Task Kind").selectOption("report");
}

test.use({ scenario: "follow-ups" });

test("a Follow-up becomes a Task in the Operator's own words, with no reload", async ({
  home,
  page,
}) => {
  let loads = 0;
  await opens(home, page);
  page.on("load", () => (loads += 1));
  await expect(count(page)).toHaveText("5");
  const id = await idOf(page, "rounds twice");
  await opener(page, "rounds twice").click();
  await expect(title(page)).toBeFocused();
  await expect(title(page)).toHaveValue("");
  await expect(pick(page, "Project")).toHaveValue("shop");
  await expect(pick(page, "Repository")).toHaveValue("shop");
  await expect(pick(page, "Task Kind")).toHaveValue("");
  await expect(pick(page, "Priority")).toHaveValue("normal");
  await expect(description(page)).toHaveValue(/^## The refund page rounds twice\n\nA refund of \*\*/);

  await title(page).fill("Round the refund once");
  await title(page).press("Enter");
  await sends(page).click();
  await expect(said(page)).toHaveText("Pick a Task Kind first. Nothing was added.");
  await expect(title(page)).toHaveValue("Round the refund once");
  await pick(page, "Task Kind").selectOption("pull-request");
  await description(page).fill("- Round the total and not the lines");
  await sends(page).click();
  const notice = page.locator("#added");
  await expect(notice).toBeFocused();
  await expect(notice).toContainText(/Added as Task \d+ to Project shop/);
  await expect(count(page)).toHaveText("4");
  await expect(entry(page, "rounds twice")).toHaveCount(0);
  expect(loads).toBe(0);
  const task = /Task (\d+)/.exec(await notice.innerText())?.[1] ?? "";
  const shown = await home.brig("task", "show", task);
  expect(shown).toContain("Round the refund once");
  expect(shown).toContain("- Round the total and not the lines");
  await fold(page).click();
  await expect(page.locator(`#item-${id.toString()}`)).toContainText(`It became Task ${task}.`);
});

test("what is written stays apart for each Follow-up, over views, updates and a reload", async ({
  home,
  page,
}) => {
  const url = await opens(home, page);
  const id = await idOf(page, "pressed twice");
  await opener(page, "rounds twice").click();
  await fills(page, "Round once");
  await pick(page, "Repository").selectOption("");
  await opener(page, "pressed twice").click();
  await expect(title(page)).toHaveValue("");
  await title(page).fill("Press once");
  await expect(opener(page, "rounds twice")).toContainText("What you wrote is kept");

  await home.attach(4, "follow-up", "- Something new that was noticed", "linus");
  await expect(count(page)).toHaveText("6");
  await expect(title(page)).toHaveValue("Press once");
  await expect(title(page)).toBeFocused();
  await page.getByRole("link", { name: "All Tasks" }).click();
  await expect(page).toHaveURL(`${url}/tasks`);
  await page.locator("#view-follow-ups").click();
  await opener(page, "rounds twice").click();
  await expect(title(page)).toHaveValue("Round once");
  await expect(pick(page, "Task Kind")).toHaveValue("report");
  await expect(pick(page, "Repository")).toHaveValue("");
  await page.reload();
  await expect(page.locator("form[data-box]")).toHaveCount(0);
  await opener(page, "pressed twice").click();
  await expect(title(page)).toHaveValue("Press once");
  await expect(pick(page, "Task Kind")).toHaveValue("");
  await expectToDealWith(home, id);
});

test("one Follow-up is added once, by a double click, two tabs or the command line", async ({
  context,
  home,
  page,
}) => {
  const url = await opens(home, page);
  const posts = postsOf(page);
  const other = await context.newPage();
  await openLive(other, `${url}/follow-ups`);
  for (const tab of [page, other]) {
    await opener(tab, "pressed twice").click();
    await fills(tab, "Press once");
  }
  await page.bringToFront();
  await expect(sends(page)).toHaveAttribute("aria-disabled", "false");
  await sends(page).dblclick();
  await expect(page.locator("#added")).toBeVisible();
  expect(posts).toHaveLength(1);
  await expect(changed(other)).toContainText("This Follow-up has become Task");
  await expect(title(other)).toHaveValue("Press once");
  await expect(sends(other)).toHaveAttribute("aria-disabled", "true");
  expect((await tasks(home)).split("Press once")).toHaveLength(2);

  await opener(page, "rounds twice").click();
  await fills(page, "Round once");
  const id = await idOf(page, "rounds twice");
  await home.brig("follow-up", "done", id.toString());
  await expect(changed(page)).toContainText("This Follow-up is marked as dealt with.");
  await expect(title(page)).toHaveValue("Round once");
  await home.brig("follow-up", "undo", id.toString());
  await expect(changed(page)).toBeEmpty();
  await sends(page).click();
  await expect(page.locator("#added")).toContainText(`Follow-up ${id.toString()} is dealt with`);
});

test("a lost answer is called one, and a second press adds nothing more", async ({
  home,
  page,
}) => {
  await opens(home, page);
  await opener(page, "rounds twice").click();
  await fills(page, "Round once");
  await page.route("**/add-task", async (route) => {
    await route.fetch({ maxRedirects: 0 });
    await route.abort();
  });
  await sends(page).click();
  await expect(said(page)).toContainText("The answer was lost, so it is not known whether the Task");
  await expect(changed(page)).toContainText("This Follow-up has become Task");
  await expect(title(page)).toHaveValue("Round once");
  await expect(sends(page)).toHaveAttribute("aria-disabled", "true");
  expect((await tasks(home)).split("Round once")).toHaveLength(2);
});

test("a Repository that is removed meanwhile adds nothing and keeps what was written", async ({
  home,
  page,
}) => {
  await opens(home, page);
  const id = await idOf(page, "rounds twice");
  await opener(page, "rounds twice").click();
  await fills(page, "Round once");
  await pick(page, "Repository").selectOption("website");
  await home.brig("repo", "remove", "website");
  await expect(pick(page, "Repository").locator("option[value=website]")).toHaveCount(0);
  await expect(pick(page, "Repository")).toHaveValue("");
  await sends(page).click();
  await expect(said(page)).toContainText("The Repository that was picked is not registered any more.");
  await expect(title(page)).toHaveValue("Round once");
  await expectToDealWith(home, id);
});

test("no address opens the form or puts a word in it", async ({ home, page }) => {
  const url = await opens(home, page);
  const id = await idOf(page, "rounds twice");
  await page.goto(`${url}/follow-ups?add=${id.toString()}&title=Pwned&description=Pwned`);
  await expect(page).toHaveURL(`${url}/follow-ups#view-follow-ups`);
  await expect(page.locator("form[data-box]")).toHaveCount(0);
  await opener(page, "rounds twice").click();
  await expect(title(page)).toBeVisible();
  await page.getByRole("link", { name: "Back", exact: true }).click();
  await expect(opener(page, "rounds twice")).toBeFocused();
  await page.goBack();
  await expect(page.locator(".unopened")).toBeVisible();
  await expect(sends(page)).toHaveAttribute("aria-disabled", "true");
});

test("what is not drawn is written out in the form, and is stored as it stands there", async ({
  home,
  page,
}) => {
  await opens(home, page);
  const text = "every address a customer";
  await expect(entry(page, text)).toContainText("There are characters in it that are not drawn.");
  await opener(page, text).click();
  await expect(description(page)).toHaveValue(/typed\[U\+200B\], the mistaken/);
  await fills(page, "Delete old addresses");
  const whole = await description(page).inputValue();
  await description(page).fill(`${whole}\u202e`);
  await sends(page).click();
  await expect(said(page)).toContainText(
    "`description` has a character that is not drawn, [U+202E], on line 5.",
  );
  await description(page).fill(whole);
  await sends(page).click();
  await expect(page.locator("#added")).toBeVisible();
  expect(await tasks(home)).toContain("Delete old addresses");
});

for (const width of [320, 700, 901, 1400]) {
  test(`the warning stands in the button and all of the text above it, ${width.toString()} wide`, async ({
    home,
    page,
  }) => {
    await page.setViewportSize({ width, height: 700 });
    await opens(home, page);
    await opener(page, "every address a customer").click();
    await sends(page).scrollIntoViewIfNeeded();
    await expectSeen(sends(page));
    await expect(sends(page)).toContainText("Every Worker on the Project may read it");
    await expect(page.getByText("counts as your own words")).toBeInViewport({ ratio: 1 });
    const isWhole = await description(page).evaluate(
      (box) => box.scrollHeight <= box.clientHeight && box.scrollWidth <= box.clientWidth,
    );
    expect(isWhole).toBe(true);
    const isWide = await page.evaluate(
      () => document.documentElement.scrollWidth > document.documentElement.clientWidth,
    );
    expect(isWide).toBe(false);
  });
}

test("Dealt with folds a Follow-up away and Undo brings it back", async ({ home, page }) => {
  await opens(home, page);
  const id = await idOf(page, "calls the basket");
  await dealtWith(page, "calls the basket").click();
  await expect(entry(page, "calls the basket")).toHaveCount(0);
  await expect(count(page)).toHaveText("4");
  await expect(said(page)).toContainText(`Follow-up ${id.toString()} is dealt with.`);
  await expect(fold(page)).toHaveText("Dealt with (3)");
  await expect(fold(page)).toHaveAttribute("aria-expanded", "false");
  await fold(page).click();
  await expect(fold(page)).toHaveAttribute("aria-expanded", "true");
  const undo = entry(page, "calls the basket").getByRole("button", { name: /^Undo/ });
  await undo.click();
  await expect(count(page)).toHaveText("5");
  await expect(said(page)).toHaveText(`Follow-up ${id.toString()} is to be dealt with again.`);
  await expect(dealtWith(page, "calls the basket")).toBeVisible();

  const old = entry(page, "settings of the old queue");
  await expect(old).toContainText("Written by Worker grace");
  await old.getByRole("button", { name: /^Undo/ }).click();
  await opener(page, "settings of the old queue").click();
  await expect(page.getByText(/It became Task \d+ before, and that was undone/)).toBeVisible();
  expect(await tasks(home)).toContain("Remove the settings of the old queue");
});

test("a double click on Dealt with does not take the next one too", async ({ home, page }) => {
  await opens(home, page);
  const posts = postsOf(page);
  await dealtWith(page, "rounds twice").dblclick();
  await expect(count(page)).toHaveText("4");
  await page.waitForTimeout(500);
  await expect(count(page)).toHaveText("4");
  expect(posts.length).toBeLessThanOrEqual(1);
});

test("new ones, and what the command line does, show up by themselves", async ({ home, page }) => {
  await opens(home, page);
  const id = await home.attach(4, "follow-up", "- <b>Look</b> at [this](https://a.example/)", "linus");
  await expect(count(page)).toHaveText("6");
  const added = page.locator(`#item-${id.toString()}`);
  await expect(added).toContainText("<b>Look</b> at this (https://a.example/)");
  await expect(added).toContainText("Written by Worker linus");
  await expect(added.locator("a[href^=http]")).toHaveCount(0);
  await home.brig("follow-up", "done", id.toString());
  await expect(count(page)).toHaveText("5");
  await expect(added).toHaveCount(0);
});

test("Copy gives the text with its Task and pull requests, and marks nothing", async ({
  context,
  home,
  page,
}) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await opens(home, page);
  const id = await idOf(page, "calls the basket");
  await entry(page, "calls the basket").getByRole("button", { name: /^Copy/ }).click();
  await expect(said(page)).toHaveText(
    `Copied Follow-up ${id.toString()}, with its Task and pull requests.`,
  );
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(
    "- The order page calls the basket a \u201ctrolley\u201d\n\n" +
      "Written by Worker ada on Task 1: Charge a card only once\n" +
      "https://github.com/corner-shop/shop/pull/41\nhttps://github.com/corner-shop/shop/pull/42",
  );
  await expectToDealWith(home, id);
});

for (const isCopied of [true, false]) {
  test(`without the clipboard, Copy ${isCopied ? "uses the old way" : "selects the text"}`, async ({
    home,
    page,
  }) => {
    await page.addInitScript((isCopied) => {
      Object.defineProperty(navigator, "clipboard", { value: undefined });
      Object.defineProperty(document, "execCommand", { value: () => isCopied });
    }, isCopied);
    await opens(home, page);
    await entry(page, "calls the basket").getByRole("button", { name: /^Copy/ }).click();
    const dialog = page.getByRole("dialog");
    if (isCopied) {
      await expect(said(page)).toContainText("Copied Follow-up");
      await expect(dialog).toHaveCount(0);
      return;
    }
    await expect(dialog).toContainText("The text is selected: copy it by hand.");
    await expect(dialog.getByRole("textbox")).toBeFocused();
    await expect(dialog.getByRole("textbox")).toHaveValue(/shop\/pull\/42$/);
    await dialog.getByRole("button", { name: "Close" }).click();
    await expect(dialog).toHaveCount(0);
  });
}

test("a lost connection stops what changes anything and keeps what was written", async ({
  home,
  page,
}) => {
  const coordinator = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, `${coordinator.url}/follow-ups`);
  await opener(page, "rounds twice").click();
  await fills(page, "Round once");
  await coordinator.kill();
  await expect(page.locator("#lost-connection")).toBeVisible();
  await expect(sends(page)).toBeDisabled();
  await expect(dealtWith(page, "calls the basket")).toBeDisabled();
  await title(page).fill("Round only once");
  await entry(page, "calls the basket").getByRole("button", { name: /^Copy/ }).click();
  await expect(said(page)).toContainText("Nothing was copied");
  const port = new URL(coordinator.url).port;
  await writeFile(join(home.path, "config.toml"), `board_port = ${port}`);
  await home.startCoordinator();
  await expect(page.locator("#lost-connection")).toBeHidden({ timeout: 20_000 });
  await expect(title(page)).toHaveValue("Round only once");
  await expect(dealtWith(page, "calls the basket")).toBeEnabled();
});

test("leaving while an add is under way keeps it whole", async ({ home, page }) => {
  await opens(home, page);
  await opener(page, "rounds twice").click();
  await fills(page, "Round once");
  const go = await slowly(page, "**/add-task");
  await sends(page).click();
  await expect(title(page)).toHaveAttribute("readonly", "");
  await page.getByRole("link", { name: "All Tasks" }).click();
  go();
  await expect(page.getByRole("link", { name: "Round once" })).toBeVisible();
  await page.locator("#view-follow-ups").click();
  await expect(said(page)).toContainText("became a Task, and is dealt with.");
  await expect(count(page)).toHaveText("4");
});

test("many and huge Follow-ups leave the page in use", async ({ home, page }) => {
  test.setTimeout(90_000);
  await opens(home, page);
  for (let at = 0; at < 12; at += 1) {
    const text = `Huge ${at.toString()}\n\n${"- a\n".repeat(12_000)}`;
    await home.attach(4, "follow-up", text, "linus");
  }
  await expect(count(page)).toHaveText("17");
  const huge = entry(page, "Huge 11");
  await expect(huge).toContainText("There is too much to lay out all of it here.");
  await expect(huge).toContainText("Written by Worker linus");
  expect(await page.locator("main *").count()).toBeLessThan(25_000);
  const before = Date.now();
  await opener(page, "calls the basket").click();
  await expect(title(page)).toBeFocused();
  expect(Date.now() - before).toBeLessThan(3_000);
  await huge.getByRole("link", { name: /^Read all/ }).click();
  await expect(page.locator("#panel article")).toBeVisible();
});
