import { writeFile } from "node:fs/promises";
import { join } from "node:path";

import type { Page } from "@playwright/test";

import { expect, openLive, test } from "./coordinator.ts";

async function addButtons(page: Page): Promise<void> {
  await page.evaluate(() => {
    const form = document.createElement("form");
    form.method = "post";
    form.innerHTML = "<button>Approve</button><button disabled>Reject</button>";
    const search = document.createElement("form");
    search.innerHTML = "<button>Search</button>";
    document.documentElement.append(form, search);
  });
}

test("a Coordinator that is gone leaves a red banner and a grey board", async ({ home, page }) => {
  const coordinator = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, coordinator.url);
  await addButtons(page);
  const banner = page.getByRole("alert");
  await expect(banner).toBeHidden();
  await expect(page.locator("main")).toHaveCSS("filter", "none");

  const before = Date.now();
  await coordinator.kill();
  await expect(banner).toBeVisible();
  const after = Date.now();

  await expect(banner).toHaveCSS("background-color", "rgb(179, 38, 30)");
  await expect(banner).toContainText("The Coordinator is not answering.");
  await expect(banner.locator("time")).not.toBeEmpty();
  const lastKnown = Date.parse((await banner.locator("time").getAttribute("datetime")) ?? "");
  expect(lastKnown).toBeGreaterThanOrEqual(before);
  expect(lastKnown).toBeLessThanOrEqual(after);
  await expect(page.locator("main")).toHaveCSS("filter", "grayscale(1)");
  await expect(page.getByRole("button", { name: "Approve" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Search" })).toBeEnabled();
});

test("a Coordinator that is back brings the board back with no reload", async ({ home, page }) => {
  const first = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, first.url);
  await addButtons(page);
  await first.kill();
  const banner = page.getByRole("alert");
  await expect(banner).toBeVisible();

  await home.keepBoardOn(first.url);
  const second = await home.startCoordinator();
  expect(second.url).toBe(first.url);
  await expect(banner).toBeHidden({ timeout: 20_000 });
  await expect(page.locator("main")).toHaveCSS("filter", "none");
  await expect(page.getByRole("button", { name: "Approve" })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Reject" })).toBeDisabled();
});

test("a Coordinator that is back but cannot show the board leaves the banner", async ({
  home,
  page,
}) => {
  let isFailing = false;
  await page.routeWebSocket(/./, (socket) => {
    if (!isFailing) {
      socket.connectToServer();
      return;
    }
    socket.onMessage((message) => {
      const { run } = JSON.parse(message.toString()) as { run: number };
      socket.send(JSON.stringify({ run, frame: { t: "error", status: 500 } }));
    });
  });
  const coordinator = await home.startCoordinator();
  await home.signIn(page);
  await openLive(page, coordinator.url);
  await addButtons(page);
  await coordinator.kill();
  const banner = page.getByRole("alert");
  await expect(banner).toBeVisible();

  const failure = page.waitForEvent("console", (message) =>
    message.text().includes("Connected render failed: 500"),
  );
  isFailing = true;
  await failure;
  await expect(banner).toBeVisible();
  await expect(page.locator("main")).toHaveCSS("filter", "grayscale(1)");
  await expect(page.getByRole("button", { name: "Approve" })).toBeDisabled();
});

test("a Coordinator that would reach this desktop is not started", async ({ home }) => {
  await writeFile(join(home.path, "config.toml"), 'board_port = "os"\n');
  await expect(home.startCoordinator()).rejects.toThrow(/would raise notifications/);
  await expect(home.startCoordinatorWithSetClock()).rejects.toThrow(/would raise notifications/);
});
