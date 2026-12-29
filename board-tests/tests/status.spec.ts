import { expect, openLive, test } from "./coordinator.ts";

const POLICY =
  "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' https:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

test("the board shows what brig status shows", async ({ home, page }) => {
  await home.startCoordinator();
  await home.signIn(page);
  const status = JSON.parse(await home.brig("status", "--json")) as {
    version: string;
    commit: string;
  };
  await expect(page.locator("#status")).toHaveText(
    `Version ${status.version} (${status.commit}), up for less than a minute`,
  );
});

test("the status updates with no reload", async ({ home, page }) => {
  const coordinator = await home.startCoordinatorWithSetClock();
  await home.signIn(page);
  await openLive(page, coordinator.url);
  let loads = 0;
  page.on("load", () => (loads += 1));
  const status = page.locator("#status");
  await expect(status).toContainText("up for less than a minute");
  coordinator.moveClock(60);
  await expect(status).toContainText("up for 1m");
  coordinator.moveClock(2 * 60 * 60);
  await expect(status).toContainText("up for 2h 1m");
  expect(loads).toBe(0);
});

test("every response carries the content security policy", async ({ home, page, request }) => {
  const { url } = await home.startCoordinator();
  await home.signIn(page);
  const responses = new Map<string, string | undefined>();
  page.on("response", (response) => {
    responses.set(response.url(), response.headers()["content-security-policy"]);
  });
  await page.goto(url);
  expect(responses.size).toBeGreaterThanOrEqual(4);
  expect(new Set(responses.values())).toEqual(new Set([POLICY]));

  const missing = await page.request.get(`${url}/no-such-page`);
  expect(missing.status()).toBe(404);
  expect(missing.headers()["content-security-policy"]).toBe(POLICY);

  const signedOut = await request.get(url);
  expect(signedOut.status()).toBe(403);
  expect(signedOut.headers()["content-security-policy"]).toBe(POLICY);
});

test("a violation of the policy is noticed", async ({ home, page, violations }) => {
  const coordinator = await home.startCoordinator();
  await page.goto(coordinator.url);
  await page.evaluate(() => {
    const script = document.createElement("script");
    script.textContent = "1";
    document.body.append(script);
  });
  await expect.poll(() => violations.splice(0)).toEqual(["script-src-elem inline"]);
});
