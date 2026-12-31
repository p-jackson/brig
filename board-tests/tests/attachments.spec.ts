import { writeFile } from "node:fs/promises";
import { join } from "node:path";

import type { Locator, Page } from "@playwright/test";

import { expect, openLive, test } from "./coordinator.ts";

const HOSTILE = `- <b>Read</b> [this](https://a.example/one) first

<script>document.title = "taken"</script>

An <img src="/tasks" onerror="document.title = 'taken'"> inline.

[Approve](javascript:document.title='taken') or <https://b.example/two>

![a view](http://c.example/view.png)

<form action="/sign-in" method="post"><button>Approve</button></form>
`;

const panel = (page: Page): Locator => page.getByRole("complementary", { name: "Picked Task" });
const list = (page: Page): Locator => page.locator("#attachments");
const document = (page: Page): Locator => panel(page).getByRole("article");
const link = (page: Page, name: string): Locator => panel(page).getByRole("link", { name });
const scrollOf = (page: Page): Promise<number> => panel(page).evaluate((panel) => panel.scrollTop);

const paragraphs = (count: number): string =>
  Array.from({ length: count }, (_, at) => `Paragraph ${at.toString()}`).join("\n\n");

function countLoads(page: Page): () => number {
  let loads = 0;
  page.on("load", () => (loads += 1));
  return () => loads;
}

test.use({ scenario: "attachments" });

test("what a Worker wrote as HTML, a link or an http image is harmless text", async ({
  home,
  page,
}) => {
  const asked: string[] = [];
  page.on("request", (request) => asked.push(new URL(request.url()).host));
  const { url } = await home.startCoordinator();
  const id = await home.attach(1, "report", HOSTILE);
  await home.signIn(page);
  await openLive(page, `${url}/tasks?task=1`);
  await expect(list(page)).toContainText("<b>Read</b> this (https://a.example/one) first");
  await list(page).getByRole("link", { name: "Report" }).click();
  await expect(page).toHaveURL(`${url}/tasks?task=1&attachment=${id.toString()}#panel`);

  for (const text of [
    "<b>Read</b> this (https://a.example/one) first",
    `<script>document.title = "taken"</script>`,
    `An <img src="/tasks" onerror="document.title = 'taken'"> inline.`,
    "Approve (javascript:document.title='taken') or https://b.example/two",
    "a view (http://c.example/view.png)",
    `<form action="/sign-in" method="post"><button>Approve</button></form>`,
  ]) {
    await expect(document(page)).toContainText(text);
  }
  await expect(document(page).locator("a, b, script, img, form, button")).toHaveCount(0);
  await expect(page).toHaveTitle("Brig");
  expect(new Set(asked)).toEqual(new Set([new URL(url).host]));
});

test("an https image is asked for without saying where from", async ({ home, page }) => {
  const asked = page.waitForRequest("https://a.example/view.png");
  await page.route("https://a.example/**", (route) =>
    route.fulfill({
      contentType: "image/svg+xml",
      body: `<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"/>`,
    }),
  );
  const { url } = await home.startCoordinator();
  const id = await home.attach(1, "report", "![a view](https://a.example/view.png)");
  await home.signIn(page);
  await page.goto(`${url}/tasks?task=1&attachment=${id.toString()}`);
  await expect(document(page).locator("img")).toBeVisible();
  await expect(document(page)).toHaveText("a view (https://a.example/view.png)");
  expect((await (await asked).allHeaders())["referer"]).toBeUndefined();
});

test("the Attachments are read one after another, each with who wrote it", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, `${url}/tasks?task=1`);
  const loads = countLoads(page);
  await expect(list(page).getByRole("link")).toHaveText([
    /^Plan Compare three schedules against a week of failures by Worker ada$/,
    /^Guidance Leave out the queue the vendor has shut down by the host side$/,
  ]);

  await list(page).getByRole("link", { name: "Plan" }).focus();
  await page.keyboard.press("Enter");
  await expect(panel(page)).toBeFocused();
  await expect(panel(page)).toContainText("Written by Worker ada");
  await expect(panel(page)).toContainText("1 of 2");
  await expect(panel(page).getByRole("heading", { name: "History" })).toHaveCount(0);
  await expect(document(page).getByRole("listitem")).toHaveCount(6);
  await expect(panel(page).getByText("Previous")).toHaveAttribute("aria-disabled", "true");

  await link(page, "Next").focus();
  await page.keyboard.press("Enter");
  await expect(panel(page)).toContainText("Written by the host side");
  await expect(document(page)).toContainText("Eight attempts are enough");
  await expect(panel(page).getByText("Next")).toBeFocused();
  await link(page, "Previous").click();
  await expect(panel(page)).toContainText("Written by Worker ada");
  await page.goBack();
  await expect(panel(page)).toContainText("Written by the host side");

  await page.reload();
  await expect(panel(page)).toContainText("Written by the host side");
  await link(page, "Back to Task 1").click();
  await expect(panel(page).getByRole("heading", { name: "History" })).toBeVisible();
  await expect(list(page).getByRole("link", { name: "Guidance" })).toBeFocused();
  await expect(list(page).getByRole("link", { name: "Guidance" })).toBeInViewport();
  expect(loads()).toBe(1);
});

test("a new Attachment is listed at once and moves nothing in an open one", async ({
  home,
  page,
}) => {
  const { url } = await home.startCoordinator();
  const first = await home.attach(1, "report", paragraphs(60));
  await home.signIn(page);
  await openLive(page, `${url}/tasks?task=1`);
  const loads = countLoads(page);
  await expect(list(page).getByRole("link")).toHaveCount(3);
  await home.attach(1, "follow-up", `- Later\n\n${paragraphs(60)}`);
  await expect(list(page).getByRole("link", { name: "Follow-up Later by Worker ada" })).toBeVisible();

  await list(page).getByRole("link", { name: "Report" }).click();
  await expect(panel(page)).toContainText("3 of 4");
  await expect.poll(() => scrollOf(page)).toBe(0);
  const end = await panel(page).evaluate((panel) => {
    panel.scrollTop = panel.scrollHeight;
    return panel.scrollTop;
  });
  expect(end).toBeGreaterThan(0);
  await link(page, "Next").focus();
  await home.attach(1, "follow-up", "- Much later");
  await expect(panel(page)).toContainText("3 of 5");
  expect(await scrollOf(page)).toBe(end);
  await expect(link(page, "Next")).toBeFocused();
  await expect(panel(page).getByText("Written by Worker ada")).toBeInViewport();
  expect(page.url()).toContain(`attachment=${first.toString()}`);

  await page.keyboard.press("Enter");
  await expect(panel(page)).toContainText("4 of 5");
  await expect.poll(() => scrollOf(page)).toBe(0);
  expect(loads()).toBe(0);
});

test("going back to the Task shows the row that was opened", async ({ home, page }) => {
  await page.setViewportSize({ width: 1280, height: 500 });
  const { url } = await home.startCoordinator();
  let last = 0;
  for (let at = 0; at < 20; at += 1) {
    last = await home.attach(1, "report", `- Report ${at.toString()}`);
  }
  await home.signIn(page);
  await openLive(page, `${url}/tasks?task=1`);
  const row = page.locator(`#attachment-${last.toString()}`);
  await expect(row).not.toBeInViewport();
  await row.click();
  await expect(panel(page)).toContainText("22 of 22");
  await link(page, "Back to Task 1").click();
  await expect(row).toBeFocused();
  await expect(row).toBeInViewport({ ratio: 1 });
  expect(await scrollOf(page)).toBeGreaterThan(0);
});

test("a document of very many elements does not stop the page", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  await home.attach(1, "report", "a\n\n".repeat(20_000));
  const list = await home.attach(1, "report", "- *b*\n".repeat(9_999));
  const tooLong = `${"*c* ".repeat(20_001)}end`;
  await home.attach(1, "report", tooLong);
  await home.signIn(page);
  await openLive(page, `${url}/tasks?task=1&attachment=${list.toString()}`);
  await expect(document(page).getByRole("listitem")).toHaveCount(9_999);
  await link(page, "Previous").click();
  await expect(document(page).getByRole("paragraph")).toHaveCount(20_000);
  await home.attach(1, "follow-up", "- Later");
  await expect(panel(page)).toContainText("3 of 6");
  await link(page, "Next").click();
  await expect(document(page).getByRole("listitem")).toHaveCount(9_999);
  await link(page, "Next").click();
  await expect(panel(page)).toContainText("too long or too deeply nested to lay out");
  expect(await document(page).textContent()).toBe(tooLong);
});

test("an open Attachment comes back with a lost connection", async ({ home, page }) => {
  const first = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, `${first.url}/tasks?task=1&attachment=1`);
  await first.kill();
  const banner = page.getByRole("alert");
  await expect(banner).toBeVisible();
  await link(page, "Next").click();
  await expect(panel(page)).toContainText("Written by Worker ada");

  await writeFile(join(home.path, "config.toml"), `board_port = ${new URL(first.url).port}`);
  await home.startCoordinator();
  await expect(banner).toBeHidden({ timeout: 20_000 });
  await expect(panel(page)).toContainText("1 of 2");
  await link(page, "Next").click();
  await expect(panel(page)).toContainText("Written by the host side");
});

test("a wide document scrolls inside its own frame", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  const row = `${"a wide cell | ".repeat(20)}\n`;
  const text = `${"x".repeat(400)}\n\n${row}${"- | ".repeat(20)}\n${row}\n\`\`\`\n${"y ".repeat(200)}\n\`\`\``;
  const id = await home.attach(1, "report", text);
  await home.signIn(page);
  for (const width of [390, 1280]) {
    await page.setViewportSize({ width, height: 700 });
    await page.goto(`${url}/tasks?task=1&attachment=${id.toString()}`);
    await expect(document(page).getByRole("table")).toBeVisible();
    const overflow = await panel(page).evaluate((panel) => panel.scrollWidth - panel.clientWidth);
    expect(overflow).toBe(0);
  }
});

test("the deepest text of a document can be scrolled to and read", async ({ home, page }) => {
  const { url } = await home.startCoordinator();
  const deepest = [`${">".repeat(32)} the deepest`, `${"- ".repeat(16)}the deepest`];
  const ids: number[] = [];
  for (const text of deepest) ids.push(await home.attach(1, "report", text));
  await home.signIn(page);
  for (const width of [390, 1280]) {
    await page.setViewportSize({ width, height: 900 });
    for (const id of ids) {
      await page.goto(`${url}/tasks?task=1&attachment=${id.toString()}`);
      const text = document(page).getByText("the deepest");
      await text.evaluate((element) => {
        element.scrollIntoView({ inline: "end" });
      });
      await expect(text).toBeInViewport({ ratio: 1 });
      const overflow = await panel(page).evaluate((panel) => panel.scrollWidth - panel.clientWidth);
      expect(overflow).toBe(0);
    }
  }
});
