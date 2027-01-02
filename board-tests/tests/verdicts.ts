import { spawn } from "node:child_process";
import { once } from "node:events";
import { readFile, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";

import type { Locator, Page } from "@playwright/test";

import { expect, type Home } from "./coordinator.ts";

interface Shown {
  readonly verdict: { readonly id: number };
  readonly changes: readonly {
    readonly key: string;
    readonly base: string;
    readonly head: string;
  }[];
}

export const panel = (page: Page): Locator => page.getByRole("complementary", { name: "Picked Task" });
export const card = (page: Page, task: number): Locator => page.locator(`#task-${task.toString()}`);
export const said = (page: Page): Locator => page.locator("#said");
export const changed = (page: Page): Locator => page.locator(".changed");
export const at = (url: string, task: number, more = ""): string =>
  `${url}/in-progress?task=${task.toString()}${more}`;
export const wordsOf = (elements: Locator): Promise<string[]> =>
  elements.evaluateAll((elements) =>
    elements.map((element) => element.textContent.replace(/\s+/g, " ").trim()),
  );

export async function shown(home: Home, task: number): Promise<Shown> {
  return JSON.parse(await home.brig("task", "show", task.toString(), "--json")) as Shown;
}

export async function verdictOf(home: Home, task: number): Promise<number> {
  return (await shown(home, task)).verdict.id;
}

export async function revises(home: Home, task: number, worker: string): Promise<void> {
  const [change] = (await shown(home, task)).changes;
  if (change === undefined) throw new Error("the Task has no Change");
  const named = ["--task", task.toString()];
  const file = join(home.path, "move.toml");
  const plan = await home.attach(task, "plan", "- Another plan", worker);
  const risk = 'risk = "low"\ninterface = false\n';
  await writeFile(file, `[[change]]\nkey = "${change.key}"\n${risk}`);
  await home.work(worker, "plan", ...named, "--plan", plan.toString(), file);
}

export async function givesAnotherVerdict(home: Home, task: number, worker: string): Promise<number> {
  await revises(home, task, worker);
  const [change] = (await shown(home, task)).changes;
  if (change === undefined) throw new Error("the Task has no Change");
  const named = ["--task", task.toString()];
  const file = join(home.path, "move.toml");
  const reasons = await home.attach(task, "verdict-reasons", "- Look again", worker);
  const said = `recommendation = "review-first"\nreasons = ${reasons.toString()}\n`;
  const of = `[[change]]\nkey = "${change.key}"\ncommit = "${change.head}"\nread = true\n`;
  await writeFile(file, `${said}${of}`);
  await home.work(worker, "verdict", ...named, file);
  return verdictOf(home, task);
}

export const slowly = async (page: Page, path: string): Promise<() => void> => {
  const held: (() => void)[] = [];
  await page.route(path, async (route) => {
    await new Promise<void>((resolve) => held.push(resolve));
    await route.continue();
  });
  return () => {
    for (const go of held.splice(0)) go();
  };
};

export async function decisionsOn(home: Home, task: number): Promise<string[]> {
  const history = await home.brig("task", "history", task.toString());
  const made = /\b(approved Task|sent Task \d+ back|rejected Task)\b/;
  return history.split("\n").filter((line) => made.test(line));
}

export async function listens(home: Home, worker: string, task: number): Promise<() => Promise<string>> {
  const access = await readFile(join(home.path, "access", `${worker}.json`), "utf8");
  const program = join(import.meta.dirname, "../../target/debug/brig-worker");
  const wait = spawn(program, ["wait", "--task", task.toString()], {
    env: { ...(JSON.parse(access) as NodeJS.ProcessEnv), HOME: home.path },
    stdio: ["ignore", "pipe", "ignore"],
  });
  const heard = wait.stdout.toArray().then((parts) => parts.join(""));
  await expect
    .poll(async () => {
      const workers = await home.brig("worker", "list");
      const about = workers.slice(workers.indexOf(worker));
      return /Listening: (yes|no)/.exec(about)?.[1];
    })
    .toBe("yes");
  return () => heard;
}

export async function anotherPort(
  to?: string,
): Promise<{ readonly url: string; readonly close: () => void }> {
  const server = createServer((_, answer) => {
    answer.setHeader("content-type", "text/html");
    if (to !== undefined) {
      answer.statusCode = 302;
      answer.setHeader("location", to);
    }
    answer.end("<!doctype html><title>Another page</title><p>Another page</p>");
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const { port } = server.address() as AddressInfo;
  return { url: `http://127.0.0.1:${port.toString()}/`, close: () => server.close() };
}

export async function expectNotFromElsewhere(page: Page): Promise<void> {
  await expect(page.locator("body")).toHaveText(
    /^\s*Brig\s*Another page led here, and the board does not open from one\. To open it, run brig board in a terminal on this computer, or type its address\.\s*$/,
  );
}

export const postsOf = (page: Page): string[] => {
  const posts: string[] = [];
  page.on("request", (request) => {
    if (/\/(approve|send-back|reject|release|add-task|mark-follow-up|mark-refusals-seen)$/.test(request.url())) posts.push(request.postData() ?? "");
  });
  return posts;
};

export const sealOf = (page: Page): Promise<string> =>
  page.locator('form[data-box] input[name="seal"]').inputValue();
