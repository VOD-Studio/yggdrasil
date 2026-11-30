#!/usr/bin/env bun
// Owns a disposable database and two local application processes. Never uses a production URL.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import * as net from 'node:net';
import * as os from 'node:os';
import * as path from 'node:path';
import type { Browser, Page, Route } from 'playwright';
import { loadPlaywright } from './libs-modules.ts';

const { chromium } = loadPlaywright();

type CodeMirrorWindow = typeof window & {
  CodeMirrorEditor: { _instances: ReadonlyMap<unknown, unknown> };
};
const root = path.resolve(__dirname, '..');
// 服务端可执行文件与站点根（cargo leptos build 产物）；hash.txt 与可执行文件同目录。
const serverBin = path.resolve(
  process.env.PUBLIC_TEST_SERVER || path.join(root, 'target/debug/yggdrasil'),
);
const siteRoot = path.resolve(process.env.PUBLIC_TEST_SITE || path.join(root, 'target/site'));
const artifacts = path.join(root, 'target/regressions', `${Date.now()}-public-performance`);
const runtime = fs.mkdtempSync(path.join(os.tmpdir(), 'ygg-public-perf-'));
const container = `ygg-public-perf-${process.pid}-${Date.now()}`;
const servers: Bun.Subprocess[] = [];
const adminSession = '530c6daf-55ef-406f-8434-e8a779a41de0';
const githubFixture = 'https://github.com/reader-test/fixture';
let browser: Browser | undefined;
let pg: NodeJS.ProcessEnv | undefined;
fs.mkdirSync(artifacts, { recursive: true });
async function command(args: string[], options: { env?: NodeJS.ProcessEnv } = {}) {
  const child = Bun.spawn(args, {
    cwd: root,
    env: process.env,
    stdout: 'pipe',
    stderr: 'pipe',
    ...options,
  });
  const [out, err] = await Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
  ]);
  if ((await child.exited) !== 0) throw new Error(`${args[0]} failed: ${err}`);
  return out.trim();
}
async function sql(text: string) {
  const child = Bun.spawn(
    ['psql', '-X', '-v', 'ON_ERROR_STOP=1', '-A', '-t', '-d', 'ygg_mcp_test'],
    { env: pg, stdin: 'pipe', stdout: 'pipe', stderr: 'pipe' },
  );
  child.stdin.write(text);
  child.stdin.end();
  const [out, err] = await Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
  ]);
  if ((await child.exited) !== 0) throw new Error(err);
  return out.trim();
}
async function freePort() {
  const server = net.createServer();
  const listening = Promise.withResolvers<void>();
  server.listen(0, '127.0.0.1', listening.resolve);
  await listening.promise;
  const port = (server.address() as net.AddressInfo).port;
  const closed = Promise.withResolvers<void>();
  server.close(() => closed.resolve());
  await closed.promise;
  return port;
}
async function until(check: () => Promise<boolean>, message: string, timeout = 20000) {
  const start = Date.now();
  do {
    if (await check()) return;
    await Bun.sleep(100);
  } while (Date.now() - start < timeout);
  throw new Error(message);
}
interface ReadResult {
  status: number;
  headers: Record<string, string>;
  body: string;
}
async function read(base: string, route: string, options: RequestInit = {}): Promise<ReadResult> {
  const response = await fetch(base + route, { redirect: 'manual', ...options });
  const body = await response.text();
  return { status: response.status, headers: Object.fromEntries(response.headers), body };
}
async function hit(base: string, route: string) {
  let result: ReadResult | undefined;
  await until(async () => {
    result = await read(base, route);
    return result.headers['x-ssr-cache'] === 'HIT';
  }, 'HTML never entered cache');
  return result!;
}

async function hydrated(page: Page) {
  await page.waitForFunction(() => document.documentElement.dataset.hydrated === 'true');
}

async function verifyHome(page: Page, base: string) {
  const response = await page.goto(base + '/');
  assert(response);
  assert(response.ok());
  const source = await response.text();
  const scripts = source.match(/<script\b[^>]*>[\s\S]*?<\/script>/g)?.join('\n') ?? '';
  const slugs = ['recent-test-01', 'recent-test-02', 'recent-test-03', 'recent-test-04'];
  assert.deepEqual([...new Set(scripts.match(/recent-test-\d\d/g))], slugs);
  assert(!source.includes('HOME_NOTE_BODY_FIXTURE'));
  assert.equal(scripts.split(githubFixture).length - 1, 1);

  await hydrated(page);
  const recentLinks = page.locator('.home-corner-notes a');
  assert.deepEqual(
    await recentLinks.evaluateAll((links) => links.map((link) => link.getAttribute('href'))),
    slugs.map((slug) => '/notes/' + slug),
  );
  const settingsRequests: string[] = [];
  page.on('request', (request) => {
    if (new URL(request.url()).pathname === '/api/get_site_settings') {
      settingsRequests.push(request.url());
    }
  });
  const transitions = [
    { from: '/archives', selector: 'header a[href="/"]', settingsRequests: 0 },
    { from: '/login', selector: 'a.auth-home', settingsRequests: 1 },
  ];
  for (const transition of transitions) {
    await page.goto(base + transition.from);
    await hydrated(page);
    settingsRequests.length = 0;
    const recentResponse = page.waitForResponse(
      (response) => new URL(response.url()).pathname === '/api/recent_public_notes',
    );
    await page.locator(transition.selector).first().click();
    await page.waitForURL(base + '/');
    const notes = await (await recentResponse).json();
    assert.deepEqual(
      notes.map((note: { slug: string }) => note.slug),
      slugs,
    );
    assert.deepEqual(Object.keys(notes[0]).sort(), ['date', 'slug', 'title']);
    await recentLinks.first().waitFor();
    await page.locator('footer a[aria-label="GitHub"]').waitFor();
    assert.equal(settingsRequests.length, transition.settingsRequests);
  }
}

async function verifyChangelogHydration(page: Page, base: string) {
  const route = base + '/changelog';
  const response = await page.goto(route);
  assert(response);
  assert(response.ok());
  const source = await response.text();
  const fragments = '.changelog-intro-html, .changelog-items';
  const expected = await page.evaluate(
    ({ source, fragments }) => {
      const doc = new DOMParser().parseFromString(source, 'text/html');
      return Array.from(doc.querySelectorAll(fragments), (el) => el.textContent);
    },
    { source, fragments },
  );
  assert(expected.some((text) => text.trim().length > 0));
  const resources = [...source.matchAll(/__RESOLVED_RESOURCES\[\d+\] = ("(?:[^"\\]|\\.)*")/g)];
  const changelog = resources.map((m) => JSON.parse(JSON.parse(m[1])).Ok).find((v) => v?.versions);
  assert(changelog, '缺少更新日志水合数据');
  for (const version of changelog.versions) {
    for (const html of [
      version.intro_html,
      ...version.groups.map((g: { items_html: string }) => g.items_html),
    ]) {
      assert.equal(html.replace(/<!--.*?-->/g, '').trim(), '', '水合数据重复携带正文');
    }
  }
  await hydrated(page);
  assert.deepEqual(await page.locator(fragments).allTextContents(), expected);

  await page.goto(base + '/about');
  await hydrated(page);
  await page.locator('footer a[href="/changelog"]').click();
  await page.locator('.changelog-items').first().waitFor({ state: 'attached' });
  assert.equal(
    await page.evaluate(() => performance.getEntriesByType('navigation')[0].name),
    base + '/about',
  );
  assert.deepEqual(await page.locator(fragments).allTextContents(), expected);
}

/**
 * 水合前（拦住全部 .wasm）：桌面笔记左栏的本篇小节已由增强脚本接管；手机页头菜单与笔记
 * 目录是原生 popover，可开合、选中小节后收起。放行后水合不收起已打开的抽屉。
 */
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
    await page.goto(base + '/notes/recent-test-01?book=1', { waitUntil: 'domcontentloaded' });
    if (!mobile) {
      const rail = page.locator('#note-rail-toc');
      await page.waitForFunction(() =>
        document.getElementById('note-rail-toc')?.style.getPropertyValue('--toc-progress'),
      );
      const active = () =>
        rail
          .locator('a.active')
          .evaluateAll((links) => links.map((a) => a.id || a.getAttribute('href')));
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
    // 等进场弹簧落定再截图。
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
  assert(response);
  assert(response.ok());
  const source = await response.text();
  assert.equal(source.split(marker).length - 1, 1, 'The note body belongs in the document once');
  await hydrated(page);
  const body = page.locator('#note-content');
  assert.match((await body.textContent()) ?? '', new RegExp(marker));
  await body.locator('#code-runner-1').scrollIntoViewIfNeeded();
  assert.equal((await body.locator('.cm-content').textContent())?.trim(), "print('note-runner')");
  if (mobile) {
    await page.locator('#note-directory-trigger').click();
    await page.locator('#note-directory-sheet a[href="#note-fixture-section"]').waitFor();
  }

  await page.goto(base + '/');
  await hydrated(page);
  await page.locator(`.home-corner-notes a[href="${route}"]`).click();
  await page.waitForURL(base + route);
  await body.getByText(marker).waitFor();
}

async function verifyCopyNavigation(page: Page, base: string, mobile: boolean) {
  const verifyButton = async (title: string) => {
    const article = page.locator('article').filter({
      has: page.getByRole('heading', { name: title, exact: true }),
    });
    const buttons = article.locator('.post-content pre > .copy-code');
    await buttons.first().waitFor({ state: 'attached' });
    assert.equal(await buttons.count(), 1);
  };
  const documentUrl = () =>
    page.evaluate(() => performance.getEntriesByType('navigation')[0]?.name);

  const post = base + '/post/perf-002';
  await page.goto(post);
  await hydrated(page);
  await verifyButton('归档文章 2');
  await page.locator('.post-nav a[href="/post/perf-003"]').click();
  await page.waitForURL(base + '/post/perf-003');
  await verifyButton('归档文章 3');
  assert.equal(await documentUrl(), post);

  const note = base + '/notes/recent-test-02?book=1';
  const nextNote = '/notes/recent-test-03?book=1';
  await page.goto(note);
  await hydrated(page);
  await verifyButton('最近笔记 2');
  if (mobile) await page.locator('#note-directory-trigger').click();
  const directory = page.locator(mobile ? '#note-directory-sheet' : '.note-rail');
  await directory.locator(`.note-directory-item[href="${nextNote}"]`).click();
  await page.waitForURL(base + nextNote);
  await verifyButton('最近笔记 3');
  assert.equal(await documentUrl(), note);
}

async function verifyNoteStream(page: Page, base: string) {
  const marker = 'SHORT_MOMENT_BODY_FIXTURE';
  const response = await page.goto(base + '/notes');
  assert(response);
  assert(response.ok());
  const source = await response.text();
  assert.equal(source.split(marker).length - 1, 19);
  assert.equal(source.match(/<script[^>]+src="[^"]*yggdrasil-enhance\.js/g)?.length, 1);
  assert.equal(source.match(/<script[^>]+src="[^"]*\/lightbox\/lightbox\.js/g)?.length, 1);
  assert.equal(source.match(/<link[^>]+href="[^"]*\/lightbox\/lightbox\.css/g)?.length, 1);
  await hydrated(page);
  const moments = page.locator('.notes-stream .note-moment-body');
  await page.waitForFunction(
    () => document.querySelectorAll('.notes-stream .note-moment-body .copy-code').length === 19,
  );
  await page.getByRole('button', { name: '更早的记录' }).click();
  await page.waitForFunction(
    () => document.querySelectorAll('.notes-stream .note-moment-body .copy-code').length === 21,
  );
  assert.equal(
    (await moments.allTextContents()).filter((body) => body.includes(marker)).length,
    21,
  );
  const kinds = page.locator('.notes-kinds');
  await kinds.getByRole('button', { name: /^主题笔记/ }).click();
  await moments.first().waitFor({ state: 'detached' });
  await kinds.getByRole('button', { name: /^全部/ }).click();
  await moments.first().getByText(marker).waitFor();

  const book = await page.goto(base + '/notes/book/1');
  assert(book);
  assert(book.ok());
  assert(!(await book.text()).includes(marker));
  await hydrated(page);
  assert.equal(await page.locator('.notebook-entry').count(), 20);
  const nextEntries = page.waitForResponse((result) =>
    new URL(result.url()).pathname.endsWith('/api/list_notebook_entries'),
  );
  await page.getByRole('button', { name: '加载更多' }).click();
  const next = await nextEntries;
  assert(next.ok());
  assert(!(await next.text()).includes('content_html'));
  await page.waitForFunction(() => document.querySelectorAll('.notebook-entry').length === 22);
}

async function verifyNotebookCache(bases: string[]) {
  const route = '/notes';
  const name = '公开笔记本回归';
  for (const base of bases) assert((await read(base, route)).body.includes(name));
  const archived = await read(bases[0], '/api/archive_notebook', {
    method: 'POST',
    headers: {
      Cookie: `session=${adminSession}`,
      Origin: bases[0],
      'Content-Type': 'application/json',
    },
    body: JSON.stringify({ id: 1, archived: true }),
  });
  assert.equal(archived.status, 200, archived.body);
  assert(!(await read(bases[0], route)).body.includes(name));
  await until(
    async () => !(await read(bases[1], route)).body.includes(name),
    '远端笔记本缓存未失效',
  );
  for (const base of bases) {
    const page = await read(base, '/notes/book/1');
    assert(page.body.includes('笔记本不存在'));
    assert(!page.body.includes(name));
    assert(!page.body.includes('SHORT_MOMENT_BODY_FIXTURE'));
  }
}

async function verifyRecentNoteCache(bases: string[]) {
  const otherRoutes = ['/archives', '/post/perf-001'];
  const before = await Promise.all(
    bases.map((base) => Promise.all(['/', ...otherRoutes].map((route) => hit(base, route)))),
  );
  const post = async (endpoint: string, payload: object) => {
    const result = await read(bases[0], '/api/' + endpoint, {
      method: 'POST',
      headers: {
        Cookie: `session=${adminSession}`,
        Origin: bases[0],
        'Content-Type': 'application/json',
      },
      body: JSON.stringify(payload),
    });
    assert.equal(result.status, 200, result.body);
    return JSON.parse(result.body);
  };
  const title = '笔记发布缓存回归';
  const draft = await post('save_note', {
    draft: {
      id: 23,
      expected_version: 1,
      kind: 'moment',
      title,
      content_md: '工作稿正文',
    },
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
    await post('act_on_note', { id: 23, expected_version: 2, action });
    await until(async () => {
      const pages = await Promise.all(bases.map((base) => read(base, '/')));
      return pages.every(
        (home, i) =>
          home.body.includes(title) === (action === 'publish') &&
          Number(home.headers['x-ssr-generation']) ===
            Number(before[i][0].headers['x-ssr-generation']) + index + 1,
      );
    }, `Both home pages must reflect ${action}`);
    await until(async () => {
      const pages = await Promise.all(bases.map((base) => read(base, '/notes')));
      return pages.every(
        (stats) =>
          stats.status === 200 &&
          stats.body.includes(`${action === 'publish' ? 23 : 22} 条 · 1 个笔记本`),
      );
    }, `Both note statistics must reflect ${action}`);
    for (let i = 0; i < bases.length; i++) {
      for (const [j, route] of otherRoutes.entries()) {
        const response = await read(bases[i], route);
        assert.equal(
          response.headers['x-ssr-generation'],
          before[i][j + 1].headers['x-ssr-generation'],
        );
        if (i === 1) assert.equal(response.headers['x-ssr-cache'], 'HIT');
      }
    }
  }
}

async function verifyPostProtocols(base: string) {
  const slug = 'perf-151';
  const post = async (endpoint: string) => {
    const response = await read(base, '/api/' + endpoint, {
      method: 'POST',
      headers: { Origin: base, 'Content-Type': 'application/json' },
      body: JSON.stringify({ slug }),
    });
    assert.equal(response.status, 200, response.body);
    return JSON.parse(response.body).post;
  };
  const reading = await post('get_public_post_by_slug');
  assert.match(reading.content_html, /NOT_FOR_PUBLIC_PAYLOAD/);
  assert(reading.word_count > 0 && reading.reading_time > 0);
  assert(!Object.hasOwn(reading, 'content_md'));
  const legacy = await post('get_post_by_slug');
  assert.match(legacy.content_md, /NOT_FOR_PUBLIC_PAYLOAD/);
  assert.equal(legacy.content_html, reading.content_html);
}

async function verifyLocalCacheWrite(browser: Browser, bases: string[]) {
  const route = '/post/perf-002';
  const before = await Promise.all(bases.map(async (base) => (await hit(base, route)).headers));
  const context = await browser.newContext();
  try {
    const base = bases[0];
    await context.addCookies([{ name: 'session', value: adminSession, url: base }]);
    const page = await context.newPage();
    await page.goto(base + '/login');
    const edit = async (status: 'published' | 'draft') =>
      page.evaluate(async (status) => {
        const response = await fetch('/api/update_post', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            post_id: 2,
            slug: 'perf-002',
            title: '浏览器更新文章',
            summary: '摘要',
            content_md: '更新后的正文',
            status,
            tags: ['标签甲'],
            cover_image: null,
          }),
        });
        return { status: response.status, result: await response.json() };
      }, status);
    const commentCount = async () =>
      page.evaluate(async () => {
        const response = await fetch('/api/get_comments', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ post_id: 2 }),
        });
        return (await response.json()).count;
      });
    assert.equal(await commentCount(), 1);
    const update = await edit('published');
    assert.equal(update.status, 200);
    assert.equal(update.result.success, true);
    await until(async () => {
      const replies = await Promise.all(bases.map((base) => read(base, route)));
      return replies.every((reply) => reply.body.includes('浏览器更新文章'));
    }, 'Local update was not visible on both instances');
    const after = await Promise.all(bases.map(async (base) => (await hit(base, route)).headers));
    for (let i = 0; i < bases.length; i++) {
      assert.equal(Number(after[i]['x-ssr-generation']), Number(before[i]['x-ssr-generation']) + 1);
    }
    assert.equal(await commentCount(), 1);
    assert.equal((await edit('draft')).result.success, true);
    assert.equal(await commentCount(), 0, 'Unpublished post must lose cached public comments');
  } finally {
    await context.close();
  }
}

async function main() {
  assert(fs.existsSync(serverBin), 'Run make regression-build first');
  await command([
    'docker',
    'run',
    '-d',
    '--name',
    container,
    '-e',
    'POSTGRES_PASSWORD=regression',
    '-e',
    'POSTGRES_DB=ygg_mcp_test',
    '-p',
    '127.0.0.1::5432',
    'postgres:16-alpine',
  ]);
  const port = (await command(['docker', 'port', container, '5432/tcp'])).split(':').at(-1);
  pg = {
    ...process.env,
    PGHOST: '127.0.0.1',
    PGPORT: port,
    PGUSER: 'postgres',
    PGPASSWORD: 'regression',
  };
  await until(
    async () => {
      try {
        await command(['pg_isready'], { env: pg });
        return true;
      } catch {
        return false;
      }
    },
    'Database not ready',
    120000,
  );
  const bases: string[] = [];
  for (let i = 0; i < 2; i++) {
    const appPort = await freePort();
    const base = `http://127.0.0.1:${appPort}`;
    bases.push(base);
    const cwd = path.join(runtime, `app-${i}`);
    fs.mkdirSync(cwd);
    fs.mkdirSync(path.join(cwd, 'uploads'));
    const env = {
      ...pg,
      DATABASE_URL: `postgresql://postgres:regression@127.0.0.1:${port}/ygg_mcp_test`,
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
    };
    const server = Bun.spawn([serverBin], {
      cwd,
      env,
      stdout: Bun.file(path.join(artifacts, `server-${i}.log`)),
      stderr: Bun.file(path.join(artifacts, `server-${i}-error.log`)),
    });
    servers.push(server);
    await until(
      async () => {
        if (server.exitCode !== null) throw new Error(`Server ${i} exited; see ${artifacts}`);
        return fetch(`${base}/readyz`)
          .then((r) => r.ok)
          .catch(() => false);
      },
      'Application not ready',
      60000,
    );
  }
  const sessionHash = createHash('sha256').update(adminSession).digest('hex');
  await sql(`BEGIN;
    INSERT INTO users(id,username,email,password_hash,role) VALUES(1,'reader-test','reader@test.invalid','unused','admin');
    INSERT INTO sessions(user_id,token_hash,expires_at) VALUES(1,'${sessionHash}',NOW()+INTERVAL '1 hour');
    INSERT INTO settings(key,value) VALUES ('site_github_url','${githubFixture}')
      ON CONFLICT (key) DO UPDATE SET value=EXCLUDED.value;
    INSERT INTO posts(author_id,title,slug,summary,content_md,content_html,status,published_at,word_count,reading_time)
    SELECT 1,'归档文章 '||g,'perf-'||lpad(g::text,3,'0'),'无需发送到归档的摘要',
      repeat('NOT_FOR_PUBLIC_PAYLOAD ',2000),
      CASE WHEN g=1 THEN repeat('<p>阅读页与评论懒加载回归正文。</p>',350)
        || '<pre data-runnable="true" data-lang="python" data-source="print(&#x27;runner-lazy&#x27;)"><code class="language-python">print(&#x27;runner-lazy&#x27;)</code></pre>'
      WHEN g IN (2,3) THEN '<pre><code class="language-text">文章代码 '||g||'</code></pre>'
      WHEN g=150 THEN repeat('<p>同路由并发测试正文</p>',15000)
      WHEN g=151 THEN NULL ELSE '<p>文章正文</p>' END,
      'published',NOW()-g*INTERVAL '1 minute',
      CASE WHEN g=151 THEN 0 ELSE 300 END,CASE WHEN g=151 THEN 0 ELSE 2 END
      FROM generate_series(1,151) g;
    INSERT INTO comments(post_id,author_name,author_email,content_md,content_html,status)
      VALUES (2,'读者','comment@test.invalid','公开评论','<p>公开评论</p>','approved');
    INSERT INTO notes(id,owner_id,slug,version,published_version,published_at)
      SELECT g,1,'recent-test-'||lpad(g::text,2,'0'),1,
        CASE WHEN g<23 THEN 1 END,CASE WHEN g<23 THEN NOW()-g*INTERVAL '1 minute' END
      FROM generate_series(1,23) g;
    INSERT INTO note_revisions(note_id,version,kind,title,content_md,content_html,toc_html,created_at)
      SELECT g,1,CASE WHEN g=1 THEN 'topic' ELSE 'moment' END,'最近笔记 '||g,'正文',
        CASE WHEN g=1 THEN '<h2 id="note-fixture-section">笔记小节</h2><p>HOME_NOTE_BODY_FIXTURE</p>'
          || '<pre data-runnable="true" data-lang="python" data-source="print(&#x27;note-runner&#x27;)"><code class="language-python">print(&#x27;note-runner&#x27;)</code></pre>'
          ELSE '<p>SHORT_MOMENT_BODY_FIXTURE</p><pre><code class="language-text">示例</code></pre>' END,
        CASE WHEN g=1 THEN '<ul><li><a href="#note-fixture-section">笔记小节</a></li></ul>' ELSE '' END,
        NOW()-g*INTERVAL '1 millisecond' FROM generate_series(1,23) g;
    INSERT INTO notebooks(id,owner_id,title,is_public) VALUES(1,1,'公开笔记本回归',TRUE);
    INSERT INTO notebook_notes(notebook_id,note_id,position)
      SELECT 1,g,g FROM generate_series(1,23) g;
    COMMIT;`);
  assert.equal(
    await sql(
      "SELECT to_regclass('idx_sessions_token_hash') IS NULL AND to_regclass('sessions_token_hash_key') IS NOT NULL;",
    ),
    't',
  );
  await verifyPostProtocols(bases[0]);
  const route = '/post/perf-001';
  await until(
    async () => (await read(bases[0], route)).body.includes('归档文章 1'),
    'Seed not visible',
  );
  const warm = await Promise.all(bases.map((base) => hit(base, route)));
  const cold = await Promise.all(
    Array.from({ length: 16 }, () => read(bases[0], '/post/perf-150')),
  );
  assert(cold.every((response) => response.status === 200));
  assert.equal(cold.filter((response) => response.headers['x-ssr-cache'] === 'MISS').length, 1);
  assert.equal(cold.filter((response) => response.headers['x-ssr-cache'] === 'HIT').length, 15);
  for (let i = 0; i < bases.length; i++) {
    const cached = warm[i];
    assert(cached.headers.etag);
    const conditional = await read(bases[i], route, {
      headers: { 'If-None-Match': cached.headers.etag },
    });
    assert.equal(conditional.status, 304);
    assert.equal(conditional.body, '');
    const authenticated = await read(bases[i], route, { headers: { Cookie: 'theme=light' } });
    assert.equal(authenticated.headers['x-ssr-cache'], 'BYPASS');
    assert.equal(authenticated.headers['cache-control'], 'private, no-store');
    assert.equal((await read(bases[i], route + '?preview=1')).headers['x-ssr-cache'], 'BYPASS');
    assert.equal((await read(bases[i], '/notes')).headers['cache-control'], 'no-store');
    assert.equal((await read(bases[i], '/admin')).status, 302);
  }
  await Bun.sleep(2200);
  assert.equal((await read(bases[0], route)).headers['x-ssr-cache'], 'MISS', 'HTML TTL expires');
  await Promise.all(bases.map((base) => hit(base, route)));
  const beforeRollback = await read(bases[0], route);
  await sql("BEGIN; UPDATE posts SET title='回滚内容' WHERE slug='perf-001'; ROLLBACK;");
  const rolledBack = await read(bases[0], route);
  assert.equal(rolledBack.headers['x-ssr-generation'], beforeRollback.headers['x-ssr-generation']);
  assert(!rolledBack.body.includes('回滚内容'));
  await sql("UPDATE posts SET title='双机即时更新' WHERE slug='perf-001';");
  const committed = Date.now();
  await until(
    async () =>
      (await Promise.all(bases.map((base) => read(base, route)))).every((r) =>
        r.body.includes('双机即时更新'),
      ),
    'Two-node invalidation failed',
  );
  const invalidationMs = Date.now() - committed;
  assert(invalidationMs < 5000, `Notification was delayed ${invalidationMs} ms`);
  await until(
    async () =>
      Number(
        await sql(
          "SELECT count(*) FROM pg_stat_activity WHERE application_name='yggdrasil-cache-sync';",
        ),
      ) === 2,
    'Cache listeners not connected',
  );
  const beforeDisconnect = await Promise.all(bases.map((base) => read(base, route)));
  await sql(
    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE application_name='yggdrasil-cache-sync';",
  );
  await until(
    async () =>
      (await Promise.all(bases.map((base) => read(base, route)))).every(
        (r, i) => r.headers['x-ssr-generation'] !== beforeDisconnect[i].headers['x-ssr-generation'],
      ),
    'Disconnect did not invalidate caches',
  );
  await Promise.all(bases.map((base) => hit(base, route)));
  await sql("UPDATE posts SET title='断线后更新' WHERE slug='perf-001';");
  assert(
    (await read(bases[1], route)).body.includes('双机即时更新'),
    'Second node must still have the 60-second cached snapshot while disconnected',
  );
  await until(
    async () =>
      (await Promise.all(bases.map((base) => read(base, route)))).every((r) =>
        r.body.includes('断线后更新'),
      ),
    'Reconnect lost committed update',
  );
  await until(
    async () =>
      Number(
        await sql(
          "SELECT count(*) FROM pg_stat_activity WHERE application_name='yggdrasil-cache-sync';",
        ),
      ) === 2,
    'Listeners did not reconnect',
  );

  browser = await chromium.launch({
    headless: true,
    proxy: { server: 'http://127.0.0.1:9', bypass: '127.0.0.1,localhost' },
  });
  const browserResults: {
    mobile: boolean;
    theme: 'light' | 'dark';
    archiveEntries: number;
    editorRequests: number;
    errors: string[];
  }[] = [];
  for (const mobile of [false, true])
    for (const theme of ['light', 'dark'] as const) {
      const context = await browser.newContext({
        viewport: mobile ? { width: 390, height: 844 } : { width: 1440, height: 900 },
        colorScheme: theme,
        hasTouch: mobile,
      });
      const page = await context.newPage();
      const editorRequests: string[] = [];
      const codemirrorRequests: string[] = [];
      const codemirrorChunks: string[] = [];
      const execRequests: string[] = [];
      const errors: string[] = [];
      page.on('request', (request) => {
        if (/\/tiptap\/(?:comment|editor)\.js$/.test(new URL(request.url()).pathname)) {
          editorRequests.push(request.url());
        }
      });
      page.on('request', (request) => {
        if (request.url().includes('/codemirror/editor-module.js'))
          codemirrorRequests.push(request.url());
        const pathname = new URL(request.url()).pathname;
        if (pathname.startsWith('/codemirror/chunks/')) codemirrorChunks.push(pathname);
      });
      // 执行端点是 start_exec / start_exec_stream（SSE 只是其下游流阶段，单独
      // 过滤 /api/exec 会漏掉真正的执行 POST）。
      page.on('request', (request) => {
        if (/\/api\/(start_exec|exec)/.test(request.url())) execRequests.push(request.url());
      });
      page.on('pageerror', (error) => errors.push(error.message));
      await page.goto(bases[0] + route);
      await page.waitForFunction(
        () => document.documentElement.dataset.hydrated === 'true',
        {},
        { timeout: 60000 },
      );
      await page.waitForTimeout(500);
      assert.equal(editorRequests.length, 0, 'Offscreen comments must not download the editor');
      assert.equal(
        codemirrorRequests.length,
        0,
        'Below-fold runnable blocks must not download CodeMirror',
      );
      // 未激活的可运行块渲染静态高亮代码（可读、SSR 输出一致），不显示编辑器。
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
      // 滚动接近（约一屏内）触发单向激活：一次库加载 + 一个编辑器实例；不触发执行请求。
      await page.locator('#code-runner-1').scrollIntoViewIfNeeded();
      await page.locator('#code-runner-1 .cm-editor').waitFor({ state: 'visible', timeout: 30000 });
      assert.equal(codemirrorRequests.length, 1, 'CodeMirror must load exactly once on activation');
      await until(
        async () => codemirrorChunks.some((file) => file.includes('/python.')),
        'Python parser must load when activating a Python snippet',
      );
      if (!mobile) {
        await until(
          async () => codemirrorChunks.some((file) => file.includes('/vim.')),
          'Vim bindings must load when enabled',
        );
      }
      assert.equal(
        codemirrorChunks.some((file) => file.includes('/vim.')),
        !mobile,
      );
      assert.ok(!codemirrorChunks.some((file) => /\/(go|rust|javascript|sql)\./.test(file)));
      assert.equal(
        await page.evaluate(() => (window as CodeMirrorWindow).CodeMirrorEditor._instances.size),
        1,
        'Exactly one editor instance after activation',
      );
      assert.equal(
        execRequests.length,
        0,
        'Entering the viewport must never trigger code execution',
      );
      // 激活后滚出视口不销毁实例，内容不丢失。
      await page.evaluate(() => window.scrollTo(0, 0));
      await page.waitForTimeout(300);
      assert.equal(
        await page.evaluate(() => (window as CodeMirrorWindow).CodeMirrorEditor._instances.size),
        1,
        'Scrolling out must not destroy the activated editor',
      );
      await page.screenshot({
        path: path.join(artifacts, `${mobile ? 'mobile' : 'desktop'}-${theme}-article.png`),
      });
      await page.getByRole('form', { name: '发表评论', exact: true }).scrollIntoViewIfNeeded();
      const editor = page.locator('.comment-editor-mount .ProseMirror');
      await editor.waitFor({ state: 'visible', timeout: 30000 });
      await editor.fill('评论草稿懒加载成功');
      assert.deepEqual(
        editorRequests.map((url) => new URL(url).pathname),
        ['/tiptap/comment.js'],
      );
      await page.screenshot({
        path: path.join(artifacts, `${mobile ? 'mobile' : 'desktop'}-${theme}-comments.png`),
      });
      await page.goto(bases[0] + '/archives');
      await page.waitForFunction(
        () => document.documentElement.dataset.hydrated === 'true',
        {},
        { timeout: 60000 },
      );
      assert.equal(await page.locator('.archive-entry').count(), 100);
      await page.getByRole('button', { name: '加载更早的文章' }).click();
      await page.waitForFunction(() => document.querySelectorAll('.archive-entry').length === 151);
      assert.equal(await page.getByRole('button', { name: '加载更早的文章' }).count(), 0);
      await page.locator('a[href="/post/perf-001"]').click();
      await page.waitForFunction(() =>
        document.querySelector('h1.post-title')?.textContent?.includes('断线后更新'),
      );
      if (theme === 'light') {
        await verifyHome(page, bases[0]);
        await verifyChangelogHydration(page, bases[0]);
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
      await context.close();
    }
  await verifyRecentNoteCache(bases);
  const notesPage = await browser.newPage();
  await verifyNoteStream(notesPage, bases[0]);
  await notesPage.close();
  await verifyNotebookCache(bases);
  await verifyLocalCacheWrite(browser, bases);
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
main()
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  })
  .finally(async () => {
    await browser?.close();
    for (const server of servers) {
      server.kill();
      await server.exited;
    }
    await command(['docker', 'rm', '-f', container]).catch(() => {});
    fs.rmSync(runtime, { recursive: true, force: true });
    console.log(`Artifacts: ${artifacts}`);
  });
