// Drives the probe server in headless Chromium and reports, per phase, what
// worked and which CSP violations / console errors fired.
//
//   node probe.mjs <server-binary> <port> [label]
//
// Server environment (PROBE_CSP, PROBE_CSP_VIA, PROBE_ASSETS_DIR, ...) is
// inherited from this process. PROBE_SKIP_DISCONNECT=1 skips the slow
// kill/restart phases. PROBE_BACKOFF_MS sets how long to watch reconnects.
import { chromium } from "playwright";
import { spawn, execFileSync } from "node:child_process";
import { createInterface } from "node:readline";

const [bin, portArg, label = "run"] = process.argv.slice(2);
const port = Number(portArg);
const base = `http://127.0.0.1:${port}`;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function startServer() {
  const child = spawn(bin, [], { env: { ...process.env, PORT: String(port) }, stdio: ["ignore", "pipe", "pipe"] });
  child.stderr.on("data", () => {});
  return new Promise((resolve, reject) => {
    createInterface({ input: child.stdout }).on("line", (line) => {
      if (line.startsWith("LISTENING")) resolve(child);
    });
    child.once("exit", (code) => reject(new Error(`server exited early: ${code}`)));
  });
}

let phase = "setup";
const records = []; // {phase, kind, ...}
const note = (kind, data) => records.push({ phase, t: Date.now(), kind, ...data });

let server = await startServer();
const browser = await chromium.launch({ headless: true });
const context = await browser.newContext();
const page = await context.newPage();

await page.exposeFunction("__probeReport", (kind, data) => note(kind, data));
await page.addInitScript(() => {
  const report = (kind, data) => window.__probeReport?.(kind, data);
  document.addEventListener("securitypolicyviolation", (e) =>
    report("csp-violation", {
      effectiveDirective: e.effectiveDirective,
      blockedURI: e.blockedURI,
      sample: e.sample,
      sourceFile: e.sourceFile,
      line: e.lineNumber,
    }),
  );
  // Count every `new Function(...)` / `Function(...)`, allowed or not.
  const RealFunction = window.Function;
  window.__functionCtorCalls = 0;
  window.Function = new Proxy(RealFunction, {
    construct(target, args, newTarget) {
      window.__functionCtorCalls++;
      report("function-ctor", { args: args.map(String).join(" | ").slice(0, 120) });
      return Reflect.construct(target, args, newTarget);
    },
    apply(target, thisArg, args) {
      window.__functionCtorCalls++;
      report("function-ctor", { args: args.map(String).join(" | ").slice(0, 120) });
      return Reflect.apply(target, thisArg, args);
    },
  });
  // Anything the runtime dispatches programmatically.
  const realDispatch = EventTarget.prototype.dispatchEvent;
  EventTarget.prototype.dispatchEvent = function (event) {
    report("dispatched-event", { type: event.type, target: this === window ? "window" : this === document ? "document" : this.nodeName ?? String(this) });
    return realDispatch.call(this, event);
  };
  // Attribute changes on <html> and <body> (a "disconnected" class would show here).
  const observe = () => {
    for (const el of [document.documentElement, document.body]) {
      if (!el) continue;
      new MutationObserver((list) => {
        for (const m of list) report("attr-mutation", { on: m.target.nodeName, attr: m.attributeName, value: m.target.getAttribute(m.attributeName) });
      }).observe(el, { attributes: true });
    }
  };
  if (document.body) observe();
  else document.addEventListener("DOMContentLoaded", observe);
});

page.on("console", (msg) => note("console", { type: msg.type(), text: msg.text().slice(0, 400) }));
page.on("pageerror", (err) => note("pageerror", { text: String(err).slice(0, 400) }));
page.on("requestfailed", (req) => note("requestfailed", { url: req.url(), failure: req.failure()?.errorText }));
page.on("response", (res) => note("response", { status: res.status(), method: res.request().method(), url: res.url().replace(base, "") }));
const sockets = [];
page.on("websocket", (ws) => {
  const entry = { url: ws.url(), opened: Date.now(), frames: 0, closed: null, error: null, firstReceived: null };
  sockets.push(entry);
  note("websocket-created", { url: ws.url() });
  ws.on("framesent", (f) => { if (entry.frames++ < 2) note("ws-frame-sent", { payload: String(f.payload).slice(0, 300) }); });
  ws.on("framereceived", (f) => {
    entry.firstReceived ??= Date.now();
    if (entry.frames++ < 4) note("ws-frame-received", { payload: String(f.payload).slice(0, 200) });
  });
  ws.on("socketerror", (e) => { entry.error = String(e); note("ws-error", { error: String(e) }); });
  ws.on("close", () => { entry.closed = Date.now(); note("ws-close", { url: ws.url() }); });
});

const result = { label, csp: null, phases: {} };
const waitFor = async (fn, timeout = 5000) => {
  try { await page.waitForFunction(fn, null, { timeout }); return true; } catch { return false; }
};
const socketLive = async (from, timeout = 5000) => {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    if (sockets.slice(from).some((s) => s.firstReceived)) return true;
    await sleep(25);
  }
  return false;
};

try {
  // ---- first render ------------------------------------------------------
  phase = "first-render";
  const response = await page.goto(base + "/", { waitUntil: "load" });
  result.csp = response.headers()["content-security-policy"] ?? null;
  result.phases["first-render"] = await page.evaluate(() => ({
    status: "rendered",
    tasks: document.querySelectorAll("#tasks li").length,
    task1Text: document.querySelector("#task-1")?.textContent,
    xssRan: window.__xss ?? null,
    stylesheetApplied: getComputedStyle(document.body).fontFamily,
    ownScriptRan: document.documentElement.dataset.boardJs ?? null,
    inlineScriptsInDom: [...document.scripts].filter((s) => !s.src).length,
    scriptSrcs: [...document.scripts].map((s) => s.getAttribute("src")),
  }));

  // ---- websocket ---------------------------------------------------------
  phase = "websocket";
  const live = await socketLive(0);
  result.phases["websocket"] = { connectedAndReceivedFrame: live, url: sockets[0]?.url ?? null, error: sockets[0]?.error ?? null };

  // ---- live update -------------------------------------------------------
  phase = "live-update";
  await page.evaluate(() => {
    document.querySelector("#task-1").__probeMarker = "kept";
    document.querySelector("#tasks").__probeMarker = "kept";
  });
  const t0 = Date.now();
  const curlOut = execFileSync("curl", ["-sS", "-X", "POST", `${base}/api/bump`]).toString().trim();
  const arrived = await waitFor(() => document.querySelector("#task-2") !== null, 3000);
  result.phases["live-update"] = {
    curlReturned: curlOut,
    arrived,
    ms: arrived ? Date.now() - t0 : null,
    ...(await page.evaluate(() => ({
      tasks: document.querySelectorAll("#tasks li").length,
      existingLiKeptIdentity: document.querySelector("#task-1").__probeMarker ?? null,
      ulKeptIdentity: document.querySelector("#tasks").__probeMarker ?? null,
    }))),
  };

  // ---- form post + redirect ---------------------------------------------
  phase = "form-post";
  const before = sockets.length;
  await Promise.all([page.waitForNavigation({ waitUntil: "load" }), page.click("#approve")]);
  const liveAgain = await socketLive(before);
  result.phases["form-post"] = {
    url: page.url().replace(base, ""),
    websocketReconnectedAfterNavigation: liveAgain,
    ...(await page.evaluate(() => ({
      approved: document.querySelectorAll('#tasks li[data-stage="approved"]').length,
      tasks: document.querySelectorAll("#tasks li").length,
      approvedColor: getComputedStyle(document.querySelector("#tasks li")).color,
      ownScriptRan: document.documentElement.dataset.boardJs ?? null,
    }))),
  };

  // ---- new Function / globals -------------------------------------------
  phase = "runtime-surface";
  result.phases["runtime-surface"] = await page.evaluate(() => ({
    functionCtorCalls: window.__functionCtorCalls,
    topcoatGlobals: Object.getOwnPropertyNames(window).filter((k) => /topcoat/i.test(k)),
    htmlAttrs: [...document.documentElement.attributes].map((a) => `${a.name}=${a.value}`),
    bodyAttrs: [...document.body.attributes].map((a) => `${a.name}=${a.value}`),
  }));

  // ---- counter check: page.evaluate runs with DevTools privileges, so CSP
  // does not block this call; it only shows the Function counter counts. The
  // real CSP control is the /control page (see page.mjs).
  phase = "counter-check";
  result.phases["counter-check"] = await page.evaluate(() => {
    try { return { newFunction: String(new Function("return 1")()) }; } catch (e) { return { newFunction: `threw ${e.name}` }; }
  });
  await sleep(100);

  if (!process.env.PROBE_SKIP_DISCONNECT) {
    // ---- server killed ---------------------------------------------------
    phase = "disconnect";
    const htmlBefore = await page.evaluate(() => document.body.innerHTML);
    const socketsBefore = sockets.length;
    const killedAt = Date.now();
    server.kill("SIGKILL");
    await new Promise((r) => server.once("exit", r));
    const watch = Number(process.env.PROBE_BACKOFF_MS ?? 17000);
    await sleep(watch);
    const attempts = sockets.slice(socketsBefore).map((s) => s.opened - killedAt);
    result.phases["disconnect"] = {
      watchedMs: watch,
      liveSocketClosedAfterMs: sockets[socketsBefore - 1]?.closed ? sockets[socketsBefore - 1].closed - killedAt : null,
      reconnectAttemptsAtMs: attempts,
      bodyUnchanged: (await page.evaluate(() => document.body.innerHTML)) === htmlBefore,
      htmlAttrs: await page.evaluate(() => [...document.documentElement.attributes].map((a) => `${a.name}=${a.value}`)),
    };

    // ---- server restarted on the same port -------------------------------
    phase = "reconnect";
    const restartAt = Date.now();
    const socketsAtRestart = sockets.length;
    server = await startServer();
    const listeningAfter = Date.now() - restartAt;
    // Fresh process: state is back to one queued task.
    const refreshed = await waitFor(() => document.querySelectorAll("#tasks li").length === 1, 40000);
    result.phases["reconnect"] = {
      serverListeningAfterMs: listeningAfter,
      pageShowsNewStateAfterMs: refreshed ? Date.now() - restartAt : null,
      newSocketOpenedAfterMs: sockets[socketsAtRestart] ? sockets[socketsAtRestart].opened - restartAt : null,
      tasks: await page.evaluate(() => document.querySelectorAll("#tasks li").length),
      stage: await page.evaluate(() => document.querySelector("#tasks li")?.dataset.stage),
    };
  }
} catch (error) {
  result.error = String(error);
} finally {
  await browser.close();
  server.kill("SIGTERM");
}

// Summarise records per phase.
const summary = {};
for (const r of records) {
  const s = (summary[r.phase] ??= { violations: [], console: [], pageerrors: [], functionCtor: [], dispatched: [], attrMutations: [], requestfailed: [], responses: [], ws: [] });
  if (r.kind === "csp-violation") s.violations.push(`${r.effectiveDirective} blocked=${r.blockedURI} sample=${JSON.stringify(r.sample)} at ${r.sourceFile ?? ""}:${r.line ?? ""}`);
  else if (r.kind === "console") s.console.push(`${r.type}: ${r.text}`);
  else if (r.kind === "pageerror") s.pageerrors.push(r.text);
  else if (r.kind === "function-ctor") s.functionCtor.push(r.args);
  else if (r.kind === "dispatched-event") s.dispatched.push(`${r.type}@${r.target}`);
  else if (r.kind === "attr-mutation") s.attrMutations.push(`${r.on}[${r.attr}]=${r.value}`);
  else if (r.kind === "requestfailed") s.requestfailed.push(`${r.url} ${r.failure}`);
  else if (r.kind === "response") s.responses.push(`${r.status} ${r.method} ${r.url}`);
  else if (r.kind.startsWith("ws")) s.ws.push(`${r.kind} ${r.url ?? r.payload ?? r.error ?? ""}`);
}
for (const s of Object.values(summary)) {
  // Collapse repeated console lines (reconnect failures repeat).
  const counts = new Map();
  for (const line of s.console) counts.set(line, (counts.get(line) ?? 0) + 1);
  s.console = [...counts].map(([line, n]) => (n > 1 ? `${n}x ${line}` : line));
  for (const key of Object.keys(s)) if (s[key].length === 0) delete s[key];
}
result.observed = summary;
console.log(JSON.stringify(result, null, 2));
