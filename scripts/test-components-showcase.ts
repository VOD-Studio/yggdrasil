#!/usr/bin/env bun
/**
 * Browser acceptance for the public component atlas. Connects to an existing site only.
 *
 * SHOWCASE_BASE=http://127.0.0.1:8080 PLAYWRIGHT_MODULE=/path/to/playwright \
 *   CHROMIUM_PATH=/path/to/chromium bun scripts/test-components-showcase.ts
 * Optional SHOWCASE_ARTIFACT_DIR stores screenshots/report; default is a temporary directory.
 * SHOWCASE_ONLY=post-footer checks responsive footer navigation, single/empty neighbors.
 * SHOWCASE_ONLY=post-header checks unscaled headers, breadcrumbs, draft/summary/tag variants.
 * SHOWCASE_ONLY=mermaid-lightbox checks real PostContent SVG lightbox lifecycle and SPA entry.
 * SHOWCASE_ONLY=usage checks dynamic usage examples and copying.
 * Sensitive showcase requests are recorded, aborted, and fail the run.
 */
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import type {
  Browser,
  BrowserContext,
  BrowserContextOptions,
  Locator,
  Page,
  ViewportSize,
} from 'playwright';
import {
  apiName as apiNameFromUrl,
  launchBrowser,
  navigateTo,
  type OpenPageOptions,
  runCli,
  waitPageReady,
  waitSettled,
  withPage,
} from './lib/pw.ts';

type ScriptWindow = Window &
  typeof globalThis & {
    __routeTransitions: { push(route: string): void; entryId(): string };
    TiptapEditor: { _instances: Map<HTMLElement, unknown> };
    CodeMirrorEditor: { _instances: Map<HTMLElement, unknown> };
    XtermTerminal: { _instances: Map<HTMLElement, unknown> };
    __catalogMoves: string[];
  };
interface Catalog {
  components: { slug: string; name: string; group: string; preview_mode: string }[];
  groups: [string, string][];
}

const BASE = (process.env.SHOWCASE_BASE || 'http://127.0.0.1:8080').replace(/\/$/, '');
const ORIGIN = new URL(BASE).origin;
const ARTIFACTS =
  process.env.SHOWCASE_ARTIFACT_DIR ||
  fs.mkdtempSync(path.join(os.tmpdir(), 'yggdrasil-showcase-'));
fs.mkdirSync(ARTIFACTS, { recursive: true });

// These selectors describe actual shared UI, rather than the catalog metadata or title.
const TARGETS: [string, string, string][] = [
  ['asset-picker-modal', 'AssetPickerModal', '.showcase-picker-panel img'],
  ['asset-upload-modal', 'AssetUploadModal', '.showcase-upload-demo :text("封面.webp")'],
  ['code-runner', 'CodeRunner', '.showcase-runner-demo .runner-editor .cm-editor'],
  ['comment-form', 'CommentForm', '.comment-editor-mount .ProseMirror'],
  ['comment-item', 'CommentItem', '.comment-list'],
  ['comment-list', 'CommentList', '.comment-list'],
  ['pending-comment-item', 'PendingCommentItem', ':text("这条样例评论正在等待审核")'],
  ['comment-section', 'CommentSection', '.comment-editor-mount .ProseMirror'],
  ['post-content', 'PostContent', '[data-showcase-preview="post-content"] .post-content'],
  ['post-footer', 'PostFooter', '[data-showcase-preview="post-footer"] .post-footer'],
  ['post-header', 'PostHeader', '[data-showcase-preview="post-header"] .post-header'],
  ['post-toc', 'PostToc', '[data-showcase-preview="post-toc"] .toc-sidebar'],
  ['tiptap-editor', 'TiptapEditor', '.showcase-browser-host--tiptap .ProseMirror'],
  ['code-mirror-editor', 'CodeMirrorEditor', '.showcase-browser-host--code .cm-editor'],
  ['xterm-terminal', 'XtermTerminal', '.showcase-browser-host--xterm .xterm'],
  ['lightbox', 'Lightbox', '.showcase-browser-lightbox-grid img'],
];
const TARGET_SEL = new Map(TARGETS.map(([slug, , sel]) => [slug, sel]));
const CARD_SHOTS = new Set(
  'asset-picker-modal asset-upload-modal code-runner tiptap-editor lightbox'.split(' '),
);
const CARD_EL_SHOTS = new Set(['asset-picker-modal', 'asset-upload-modal', 'code-runner']);
const REMOVED_LAYOUT = ['admin-layout', 'frontend-layout', 'header', 'footer', 'search-icon-link'];
const CATALOG: Catalog = JSON.parse(
  fs.readFileSync(path.join(__dirname, '../src/web/showcase/data.json'), 'utf8'),
);
const MODES = new Map(CATALOG.components.map((c) => [c.slug, c.preview_mode]));
const HEAVY = new Set(['tiptap-editor', 'code-mirror-editor', 'xterm-terminal']);
const BUNDLES = ['/tiptap/editor.js', '/codemirror/editor-module.js', '/xterm/terminal.js'];
const SENSITIVE = new Set(
  'getcurrentuser logout listassets getuploadsettings getcomments createcomment checkpendingstatus startexec startexecstream getexecresult executesql getdbschema'.split(
    ' ',
  ),
);
// 前台布局与图鉴本身可能发起的只读请求。
const NORMAL_FRONTEND_READS = new Set(
  'getsitesettings getshowcasedata postsperyear listtags latestrelease'.split(' '),
);
const report = {
  base: BASE,
  artifactDir: ARTIFACTS,
  passed: [] as string[],
  apiRequests: [] as { stage: string; visitId: number; method: string; path: string }[],
  blockedBusinessRequests: [] as { stage: string; method: string; path: string }[],
  pageErrors: [] as { stage: string; message: string }[],
  screenshots: [] as string[],
  limitations: [] as string[],
  baselineReads: undefined as { endpoint: string; count: number }[] | undefined,
  catalogReturnScroll: undefined as { before: number; after: number } | undefined,
  failure: undefined as { stage: string; message: string } | undefined,
};
let stage = 'baseline';
let baselineReads = new Map<string, number>();
let visitId = 0;

const apiName = (p: string) => apiNameFromUrl(`${ORIGIN}${p}`);
const isSensitive = (p: string) =>
  p.startsWith('/api/') &&
  (SENSITIVE.has(apiName(p)) ||
    /^\/api\/(?:upload|comments\/upload|notes\/upload|exec\/)/i.test(p));
const btn = (r: Page | Locator, name: string | RegExp, exact = false) =>
  r.getByRole('button', { name, exact });
const tab = (r: Page | Locator, name: string) => r.getByRole('tab', { name });
const link = (r: Page | Locator, name: string, exact = false) =>
  r.getByRole('link', { name, exact });
const waitHidden = (loc: Locator) => loc.waitFor({ state: 'hidden' });
const waitDetached = (loc: Locator) => loc.waitFor({ state: 'detached' });

function pass(name: string, extra?: unknown) {
  report.passed.push(name);
  console.log('PASS', name, extra || '');
}

async function attachMonitoring(page: Page) {
  page.on('pageerror', (e) => report.pageErrors.push({ stage, message: e.message }));
  page.on('request', (req) => {
    const url = new URL(req.url());
    if (url.origin === ORIGIN && url.pathname.startsWith('/api/')) {
      report.apiRequests.push({ stage, visitId, method: req.method(), path: url.pathname });
    }
  });
  await page.route('**/api/**', async (route) => {
    const req = route.request();
    const url = new URL(req.url());
    const ep = `${req.method()} ${url.pathname}`;
    if (
      stage !== 'baseline' &&
      url.origin === ORIGIN &&
      isSensitive(url.pathname) &&
      !baselineReads.has(ep)
    ) {
      report.blockedBusinessRequests.push({ stage, method: req.method(), path: url.pathname });
      return route.abort();
    }
    return route.continue();
  });
}

function withMonitoredPage<T>(
  browser: Browser,
  opts: OpenPageOptions,
  fn: (ctx: { context: BrowserContext; page: Page }) => Promise<T>,
): Promise<T> {
  return withPage(browser, { defaultTimeout: 30000, ...opts }, async (ctx) => {
    await attachMonitoring(ctx.page);
    return fn(ctx);
  });
}

async function setView(
  page: Page,
  viewport: ViewportSize,
  colorScheme: BrowserContextOptions['colorScheme'],
  reducedMotion: BrowserContextOptions['reducedMotion'],
) {
  await page.setViewportSize(viewport);
  await page.emulateMedia({ colorScheme, reducedMotion });
}

async function goto(page: Page, route: string) {
  if (stage !== 'baseline') visitId++;
  await page.goto(`${BASE}${route}`, { waitUntil: 'domcontentloaded', timeout: 90000 });
  const ready =
    route === '/about/components'
      ? '.showcase-gallery'
      : route.startsWith('/about/components/')
        ? '.showcase-detail'
        : 'main';
  await page.locator(ready).first().waitFor({ timeout: 90000 });
  await page.waitForFunction(
    () =>
      document.documentElement.dataset.pageReady === 'true' ||
      ((window as ScriptWindow).__routeTransitions?.entryId() &&
        document.documentElement.dataset.hydrated === 'true'),
    null,
    { timeout: 90000 },
  );
  await page.waitForTimeout(80);
}

async function navigateBy(page: Page, route: string, action: () => Promise<unknown>) {
  visitId++;
  await action();
  await page.waitForURL(`${BASE}${route}`);
  await waitPageReady(page);
  await waitSettled(page);
}

async function push(page: Page, route: string) {
  await waitPageReady(page);
  const hasClientRouter = await page.evaluate(() =>
    Boolean((window as ScriptWindow).__routeTransitions),
  );
  await navigateBy(page, route, () =>
    hasClientRouter ? navigateTo(page, route) : page.evaluate((path) => location.assign(path), route),
  );
}

async function capture(target: Page | Locator, name: string) {
  const file = path.join(ARTIFACTS, `${name}.png`);
  await target.screenshot({ path: file, animations: 'disabled' });
  report.screenshots.push(file);
}

async function assertCounts(root: Page | Locator, checks: [string, number, string?][]) {
  for (const [sel, expected, msg] of checks) {
    const actual = await root.locator(sel).count();
    if (msg) assert.equal(actual, expected, msg);
    else assert.equal(actual, expected);
  }
}

function assertNetworkDelta() {
  const after = report.apiRequests.filter((r) => r.stage !== 'baseline');
  const unexpected = after.filter(
    (r) =>
      !baselineReads.has(`${r.method} ${r.path}`) && !NORMAL_FRONTEND_READS.has(apiName(r.path)),
  );
  assert.deepEqual(unexpected, [], 'showcase introduced API endpoints absent from /about baseline');
  for (const [endpoint, baselineCount] of baselineReads) {
    if (NORMAL_FRONTEND_READS.has(apiName(endpoint.split(' ')[1]))) continue;
    const byVisit = new Map<number, number>();
    for (const r of after) {
      if (`${r.method} ${r.path}` === endpoint)
        byVisit.set(r.visitId, (byVisit.get(r.visitId) || 0) + 1);
    }
    for (const [visit, observed] of byVisit) {
      assert(
        observed <= baselineCount,
        `${endpoint} occurred ${observed} times during showcase visit ${visit}; /about baseline was ${baselineCount}`,
      );
    }
  }
  report.baselineReads = [...baselineReads].map(([endpoint, count]) => ({ endpoint, count }));
}

async function assertNoOverflow(page: Page, slug: string) {
  const w = await page.evaluate(() => ({
    view: innerWidth,
    doc: document.documentElement.scrollWidth,
  }));
  assert(w.doc <= w.view + 2, `${slug} overflows the ${w.view}px viewport by ${w.doc - w.view}px`);
}

const commentStorage = (page: Page) =>
  page.evaluate(() =>
    Object.fromEntries(
      Object.entries(localStorage).filter(([k]) => /comment|pending|author/i.test(k)),
    ),
  );

async function assertCleanRun(page: Page, storageBefore: Record<string, string>, message: string) {
  assertNetworkDelta();
  assert.deepEqual(
    await commentStorage(page),
    storageBefore,
    'showcase changed comment localStorage',
  );
  assert.deepEqual(report.blockedBusinessRequests, [], 'showcase attempted a business request');
  assert.deepEqual(report.pageErrors, [], 'browser reported uncaught JS errors');
  pass(message);
}

async function realPreview(
  page: Page,
  slug: string,
  selector = TARGET_SEL.get(slug)!,
  card = false,
) {
  const root = card
    ? page.locator(`#showcase-${slug} .showcase-card-preview`)
    : page.locator('.showcase-detail .showcase-preview-instance');
  await root.locator(selector).first().waitFor({ state: 'visible', timeout: 45000 });
  assert.equal(
    await root.locator('.showcase-reference-art').count(),
    0,
    `${slug} fell back to the generic reference card`,
  );
  if (HEAVY.has(slug)) {
    await root
      .locator('.showcase-browser-placeholder')
      .first()
      .waitFor({ state: 'hidden', timeout: 10000 });
  }
  if (slug !== 'post-header' && slug !== 'post-footer') return;
  const layout = await root.evaluate((el, kind) => {
    const outer = el.getBoundingClientRect();
    const unscaled = (n: HTMLElement) =>
      Math.abs(n.getBoundingClientRect().width - Number.parseFloat(getComputedStyle(n).width)) < 1;
    const fits = (child: Element, box: DOMRect) => {
      const r = child.getBoundingClientRect();
      return (
        r.top >= box.top &&
        r.bottom <= Math.min(box.bottom, outer.bottom) + 1 &&
        r.left >= box.left &&
        r.right <= box.right + 1
      );
    };
    const preview = el.querySelector<HTMLElement>(`[data-showcase-preview="${kind}"]`)!;
    const box = preview.getBoundingClientRect();
    if (kind === 'post-header') {
      const title = preview.querySelector<HTMLElement>(
        '[data-showcase-sample="published"] .post-title',
      )!;
      return {
        kind,
        centered: Math.abs(box.left + box.width / 2 - outer.left - outer.width / 2) < 1,
        titleSize: Number.parseFloat(getComputedStyle(title).fontSize),
        samplesOk: [...preview.querySelectorAll<HTMLElement>('[data-showcase-sample]')].every(
          (s) => {
            const sheet = s.getBoundingClientRect();
            const h = s.querySelector<HTMLElement>('.post-header')!;
            return (
              unscaled(h) &&
              s.scrollWidth <= s.clientWidth + 1 &&
              s.scrollHeight <= s.clientHeight + 1 &&
              [...h.children].every((c) => fits(c, sheet))
            );
          },
        ),
      };
    }
    return {
      kind,
      noScroll: preview.scrollHeight <= preview.clientHeight + 1,
      visibleTitles: [...preview.querySelectorAll<HTMLElement>('.post-nav-title')].every((t) =>
        fits(t, box),
      ),
      naturalSize: [...preview.querySelectorAll<HTMLElement>('.post-nav')].every(unscaled),
    };
  }, slug);
  if (layout.kind === 'post-header') {
    assert(layout.centered, 'article header preview is centered in its workspace');
    assert(layout.titleSize! >= (card ? 24 : 26), 'article title stays readable');
    assert(
      layout.samplesOk,
      'all header samples render at natural size with complete content and no inner scrollbars',
    );
  } else {
    assert(layout.noScroll, 'footer preview has no inner scrollbar');
    assert(layout.visibleTitles, 'footer preview shows adjacent article titles in full');
    assert(layout.naturalSize, 'footer navigation stays unscaled');
  }
}

async function catalog(page: Page) {
  stage = 'catalog';
  await goto(page, '/about/components');
  await page.locator('.showcase-card').first().waitFor();
  await page.waitForTimeout(700);
  const early = await page.evaluate(() =>
    performance.getEntriesByType('resource').map((e) => new URL(e.name).pathname),
  );
  for (const bundle of BUNDLES)
    assert(!early.includes(bundle), `${bundle} loaded before its card was visible`);
  pass('cold catalog keeps browser libraries deferred');

  const catBtns = page.locator('.showcase-categories button');
  assert.equal(await page.locator('.showcase-card').count(), CATALOG.components.length);
  assert.equal(await catBtns.filter({ hasText: '页面布局' }).count(), 0);
  for (const slug of REMOVED_LAYOUT) {
    await assertCounts(page, [
      [`#showcase-${slug}`, 0, `${slug} should not appear in the catalog`],
      [`a[href="/about/components/${slug}"]`, 0, `${slug} should not have a detail link`],
    ]);
  }
  pass('page layout category and its five previews are absent');

  for (const c of CATALOG.components) {
    assert(
      ['interactive', 'static'].includes(c.preview_mode),
      `${c.slug} has invalid preview mode`,
    );
    const preview = page.locator(`#showcase-${c.slug} .showcase-card-preview`);
    assert.equal(
      await preview.locator('.showcase-reference-art').count(),
      0,
      `${c.slug} fell back to reference art`,
    );
    assert(
      await preview.evaluate((el) =>
        [...el.children].some((ch) => !ch.classList.contains('showcase-card-index')),
      ),
      `${c.slug} has an empty preview subtree`,
    );
  }
  pass(`${CATALOG.components.length} catalog cards have preview structure and valid modes`);

  const waitMasonry = (want: boolean) =>
    page.waitForFunction(
      (w) =>
        Boolean(document.querySelector('.showcase-grid')?.classList.contains('is-masonry')) === w,
      want,
    );
  await waitMasonry(true);
  const layout = await page.evaluate(() => {
    const cards = [
      ...document.querySelectorAll<HTMLElement>('.showcase-grid > .showcase-card'),
    ].map((c) => c.getBoundingClientRect());
    const preview = document.querySelector<HTMLElement>(
      '#showcase-asset-picker-modal .showcase-card-preview',
    )!;
    const panel = preview.querySelector<HTMLElement>('.showcase-picker-panel')!;
    return {
      ordered: cards.every((box, i) => i === 0 || box.top >= cards[i - 1].top - 1),
      columns: new Set(cards.map((box) => Math.round(box.left))).size,
      heights: new Set(cards.map((box) => Math.round(box.height))).size,
      panelFits: panel.getBoundingClientRect().bottom <= preview.getBoundingClientRect().bottom,
    };
  });
  assert(layout.ordered, 'masonry keeps catalog order from top to bottom');
  assert.equal(layout.columns, 2, 'catalog lays cards out in two columns');
  assert(layout.heights > 1, 'cards keep different natural heights');
  assert(layout.panelFits, 'asset picker actions are fully visible');
  pass('catalog uses ordered masonry and shows the full asset picker preview');

  await page.setViewportSize({ width: 901, height: 900 });
  await page.waitForFunction(() => {
    const preview = document.querySelector<HTMLElement>(
      '#showcase-asset-picker-modal .showcase-card-preview',
    )!;
    const panel = preview?.querySelector('.showcase-picker-panel');
    return panel && panel.getBoundingClientRect().bottom <= preview.getBoundingClientRect().bottom;
  });
  await assertNoOverflow(page, 'narrow masonry catalog');

  for (const width of [768, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await waitMasonry(false);
    assert.equal(
      await page
        .locator('.showcase-card')
        .first()
        .evaluate((el) => el.style.gridRowEnd),
      '',
    );
    await assertNoOverflow(page, 'catalog');
  }
  await page.setViewportSize({ width: 1440, height: 1000 });
  await waitMasonry(true);
  pass('catalog switches to one column on narrow viewports');

  for (const [index, [group]] of CATALOG.groups.entries()) {
    await catBtns.nth(index).click();
    await page.waitForFunction(
      (i) =>
        document
          .querySelectorAll('.showcase-categories button')
          [i]?.getAttribute('aria-pressed') === 'true',
      index,
    );
    const expected =
      group === 'all'
        ? CATALOG.components.length
        : CATALOG.components.filter((c) => c.group === group).length;
    assert.equal(
      await page.locator('.showcase-card').count(),
      expected,
      `${group} catalog category count`,
    );
  }
  await catBtns.first().click();
  pass('all catalog category filters match the catalog data');

  const search = page.locator('.showcase-search input');
  for (const [slug, name, sel] of TARGETS) {
    await search.fill(name);
    const card = page.locator(`#showcase-${slug}`);
    await card.waitFor();
    await card.scrollIntoViewIfNeeded();
    await realPreview(page, slug, sel, true);
    if (CARD_SHOTS.has(slug)) await capture(page, `card-${slug}`);
    if (CARD_EL_SHOTS.has(slug)) await capture(card, `card-element-${slug}`);
  }
  pass(`${TARGETS.length} catalog cards render their actual UI`);

  await search.fill('Checkbox');
  const checkboxCard = page.locator('#showcase-checkbox');
  assert.equal(await checkboxCard.evaluate((el) => getComputedStyle(el).cursor), 'pointer');
  assert.deepEqual(
    await checkboxCard.locator('input[type="checkbox"]').evaluateAll((inputs) =>
      inputs.map((input) => (input as HTMLInputElement).checked),
    ),
    [true, false, true],
  );
  await checkboxCard.locator('label').first().click();
  assert.equal(
    new URL(page.url()).pathname,
    '/about/components',
    'using a card preview should not open its detail page',
  );
  pass('cards show a pointer without hijacking preview controls');

  await search.fill('');
  await catBtns.nth(CATALOG.groups.findIndex(([g]) => g === 'form')).click();
  const secondCard = page.locator('.showcase-card').nth(1);
  const secondName = await secondCard.locator('.showcase-card-title code').textContent();
  await secondCard.locator('.showcase-card-caption p').click();
  assert.equal(
    new URL(page.url()).pathname,
    '/about/components',
    'clicking a card on wide screens selects it instead of leaving the catalog',
  );
  await page.waitForFunction(
    (name) => document.querySelector('.showcase-inspector-title code')?.textContent === name,
    secondName,
  );
  assert.equal(await secondCard.evaluate((el) => el.classList.contains('is-selected')), true);
  const secondSlug = CATALOG.components.find((c) => c.name === secondName)!.slug;
  await navigateBy(page, `/about/components/${secondSlug}`, () =>
    link(page.locator('.showcase-inspector'), '打开详情页').click(),
  );
  await navigateBy(page, '/about/components', () => page.goBack());
  await catBtns.first().click();
  pass('wide catalog selects cards into the inspector and links to the detail page');

  await search.fill('TiptapEditor');
  const card = page.locator('#showcase-tiptap-editor');
  await card.scrollIntoViewIfNeeded();
  const y = await page.evaluate(() => scrollY);
  await navigateBy(page, '/about/components/tiptap-editor', () =>
    card.locator('.showcase-card-title a').click(),
  );
  pass('clicking a card title opens its detail page');
  await realPreview(page, 'tiptap-editor');
  await navigateBy(page, '/about/components', () =>
    link(page.locator('.showcase-detail .breadcrumb'), '组件图鉴').click(),
  );
  await page.waitForTimeout(350);
  assert.equal(await search.inputValue(), 'TiptapEditor');
  const returnedY = await page.evaluate(() => scrollY);
  report.catalogReturnScroll = { before: y, after: returnedY };
  assert(
    Math.abs(returnedY - y) < 200,
    `return to catalog should restore the prior card position (${y} → ${returnedY})`,
  );
  await navigateBy(page, '/about/components/tiptap-editor', () => page.goBack());
  await navigateBy(page, '/about/components', () => page.goForward());
  pass('catalog search, scroll, back and forward state');
}

async function removedLayoutDetails(page: Page) {
  stage = 'removed-layout-details';
  // Rendered only inside PostHeader / PostFooter, so they have no detail page of their own.
  for (const slug of [...REMOVED_LAYOUT, 'breadcrumbs', 'post-meta', 'post-nav-links']) {
    visitId++;
    const res = await page.goto(`${BASE}/about/components/${slug}`, {
      waitUntil: 'domcontentloaded',
      timeout: 90000,
    });
    assert.equal(res!.status(), 404, `${slug} direct load should return 404`);
    await page.locator('.showcase-missing').waitFor();
    assert.equal(await page.locator('.showcase-detail').count(), 0);
    await link(page, '返回组件图鉴').click();
    await page.locator('.showcase-gallery').waitFor();
  }
  pass('removed details return 404 and link back to the catalog');
}

async function details(
  page: Page,
  viewport: ViewportSize,
  colorScheme: BrowserContextOptions['colorScheme'],
  reducedMotion: BrowserContextOptions['reducedMotion'],
  label: string,
) {
  stage = `details-${label}`;
  await setView(page, viewport, colorScheme, reducedMotion);
  for (const [slug, , sel] of TARGETS) {
    await goto(page, `/about/components/${slug}`);
    await realPreview(page, slug, sel);
    assert.equal(
      await page.locator('.showcase-live-toolbar .showcase-reset').count(),
      MODES.get(slug) === 'interactive' ? 1 : 0,
      `${slug} reset control disagrees with its preview mode`,
    );
    await assertNoOverflow(page, slug);
    await capture(page, `${slug}-${label}`);
  }
  pass(`${TARGETS.length} direct details at ${viewport.width}px ${colorScheme} ${reducedMotion}`);
}

async function runArticlePreview(
  page: Page,
  spec: {
    slug: string;
    name: string;
    widths: number[];
    waitDark?: boolean;
    onCard?: (card: Locator) => Promise<void>;
    onDetail: (preview: Locator, width: number) => Promise<void>;
    stress: (preview: Locator) => Promise<void>;
    stressLabel: string;
    passSuffix: string;
  },
) {
  const sel = TARGET_SEL.get(spec.slug)!;
  for (const width of spec.widths) {
    for (const colorScheme of ['light', 'dark'] as const) {
      stage = `${spec.slug}-${width}-${colorScheme}`;
      await setView(
        page,
        { width, height: 1000 },
        colorScheme,
        width < 640 ? 'reduce' : 'no-preference',
      );
      await goto(page, '/about/components');
      if (spec.waitDark) {
        await page.waitForFunction(
          (d) => document.documentElement.classList.contains('dark') === d,
          colorScheme === 'dark',
        );
      }
      await page.locator('.showcase-search input').fill(spec.name);
      const card = page.locator(`#showcase-${spec.slug}`);
      await card.scrollIntoViewIfNeeded();
      await realPreview(page, spec.slug, sel, true);
      await assertNoOverflow(page, `${spec.slug}-card`);
      if (spec.onCard) await spec.onCard(card);
      await capture(card, `${stage}-card`);

      await navigateBy(page, `/about/components/${spec.slug}`, () =>
        card.locator('.showcase-card-title a').click(),
      );
      await realPreview(page, spec.slug, sel);
      const preview = page.locator(`[data-showcase-preview="${spec.slug}"]`);
      await spec.onDetail(preview, width);
      await assertNoOverflow(page, `${spec.slug}-detail`);
      await capture(page.locator('.showcase-live-panel'), `${stage}-detail`);

      await spec.stress(preview);
      await realPreview(page, spec.slug, sel);
      await assertNoOverflow(page, spec.stressLabel);
      await goto(page, `/about/components/${spec.slug}`);
      await realPreview(page, spec.slug, sel);
      pass(`${stage}: ${spec.passSuffix}`);
    }
  }
}

const sampleSel = (name: string, sub: string) => `[data-showcase-sample="${name}"] ${sub}`;

async function postHeader(page: Page) {
  await runArticlePreview(page, {
    slug: 'post-header',
    name: 'PostHeader',
    widths: [1440, 390, 320],
    async onDetail(preview) {
      await assertCounts(preview, [
        ['.post-header', 3],
        [sampleSel('draft', '.post-draft'), 1],
        [sampleSel('published', '.post-draft'), 0],
        [sampleSel('published', '.post-crumbs a'), 2, 'crumbs link home + tag'],
        [sampleSel('published', '.post-meta time'), 1],
        [sampleSel('no-summary', '.post-lede'), 0],
        [sampleSel('no-summary', '.post-tags'), 0],
        [sampleSel('no-summary', '.post-crumbs a'), 1, 'untagged crumbs keep 文章'],
        [sampleSel('no-summary', '.post-crumbs-sep'), 0],
      ]);
      const longTitle = await preview
        .locator('[data-showcase-sample="no-summary"] .post-title')
        .evaluate(
          (el) =>
            el.getBoundingClientRect().height >
            Number.parseFloat(getComputedStyle(el).lineHeight) + 1,
        );
      assert(longTitle, 'long article titles wrap onto multiple lines');
    },
    // Stress natural wrapping without creating or modifying an article.
    async stress(preview) {
      await preview.locator('[data-showcase-sample="published"]').evaluate((el) => {
        el.querySelector<HTMLElement>('.post-title')!.textContent = 'LongTitleWithoutSpaces'.repeat(
          16,
        );
        el.querySelector<HTMLElement>('.post-lede')!.textContent =
          '一段较长的摘要，用来观察窄屏下的自然换行。'.repeat(6);
      });
    },
    stressLabel: 'post-header-long-content',
    passSuffix: 'card, SPA/direct detail, crumbs, draft mark, no summary/tags, long content',
  });
}

async function postFooter(page: Page) {
  const pathHash = () => new URL(page.url()).pathname + new URL(page.url()).hash;
  await runArticlePreview(page, {
    slug: 'post-footer',
    name: 'PostFooter',
    widths: [1440, 760, 390, 320],
    waitDark: true,
    async onCard(card) {
      await card.locator('.post-nav a').first().click();
      assert.equal(pathHash(), '/about/components');
    },
    async onDetail(preview, width) {
      const both = preview.locator('[data-showcase-sample="both"]');
      await assertCounts(preview, [
        [sampleSel('both', '.post-nav a'), 2],
        [sampleSel('next-only', 'a.prev'), 0],
        [sampleSel('next-only', 'a.next'), 1],
        [sampleSel('prev-only', 'a.prev'), 1],
        [sampleSel('prev-only', 'a.next'), 0],
        [
          sampleSel('empty', ':is(footer, nav)'),
          0,
          'no neighbors means no empty footer or navigation landmark',
        ],
      ]);
      // post.css stacks the cards below 768px; wider, a lone card keeps its column and the mascot fills the empty one.
      const grids = await preview.locator('.post-nav').evaluateAll((navs) =>
        navs.map((nav) => {
          const box = nav.getBoundingClientRect();
          const links = [...nav.querySelectorAll<HTMLElement>('a')].map((l) =>
            l.getBoundingClientRect(),
          );
          const next = nav.querySelector<HTMLElement>('a.next')?.getBoundingClientRect();
          const mascot = nav.querySelector<HTMLElement>('.post-nav-mascot');
          return {
            narrow: innerWidth < 768,
            lone: links.length === 1,
            fullWidth: links.every((l) => Math.abs(l.width - box.width) < 1),
            stacked: links.length < 2 || links[1].top >= links[0].bottom,
            nextRight: !next || Math.abs(next.right - box.right) < 1,
            mascot: !!mascot && getComputedStyle(mascot).display !== 'none',
          };
        }),
      );
      assert.equal(grids.length, 3, 'both, next-only and prev-only footers render navigation');
      for (const g of grids) {
        assert.equal(g.fullWidth, g.narrow, 'cards fill the row only on narrow screens');
        assert.equal(g.stacked, g.narrow || g.lone);
        assert(g.nextRight, 'the next article stays in the right column');
        assert.equal(g.mascot, g.lone && !g.narrow, 'mascot fills a lone wide row');
      }
      for (const a of await preview.locator('.post-nav a').all()) {
        await a.click();
        assert.equal(
          pathHash(),
          '/about/components/post-footer',
          'sample links stay on the preview',
        );
      }
      await page.keyboard.press('Tab');
      const first = both.locator('a.prev');
      await first.focus();
      assert.notEqual(
        await first.evaluate((el) => getComputedStyle(el).boxShadow),
        'none',
        'adjacent article links have a visible keyboard focus',
      );
      await page.keyboard.press('Enter');
      assert.equal(
        pathHash(),
        '/about/components/post-footer',
        'keyboard activation keeps samples local',
      );
      if (width < 640) {
        assert.equal(await first.evaluate((el) => getComputedStyle(el).transitionDuration), '0s');
      }
    },
    // Temporary content stresses wrapping without writing articles or changing fixture data.
    async stress(preview) {
      await preview
        .locator('[data-showcase-sample="both"] .post-nav-title')
        .evaluateAll((titles) => {
          for (const t of titles) t.textContent = 'LongTitleWithoutSpaces'.repeat(15);
        });
    },
    stressLabel: 'post-footer-long-titles',
    passSuffix: 'card/detail, single/empty neighbors, sample links, focus and long titles',
  });
}

async function openModal(page: Page, trigger: Locator, assertFocus = false) {
  await trigger.click();
  const dialog = page.getByRole('dialog');
  await dialog.waitFor();
  if (assertFocus) {
    await page.waitForFunction(() =>
      document.activeElement?.matches('[data-ygg-modal-panel][data-ygg-modal-open="true"]'),
    );
  }
  return dialog;
}

async function expectEscapeReturnsFocus(page: Page, dialog: Locator, label: string) {
  await page.keyboard.press('Escape');
  await waitHidden(dialog);
  await page.waitForFunction((t) => document.activeElement?.textContent?.includes(t), label);
}

async function resetModal(dialog: Locator) {
  await btn(dialog, '恢复默认').click();
  await waitHidden(dialog);
}

async function fillCommentAuthor(form: Locator) {
  await form.getByPlaceholder('昵称', { exact: true }).fill('图鉴访客');
  await form.getByPlaceholder('邮箱（不公开）').fill('showcase@example.test');
}

async function usageExamples(page: Page) {
  stage = 'usage';
  const code = page.locator('#usage pre code');

  await goto(page, '/about/components/checkbox');
  assert.match(await code.textContent() ?? '', /let checked = false/);
  await page.locator('#preview [role="tab"]').nth(2).click();
  const dangerSnippet = await code.textContent();
  assert.match(dangerSnippet ?? '', /let checked = true/);
  assert.match(dangerSnippet ?? '', /let danger = true/);
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  await page.locator('[data-showcase-copy]').click();
  await page.getByRole('button', { name: '已复制' }).waitFor();
  assert.equal(await page.evaluate(() => navigator.clipboard.readText()), dangerSnippet);
  await page.locator('.showcase-reset').click();
  assert.match(await code.textContent() ?? '', /let danger = false/);

  await goto(page, '/about/components/alert-box');
  await page.locator('#preview [role="tab"]').nth(1).click();
  await page.getByPlaceholder('输入自定义提示文案…').fill('不要把 <标签> 当成 HTML');
  assert.match(await code.textContent() ?? '', /data-tone="danger" role="alert"/);
  assert.match(await code.textContent() ?? '', /\{\{ "不要把 <标签> 当成 HTML" \}\}/);
  assert.equal(await code.locator('标签').count(), 0);
  await page.locator('.showcase-reset').click();
  assert.match(await code.textContent() ?? '', /data-tone="success" role="status"/);
  pass('复选框与提示框的示例同步状态，复制和重置使用新示例');
}

async function interactions(page: Page, onlyModalResets = false) {
  stage = 'interactions';

  await goto(page, '/about/components/asset-picker-modal');
  const pickerTrigger = btn(page, '打开素材选择弹窗');
  let dialog = await openModal(page, pickerTrigger, true);
  await dialog.getByRole('checkbox', { name: '纸面与陶土.webp' }).click();
  await btn(dialog, '下一页').click();
  await dialog.getByRole('checkbox', { name: '叠放的卡片.webp' }).click();
  await btn(dialog, '插入 2 张').click();
  await waitHidden(dialog);
  await page.locator('.showcase-demo-result').getByText('已确认').waitFor();
  await page.locator('.showcase-reset').click();
  await waitHidden(page.locator('.showcase-demo-result'));
  dialog = await openModal(page, pickerTrigger, true);
  await dialog.getByPlaceholder('文件名或替代文本').fill('网格');
  await tab(dialog, '单选').click();
  await resetModal(dialog);
  assert.equal(await page.locator('.showcase-picker-panel input[type="search"]').inputValue(), '');
  assert.equal(await tab(page, '多选').getAttribute('aria-selected'), 'true');
  await page.getByText('已选 2 张').waitFor();
  assert.equal(await page.locator('.showcase-demo-result').count(), 0);
  dialog = await openModal(page, pickerTrigger);
  await dialog.getByText('可以多选，插入顺序与勾选顺序一致').waitFor();
  await expectEscapeReturnsFocus(page, dialog, '打开素材选择弹窗');
  pass('asset picker ordered selection, in-dialog reset, and Escape');

  await goto(page, '/about/components/asset-upload-modal');
  await btn(page, '空状态').click();
  await page.getByText('加入示例文件').waitFor();
  await btn(page, '代表状态').click();
  await page.getByText('封面.webp').waitFor();
  await btn(page, '重试').click();
  await waitHidden(btn(page, '重试'));
  await btn(page, '代表状态').click();
  await btn(page, '移除').click();
  assert.equal(await page.getByText('超大原图.png').count(), 0);
  await page.locator('.showcase-reset').click();
  await page.getByText('超大原图.png').waitFor();
  const uploadTrigger = btn(page, '打开上传弹窗');
  dialog = await openModal(page, uploadTrigger, true);
  await btn(dialog, /加入示例文件/).click();
  await dialog.getByText('示例文件-5.webp').waitFor();
  await resetModal(dialog);
  assert.equal(await page.getByText('示例文件-5.webp').count(), 0);
  await page.getByText('超大原图.png').waitFor();
  dialog = await openModal(page, uploadTrigger);
  await btn(dialog, '重试').click();
  await page.waitForTimeout(200);
  await resetModal(dialog);
  await page.waitForTimeout(550);
  const failedRow = page.getByText('超大原图.png').locator('xpath=../..');
  await failedRow.getByText('大小超过 5MB 限制').waitFor();
  await btn(failedRow, '重试').waitFor();
  dialog = await openModal(page, uploadTrigger);
  await expectEscapeReturnsFocus(page, dialog, '打开上传弹窗');
  pass('upload states, in-dialog reset, stale retry cancellation, and Escape');
  if (onlyModalResets) return;

  await goto(page, '/about/components/code-runner');
  await btn(page, '播放示例').click();
  await page.getByText('输出示例', { exact: true }).waitFor();
  await tab(page, '错误输出').click();
  await btn(page, '播放示例').click();
  await page.locator('.showcase-reset').click();
  pass('runner sample output and reset');

  await goto(page, '/about/components/comment-list');
  await btn(page, '空列表').click();
  await page.getByText('暂无评论').waitFor();
  await btn(page, '评论与待审核').click();
  await page.getByText('这条样例评论正在等待审核').waitFor();
  await btn(page, '回复 青禾 的评论').first().click();
  await page.getByRole('form', { name: '回复评论' }).locator('.ProseMirror').waitFor();
  await btn(page, '收起回复').first().click();
  await waitHidden(page.getByRole('form', { name: '回复评论' }));
  pass('comment list states');

  await goto(page, '/about/components/comment-item');
  await btn(page, '展开回复与草稿').click();
  const itemReply = page.getByRole('form', { name: '回复评论' });
  await itemReply.locator('.ProseMirror').fill('预览中的回复草稿');
  await btn(itemReply, '取消').click();
  await btn(page, '回复 青禾 的评论').first().click();
  await itemReply.getByText('预览中的回复草稿').waitFor();
  pass('comment item reply mode and draft');

  await goto(page, '/about/components/comment-card-shell');
  const shellReply = btn(page, '回复 青禾 的评论').first();
  await shellReply.click();
  const slot = page.getByText('children 插槽生效中：可挂载回复表单或快捷操作栏。');
  await slot.waitFor();
  await shellReply.click();
  await waitHidden(slot);
  pass('comment card shell slot and collapse');

  await goto(page, '/about/components/comment-form');
  const form = page.getByRole('form', { name: '发表评论' });
  await btn(form, '发表', true).click();
  await form.getByRole('alert').getByText('请填写评论内容').waitFor();
  await fillCommentAuthor(form);
  await form.locator('.ProseMirror').fill('这是一条本地演示评论。');
  await btn(form, '发表', true).click();
  await page.getByText('已加入本地演示列表').waitFor();
  await page.getByText('这是一条本地演示评论').waitFor();
  await page.locator('.comment.is-pending').getByText('审核中').waitFor();
  await page.locator('.showcase-reset').click();
  assert.equal(await page.getByText('这是一条本地演示评论').count(), 0);
  pass('comment form local submit and reset');

  await goto(page, '/about/components/comment-section');
  const commentCount = page.locator('.comment-count');
  const initialCount = Number(await commentCount.textContent());
  const replyBtn = btn(page, '回复 青禾 的评论').first();
  await replyBtn.click();
  const reply = page.getByRole('form', { name: '回复评论' });
  await reply.locator('.ProseMirror').fill('本地回复草稿');
  await btn(reply, '取消').click();
  await replyBtn.click();
  await reply.locator('.ProseMirror').getByText('本地回复草稿').waitFor();
  await fillCommentAuthor(reply);
  await btn(reply, '回复', true).click();
  await page.getByText('本地回复草稿').waitFor();
  assert.equal(Number(await commentCount.textContent()), initialCount + 1);
  pass('comment reply draft survives cancel and submits locally');

  await goto(page, '/about/components/post-content');
  const content = page.locator('[data-showcase-preview="post-content"] .post-content');
  const original = await content.textContent();
  await btn(page, '切换文章样例').click();
  assert.notEqual(await content.textContent(), original);
  pass('article content switches inside preview');

  await goto(page, '/about/components/post-toc');
  await page.locator('#showcase-post-toc-scroll-detail').evaluate((el) => {
    el.style.height = '180px';
  });
  await page.locator('[data-showcase-preview="post-toc"] .toc-sidebar a').last().click();
  assert.equal(await page.evaluate(() => location.hash), '', 'preview TOC changed the page hash');
  await page.waitForFunction(
    () => (document.querySelector('#showcase-post-toc-scroll-detail')?.scrollTop ?? 0) > 0,
    null,
    { timeout: 5000 },
  );
  pass('post TOC navigates inside its own scroll area');

  await goto(page, '/about/components/lightbox');
  await page.locator('.showcase-browser-lightbox-grid img').first().click();
  await page.locator('.lightbox-overlay').waitFor();
  await btn(page, '下一张').click();
  await page.getByText('2 / 3').waitFor();
  await btn(page, '上一张').click();
  await page.getByText('1 / 3').waitFor();
  for (const name of ['放大', '向右旋转', '向左旋转']) await btn(page, name).click();
  // 灯箱工具栏压在页头导航上：关闭后指针若留在友链等站内链接上，Chromium 补发的 pointerover
  // 可能触发其它页面的悬停预取。先把指针移到页边空白处。
  await page.mouse.move(1, 500);
  await page.keyboard.press('Escape');
  await waitHidden(page.locator('.lightbox-overlay'));
  pass('lightbox open, zoom, rotate and Escape');

  await goto(page, '/about/components/tiptap-editor');
  await page.locator('.showcase-browser-host--tiptap .ProseMirror').waitFor();
  await page.locator('.tiptap-toggle-btn').click();
  const source = page.locator('.tiptap-source-textarea');
  await source.waitFor({ state: 'visible' });
  await source.fill(`${await source.inputValue()}\n\n图鉴源码切换成功。`);
  await page.locator('.tiptap-toggle-btn').click();
  await page.getByText('图鉴源码切换成功').waitFor();
  pass('Tiptap edits round-trip through Markdown source mode');

  await goto(page, '/about/components/code-mirror-editor');
  await page.locator('.showcase-browser-host--code .cm-editor').waitFor();
  await Promise.all([
    page.waitForResponse((r) => /\/codemirror\/chunks\/rust\./.test(r.url()) && r.ok()),
    page.locator('.showcase-browser-toolbar select').selectOption('rust'),
  ]);
  const cmContent = page.locator('.showcase-browser-host--code .cm-content');
  await cmContent.locator('.cm-line span').first().waitFor();
  await cmContent.click();
  const selectAllKey = process.platform === 'darwin' ? 'Meta+a' : 'Control+a';
  await page.keyboard.press(selectAllKey);
  await page.keyboard.type('fn demo() {');
  await page.keyboard.press('Enter');
  await page.keyboard.type('let x = 1;');
  await page.keyboard.press('Tab');
  assert(
    await cmContent.evaluate((el) => el === document.activeElement || el.contains(document.activeElement)),
    'CodeMirror 按 Tab 后焦点应留在编辑器内',
  );
  const readCode = () =>
    page.evaluate(() => {
      const host = document.querySelector<HTMLElement>('.showcase-browser-host--code')!;
      const reg = (
        window as Window & {
          CodeMirrorEditor?: { _instances: Map<HTMLElement, { getValue(): string }> };
        }
      ).CodeMirrorEditor;
      return reg?._instances.get(host)?.getValue() ?? '';
    });
  assert.equal(
    await readCode(),
    'fn demo() {\n        let x = 1;\n}',
    'CodeMirror Rust 回车自动 4 空格缩进且 Tab 加一级缩进',
  );
  await page.keyboard.press('Shift+Tab');
  assert.equal(await readCode(), 'fn demo() {\n    let x = 1;\n}', 'CodeMirror Shift+Tab 应反缩进一级');
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+Enter' : 'Control+Enter');
  await page.getByText('不会执行代码').waitFor();
  pass('CodeMirror language, edit, auto-indent, Tab/Shift+Tab and local shortcut');

  await goto(page, '/about/components/xterm-terminal');
  await btn(page, '播放 / 重放').click();
  await btn(page, '暂停').click();
  await page.getByText('已暂停').waitFor();
  await btn(page, '清屏').click();
  await page.getByText('已清屏').waitFor();
  pass('xterm replay, pause and clear');
}

async function mermaidLightbox(page: Page) {
  const cases = [
    { name: 'desktop-light', width: 1440, height: 1000, theme: 'light', motion: 'no-preference' },
    { name: 'mobile-dark', width: 390, height: 844, theme: 'dark', motion: 'no-preference' },
    { name: 'desktop-reduced', width: 1440, height: 1000, theme: 'light', motion: 'reduce' },
  ] as const;
  const content = '[data-showcase-preview="post-content"] .post-content';
  const diagram = `${content} figure.mermaid-diagram`;
  const overlay = page.locator('.lightbox-overlay');
  const media = overlay.locator('svg.lightbox-diagram');
  const close = async () => {
    // 避免关闭后的指针落在页头链接上触发无关预取。
    await page.mouse.move(1, 500);
    await page.keyboard.press('Escape');
    await waitDetached(overlay);
  };
  const assertSingleChrome = async () => {
    assert.equal(await btn(overlay, '下一张', true).count(), 0);
    await assertCounts(overlay, [
      ['.lightbox-thumbs', 0],
      ['.lightbox-counter:visible', 0],
    ]);
  };
  const openDiagram = async (theme: 'light' | 'dark') => {
    await page.locator(diagram).click();
    await media.waitFor();
    await page.waitForTimeout(400);
    assert.equal(await media.getAttribute('viewBox'), '0 0 480 160');
    assert.match((await media.getAttribute('id')) || '', new RegExp(`-${theme}-diagram$`));
    assert.equal(await media.locator('foreignObject').count(), 3);
    await assertSingleChrome();
    assert.equal(await btn(overlay, '上一张', true).count(), 0);
    await link(overlay, '下载 SVG', true).waitFor();
    await btn(overlay, '向右旋转', true).waitFor();
  };
  const spaReenter = async (theme: 'light' | 'dark', shot?: string) => {
    await push(page, '/about/components/post-content');
    await page.locator(diagram).waitFor();
    await openDiagram(theme);
    if (shot) await capture(page, shot);
    await close();
  };

  for (const item of cases) {
    stage = `mermaid-lightbox-${item.name}`;
    try {
      await setView(page, { width: item.width, height: item.height }, item.theme, item.motion);
      // 同源写入实际主题偏好，再整页加载；不能仅依赖系统配色。
      await page.evaluate((t) => localStorage.setItem('yggdrasil-theme', t), item.theme);
      await goto(page, '/about/components/post-content');
      assert.equal(
        await page.locator('html').evaluate((el) => el.classList.contains('dark')),
        item.theme === 'dark',
      );
      await openDiagram(item.theme);
      const initial = await media.evaluate((s) => s.style.transform);
      await page.keyboard.press('+');
      await page.waitForTimeout(250);
      assert.notEqual(await media.evaluate((s) => s.style.transform), initial);
      await btn(overlay, '向右旋转', true).click();
      await page.waitForTimeout(250);
      assert.match(await media.evaluate((s) => s.style.transform), /rotate\(90deg\)/);
      await capture(page, `mermaid-lightbox-${item.name}-rotated`);
      await close();
      assert.notEqual(await page.locator(diagram).evaluate((n) => n.style.visibility), 'hidden');

      await openDiagram(item.theme);
      // 仅为触发真实 owner 卸载而越过模态遮挡，不模拟清理函数。
      await btn(page, '切换文章样例', true).evaluate((b) => (b as HTMLButtonElement).click());
      await waitDetached(overlay);
      await page.locator(content).filter({ hasText: '雨停之后' }).waitFor();
      await openDiagram(item.theme);
      await close();

      assert.equal(await page.locator(`${content} img`).count(), 1, '正文图集仅含原有本地图片');
      await page.locator(`${content} img`).click();
      await overlay.locator('img.lightbox-img').waitFor();
      await page.waitForTimeout(400);
      await assertSingleChrome();
      assert.equal(await overlay.locator('svg.lightbox-diagram').count(), 0);
      await close();

      // 整页加载清掉正文入口，再验证首次 SPA 进入及导航后的重新绑定。
      await goto(page, '/search');
      await spaReenter(item.theme, `mermaid-lightbox-${item.name}-spa`);
      await push(page, '/search');
      await waitDetached(page.locator('.showcase-detail'));
      await spaReenter(item.theme);

      assertNetworkDelta();
      assert.deepEqual(report.blockedBusinessRequests, []);
      assert.deepEqual(report.pageErrors, []);
      pass(`流程图统一灯箱：${item.name}，直开、交互、owner 清理与 SPA 重入`);
    } catch (error) {
      await capture(page, `mermaid-lightbox-${item.name}-failure`).catch(() => {});
      throw error;
    }
  }
}

async function lifecycle(page: Page) {
  stage = 'lifecycle';
  for (const [slug, global] of [
    ['tiptap-editor', 'TiptapEditor'],
    ['code-mirror-editor', 'CodeMirrorEditor'],
    ['xterm-terminal', 'XtermTerminal'],
  ] as const) {
    for (let cycle = 0; cycle < 5; cycle++) {
      await push(page, `/about/components/${slug}`);
      await realPreview(page, slug);
      assert.equal(
        await page.evaluate((n) => (window as ScriptWindow)[n]._instances.size, global),
        1,
        `${slug} should own one instance`,
      );
      const crossDocument = await page.evaluate((n) => {
        const documentMode = document.documentElement.dataset.documentRoutes
          ?.split(/\s+/)
          .includes('/about/components/*');
        if (documentMode) {
          window.addEventListener(
            'pagehide',
            (event) => {
              const remaining = (window as ScriptWindow)[n]?._instances.size ?? 0;
              sessionStorage.setItem(
                'showcase-regression-instances',
                event.persisted ? '缓存' : String(remaining),
              );
            },
            { once: true },
          );
        }
        return documentMode;
      }, global);
      await push(page, '/search');
      await page.waitForFunction(
        (n) => ((window as ScriptWindow)[n]?._instances.size ?? 0) === 0,
        global,
      );
      if (crossDocument) {
        const remaining = await page.evaluate(() =>
          sessionStorage.getItem('showcase-regression-instances'),
        );
        assert.equal(remaining, '0');
      }
    }
  }
  pass('browser instances return to zero after five navigation round trips each');
  await push(page, '/about/components/lightbox');
  await page.locator('.showcase-browser-lightbox-grid img').first().click();
  await page.locator('.lightbox-overlay').waitFor();
  await push(page, '/search');
  await waitHidden(page.locator('.lightbox-overlay'));
  pass('leaving lightbox preview closes only its overlay');
}

async function streamingCatalog(browser: Browser) {
  stage = 'streaming-catalog';
  await withMonitoredPage(
    browser,
    {
      viewport: { width: 1440, height: 1000 },
      // 每帧记录卡片相对网格的位置与宽度：边下载边绘制时，已经画出来的卡片不应再移动，
      // 水合后瀑布流脚本接管也不应再挪。
      initScript: () => {
        const seen = new Map<Element, string>();
        const moves: string[] = [];
        (window as ScriptWindow).__catalogMoves = moves;
        const sample = () => {
          const grid = document.querySelector('.showcase-grid');
          if (grid) {
            const origin = grid.getBoundingClientRect();
            for (const card of grid.querySelectorAll(':scope > .showcase-card')) {
              const box = card.getBoundingClientRect();
              const place = `${Math.round(box.left - origin.left)},${Math.round(box.top - origin.top)},${Math.round(box.width)}`;
              const before = seen.get(card);
              if (before !== undefined && before !== place)
                moves.push(`${card.id} ${before} → ${place}`);
              seen.set(card, place);
            }
          }
          requestAnimationFrame(sample);
        };
        requestAnimationFrame(sample);
      },
    },
    async ({ context, page }) => {
      // 放慢 CPU，让解析跨过多次绘制，复现首屏只画出部分卡片的状态。
      const cdp = await context.newCDPSession(page);
      await cdp.send('Emulation.setCPUThrottlingRate', { rate: 6 });
      await goto(page, '/about/components');
      await page.waitForTimeout(1000);
      assert.deepEqual(
        (await page.evaluate(() => (window as ScriptWindow).__catalogMoves)).slice(0, 5),
        [],
        'catalog cards move while the page streams in',
      );
      pass('catalog cards keep their place while the document streams in');
    },
  );
}

async function failureAndLateLoad(browser: Browser) {
  stage = 'library-retry';
  await withMonitoredPage(browser, {}, async ({ page }) => {
    let first = true;
    await page.route('**/codemirror/editor-module.js*', (route) => {
      if (!first) return route.continue();
      first = false;
      return route.abort();
    });
    await goto(page, '/about/components/code-mirror-editor');
    await btn(page, '重新加载').click();
    await realPreview(page, 'code-mirror-editor');
    pass('browser library failure can retry');
  });

  stage = 'late-library';
  await withMonitoredPage(browser, {}, async ({ page }) => {
    const { promise: started, resolve: requested } = Promise.withResolvers<void>();
    await page.route('**/xterm/terminal.js*', async (route) => {
      requested();
      await new Promise((r) => setTimeout(r, 1200));
      await route.continue().catch(() => {});
    });
    await goto(page, '/about/components/xterm-terminal');
    await started;
    await push(page, '/search');
    await page.waitForTimeout(1500);
    assert.equal(
      await page.evaluate(() => (window as ScriptWindow).XtermTerminal?._instances.size || 0),
      0,
    );
    pass('late library result cannot revive an unmounted preview');
  });
}

const FOCUSED_MODES: Record<string, [run: (page: Page) => Promise<void>, passMessage: string]> = {
  usage: [usageExamples, '用法示例预览无业务请求、评论存储变化或浏览器错误'],
  'mermaid-lightbox': [mermaidLightbox, '流程图聚焦回归无业务请求、评论存储变化或浏览器错误'],
  'post-header': [
    postHeader,
    'focused header checks have no business requests, storage changes or browser errors',
  ],
  'post-footer': [
    postFooter,
    'focused footer checks have no business requests, storage changes or browser errors',
  ],
  'modal-reset': [
    (page) => interactions(page, true),
    'focused modal resets have no business requests or storage changes',
  ],
};

async function main() {
  const browser = await launchBrowser({ sandbox: false });
  try {
    await withMonitoredPage(
      browser,
      {
        viewport: { width: 1440, height: 1000 },
        colorScheme: 'light',
        reducedMotion: 'no-preference',
      },
      async ({ page }) => {
        await goto(page, '/about');
        await page.waitForTimeout(400);
        baselineReads = new Map();
        for (const r of report.apiRequests.filter((req) => req.stage === 'baseline')) {
          const ep = `${r.method} ${r.path}`;
          baselineReads.set(ep, (baselineReads.get(ep) || 0) + 1);
        }
        const storageBefore = await commentStorage(page);
        const focused = process.env.SHOWCASE_ONLY && FOCUSED_MODES[process.env.SHOWCASE_ONLY];
        if (focused) {
          await focused[0](page);
          await assertCleanRun(page, storageBefore, focused[1]);
          return;
        }
        await catalog(page);
        await streamingCatalog(browser);
        await removedLayoutDetails(page);
        await details(
          page,
          { width: 1440, height: 1000 },
          'light',
          'no-preference',
          'desktop-light',
        );
        await details(page, { width: 390, height: 844 }, 'dark', 'reduce', 'mobile-dark');
        await setView(page, { width: 1440, height: 1000 }, 'light', 'no-preference');
        await usageExamples(page);
        await interactions(page);
        await lifecycle(page);
        await mermaidLightbox(page);
        await failureAndLateLoad(browser);
        await assertCleanRun(
          page,
          storageBefore,
          'no new business requests, comment storage changes, or page errors',
        );
      },
    );
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    report.failure = { stage, message };
    console.error('FAIL', stage, message);
    throw error;
  } finally {
    fs.writeFileSync(path.join(ARTIFACTS, 'report.json'), JSON.stringify(report, null, 2));
    console.log('ARTIFACTS', ARTIFACTS);
    await browser.close();
  }
}

runCli(main);
