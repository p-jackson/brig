// A tab left open across a server upgrade: binary A is killed and binary B
// (same port) takes over. Does the open tab's live region recover?
//   node upgrade.mjs <binary-A> <binary-B> <port>
import { chromium } from "playwright";
import { spawn, execFileSync } from "node:child_process";

const [binA, binB, port] = process.argv.slice(2);
const base = `http://127.0.0.1:${port}`;
const start = (bin) =>
  new Promise((resolve) => {
    const child = spawn(bin, [], { env: { ...process.env, PORT: port }, stdio: ["ignore", "pipe", "ignore"] });
    child.stdout.on("data", (d) => String(d).includes("LISTENING") && resolve(child));
  });
const log = [];
let a = await start(binA);
const browser = await chromium.launch({ headless: true });
const page = await browser.newPage();
const t0 = Date.now();
page.on("console", (m) => log.push(`${Date.now() - t0}ms console ${m.type()}: ${m.text().slice(0, 200)}`));
page.on("websocket", (ws) => {
  log.push(`${Date.now() - t0}ms websocket created`);
  ws.on("framesent", (f) => log.push(`${Date.now() - t0}ms sent ${String(f.payload).slice(0, 90)}`));
  ws.on("framereceived", (f) => log.push(`${Date.now() - t0}ms received ${String(f.payload).slice(0, 160)}`));
  ws.on("close", () => log.push(`${Date.now() - t0}ms websocket closed`));
});
await page.goto(base + "/");
await page.waitForFunction(() => document.documentElement.dataset.probeConn === "up");
a.kill("SIGKILL");
await new Promise((r) => a.once("exit", r));
const b = await start(binB);
log.push(`${Date.now() - t0}ms binary B listening`);
await page.waitForTimeout(4000);
execFileSync("curl", ["-sS", "-X", "POST", `${base}/api/bump`]);
await page.waitForTimeout(4000);
const state = await page.evaluate(() => ({
  tasksShown: document.querySelectorAll("#tasks li").length,
  conn: document.documentElement.dataset.probeConn,
  shardMarker: [...document.body.childNodes].filter((n) => n.nodeType === 8).map((n) => n.data.slice(0, 70)),
}));
console.log(JSON.stringify({ expectedTasksIfLive: 2, state, log }, null, 2));
await browser.close();
b.kill("SIGTERM");
