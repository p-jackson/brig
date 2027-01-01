import { writeFile } from "node:fs/promises";
import { join } from "node:path";

import type { Locator, Page } from "@playwright/test";

import { expect, type Home, openLive, test } from "./coordinator.ts";
import {
  anotherPort,
  at,
  card,
  changed,
  decisionsOn,
  expectNotFromElsewhere,
  givesAnotherVerdict,
  listens,
  panel,
  postsOf,
  revises,
  said,
  sealOf,
  shown,
  slowly,
  verdictOf,
  wordsOf,
} from "./verdicts.ts";

const open = (page: Page): Locator => page.getByRole("link", { name: /^Approve\u2026/ });
const approve = (page: Page): Locator => page.getByRole("button", { name: /^Approve( Not everything passed: .*)?$/ });
const covers = (page: Page): Locator => page.locator("#decision");
const decided = (page: Page): Locator => page.locator("#decided");
const NOT_PASSED = [
  "gift-price checks none found interface could not run",
  "gift-receipt checks not passed code passed, out of date " +
    "A blocking finding is still open All rounds are used",
  "gift-button checks not done code not done",
];
const SIZES = [
  { width: 320, height: 700 },
  { width: 700, height: 800 },
  { width: 1280, height: 720 },
];

async function commitsOf(home: Home, task: number): Promise<string[]> {
  const { changes } = await shown(home, task);
  return changes.map(({ key, head }) => `${key} at ${head}`);
}

async function opensTheBox(home: Home, page: Page, task: number): Promise<string> {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, task));
  await open(page).click();
  await expect(page.locator(`#approve-${task.toString()}-text`)).toBeFocused();
  return url;
}

async function expectChoice(page: Page, task: number): Promise<void> {
  await expect(page).toHaveURL(new RegExp(`/in-progress\\?task=${task.toString()}(#.*)?$`));
  await expect(open(page)).toBeVisible();
  await expect(page.locator("form")).toHaveCount(0);
}

test.use({ scenario: "verdicts" });

test("the button stands with the commits it covers when everything passed", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, 2));
  const [covered = ""] = await commitsOf(home, 2);
  const commit = covered.split(" at ")[1] ?? "";
  const expectCovered = async (): Promise<void> => {
    expect(await wordsOf(covers(page).locator(".covered li"))).toEqual([
      `rounding at ${commit.slice(0, 12)}`,
    ]);
    await expect(covers(page).getByTitle(commit)).toBeVisible();
    await expect(covers(page)).toContainText("Everything passed, as Worker shop-2 reports it:");
    await expect(covers(page)).not.toContainText("Not everything passed");
  };
  await expectCovered();
  await open(page).click();
  await expect(page.locator("#approve-2-text")).toBeFocused();
  await expect(approve(page)).toBeInViewport();
  await expectCovered();
  expect(await decisionsOn(home, 2)).toEqual([]);
});

test("what did not pass stands beside the button, in every size", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  for (const size of SIZES) {
    await page.setViewportSize(size);
    await openLive(page, at(url, 4, "#panel"));
    const short = covers(page).locator(".fell-short li");
    const isBeside = async (button: Locator): Promise<void> => {
      expect(await wordsOf(short)).toEqual(NOT_PASSED);
      await expect(button).toBeInViewport({ ratio: 1 });
      await expect(button).toContainText("Not everything passed: 3 of 3 Changes");
      const says = covers(page).getByText("Not everything passed, as Worker shop-4 reports it:");
      await expect(says).toBeInViewport({ ratio: 1 });
      for (const each of await short.all()) await expect(each).toBeInViewport({ ratio: 1 });
      const over = await panel(page).evaluate((panel) => panel.scrollWidth - panel.clientWidth);
      expect(over).toBe(0);
    };
    await isBeside(open(page));
    await open(page).click();
    await expect(approve(page)).toBeVisible();
    await isBeside(approve(page));
  }
});

test("the button itself says that not everything passed, whatever else is off the screen", async ({
  home,
  page,
}) => {
  await opensTheBox(home, page, 4);
  await expect(covers(page)).toContainText("from exactly these 3 commits, and no others:");
  for (const size of [...SIZES, { width: 320, height: 200 }, { width: 640, height: 360 }]) {
    await page.setViewportSize(size);
    const isThere = await covers(page).evaluate((decision) => {
      for (const list of decision.querySelectorAll(".covered, .fell-short")) {
        for (const each of Array.from(list.children)) {
          for (let copy = 0; copy < 3; copy += 1) list.append(each.cloneNode(true));
        }
      }
      const button = decision.querySelector("button[data-sends]");
      const warning = button?.querySelector(".warning");
      if (!button || !warning) throw new Error("there is no warning in the button");
      button.scrollIntoView({ block: "end" });
      const around = button.getBoundingClientRect();
      const within = warning.getBoundingClientRect();
      const lists = decision.querySelectorAll(".covered, .fell-short");
      const isCut = [...lists].some((list) => list.scrollHeight > list.clientHeight + 1);
      return (
        !isCut &&
        within.height > 0 &&
        within.top >= around.top &&
        within.bottom <= around.bottom &&
        within.left >= around.left &&
        within.right <= around.right &&
        within.top >= 0 &&
        within.bottom <= innerHeight
      );
    });
    expect(isThere, `in ${size.width.toString()}x${size.height.toString()}`).toBe(true);
  }
});

test("it is not offered while a Change is unbuilt, by whichever way it is asked for", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  const verdict = (await verdictOf(home, 1)).toString();
  const isNotOffered = async (): Promise<void> => {
    await expect(page.locator("#not-offered")).toHaveText(
      "You cannot approve this Verdict: its Change receipt is not built. Send the Task back to " +
        "have that Change built or left out, or reject it.",
    );
    await expect(open(page)).toHaveCount(0);
    await expect(approve(page)).toHaveCount(0);
    await expect(page.getByRole("link", { name: "Send back\u2026" })).toBeVisible();
  };
  await openLive(page, at(url, 1));
  await isNotOffered();
  const body = { task: "1", verdict, seal: "0".repeat(64), at: "/tasks" };
  const answer = await page.evaluate(async (named) => {
    const body = new URLSearchParams(named);
    const answer = await fetch("/approve", { method: "POST", body });
    return [answer.status, await answer.text()];
  }, body);
  expect(answer).toEqual([
    409,
    "This box was not opened by a press in this page, or you have signed in to the board again " +
      "since. Nothing was recorded. Reload the page and open the box again.",
  ]);
  expect(await decisionsOn(home, 1)).toHaveLength(1);
});

test("an approval is recorded with its commits, and says that no Session was listening", async ({
  home,
  page,
}) => {
  await opensTheBox(home, page, 4);
  let loads = 0;
  page.on("load", () => (loads += 1));
  const verdict = (await verdictOf(home, 4)).toString();
  const commits = await commitsOf(home, 4);
  await approve(page).click();
  await expect(decided(page)).toBeFocused();
  await expect(decided(page)).toBeInViewport();
  await expect(decided(page)).toHaveText(
    `Approved for Verdict ${verdict}, held by shop-4, on the board. No Session was listening: ` +
      "one is told when it next waits or asks for work. When none is open, " +
      "brig worker open shop-4 starts one.",
  );
  await expect(decided(page).locator("code")).toHaveText("brig worker open shop-4");
  await expect(panel(page)).toContainText("In progress: Opening, approved, not yet opened");
  await expect(card(page, 4)).toContainText("Approved, not yet opened");
  await expect(page.locator('.column[data-column="opening"] #task-4')).toBeVisible();
  await expect(approve(page)).toHaveCount(0);
  const last = page.locator(".history li").filter({ hasText: "Approved for Verdict" });
  expect(await wordsOf(last.locator(".covered li"))).toEqual(
    commits.map((covered) => covered.slice(0, covered.indexOf(" at ") + 16)),
  );
  expect(loads).toBe(0);
  const made = await decisionsOn(home, 4);
  expect(made).toHaveLength(1);
  expect(made[0]).toContain(`for Verdict ${verdict}: ${commits.join(", ")}`);
  expect(await home.brig("task", "list")).toContain("open, approved, not yet opened");

  const next = await home.work("shop-4", "next");
  expect(next).toContain("ready for review, not as drafts");
  const { changes } = await shown(home, 4);
  const opened = changes.map(({ key, head }, number) =>
    [
      "[[change]]",
      `key = "${key}"`,
      `url = "https://github.com/p-jackson/brig/pull/${(number + 1).toString()}"`,
      `branch = "${key}"`,
      `head = "${head}"\n`,
    ].join("\n"),
  );
  const file = join(home.path, "opened.toml");
  await writeFile(file, opened.join("\n"));
  await home.work("shop-4", "opened", "--task", "4", file);
  await expect(card(page, 4)).toHaveCount(0);
  await expect(panel(page)).toContainText("Complete");
});

test("a Session that listens is told what was approved", async ({ home, page }) => {
  await opensTheBox(home, page, 2);
  const heard = await listens(home, "shop-2", 2);
  const [covered = ""] = await commitsOf(home, 2);
  await approve(page).click();
  await expect(decided(page)).toContainText("A Session was listening and was told at once.");
  await expect(decided(page)).not.toContainText("brig worker open");
  const told = await heard();
  expect(told).toContain("The Operator approved Task 2\n");
  expect(told).toContain("ready for review, not as drafts");
  expect(told).toContain(covered.replace(" at ", "  "));
});

test("an open page tells at once that an approval was dropped, and then why it waits again", async ({
  home,
  page,
}) => {
  const url = await opensTheBox(home, page, 2);
  const first = (await verdictOf(home, 2)).toString();
  await approve(page).click();
  await expect(decided(page)).toContainText(`Approved for Verdict ${first}`);
  const entry = page.locator(".history li").filter({ hasText: `Approved for Verdict ${first}` });
  const dropped = "This approval was dropped: the Worker revised the Changes since";
  await expect(entry).not.toContainText(dropped);

  await revises(home, 2, "shop-2");
  await expect(decided(page)).toHaveText(
    `Approved for Verdict ${first}, held by shop-2, on the board. ${dropped}, ` +
      "so it allows nothing any more.",
  );
  await expect(entry).toContainText(dropped);
  await expect(entry.locator(".covered li").first()).toBeVisible();
  await expect(panel(page)).not.toContainText("not yet opened");
  await expect(card(page, 2)).not.toContainText("not yet opened");
  await expect(page.locator('.column[data-column="opening"] #task-2')).toHaveCount(0);

  const second = (await givesAnotherVerdict(home, 2, "shop-2")).toString();
  await expect(decided(page)).toHaveCount(0);
  await expect(card(page, 2)).toContainText("your approval was dropped");
  await expect(panel(page)).toContainText("Your approval was dropped found by the Coordinator");
  await openLive(page, at(url, 2));
  await open(page).click();
  await approve(page).click();
  await expect(decided(page)).toContainText(`Approved for Verdict ${second}`);
  await expect(decided(page)).not.toContainText(dropped);
  await expect(card(page, 2)).toContainText("Approved, not yet opened");
});

test("a page left open does not approve a newer Verdict", async ({ home, page }) => {
  await opensTheBox(home, page, 2);
  const first = (await verdictOf(home, 2)).toString();
  await home.brig("task", "send-back", "2", "--message", "- Try again");
  await expect(changed(page)).toHaveText(
    `Verdict ${first} has its answer already: Sent back to shop-2 for Verdict ${first}, ` +
      "through the socket.",
  );
  await expect(approve(page)).toHaveAttribute("aria-disabled", "true");
  const second = (await givesAnotherVerdict(home, 2, "shop-2")).toString();
  await expect(changed(page)).toContainText(`Verdict ${second} has come since`);
  await expect(changed(page)).toBeInViewport({ ratio: 1 });
  await expect(approve(page)).toHaveAttribute("aria-disabled", "true");
  await expect(covers(page).locator(".covered")).toHaveCount(0);
  await approve(page).click({ force: true });
  expect(await decisionsOn(home, 2)).toHaveLength(1);

  await page.getByRole("link", { name: `Answer Verdict ${second}` }).click();
  await expect(page.locator("#approve-2-text")).toBeFocused();
  await expect(changed(page)).toBeEmpty();
  await approve(page).click();
  await expect(decided(page)).toContainText(`Approved for Verdict ${second}`);
  expect(await decisionsOn(home, 2)).toHaveLength(2);
});

test("a click on a Verdict that was replaced at that moment approves nothing", async ({
  home,
  page,
}) => {
  await opensTheBox(home, page, 2);
  await page.route("**/approve", async (route) => {
    await home.brig("task", "send-back", "2", "--message", "- Try again");
    await givesAnotherVerdict(home, 2, "shop-2");
    await route.continue();
  });
  await approve(page).click();
  await expect(said(page)).toHaveText(
    /^Your Decision on Task 2 was not recorded: Verdict \d+ does not wait for you any more\.$/,
  );
  await expect(changed(page)).toContainText("has come since you opened this box");
  await expect(panel(page)).toContainText("Waiting for you: review first");
  const made = await decisionsOn(home, 2);
  expect(made).toHaveLength(1);
  expect(made[0]).toContain("sent Task 2 back");
});

for (const [name, words] of [
  ["send-back", "Sent back to shop-2"],
  ["reject", "Rejected for Verdict"],
] as const) {
  test(`what the host CLI decides first with ${name} stands`, async ({ home, page }) => {
    await opensTheBox(home, page, 2);
    await page.route("**/approve", async (route) => {
      const message = name === "send-back" ? ["--message", "- Try again"] : [];
      await home.brig("task", name, "2", ...message);
      await route.continue();
    });
    await approve(page).click();
    await expect(said(page)).toContainText("was not recorded");
    await expect(changed(page)).toContainText(`has its answer already: ${words}`);
    await expect(approve(page)).toHaveAttribute("aria-disabled", "true");
    expect(await decisionsOn(home, 2)).toHaveLength(1);
  });
}

test("two clicks on the link approve nothing, and two on the button approve once", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, 2));
  const verdict = (await verdictOf(home, 2)).toString();
  const link = await open(page).boundingBox();
  if (link === null) throw new Error("the link is not shown");
  const [x, y] = [link.x + link.width / 2, link.y + link.height / 2];
  await page.mouse.click(x, y);
  await expect(approve(page)).toBeVisible();
  const button = await approve(page).boundingBox();
  if (button === null) throw new Error("the button is not shown");
  await expect(approve(page)).toHaveAttribute("aria-disabled", "false");
  await page.mouse.move(button.x + button.width / 2, button.y + button.height / 2);
  await page.mouse.down({ clickCount: 2 });
  await page.mouse.up({ clickCount: 2 });
  await expect(said(page)).toContainText("that was one of several quick clicks");
  expect(await decisionsOn(home, 2)).toEqual([]);

  const named = { task: "2", verdict, seal: await sealOf(page), at: "/tasks" };
  await approve(page).dblclick();
  await expect(decided(page)).toBeVisible();
  const again = await page.evaluate(async (named) => {
    const body = new URLSearchParams(named);
    return (await fetch("/approve", { method: "POST", body })).url;
  }, named);
  expect(again).toContain("/tasks?task=2");
  expect(await decisionsOn(home, 2)).toHaveLength(1);
});

test("of two tabs the second is told that the first has approved", async ({
  context,
  home,
  page,
}) => {
  const url = await opensTheBox(home, page, 2);
  const verdict = (await verdictOf(home, 2)).toString();
  const other = await context.newPage();
  await openLive(other, at(url, 2));
  await open(other).click();
  await expect(approve(other)).toBeVisible();
  await approve(page).click();
  await expect(decided(page)).toBeVisible();
  await expect(changed(other)).toHaveText(
    `Verdict ${verdict} has its answer already: Approved for Verdict ${verdict}, held by shop-2, ` +
      "on the board.",
  );
  await expect(approve(other)).toHaveAttribute("aria-disabled", "true");
  expect(await decisionsOn(home, 2)).toHaveLength(1);
});

for (const isRecorded of [true, false]) {
  test(`an answer that is lost says so, when the approval was ${isRecorded ? "" : "not "}recorded`, async ({
    home,
    page,
  }) => {
    await opensTheBox(home, page, 2);
    await page.route("**/approve", async (route) => {
      if (isRecorded) await route.fetch({ maxRedirects: 0 });
      await route.abort();
    });
    await approve(page).click();
    await expect(said(page)).toContainText("it is not known whether your Decision on Task 2 was recorded.");
    await expect(said(page)).not.toContainText("What you wrote");
    if (isRecorded) {
      await expect(changed(page)).toContainText("has its answer already: Approved for Verdict");
      await expect(approve(page)).toHaveAttribute("aria-disabled", "true");
    } else {
      await expect(changed(page)).toBeEmpty();
      await page.unroute("**/approve");
      await approve(page).click();
      await expect(decided(page)).toBeVisible();
    }
    expect(await decisionsOn(home, 2)).toHaveLength(1);
  });
}

test("an approval that is on its way is told on its own Task", async ({ home, page }) => {
  await opensTheBox(home, page, 2);
  const answer = await slowly(page, "**/approve");
  await approve(page).click();
  await expect(said(page)).toHaveText("Sending\u2026");
  await card(page, 4).click();
  await expect(said(page)).toBeEmpty();
  await open(page).click();
  await expect(page.locator("#approve-4-text")).toBeFocused();
  answer();
  await expect(card(page, 2)).toContainText("Approved, not yet opened");
  await expect(approve(page)).toBeVisible();
  await card(page, 2).click();
  await expect(said(page)).toHaveText("Your Decision on Task 2 is recorded.");
  await expect(page.locator("#answered")).toContainText("Approved for Verdict");
  expect(await decisionsOn(home, 4)).toEqual([]);
});

test("a lost connection stops the button", async ({ home, page }) => {
  const first = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(first.url, 2));
  await open(page).click();
  await expect(approve(page)).toBeEnabled();
  await first.kill();
  await expect(page.locator("#lost-connection")).toBeVisible();
  await expect(approve(page)).toBeDisabled();
});

for (const key of ["Enter", "Space"]) {
  for (const [name, fragment] of [
    ["approve", "approve-4-text"],
    ["approve", "approve-4-text-sends"],
    ["reject", "reject-4-text-sends"],
    ["send-back", "send-back-4-text-sends"],
  ] as const) {
    test(`the address of ${name} at #${fragment} leaves nothing to ${key}`, async ({
      home,
      page,
    }) => {
      const { url } = await home.startCoordinator();
      await home.signIn(page);
      const posts = postsOf(page);
      const verdict = (await verdictOf(home, 4)).toString();
      await openLive(page, at(url, 4, `&${name}=${verdict}#${fragment}`));
      await expectChoice(page, 4);
      await expect(panel(page)).toBeFocused();
      await page.keyboard.press(key);
      await expect(panel(page)).toBeFocused();
      await expectChoice(page, 4);
      await page.keyboard.press("Tab");
      const close = panel(page).getByRole("link", { name: "Close", exact: true });
      await expect(close).toBeFocused();
      await page.keyboard.press(key);
      if (key === "Enter") {
        await expect(page).toHaveURL(`${url}/in-progress#task-4`);
        await expect(card(page, 4)).toBeFocused();
        await expect(page.locator("#decision")).toHaveCount(0);
      } else {
        await expect(close).toBeFocused();
        await expectChoice(page, 4);
      }
      await expect(page.locator("form")).toHaveCount(0);
      await expect(card(page, 4)).toContainText("Review first");
      expect(posts).toEqual([]);
      expect(await decisionsOn(home, 4)).toEqual([]);
    });
  }

  for (const [name, fragment] of [
    ["approve", "approve-4-text-sends"],
    ["", "open-approve"],
    ["reject", "reject-4-text-sends"],
    ["", "open-reject"],
  ] as const) {
    test(`a page on another port cannot decide at #${fragment} with a held ${key}`, async ({
      home,
      page,
    }) => {
      const { url } = await home.startCoordinator();
      await home.signIn(page);
      const posts = postsOf(page);
      const verdict = (await verdictOf(home, 4)).toString();
      const other = await anotherPort();
      const link = at(url, 4, `${name === "" ? "" : `&${name}=${verdict}`}#${fragment}`);
      const holds = async (): Promise<void> => {
        for (let repeat = 0; repeat < 30; repeat += 1) {
          await page.keyboard.down(key);
          await page.waitForTimeout(40);
        }
        await page.keyboard.up(key);
      };
      await page.goto(other.url);
      await page.evaluate((link) => {
        addEventListener("keydown", () => {
          location.assign(link);
        });
      }, link);
      await page.keyboard.down(key);
      await page.waitForURL((address) => address.href.startsWith(url));
      await expectNotFromElsewhere(page);
      await holds();
      await expectNotFromElsewhere(page);

      await page.goto("about:blank");
      await page.keyboard.down(key);
      await page.goto(link);
      await expectChoice(page, 4);
      await holds();
      await expectChoice(page, 4);
      other.close();
      expect(posts).toEqual([]);
      expect(await decisionsOn(home, 4)).toEqual([]);
    });
  }

  test(`${key} held since before the box was there approves nothing`, async ({ home, page }) => {
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, at(url, 2));
    await open(page).focus();
    await page.keyboard.press("Enter");
    await expect(page.locator("#approve-2-text")).toBeFocused();
    await page.keyboard.down(key);
    await expect(approve(page)).toHaveAttribute("aria-disabled", "false");
    await page.keyboard.down("Tab");
    await expect(approve(page)).toBeFocused();
    for (let repeat = 0; repeat < 20; repeat += 1) await page.keyboard.down(key);
    await page.keyboard.up(key);
    await page.keyboard.up("Tab");
    await expect(said(page)).toBeEmpty();
    expect(await decisionsOn(home, 2)).toEqual([]);

    await page.keyboard.press(key);
    await expect(decided(page)).toBeVisible();
    expect(await decisionsOn(home, 2)).toHaveLength(1);
  });
}

test("a reload, and the browser's own Back and Forward, leave nothing to approve with", async ({
  home,
  page,
}) => {
  const url = await opensTheBox(home, page, 2);
  await expect(approve(page)).toHaveAttribute("aria-disabled", "false");
  await page.reload();
  await expectChoice(page, 2);

  const isInert = async (): Promise<void> => {
    await expect(page.locator(".unopened")).toBeVisible();
    await expect(approve(page)).toHaveAttribute("aria-disabled", "true");
    await page.waitForTimeout(700);
    await approve(page).click({ force: true });
    await approve(page).focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("Space");
    await expect(said(page)).toHaveText(
      "Nothing was sent: this box was not opened by a press in this page. Press Back and open it " +
        "again.",
    );
    expect(await decisionsOn(home, 2)).toEqual([]);
  };
  await openLive(page, at(url, 2));
  await open(page).click();
  await expect(approve(page)).toHaveAttribute("aria-disabled", "false");
  await page.goBack();
  await expectChoice(page, 2);
  await page.goForward();
  await isInert();

  await page.goto("about:blank");
  await page.goBack();
  await expectChoice(page, 2);

  await open(page).click();
  await expect(page.locator(".unopened")).toBeHidden();
  await approve(page).click();
  await expect(decided(page)).toBeVisible();
});

test("a button that a live update has moved waits before it takes a click", async ({
  home,
  page,
}) => {
  await opensTheBox(home, page, 2);
  await expect(approve(page)).toHaveAttribute("aria-disabled", "false");
  const button = await approve(page).boundingBox();
  if (button === null) throw new Error("the button is not shown");
  const now = await page.evaluate((top) => {
    const button = document.querySelector("button[data-sends]");
    const before = document.createElement("p");
    before.textContent = "Moved";
    document.querySelector("#decision")?.before(before);
    return new Promise<[string | null, boolean]>((resolve) => {
      setTimeout(() => {
        const isMoved = button !== null && button.getBoundingClientRect().top > top;
        resolve([button?.getAttribute("aria-disabled") ?? null, isMoved]);
      });
    });
  }, button.y);
  expect(now).toEqual(["true", true]);
  await expect(approve(page)).toHaveAttribute("aria-disabled", "false");

  const moved = await approve(page).boundingBox();
  if (moved === null) throw new Error("the button is not shown");
  await page.mouse.move(moved.x + moved.width - 5, moved.y + moved.height / 2);
  await page.mouse.down();
  await page.evaluate(() => {
    const line = document.createElement("span");
    line.style.paddingLeft = "3px";
    document.querySelector("button[data-sends]")?.before(line);
  });
  await page.waitForTimeout(700);
  await expect(approve(page)).toHaveAttribute("aria-disabled", "false");
  await page.mouse.up();
  await expect(said(page)).toHaveText(
    "Not sent: the button was not ready. It is ready now: press it once.",
  );
  expect(await decisionsOn(home, 2)).toEqual([]);
});

test("the page itself cannot press the button, and the notice is not in the address", async ({
  home,
  page,
}) => {
  const url = await opensTheBox(home, page, 2);
  await expect(approve(page)).toHaveAttribute("aria-disabled", "false");
  await page.evaluate(() => {
    const button = document.querySelector<HTMLButtonElement>("button[data-sends]");
    button?.click();
    button?.form?.requestSubmit(button);
  });
  await expect(said(page)).toBeEmpty();
  expect(await decisionsOn(home, 2)).toEqual([]);
  await approve(page).click();
  await expect(decided(page)).toContainText("No Session was listening");
  const verdict = (await verdictOf(home, 2)).toString();
  await openLive(page, at(url, 2, `&decided=${verdict}`));
  await expect(decided(page)).toContainText("No Session was listening");
  await expect(decided(page)).toContainText("brig worker open shop-2");
});
