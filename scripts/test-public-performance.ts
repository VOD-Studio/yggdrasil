#!/usr/bin/env bun
// Owns a disposable database and two local application processes. Never uses a production URL.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import type { Browser, Page, Route } from 'playwright';
import { chromium, runCli, waitHydrated, waitPageReady, watchPage, withPage } from './lib/pw.ts';
import {
  EnvGuard,
  freePort,
  ROOT,
  runPsql,
  startAppServer,
  startPostgres,
  waitFor,
} from './lib/test-env.ts';

type CodeMirrorWindow = typeof window & {
  CodeMirrorEditor: { _instances: ReadonlyMap<unknown, unknown> };
};
const serverBin = path.resolve(
  process.env.PUBLIC_TEST_SERVER || path.join(ROOT, 'target/debug/yggdrasil'),
);
const siteRoot = path.resolve(process.env.PUBLIC_TEST_SITE || path.join(ROOT, 'target/site'));
const artifacts = path.join(ROOT, 'target/regressions', `${Date.now()}-public-performance`);
const adminSession = '530c6daf-55ef-406f-8434-e8a779a41de0';
const githubFixture = 'https://github.com/reader-test/fixture';
fs.mkdirSync(artifacts, { recursive: true });
const guard = new EnvGuard('ygg-public-perf-');

interface ReadResult {
  status: number;
  headers: Record<string, string>;
  body: string;
}
const until = (check: () => Promise<boolean>, msg: string, timeoutMs = 20000) =>
  waitFor(check, msg, { timeoutMs, intervalMs: 100 });
const hydrated = (page: Page) => waitHydrated(page, { timeout: 60000 });

async function read(base: string, route: string, options: RequestInit = {}): Promise<ReadResult> {
  const response = await fetch(base + route, { redirect: 'manual', ...options });
  return {
    status: response.status,
    headers: Object.fromEntries(response.headers),
    body: await response.text(),
  };
}

async function hit(base: string, route: string): Promise<ReadResult> {
  let result: ReadResult | undefined;
  await until(async () => {
    result = await read(base, route);
    return result.headers['x-ssr-cache'] === 'HIT';
  }, 'HTML never entered cache');
  return result!;
}

async function apiPost(base: string, endpoint: string, payload: object, auth = true) {
  const res = await read(base, `/api/${endpoint}`, {
    method: 'POST',
    headers: {
      ...(auth ? { Cookie: `session=${adminSession}` } : {}),
      Origin: base,
      'Content-Type': 'application/json',
    },
    body: JSON.stringify(payload),
  });
  assert.equal(res.status, 200, res.body);
  return JSON.parse(res.body);
}

async function verifyHome(page: Page, base: string) {
  const log = watchPage(page, { base });
  const response = await page.goto(`${base}/`);
  assert(response);
  assert(response.ok());
  const source = await response.text();
  const slugs = ['recent-test-01', 'recent-test-02', 'recent-test-03', 'recent-test-04'];
  const scripts = source.match(/<script\b[^>]*>[\s\S]*?<\/script>/g)?.join('\n') ?? '';
  assert(!scripts.includes('recent-test-'));
  assert(!scripts.includes(githubFixture));
  assert(!source.includes('HOME_NOTE_BODY_FIXTURE'));
  assert(!source.includes('__RESOLVED_RESOURCES'));

  await waitPageReady(page);
  assert.deepEqual(log.wasm, []);
  assert(!log.requests.some((url) => url.startsWith('/api/')));
  const recentLinks = page.locator('.home-corner-notes a');
  const links = slugs.map((slug) => `/notes/${slug}`);
  const ssrLinks = await page.evaluate((html) => {
    const doc = new DOMParser().parseFromString(html, 'text/html');
    return Array.from(doc.querySelectorAll('.home-corner-notes a'), (a) => a.getAttribute('href'));
  }, source);
  assert.deepEqual(ssrLinks, links);
  assert.deepEqual(
    await recentLinks.evaluateAll((nodes) => nodes.map((a) => a.getAttribute('href'))),
    links,
  );

  for (const { from, selector } of [
    { from: '/notes', selector: 'header a[href="/"]' },
    { from: '/login', selector: 'a.auth-home' },
  ]) {
    await page.goto(base + from);
    await waitPageReady(page);
    const previousRequests = log.requests.length;
    const landing = page.waitForResponse(
      (response) => response.url() === `${base}/` && response.request().isNavigationRequest(),
    );
    await page.locator(selector).first().click();
    assert((await landing).ok(), '应直接收到首页 HTML');
    await waitPageReady(page);
    await recentLinks.first().waitFor();
    await page.locator('footer a[aria-label="GitHub"]').waitFor();
    assert(!log.requests.slice(previousRequests).some((url) => url.startsWith('/api/')));
  }

  const search = page.locator('.home-search input');
  const searchRequests = log.requests.length;
  const searchWasm = log.wasm.length;
  const searchUrl = `${base}/search?q=${encodeURIComponent('归档文章')}`;
  const searchDocument = page.waitForResponse(
    (res) => res.url() === searchUrl && res.request().isNavigationRequest(),
  );
  await search.fill('  归档文章  ');
  await search.press('Enter');
  assert((await (await searchDocument).text()).includes('id="search-result-0"'));
  await waitPageReady(page);
  assert.equal(await page.locator('#article-search').inputValue(), '归档文章');
  await page.locator('a.search-result').first().waitFor();
  assert.equal(log.wasm.length, searchWasm);
  assert(!log.requests.slice(searchRequests).some((url) => url.startsWith('/api/')));

  const requests = log.requests.length;
  const wasm = log.wasm.length;
  const missing = '/missing/perf-001?source=a%20b';
  assert.equal((await page.goto(base + missing))?.status(), 404);
  await waitPageReady(page);
  assert.equal(await page.locator('.not-found-path code').textContent(), missing);
  assert.equal(await page.locator('.not-found-row').count(), 3);
  assert.equal(await page.locator('.not-found-row').first().getAttribute('href'), '/post/perf-001');
  assert.equal(log.wasm.length, wasm);
  assert(!log.requests.slice(requests).some((url) => url.startsWith('/api/')));
  await page.getByRole('button', { name: '返回首页' }).click();
  await page.waitForURL(`${base}/`);
  await waitPageReady(page);
}

async function verifyChangelogDocument(page: Page, base: string) {
  const response = await page.goto(`${base}/changelog`);
  assert(response && response.ok());
  const source = await response.text();
  const fragments = '.changelog-intro-html, .changelog-items';
  const expected = await page.evaluate(
    ({ src, sel }) =>
      Array.from(
        new DOMParser().parseFromString(src, 'text/html').querySelectorAll(sel),
        (el) => el.textContent,
      ),
    { src: source, sel: fragments },
  );
  assert(expected.some((t) => t?.trim().length));
  const scripts = source.match(/<script\b[^>]*>[\s\S]*?<\/script>/g) ?? [];
  assert(
    scripts.every((body) => !body.includes('__RESOLVED_RESOURCES')),
    '更新日志应直接输出正文',
  );
  await page.locator('.changelog-nav[data-ready]').waitFor({ state: 'attached' });
  assert.deepEqual(await page.locator(fragments).allTextContents(), expected);

  await page.goto(`${base}/notes`);
  await hydrated(page);
  await page.locator('footer a[href="/changelog"]').click();
  await page.locator('.changelog-items').first().waitFor({ state: 'attached' });
  assert.equal(
    await page.evaluate(() => performance.getEntriesByType('navigation')[0].name),
    `${base}/changelog`,
  );
  assert.deepEqual(await page.locator(fragments).allTextContents(), expected);
}

async function verifyBeforeHydration(page: Page, base: string, mobile: boolean) {
  const wasm = Promise.withResolvers<void>();
  const hold = async (route: Route) => {
    await wasm.promise;
    await route.continue();
  };
  const notHydrated = () =>
    page.evaluate(() => document.documentElement.dataset.hydrated !== 'true');
  await page.route('**/*.wasm', hold);
  try {
    await page.goto(`${base}/notes/recent-test-01?book=1`, { waitUntil: 'domcontentloaded' });
    if (!mobile) {
      const rail = page.locator('#note-rail-toc');
      await page.waitForFunction(() =>
        document.getElementById('note-rail-toc')?.style.getPropertyValue('--toc-progress'),
      );
      const active = () =>
        rail.locator('a.active').evaluateAll((ls) => ls.map((a) => a.id || a.getAttribute('href')));
      const before = await active();
      assert(await notHydrated(), 'rail spy must start before hydration');
      wasm.resolve();
      await hydrated(page);
      assert.deepEqual(await active(), before, 'hydration keeps the rail state');
      return;
    }

    const menu = page.locator('#mobile-nav-menu');
    await page.getByRole('button', { name: '打开导航' }).click();
    await menu.waitFor({ state: 'visible' });
    await page.waitForFunction(() => document.activeElement?.closest('#mobile-nav-menu'));
    await page.waitForTimeout(500);
    await page.screenshot({ path: path.join(artifacts, 'mobile-menu-before-hydration.png') });
    assert.equal(
      await page.evaluate(() => getComputedStyle(document.documentElement).overflowY),
      'hidden',
      'an open sheet locks page scroll',
    );
    await page.keyboard.press('Escape');
    await menu.waitFor({ state: 'hidden' });

    const trigger = page.locator('#note-directory-trigger');
    const sheet = page.locator('#note-directory-sheet');
    await trigger.click();
    await sheet.waitFor({ state: 'visible' });
    await sheet.locator('a[href="#note-fixture-section"]').click();
    await sheet.waitFor({ state: 'hidden' });
    await trigger.click();
    await sheet.waitFor({ state: 'visible' });
    await sheet.locator('.sheet-handle').click();
    await sheet.waitFor({ state: 'hidden' });

    await trigger.click();
    await sheet.waitFor({ state: 'visible' });
    await page.waitForTimeout(500);
    await page.screenshot({ path: path.join(artifacts, 'mobile-note-sheet-before-hydration.png') });
    assert(await notHydrated(), 'sheet checks must run before hydration');
    wasm.resolve();
    await hydrated(page);
    assert(await sheet.isVisible(), 'hydration keeps the open sheet');
    await page.keyboard.press('Escape');
    await sheet.waitFor({ state: 'hidden' });
  } finally {
    wasm.resolve();
    await page.unroute('**/*.wasm', hold);
  }
}

async function verifyNoteHydration(page: Page, base: string, mobile: boolean) {
  const route = '/notes/recent-test-01';
  const marker = 'HOME_NOTE_BODY_FIXTURE';
  const response = await page.goto(base + route);
  assert(response && response.ok());
  assert.equal(
    (await response.text()).split(marker).length - 1,
    1,
    'The note body belongs in the document once',
  );
  await hydrated(page);
  const body = page.locator('#note-content');
  assert.match((await body.textContent()) ?? '', new RegExp(marker));
  await body.locator('#code-runner-1').scrollIntoViewIfNeeded();
  assert.equal((await body.locator('.cm-content').textContent())?.trim(), "print('note-runner')");
  if (mobile) {
    await page.locator('#note-directory-trigger').click();
    await page.locator('#note-directory-sheet a[href="#note-fixture-section"]').waitFor();
  }
  await page.goto(`${base}/`);
  await waitPageReady(page);
  await page.locator(`.home-corner-notes a[href="${route}"]`).click();
  await page.waitForURL(base + route);
  await body.getByText(marker).waitFor();
}

async function verifyCopyNavigation(page: Page, base: string, mobile: boolean) {
  const verifyButton = async (title: string) => {
    const buttons = page
      .locator('article')
      .filter({ has: page.getByRole('heading', { name: title, exact: true }) })
      .locator('.post-content pre > .copy-code');
    await buttons.first().waitFor({ state: 'attached' });
    assert.equal(await buttons.count(), 1);
  };
  const docUrl = () => page.evaluate(() => performance.getEntriesByType('navigation')[0]?.name);

  const post = `${base}/post/perf-002`;
  await page.goto(post);
  await waitPageReady(page);
  await verifyButton('归档文章 2');
  await page.locator('.post-nav a[href="/post/perf-003"]').click();
  await page.waitForURL(`${base}/post/perf-003`);
  await verifyButton('归档文章 3');
  assert.equal(await docUrl(), `${base}/post/perf-003`);

  const note = `${base}/notes/recent-test-02?book=1`;
  const nextNote = '/notes/recent-test-03?book=1';
  await page.goto(note);
  await hydrated(page);
  await verifyButton('最近笔记 2');
  if (mobile) await page.locator('#note-directory-trigger').click();
  await page
    .locator(mobile ? '#note-directory-sheet' : '.note-rail')
    .locator(`.note-directory-item[href="${nextNote}"]`)
    .click();
  await page.waitForURL(base + nextNote);
  await verifyButton('最近笔记 3');
  assert.equal(await docUrl(), note);
}

async function verifyCommentLifecycle(page: Page, base: string) {
  await page.clock.install();
  await page.route('https://cravatar.cn/**', (route) =>
    route.fulfill({ path: path.join(ROOT, 'public/images/samples/clay-circle.webp') }),
  );
  const route = '/post/perf-004';
  const response = await page.goto(base + route);
  assert(response?.ok());
  await waitPageReady(page);
  await page.locator('html').evaluate((html) => {
    html.dataset.commentRegressionDocument = 'original';
  });
  const comments = page.locator('.comment-list');
  const author = comments.getByRole('link', { name: '读者', exact: true });
  assert.equal(await author.getAttribute('href'), 'https://example.com/reader');

  const picture = comments.getByRole('img', { name: '评论配图', exact: true });
  await picture.evaluate((img: HTMLImageElement) => img.decode());
  await picture.click();
  await page.locator('.lightbox-img').waitFor();
  assert.equal(await page.locator('.lightbox-counter:visible').count(), 0, '头像不计入灯箱图集');
  await page.keyboard.press('Escape');
  await page.locator('.lightbox-overlay').waitFor({ state: 'detached' });

  const reply = comments.getByRole('button', { name: '回复 读者 的评论', exact: true });
  const form = comments.getByRole('form', { name: '回复评论' });
  const editor = form.getByRole('textbox', { name: '评论内容' });
  const draft = '收起后仍保留的回复';
  await reply.click();
  await editor.fill(draft);
  await form.getByRole('button', { name: '取消', exact: true }).click();
  await form.waitFor({ state: 'hidden' });
  await reply.click();
  await editor.getByText(draft, { exact: true }).waitFor();

  await form.getByLabel('昵称（必填）').fill('回归访客');
  await form.getByLabel('邮箱（必填，不公开）').fill('reply@example.com');
  const submitted = page.waitForResponse(
    (r) => new URL(r.url()).pathname === '/api/create_comment',
  );
  const checked = page.waitForResponse(
    (r) => new URL(r.url()).pathname === '/api/check_pending_status',
  );
  await form.getByRole('button', { name: '回复', exact: true }).click();
  const result = await (await submitted).json();
  assert.equal(result.success, true);
  assert.equal(result.depth, 1);
  const child = comments.locator('.comment.is-child').filter({ hasText: draft });
  await child.getByText('审核中', { exact: true }).waitFor();
  assert.deepEqual(await (await checked).json(), [{ id: result.comment_id, status: 'pending' }]);

  const approved = await apiPost(base, 'approve_comment', { id: result.comment_id });
  assert.equal(approved.success, true);
  await page.clock.fastForward(31_000);
  await child.getByRole('button', { name: '回复 回归访客 的评论', exact: true }).waitFor();
  assert.equal(await child.count(), 1);
  assert.equal(await child.getByText('审核中', { exact: true }).count(), 0);

  // 进入下一篇文章并核对旧文章的回复草稿和编辑器已离开当前文档。
  await reply.click();
  await editor.fill('离开文章时仍挂载的编辑器');
  await page.locator('.post-nav a[href="/post/perf-005"]').click();
  await page.waitForURL(`${base}/post/perf-005`);
  await page.getByText('还没有评论', { exact: false }).waitFor();
  assert.equal(await page.locator('.comment-list').getByText(draft).count(), 0);
  assert.notEqual(
    await page.locator('html').getAttribute('data-comment-regression-document'),
    'original',
  );
}

async function verifyArticleLayout(page: Page, base: string) {
  const response = await page.goto(`${base}/post/perf-004`);
  assert(response?.ok());
  await waitPageReady(page);
  const narrow = page.locator('#narrow-table');
  const narrowInsets = await narrow.evaluate((wrap) => {
    const outer = wrap.getBoundingClientRect();
    const table = wrap.querySelector('table')!.getBoundingClientRect();
    return [table.left - outer.left, outer.right - table.right];
  });
  assert(
    narrowInsets.every((inset) => inset >= 0.5 && inset <= 2),
    '窄表格的外框留在容器内',
  );

  const wide = page.locator('#wide-table');
  const firstCell = wide.locator('td').first();
  const firstWordFits = await firstCell.evaluate((cell) => {
    const word = document.createRange();
    word.setStart(cell.firstChild!, 0);
    word.setEnd(cell.firstChild!, 2);
    return word.getClientRects().length === 1;
  });
  assert(firstWordFits, '窄列中的两个汉字应留在同一行');
  await wide.hover();
  await page.mouse.wheel(800, 0);
  await page.waitForFunction(() => document.getElementById('wide-table')!.scrollLeft > 0);
  assert.equal(await page.evaluate(() => window.scrollX), 0, '横向滚动只移动表格');

  const details = page.locator('.post-content details');
  await details.locator('summary').click();
  const box = await details.evaluate((el) => {
    const block = el.querySelector('pre')!;
    const frame = el.getBoundingClientRect();
    const code = block.getBoundingClientRect();
    return {
      left: code.left - frame.left,
      right: frame.right - code.right,
      bottom: frame.bottom - code.bottom,
      radius: Number.parseFloat(getComputedStyle(block).borderTopLeftRadius),
    };
  });
  assert(box.left > 1 && Math.abs(box.left - box.right) < 1, '折叠块内缩左右对称');
  assert(box.bottom > 1, '代码块下留有折叠块的底部间距');
  assert(box.radius > 0, '折叠块内代码保留圆角');
}

async function verifyNoteStream(page: Page, base: string) {
  const marker = 'SHORT_MOMENT_BODY_FIXTURE';
  const response = await page.goto(`${base}/notes`);
  assert(response && response.ok());
  const source = await response.text();
  assert.equal(source.split(marker).length - 1, 19);
  for (const pat of [
    /<script[^>]+src="[^"]*yggdrasil-enhance\.js/g,
    /<script[^>]+src="[^"]*\/lightbox\/lightbox\.js/g,
    /<link[^>]+href="[^"]*\/lightbox\/lightbox\.css/g,
  ]) {
    assert.equal(source.match(pat)?.length, 1);
  }
  await hydrated(page);
  const moments = page.locator('.notes-stream .note-moment-body');
  await page.waitForFunction(
    () => document.querySelectorAll('.notes-stream .note-moment-body .copy-code').length === 19,
  );
  await page.getByRole('button', { name: '更早的记录' }).click();
  await page.waitForFunction(
    () => document.querySelectorAll('.notes-stream .note-moment-body .copy-code').length === 21,
  );
  assert.equal((await moments.allTextContents()).filter((b) => b.includes(marker)).length, 21);
  const kinds = page.locator('.notes-kinds');
  await kinds.getByRole('button', { name: /^主题笔记/ }).click();
  await moments.first().waitFor({ state: 'detached' });
  await kinds.getByRole('button', { name: /^全部/ }).click();
  await moments.first().getByText(marker).waitFor();

  const book = await page.goto(`${base}/notes/book/1`);
  assert(book && book.ok());
  const catalog = await book.text();
  assert(!catalog.includes(marker));
  assert(!catalog.includes('application/wasm'));
  await waitPageReady(page);
  assert.equal(await page.locator('.notebook-entry').count(), 20);
  const more = page.getByRole('button', { name: '加载更多' });
  const fragment = '**/api/notes/book/1/entries-html?page=2';
  await page.route(fragment, (route) => route.fulfill({ status: 503 }));
  await more.click();
  await page.getByText('没能加载更多笔记，再试一次。').waitFor();
  assert.equal(await page.locator('.notebook-entry').count(), 20);
  await page.unroute(fragment);
  const nextEntries = page.waitForResponse(fragment);
  await more.click();
  const next = await nextEntries;
  assert(next.ok());
  assert(!(await next.text()).includes('content_html'));
  await page.waitForFunction(() => document.querySelectorAll('.notebook-entry').length === 22);
  await more.waitFor({ state: 'detached' });
  assert.equal(await page.locator('.notebook-entry-number').last().textContent(), '22');
}

async function verifyNotebookCache(bases: string[]) {
  const name = '公开笔记本回归';
  for (const b of bases) assert((await read(b, '/notes')).body.includes(name));
  await apiPost(bases[0], 'archive_notebook', { id: 1, archived: true });
  assert(!(await read(bases[0], '/notes')).body.includes(name));
  await until(
    async () => !(await read(bases[1], '/notes')).body.includes(name),
    '远端笔记本缓存未失效',
  );
  for (const b of bases) {
    const p = await read(b, '/notes/book/1');
    assert(
      p.body.includes('笔记本不存在') &&
        !p.body.includes(name) &&
        !p.body.includes('SHORT_MOMENT_BODY_FIXTURE'),
    );
  }
}

async function verifyRecentNoteCache(bases: string[]) {
  const otherRoutes = ['/archives', '/post/perf-001'];
  const before = await Promise.all(
    bases.map((b) => Promise.all(['/', ...otherRoutes].map((r) => hit(b, r)))),
  );
  const title = '笔记发布缓存回归';
  const draft = await apiPost(bases[0], 'save_note', {
    draft: { id: 23, expected_version: 1, kind: 'moment', title, content_md: '工作稿正文' },
  });
  assert.equal(draft.version, 2);
  assert.equal(draft.published_version, null);
  for (let i = 0; i < bases.length; i++) {
    const home = await read(bases[i], '/');
    assert.equal(home.headers['x-ssr-cache'], 'HIT');
    assert.equal(home.headers['x-ssr-generation'], before[i][0].headers['x-ssr-generation']);
    assert(!home.body.includes(title));
  }
  for (const [index, action] of ['publish', 'unpublish'].entries()) {
    await apiPost(bases[0], 'act_on_note', { id: 23, expected_version: 2, action });
    await until(
      async () =>
        (await Promise.all(bases.map((b) => read(b, '/')))).every(
          (home, i) =>
            home.body.includes(title) === (action === 'publish') &&
            Number(home.headers['x-ssr-generation']) ===
              Number(before[i][0].headers['x-ssr-generation']) + index + 1,
        ),
      `Both home pages must reflect ${action}`,
    );
    await until(
      async () =>
        (await Promise.all(bases.map((b) => read(b, '/notes')))).every(
          (stats) =>
            stats.status === 200 &&
            stats.body.includes(`${action === 'publish' ? 23 : 22} 条 · 1 个笔记本`),
        ),
      `Both note statistics must reflect ${action}`,
    );
    for (let i = 0; i < bases.length; i++) {
      for (const [j, r] of otherRoutes.entries()) {
        const res = await read(bases[i], r);
        assert.equal(res.headers['x-ssr-generation'], before[i][j + 1].headers['x-ssr-generation']);
        if (i === 1) assert.equal(res.headers['x-ssr-cache'], 'HIT');
      }
    }
  }
}

async function verifyPostProtocols(base: string) {
  const reading = (await apiPost(base, 'get_public_post_by_slug', { slug: 'perf-151' }, false))
    .post;
  assert.match(reading.content_html, /NOT_FOR_PUBLIC_PAYLOAD/);
  assert(reading.word_count > 0 && reading.reading_time > 0);
  assert(!Object.hasOwn(reading, 'content_md'));
  const legacy = (await apiPost(base, 'get_post_by_slug', { slug: 'perf-151' }, false)).post;
  assert.match(legacy.content_md, /NOT_FOR_PUBLIC_PAYLOAD/);
  assert.equal(legacy.content_html, reading.content_html);
}

async function verifyLocalCacheWrite(browser: Browser, bases: string[]) {
  const route = '/post/perf-002';
  const before = await Promise.all(bases.map(async (b) => (await hit(b, route)).headers));
  await withPage(browser, { blockFonts: false, base: bases[0], adminSession }, async ({ page }) => {
    await page.goto(`${bases[0]}/login`);
    const edit = (status: 'published' | 'draft') =>
      page.evaluate(async (st) => {
        const r = await fetch('/api/update_post', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            post_id: 2,
            slug: 'perf-002',
            title: '浏览器更新文章',
            summary: '摘要',
            content_md: '更新后的正文',
            status: st,
            tags: ['标签甲'],
            cover_image: null,
          }),
        });
        return { status: r.status, result: await r.json() };
      }, status);
    const commentCount = () =>
      page.evaluate(
        async () =>
          (
            await (
              await fetch('/api/get_comments', {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ post_id: 2 }),
              })
            ).json()
          ).count,
      );
    assert.equal(await commentCount(), 1);
    const update = await edit('published');
    assert.equal(update.status, 200);
    assert.equal(update.result.success, true);
    await until(
      async () =>
        (await Promise.all(bases.map((b) => read(b, route)))).every((r) =>
          r.body.includes('浏览器更新文章'),
        ),
      'Local update was not visible on both instances',
    );
    const after = await Promise.all(bases.map(async (b) => (await hit(b, route)).headers));
    for (let i = 0; i < bases.length; i++) {
      assert.equal(Number(after[i]['x-ssr-generation']), Number(before[i]['x-ssr-generation']) + 1);
    }
    assert.equal(await commentCount(), 1);
    assert.equal((await edit('draft')).result.success, true);
    assert.equal(await commentCount(), 0, 'Unpublished post must lose cached public comments');
  });
}

async function main() {
  assert(fs.existsSync(serverBin), 'Run make regression-build first');
  const pg = await startPostgres(guard, {
    prefix: 'ygg-public-perf',
    dbName: 'ygg_mcp_test',
    hint: artifacts,
  });
  const sql = (text: string) => runPsql('ygg_mcp_test', text, pg.pgEnv);

  const bases: string[] = [];
  for (let i = 0; i < 2; i++) {
    const appPort = await freePort();
    const base = `http://127.0.0.1:${appPort}`;
    bases.push(base);
    const cwd = path.join(guard.runtime, `app-${i}`);
    fs.mkdirSync(path.join(cwd, 'uploads'), { recursive: true });
    await startAppServer(guard, {
      bin: serverBin,
      cwd,
      env: {
        ...pg.pgEnv,
        DATABASE_URL: pg.dbUrl('ygg_mcp_test'),
        IP: '127.0.0.1',
        PORT: String(appPort),
        APP_BASE_URL: base,
        COOKIE_SECURE: 'false',
        SSR_CACHE_SECS: i === 0 ? '2' : '60',
        LEPTOS_SITE_ROOT: siteRoot,
        MCP_TOKEN_ENC_KEY: '42'.repeat(32),
        ADMIN_USERNAME: '',
        ADMIN_PASSWORD: '',
        ADMIN_EMAIL: '',
        SYSINFO_SAMPLE_SECS: '5',
        RUST_LOG: 'info',
      },
      base,
      stdoutLog: path.join(artifacts, `server-${i}.log`),
      stderrLog: path.join(artifacts, `server-${i}-error.log`),
      label: `Server ${i}`,
      hint: artifacts,
      timeoutMs: 60000,
    });
  }

  const sessionHash = createHash('sha256').update(adminSession).digest('hex');
  await sql(`BEGIN;
INSERT INTO users(id,username,email,password_hash,role) VALUES(1,'reader-test','reader@test.invalid','unused','admin');
INSERT INTO sessions(user_id,token_hash,expires_at) VALUES(1,'${sessionHash}',NOW()+INTERVAL '1 hour');
INSERT INTO settings(key,value) VALUES ('site_github_url','${githubFixture}') ON CONFLICT (key) DO UPDATE SET value=EXCLUDED.value;
INSERT INTO posts(author_id,title,slug,summary,content_md,content_html,status,published_at,word_count,reading_time)
SELECT 1,'归档文章 '||g,'perf-'||lpad(g::text,3,'0'),'无需发送到归档的摘要',repeat('NOT_FOR_PUBLIC_PAYLOAD ',2000),
  CASE WHEN g=1 THEN repeat('<p>阅读页与评论懒加载回归正文。</p>',350) || '<pre data-runnable="true" data-lang="python" data-source="print(&#x27;runner-lazy&#x27;)"><code class="language-python">print(&#x27;runner-lazy&#x27;)</code></pre>'
  WHEN g IN (2,3) THEN '<pre><code class="language-text">文章代码 '||g||'</code></pre>'
  WHEN g=4 THEN '<div class="table-wrap" id="narrow-table"><table><tbody><tr><td>窄表格</td></tr></tbody></table></div>'
    || '<div class="table-wrap" id="wide-table"><table><thead><tr>' || repeat('<th>列</th>',16)
    || '</tr></thead><tbody><tr>' || repeat('<td>短词短词</td>',16) || '</tr></tbody></table></div>'
    || '<details><summary>展开代码</summary><pre><code>示例代码</code></pre></details>'
  WHEN g=150 THEN repeat('<p>同路由并发测试正文</p>',15000)
  WHEN g=151 THEN NULL ELSE '<p>文章正文</p>' END,
  'published',NOW()-g*INTERVAL '1 minute',CASE WHEN g=151 THEN 0 ELSE 300 END,CASE WHEN g=151 THEN 0 ELSE 2 END
FROM generate_series(1,151) g;
INSERT INTO tags(name) SELECT '索引回归 '||g FROM generate_series(1,20) g;
INSERT INTO tags(name) VALUES ('Rust');
INSERT INTO post_tags(post_id,tag_id)
SELECT p.id, t.id FROM posts p JOIN tags t ON t.id = ((p.id - 1) % 20) + 1;
INSERT INTO post_tags(post_id,tag_id)
SELECT p.id, t.id FROM posts p JOIN tags t ON t.name = 'Rust' WHERE p.slug = 'perf-001';
INSERT INTO comments(post_id,author_name,author_email,content_md,content_html,status)
VALUES (2,'读者','comment@test.invalid','公开评论','<p>公开评论</p>','approved');
INSERT INTO comments(post_id,author_name,author_email,author_url,content_md,content_html,status)
VALUES (4,'读者','comment@test.invalid','https://example.com/reader','公开评论',
        '<p>公开评论</p><img src="/images/samples/clay-circle.webp" alt="评论配图">','approved');
INSERT INTO notes(id,owner_id,slug,version,published_version,published_at)
SELECT g,1,'recent-test-'||lpad(g::text,2,'0'),1,CASE WHEN g<23 THEN 1 END,CASE WHEN g<23 THEN NOW()-g*INTERVAL '1 minute' END FROM generate_series(1,23) g;
INSERT INTO note_revisions(note_id,version,kind,title,content_md,content_html,toc_html,created_at)
SELECT g,1,CASE WHEN g=1 THEN 'topic' ELSE 'moment' END,'最近笔记 '||g,'正文',
  CASE WHEN g=1 THEN '<h2 id="note-fixture-section">笔记小节</h2><p>HOME_NOTE_BODY_FIXTURE</p><pre data-runnable="true" data-lang="python" data-source="print(&#x27;note-runner&#x27;)"><code class="language-python">print(&#x27;note-runner&#x27;)</code></pre>'
  ELSE '<p>SHORT_MOMENT_BODY_FIXTURE</p><pre><code class="language-text">示例</code></pre>' END,
  CASE WHEN g=1 THEN '<ul><li><a href="#note-fixture-section">笔记小节</a></li></ul>' ELSE '' END,
  NOW()-g*INTERVAL '1 millisecond' FROM generate_series(1,23) g;
INSERT INTO notebooks(id,owner_id,title,is_public) VALUES(1,1,'公开笔记本回归',TRUE);
INSERT INTO notebook_notes(notebook_id,note_id,position) SELECT 1,g,g FROM generate_series(1,23) g;
COMMIT;`);
  await verifyPostProtocols(bases[0]);
  const route = '/post/perf-001';
  await until(
    async () => (await read(bases[0], route)).body.includes('归档文章 1'),
    'Seed not visible',
  );
  const warm = await Promise.all(bases.map((b) => hit(b, route)));
  const cold = await Promise.all(
    Array.from({ length: 16 }, () => read(bases[0], '/post/perf-150')),
  );
  assert(cold.every((r) => r.status === 200));
  assert.equal(cold.filter((r) => r.headers['x-ssr-cache'] === 'MISS').length, 1);
  assert.equal(cold.filter((r) => r.headers['x-ssr-cache'] === 'HIT').length, 15);
  for (let i = 0; i < bases.length; i++) {
    assert(warm[i].headers.etag);
    const conditional = await read(bases[i], route, {
      headers: { 'If-None-Match': warm[i].headers.etag },
    });
    assert.equal(conditional.status, 304);
    assert.equal(conditional.body, '');
    const authenticated = await read(bases[i], route, { headers: { Cookie: 'theme=light' } });
    assert.equal(authenticated.headers['x-ssr-cache'], 'BYPASS');
    assert.equal(authenticated.headers['cache-control'], 'private, no-store');
    assert.equal((await read(bases[i], `${route}?preview=1`)).headers['x-ssr-cache'], 'BYPASS');
    assert.equal((await read(bases[i], '/notes')).headers['cache-control'], 'no-store');
    assert.equal((await read(bases[i], '/admin')).status, 302);
  }

  await Bun.sleep(2200);
  assert.equal((await read(bases[0], route)).headers['x-ssr-cache'], 'MISS', 'HTML TTL expires');
  await Promise.all(bases.map((b) => hit(b, route)));
  const beforeRollback = await read(bases[0], route);
  await sql("BEGIN; UPDATE posts SET title='回滚内容' WHERE slug='perf-001'; ROLLBACK;");
  const rolledBack = await read(bases[0], route);
  assert.equal(rolledBack.headers['x-ssr-generation'], beforeRollback.headers['x-ssr-generation']);
  assert(!rolledBack.body.includes('回滚内容'));

  await sql("UPDATE posts SET title='双机即时更新' WHERE slug='perf-001';");
  const committed = Date.now();
  await until(
    async () =>
      (await Promise.all(bases.map((b) => read(b, route)))).every((r) =>
        r.body.includes('双机即时更新'),
      ),
    'Two-node invalidation failed',
  );
  const invalidationMs = Date.now() - committed;
  assert(invalidationMs < 5000, `Notification was delayed ${invalidationMs} ms`);
  const waitListeners = (msg: string) =>
    until(
      async () =>
        Number(
          await sql(
            "SELECT count(*) FROM pg_stat_activity WHERE application_name='yggdrasil-cache-sync';",
          ),
        ) === 2,
      msg,
    );
  await waitListeners('Cache listeners not connected');
  const beforeDisconnect = await Promise.all(bases.map((b) => read(b, route)));
  await sql(
    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE application_name='yggdrasil-cache-sync';",
  );
  await until(
    async () =>
      (await Promise.all(bases.map((b) => read(b, route)))).every(
        (r, i) => r.headers['x-ssr-generation'] !== beforeDisconnect[i].headers['x-ssr-generation'],
      ),
    'Disconnect did not invalidate caches',
  );
  await Promise.all(bases.map((b) => hit(b, route)));
  await sql("UPDATE posts SET title='断线后更新' WHERE slug='perf-001';");
  assert(
    (await read(bases[1], route)).body.includes('双机即时更新'),
    'Second node must still have the 60-second cached snapshot while disconnected',
  );
  await until(
    async () =>
      (await Promise.all(bases.map((b) => read(b, route)))).every((r) =>
        r.body.includes('断线后更新'),
      ),
    'Reconnect lost committed update',
  );
  await waitListeners('Listeners did not reconnect');

  const browser = await chromium.launch({
    headless: true,
    proxy: { server: 'http://127.0.0.1:9', bypass: '127.0.0.1,localhost' },
  });
  guard.onCleanup(() => browser.close());
  const browserResults: {
    mobile: boolean;
    theme: 'light' | 'dark';
    archiveEntries: number;
    editorRequests: number;
    errors: string[];
  }[] = [];

  for (const mobile of [false, true]) {
    for (const theme of ['light', 'dark'] as const) {
      await withPage(
        browser,
        {
          blockFonts: false,
          viewport: mobile ? { width: 390, height: 844 } : { width: 1440, height: 900 },
          colorScheme: theme,
          hasTouch: mobile,
        },
        async ({ page }) => {
          const editorRequests: string[] = [];
          const codemirrorRequests: string[] = [];
          const codemirrorChunks: string[] = [];
          const execRequests: string[] = [];
          const errors: string[] = [];
          page.on('request', (req) => {
            const url = req.url();
            const pathname = new URL(url).pathname;
            if (/\/tiptap\/(?:comment|editor)\.js$/.test(pathname)) editorRequests.push(url);
            if (url.includes('/codemirror/editor-module.js')) codemirrorRequests.push(url);
            if (pathname.startsWith('/codemirror/chunks/')) codemirrorChunks.push(pathname);
            if (/\/api\/(start_exec|exec)/.test(url)) execRequests.push(url);
          });
          page.on('pageerror', (e) => errors.push(e.message));

          await page.goto(bases[0] + route);
          await waitPageReady(page);
          await page.waitForTimeout(500);
          assert.equal(editorRequests.length, 0, 'Offscreen comments must not download the editor');
          assert.equal(
            codemirrorRequests.length,
            0,
            'Below-fold runnable blocks must not download CodeMirror',
          );
          assert.equal(
            (await page.locator('#code-runner-1 pre code').textContent())!.trim(),
            "print('runner-lazy')",
            'Runnable source must be readable before activation',
          );
          assert.equal(
            await page.locator('.cm-editor').count(),
            0,
            'No CodeMirror instance before activation',
          );

          await page.locator('#code-runner-1').scrollIntoViewIfNeeded();
          await page
            .locator('#code-runner-1 .cm-editor')
            .waitFor({ state: 'visible', timeout: 30000 });
          assert.equal(
            codemirrorRequests.length,
            1,
            'CodeMirror must load exactly once on activation',
          );
          await until(
            async () => codemirrorChunks.some((f) => f.includes('/python.')),
            'Python parser must load when activating a Python snippet',
          );
          if (!mobile)
            await until(
              async () => codemirrorChunks.some((f) => f.includes('/vim.')),
              'Vim bindings must load when enabled',
            );
          assert.equal(
            codemirrorChunks.some((f) => f.includes('/vim.')),
            !mobile,
          );
          assert.ok(!codemirrorChunks.some((f) => /\/(go|rust|javascript|sql)\./.test(f)));
          assert.equal(
            await page.evaluate(
              () => (window as CodeMirrorWindow).CodeMirrorEditor._instances.size,
            ),
            1,
          );
          assert.equal(
            execRequests.length,
            0,
            'Entering the viewport must never trigger code execution',
          );
          await page.evaluate(() => window.scrollTo(0, 0));
          await page.waitForTimeout(300);
          assert.equal(
            await page.evaluate(
              () => (window as CodeMirrorWindow).CodeMirrorEditor._instances.size,
            ),
            1,
          );
          await page.screenshot({
            path: path.join(artifacts, `${mobile ? 'mobile' : 'desktop'}-${theme}-article.png`),
          });

          await page.getByRole('form', { name: '发表评论', exact: true }).scrollIntoViewIfNeeded();
          const editor = page.locator('.comment-editor-mount .ProseMirror');
          await editor.waitFor({ state: 'visible', timeout: 30000 });
          await editor.fill('评论草稿懒加载成功');
          assert.deepEqual(
            editorRequests.map((u) => new URL(u).pathname),
            ['/tiptap/comment.js'],
          );
          await page.screenshot({
            path: path.join(artifacts, `${mobile ? 'mobile' : 'desktop'}-${theme}-comments.png`),
          });

          const archives = watchPage(page, { base: bases[0] });
          await page.goto(`${bases[0]}/archives`);
          await waitPageReady(page);
          assert.deepEqual(archives.wasm, [], '归档首屏无需 WASM');
          assert(!archives.requests.some((url) => url.startsWith('/api/')), '归档首屏无需接口请求');
          assert.equal(await page.locator('.archive-entry').count(), 100);
          if (!mobile && theme === 'light') {
            const fragment = '**/api/archives/list-html?page=2';
            await page.route(fragment, (request) => request.fulfill({ status: 503 }));
            await page.getByRole('button', { name: '加载更早的文章' }).click();
            await page.getByText('没能加载更早的文章，再试一次。').waitFor();
            assert.equal(await page.locator('.archive-entry').count(), 100);
            await page.unroute(fragment);
          }
          await page.getByRole('button', { name: '加载更早的文章' }).click();
          await page.waitForFunction(
            () => document.querySelectorAll('.archive-entry').length === 151,
          );
          assert.equal(await page.getByRole('button', { name: '加载更早的文章' }).count(), 0);
          await page.locator('a[href="/post/perf-001"]').click();
          await page.waitForFunction(() =>
            document.querySelector('h1.post-title')?.textContent?.includes('断线后更新'),
          );
          await waitPageReady(page);
          if (theme === 'light') {
            await verifyArticleLayout(page, bases[0]);
            await verifyHome(page, bases[0]);
            await verifyChangelogDocument(page, bases[0]);
            await verifyBeforeHydration(page, bases[0], mobile);
            await verifyNoteHydration(page, bases[0], mobile);
            await verifyCopyNavigation(page, bases[0], mobile);
          }
          assert.deepEqual(errors, []);
          browserResults.push({
            mobile,
            theme,
            archiveEntries: 151,
            editorRequests: editorRequests.length,
            errors,
          });
          console.log(JSON.stringify(browserResults.at(-1)));
        },
      );
    }
  }

  await verifyRecentNoteCache(bases);
  await withPage(browser, { reducedMotion: 'reduce' }, async ({ page }) => {
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(error.message));
    await verifyCommentLifecycle(page, bases[0]);
    assert.deepEqual(errors, []);
  });
  await withPage(browser, { blockFonts: false }, async ({ page }) =>
    verifyNoteStream(page, bases[0]),
  );
  await verifyNotebookCache(bases);
  await verifyLocalCacheWrite(browser, bases);

  for (const args of [
    ['scripts/test-home-reading.ts'],
    ['scripts/test-changelog-nav.ts'],
    ['scripts/test-writing-guide.ts'],
    ['scripts/test-view-transitions.ts', 'index'],
    ['scripts/test-view-transitions.ts', 'chunk'],
  ]) {
    await guard.run(['bun', ...args], {
      env: {
        ...process.env,
        VT_BASE: bases[0],
        VT_SEARCH_QUERY: '归档文章',
        CHANGELOG_BASE: bases[0],
        REGRESSION_CHANGELOG_NATIVE: '1',
        HOME_READING_SCREENSHOTS: artifacts,
        CHANGELOG_SCREENSHOTS: artifacts,
        WRITING_QA_DIR: path.join(artifacts, 'writing-guide'),
      },
    });
  }

  const report = {
    invalidationMs,
    cache: 'HIT / MISS / BYPASS / 304 / TTL / coalescing / rollback / reconnect passed',
    homeAndLocalCacheWrite: 'passed',
    noteHydrationAndInvalidation: 'passed',
    browserResults,
  };
  fs.writeFileSync(path.join(artifacts, 'results.json'), JSON.stringify(report, null, 2));
  console.log(JSON.stringify(report));
}

runCli(main, async () => {
  await guard.cleanup();
  console.log(`Artifacts: ${artifacts}`);
});
