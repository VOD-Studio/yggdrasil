#!/usr/bin/env bun
import assert from 'node:assert/strict';
import * as path from 'node:path';
import {
  createReporter,
  launchBrowser,
  openPage,
  runCli,
  navigateTo,
  waitPageReady,
} from './lib/pw.ts';

type StreamListener =
  | EventListenerOrEventListenerObject
  | ((this: EventSource, event: MessageEvent<unknown>) => unknown)
  | null;
interface StreamRecord {
  closed: boolean;
  listeners: Set<StreamListener>;
  stdout: string;
  stderr: string;
}
type ScriptWindow = Window &
  typeof globalThis & {
    __runnerStreams: StreamRecord[];
    __runnerFailSSE: boolean;
    __runnerPollOutput: string;
    CodeMirrorEditor: { _instances: Map<HTMLElement, { setValue(source: string): void }> };
    XtermTerminal: {
      _instances: Map<HTMLElement, { writeAll(stdout: string, stderr: string): void }>;
    };
  };

const base = process.env.ADMIN_BASE!;
const artifacts = process.env.REGRESSION_ARTIFACT_DIR!;

async function main() {
  const browser = await launchBrowser();
  const { report, pass, write } = createReporter(path.join(artifacts, 'runner.json'));
  const { page } = await openPage(browser, {
    base,
    adminSession: process.env.ADMIN_SESSION!,
    defaultTimeout: 45000,
    initScript: () => {
      (window as ScriptWindow).__runnerStreams = [];
      const Original = (window as ScriptWindow).EventSource;
      (window as ScriptWindow).EventSource = class extends Original {
        record: StreamRecord;
        constructor(url: string | URL, ...args: [EventSourceInit?]) {
          if (
            (window as ScriptWindow).__runnerFailSSE &&
            String(url).includes('/api/exec/stream')
          ) {
            throw new Error('Regression SSE constructor failure');
          }
          super(url, ...args);
          this.record = { closed: false, listeners: new Set(), stdout: '', stderr: '' };
          (window as ScriptWindow).__runnerStreams.push(this.record);
          super.addEventListener('stdout', (e) => {
            this.record.stdout += (e as MessageEvent<string>).data;
          });
          super.addEventListener('stderr', (e) => {
            this.record.stderr += (e as MessageEvent<string>).data;
          });
        }
        override addEventListener(
          name: string,
          cb: StreamListener,
          ...args: [(boolean | AddEventListenerOptions)?]
        ) {
          this.record.listeners.add(cb);
          return super.addEventListener(name, cb as EventListener, ...args);
        }
        override removeEventListener(
          name: string,
          cb: StreamListener,
          ...args: [(boolean | AddEventListenerOptions)?]
        ) {
          this.record.listeners.delete(cb);
          return super.removeEventListener(name, cb as EventListener, ...args);
        }
        override close() {
          this.record.closed = true;
          return super.close();
        }
      };
      document.addEventListener(
        'DOMContentLoaded',
        () => {
          if (!document.querySelector('.admin-runner [data-runner-language]')) return;
          window.addEventListener('pagehide', () => {
            const view = window as ScriptWindow;
            sessionStorage.setItem(
              'runner-cleanup-on-navigation',
              JSON.stringify({
                streams: view.__runnerStreams.length,
                closed: view.__runnerStreams.every(
                  (item) => item.closed && item.listeners.size === 0,
                ),
                editors: view.CodeMirrorEditor?._instances.size ?? 0,
                terminals: view.XtermTerminal?._instances.size ?? 0,
              }),
            );
          });
        },
        { once: true },
      );
    },
  });
  page.on('pageerror', (e) => report.errors.push(e.message));

  const code = (source: string) =>
    page.evaluate(
      (s) =>
        (window as ScriptWindow).CodeMirrorEditor._instances.values().next().value!.setValue(s),
      source,
    );
  const closed = () =>
    page.waitForFunction(() =>
      (window as ScriptWindow).__runnerStreams.every((s) => s.closed && s.listeners.size === 0),
    );
  const run = page.getByRole('button', { name: /^(运行|再次运行)$/ });
  const status = page.locator('.runner-status');
  const runUntil = async (label: string) => {
    await run.click();
    await page.locator('.runner-status.is-live').waitFor();
    await status.filter({ hasText: new RegExp(`^${label}$`) }).waitFor();
  };

  try {
    await page.goto(`${base}/admin/runner`);
    await page.locator('.cm-editor').waitFor();
    const native = Boolean(await page.locator('.admin-runner [data-runner-language]').count());
    await code(
      'print("regression stdout")\nimport sys\nprint("regression stderr", file=sys.stderr)',
    );
    await runUntil('成功');
    await closed();
    assert(
      await page.evaluate(() =>
        (window as ScriptWindow).__runnerStreams.at(-1)!.stdout.includes('regression stdout'),
      ),
    );
    assert(
      await page.evaluate(() =>
        (window as ScriptWindow).__runnerStreams.at(-1)!.stderr.includes('regression stderr'),
      ),
    );
    pass('real Python container streams stdout/stderr and releases all SSE callbacks on success');

    await code('raise RuntimeError("regression nonzero")');
    await runUntil('运行错误');
    await closed();
    pass('nonzero exit displays failure and releases the stream');

    await code('import time\ntime.sleep(8)');
    await runUntil('超时');
    await closed();
    pass('real container timeout produces a terminal state and releases the stream');

    await page.evaluate(() => {
      const w = window as ScriptWindow;
      w.__runnerFailSSE = true;
      w.__runnerPollOutput = '';
      const terminal = w.XtermTerminal._instances.values().next().value!;
      const write = terminal.writeAll.bind(terminal);
      terminal.writeAll = (stdout, stderr) => {
        w.__runnerPollOutput = stdout + stderr;
        write(stdout, stderr);
      };
    });
    await code('print("poll fallback")');
    await runUntil('成功');
    assert(
      await page.evaluate(() =>
        (window as ScriptWindow).__runnerPollOutput.includes('poll fallback'),
      ),
    );
    await page.evaluate(() => {
      (window as ScriptWindow).__runnerFailSSE = false;
    });
    pass('SSE construction failure falls back to real result polling and writes terminal output');
    await page.screenshot({ path: path.join(artifacts, 'runner-success.png'), fullPage: true });

    await code('import time\nprint("before leaving", flush=True)\ntime.sleep(3)');
    await run.click();
    await page.waitForFunction(() =>
      (window as ScriptWindow).__runnerStreams.some((s) => !s.closed),
    );
    if (native) await page.locator('.admin-side-slot a[href="/admin/notes"]').click();
    else await navigateTo(page, '/admin/notes');
    await page.getByLabel('快速记录').waitFor();
    if (native) {
      const result = await page.evaluate(() =>
        JSON.parse(sessionStorage.getItem('runner-cleanup-on-navigation') || 'null'),
      );
      assert(result?.streams > 0);
      assert.equal(result.closed, true);
      assert.deepEqual([result.editors, result.terminals], [0, 0]);
    } else {
      await closed();
      assert.deepEqual(
        await page.evaluate(() => [
          (window as ScriptWindow).CodeMirrorEditor._instances.size,
          (window as ScriptWindow).XtermTerminal._instances.size,
        ]),
        [0, 0],
      );
    }
    await page.waitForTimeout(3500);
    pass('leaving mid-run closes SSE and destroys editor/terminal without late updates');

    if (native) {
      await page.locator('.admin-side-slot a[href="/admin/runner"]').click();
      await waitPageReady(page);
    } else await navigateTo(page, '/admin/runner');
    await page.locator('.cm-editor').waitFor();
    await code('print("after re-entry")');
    await runUntil('成功');
    await closed();
    assert.equal(
      await page.evaluate(() => (window as ScriptWindow).CodeMirrorEditor._instances.size),
      1,
    );
    assert.equal(
      await page.evaluate(() => (window as ScriptWindow).XtermTerminal._instances.size),
      1,
    );
    pass('re-entry creates one editor and terminal and can execute again');

    await page.setViewportSize({ width: 390, height: 844 });
    await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' });
    await page.screenshot({ path: path.join(artifacts, 'runner-mobile-dark.png'), fullPage: true });
    assert.deepEqual(report.errors, []);
  } finally {
    write();
    await browser.close();
  }
}

runCli(main);
