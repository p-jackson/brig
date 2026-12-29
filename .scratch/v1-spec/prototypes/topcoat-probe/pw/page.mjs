// Loads one path and reports CSP violations, console errors and a snapshot.
//   node page.mjs <base-url> <path>
import { chromium } from "playwright";

const [base, path] = process.argv.slice(2);
const violations = [];
const consoleLines = [];
const browser = await chromium.launch({ headless: true });
const page = await browser.newPage();
await page.exposeFunction("__probeReport", (v) => violations.push(v));
await page.addInitScript(() => {
  document.addEventListener("securitypolicyviolation", (e) =>
    window.__probeReport(`${e.effectiveDirective} blocked=${e.blockedURI} sample=${JSON.stringify(e.sample)} line=${e.lineNumber}`),
  );
});
page.on("console", (msg) => consoleLines.push(`${msg.type()}: ${msg.text().slice(0, 300)}`));
page.on("pageerror", (err) => consoleLines.push(`pageerror: ${String(err).slice(0, 300)}`));
const response = await page.goto(base + path, { waitUntil: "load" });
await page.waitForTimeout(800);
const snapshot = await page.evaluate(() => ({
  slowText: document.querySelector("#slow")?.textContent ?? null,
  slowCount: document.querySelectorAll("#slow").length,
  leftoverTemplates: document.querySelectorAll("template").length,
  inlineRan: window.__inline ?? null,
  control: window.__control ?? null,
  styledColor: document.querySelector("#styled") ? getComputedStyle(document.querySelector("#styled")).color : null,
  topcoatGlobal: typeof window.topcoat,
}));
console.log(JSON.stringify({ path, csp: response.headers()["content-security-policy"] ?? null, snapshot, violations, console: consoleLines }, null, 2));
await browser.close();
