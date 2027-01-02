import { type ChildProcess, execFile, spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { createInterface } from "node:readline";
import { promisify } from "node:util";

import { expect, type Locator, type Page, test as base } from "@playwright/test";

const PROGRAMS = join(import.meta.dirname, "../../target/debug");
const NO_DESKTOP = join(import.meta.dirname, "../../crates/brig-testkit/no-desktop");
const PATH = [NO_DESKTOP, process.env["PATH"] ?? "/usr/bin:/bin"].join(delimiter);
const MORE_THAN_A_TEST_LASTS = 1_000_000;
const run = promisify(execFile);
const configOf = (home: string) => join(home, "config.toml");

export class Coordinator {
  private constructor(
    readonly url: string,
    private readonly process: ChildProcess,
  ) {}

  static async start(home: string, program: string, ...args: string[]): Promise<Coordinator> {
    if (!/^alert_command = /m.test(await readFile(configOf(home), "utf8"))) {
      throw new Error("this Coordinator would raise notifications on the desktop");
    }
    const process = spawn(join(PROGRAMS, program), args, {
      env: { BRIG_HOME: home, PATH },
      stdio: ["pipe", "ignore", "pipe"],
    });
    const url = await new Promise<string>((resolve, reject) => {
      const log: string[] = [];
      const lines = createInterface(process.stderr);
      lines.on("line", (line) => {
        log.push(line);
        const address = /board=(http:\S+)/.exec(line)?.[1];
        if (address !== undefined) resolve(address);
      });
      lines.on("close", () => {
        reject(new Error(`the Coordinator did not start:\n${log.join("\n")}`));
      });
      process.on("error", reject);
    });
    return new Coordinator(url, process);
  }

  moveClock(seconds: number): void {
    this.process.stdin?.write(`${seconds.toString()}\n`);
  }

  sleepClock(seconds: number): void {
    this.process.stdin?.write(`sleep ${seconds.toString()}\n`);
  }

  letUsageGo(): void {
    this.process.stdin?.write("let go\n");
  }

  async kill(): Promise<void> {
    if (this.process.exitCode !== null || this.process.signalCode !== null) return;
    const exited = once(this.process, "exit");
    this.process.kill("SIGKILL");
    await exited;
  }
}

export interface Spent {
  readonly exports?: number;
  readonly rows?: number;
  readonly pause?: number;
  readonly model?: string;
  readonly skills?: readonly string[];
}

export interface Home {
  readonly path: string;
  readonly brig: (...args: string[]) => Promise<string>;
  readonly work: (worker: string, ...args: string[]) => Promise<string>;
  readonly attach: (task: number, label: string, text: string, worker?: string) => Promise<number>;
  readonly spend: (worker: string, spent?: Spent) => Promise<string>;
  readonly keepSpending: (
    worker: string,
    spent: Omit<Spent, "exports">,
  ) => () => Promise<void>;
  readonly openBoard: () => Promise<string>;
  readonly signIn: (page: Page) => Promise<void>;
  readonly keepBoardOn: (url: string) => Promise<void>;
  readonly startCoordinator: () => Promise<Coordinator>;
  readonly startCoordinatorWithSetClock: () => Promise<Coordinator>;
  readonly startCoordinatorWithHeldUsage: () => Promise<Coordinator>;
}

declare global {
  interface Window {
    reportViolation: (violation: string) => Promise<void>;
  }
}

export const test = base.extend<{ scenario: string; home: Home; violations: string[] }>({
  scenario: ["empty", { option: true }],

  home: async ({ scenario }, use) => {
    const path = await mkdtemp(join(tmpdir(), "brig-board-"));
    await run(join(PROGRAMS, "scenario"), [scenario, path, process.pid.toString()]);
    const started: Coordinator[] = [];
    const start = async (program: string, ...args: string[]) => {
      const coordinator = await Coordinator.start(path, program, ...args);
      started.push(coordinator);
      return coordinator;
    };
    const brig = async (...args: string[]) =>
      (await run(join(PROGRAMS, "brig"), args, { env: { BRIG_HOME: path, PATH } })).stdout;
    const work = async (worker: string, ...args: string[]) => {
      const access = await readFile(join(path, "access", `${worker}.json`), "utf8");
      const env = { ...(JSON.parse(access) as NodeJS.ProcessEnv), HOME: path };
      return (await run(join(PROGRAMS, "brig-worker"), args, { env })).stdout;
    };
    const attach = async (task: number, label: string, text: string, worker = "ada") => {
      const file = join(path, "attached.md");
      await writeFile(file, text);
      const args = ["attach", "--task", task.toString(), "--label", label, file];
      const stdout = await work(worker, ...args);
      const id = /^Attachment: (\d+)$/m.exec(stdout)?.[1];
      if (id === undefined) throw new Error(`nothing was attached:\n${stdout}`);
      return Number(id);
    };
    const spender = (worker: string, spent: Spent) => {
      const { exports = 1, rows = 1, pause = 0, model = "claude-sonnet-5-6", skills = [] } = spent;
      const access = join(path, "access", `${worker}.json`);
      const numbers = [exports, rows, pause].map((number) => number.toString());
      const args = [access, ...numbers, model, ...skills];
      return run(join(PROGRAMS, "usage-stand-in"), args, { env: { PATH } });
    };
    const spend = async (worker: string, spent: Spent = {}) =>
      (await spender(worker, spent)).stdout;
    const spending: (() => Promise<void>)[] = [];
    const keepSpending = (worker: string, spent: Omit<Spent, "exports">) => {
      const spends = spender(worker, { ...spent, exports: MORE_THAN_A_TEST_LASTS });
      const isOver = spends.then(
        () => undefined,
        (error: unknown) => {
          if (!spends.child.killed) throw error;
        },
      );
      isOver.catch(() => undefined);
      const stop = (): Promise<void> => {
        spends.child.kill();
        return isOver;
      };
      spending.push(stop);
      return stop;
    };
    const openBoard = async () => {
      expect(await brig("board")).toBe("opened\n");
      const opened = await readFile(join(path, "opened"), "utf8");
      const link = opened.trimEnd().split("\n").at(-1);
      if (link === undefined) throw new Error("no browser was opened");
      return link;
    };
    const keepBoardOn = async (url: string) => {
      const config = await readFile(configOf(path), "utf8");
      const kept = config.replace('board_port = "os"', `board_port = ${new URL(url).port}`);
      await writeFile(configOf(path), kept);
    };
    await use({
      path,
      brig,
      work,
      attach,
      spend,
      keepSpending,
      openBoard,
      signIn: async (page) => {
        const link = await openBoard();
        await page.goto(link);
        await page.waitForURL(new URL("/in-progress", link).href);
        await expect(page.locator("#status")).toBeVisible();
      },
      keepBoardOn,
      startCoordinator: () => start("brig", "coordinator", "run"),
      startCoordinatorWithSetClock: () => start("coordinator-with-set-clock"),
      startCoordinatorWithHeldUsage: () => start("coordinator-with-held-usage"),
    });
    for (const stop of spending) await stop().catch(() => undefined);
    for (const coordinator of started) await coordinator.kill();
    await rm(path, { recursive: true });
  },

  violations: [
    async ({ context, home }, use) => {
      const violations: string[] = [];
      await context.exposeFunction("reportViolation", (violation: string) => {
        violations.push(violation);
      });
      await context.addInitScript(() => {
        document.addEventListener("securitypolicyviolation", (event) => {
          void window.reportViolation(`${event.effectiveDirective} ${event.blockedURI}`);
        });
      });
      await use(violations);
      for (const page of context.pages()) {
        await page.evaluate(() => new Promise((resolve) => setTimeout(resolve)));
      }
      expect(violations, `content security policy violations in ${home.path}`).toEqual([]);
    },
    { auto: true },
  ],
});

export async function expectSeen(link: Locator): Promise<void> {
  const isSeen = await link.evaluate((link) => {
    const { x, y, width, height } = link.getBoundingClientRect();
    const at = document.elementFromPoint(x + width / 2, y + height / 2);
    return at !== null && link.contains(at);
  });
  expect(isSeen, "nothing covers it").toBe(true);
}

export async function openLive(page: Page, url: string): Promise<void> {
  await page.goto("about:blank");
  const firstFrame = page
    .waitForEvent("websocket")
    .then((socket) => socket.waitForEvent("framereceived"));
  await page.goto(url);
  await firstFrame;
}

export { expect };
