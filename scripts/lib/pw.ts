import * as fs from 'node:fs';
import type * as Playwright from 'playwright';
import { loadPlaywright } from '../libs-modules.ts';

export const { chromium } = loadPlaywright();

export function launchBrowser(
  opts: { args?: string[]; sandbox?: boolean } = {},
): Promise<Playwright.Browser> {
  const args = opts.args ?? (opts.sandbox === false ? ['--no-sandbox'] : undefined);
  return chromium.launch({
    headless: true,
    ...(process.env.CHROMIUM_PATH ? { executablePath: process.env.CHROMIUM_PATH } : {}),
    ...(args ? { args } : {}),
  });
}

export interface OpenPageOptions extends Playwright.BrowserContextOptions {
  base?: string;
  adminSession?: string;
  blockFonts?: boolean;
  defaultTimeout?: number;
  initScript?: () => void;
}

export async function openPage(
  browser: Playwright.Browser,
  opts: OpenPageOptions = {},
): Promise<{ context: Playwright.BrowserContext; page: Playwright.Page }> {
  const {
    base,
    adminSession,
    blockFonts = true,
    defaultTimeout,
    initScript,
    ...contextOptions
  } = opts;
  const context = await browser.newContext({
    viewport: { width: 1440, height: 1000 },
    ...contextOptions,
  });
  if (adminSession && base) {
    await context.addCookies([{ name: 'session', value: adminSession, url: base }]);
  }
  if (initScript) await context.addInitScript(initScript);
  const page = await context.newPage();
  if (defaultTimeout !== undefined) page.setDefaultTimeout(defaultTimeout);
  if (blockFonts) {
    await page.route('https://fonts.googleapis.com/**', (r) =>
      r.fulfill({ status: 200, contentType: 'text/css', body: '' }),
    );
  }
  return { context, page };
}

export async function withPage<T>(
  browser: Playwright.Browser,
  opts: OpenPageOptions,
  fn: (ctx: { context: Playwright.BrowserContext; page: Playwright.Page }) => Promise<T>,
): Promise<T> {
  const pair = await openPage(browser, opts);
  try {
    return await fn(pair);
  } finally {
    await pair.context.close();
  }
}

export interface PageWatch {
  errors: string[];
  consoleErrors: string[];
  failedRequests: { url: string; error: string | undefined }[];
  httpErrors: { url: string; status: number; body: string }[];
  requests: string[];
  wasm: string[];
  tiptap: string[];
  codemirror: string[];
}

export function watchPage(
  page: Playwright.Page,
  opts: { base?: string; captureHttpBody?: boolean } = {},
): PageWatch {
  const log: PageWatch = {
    errors: [],
    consoleErrors: [],
    failedRequests: [],
    httpErrors: [],
    requests: [],
    wasm: [],
    tiptap: [],
    codemirror: [],
  };
  page.on('pageerror', (e) => log.errors.push(e.message));
  page.on('console', (m) => {
    if (m.type() === 'error') log.consoleErrors.push(m.text());
  });
  page.on('request', (r) => {
    const url = r.url();
    if (opts.base && url.startsWith(opts.base)) log.requests.push(url.slice(opts.base.length));
    const p = new URL(url).pathname;
    if (p.endsWith('.wasm')) log.wasm.push(p);
    if (p.startsWith('/tiptap/')) log.tiptap.push(p);
    if (p.startsWith('/codemirror/')) log.codemirror.push(p);
  });
  page.on('response', async (r) => {
    if (r.status() >= 400) {
      log.httpErrors.push({
        url: r.url(),
        status: r.status(),
        body: opts.captureHttpBody ? (await r.text().catch(() => '')).slice(0, 600) : '',
      });
    }
  });
  page.on('requestfailed', (r) =>
    log.failedRequests.push({ url: r.url(), error: r.failure()?.errorText }),
  );
  return log;
}

export async function waitHydrated(
  page: Playwright.Page,
  opts: { networkIdle?: boolean; timeout?: number } = {},
): Promise<void> {
  await page
    .locator('html[data-hydrated="true"]')
    .waitFor({ state: 'attached', timeout: opts.timeout ?? 30000 });
  if (opts.networkIdle) await page.waitForLoadState('networkidle');
}

/** 等待页面的交互就绪，兼容迁移期间的两种文档入口。 */
export async function waitPageReady(page: Playwright.Page, timeout = 30_000): Promise<void> {
  await page
    .locator('html[data-page-ready="true"], html[data-hydrated="true"]')
    .waitFor({ state: 'attached', timeout });
}

export async function waitSettled(page: Playwright.Page): Promise<void> {
  // 先等一帧让新文档完成 pagereveal 并挂上转场属性，避免 CDP 合成输入或连续导航在首帧前打断入站转场。
  await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
  await page.waitForFunction(() => {
    const html = document.documentElement;
    return (
      !html.classList.contains('is-route-transitioning') &&
      !html.hasAttribute('data-vt-document-section') &&
      !html.hasAttribute('data-vt-document-post')
    );
  });
}

/** 在实际文档内触发导航，旧发布基线仍使用其既有的历史控制器。 */
export async function navigateTo(page: Playwright.Page, route: string): Promise<void> {
  await page.evaluate((target) => {
    const legacy = (
      window as unknown as {
        __routeTransitions?: { push(path: string): void };
      }
    ).__routeTransitions;
    if (legacy) legacy.push(target);
    else location.assign(target);
  }, route);
}

export function apiName(url: string): string {
  return new URL(url).pathname
    .split('/')
    .pop()!
    .replace(/[^a-z]/gi, '')
    .toLowerCase();
}

export interface FaultInjector {
  requests: string[];
  failOnce: (prefix: string, status?: number, body?: string) => void;
  failWhile: (prefix: string, predicate: () => boolean, status?: number, body?: string) => void;
  count: (prefix: string) => number;
  resetCounts: () => void;
}

export async function attachApiSpy(page: Playwright.Page): Promise<FaultInjector> {
  const requests: string[] = [];
  const counts = new Map<string, number>();
  const rules: {
    prefix: string;
    once: boolean;
    predicate?: () => boolean;
    status: number;
    body: string;
  }[] = [];

  await page.route('**/api/**', async (route) => {
    const name = apiName(route.request().url());
    requests.push(name);
    counts.set(name, (counts.get(name) ?? 0) + 1);
    const idx = rules.findIndex(
      (r) => name.startsWith(r.prefix) && (!r.predicate || r.predicate()),
    );
    if (idx !== -1) {
      const rule = rules[idx];
      if (rule.once) rules.splice(idx, 1);
      await route.fulfill({ status: rule.status, body: rule.body });
      return;
    }
    await route.continue();
  });

  return {
    requests,
    failOnce(prefix, status = 503, body = `Regression ${prefix} failure`) {
      rules.push({ prefix, once: true, status, body });
    },
    failWhile(prefix, predicate, status = 503, body = `Regression ${prefix} failure`) {
      rules.push({ prefix, once: false, predicate, status, body });
    },
    count(prefix) {
      let total = 0;
      for (const [name, n] of counts) if (name.startsWith(prefix)) total += n;
      return total;
    },
    resetCounts() {
      counts.clear();
    },
  };
}

export function createReporter(reportPath?: string) {
  const report = { passed: [] as string[], errors: [] as string[], requests: [] as string[] };
  return {
    report,
    pass(name: string) {
      report.passed.push(name);
      console.log('PASS', name);
    },
    write(extra?: Record<string, unknown>) {
      if (!reportPath) return;
      fs.writeFileSync(
        reportPath,
        JSON.stringify(extra ? { ...report, ...extra } : report, null, 2),
      );
    },
  };
}

export function runCli(main: () => Promise<void>, onFinally?: () => Promise<void> | void): void {
  main()
    .catch((error) => {
      console.error(error);
      process.exitCode = 1;
    })
    .finally(async () => {
      if (onFinally) await onFinally();
    });
}
