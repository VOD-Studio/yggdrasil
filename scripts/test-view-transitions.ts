#!/usr/bin/env bun
/**
 * Native Chromium regression checks against a running, populated development site.
 * 不写入站点内容；慢响应和后台场景使用浏览器隔离的临时响应。
 *
 * PLAYWRIGHT_MODULE=/path/to/playwright CHROMIUM_PATH=/usr/bin/chromium \
 *   bun scripts/test-view-transitions.ts
 *   bun scripts/test-view-transitions.ts share
 * Optional: VT_BASE, VT_SEARCH_QUERY, VT_TAG_PATH, VT_TOC_POST_PATH, VT_DEBUG=1.
 * Supply VT_ADMIN_USERNAME and VT_ADMIN_PASSWORD to include login/preview/logout.
 */
import assert from 'node:assert/strict';
import type { Browser, BrowserContext, Page } from 'playwright';
import {
  launchBrowser,
  navigateTo,
  openPage,
  runCli,
  waitPageReady,
  waitSettled,
  watchPage,
} from './lib/pw.ts';

const BASE = (process.env.VT_BASE || 'http://127.0.0.1:8080').replace(/\/$/, '');
const SEARCH_QUERY = process.env.VT_SEARCH_QUERY || 'Rust';
const TAG_PATH = process.env.VT_TAG_PATH || '/tags/Rust';
const TOC_POST_PATH = process.env.VT_TOC_POST_PATH;
const SHARE_META = [
  'name="description"',
  'property="og:description"',
  'property="og:type"',
  'property="og:url"',
  'property="og:image"',
];

export interface RouteTransitions {
  push(route: string): void;
  entryId(): string;
  navigationId(): number;
  currentRoute(): string;
  readState(key: string): string | null;
  entries: Map<string, { values: Map<string, string> }>;
}
interface TransitionName {
  name: string;
  role?: string;
  id?: string;
}
interface TransitionCall {
  started: number;
  from: string;
  oldNames: TransitionName[];
  kind: string;
  callbackAt?: number;
  updateDoneAt?: number;
  to?: string;
  newNames?: TransitionName[];
  readyAt?: number;
  readyError?: string;
  finishedAt?: number;
  finishError?: string;
}
interface TransitionFrame {
  pending: boolean;
  old: number | null;
  events: string | null;
  slot: { display: boolean; opacity: number } | null;
  skeletonInView: boolean;
  detail: boolean;
}
interface LaunchOptions {
  viewport?: { width: number; height: number };
  reducedMotion?: 'reduce' | 'no-preference';
}
interface InstrumentOptions {
  unsupported?: boolean;
}
export interface BrowserState {
  browser: Browser;
  context: BrowserContext;
  page: Page;
  errors: string[];
  consoleErrors: string[];
  failedRequests: { url: string; error: string | undefined }[];
  httpErrors: { url: string; status: number; body: string }[];
}
interface AdminPost {
  id: number;
  status: string;
  title: string;
}
interface NavigationHistoryState {
  __yggdrasilNavigation: string;
}
interface AdminPostsState {
  page: number;
  status: string;
  search_query: string;
  search_input: string;
}
declare global {
  var __routeTransitions: RouteTransitions;
  var __vtCalls: TransitionCall[];
  var __vtDocument: string;
  var __vtDocumentTitles: { from: string; to: string; both: boolean }[];
  var __vtDocumentSection: {
    from: string;
    to: string;
    rootCaptured: boolean;
    pillAnimating: boolean;
    labelsAbovePill: boolean;
    linksClickable: boolean;
  };
  var __vtFrames: TransitionFrame[];
}

const hasTitle = (names?: TransitionName[]) =>
  Boolean(names?.some((n) => n.name === 'vt-post-title'));
const navEntry = (page: Page) =>
  page.evaluate(() => (history.state as NavigationHistoryState | null)?.__yggdrasilNavigation);
const callCount = (page: Page) => page.evaluate(() => __vtCalls.length);
const docId = (page: Page) => page.evaluate(() => __vtDocument);
const firstPost = (page: Page) => page.locator('a[data-vt-post-link]').first();
const homeCrumb = (page: Page) => page.getByRole('link', { name: '文章', exact: true });

async function launch(options: LaunchOptions = {}): Promise<BrowserState> {
  const browser = await launchBrowser({ sandbox: false });
  const { context, page } = await openPage(browser, {
    viewport: options.viewport || { width: 1440, height: 1000 },
    reducedMotion: options.reducedMotion || 'no-preference',
    defaultTimeout: 15000,
  });
  const { errors, consoleErrors, failedRequests, httpErrors } = watchPage(page, {
    captureHttpBody: true,
  });
  return { browser, context, page, errors, consoleErrors, failedRequests, httpErrors };
}

async function snapshot(page: Page) {
  return page.evaluate(() => ({
    url: location.href,
    title: document.title,
    heading: document.querySelector('main h1')?.textContent,
    startViewTransition: typeof document.startViewTransition,
    core: typeof window.__routeTransitions,
    historyState: history.state,
    readyState: document.readyState,
    shells: Array.from(
      document.querySelectorAll<HTMLElement>('[data-vt-shell]'),
      (e) => e.dataset.vtShell,
    ),
    details: Array.from(
      document.querySelectorAll<HTMLElement>('[data-vt-detail]'),
      (e) => e.dataset.vtDetail,
    ),
    listReady: Boolean(document.querySelector('[data-vt-list="true"]')),
    listPending: Boolean(document.querySelector('[data-vt-list-pending="true"]')),
    posts: Array.from(document.querySelectorAll<HTMLAnchorElement>('a[data-vt-post-link]'))
      .slice(0, 12)
      .map((link) => {
        const id = link.dataset.vtPostLink;
        const cover = document.querySelector<HTMLImageElement>(
          `[data-vt-post-id="${id}"][data-vt-role="cover"] img.blur-img-full`,
        );
        return {
          id,
          href: link.getAttribute('href'),
          title: document
            .querySelector(`[data-vt-post-id="${id}"][data-vt-role="title"]`)
            ?.textContent?.trim(),
          cover: cover?.getAttribute('src'),
          coverReady: Boolean(cover?.complete && cover?.naturalWidth > 0),
        };
      }),
    tags: Array.from(document.querySelectorAll('a[href^="/tags/"]'))
      .slice(0, 12)
      .map((e) => e.getAttribute('href')),
    wasm: (performance.getEntriesByType('resource') as PerformanceResourceTiming[])
      .filter((r) => r.name.includes('.wasm'))
      .map((r) => ({ url: r.name, duration: r.duration, size: r.transferSize })),
  }));
}

async function instrument(page: Page, { unsupported = false }: InstrumentOptions = {}) {
  await page.addInitScript(
    ({ unsupported }) => {
      window.__vtCalls = [];
      window.__vtDocument = Math.random().toString(36);
      window.__vtDocumentTitles = [];
      window.addEventListener('pagereveal', (event) => {
        const activation = window.navigation?.activation;
        if (!activation?.from?.url || !activation.entry?.url) return;
        const from = new URL(activation.from.url).pathname;
        const to = new URL(activation.entry.url).pathname;
        void event.viewTransition?.ready.then(
          () => {
            const root = document.documentElement;
            if (root.hasAttribute('data-vt-document-section')) {
              const rootGroup = getComputedStyle(root, '::view-transition-group(root)');
              const rootOld = getComputedStyle(root, '::view-transition-old(root)');
              const pill = getComputedStyle(root, '::view-transition-group(vt-section-pill)');
              const labels = [...document.querySelectorAll('.site-nav .nav-label')];
              const links = [...document.querySelectorAll('.site-nav a')];
              window.__vtDocumentSection = {
                from,
                to,
                rootCaptured: parseFloat(rootGroup.width) > 0 && rootOld.display === 'none',
                pillAnimating: parseFloat(pill.width) > 0 && parseFloat(pill.animationDuration) > 0,
                labelsAbovePill:
                  labels.length === links.length &&
                  labels.every((label) => {
                    const name = getComputedStyle(label).viewTransitionName;
                    const group = getComputedStyle(root, `::view-transition-group(${name})`);
                    const text = getComputedStyle(root, `::view-transition-new(${name})`);
                    return (
                      parseFloat(text.width) > 0 &&
                      text.animationName === 'none' &&
                      Number(group.zIndex) > (Number(pill.zIndex) || 0)
                    );
                  }),
                linksClickable: links.every((link) => {
                  const { x, y, width, height } = link.getBoundingClientRect();
                  return (
                    document.elementFromPoint(x + width / 2, y + height / 2)?.closest('a') === link
                  );
                }),
              };
            }
            if (!root.hasAttribute('data-vt-document-post')) return;
            const both = ['old', 'new'].every(
              (side) =>
                parseFloat(
                  getComputedStyle(root, `::view-transition-${side}(vt-post-title)`).width,
                ) > 0,
            );
            window.__vtDocumentTitles.push({ from, to, both });
          },
          () => {},
        );
      });
      if (unsupported) {
        Object.defineProperty(document, 'startViewTransition', {
          configurable: true,
          value: undefined,
        });
        return;
      }
      const start = document.startViewTransition?.bind(document);
      if (!start) return;
      const names = () =>
        Array.from(document.querySelectorAll<HTMLElement>('[data-vt-role], [data-vt-shell]'))
          .filter((e) => e.style.viewTransitionName)
          .map((e) => ({
            name: e.style.viewTransitionName,
            role: e.dataset.vtRole,
            id: e.dataset.vtPostId,
          }));
      document.startViewTransition = (update) => {
        const call: TransitionCall = {
          started: performance.now(),
          from: location.pathname,
          oldNames: names(),
          kind: document.documentElement.className,
        };
        window.__vtCalls.push(call);
        const transition = start(async () => {
          call.callbackAt = performance.now();
          if (typeof update === 'function') await update();
          else await update?.update?.();
          call.updateDoneAt = performance.now();
          call.to = location.pathname;
          call.newNames = names();
        });
        transition.ready.then(
          () => {
            call.readyAt = performance.now();
          },
          (error) => {
            call.readyError = error.name;
          },
        );
        transition.finished.then(
          () => {
            call.finishedAt = performance.now();
          },
          (error) => {
            call.finishError = error.name;
          },
        );
        return transition;
      };
    },
    { unsupported },
  );
}

async function settle(page: Page) {
  await waitSettled(page);
  await page.waitForFunction(
    () => !document.documentElement.classList.contains('is-theme-transitioning'),
  );
}

async function ready(page: Page, route: string) {
  await page.waitForURL(`${BASE}${route}`);
  await page.waitForFunction(
    (r) => document.querySelector<HTMLElement>('[data-vt-route]')?.dataset.vtRoute === r,
    route,
  );
  await settle(page);
}

async function push(page: Page, route: string) {
  await waitPageReady(page);
  if (await page.locator('html[data-page-ready="true"]').count()) await page.goto(BASE + route);
  else await navigateTo(page, route);
  await ready(page, route);
}

async function waitPending(page: Page, expected: boolean) {
  await page.waitForFunction(
    (want) => document.documentElement.classList.contains('is-route-pending') === want,
    expected,
  );
}

async function fresh(state: BrowserState, options: InstrumentOptions = {}) {
  await instrument(state.page, options);
  await state.page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded', timeout: 90000 });
  await state.page.waitForFunction(
    () =>
      (document.documentElement.dataset.pageReady === 'true' ||
        window.__routeTransitions?.entryId()) &&
      document.querySelector('a[data-vt-post-link]'),
    null,
    { timeout: 90000 },
  );
  await settle(state.page);
}

async function withScenario(
  fn: (state: BrowserState) => Promise<void>,
  options: LaunchOptions &
    InstrumentOptions & {
      beforeFresh?: (state: BrowserState) => Promise<void>;
      onError?: (state: BrowserState, error: unknown) => Promise<void>;
      cleanup?: (state: BrowserState) => Promise<void>;
    } = {},
) {
  const state = await launch(options);
  try {
    if (options.beforeFresh) await options.beforeFresh(state);
    await fresh(state, options);
    await fn(state);
  } catch (error) {
    if (options.onError) await options.onError(state, error);
    throw error;
  } finally {
    try {
      if (options.cleanup) await options.cleanup(state);
    } finally {
      await state.browser.close();
    }
  }
}

async function delayRoute(
  page: Page,
  pattern: string | RegExp,
  ms: number,
  match?: (url: string) => boolean,
) {
  await page.route(pattern, async (route) => {
    if (match && !match(route.request().url())) return route.continue();
    await new Promise((r) => setTimeout(r, ms));
    await route.continue().catch(() => {});
  });
}

const delayWasm = (page: Page, ms: number) =>
  delayRoute(page, '**/pkg/**', ms, (url) => url.split('?')[0].endsWith('.wasm'));

async function assertLateChunkSkeleton(
  page: Page,
  opts: {
    route: string;
    slotSelector: string;
    skeletonSelector: string;
    slotMissingMsg: string;
    skeletonMsg: string;
    checkNearTop?: boolean;
    waitDone: () => Promise<void>;
    assertSlotRemoved?: boolean;
    passName: string;
  },
) {
  await navigateTo(page, opts.route);
  await waitPending(page, true);
  await page.waitForTimeout(200);
  const slot = await page.evaluate(
    ({ slotSelector, skeletonSelector }) => {
      const el = document.querySelector(slotSelector);
      const inView = (node: Element) => {
        if (node.getClientRects().length === 0) return false;
        const r = node.getBoundingClientRect();
        return r.width > 0 && r.height > 0 && r.bottom > 0 && r.top < innerHeight;
      };
      return {
        top: el?.getBoundingClientRect().top,
        innerHeight,
        display: el && getComputedStyle(el).display,
        skeletonInView: Array.from(document.querySelectorAll(skeletonSelector)).some(inView),
      };
    },
    { slotSelector: opts.slotSelector, skeletonSelector: opts.skeletonSelector },
  );
  assert(slot.display && slot.display !== 'none', opts.slotMissingMsg);
  if (opts.checkNearTop) {
    assert(
      slot.top !== undefined && slot.top >= 0 && slot.top <= slot.innerHeight / 2,
      `route skeleton slot must stay near the viewport top: ${slot.top}`,
    );
  }
  assert(slot.skeletonInView, opts.skeletonMsg);
  await opts.waitDone();
  await waitPending(page, false);
  if (opts.assertSlotRemoved) {
    assert.equal(
      await page.locator('main > .route-pending').count(),
      0,
      'admin route skeleton slot must be removed after commit',
    );
  }
  console.log(`PASS ${opts.passName}`);
}

function traceSummary(calls: TransitionCall[]) {
  return calls.map((c) => ({
    from: c.from,
    to: c.to,
    old: c.oldNames.map((n) => n.name),
    next: c.newNames?.map((n) => n.name),
    snapshotDelay: Math.round(c.callbackAt! - c.started),
    callbackWait: Math.round(c.updateDoneAt! - c.callbackAt!),
    wait: Math.round(c.updateDoneAt! - c.started),
    readyError: c.readyError,
  }));
}

async function titleRoundTrip(
  page: Page,
  selector = 'a[data-vt-post-link]',
  returnViaHome = false,
) {
  const link = page.locator(selector).first();
  const id = await link.getAttribute('data-vt-post-link');
  const href = await link.getAttribute('href');
  assert(href, 'post link must have a destination');
  const title = page.locator(`[data-vt-post-id="${id}"][data-vt-role="title"]`);
  await title.evaluate((e) => e.scrollIntoView({ block: 'center', behavior: 'instant' }));
  await page.waitForTimeout(200);
  await settle(page);
  const before = await page.evaluate(() => ({
    entry: (history.state as NavigationHistoryState).__yggdrasilNavigation,
    y: scrollY,
    url: location.href,
    count: __vtCalls.length,
    document: __vtDocument,
  }));
  const titleBox = await title.boundingBox();
  assert(titleBox, 'post title must have a layout box');
  await page.mouse.click(
    titleBox.x + Math.min(titleBox.width / 2, 50),
    titleBox.y + titleBox.height / 2,
  );
  await ready(page, href);
  await page.waitForSelector(`[data-vt-detail="${id}"]`);
  assert.equal(await docId(page), before.document, 'navigation must retain document');
  const forward = await page.evaluate((i) => __vtCalls[i], before.count);
  assert(hasTitle(forward?.oldNames), 'source title must be named');
  assert(hasTitle(forward?.newNames), 'destination title must be named');
  // 首次进入文章页时分包冷加载会超出 300ms 预算：协调器跳过空过渡，由 chunk 场景覆盖。
  const late =
    forward.readyError === 'AbortError' && forward.updateDoneAt! - forward.started >= 250;
  assert(late || !forward.readyError, `forward transition rejected: ${forward.readyError}`);

  if (returnViaHome) await homeCrumb(page).click();
  else await page.goBack();
  await ready(page, new URL(before.url).pathname);
  await page.waitForSelector(selector);
  const after = await page.evaluate(() => ({
    entry: (history.state as NavigationHistoryState).__yggdrasilNavigation,
    y: scrollY,
    call: __vtCalls.at(-1),
  }));
  assert(after.call, 'return navigation must start a transition');
  if (returnViaHome) {
    assert.notEqual(after.entry, before.entry, 'Home creates a new history entry');
    assert.equal(await docId(page), before.document, 'Home retains document');
    assert(hasTitle(after.call.oldNames), 'Home source title must be named');
  } else assert.equal(after.entry, before.entry, 'back restores original history entry');
  assert(
    Math.abs(after.y - before.y) < 5,
    `scroll restored: expected ${before.y}, actual ${after.y}`,
  );
  assert(hasTitle(after.call.newNames), 'reverse target title must be named');
  assert(!after.call.readyError, `reverse transition rejected: ${after.call.readyError}`);
  return { id, href, scroll: before.y };
}

async function documentTitleRoundTrip(page: Page, selector: string, returnViaHome = false) {
  if (!(await page.locator('html[data-page-ready="true"]').count()))
    return titleRoundTrip(page, selector, returnViaHome);

  const links = page.locator(selector);
  const link = links.nth(Math.min((await links.count()) - 1, 12));
  const href = await link.getAttribute('href');
  assert(href);
  await link.evaluate((element) =>
    element.scrollIntoView({ block: 'center', behavior: 'instant' }),
  );
  const origin = new URL(page.url());
  const from = origin.pathname;
  const before = await docId(page);
  await page.evaluate(() => {
    sessionStorage.removeItem('vt-index-test-scroll');
    window.addEventListener(
      'pageswap',
      () => {
        sessionStorage.setItem('vt-index-test-scroll', String(scrollY));
      },
      { once: true },
    );
  });
  const titleBox = await link.locator('[data-vt-role="title"]').boundingBox();
  assert(titleBox);
  await page.mouse.click(
    titleBox.x + Math.min(50, titleBox.width / 2),
    titleBox.y + titleBox.height / 2,
  );
  await ready(page, href);
  assert.notEqual(await docId(page), before, '文章由新文档接管');
  assert.deepEqual(await page.evaluate(() => __vtDocumentTitles.at(-1)), {
    from,
    to: href,
    both: true,
  });
  const entries = await page.evaluate(() => history.length);
  if (returnViaHome) {
    await waitPageReady(page);
    await homeCrumb(page).click();
  } else await page.goBack();
  await ready(page, from + origin.search);
  assert.deepEqual(await page.evaluate(() => __vtDocumentTitles.at(-1)), {
    from: href,
    to: from,
    both: true,
  });
  const after = await page.evaluate(() => ({
    saved: sessionStorage.getItem('vt-index-test-scroll'),
    scroll: scrollY,
  }));
  assert(after.saved !== null);
  const saved = Number(after.saved);
  if (from === '/archives' && (await links.count()) > 12) assert(saved > 0);
  if (returnViaHome) {
    assert.notEqual(await docId(page), before, '面包屑打开新的首页文档');
    assert.equal(await page.evaluate(() => history.length), entries + 1);
  }
  assert(Math.abs(after.scroll - saved) < 5, `恢复滚动位置 ${saved}，实测 ${after.scroll}`);
  return { href, scroll: saved };
}

async function runIndex(state: BrowserState) {
  const { page } = state;
  await push(page, TAG_PATH);
  await page.locator('.archive-entry').first().waitFor();
  assert.equal(await page.locator('.archive-tags .chip[aria-current="page"]').count(), 1);
  console.log(
    'PASS tag-detail-back',
    JSON.stringify(await documentTitleRoundTrip(page, '.archive-entry')),
  );

  await page.locator('.archive-back').click();
  await ready(page, '/archives');
  const toggle = page.locator('.archive-tags-toggle');
  const canExpand = (await toggle.count()) > 0;
  if (canExpand) {
    await toggle.click();
    assert.equal(await toggle.getAttribute('aria-expanded'), 'true');
  }
  console.log(
    'PASS archive-detail-back',
    JSON.stringify(await documentTitleRoundTrip(page, '.archive-entry')),
  );
  if (canExpand) assert.equal(await toggle.getAttribute('aria-expanded'), 'true');
  console.log('PASS archive-open-restored');
}

async function runPublic(state: BrowserState) {
  const { page } = state;
  console.log(
    'PASS home-detail-back',
    JSON.stringify(await documentTitleRoundTrip(page, 'a[data-vt-post-link]')),
  );
  console.log(
    'PASS home-detail-breadcrumb',
    JSON.stringify(await documentTitleRoundTrip(page, 'a[data-vt-post-link]', true)),
  );

  if (await page.locator('html[data-page-ready="true"]').count()) {
    for (const [from, to] of [
      ['/', '/notes'],
      ['/notes', '/archives'],
      ['/archives', '/'],
    ]) {
      await page.locator(`.site-nav a[href="${to}"]`).click();
      await ready(page, to);
      assert.deepEqual(await page.evaluate(() => __vtDocumentSection), {
        from,
        to,
        rootCaptured: true,
        pillAnimating: true,
        labelsAbovePill: true,
        linksClickable: true,
      });
      assert.equal(await page.locator('.site-nav a[aria-current="page"]').getAttribute('href'), to);
    }
    console.log('PASS 栏目转场期间导航文字位于滑动胶囊上方');
  } else {
    await push(page, '/notes');
  }
  await push(page, '/search');
  const searchInput = page.locator('#article-search');
  await searchInput.fill(SEARCH_QUERY);
  await searchInput.press('Enter');
  await page.waitForSelector('a.search-result');
  const beforeTitles = await page.locator('.search-result-title').allTextContents();
  console.log(
    'PASS search-detail-back',
    JSON.stringify(await documentTitleRoundTrip(page, 'a.search-result')),
  );
  assert.equal(await searchInput.inputValue(), SEARCH_QUERY);
  assert.deepEqual(await page.locator('.search-result-title').allTextContents(), beforeTitles);
  console.log('PASS search-query-results-restored', beforeTitles.length);

  await runIndex(state);

  if (TOC_POST_PATH) {
    await page.goto(BASE + TOC_POST_PATH);
    await ready(page, TOC_POST_PATH);
  } else {
    await page.locator('.archive-entry').first().click();
    await page.waitForSelector('[data-vt-detail]');
    await settle(page);
  }
  await waitPageReady(page);
  const anchorDocument = await docId(page);
  const anchorHistory = await page.evaluate(() => history.length);
  const anchorCalls = await callCount(page);
  const tocLink = page.locator('.toc-sidebar a[href^="#"]').first();
  const hash = await tocLink.getAttribute('href');
  await tocLink.evaluate((a) => (a as HTMLAnchorElement).click());
  await page.waitForFunction((h) => location.hash === h, hash);
  assert.equal(await docId(page), anchorDocument);
  assert.equal(await page.evaluate(() => history.length), anchorHistory);
  assert.equal(await callCount(page), anchorCalls);
  assert.equal(
    await page.evaluate(
      () => window.__routeTransitions?.currentRoute() ?? location.pathname + location.hash,
    ),
    await page.evaluate(() => location.pathname + location.hash),
  );
  console.log('PASS hash-preserves-history-and-skips-animation', hash);

  await push(page, '/about/components/button');
  const native = (await page.locator('html[data-page-ready="true"]').count()) > 0;
  if (native) {
    await page.evaluate(() => {
      location.assign('/about/components/icon-button');
      location.assign('/about/components');
    });
    // 第二次导航会取消第一条请求。先等目标文档提交，再等待过渡结束。
    await page.waitForFunction((url) => location.href === url, `${BASE}/about/components`);
  } else {
    await page.evaluate(() => {
      __routeTransitions.push('/about/components/icon-button');
      __routeTransitions.push(window.location.pathname);
      __routeTransitions.push('/about/components');
    });
  }
  await ready(page, '/about/components');
  await page.locator('.showcase-gallery').waitFor();
  console.log('PASS rapid-programmatic-navigation');

  await page.evaluate((nativeNavigation) => {
    const label = document.documentElement.classList.contains('dark') ? '浅色' : '深色';
    const selector = '[data-vt-shell="frontend-header"] .theme-seg [aria-label="' + label + '"]';
    if (nativeNavigation) {
      document.querySelector<HTMLElement>(selector)!.click();
      location.assign('/notes');
    } else {
      __routeTransitions.push('/notes');
      document.querySelector<HTMLElement>(selector)!.click();
    }
  }, native);
  await ready(page, '/notes');
  console.log('PASS navigation-theme-race');
  assert.equal(
    await page.locator('[style*="view-transition-name: vt-"]').count(),
    0,
    'temporary shared names cleaned',
  );
  assert.deepEqual(state.errors, [], 'no JS errors');
  if (process.env.VT_DEBUG) {
    console.log('TRACES', JSON.stringify(traceSummary(await page.evaluate(() => __vtCalls))));
  }
}

const main = () =>
  withScenario(runPublic, {
    async onError(state, error) {
      console.error('FAIL', error instanceof Error ? error.message : error);
      console.log(
        'FAILURE',
        JSON.stringify({
          snapshot: await snapshot(state.page).catch(() => null),
          traces: traceSummary(await state.page.evaluate(() => __vtCalls).catch(() => [])),
          pageErrors: state.errors,
          httpErrors: state.httpErrors,
        }),
      );
    },
  });

const fallback = ({ name, ...options }: LaunchOptions & InstrumentOptions & { name: string }) =>
  withScenario(async ({ page, errors }) => {
    const initial = await callCount(page);
    await firstPost(page).click();
    await page.waitForSelector('[data-vt-detail]');
    await settle(page);
    assert.equal(await callCount(page), initial, name);
    await page.goBack();
    await page.waitForSelector('a[data-vt-post-link]');
    await settle(page);
    await firstPost(page).click();
    await page.waitForSelector('[data-vt-detail]');
    await homeCrumb(page).click();
    await ready(page, '/');
    assert.equal(await callCount(page), initial, `${name} Home return`);
    assert.deepEqual(errors, []);
    console.log(`PASS ${name}`);
  }, options);

const mobile = () =>
  withScenario(
    async ({ page, errors }) => {
      console.log(
        'PASS mobile-title-roundtrip',
        JSON.stringify(await documentTitleRoundTrip(page, 'a[data-vt-post-link]')),
      );
      console.log(
        'PASS mobile-breadcrumb-roundtrip',
        JSON.stringify(await documentTitleRoundTrip(page, 'a[data-vt-post-link]', true)),
      );
      assert.deepEqual(errors, []);
    },
    { viewport: { width: 390, height: 844 } },
  );

const headMeta = (page: Page) =>
  page.evaluate(
    (selectors) =>
      Object.fromEntries(
        selectors.map((sel) => [
          sel,
          Array.from(document.head.querySelectorAll(`meta[${sel}]`), (n) =>
            n.getAttribute('content'),
          ),
        ]),
      ),
    SHARE_META,
  );

const shareMeta = () =>
  withScenario(async ({ page, errors }) => {
    const home = await headMeta(page);
    for (const sel of SHARE_META)
      assert.equal(home[sel].length, 1, `home must have exactly one ${sel}`);
    assert(home['property="og:image"'][0], 'site og:image must be non-empty');
    const documentId = await docId(page);
    const native = (await page.locator('html[data-page-ready="true"]').count()) > 0;
    const link = firstPost(page);
    const href = await link.getAttribute('href');
    assert(href, 'post link must have a destination');
    await link.click();
    await ready(page, href);
    await page.waitForSelector('[data-vt-detail]');
    const postSpa = await headMeta(page);
    await homeCrumb(page).click();
    await ready(page, '/');
    assert.equal((await docId(page)) !== documentId, native, '返回方式与首页渲染方式一致');
    assert.deepEqual(
      await headMeta(page),
      home,
      'home head after SPA return must match direct load',
    );
    await page.goto(`${BASE}${href}`, { waitUntil: 'domcontentloaded' });
    await page.waitForSelector('[data-vt-detail]');
    for (const sel of SHARE_META)
      assert.equal(postSpa[sel].length, 1, `post must have exactly one ${sel}`);
    assert.deepEqual(
      postSpa,
      await headMeta(page),
      'post head after SPA navigation must match direct load',
    );
    assert.deepEqual(errors, []);
    console.log(
      'PASS share-meta-spa',
      JSON.stringify({ href, ogUrl: postSpa['property="og:url"'] }),
    );
  });

async function legacyGalleryLink(page: Page) {
  await push(page, '/about/components/button');
  await waitPageReady(page);
  await page.locator('.showcase-detail').waitFor();
  return page.locator('main a[href="/about/components"]').first();
}

const slowResponse = () =>
  withScenario(
    async ({ page, errors }) => {
      await push(page, '/notes');
      const original = page.locator('.notes-stream .note-moment-link').first();
      await original.waitFor();
      const started = page.waitForRequest((request) => request.url().includes('kind=topic'));
      await page.getByRole('button', { name: /^主题笔记/ }).click();
      await started;
      assert(await original.isVisible(), '慢请求期间继续显示笔记');
      await page.getByRole('button', { name: /^全部/ }).click();
      await page.waitForLoadState('networkidle');
      assert(await original.isVisible(), '已经取消的响应不会覆盖当前筛选');
      assert.equal(await page.locator('.notes-stream').getAttribute('aria-busy'), 'false');
      assert.deepEqual(errors, []);
      console.log('PASS notes-filter-slow-cancellation');
    },
    { beforeFresh: ({ page }) => delayRoute(page, '**/api/notes/stream-html?*', 800) },
  );

const prefetch = () =>
  withScenario(async ({ page, errors }) => {
    const requests: string[] = [];
    page.on('request', (request) => {
      if (request.url().includes('/api/notes/stream-html')) requests.push(request.url());
    });
    await push(page, '/notes');
    const note = page.locator('.notes-stream .note-moment-link').first();
    await note.waitFor();
    assert.equal(requests.length, 0, '首屏直接读取模板里的列表');
    await page.getByRole('button', { name: /^主题笔记/ }).click();
    await note.waitFor({ state: 'detached' });
    await page.getByRole('button', { name: /^全部/ }).click();
    await note.waitFor();
    assert.equal(requests.length, 1, '恢复默认筛选时复用首屏');
    assert.deepEqual(errors, []);
    console.log('PASS notes-filter-reuses-ssr');
  });

// 目标页分包超出 300ms 预算：协调器跳过空过渡，旧正文淡出，新页进场且不重播。
async function runChunkLateFadeOut({ page, errors }: BrowserState) {
  const link = await legacyGalleryLink(page);
  await delayWasm(page, 1200);
  await page.evaluate(() => {
    const frames: TransitionFrame[] = [];
    window.__vtFrames = frames;
    const inView = (el: Element) => {
      if (el.getClientRects().length === 0) return false;
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0 && r.bottom > 0 && r.top < innerHeight;
    };
    const sample = () => {
      const main = document.querySelector('main');
      // 路由挂起时旧正文是 main 中非 .route-pending 的直接子元素，骨架槽位是 .route-pending。
      const old = main
        ? Array.from(main.children).filter((el) => !el.classList.contains('route-pending'))
        : [];
      const slotEl = main?.querySelector(':scope > .route-pending');
      const slotStyle = slotEl && getComputedStyle(slotEl);
      frames.push({
        pending: document.documentElement.classList.contains('is-route-pending'),
        old: old.length ? Math.max(...old.map((el) => Number(getComputedStyle(el).opacity))) : null,
        events: old.length ? getComputedStyle(old[0]).pointerEvents : null,
        slot: slotStyle
          ? { display: slotStyle.display !== 'none', opacity: Number(slotStyle.opacity) }
          : null,
        skeletonInView: Array.from(document.querySelectorAll('main .showcase-loading')).some(
          inView,
        ),
        detail: Boolean(document.querySelector('.showcase-gallery')),
      });
      requestAnimationFrame(sample);
    };
    requestAnimationFrame(sample);
  });
  const calls = await callCount(page);
  await link.click();
  await page.waitForSelector('.showcase-gallery', { timeout: 30000 });
  await settle(page);
  const result = await page.evaluate(
    (count) => ({
      calls: __vtCalls.slice(count),
      total: __vtCalls.length,
      frames: __vtFrames,
      pending: document.documentElement.classList.contains('is-route-pending'),
      opacity: Number(getComputedStyle(document.querySelector('main')!).opacity),
      slots: document.querySelectorAll('main > .route-pending').length,
      bodyOpacity: Math.min(
        ...Array.from(document.querySelectorAll('main > :not(.route-pending)'), (el) =>
          Number(getComputedStyle(el).opacity),
        ),
      ),
      handled: Boolean(document.querySelector('[data-vt-enter-handled]')),
    }),
    calls,
  );
  const [call] = result.calls;
  assert.equal(result.calls.length, 1, 'late chunk must start exactly one transition');
  assert(call.updateDoneAt! - call.started < 450, 'wait budget exceeded');
  assert.equal(call.readyError, 'AbortError', 'empty transition must be skipped');
  const detail = result.frames.findIndex((f) => f.detail);
  assert(detail > 0, 'detail frame not sampled');
  const shown = result.frames.findIndex(
    (f) => f.pending && f.slot?.display && f.slot.opacity === 1 && f.skeletonInView,
  );
  assert(
    shown >= 0 && shown < detail,
    'route skeleton must appear in the viewport before the new page',
  );
  assert(
    result.frames
      .slice(shown, detail)
      .filter((f) => f.pending && f.slot?.display)
      .every((f) => f.old !== null && f.old <= 0.05),
    'old body must be gone while the route skeleton is shown',
  );
  assert(
    result.frames.some((f) => f.pending && f.events === 'none'),
    'old body must stop taking pointer events while fading',
  );
  // 从骨架出现到新页面正文出现之间不能有空白帧：覆盖分包未到与分包已到、数据未到两段。
  const blank = result.frames.slice(shown, detail).findIndex((f) => !f.skeletonInView);
  assert.equal(
    blank,
    -1,
    `blank frame ${blank} between the route skeleton and the page: ${JSON.stringify(result.frames.slice(shown + blank - 1, shown + blank + 2))}`,
  );
  assert.equal(result.pending, false, 'pending class must be cleared');
  assert.equal(result.slots, 0, 'route skeleton slot must be removed after commit');
  assert.equal(result.opacity, 1, 'new page must be visible');
  assert.equal(result.bodyOpacity, 1, 'new page body must be visible');
  assert.equal(result.total, calls + 1, 'entry must not replay');
  assert.equal(result.handled, false, 'entry animation must stay enabled');
  assert.deepEqual(errors, []);
  console.log('PASS chunk-late-fade-out');
}

async function runNativeDelayedDocument({ page, errors }: BrowserState) {
  await push(page, '/about/components/button');
  const before = await docId(page);
  const release = Promise.withResolvers<void>();
  const scriptRequested = page.waitForRequest('**/yggdrasil-showcase.js*');
  await page.route('**/yggdrasil-showcase.js*', async (route) => {
    await release.promise;
    await route.continue();
  });
  try {
    await page.locator('main a[href="/about/components"]').first().click({ noWaitAfter: true });
    await page.waitForURL(BASE + '/about/components', { waitUntil: 'commit' });
    await scriptRequested;
    await page.locator('.showcase-gallery .showcase-card').first().waitFor();
    assert.notEqual(await docId(page), before);
    assert.equal(await page.locator('.route-pending').count(), 0);
    const scope = page.locator('.showcase-gallery');
    assert.equal(await scope.locator('.showcase-card').count(), 56);
    release.resolve();
    await waitPageReady(page);
    await scope.locator('.showcase-search input').fill('Checkbox');
    await scope.locator('#showcase-checkbox').waitFor();
    assert.equal(await scope.locator('.showcase-card').count(), 1);
    await page.goBack();
    await ready(page, '/about/components/button');
    assert.equal(await page.locator('[style*="view-transition-name: vt-"]').count(), 0);
    assert.deepEqual(errors, []);
    console.log('PASS delayed-showcase-controller');
  } finally {
    release.resolve();
    await page.unroute('**/yggdrasil-showcase.js*');
  }
}

async function chunkLate() {
  let native = false;
  await withScenario(async (state) => {
    native = (await state.page.locator('html[data-page-ready="true"]').count()) > 0;
    await (native ? runNativeDelayedDocument(state) : runChunkLateFadeOut(state));
  });
  if (native) return;
  // 旧页面已滚到页底时，路由骨架仍须在视口内（sticky 槽位贴在页头下方）。
  await withScenario(async ({ page, errors }) => {
    await legacyGalleryLink(page);
    await delayWasm(page, 1200);
    await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
    await assertLateChunkSkeleton(page, {
      route: '/about/components',
      slotSelector: 'main > .route-pending',
      skeletonSelector: 'main .showcase-loading',
      slotMissingMsg: 'route skeleton slot must be displayed',
      skeletonMsg: 'route skeleton must be visible after the old page was scrolled down',
      checkNearTop: true,
      waitDone: async () => {
        await page.locator('.showcase-gallery').first().waitFor({ timeout: 30000 });
        await settle(page);
      },
      passName: 'chunk-late-skeleton-in-view',
    });
    assert.deepEqual(errors, []);
  });
  await chunkInterrupted('back');
  await chunkInterrupted('push');
}

// 用请求屏障保证导航发生在目标视图分包尚未加载时，不能靠固定延迟碰运气。
async function chunkInterrupted(kind: 'back' | 'push') {
  const { promise: blocked, resolve: release } = Promise.withResolvers<void>();
  const chunk = /\/pkg\/split___showcase_route_view_.*\.wasm(?:\?|$)/;
  await withScenario(
    async ({ page, errors, consoleErrors, httpErrors }) => {
      await legacyGalleryLink(page);
      const original = await page.evaluate(() => ({
        document: __vtDocument,
        route: location.pathname + location.search,
        heading: document.querySelector('main h1')?.textContent,
      }));
      await page.route(chunk, async (route) => {
        await blocked;
        await route.continue();
      });
      const requested = page.waitForRequest(chunk);
      await navigateTo(page, '/about/components');
      await requested;
      await waitPending(page, true);
      assert.equal(
        await page.locator('[data-vt-route]').getAttribute('data-vt-route'),
        original.route,
        'blocked destination must preserve the current document',
      );

      const recoveredRoute = kind === 'back' ? original.route : '/about/components/icon-button';
      if (kind === 'back') {
        await page.goBack();
        await ready(page, recoveredRoute);
      } else {
        await page.evaluate((target) => __routeTransitions.push(target), recoveredRoute);
        await ready(page, recoveredRoute);
      }
      await waitPending(page, false);
      assert.equal(
        await page.locator('main > .route-pending').count(),
        0,
        `${kind}: route skeleton slot must be removed after recovery`,
      );

      const assertClean = (phase: string) => {
        assert.deepEqual(errors, [], `${kind}: ${phase} must not panic`);
        assert.deepEqual(
          consoleErrors,
          [],
          `${kind}: ${phase} must not log errors (${httpErrors.map((error) => error.url).join(', ')})`,
        );
      };
      // 中断后才释放旧请求，迟到的分包不能覆盖当前页或破坏下一次导航。
      const response = page.waitForResponse(chunk);
      release();
      const loaded = await response;
      assert(loaded.ok(), 'blocked chunk must eventually load');
      assert.equal(await loaded.finished(), null, 'blocked chunk response must complete');
      await page.waitForLoadState('networkidle');
      assertClean('interrupted navigation');
      assert.equal(
        await page.locator('[data-vt-route]').getAttribute('data-vt-route'),
        recoveredRoute,
        'late chunk must not commit the cancelled route',
      );
      if (kind === 'back')
        assert.equal(await page.locator('main h1').textContent(), original.heading);
      else assert(await page.locator('.showcase-detail').count(), '组件图鉴详情必须已恢复');
      assert.equal(
        await page.locator('main').evaluate((m) => Number(getComputedStyle(m).opacity)),
        1,
        'recovered page must be visible',
      );

      // 真实点击并检查正文与文档身份，防止 URL 改变或整页刷新掩盖 WASM 已失效。
      await navigateTo(page, '/about/components');
      await ready(page, '/about/components');
      await waitPending(page, false);
      await page.locator('.showcase-gallery').waitFor();
      assert.deepEqual(
        await page.evaluate(() => ({
          path: location.pathname,
          route: window.__routeTransitions.currentRoute(),
          opacity: Number(getComputedStyle(document.querySelector('main')!).opacity),
          document: __vtDocument,
        })),
        {
          path: '/about/components',
          route: '/about/components',
          opacity: 1,
          document: original.document,
        },
      );
      assertClean('subsequent navigation');
      console.log(`PASS chunk-late-${kind}-keeps-spa-alive`);
    },
    {
      async beforeFresh({ page }) {
        await page.route('**/missing-avatar-for-showcase.png', (route) =>
          route.fulfill({ status: 200, contentType: 'image/png', body: '' }),
        );
      },
      async cleanup({ page }) {
        release();
        await page.unrouteAll({ behavior: 'wait' });
      },
    },
  );
}

async function ensureLoggedOut(context: BrowserContext, logoutEndpoint: string | undefined) {
  // Use the context cookie jar even when login succeeded but routing or rendering
  // failed. A DOM click cannot reliably clean up that case.
  if (!(await context.cookies(BASE)).some((c) => c.name === 'session' && c.value)) return;
  assert(logoutEndpoint, 'missing logout endpoint for test-session cleanup');
  const response = await context.request.post(`${BASE}${logoutEndpoint}`, {
    headers: { Origin: new URL(BASE).origin, 'Content-Type': 'application/json' },
    data: {},
  });
  assert(response.ok(), `test-session cleanup failed: HTTP ${response.status()}`);
  assert.equal(
    ((await response.json()) as { success: boolean }).success,
    true,
    'test-session cleanup was rejected',
  );
  assert(
    !(await context.cookies(BASE)).some((c) => c.name === 'session' && c.value),
    'test-session cleanup did not expire the session cookie',
  );
}

async function admin() {
  const username = process.env.VT_ADMIN_USERNAME;
  const password = process.env.VT_ADMIN_PASSWORD;
  if (!username || !password) {
    console.log(
      'SKIP admin (set VT_ADMIN_USERNAME and VT_ADMIN_PASSWORD to include session checks)',
    );
    return;
  }
  // server fn 地址不再带哈希后缀，退出登录端点固定。
  const logoutEndpoint = '/api/logout';
  let seed: AdminPost[] = [];
  let paginationFixture = false;

  const runAdmin = async ({ page, errors }: BrowserState) => {
    await push(page, '/login');
    await page.locator('#login-username').fill(username);
    await page.locator('#login-password').fill(password);
    await page.getByRole('button', { name: '登录', exact: true }).click();
    await page.waitForURL(/\/admin\/?$/);
    await settle(page);

    // 后台子页面分包迟到：顶栏下方出现后台骨架，分包到达后撤销。
    // 登录后 URL 先于后台外壳提交：等外壳与仪表盘挂载，否则推送发生在登录页上。
    await page.waitForSelector('.admin-shell main .admin-dash');
    await settle(page);
    await push(page, '/admin/assets');
    await page.locator('.admin-assets').waitFor();
    if (await page.locator('html[data-page-ready="true"]').count()) {
      await push(page, '/admin/settings');
      assert.equal(await page.locator('#settings-scroll').count(), 1);
      assert.equal(await page.locator('.admin-route-pending').count(), 0);
    } else {
      const settingsChunk = /\/pkg\/split___settings_route_view_.*\.wasm(?:\?|$)/;
      await delayRoute(page, settingsChunk, 1200);
      try {
        await assertLateChunkSkeleton(page, {
          route: '/admin/settings',
          slotSelector: 'main > .admin-route-pending',
          skeletonSelector: 'main .admin-route-pending .skeleton',
          slotMissingMsg: 'admin route skeleton slot must be displayed',
          skeletonMsg: 'admin route skeleton must be visible in the viewport',
          waitDone: () => ready(page, '/admin/settings'),
          assertSlotRemoved: true,
          passName: 'admin-chunk-late-skeleton',
        });
      } finally {
        await page.unroute(settingsChunk);
      }
    }

    await push(page, '/admin/posts');
    await page.waitForSelector('a[data-vt-post-link]');
    const nativePosts = (await page.locator('[data-admin-posts]').count()) > 0;
    if (nativePosts) {
      const response = await page.request.post(`${BASE}/api/list_posts`, {
        headers: { Origin: BASE },
        data: { page: 1, per_page: 20, query: {} },
      });
      seed = ((await response.json()) as { posts: AdminPost[] }).posts;
    }
    const published = seed.find((p) => p.status === 'Published');
    assert(published, 'published-to-preview regression requires one published post');
    const publishedLink = page.locator(`a[data-vt-post-link="${published.id}"]`);
    const preview = await publishedLink.getAttribute('href');
    assert(preview, 'published post must have a preview destination');
    assert(
      preview.startsWith('/admin/preview/'),
      'published admin titles must keep the stable preview layout',
    );
    await publishedLink.click();
    await ready(page, preview);
    await page.waitForSelector(`[data-vt-detail="${published.id}"]`);
    // 预览改版后没有「返回列表」链接：回列表走后退，恢复由历史条目完成。
    await page.goBack();
    await ready(page, '/admin/posts');
    console.log('PASS published-admin-article-preview-return');

    paginationFixture = true;
    await push(page, '/admin');
    await push(page, '/admin/posts');
    await page.waitForSelector('a[data-vt-post-link]');
    await page.getByRole('tab', { name: '草稿', exact: true }).click();
    const input = page.getByPlaceholder('按标题搜索');
    await input.fill('Browser');
    await input.press('Enter');
    await page.waitForTimeout(250);
    await page.getByRole('button', { name: /下一页/ }).click();
    await page.waitForFunction(() => {
      const current =
        history.state?.yggAdminPosts ??
        JSON.parse(window.__routeTransitions?.readState('admin-posts') || '{}');
      return (current as Partial<AdminPostsState>).page === 2;
    });
    await page.waitForTimeout(250);
    await input.fill('Browser unsubmitted');
    const scrollVal = () =>
      page.evaluate(() => document.querySelector('[data-vt-scroll]')!.scrollTop);
    await page.evaluate(() => (document.querySelector('[data-vt-scroll]')!.scrollTop = 120));
    const source = { entry: await navEntry(page), scroll: await scrollVal() };
    const link = firstPost(page);
    const href = await link.getAttribute('href');
    assert(href, 'preview link must have a destination');
    await link.click();
    await ready(page, href);
    await page.waitForSelector('[data-vt-detail]');
    // 同上：改版后的预览页没有回列表链接，用后退触发列表状态恢复。
    await page.goBack();
    await ready(page, nativePosts ? '/admin/posts?status=draft' : '/admin/posts');
    await page.waitForSelector('a[data-vt-post-link]');
    await page.locator('.table-pager-page').getByText('2 / 3').waitFor();
    const restored = await page.evaluate(
      () =>
        (history.state?.yggAdminPosts ??
          JSON.parse(
            window.__routeTransitions?.readState('admin-posts') || '{}',
          )) as AdminPostsState,
    );
    assert.deepEqual(
      {
        page: restored.page,
        status: restored.status,
        search_query: restored.search_query,
        search_input: restored.search_input,
      },
      { page: 2, status: 'draft', search_query: 'Browser', search_input: 'Browser unsubmitted' },
    );
    assert(Math.abs((await scrollVal()) - source.scroll) < 5);
    console.log('PASS admin-preview-return-pagination-filters-scroll');

    await page.getByRole('button', { name: '退出登录', exact: true }).click();
    await ready(page, '/login');
    const previousValues = await page.evaluate(
      (id) => (id ? window.__routeTransitions?.entries.get(id)?.values.size : undefined),
      source.entry,
    );
    assert(previousValues === undefined || previousValues === 0);
    const protectedPage = await page.request.get(`${BASE}/admin`, { maxRedirects: 0 });
    assert.equal(protectedPage.status(), 302);
    assert.equal(protectedPage.headers().location, '/login');
    console.log('PASS login-logout-clears-admin-history');

    await page.getByRole('link', { name: '去注册', exact: true }).click();
    await ready(page, '/register');
    console.log('PASS login-register-transition');
    assert.deepEqual(errors, []);
  };

  await withScenario(runAdmin, {
    async beforeFresh({ page }) {
      // Browser-only table rows exercise pagination and nested scrolling without
      // creating or editing posts. The first row retains a real preview identity.
      await page.route('**/api/list_posts*', async (route) => {
        const response = await route.fetch();
        const data = (await response.json()) as { posts?: AdminPost[]; total?: number };
        if (data.posts?.length) seed = data.posts;
        if (!paginationFixture) return route.fulfill({ response });
        assert(seed.length, 'admin fixture requires at least one existing post');
        const item = seed.find((p) => p.status === 'Draft') || seed[0];
        data.posts = Array.from({ length: 20 }, (_, i) => ({
          ...item,
          id: i === 0 ? item.id : 900000 + i,
          status: 'Draft',
          title: i === 0 ? item.title : `Browser-only row ${i}`,
        }));
        data.total = 60;
        await route.fulfill({ response, json: data });
      });
      await page.route('**/admin/fragments/posts?**', async (route) => {
        if (!paginationFixture) return route.fallback();
        const currentPage = Number(new URL(route.request().url()).searchParams.get('page')) || 1;
        const response = await route.fetch({ url: `${BASE}/admin/fragments/posts?page=1` });
        const body = await page.evaluate(
          ({ html, current }) => {
            const doc = new DOMParser().parseFromString(html, 'text/html');
            const table = doc.querySelector<HTMLElement>('[data-post-table]')!;
            const row = table.querySelector<HTMLElement>('tbody tr')!;
            const copy = Array.from({ length: 19 }, (_, i) => {
              const next = row.cloneNode(true) as HTMLElement;
              next.dataset.postId = String(900000 + i);
              next.querySelector('a')!.textContent = `Browser-only row ${i}`;
              return next;
            });
            row.parentElement!.replaceChildren(row, ...copy);
            table.dataset.page = String(current);
            table.dataset.total = '60';
            table.querySelector('nav')!.innerHTML =
              '<button type="button" data-post-action="next">下一页</button>' +
              `<span class="table-pager-page">${current} / 3</span>`;
            return table.outerHTML;
          },
          { html: await response.text(), current: currentPage },
        );
        await route.fulfill({ response, body });
      });
      await page.route('**/api/get_post_preview*', async (route) => {
        const response = await route.fetch();
        const data = (await response.json()) as {
          post?: { content_html: string; toc_html: string | null };
        };
        if (data.post) {
          data.post.content_html =
            '<p style="min-height:1100px">Browser-only lightweight preview.</p>';
          data.post.toc_html = null;
        }
        await route.fulfill({ response, json: data });
      });
    },
    cleanup: ({ context }) => ensureLoggedOut(context, logoutEndpoint),
  });
}

const SCENARIOS: Record<string, () => Promise<void>> = {
  public: main,
  index: () =>
    withScenario(async (state) => {
      await runIndex(state);
      assert.deepEqual(state.errors, []);
    }),
  reduced: () => fallback({ name: 'reduced-motion', reducedMotion: 'reduce' }),
  unsupported: () => fallback({ name: 'unsupported-browser', unsupported: true }),
  mobile,
  share: shareMeta,
  slow: slowResponse,
  chunk: chunkLate,
  admin,
  prefetch,
};

export { ensureLoggedOut, fresh, launch };

if (import.meta.main) {
  runCli(async () => {
    const mode = process.argv[2] || 'all';
    assert(mode === 'all' || mode in SCENARIOS, `未知场景：${mode}`);
    for (const run of mode === 'all' ? Object.values(SCENARIOS) : [SCENARIOS[mode]]) await run();
  });
}
