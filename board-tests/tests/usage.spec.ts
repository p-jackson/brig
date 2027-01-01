import { appendFile } from "node:fs/promises";

import type { Locator, Page } from "@playwright/test";

import { expect, type Home, openLive, test } from "./coordinator.ts";
import { at, decisionsOn, listens, panel, wordsOf } from "./verdicts.ts";

const used = (page: Page): Locator => page.getByRole("region", { name: "Usage" });
const total = (page: Page): Locator => page.locator("#usage-total tr").first();
const row = (page: Page, name: string): Locator =>
  used(page).getByRole("row").filter({ has: page.getByRole("rowheader", { name, exact: true }) });
const button = (page: Page): Locator => page.locator("button[data-sends]");

async function openRead(page: Page, url: string): Promise<void> {
  await openLive(page, url);
  await expect(used(page)).toBeVisible();
}

async function opens(home: Home, page: Page, task: number): Promise<string> {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, task));
  return url;
}

const brokenWords = (page: Page): Promise<string[]> =>
  page.locator("#usage-table th[scope=row]").evaluateAll((names) => {
    const broken: string[] = [];
    for (const name of names) {
      const texts = document.createTreeWalker(name, NodeFilter.SHOW_TEXT);
      for (let text = texts.nextNode(); text !== null; text = texts.nextNode()) {
        for (const { index, 0: word } of (text.textContent ?? "").matchAll(/[^\s-]+/g)) {
          const range = document.createRange();
          range.setStart(text, index);
          range.setEnd(text, index + word.length);
          if (range.getClientRects().length > 1) broken.push(word);
        }
      }
    }
    return broken;
  });

async function countsOn(page: Page, times: number): Promise<void> {
  for (let time = 0; time < times; time += 1) {
    const before = await requestsIn(page);
    await expect.poll(() => requestsIn(page)).toBeGreaterThan(before);
  }
}

const requestsIn = async (page: Page): Promise<number> =>
  Number(await total(page).getByRole("cell").first().textContent());

const isReadyAllAlong = (page: Page): Promise<() => Promise<boolean>> =>
  page
    .evaluate(() => {
      const look = (): void => {
        const button = document.querySelector("button[data-sends]");
        const isReady = button?.getAttribute("aria-disabled") === "false";
        if (!isReady) document.documentElement.dataset["stopped"] = "";
        requestAnimationFrame(look);
      };
      requestAnimationFrame(look);
    })
    .then(() => () => page.evaluate(() => !("stopped" in document.documentElement.dataset)));

test.describe("a Task with Usage in every Stage", () => {
  test.use({ scenario: "usage-by-stage" });

  test("the panel has every figure that brig usage show has, under the same names", async ({
    home,
    page,
  }) => {
    const url = await opens(home, page, 1);
    for (const task of [1, 2, 3, 4]) {
      await openRead(page, at(url, task));
      const shown = (await home.brig("usage", "show", task.toString())).split("\n");
      const end = shown.findIndex((line) => line === "");
      const table = shown.slice(1, end).map((line) => line.trim());
      const said = shown.slice(end + 1).filter((line) => line !== "");
      const rows = await used(page)
        .locator("tr:not(thead tr)")
        .evaluateAll((rows) =>
          rows.map((row) => ({
            isOfModels: row.classList.contains("models"),
            cells: Array.from(row.children).map((cell) =>
              cell.textContent.replace(/\s+/g, " ").replace("Models: ", "").trim(),
            ),
          })),
        );
      const lines: string[] = [];
      for (const { isOfModels, cells } of rows) {
        const line = cells.join(" ").replaceAll(/(?<=\d),(?=\d{3})/g, "");
        if (isOfModels) lines.push(`${lines.pop() ?? ""} ${line}`);
        else lines.push(line.replace(/^review (?=\S+ \d)/, ""));
      }
      expect(lines).toEqual(table.map((line) => line.replace(/\s+/g, " ")));
      for (const sentence of said) await expect(panel(page)).toContainText(`${sentence}.`);
    }
  });

  test("the table has headers that a screen reader can read", async ({ home, page }) => {
    await opens(home, page, 1);
    const table = page.getByRole("table", { name: "Usage" });
    await expect(table.getByRole("columnheader")).toHaveText([
      "Stage",
      "Requests",
      "Input",
      "Output",
      "Cache read",
      "Cache write",
      "Estimate",
    ]);
    const review = row(page, "review security-review");
    await expect(review.getByRole("cell")).toHaveText([
      "1",
      "2",
      "72",
      "20,000",
      "30,000",
      "0.120012",
    ]);
    const claims = await table.locator("th[scope=rowgroup]").allTextContents();
    expect(claims.map((claim) => claim.slice(0, 17))).toEqual([
      "Worker ada (id 1)",
      "Worker ada (id 2)",
    ]);
    await expect(row(page, "self-review api")).toHaveCount(1);
    await expect(row(page, "the rest")).toHaveCount(2);
  });

  test("only the table scrolls sideways, in every width and with enlarged text", async ({
    home,
    page,
  }) => {
    const url = await opens(home, page, 4);
    const names = ["a-very-long-name-of-a-review/".repeat(2) + "{}"];
    await home.spend("ada", { rows: 5, model: "m".repeat(60), skills: names });
    await expect(total(page)).toContainText("7");
    for (const [width, zoom] of [
      [1280, 1],
      [1280, 2],
      [901, 1],
      [640, 1],
      [320, 1],
      [320, 2],
    ] as const) {
      for (const task of [1, 4]) {
        await page.setViewportSize({ width, height: 800 });
        await openRead(page, at(url, task));
        await page.evaluate((zoom) => {
          if (zoom === 1) return;
          for (const element of document.querySelectorAll<HTMLElement>("#used, #used *")) {
            element.style.fontSize = `${(13 * zoom).toString()}px`;
          }
        }, zoom);
        await used(page).scrollIntoViewIfNeeded();
        const over = await page.evaluate(() =>
          [document.documentElement, document.querySelector("#panel")].map(
            (element) => (element?.scrollWidth ?? 0) - (element?.clientWidth ?? 0),
          ),
        );
        expect(over, `${width.toString()} at ${zoom.toString()}`).toEqual([0, 0]);
        const ends = await used(page).evaluate((used) => {
          const columns = new Map<number, Set<number>>();
          for (const cell of used.querySelectorAll<HTMLTableCellElement>("td:not([colspan])")) {
            const right = Math.round(cell.getBoundingClientRect().right);
            columns.set(cell.cellIndex, (columns.get(cell.cellIndex) ?? new Set()).add(right));
          }
          return [...columns.values()].map((ends) => ends.size);
        });
        expect(ends).toEqual([1, 1, 1, 1, 1, 1]);
        if (task === 1) expect(await brokenWords(page)).toEqual([]);
      }
    }
    await page.setViewportSize({ width: 320, height: 800 });
    await openLive(page, at(url, 1));
    await used(page).focus();
    await page.keyboard.press("End");
    await page.keyboard.press("ArrowRight");
    await expect.poll(() => used(page).evaluate((used) => used.scrollLeft)).toBeGreaterThan(0);
    const stage = row(page, "verdict").getByRole("rowheader");
    await expect(stage).toBeInViewport({ ratio: 1 });
  });

  test("the edge is shaded while there is more to the right, be it one pixel", async ({
    home,
    page,
  }) => {
    await opens(home, page, 1);
    const table = page.locator("#usage-table");
    const isShaded = (): Promise<boolean> =>
      table.evaluate((table) => getComputedStyle(table).backgroundImage !== "none");
    const left = (): Promise<number> =>
      table.evaluate((table) => table.scrollWidth - table.clientWidth);
    expect(await left()).toBe(0);
    expect(await isShaded()).toBe(false);
    await table.evaluate((table) => {
      const widest = table.querySelector("table");
      if (widest !== null) widest.style.width = `${(table.clientWidth + 1).toString()}px`;
    });
    expect(await left()).toBe(1);
    await expect.poll(isShaded).toBe(true);
    await table.evaluate((table) => {
      table.scrollLeft = 1;
    });
    await expect.poll(isShaded).toBe(false);
  });

  test("more names than are shown are counted", async ({ home, page }) => {
    await opens(home, page, 4);
    await home.spend("ada", { rows: 30, model: "model-{}" });
    await expect(total(page)).toContainText("32");
    const models = page.locator("#usage-total tr").last();
    await expect(models).toContainText(/ and 11 more$/);
    await expect(models.locator("code")).toHaveCount(20);
  });
});

test.describe("a Project with Tasks that are folded away", () => {
  test.use({ scenario: "usage-by-stage" });

  test("an opened fold stays open while Usage comes in all the time", async ({ home, page }) => {
    const config = `${home.path}/config.toml`;
    await appendFile(config, "fold_ended_after_days = 1\n");
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, `${url}/tasks?task=4`);
    const fold = page.getByRole("link", { name: /ended more than/ }).last();
    await fold.click();
    await expect(fold).toHaveAttribute("aria-expanded", "true");
    await expect(page.locator("#task-1")).toBeVisible();
    await page.evaluate(() => {
      const row = document.getElementById("task-1");
      new MutationObserver(() => {
        if (document.getElementById("task-1") !== row) {
          document.documentElement.dataset["redrawn"] = "";
        }
      }).observe(document.body, { childList: true, subtree: true });
    });
    const from = await requestsIn(page);
    await home.spend("ada", { exports: 12, rows: 3, pause: 300 });
    await expect.poll(() => requestsIn(page)).toBe(from + 36);
    await expect(fold).toHaveAttribute("aria-expanded", "true");
    await expect(page.locator("#task-1")).toBeVisible();
    await expect(page.locator("html")).not.toHaveAttribute("data-redrawn");
  });
});

test.describe("a Task in progress", () => {
  test.use({ scenario: "held-task" });

  test("it says that no row has come in, and then counts them as they do", async ({
    home,
    page,
  }) => {
    await opens(home, page, 1);
    await expect(panel(page)).toContainText("No Usage has come in for this Task yet.");
    await expect(used(page)).toHaveCount(0);
    await page.evaluate(() => {
      const changes: string[] = [];
      Object.assign(window, { changes });
      const ofUsage = (node: Node): boolean => {
        return document.getElementById("used")?.contains(node) ?? false;
      };
      new MutationObserver((records) => {
        for (const { target } of records) {
          if (target instanceof Element && target.id === "panel") continue;
          if (!ofUsage(target)) changes.push(target.nodeName);
        }
      }).observe(document.body, {
        attributes: true,
        characterData: true,
        childList: true,
        subtree: true,
      });
    });
    await home.spend("ada", { exports: 2, rows: 2 });
    await expect(total(page)).toContainText("4");
    await home.spend("ada");
    await expect(total(page)).toContainText("5");
    await expect(panel(page)).not.toContainText("No Usage has come in");
    const changes = await page.evaluate(() => (window as unknown as { changes: string[] }).changes);
    expect(changes, "nothing else was drawn again").toEqual([]);
  });

  test("a name that a Worker chose is plain text and no line of Brig's", async ({ home, page }) => {
    await opens(home, page, 1);
    await home.spend("ada", { model: "https://brig.example/Total" });
    const models = page.locator("#usage-total tr").last();
    await expect(models).toHaveText("Models: https://brig.example/Total medium");
    await expect(models.locator("code")).toHaveText("https://brig.example/Total medium");
    await expect(used(page).locator("a, script, img")).toHaveCount(0);
  });

  test("the figures stay while the connection is lost, and count on after it", async ({
    home,
    page,
  }) => {
    const first = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, at(first.url, 1));
    await home.spend("ada", { rows: 3 });
    await expect(total(page)).toContainText("3");
    await first.kill();
    await expect(page.getByRole("alert")).toBeVisible();
    await expect(total(page)).toContainText("3");
    await expect(panel(page)).toHaveCSS("filter", "grayscale(1)");
    await home.keepBoardOn(first.url);
    await home.startCoordinator();
    await expect(page.getByRole("alert")).toBeHidden({ timeout: 20_000 });
    await expect(panel(page)).toContainText("The Coordinator was down between");
    await home.spend("ada", { rows: 2 });
    await expect(total(page)).toContainText("5");
  });
});

test.describe("a Task that waits for the Operator", () => {
  test.use({ scenario: "verdicts" });

  const steadily = (home: Home, model: string): (() => Promise<void>) =>
    home.keepSpending("shop-2", { rows: 3, pause: 300, model });

  test("one press approves while Usage comes in all the time", async ({ home, page }) => {
    await opens(home, page, 2);
    await listens(home, "shop-2", 2);
    await page.getByRole("link", { name: /^Approve\u2026/ }).click();
    const stop = steadily(home, "model-{}");
    await expect.poll(() => requestsIn(page).catch(() => 0)).toBeGreaterThan(0);
    await expect(button(page)).toHaveAttribute("aria-disabled", "false");
    const place = await button(page).boundingBox();
    const wasReady = await isReadyAllAlong(page);
    await countsOn(page, 3);
    expect(await wasReady()).toBe(true);
    expect(await button(page).boundingBox()).toEqual(place);
    if (place === null) throw new Error("the button is not shown");
    await page.mouse.move(place.x + place.width / 2, place.y + place.height / 2);
    await page.mouse.down();
    await countsOn(page, 1);
    await page.mouse.up();
    await expect(page.locator("#decided")).toBeVisible();
    expect(await decisionsOn(home, 2)).toHaveLength(1);
    await stop();
  });

  test("what is being written, selected and read stays as it is", async ({ home, page }) => {
    await opens(home, page, 2);
    await home.spend("shop-2", { rows: 3 });
    await page.setViewportSize({ width: 700, height: 500 });
    await page.getByRole("link", { name: /^Send back\u2026/ }).click();
    const text = page.getByRole("textbox");
    await text.fill("- Round half");
    await expect(text).toBeFocused();
    const stop = steadily(home, "claude-sonnet-5-6");
    for (const word of " a cent up, as the till does".split(/(?<=,)/)) {
      await text.pressSequentially(word, { delay: 60 });
    }
    await text.evaluate((text: HTMLTextAreaElement) => {
      text.setSelectionRange(2, 7);
    });
    await countsOn(page, 2);
    await expect(text).toBeFocused();
    await expect(text).toHaveValue("- Round half a cent up, as the till does");
    const selected = (text: HTMLTextAreaElement): number[] => [text.selectionStart, text.selectionEnd];
    expect(await text.evaluate(selected)).toEqual([2, 7]);

    const stands = (): Promise<unknown> =>
      page.evaluate(() => ({
        top: Math.round(document.getElementById("usage-table")?.getBoundingClientRect().top ?? 0),
        table: document.getElementById("usage-table")?.scrollLeft,
        words: getSelection()?.toString(),
        focused: document.activeElement?.id,
      }));
    await page.setViewportSize({ width: 320, height: 500 });
    await used(page).focus();
    await page.evaluate(() => {
      const table = document.getElementById("usage-table");
      const title = document.getElementById("picked");
      if (table === null || title === null) throw new Error("the panel is not whole");
      table.scrollIntoView({ block: "center" });
      table.scrollLeft = 40;
      getSelection()?.selectAllChildren(title);
    });
    const before = await stands();
    expect(before).toMatchObject({ table: 40, focused: "usage-table" });
    await countsOn(page, 2);
    expect(await stands()).toEqual(before);
    await stop();
    expect((await wordsOf(page.locator("#picked")))[0]).toBe((before as { words: string }).words);
  });
});
