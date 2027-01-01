import type { Locator, Page } from "@playwright/test";

import { expect, expectSeen, type Home, openLive, test } from "./coordinator.ts";
import { at, panel } from "./verdicts.ts";

const NAMES = ["accounts-and-invoices", "basket-and-checkout"];
const HAS_EVERY_NAME = new RegExp(NAMES.join(", (?:ada, )?"));
const SIZES = [
  [320, 200],
  [320, 256],
  [320, 700],
  [400, 500],
  [520, 620],
  [640, 360],
  [640, 400],
  [700, 800],
  [901, 500],
  [1280, 720],
  [1280, 800],
  [1400, 700],
] as const;
const TALL = SIZES.filter(([, height]) => height >= 700);

const header = (page: Page): Locator => page.locator("body > header");
const free = (page: Page): Locator => page.getByRole("link", { name: /^Free: / });
const heightOf = (page: Page): Promise<number> =>
  header(page).evaluate((header) => header.getBoundingClientRect().height);

async function resizes(page: Page, [width, height]: readonly [number, number]): Promise<void> {
  await page.setViewportSize({ width, height });
}

async function countsMany(page: Page): Promise<void> {
  await page.evaluate(() => {
    for (const [view, id] of [
      ["view-follow-ups", "follow-up-count"],
      ["view-refusals", "refusal-count"],
    ] as const) {
      const tab = document.getElementById(view);
      let count = document.getElementById(id);
      if (count === null) {
        count = document.createElement("span");
        count.id = id;
        count.className = "count";
        tab?.append(" ", count);
      }
      count.innerHTML = '<span aria-hidden="true">99+</span><span class="unseen">1234</span>';
    }
    const waiting = document.querySelector("#counts > a:not(.dim)");
    if (waiting !== null) waiting.textContent = "1234 waiting for you";
  });
}

async function countsNone(page: Page): Promise<void> {
  await page.evaluate(() => {
    for (const count of document.querySelectorAll("nav .count")) count.remove();
    const workers = document.querySelector("#counts .dim");
    if (workers !== null) workers.textContent = "No Worker is free";
  });
}

async function expectInView(
  button: Locator,
  size: readonly number[],
  warning = button.locator(".warning"),
): Promise<void> {
  const about = size.join("x");
  await warning.scrollIntoViewIfNeeded();
  await expect(warning, about).toBeInViewport({ ratio: 0.95 });
  await expectSeen(warning);
  await button.evaluate((button) => {
    button.scrollIntoView({ block: "end" });
  });
  await expect(button, about).toBeInViewport({ ratio: 0.95 });
  await expectSeen(button);
}

async function opens(home: Home, page: Page, task: number): Promise<void> {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, at(url, task, "#panel"));
  await expect(free(page)).toContainText(HAS_EVERY_NAME);
}

test.describe("with Verdicts to decide", () => {
  test.use({ scenario: "verdicts-with-free-workers" });

  test("the header is as high with much in it as with nothing", async ({ home, page }) => {
    await opens(home, page, 4);
    await countsMany(page);
    const heights = new Map<string, number>();
    for (const size of SIZES) {
      await resizes(page, size);
      heights.set(size.join("x"), await heightOf(page));
      for (const tab of await page.locator("nav a").all()) {
        await expect(tab).toBeInViewport({ ratio: 1 });
      }
      const over = await header(page).evaluate((header) => header.scrollWidth - header.clientWidth);
      expect(over, size.join("x")).toBe(0);
    }
    await countsNone(page);
    for (const size of SIZES) {
      await resizes(page, size);
      expect(await heightOf(page), size.join("x")).toBe(heights.get(size.join("x")));
    }
  });

  test("every free Worker can be found from a list that is cut", async ({ home, page }) => {
    await page.setViewportSize({ width: 320, height: 700 });
    await opens(home, page, 4);
    const isCut = await free(page).evaluate((link) => link.scrollWidth > link.clientWidth);
    expect(isCut).toBe(true);
    await expect(free(page)).toHaveAccessibleName(HAS_EVERY_NAME);
    await free(page).focus();
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(/\/in-progress#workers-heading$/);
    await expect(page.getByRole("heading", { name: "Workers" })).toBeInViewport();
    for (const name of NAMES) {
      await expect(page.locator(`#worker-${name}`)).toContainText("idle");
      await expect(page.locator(`#worker-${name}`)).toBeVisible();
    }
  });

  for (const name of ["Approve", "Reject"]) {
    test(`${name} and its warning can be seen in every size`, async ({ home, page }) => {
      await opens(home, page, 4);
      await countsMany(page);
      const opener = page.getByRole("link", { name: new RegExp(`^${name}\u2026`) });
      const button = page.getByRole("button", { name: new RegExp(`^${name}`) });
      if (name === "Approve") {
        for (const size of TALL) {
          await resizes(page, size);
          await panel(page).evaluate((panel) => {
            panel.scrollTop = 0;
          });
          await expect(opener, size.join("x")).toBeInViewport({ ratio: 1 });
        }
      }
      await opener.click();
      await expect(button).toBeVisible();
      const warning =
        name === "Reject" ? page.getByText("cancelled for good") : button.locator(".warning");
      for (const size of SIZES) {
        await resizes(page, size);
        await expectInView(button, size, warning);
      }
    });
  }
});

test.describe("with a stuck Worker", () => {
  test.use({ scenario: "in-progress-with-free-workers" });

  test("Release and its warning can be seen in every size", async ({ home, page }) => {
    const { url } = await home.startCoordinator();
    await home.work("shop-1", "stuck", "--task", "3", "--reason", "Which one?");
    await home.signIn(page);
    await openLive(page, at(url, 3));
    await expect(free(page)).toContainText(NAMES[0] ?? "");
    await countsMany(page);
    const opener = page.getByRole("link", { name: /^Release\u2026/ });
    for (const size of SIZES) {
      await resizes(page, size);
      await expectInView(opener, size);
    }
    await opener.click();
    const button = page.getByRole("button", { name: /^Release the Task/ });
    await expect(button).toBeVisible();
    for (const size of SIZES) {
      await resizes(page, size);
      await expectInView(button, size);
    }
  });
});

test.describe("with Follow-ups", () => {
  test.use({ scenario: "follow-ups-with-free-workers" });

  test("adding one as a Task and its warning can be seen in every size", async ({ home, page }) => {
    const { url } = await home.startCoordinator();
    await home.signIn(page);
    await openLive(page, `${url}/follow-ups`);
    await expect(free(page)).toContainText(HAS_EVERY_NAME);
    await countsMany(page);
    await page
      .locator(".follow-ups > li", { hasText: "every address a customer" })
      .getByRole("link", { name: /^Add as Task/ })
      .click();
    const button = page.getByRole("button", { name: /^Add the Task/ });
    await expect(button).toBeVisible();
    for (const size of SIZES) {
      await resizes(page, size);
      await expectInView(button, size);
    }
  });
});
