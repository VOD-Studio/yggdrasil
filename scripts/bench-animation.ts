#!/usr/bin/env bun
/**
 * Yggdrasil 动画流畅度、响应速度与渲染性能基准测试。
 *
 * 启动隔离 PostgreSQL + Yggdrasil 服务端 + 启用真实 GPU 加速的 headless Chromium，
 * 通过 CDP Tracing、Performance.getMetrics、rAF 帧间隔、Long Animation Frames、
 * Event Timing 与 /proc 进程级 CPU/GPU/RSS 采集，评估 60Hz（16.67ms）与 120Hz（8.33ms）
 * 帧预算下的渲染表现。
 *
 * 用法：
 *   CHROMIUM_PATH=/usr/bin/chromium bun scripts/bench-animation.ts [选项]
 *
 * 选项：
 *   --out=<path>           将完整 JSON 基准结果写入文件
 *   --compare=<path>       与基线 JSON 文件做对比输出
 *   --profile=1x|4x|both   CPU 档位：1x 桌面全速 / 4x 移动端降速 / both（默认 both）
 *   --only=a,b             仅运行指定场景（逗号分隔）
 *   --rounds=N             每个场景重复轮数取中位数（默认 3）
 *   --release-dir=<dir>    使用正式发布包目录（默认用 target/release/yggdrasil + public/）
 *   --ab=<baseline-dir>    同机交替运行基线发布包与当前构建（抵消宿主背景负载抖动）
 *   --ab-out=<path>        在 --ab 模式下同时写出基线报告 JSON
 */

import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import type { Browser, BrowserContext, CDPSession, Page } from 'playwright';
import { chromium } from './lib/pw.ts';
import { EnvGuard, freePort, ROOT, startAppServer, startPostgres } from './lib/test-env.ts';

// ── CLI 参数解析 ────────────────────────────────────────────────
function parseArgs() {
  const args = new Map<string, string>();
  for (const raw of process.argv.slice(2)) {
    const idx = raw.indexOf('=');
    if (idx > 0 && raw.startsWith('--')) args.set(raw.slice(2, idx), raw.slice(idx + 1));
  }
  const profile = (args.get('profile') ?? 'both') as '1x' | '4x' | 'both';
  const rounds = Math.max(1, Number(args.get('rounds') ?? 3));
  const only = (args.get('only') ?? '')
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
  return {
    out: args.get('out') ?? '',
    compare: args.get('compare') ?? '',
    profile,
    rounds,
    only,
    releaseDir: args.get('release-dir') ?? '',
    abDir: args.get('ab') ?? '',
    abOut: args.get('ab-out') ?? '',
  };
}

// ── 数据结构 ────────────────────────────────────────────────────
interface TraceEvent {
  name: string;
  cat?: string;
  ph?: string;
  ts?: number;
  dur?: number;
  pid?: number;
  tid?: number;
  args?: Record<string, unknown>;
}

interface ScenarioMetrics {
  scenario: string;
  profile: '1x' | '4x';
  durationMs: number;
  frames: number;
  fps: number;
  rafP50Ms: number;
  rafP95Ms: number;
  rafP99Ms: number;
  rafMaxMs: number;
  dropped60Pct: number;
  jank60Pct: number;
  workFrames: number;
  workP50Ms: number;
  workP95Ms: number;
  workP99Ms: number;
  workMaxMs: number;
  over120HzPct: number;
  over60HzPct: number;
  loafCount: number;
  loafMaxMs: number;
  recalcStyleCount: number;
  recalcStyleMs: number;
  layoutCount: number;
  layoutMs: number;
  forcedReflowCount: number;
  paintCount: number;
  paintMs: number;
  commitCount: number;
  beginMainFrameCount: number;
  scriptMs: number;
  taskMs: number;
  interactionP50Ms: number;
  interactionP95Ms: number;
  interactionMaxMs: number;
  rendererCpuPct: number;
  gpuCpuPct: number;
  jsHeapMb: number;
  rssMb: number;
  domNodes: number;
}

interface BenchReport {
  timestamp: string;
  gitHash: string;
  gpuRenderer: string;
  chromeVersion: string;
  rounds: number;
  results: ScenarioMetrics[];
}

// ── 统计工具 ────────────────────────────────────────────────────
function percentile(values: number[], p: number): number {
  if (!values.length) return 0;
  const sorted = [...values].sort((a, b) => a - b);
  const idx = Math.min(sorted.length - 1, Math.max(0, Math.ceil((p / 100) * sorted.length) - 1));
  return sorted[idx];
}

function median(values: number[]): number {
  if (!values.length) return 0;
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 1 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

const r2 = (n: number) => Math.round(n * 100) / 100;

// ── Linux /proc 进程树 CPU & RSS 采样 ───────────────────────────
interface ProcSample {
  rendererTicks: number;
  gpuTicks: number;
  rssKb: number;
}

function getDescendantPids(rootPid: number): number[] {
  const children = new Map<number, number[]>();
  for (const entry of fs.readdirSync('/proc')) {
    if (!/^\d+$/.test(entry)) continue;
    const pid = Number(entry);
    try {
      const stat = fs.readFileSync(`/proc/${pid}/stat`, 'utf8');
      const close = stat.lastIndexOf(')');
      if (close < 0) continue;
      const fields = stat.slice(close + 2).split(' ');
      const ppid = Number(fields[1]);
      let list = children.get(ppid);
      if (!list) {
        list = [];
        children.set(ppid, list);
      }
      list.push(pid);
    } catch {
      // 进程在遍历期间退出。
    }
  }
  const out: number[] = [];
  const queue = [rootPid];
  while (queue.length) {
    const cur = queue.pop()!;
    for (const child of children.get(cur) ?? []) {
      out.push(child);
      queue.push(child);
    }
  }
  return out;
}

function sampleChromiumProcs(): ProcSample {
  let rendererTicks = 0;
  let gpuTicks = 0;
  let rssKb = 0;
  for (const pid of getDescendantPids(process.pid)) {
    try {
      const cmdline = fs.readFileSync(`/proc/${pid}/cmdline`, 'utf8');
      if (!cmdline.includes('chromium') && !cmdline.includes('chrome')) continue;
      const isGpu = cmdline.includes('--type=gpu-process');
      const isRenderer = cmdline.includes('--type=renderer');
      if (!isGpu && !isRenderer) continue;
      const stat = fs.readFileSync(`/proc/${pid}/stat`, 'utf8');
      const close = stat.lastIndexOf(')');
      if (close < 0) continue;
      const fields = stat.slice(close + 2).split(' ');
      const ticks = Number(fields[11]) + Number(fields[12]); // utime + stime
      if (isRenderer) rendererTicks += ticks;
      if (isGpu) gpuTicks += ticks;
      const status = fs.readFileSync(`/proc/${pid}/status`, 'utf8');
      const m = /^VmRSS:\s+(\d+)\s+kB/m.exec(status);
      if (m) rssKb += Number(m[1]);
    } catch {
      // 忽略瞬时退出进程。
    }
  }
  return { rendererTicks, gpuTicks, rssKb };
}

// Linux USER_HZ 通常为 100 ticks/sec。
const CLK_TCK = 100;

// ── CDP Trace 解析 ──────────────────────────────────────────────
function analyzeTrace(events: TraceEvent[]) {
  const mainFrameWorkUs: number[] = [];
  let forcedReflowCount = 0;
  let paintCount = 0;
  let paintUs = 0;
  let commitCount = 0;
  let beginMainFrameCount = 0;

  // 合并同一 BeginMainFrame 周期内的主线程渲染耗时（含 Script/Style/Layout/Paint/Commit）
  // 以及单独统计 Paint / Forced Layout。
  for (const e of events) {
    if (e.ph !== 'X' || typeof e.dur !== 'number') continue;
    if (e.name === 'ProxyMain::BeginMainFrame') {
      beginMainFrameCount++;
      mainFrameWorkUs.push(e.dur);
    } else if (e.name === 'Paint') {
      paintCount++;
      paintUs += e.dur;
    } else if (e.name === 'Commit') {
      commitCount++;
    } else if (e.name === 'Layout') {
      const data = e.args?.beginData as Record<string, unknown> | undefined;
      if (data && Array.isArray(data.stackTrace) && data.stackTrace.length > 0) {
        forcedReflowCount++;
      }
    }
  }

  // 若某个场景以合成器线程为主（几乎无 BeginMainFrame），同时查看 DrawAndSwap 耗时。
  const gpuDrawUs: number[] = [];
  for (const e of events) {
    if (e.ph === 'X' && e.name === 'Graphics.Pipeline.DrawAndSwap' && typeof e.dur === 'number') {
      gpuDrawUs.push(e.dur);
    }
  }

  const workMs = (mainFrameWorkUs.length ? mainFrameWorkUs : gpuDrawUs).map((u) => u / 1000);
  const over120 = workMs.filter((ms) => ms > 8.333).length;
  const over60 = workMs.filter((ms) => ms > 16.667).length;

  return {
    workFrames: workMs.length,
    workP50Ms: r2(percentile(workMs, 50)),
    workP95Ms: r2(percentile(workMs, 95)),
    workP99Ms: r2(percentile(workMs, 99)),
    workMaxMs: r2(workMs.length ? Math.max(...workMs) : 0),
    over120HzPct: workMs.length ? r2((over120 / workMs.length) * 100) : 0,
    over60HzPct: workMs.length ? r2((over60 / workMs.length) * 100) : 0,
    forcedReflowCount,
    paintCount,
    paintMs: r2(paintUs / 1000),
    commitCount,
    beginMainFrameCount,
  };
}

// ── 页面内帧率 / LoAF / 交互延迟探针 ────────────────────────────
async function installFrameProbe(page: Page) {
  await page.evaluate(() => {
    const w = window as unknown as Record<string, unknown>;
    const state = {
      running: true,
      rafDeltas: [] as number[],
      lastRaf: 0,
      loafs: [] as number[],
      interactions: [] as number[],
      rafId: 0,
      loafObs: null as PerformanceObserver | null,
      eventObs: null as PerformanceObserver | null,
    };
    const tick = (now: number) => {
      if (!state.running) return;
      if (state.lastRaf > 0) state.rafDeltas.push(now - state.lastRaf);
      state.lastRaf = now;
      state.rafId = requestAnimationFrame(tick);
    };
    state.rafId = requestAnimationFrame(tick);

    if (PerformanceObserver.supportedEntryTypes?.includes('long-animation-frame')) {
      state.loafObs = new PerformanceObserver((list) => {
        for (const entry of list.getEntries()) state.loafs.push(entry.duration);
      });
      state.loafObs.observe({ type: 'long-animation-frame', buffered: false });
    }
    if (PerformanceObserver.supportedEntryTypes?.includes('event')) {
      state.eventObs = new PerformanceObserver((list) => {
        for (const entry of list.getEntries()) {
          if (entry.duration > 0) state.interactions.push(entry.duration);
        }
      });
      try {
        state.eventObs.observe({
          type: 'event',
          buffered: false,
          durationThreshold: 0,
        } as PerformanceObserverInit);
      } catch {
        // 某些浏览器忽略 durationThreshold 0。
      }
    }
    w.__benchProbe = state;
  });
}

async function collectFrameProbe(page: Page) {
  return page.evaluate(() => {
    const w = window as unknown as Record<string, unknown>;
    const state = w.__benchProbe as {
      running: boolean;
      rafDeltas: number[];
      loafs: number[];
      interactions: number[];
      rafId: number;
      loafObs: PerformanceObserver | null;
      eventObs: PerformanceObserver | null;
    };
    state.running = false;
    cancelAnimationFrame(state.rafId);
    state.loafObs?.disconnect();
    state.eventObs?.disconnect();
    return {
      rafDeltas: state.rafDeltas,
      loafs: state.loafs,
      interactions: state.interactions,
    };
  });
}

async function getCdpMetricsMap(cdp: CDPSession): Promise<Map<string, number>> {
  const { metrics } = await cdp.send('Performance.getMetrics');
  return new Map(metrics.map((m) => [m.name, m.value]));
}

// ── 统一测量执行器 ──────────────────────────────────────────────
async function measureAction(
  page: Page,
  cdp: CDPSession,
  scenario: string,
  profile: '1x' | '4x',
  action: () => Promise<number[] | void>,
): Promise<ScenarioMetrics> {
  await cdp.send('Performance.enable');
  await cdp.send('Emulation.setCPUThrottlingRate', { rate: profile === '4x' ? 4 : 1 });

  // 等待一帧稳定
  await page.evaluate(() => new Promise<void>((r) => requestAnimationFrame(() => r())));

  const traceEvents: TraceEvent[] = [];
  const onData = (d: { value: unknown[] }) => {
    for (const item of d.value) traceEvents.push(item as TraceEvent);
  };
  cdp.on('Tracing.dataCollected', onData);
  const traceDone = new Promise<void>((r) => cdp.once('Tracing.tracingComplete', () => r()));

  await cdp.send('Tracing.start', {
    categories:
      'devtools.timeline,disabled-by-default-devtools.timeline,blink.animations,cc,gpu,viz',
    transferMode: 'ReportEvents',
  });

  const beforeMetrics = await getCdpMetricsMap(cdp);
  const beforeProc = sampleChromiumProcs();
  await installFrameProbe(page);
  const t0 = performance.now();

  const manualInteractions = (await action()) ?? [];

  const durationMs = performance.now() - t0;
  const probe = await collectFrameProbe(page);
  const afterProc = sampleChromiumProcs();
  const afterMetrics = await getCdpMetricsMap(cdp);

  await cdp.send('Tracing.end');
  await traceDone;
  cdp.off('Tracing.dataCollected', onData);

  const trace = analyzeTrace(traceEvents);
  const deltas = probe.rafDeltas;
  const totalSec = Math.max(0.001, durationMs / 1000);
  const dropped60 = deltas.filter((d) => d > 20).length;
  const jank60 = deltas.filter((d) => d > 33.34).length;

  const diff = (name: string) => (afterMetrics.get(name) ?? 0) - (beforeMetrics.get(name) ?? 0);
  const interactions = [...probe.interactions, ...manualInteractions].filter((v) => v >= 0);

  const rendererCpuSec = Math.max(0, (afterProc.rendererTicks - beforeProc.rendererTicks) / CLK_TCK);
  const gpuCpuSec = Math.max(0, (afterProc.gpuTicks - beforeProc.gpuTicks) / CLK_TCK);

  return {
    scenario,
    profile,
    durationMs: r2(durationMs),
    frames: deltas.length,
    fps: deltas.length ? r2(deltas.length / totalSec) : 0,
    rafP50Ms: r2(percentile(deltas, 50)),
    rafP95Ms: r2(percentile(deltas, 95)),
    rafP99Ms: r2(percentile(deltas, 99)),
    rafMaxMs: r2(deltas.length ? Math.max(...deltas) : 0),
    dropped60Pct: deltas.length ? r2((dropped60 / deltas.length) * 100) : 0,
    jank60Pct: deltas.length ? r2((jank60 / deltas.length) * 100) : 0,
    ...trace,
    loafCount: probe.loafs.length,
    loafMaxMs: r2(probe.loafs.length ? Math.max(...probe.loafs) : 0),
    recalcStyleCount: Math.max(0, Math.round(diff('RecalcStyleCount'))),
    recalcStyleMs: r2(Math.max(0, diff('RecalcStyleDuration') * 1000)),
    layoutCount: Math.max(0, Math.round(diff('LayoutCount'))),
    layoutMs: r2(Math.max(0, diff('LayoutDuration') * 1000)),
    scriptMs: r2(Math.max(0, diff('ScriptDuration') * 1000)),
    taskMs: r2(Math.max(0, diff('TaskDuration') * 1000)),
    interactionP50Ms: r2(percentile(interactions, 50)),
    interactionP95Ms: r2(percentile(interactions, 95)),
    interactionMaxMs: r2(interactions.length ? Math.max(...interactions) : 0),
    rendererCpuPct: r2((rendererCpuSec / totalSec) * 100),
    gpuCpuPct: r2((gpuCpuSec / totalSec) * 100),
    jsHeapMb: r2((afterMetrics.get('JSHeapUsedSize') ?? 0) / (1024 * 1024)),
    rssMb: r2(afterProc.rssKb / 1024),
    domNodes: Math.round(afterMetrics.get('Nodes') ?? 0),
  };
}

// ── 辅助：等待页面就绪与合成滚动 ────────────────────────────────
async function waitReady(page: Page) {
  await page.locator('html[data-page-ready="true"]').waitFor({ state: 'attached', timeout: 30_000 });
  await page.evaluate(
    () =>
      new Promise<void>((r) =>
        requestAnimationFrame(() => requestAnimationFrame(() => r())),
      ),
  );
}

/** 模拟 120Hz/60Hz 连续滚动（步进触发原生 scroll 事件与滚动时间线）。 */
async function smoothScrollContainer(
  page: Page,
  selector: string | null,
  steps: number,
  stepPx: number,
  intervalMs = 16,
) {
  await page.evaluate(
    async ({ selector, steps, stepPx, intervalMs }) => {
      const el = selector ? document.querySelector<HTMLElement>(selector) : null;
      for (let i = 0; i < steps; i++) {
        if (el) el.scrollTop += stepPx;
        else window.scrollBy(0, stepPx);
        await new Promise((r) => setTimeout(r, intervalMs));
      }
      for (let i = 0; i < Math.floor(steps / 2); i++) {
        if (el) el.scrollTop = Math.max(0, el.scrollTop - stepPx);
        else window.scrollBy(0, -stepPx);
        await new Promise((r) => setTimeout(r, intervalMs));
      }
    },
    { selector, steps, stepPx, intervalMs },
  );
}

// ── 数据库 Fixture 构造 ─────────────────────────────────────────
function buildLongArticleHtmlAndToc() {
  const headings: string[] = [];
  const sections: string[] = [];
  for (let i = 1; i <= 32; i++) {
    const id = `sec-${i}`;
    headings.push(`<li><a href="#${id}">第 ${i} 节 · 渲染管线与动画合成深度剖析</a></li>`);
    sections.push(`<h2 id="${id}">第 ${i} 节 · 渲染管线与动画合成深度剖析</h2>`);
    sections.push(
      `<p>在现代浏览器的多层合成渲染管线中，主线程负责 JavaScript 执行、样式计算（Recalculate Style）、布局（Layout）、分层（Layerize）与绘制（Paint），而合成器线程负责将图层纹理提交给 GPU 进行最终光栅化与显示刷新。</p>`,
    );
    sections.push(
      `<p>为了在 60Hz（16.67ms）与 120Hz（8.33ms）刷新率设备上保持稳定满帧，应当避免非合成属性动画、强制同步布局（Layout Thrashing）以及全树范围的自定义属性样式重算。</p>`,
    );
    if (i % 3 === 0) {
      sections.push(
        `<p><span class="blur-img" style="--ar: 1080 / 1077"><img class="blur-img-placeholder" src="/uploads/fixture.webp" alt="插图 ${i}"><img class="blur-img-full" data-src="/uploads/fixture.webp" alt="插图 ${i}"></span></p>`,
      );
    }
    if (i % 4 === 0) {
      sections.push(
        `<pre><code class="language-rust">fn frame_budget_ms(hz: f64) -&gt; f64 {\n    1000.0 / hz\n}\n// section ${i}\n</code></pre>`,
      );
    }
  }
  return {
    html: sections.join('\n'),
    toc: `<ul>${headings.join('')}</ul>`,
  };
}

function buildSeedSql(tokenHash: string): string {
  const { html, toc } = buildLongArticleHtmlAndToc();
  const esc = (s: string) => s.replace(/'/g, "''");
  const lines = [
    `INSERT INTO users(id,username,email,password_hash,role) VALUES(1,'bench','bench@test.invalid','unused','admin');`,
    `INSERT INTO sessions(user_id,token_hash,expires_at) VALUES(1,'${tokenHash}',NOW()+INTERVAL '2 hours');`,
    `INSERT INTO posts(id,author_id,title,slug,summary,content_md,content_html,toc_html,status,published_at,cover_image)
     VALUES(1,1,'深度解析现代 Web 动画与 120Hz 渲染管线','long-perf-article','全面分析浏览器主线程、布局、绘制与合成器线程的性能特征。','# 深度解析','${esc(html)}','${esc(toc)}','published',NOW(),'/uploads/fixture.webp');`,
  ];
  for (let i = 2; i <= 36; i++) {
    lines.push(
      `INSERT INTO posts(id,author_id,title,slug,summary,content_md,content_html,status,published_at)
       VALUES(${i},1,'性能基准样例文章 #${i}：渲染与交互优化实践','bench-post-${i}','第 ${i} 篇用于验证首页、归档、搜索面板与后台列表渲染流畅度的样例文章摘要。','正文 ${i}','<p>正文 ${i}</p>','published',NOW() - INTERVAL '${i * 3} days');`,
    );
  }
  lines.push(`SELECT setval('posts_id_seq', 36); SELECT setval('users_id_seq', 1);`);
  lines.push(`INSERT INTO tags(id,name) VALUES(1,'性能'),(2,'动画'),(3,'渲染'),(4,'Rust'),(5,'CSS');`);
  for (let i = 1; i <= 36; i++) {
    lines.push(`INSERT INTO post_tags(post_id,tag_id) VALUES(${i}, ${((i - 1) % 5) + 1});`);
  }
  lines.push(`SELECT setval('tags_id_seq', 5);`);
  return lines.join('\n');
}

// ── 11 个基准场景定义 ───────────────────────────────────────────
interface ScenarioDef {
  name: string;
  viewport: { width: number; height: number };
  mobile?: boolean;
  admin?: boolean;
  run: (ctx: {
    page: Page;
    cdp: CDPSession;
    base: string;
    profile: '1x' | '4x';
  }) => Promise<ScenarioMetrics>;
}

const SCENARIOS: ScenarioDef[] = [
  {
    name: 'home-idle-scroll',
    viewport: { width: 1440, height: 900 },
    async run({ page, cdp, base, profile }) {
      await page.goto(`${base}/`, { waitUntil: 'load' });
      await waitReady(page);
      return measureAction(page, cdp, 'home-idle-scroll', profile, async () => {
        // 静置 600ms 捕捉 .home-pulse 等无限动画开销 + 滚动穿过页头 0-24px 渐变区并回滚
        await Bun.sleep(600);
        await smoothScrollContainer(page, null, 45, 32, 16);
        await Bun.sleep(200);
      });
    },
  },
  {
    name: 'article-scroll-toc',
    viewport: { width: 1440, height: 900 },
    async run({ page, cdp, base, profile }) {
      await page.goto(`${base}/post/long-perf-article`, { waitUntil: 'load' });
      await waitReady(page);
      // 等待图片解码与增强脚本挂载
      await page.waitForSelector('.toc-sidebar a.active, .copy-code', { timeout: 10_000 }).catch(() => {});
      await Bun.sleep(300);
      return measureAction(page, cdp, 'article-scroll-toc', profile, async () => {
        await smoothScrollContainer(page, null, 70, 90, 16);
        await Bun.sleep(150);
      });
    },
  },
  {
    name: 'article-mobile-toc',
    viewport: { width: 390, height: 844 },
    mobile: true,
    async run({ page, cdp, base, profile }) {
      await page.goto(`${base}/post/long-perf-article`, { waitUntil: 'load' });
      await waitReady(page);
      await Bun.sleep(300);
      return measureAction(page, cdp, 'article-mobile-toc', profile, async () => {
        const latencies: number[] = [];
        await smoothScrollContainer(page, null, 55, 110, 16);
        // 打开并关闭移动端目录抽屉
        for (let i = 0; i < 3; i++) {
          const t0 = performance.now();
          await page.click('#post-toc-pill');
          await page.evaluate(() => new Promise<void>((r) => requestAnimationFrame(() => r())));
          latencies.push(performance.now() - t0);
          await Bun.sleep(320);
          await page.click('.toc-sidebar-close');
          await Bun.sleep(260);
        }
        return latencies;
      });
    },
  },
  {
    name: 'changelog-scroll',
    viewport: { width: 1440, height: 900 },
    async run({ page, cdp, base, profile }) {
      await page.goto(`${base}/changelog`, { waitUntil: 'load' });
      await waitReady(page);
      await Bun.sleep(200);
      return measureAction(page, cdp, 'changelog-scroll', profile, async () => {
        await smoothScrollContainer(page, null, 75, 110, 16);
        await Bun.sleep(150);
      });
    },
  },
  {
    name: 'segmented-and-theme',
    viewport: { width: 1440, height: 900 },
    async run({ page, cdp, base, profile }) {
      await page.goto(`${base}/about/components/segmented-control`, { waitUntil: 'load' });
      await waitReady(page);
      await Bun.sleep(200);
      return measureAction(page, cdp, 'segmented-and-theme', profile, async () => {
        const latencies: number[] = [];
        const items = page.locator('.showcase-live-preview .segmented-item');
        const count = await items.count();
        for (let round = 0; round < 3; round++) {
          for (let i = 0; i < count; i++) {
            const t0 = performance.now();
            await items.nth(i).click();
            await page.evaluate(() => new Promise<void>((r) => requestAnimationFrame(() => r())));
            latencies.push(performance.now() - t0);
            await Bun.sleep(160);
          }
        }
        // 触发 2 次主题圆形扩散 View Transition
        for (const choice of ['dark', 'light']) {
          const btn = page.locator(`.site-header [data-theme-choice="${choice}"]`);
          const t0 = performance.now();
          await btn.click();
          await page.evaluate(() => new Promise<void>((r) => requestAnimationFrame(() => r())));
          latencies.push(performance.now() - t0);
          await Bun.sleep(580);
        }
        return latencies;
      });
    },
  },
  {
    name: 'lightbox-gestures',
    viewport: { width: 1440, height: 900 },
    async run({ page, cdp, base, profile }) {
      await page.goto(`${base}/post/long-perf-article`, { waitUntil: 'load' });
      await waitReady(page);
      // 滚到第一张正文图片并等其加载
      await page.locator('.post-content .blur-img').first().scrollIntoViewIfNeeded();
      await page.waitForSelector('.post-content .blur-img.is-loaded', { timeout: 10_000 }).catch(() => {});
      await Bun.sleep(300);
      return measureAction(page, cdp, 'lightbox-gestures', profile, async () => {
        const latencies: number[] = [];
        const t0 = performance.now();
        await page.locator('.post-content .blur-img').first().click();
        await page.waitForSelector('.lightbox-overlay', { timeout: 5000 });
        latencies.push(performance.now() - t0);
        await Bun.sleep(360); // 完整观察打开飞行动画

        // 高频滚轮缩放 + 高频指针拖拽平移 + 旋转 + 滚动关闭
        const box = await page.locator('.lightbox-img').boundingBox();
        if (box) {
          const cx = box.x + box.width / 2;
          const cy = box.y + box.height / 2;
          await page.mouse.move(cx, cy);
          // 连续缩放
          for (let i = 0; i < 6; i++) {
            await page.keyboard.down('Control');
            await page.mouse.wheel(0, -120);
            await page.keyboard.up('Control');
            await Bun.sleep(24);
          }
          // 高频拖拽平移（模拟 120Hz 指针事件流）
          await page.mouse.down();
          for (let i = 0; i < 36; i++) {
            const angle = (i / 36) * Math.PI * 2;
            await page.mouse.move(cx + Math.cos(angle) * 140, cy + Math.sin(angle) * 90);
            await Bun.sleep(8);
          }
          await page.mouse.up();
          await Bun.sleep(220);
          // 旋转 90°
          await page.keyboard.press('r');
          await Bun.sleep(240);
          // 滚动关闭（触发页面滚动 + 实时追随缩回原图）
          for (let i = 0; i < 16; i++) {
            await page.evaluate(() => window.scrollBy(0, 10));
            await Bun.sleep(16);
          }
          await Bun.sleep(360);
        }
        return latencies;
      });
    },
  },
  {
    name: 'palette-type-hover',
    viewport: { width: 1440, height: 900 },
    async run({ page, cdp, base, profile }) {
      await page.goto(`${base}/`, { waitUntil: 'load' });
      await waitReady(page);
      // 首次预热下载 palette 模块，基准测纯交互与渲染性能
      await page.click('[data-open-search]');
      await page.waitForSelector('.palette', { timeout: 5000 });
      await page.keyboard.press('Escape');
      await Bun.sleep(250);
      return measureAction(page, cdp, 'palette-type-hover', profile, async () => {
        const latencies: number[] = [];
        for (let r = 0; r < 2; r++) {
          const t0 = performance.now();
          await page.click('[data-open-search]');
          await page.waitForSelector('.palette', { timeout: 5000 });
          await page.evaluate(() => new Promise<void>((res) => requestAnimationFrame(() => res())));
          latencies.push(performance.now() - t0);
          await Bun.sleep(220);
          await page.fill('.palette-input', '性能');
          await Bun.sleep(320);
          // 高频鼠标扫过所有选项（模拟高回报率鼠标）
          const opts = page.locator('.palette-option');
          const n = await opts.count();
          for (let pass = 0; pass < 3; pass++) {
            for (let i = 0; i < n; i++) {
              const b = await opts.nth(i).boundingBox();
              if (!b) continue;
              for (let s = 0; s < 4; s++) {
                await page.mouse.move(b.x + 20 + s * 40, b.y + b.height / 2);
                await Bun.sleep(4);
              }
            }
          }
          await page.keyboard.press('Escape');
          await Bun.sleep(150);
          await page.keyboard.press('Escape');
          await page.locator('.palette').waitFor({ state: 'detached', timeout: 5000 });
          await Bun.sleep(100);
        }
        return latencies;
      });
    },
  },
  {
    name: 'mobile-sheet-drag',
    viewport: { width: 390, height: 844 },
    mobile: true,
    async run({ page, cdp, base, profile }) {
      await page.goto(`${base}/`, { waitUntil: 'load' });
      await waitReady(page);
      return measureAction(page, cdp, 'mobile-sheet-drag', profile, async () => {
        const latencies: number[] = [];
        for (let round = 0; round < 3; round++) {
          const t0 = performance.now();
          await page.click('button[popovertarget="mobile-nav-menu"]');
          await page.evaluate(() => new Promise<void>((r) => requestAnimationFrame(() => r())));
          latencies.push(performance.now() - t0);
          await Bun.sleep(360);
          const handle = await page.locator('.sheet-handle').boundingBox();
          if (handle) {
            const x = handle.x + handle.width / 2;
            const y = handle.y + handle.height / 2;
            await page.mouse.move(x, y);
            await page.mouse.down();
            // 120Hz 指针下拖 120px 关闭
            for (let i = 1; i <= 24; i++) {
              await page.mouse.move(x, y + i * 5);
              await Bun.sleep(8);
            }
            await page.mouse.up();
          }
          await Bun.sleep(280);
        }
        return latencies;
      });
    },
  },
  {
    name: 'admin-sidebar-resize-scroll',
    viewport: { width: 1440, height: 900 },
    admin: true,
    async run({ page, cdp, base, profile }) {
      await page.goto(`${base}/admin/posts`, { waitUntil: 'load' });
      await waitReady(page);
      await Bun.sleep(200);
      return measureAction(page, cdp, 'admin-sidebar-resize-scroll', profile, async () => {
        const latencies: number[] = [];
        // 拖拽侧栏宽度（高频 pointermove）
        const bar = await page.locator('#admin-resize').boundingBox();
        if (bar) {
          const startX = bar.x + bar.width / 2;
          const startY = bar.y + bar.height / 2;
          await page.mouse.move(startX, startY);
          await page.mouse.down();
          for (let i = 0; i < 36; i++) {
            const offset = Math.sin((i / 36) * Math.PI * 2) * 50;
            await page.mouse.move(startX + offset, startY);
            await Bun.sleep(8);
          }
          await page.mouse.up();
          await Bun.sleep(150);
        }
        // 切换折叠/展开侧栏弹簧过渡
        for (let i = 0; i < 2; i++) {
          const t0 = performance.now();
          await page.click('[data-admin-action="toggle-sidebar"]');
          await page.evaluate(() => new Promise<void>((r) => requestAnimationFrame(() => r())));
          latencies.push(performance.now() - t0);
          await Bun.sleep(400);
        }
        // 滚动后台列表触发 .admin-topbar 滚动渐变与表头吸顶
        await smoothScrollContainer(page, '.admin-scroll', 35, 36, 16);
        return latencies;
      });
    },
  },
  {
    name: 'admin-logs-burst',
    viewport: { width: 1440, height: 900 },
    admin: true,
    async run({ page, cdp, base, profile }) {
      // 拦截 SSE 并在页面上用可控的 EventSource 模拟高突发日志流（240 条 / 1.2s），保证 100% 可复现！
      await page.route('**/api/logs/stream*', async (route) => {
        const encoder = new TextEncoder();
        const chunks: string[] = [];
        const baseTime = Date.now();
        for (let i = 0; i < 240; i++) {
          const lvl = i % 20 === 0 ? 'ERROR' : i % 7 === 0 ? 'WARN' : 'INFO';
          const payload = JSON.stringify({
            ts: new Date(baseTime + i * 5).toISOString(),
            level: lvl,
            target: 'yggdrasil::web::router',
            message: `bench log entry #${i} handled request in ${(1 + (i % 12) * 0.4).toFixed(1)}ms`,
          });
          chunks.push(`event: log\ndata: ${payload}\n\n`);
        }
        await route.fulfill({
          status: 200,
          headers: {
            'Content-Type': 'text/event-stream',
            'Cache-Control': 'no-cache',
          },
          body: Buffer.from(encoder.encode(chunks.join(''))),
        });
      });
      await page.goto(`${base}/admin/logs`, { waitUntil: 'load' });
      await waitReady(page);
      await Bun.sleep(200);
      return measureAction(page, cdp, 'admin-logs-burst', profile, async () => {
        // 触发一轮筛选重载，让 SSE burst 流入同时测试 .logs-live-dot 呼吸动画与滚动
        await page.click('.logs-level-toggle[data-level="INFO"]');
        await Bun.sleep(200);
        await page.click('.logs-level-toggle[data-level="INFO"]');
        await Bun.sleep(900);
        await smoothScrollContainer(page, '.logs-scroll', 25, -40, 16);
        await Bun.sleep(200);
      });
    },
  },
  {
    name: 'showcase-masonry-filter',
    viewport: { width: 1440, height: 900 },
    async run({ page, cdp, base, profile }) {
      await page.goto(`${base}/about/components`, { waitUntil: 'load' });
      await waitReady(page);
      await Bun.sleep(250);
      return measureAction(page, cdp, 'showcase-masonry-filter', profile, async () => {
        const latencies: number[] = [];
        // 滚动浏览全图鉴（包含大量同时运行的骨架/组件预览）
        await smoothScrollContainer(page, null, 45, 90, 16);
        await page.evaluate(() => window.scrollTo(0, 0));
        await Bun.sleep(100);
        // 快速切换分类筛选与搜索（触发 Masonry 重排）
        const cats = page.locator('[data-showcase-group]');
        const n = Math.min(await cats.count(), 5);
        for (let i = 1; i < n; i++) {
          const t0 = performance.now();
          await cats.nth(i).click();
          await page.evaluate(() => new Promise<void>((r) => requestAnimationFrame(() => r())));
          latencies.push(performance.now() - t0);
          await Bun.sleep(160);
        }
        const t0 = performance.now();
        await cats.nth(0).click();
        await page.evaluate(() => new Promise<void>((r) => requestAnimationFrame(() => r())));
        latencies.push(performance.now() - t0);
        await Bun.sleep(250);
        return latencies;
      });
    },
  },
  {
    name: 'concurrent-multi-anim',
    viewport: { width: 1440, height: 900 },
    async run({ page, cdp, base, profile }) {
      await page.goto(`${base}/`, { waitUntil: 'load' });
      await waitReady(page);
      // 在真实首页 DOM 上注入真实站点组件类（16 个骨架扫光 + 呼吸点 + Toast 并发 + 滚动）
      await page.evaluate(() => {
        const host = document.createElement('div');
        host.id = 'bench-concurrent-stage';
        host.style.cssText =
          'display:grid;grid-template-columns:repeat(4,1fr);gap:12px;margin:24px 0;';
        for (let i = 0; i < 16; i++) {
          const sk = document.createElement('div');
          sk.className = 'skeleton';
          sk.style.height = '44px';
          host.append(sk);
        }
        document.querySelector('main')?.prepend(host);
      });
      await Bun.sleep(150);
      return measureAction(page, cdp, 'concurrent-multi-anim', profile, async () => {
        // 并发：16 个骨架扫光 + .home-pulse + 3 条连续弹入/退出的 Toast + 页面滚动 + 页头模糊渐变
        const toastTimer = setInterval(() => {
          void page
            .evaluate(() => {
              const region = document.querySelector('.toast-region');
              if (!region) return;
              const el = document.createElement('div');
              el.className = 'toast';
              el.textContent = '并发动画测试通知';
              region.append(el);
              while (region.children.length > 3) region.firstElementChild?.remove();
              setTimeout(() => {
                el.dataset.leaving = 'true';
                setTimeout(() => el.remove(), 180);
              }, 350);
            })
            .catch(() => {});
        }, 220);
        try {
          await smoothScrollContainer(page, null, 55, 28, 16);
          await Bun.sleep(300);
        } finally {
          clearInterval(toastTimer);
        }
      });
    },
  },
];

// ── 聚合多轮结果（取中位数） ────────────────────────────────────
function aggregateRounds(runs: ScenarioMetrics[]): ScenarioMetrics {
  const first = runs[0];
  const keys = Object.keys(first).filter(
    (k) => typeof (first as unknown as Record<string, unknown>)[k] === 'number',
  ) as (keyof ScenarioMetrics)[];
  const out = { ...first } as unknown as Record<string, unknown>;
  for (const key of keys) {
    out[key] = r2(median(runs.map((r) => Number(r[key]))));
  }
  return out as unknown as ScenarioMetrics;
}

// ── 表格输出与对比 ──────────────────────────────────────────────
function printTable(results: ScenarioMetrics[]) {
  const header = [
    'Scenario'.padEnd(28),
    'Prof',
    'FPS'.padStart(6),
    'rAFp95'.padStart(7),
    'Drop60'.padStart(7),
    'WorkP95'.padStart(8),
    '>8.3ms'.padStart(7),
    'Style#'.padStart(7),
    'Lay#'.padStart(6),
    'Reflow'.padStart(6),
    'Paint#'.padStart(7),
    'BMF#'.padStart(6),
    'TaskMs'.padStart(7),
    'IntP95'.padStart(7),
    'RenCPU'.padStart(7),
    'GpuCPU'.padStart(7),
    'HeapMB'.padStart(7),
  ].join(' ');
  console.log(header);
  console.log('-'.repeat(header.length));
  for (const r of results) {
    console.log(
      [
        r.scenario.padEnd(28),
        r.profile.padEnd(4),
        r.fps.toFixed(1).padStart(6),
        `${r.rafP95Ms.toFixed(1)}`.padStart(7),
        `${r.dropped60Pct.toFixed(1)}%`.padStart(7),
        `${r.workP95Ms.toFixed(2)}`.padStart(8),
        `${r.over120HzPct.toFixed(1)}%`.padStart(7),
        String(r.recalcStyleCount).padStart(7),
        String(r.layoutCount).padStart(6),
        String(r.forcedReflowCount).padStart(6),
        String(r.paintCount).padStart(7),
        String(r.beginMainFrameCount).padStart(6),
        `${r.taskMs.toFixed(1)}`.padStart(7),
        `${r.interactionP95Ms.toFixed(1)}`.padStart(7),
        `${r.rendererCpuPct.toFixed(0)}%`.padStart(7),
        `${r.gpuCpuPct.toFixed(0)}%`.padStart(7),
        `${r.jsHeapMb.toFixed(1)}`.padStart(7),
      ].join(' '),
    );
  }
}

function printComparison(base: BenchReport, current: BenchReport) {
  console.log('\n================ BEFORE vs AFTER COMPARISON ================');
  const baseMap = new Map(base.results.map((r) => [`${r.scenario}@${r.profile}`, r]));
  const fmtDelta = (before: number, after: number, lowerIsBetter = true) => {
    if (before === 0 && after === 0) return '0%';
    if (before === 0) return `+${after.toFixed(1)}`;
    const pct = ((after - before) / before) * 100;
    const sign = pct > 0 ? '+' : '';
    const tag = lowerIsBetter ? (pct < -5 ? '✓' : pct > 5 ? '!' : ' ') : pct > 5 ? '✓' : pct < -5 ? '!' : ' ';
    return `${tag}${sign}${pct.toFixed(1)}%`;
  };
  const header = [
    'Scenario@Prof'.padEnd(32),
    'WorkP95 (ms)'.padStart(22),
    '>8.3ms%'.padStart(16),
    'Style#'.padStart(16),
    'Lay#/Reflow'.padStart(18),
    'Paint#'.padStart(16),
    'TaskMs'.padStart(20),
    'RenCPU%'.padStart(16),
  ].join(' ');
  console.log(header);
  console.log('-'.repeat(header.length));
  for (const cur of current.results) {
    const key = `${cur.scenario}@${cur.profile}`;
    const b = baseMap.get(key);
    if (!b) continue;
    console.log(
      [
        key.padEnd(32),
        `${b.workP95Ms.toFixed(2)}->${cur.workP95Ms.toFixed(2)} (${fmtDelta(b.workP95Ms, cur.workP95Ms)})`.padStart(22),
        `${b.over120HzPct.toFixed(0)}->${cur.over120HzPct.toFixed(0)}%`.padStart(16),
        `${b.recalcStyleCount}->${cur.recalcStyleCount}`.padStart(16),
        `${b.layoutCount}/${b.forcedReflowCount}->${cur.layoutCount}/${cur.forcedReflowCount}`.padStart(18),
        `${b.paintCount}->${cur.paintCount}`.padStart(16),
        `${b.taskMs.toFixed(0)}->${cur.taskMs.toFixed(0)} (${fmtDelta(b.taskMs, cur.taskMs)})`.padStart(20),
        `${b.rendererCpuPct.toFixed(0)}->${cur.rendererCpuPct.toFixed(0)}%`.padStart(16),
      ].join(' '),
    );
  }
}

// ── 主流程 ──────────────────────────────────────────────────────
async function main() {
  const opts = parseArgs();
  const guard = new EnvGuard('ygg-bench-anim-');
  const artifacts = path.join(ROOT, 'target/bench-animation-logs');
  fs.mkdirSync(artifacts, { recursive: true });

  let browser: Browser | null = null;
  try {
    const pg = await startPostgres(guard, { prefix: 'ygg-anim-bench', hint: artifacts });
    await guard.run(['createdb', 'ygg_anim_bench'], { env: pg.pgEnv });

    let serverBin = path.join(ROOT, 'target/release/yggdrasil');
    let siteRoot = path.join(ROOT, 'public');
    if (opts.releaseDir) {
      serverBin = path.resolve(opts.releaseDir, 'server');
      siteRoot = path.resolve(opts.releaseDir, 'public');
    } else if (!fs.existsSync(serverBin)) {
      serverBin = path.join(ROOT, 'target/debug/yggdrasil');
    }
    if (!fs.existsSync(serverBin)) {
      throw new Error(`找不到服务端可执行文件：${serverBin}（先运行 make regression-build 或 make build）`);
    }

    const appPort = await freePort();
    const base = `http://127.0.0.1:${appPort}`;
    fs.mkdirSync(path.join(guard.runtime, 'uploads'));
    fs.copyFileSync(
      path.join(ROOT, 'public/images/samples/clay-circle.webp'),
      path.join(guard.runtime, 'uploads/fixture.webp'),
    );

    const env: NodeJS.ProcessEnv = {
      ...pg.pgEnv,
      DATABASE_URL: pg.dbUrl('ygg_anim_bench'),
      IP: '127.0.0.1',
      PORT: String(appPort),
      APP_BASE_URL: base,
      COOKIE_SECURE: 'false',
      SSR_CACHE_SECS: '0',
      YGG_SITE_ROOT: siteRoot,
      MCP_TOKEN_ENC_KEY: '42'.repeat(32),
      ADMIN_USERNAME: '',
      ADMIN_PASSWORD: '',
      ADMIN_EMAIL: '',
    };

    await startAppServer(guard, {
      bin: serverBin,
      cwd: guard.runtime,
      env,
      base,
      stdoutLog: path.join(artifacts, 'server.log'),
      stderrLog: path.join(artifacts, 'server-error.log'),
      hint: artifacts,
    });

    let abBase = '';
    if (opts.abDir) {
      const abBin = path.resolve(opts.abDir, 'server');
      const abRoot = path.resolve(opts.abDir, 'public');
      if (!fs.existsSync(abBin)) {
        throw new Error(`找不到基线服务端可执行文件：${abBin}`);
      }
      await guard.run(['createdb', 'ygg_anim_bench_ab'], { env: pg.pgEnv });
      const abPort = await freePort();
      abBase = `http://127.0.0.1:${abPort}`;
      await startAppServer(guard, {
        bin: abBin,
        cwd: guard.runtime,
        env: {
          ...env,
          DATABASE_URL: pg.dbUrl('ygg_anim_bench_ab'),
          PORT: String(abPort),
          APP_BASE_URL: abBase,
          YGG_SITE_ROOT: abRoot,
        },
        base: abBase,
        stdoutLog: path.join(artifacts, 'server-ab.log'),
        stderrLog: path.join(artifacts, 'server-ab-error.log'),
        hint: artifacts,
      });
    }

    const adminToken = 'bench-anim-admin';
    const tokenHash = createHash('sha256').update(adminToken).digest('hex');
    const seedFile = path.join(guard.runtime, 'seed.sql');
    fs.writeFileSync(seedFile, buildSeedSql(tokenHash));
    await guard.run(['psql', '-v', 'ON_ERROR_STOP=1', '-d', 'ygg_anim_bench', '-f', seedFile], {
      env: pg.pgEnv,
    });
    if (abBase) {
      await guard.run(['psql', '-v', 'ON_ERROR_STOP=1', '-d', 'ygg_anim_bench_ab', '-f', seedFile], {
        env: pg.pgEnv,
      });
    }

    const executablePath = process.env.CHROMIUM_PATH || '/usr/bin/chromium';
    browser = await chromium.launch({
      executablePath,
      headless: true,
      args: [
        '--headless=new',
        '--use-gl=angle',
        '--use-angle=vulkan',
        '--enable-features=Vulkan',
        '--enable-gpu-rasterization',
        '--ignore-gpu-blocklist',
      ],
    });

    // 探测 GPU / Chromium 版本
    const probeCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const probePage = await probeCtx.newPage();
    await probePage.setContent('<canvas id=c></canvas>');
    const envInfo = await probePage.evaluate(() => {
      const c = document.getElementById('c') as HTMLCanvasElement;
      const gl = c.getContext('webgl2') || c.getContext('webgl');
      const dbg = gl?.getExtension('WEBGL_debug_renderer_info');
      const gpuRenderer = String(
        (dbg ? gl?.getParameter(dbg.UNMASKED_RENDERER_WEBGL) : gl?.getParameter(gl.RENDERER)) ??
          'unknown',
      );
      const chromeVersion = navigator.userAgent.match(/Chrome\/[\d.]+/)?.[0] ?? 'unknown';
      return { gpuRenderer, chromeVersion };
    });
    await probeCtx.close();

    const gitHash = Bun.spawnSync(['git', 'rev-parse', '--short', 'HEAD'])
      .stdout.toString()
      .trim();
    console.log(
      `[bench-animation] git=${gitHash} ${envInfo.chromeVersion} GPU="${envInfo.gpuRenderer}" rounds=${opts.rounds} profile=${opts.profile}`,
    );

    const profiles: ('1x' | '4x')[] =
      opts.profile === 'both' ? ['1x', '4x'] : [opts.profile];
    const selected = opts.only.length
      ? SCENARIOS.filter((s) => opts.only.includes(s.name))
      : SCENARIOS;

    const runOnce = async (
      scenario: ScenarioDef,
      profile: '1x' | '4x',
      targetBase: string,
    ): Promise<ScenarioMetrics> => {
      const context: BrowserContext = await browser!.newContext({
        viewport: scenario.viewport,
        deviceScaleFactor: scenario.mobile ? 2 : 1,
        isMobile: Boolean(scenario.mobile),
        hasTouch: Boolean(scenario.mobile),
        locale: 'zh-CN',
        timezoneId: 'Asia/Shanghai',
      });
      if (scenario.admin) {
        await context.addCookies([{ name: 'session', value: adminToken, url: targetBase }]);
      }
      const page = await context.newPage();
      const cdp = await context.newCDPSession(page);
      try {
        return await scenario.run({ page, cdp, base: targetBase, profile });
      } finally {
        await context.close();
      }
    };

    const results: ScenarioMetrics[] = [];
    const abResults: ScenarioMetrics[] = [];
    for (const scenario of selected) {
      for (const profile of profiles) {
        const runs: ScenarioMetrics[] = [];
        const abRuns: ScenarioMetrics[] = [];
        for (let r = 0; r < opts.rounds; r++) {
          if (abBase) {
            if (r % 2 === 0) {
              abRuns.push(await runOnce(scenario, profile, abBase));
              runs.push(await runOnce(scenario, profile, base));
            } else {
              runs.push(await runOnce(scenario, profile, base));
              abRuns.push(await runOnce(scenario, profile, abBase));
            }
          } else {
            runs.push(await runOnce(scenario, profile, base));
          }
        }
        results.push(aggregateRounds(runs));
        if (abBase) abResults.push(aggregateRounds(abRuns));
      }
    }

    console.log('');
    printTable(results);

    const report: BenchReport = {
      timestamp: new Date().toISOString(),
      gitHash,
      gpuRenderer: envInfo.gpuRenderer,
      chromeVersion: envInfo.chromeVersion,
      rounds: opts.rounds,
      results,
    };

    if (opts.out) {
      fs.mkdirSync(path.dirname(path.resolve(opts.out)), { recursive: true });
      fs.writeFileSync(opts.out, JSON.stringify(report, null, 2));
      console.log(`\nSaved benchmark report to ${opts.out}`);
    }
    if (abBase) {
      const abReport: BenchReport = {
        ...report,
        results: abResults,
      };
      if (opts.abOut) {
        fs.mkdirSync(path.dirname(path.resolve(opts.abOut)), { recursive: true });
        fs.writeFileSync(opts.abOut, JSON.stringify(abReport, null, 2));
        console.log(`Saved A/B baseline report to ${opts.abOut}`);
      }
      printComparison(abReport, report);
    } else if (opts.compare && fs.existsSync(opts.compare)) {
      const baseReport = JSON.parse(fs.readFileSync(opts.compare, 'utf8')) as BenchReport;
      printComparison(baseReport, report);
    }
  } finally {
    await browser?.close().catch(() => {});
    await guard.cleanup();
  }
}

await main();
