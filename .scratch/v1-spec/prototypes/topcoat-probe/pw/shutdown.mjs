// Question D: Topcoat router + plain hyper on TCP + plain hyper on a unix
// socket in one runtime; one SIGTERM stops all three.
//   node shutdown.mjs <server-binary> <topcoat-port> <plain-port> <socket-path> [with-tab]
import { chromium } from "playwright";
import { spawn, execFileSync } from "node:child_process";
import { existsSync } from "node:fs";

const [bin, port, plainPort, sock, withTab] = process.argv.slice(2);
const child = spawn(bin, [], {
  env: { ...process.env, PORT: port, PROBE_PLAIN_PORT: plainPort, PROBE_PLAIN_SOCK: sock },
  stdio: ["ignore", "pipe", "pipe"],
});
let out = "";
let err = "";
child.stdout.on("data", (d) => (out += d));
child.stderr.on("data", (d) => (err += d));
while (!out.includes("LISTENING")) await new Promise((r) => setTimeout(r, 20));

const curl = (...args) => execFileSync("curl", ["-sS", "-o", "/dev/null", "-w", "%{http_code} HTTP/%{http_version}", ...args]).toString();
const report = {
  topcoatPage: curl(`http://127.0.0.1:${port}/`),
  plainTcp: execFileSync("curl", ["-sS", `http://127.0.0.1:${plainPort}/`]).toString().trim(),
  plainUnix: execFileSync("curl", ["-sS", "--unix-socket", sock, "http://localhost/"]).toString().trim(),
  topcoatAgainAfterPlain: curl(`http://127.0.0.1:${port}/health`),
};

let browser;
let wsClosedAt = null;
if (withTab) {
  browser = await chromium.launch({ headless: true });
  const page = await browser.newPage();
  page.on("websocket", (ws) => ws.on("close", () => (wsClosedAt = Date.now())));
  await page.goto(`http://127.0.0.1:${port}/`);
  await page.waitForFunction(() => document.documentElement.dataset.probeConn === "up");
  report.liveTabConnected = true;
}

const t0 = Date.now();
child.kill("SIGTERM");
const exit = await new Promise((r) => child.once("exit", (code, signal) => r({ code, signal })));
report.exit = exit;
report.msFromSigtermToExit = Date.now() - t0;
if (withTab) report.msFromSigtermToTabSocketClose = wsClosedAt ? wsClosedAt - t0 : null;
report.socketFileRemoved = !existsSync(sock);
report.stderr = err.trim().split("\n");
const refused = (url) => { try { execFileSync("curl", ["-sS", "-m", "1", url], { stdio: "pipe" }); return false; } catch { return true; } };
report.portsClosedAfterExit = { topcoat: refused(`http://127.0.0.1:${port}/`), plain: refused(`http://127.0.0.1:${plainPort}/`) };
console.log(JSON.stringify(report, null, 2));
await browser?.close();
