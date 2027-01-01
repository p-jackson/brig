import { appendFile } from "node:fs/promises";
import { join } from "node:path";

import type { BrowserContext, Locator, Page } from "@playwright/test";

import { expect, type Home, openLive, test } from "./coordinator.ts";
import { at, card, panel } from "./verdicts.ts";

const SHOP = "https://github.com/corner-shop/shop";
const LINEAR = "https://linear.app/corner-shop/issue";

interface Asked {
  readonly url: string;
  readonly referrer: string | undefined;
}

const outside = (within: Locator | Page): Locator => within.locator("a.outside");

async function standInForTheWeb(context: BrowserContext): Promise<Asked[]> {
  const asked: Asked[] = [];
  await context.route(/^https:/, async (route) => {
    const { referer } = await route.request().allHeaders();
    asked.push({ url: route.request().url(), referrer: referer });
    await route.fulfill({ contentType: "text/html", body: "<title>Elsewhere</title>Elsewhere" });
  });
  return asked;
}

async function opens(context: BrowserContext, act: () => Promise<void>): Promise<Page> {
  const opened = context.waitForEvent("page");
  await act();
  const page = await opened;
  await expect(page.locator("body")).toHaveText("Elsewhere");
  return page;
}

async function starts(home: Home, page: Page, hasWorkspace = true): Promise<string> {
  const setting = 'linear_workspace = "corner-shop"\n';
  if (hasWorkspace) await appendFile(join(home.path, "config.toml"), setting);
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  return url;
}

test.describe("with Tickets and pull requests", () => {
  test.use({ scenario: "follow-ups" });

  test("a link opens in a tab of its own, which learns nothing of the board", async ({
    context,
    home,
    page,
  }) => {
    const asked = await standInForTheWeb(context);
    const url = await starts(home, page);
    await openLive(page, `${url}/tasks?task=1`);
    const here = page.url();
    const expected = [
      ["corner-shop/shop#12 (Ticket on GitHub, opens in a new tab)", `${SHOP}/issues/12`],
      ["corner-shop/shop#41 (pull request on GitHub, opens in a new tab)", `${SHOP}/pull/41`],
      ["corner-shop/shop#42 (pull request on GitHub, opens in a new tab)", `${SHOP}/pull/42`],
    ] as const;
    for (const within of [page.locator("main"), panel(page)]) {
      for (const [name, address] of expected) {
        const link = within.getByRole("link", { name, exact: true });
        await expect(link).toHaveAttribute("href", address);
        const tab = await opens(context, () => link.click());
        expect(tab.url()).toBe(address);
        expect(await tab.evaluate(() => window.opener === null)).toBe(true);
        expect(await tab.evaluate(() => document.referrer)).toBe("");
        await tab.close();
      }
    }
    expect(asked).toEqual(
      [...expected, ...expected].map(([, url]) => ({ url, referrer: undefined })),
    );
    expect(page.url()).toBe(here);
  });

  test("a click on a Ticket does not pick its Task, and one beside it does", async ({
    context,
    home,
    page,
  }) => {
    await standInForTheWeb(context);
    const url = await starts(home, page);
    for (const [view, item, tickets] of [
      ["/in-progress", "#card-3", [`${LINEAR}/SHOP-8`]],
      ["/tasks", "li:has(> #task-2)", [`${LINEAR}/SHOP-7`]],
    ] as const) {
      await openLive(page, `${url}${view}`);
      const links = outside(page.locator(item));
      for (const [index, address] of tickets.entries()) {
        const tab = await opens(context, () => links.nth(index).click());
        expect(tab.url()).toBe(address);
        await tab.close();
      }
      await expect(panel(page)).toContainText("Pick a Task to see it here.");
      expect(page.url()).toBe(`${url}${view}`);
      const line = await page.locator(`${item} .leads`).boundingBox();
      if (line === null) throw new Error("the links are not drawn");
      await page.mouse.click(line.x + line.width - 14, line.y + line.height / 2);
      await expect(page).toHaveURL(/task=\d#panel$/);
      expect(context.pages()).toHaveLength(1);
    }
  });

  test("a Task comes before its links from the keyboard, and the focus can be seen", async ({
    context,
    home,
    page,
  }) => {
    await standInForTheWeb(context);
    const url = await starts(home, page);
    await openLive(page, `${url}/tasks`);
    await card(page, 1).focus();
    for (const id of ["ticket-1", "pull-request-1-1", "pull-request-1-2", "task-2", "ticket-2"]) {
      await page.keyboard.press("Tab");
      await expect(page.locator(`#${id}`)).toBeFocused();
    }
    await expect(page.locator("#ticket-2")).toHaveCSS("outline-style", "solid");
    const tab = await opens(context, () => page.keyboard.press("Enter"));
    expect(tab.url()).toBe(`${LINEAR}/SHOP-7`);
    await tab.close();
    await expect(page.locator("#ticket-2")).toBeFocused();
    await page.keyboard.press("Shift+Tab");
    const ring = await card(page, 2).evaluate(
      (row) => getComputedStyle(row, "::after").outlineStyle,
    );
    expect(ring).toBe("solid");
    expect(await page.locator("a a, a button, button a").count()).toBe(0);
  });

  test("a live update keeps the focus on a link and brings its new address", async ({
    home,
    page,
  }) => {
    const url = await starts(home, page);
    const add = ["task", "add", "--project", "shop", "--kind", "report", "--title", "Look"];
    await home.brig(...add, "--description", "- Look", "--ticket", "SHOP-9");
    await openLive(page, `${url}/tasks?task=5`);
    const link = page.locator("#ticket-5");
    await expect(link).toHaveAttribute("href", `${LINEAR}/SHOP-9`);
    await link.focus();
    await home.brig("task", "edit", "5", "--ticket", "corner-shop/shop#9");
    await expect(link).toHaveAttribute("href", `${SHOP}/issues/9`);
    await expect(link).toBeFocused();
    await expect(page.locator("#picked-ticket")).toHaveAttribute("href", `${SHOP}/issues/9`);
    await expect(outside(panel(page).locator(".history"))).toHaveCount(2);
    await home.brig("task", "edit", "5", "--no-ticket");
    await expect(link).toHaveCount(0);
    await expect(page.getByRole("heading", { name: "shop" })).toBeFocused();
  });

  test("the Follow-ups view links pull requests, and never what a Worker wrote", async ({
    context,
    home,
    page,
  }) => {
    await standInForTheWeb(context);
    await home.startCoordinator();
    const written = "- See [the issue](https://example.com/a) and https://example.com/b\n";
    await home.attach(3, "follow-up", written, "joan");
    await home.signIn(page);
    await openLive(page, page.url().replace("/in-progress", "/follow-ups"));
    await expect(page.locator(".follow-ups")).toContainText("https://example.com/a");
    const addresses = await page
      .locator("a[href]:not([href^='/'])")
      .evaluateAll((links) => links.map((link) => link.getAttribute("href")));
    expect([...new Set(addresses)]).toEqual([`${SHOP}/pull/41`, `${SHOP}/pull/42`]);
    const link = outside(page).first();
    const tab = await opens(context, () => link.click());
    expect(tab.url()).toBe(`${SHOP}/pull/41`);
  });

  test("without a Linear workspace its Tickets are plain text", async ({ home, page }) => {
    const url = await starts(home, page, false);
    await openLive(page, `${url}/in-progress?task=3`);
    await expect(page.locator("#card-3")).toContainText("Ticket SHOP-8");
    await expect(panel(page)).toContainText("part of SHOP-8");
    await expect(outside(page)).toHaveAttribute(
      "href",
      "https://github.com/corner-shop/website/issues/31",
    );
  });

  test("a link still leads to its address while the connection is lost", async ({
    context,
    home,
    page,
  }) => {
    await standInForTheWeb(context);
    await appendFile(join(home.path, "config.toml"), 'linear_workspace = "corner-shop"\n');
    const coordinator = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, `${coordinator.url}/tasks?task=1`);
    await coordinator.kill();
    await expect(page.getByRole("alert")).toBeVisible();
    const tab = await opens(context, () => page.locator("#picked-pull-request-1").click());
    expect(tab.url()).toBe(`${SHOP}/pull/41`);
    await expect(panel(page)).toContainText("Charge a card only once");
  });

  test("the board comes back after a link is followed in its own tab", async ({
    context,
    home,
    page,
  }) => {
    await standInForTheWeb(context);
    const url = await starts(home, page);
    await openLive(page, `${url}/tasks?task=1`);
    await page.locator("#picked-ticket").evaluate((link) => {
      link.removeAttribute("target");
    });
    await page.locator("#picked-ticket").click();
    await expect(page).toHaveURL(`${SHOP}/issues/12`);
    await page.goBack();
    await expect(page).toHaveURL(`${url}/tasks?task=1`);
    await expect(panel(page)).toContainText("Charge a card only once");
    await card(page, 2).click();
    await expect(panel(page)).toContainText("Find out why webhooks arrive late");
  });

  test("a Ticket that was replaced is struck through, link or not", async ({ home, page }) => {
    const url = await starts(home, page);
    const add = ["task", "add", "--project", "shop", "--kind", "report", "--title", "Look"];
    await home.brig(...add, "--description", "- Look", "--ticket", "SHOP-9");
    await home.brig("task", "edit", "5", "--ticket", "corner-shop/shop#9", "--title", "Look again");
    await openLive(page, `${url}/tasks?task=5`);
    const history = panel(page).locator(".history");
    for (const colorScheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme });
      await expect(history.locator("del", { hasText: "Look" })).toHaveCSS(
        "text-decoration-line",
        "line-through",
      );
      await expect(outside(history.locator("del"))).toHaveCSS(
        "text-decoration-line",
        "underline line-through",
      );
      await expect(outside(history.locator("ins"))).toHaveCSS("text-decoration-line", "underline");
    }
  });

  test("links under each other are each tall enough to hit", async ({ home, page }) => {
    const url = await starts(home, page);
    for (const path of ["in-progress", "in-progress?task=3", "tasks", "tasks?task=1", "follow-ups"]) {
      await openLive(page, `${url}/${path}`);
      for (const width of [320, 390, 1280]) {
        await page.setViewportSize({ width, height: 800 });
        const boxes = await outside(page).evaluateAll((links) =>
          links
            .map((link) => link.getBoundingClientRect())
            .filter(({ width }) => width > 0)
            .map(({ x, y, right, bottom, height }) => ({ x, y, right, bottom, height })),
        );
        const about = `${path} in ${width.toString()}px`;
        expect(boxes, about).not.toHaveLength(0);
        for (const [index, box] of boxes.entries()) {
          expect(box.height, about).toBeGreaterThanOrEqual(24);
          const isOver = boxes
            .slice(index + 1)
            .some(
              (other) =>
                box.x < other.right &&
                other.x < box.right &&
                box.y < other.bottom - 0.5 &&
                other.y < box.bottom - 0.5,
            );
          expect(isOver, about).toBe(false);
        }
      }
    }
  });

  test("the links fit a window of any width, however long they are", async ({ home, page }) => {
    const url = await starts(home, page);
    const repository = `${"o".repeat(39)}/${"r".repeat(100)}`;
    const long = `${repository}#4294967295`;
    const add = ["task", "add", "--project", "shop", "--kind", "report", "--title", "Look"];
    await home.brig(...add, "--description", "- Look", "--ticket", long);
    const plan = await home.attach(3, "plan", "- A plan", "joan");
    await home.work("joan", "plan", "--task", "3", "--plan", plan.toString());
    const report = await home.attach(3, "report", "- A report", "joan");
    await home.work("joan", "report", "--task", "3", "--report", report.toString());
    await home.work("joan", "next");
    for (const path of ["in-progress", "in-progress?task=5", "tasks", "tasks?task=1", "follow-ups"]) {
      await openLive(page, `${url}/${path}`);
      await page.locator('a[href*="/pull/"]').evaluateAll((links, long) => {
        for (const link of links) link.firstChild?.replaceWith(long);
      }, long);
      await expect(page.getByText(long).first()).toBeAttached();
      for (const width of [320, 390, 600, 901, 1280]) {
        await page.setViewportSize({ width, height: 800 });
        const over = await page.locator("main, #panel").evaluateAll((parts) =>
          parts
            .flatMap((part) => [part, ...part.querySelectorAll("li, dd, .origin + p")])
            .map((part) => part.scrollWidth - part.clientWidth),
        );
        expect(Math.max(...over), `${path} in ${width.toString()}px`).toBe(0);
      }
    }
  });
});

test.describe("with a Verdict to decide", () => {
  test.use({ scenario: "in-progress" });

  test("a link leaves an open Decision and what was written in it alone", async ({
    context,
    home,
    page,
  }) => {
    await standInForTheWeb(context);
    const url = await starts(home, page);
    await openLive(page, at(url, 6));
    await page.getByRole("link", { name: /^Send back\u2026/ }).click();
    const box = page.locator("form[data-box]");
    await box.locator("textarea").fill("Not quite");
    const here = page.url();
    for (const id of ["ticket-6", "picked-ticket"]) {
      const tab = await opens(context, () => page.locator(`#${id}`).click());
      await tab.close();
    }
    expect(page.url()).toBe(here);
    await expect(box).toHaveAttribute("data-opened", "");
    await expect(box.locator("textarea")).toHaveValue("Not quite");
    await box.getByRole("button", { name: /^Send back/ }).click();
    await expect(page.locator("#decided")).toContainText("Sent back");
  });
});
