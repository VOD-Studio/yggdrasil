#!/usr/bin/env bun
// bun scripts/bench-viewport-prefetch.ts <旧版 Core JS> <新版 Core JS>
import assert from 'node:assert/strict';
import { randomInt } from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import type { Browser } from 'playwright';
import type { RouteTransitions } from '../libs/yggdrasil-core/src/route-transitions';
import { adjustComparisons, comparePaired, summarize } from './bench-statistics';
import { launchBrowser } from './lib/pw.ts';
import { ROOT } from './lib/test-env.ts';

const [before, after] = process.argv.slice(2);
assert(before && after, '请传入前后两个 yggdrasil-core.js');
const bundles = [before, after].map((file) => path.resolve(file));
const cases = [100, 3_000].flatMap((anchors) =>
  [0, 20].map((added) => ({ anchors, added, batches: 120 })),
);
const ROUNDS = 8;

async function measure(browser: Browser, file: string, workload: (typeof cases)[number]) {
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  });
  try {
    const page = await context.newPage();
    await page.route('http://localhost/prefetch-benchmark', (route) =>
      route.fulfill({
        contentType: 'text/html',
        headers: {
          'cross-origin-opener-policy': 'same-origin',
          'cross-origin-embedder-policy': 'require-corp',
        },
        body: '<!doctype html><meta name="viewport" content="width=device-width"><main></main><aside></aside><output></output>',
      }),
    );
    await page.goto('http://localhost/prefetch-benchmark');
    await page.addScriptTag({ path: file });
    return await page.evaluate(async ({ anchors, added, batches }) => {
      const main = document.querySelector('main')!;
      const aside = document.querySelector('aside')!;
      const progress = document.querySelector('output')!;
      const markup = (start: number, length: number) =>
        Array.from({ length }, (_, i) => `<li><a href="/post/${start + i}">文章</a></li>`).join('');
      main.innerHTML = `<ul>${markup(0, anchors)}</ul>`;

      // 保留 Chromium 的 DOM 与 MutationObserver，单独计入回调和防抖后的扫描。
      // 由测试推进防抖定时器，可见性计算和网络预取不进入测量。
      let elapsed = 0;
      let scans = 0;
      let observed = 0;
      let timerId = 0;
      const timers = new Map<number, () => void>();
      const time = (run: () => void) => {
        const begin = performance.now();
        run();
        elapsed += performance.now() - begin;
      };
      const timerApi: Pick<Window, 'setTimeout' | 'clearTimeout'> = window;
      timerApi.setTimeout = (run, _delay, ...args) => {
        const id = ++timerId;
        if (typeof run === 'function') timers.set(id, () => run(...args));
        return id;
      };
      timerApi.clearTimeout = (id) => {
        if (id !== undefined) timers.delete(id);
      };
      window.MutationObserver = class extends MutationObserver {
        constructor(callback: MutationCallback) {
          super((records, observer) => time(() => callback(records, observer)));
        }
      };
      window.IntersectionObserver = class extends IntersectionObserver {
        override observe() {
          observed++;
        }
      };
      const drain = async () => {
        await Promise.resolve();
        for (const [id, run] of timers) {
          timers.delete(id);
          scans++;
          time(run);
        }
      };
      const routes = window.__routeTransitions as unknown as Pick<
        RouteTransitions,
        'connect' | 'disconnect'
      >;
      routes.connect(
        () => {},
        null,
        () => {},
      );
      try {
        await drain();
        if (observed !== anchors) throw new Error(`初始观察数量错误：${observed}/${anchors}`);
        elapsed = 0;
        scans = 0;
        for (let i = 0; i < batches; i++) {
          if (added > 0) {
            aside.innerHTML = `<ul>${markup(anchors + i * added, added)}</ul>`;
          } else {
            progress.textContent = `${i}%`;
          }
          await drain();
        }
        if (observed !== anchors + batches * added) throw new Error('动态链接没有全部注册');
        return { microsecondsPerBatch: (elapsed * 1000) / batches, scans };
      } finally {
        routes.disconnect();
      }
    }, workload);
  } finally {
    await context.close();
  }
}

type Run = Awaited<ReturnType<typeof measure>> & { round: number };
const browser = await launchBrowser();
try {
  const results = [];
  for (const workload of cases) {
    const runs: [Run[], Run[]] = [[], []];
    const orders = [];
    for (let round = 0; round < ROUNDS; round++) {
      const order = randomInt(2) === 0 ? ([0, 1] as const) : ([1, 0] as const);
      orders.push(order);
      for (const variant of order) {
        runs[variant].push({ round, ...(await measure(browser, bundles[variant], workload)) });
      }
    }
    const value = (sample: Run) => sample.microsecondsPerBatch;
    results.push({
      ...workload,
      runs,
      orders,
      summary: runs.map((samples) => summarize(samples.map(value))),
      comparison: comparePaired(runs[0], runs[1], value),
    });
  }
  adjustComparisons(results.map((result) => result.comparison));
  for (const { anchors, added, summary } of results) {
    console.log(
      `${anchors} 条既有链接，每批新增 ${added} 条：${summary[0].median} → ${summary[1].median} µs`,
    );
  }
  const stamp = new Date().toISOString().replace(/[:.]/g, '-');
  const artifacts = path.join(ROOT, 'target/bench', `${stamp}-viewport-prefetch`);
  fs.mkdirSync(artifacts, { recursive: true });
  const report = path.join(artifacts, 'results.json');
  fs.writeFileSync(
    report,
    `${JSON.stringify({ chromium: browser.version(), bundles, results }, null, 2)}\n`,
  );
  console.log(`原始结果：${report}`);
} finally {
  await browser.close();
}
