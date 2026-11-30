#!/usr/bin/env bun
import { createHash } from 'node:crypto';
// 真实 release 产物验收（先 make build）：分包按需加载、SPA 导航不重载主包、
// SSR 头部/状态码/缓存与水合、后台鉴权、滚动发布旧分包兜底，以及各公开路由的
// 首屏 WASM Brotli 体积门槛。基础设施同 regression.ts：临时 postgres 容器、
// 空闲端口、/readyz 等待、退出清理。
// 用法：bun scripts/test-release-split.ts（RELEASE_OUT 默认 target/release-dist）
import * as fs from 'node:fs';
import * as net from 'node:net';
import * as os from 'node:os';
import * as path from 'node:path';
import type * as Playwright from 'playwright';
import { loadPlaywright } from './libs-modules.ts';

const ROOT = path.resolve(__dirname, '..');
const RELEASE_OUT = path.resolve(ROOT, process.env.RELEASE_OUT || 'target/release-dist');
const SITE = path.join(RELEASE_OUT, 'public');
const SERVER_BIN = path.join(RELEASE_OUT, 'server');
const SIZE_LIMIT = 594603;
// 每条公开路由检查首次水合请求的 WASM 文件数，防止共享分包碎片化。
const WASM_FILE_LIMIT = 40;
const SIZE_ROUTES = [
  '/',
  '/post/split-a',
  '/archives',
  '/tags/split',
  '/notes',
  '/about',
  '/friends',
  '/changelog',
  '/search',
];
const { chromium } = loadPlaywright();

const artifacts = path.resolve(
  process.env.REGRESSION_ARTIFACT_DIR ||
    path.join(ROOT, 'target/regressions', `${Date.now()}-release-split`),
);
fs.mkdirSync(artifacts, { recursive: true });
const runtime = fs.mkdtempSync(path.join(os.tmpdir(), 'ygg-release-split-'));
const container = `ygg-release-split-${process.pid}-${Date.now()}`;
let server: Bun.Subprocess | undefined;
let browser: Playwright.Browser | undefined;
let child: Bun.Subprocess | null | undefined;
let cleaned = false;

const results: { name: string; ok: boolean; detail: string }[] = [];
const check = (name: string, ok: boolean, detail = '') => {
  results.push({ name, ok: !!ok, detail });
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? `  — ${detail}` : ''}`);
};

async function run(args: string[], options: { env?: NodeJS.ProcessEnv } = {}) {
  child = Bun.spawn(args, {
    cwd: ROOT,
    env: process.env,
    stdout: 'inherit',
    stderr: 'inherit',
    ...options,
  });
  const code = await child.exited;
  child = null;
  if (code !== 0) throw new Error(`${args[0]} exited ${code}`);
}
async function capture(args: string[]) {
  const proc = Bun.spawn(args, { stdout: 'pipe', stderr: 'pipe' });
  const output = await new Response(proc.stdout).text();
  if ((await proc.exited) !== 0) throw new Error(await new Response(proc.stderr).text());
  return output.trim();
}
async function cleanup() {
  if (cleaned) return;
  cleaned = true;
  if (child) {
    child.kill();
    await child.exited;
  }
  if (browser) await browser.close().catch(() => {});
  if (server) {
    server.kill();
    await server.exited;
  }
  await capture(['docker', 'rm', '-f', container]).catch(() => {});
  fs.rmSync(runtime, { recursive: true, force: true });
}
for (const signal of ['SIGINT', 'SIGTERM'])
  process.on(signal, async () => {
    await cleanup();
    process.exit(1);
  });
async function freePort() {
  const listener = net.createServer();
  const listening = Promise.withResolvers<void>();
  listener.listen(0, '127.0.0.1', listening.resolve);
  await listening.promise;
  const port = (listener.address() as net.AddressInfo).port;
  const closed = Promise.withResolvers<void>();
  listener.close(() => closed.resolve());
  await closed.promise;
  return port;
}
async function waitFor(check: () => Promise<boolean>, description: string, attempts = 120) {
  for (let i = 0; i < attempts; i++) {
    if (await check()) return;
    await Bun.sleep(500);
  }
  throw new Error(`Timed out waiting for ${description}; see ${artifacts}`);
}

// 每个页面收集脚本错误、失败响应与 .wasm 请求（响应路径，按请求顺序）。
interface PageLog {
  errors: string[];
  failed: string[];
  wasm: string[];
  tiptap: string[];
  codemirror: string[];
}
function instrument(page: Playwright.Page) {
  const log: PageLog = { errors: [], failed: [], wasm: [], tiptap: [], codemirror: [] };
  page.on('pageerror', (e) => log.errors.push(`pageerror: ${e.message}`));
  page.on('console', (m) => {
    if (m.type() === 'error') log.errors.push(`console: ${m.text()}`);
  });
  page.on('request', (r) => {
    const p = new URL(r.url()).pathname;
    if (p.endsWith('.wasm')) log.wasm.push(p);
    if (p.startsWith('/tiptap/')) log.tiptap.push(p);
    if (p.startsWith('/codemirror/')) log.codemirror.push(p);
  });
  page.on('response', (r) => {
    if (r.status() >= 400) log.failed.push(`${r.status()} ${new URL(r.url()).pathname}`);
  });
  return log;
}
// 资源 404 会同时产生一条 "Failed to load resource" 控制台错误；单独由 failed 列表判定。
const scriptErrors = (log: PageLog) =>
  log.errors.filter((e) => !e.includes('Failed to load resource'));
const hydrated = async (page: Playwright.Page) => {
  await page.waitForSelector('html[data-hydrated="true"]', { state: 'attached', timeout: 30000 });
  await page.waitForLoadState('networkidle');
};
const names = (paths: string[]) => paths.map((p) => p.replace('/pkg/', '')).join(', ');

async function main() {
  for (const required of [SERVER_BIN, SITE, path.join(RELEASE_OUT, 'hash.txt')]) {
    if (!fs.existsSync(required)) throw new Error(`缺少 ${required}，先运行 make build`);
  }
  const hashes = Object.fromEntries(
    fs
      .readFileSync(path.join(RELEASE_OUT, 'hash.txt'), 'utf8')
      .split('\n')
      .filter((l) => l.includes(':'))
      .map((l) => {
        const i = l.indexOf(':');
        return [l.slice(0, i).trim(), l.slice(i + 1).trim()];
      }),
  );
  const mainWasm = `/pkg/yggdrasil.${hashes.wasm}.wasm`;
  if (!fs.existsSync(path.join(SITE, mainWasm))) throw new Error(`主包缺失：${mainWasm}`);
  const sourceMaps = fs
    .readdirSync(SITE, { recursive: true, encoding: 'utf8' })
    .filter((file) => /\.(?:js|css)\.map$/.test(file));
  check('0 发布浏览器资产不包含 source map', sourceMaps.length === 0, sourceMaps.join(', '));
  const commentBytes = fs.statSync(path.join(SITE, 'tiptap/comment.js.br')).size;
  const editorBytes = fs.statSync(path.join(SITE, 'tiptap/editor.js.br')).size;
  check(
    '0 评论编辑器 JS 比后台编辑器小',
    commentBytes < editorBytes,
    `${commentBytes} / ${editorBytes} B`,
  );

  await capture([
    'docker',
    'run',
    '-d',
    '--name',
    container,
    '-e',
    'POSTGRES_PASSWORD=regression',
    '-p',
    '127.0.0.1::5432',
    'postgres:16-alpine',
  ]);
  const port = (await capture(['docker', 'port', container, '5432/tcp'])).split(':').at(-1);
  const pg = {
    ...process.env,
    PGHOST: '127.0.0.1',
    PGPORT: port,
    PGUSER: 'postgres',
    PGPASSWORD: 'regression',
  };
  await waitFor(async () => {
    const p = Bun.spawn(['pg_isready'], { env: pg, stdout: 'ignore', stderr: 'ignore' });
    return (await p.exited) === 0;
  }, 'PostgreSQL');
  await run(['createdb', 'ygg_release_split'], { env: pg });

  const appPort = await freePort();
  const base = `http://127.0.0.1:${appPort}`;
  const previous = path.join(runtime, 'previous-public');
  fs.mkdirSync(path.join(previous, 'pkg'), { recursive: true });
  const legacy = 'legacy_chunk.AbCdEfGhIjKlMnOpQrStUv.wasm';
  fs.writeFileSync(path.join(previous, 'pkg', legacy), Buffer.alloc(16, 7));
  const oldParser = '/codemirror/chunks/python.oldChunk1234.js';
  const oldCoreStyle = '/yggdrasil-core/yggdrasil-core.css';
  fs.mkdirSync(path.join(previous, 'codemirror/chunks'), { recursive: true });
  fs.writeFileSync(path.join(previous, oldParser.slice(1)), 'export {};');
  fs.writeFileSync(path.join(previous, 'codemirror/editor.js'), 'var CodeMirrorEditor = {};');
  fs.mkdirSync(path.join(previous, 'yggdrasil-core'), { recursive: true });
  fs.writeFileSync(path.join(previous, oldCoreStyle.slice(1)), '.legacy-style{}');
  fs.mkdirSync(path.join(runtime, 'uploads'));

  const env = {
    ...pg,
    DATABASE_URL: `postgresql://postgres:regression@127.0.0.1:${port}/ygg_release_split`,
    IP: '127.0.0.1',
    PORT: String(appPort),
    APP_BASE_URL: base,
    COOKIE_SECURE: 'false',
    SSR_CACHE_SECS: '60',
    LEPTOS_SITE_ROOT: SITE,
    MCP_TOKEN_ENC_KEY: '42'.repeat(32),
    ADMIN_USERNAME: '',
    ADMIN_PASSWORD: '',
    ADMIN_EMAIL: '',
    YGG_PREVIOUS_PUBLIC_DIR: previous,
  };
  const appServer = Bun.spawn([SERVER_BIN], {
    cwd: runtime,
    env,
    stdout: Bun.file(path.join(artifacts, 'server.log')),
    stderr: Bun.file(path.join(artifacts, 'server-error.log')),
  });
  server = appServer;
  await waitFor(async () => {
    if (appServer.exitCode !== null) throw new Error(`Server exited; see ${artifacts}`);
    return fetch(`${base}/readyz`)
      .then((r) => r.ok)
      .catch(() => false);
  }, 'release server');

  // 种子数据：管理员、已发布文章及触发正文增强资源的两条公开随记。
  const sessionToken = 'release-split-admin';
  const tokenHash = createHash('sha256').update(sessionToken).digest('hex');
  const uploadName = 'reading-cover.webp';
  fs.copyFileSync(
    path.join(SITE, 'images/samples/clay-circle.webp'),
    path.join(runtime, 'uploads', uploadName),
  );
  const code = '```python\nprint(1)\n```';
  const plain = '<p>拆分验收正文</p>';
  const highlighted = '<pre><code class="language-python">print(1)\n</code></pre>';
  const image = '<img src="/images/samples/clay-circle.webp" alt="正文插图">';
  const math = '<p><span class="katex"><span class="katex-html">x²</span></span></p>';
  const posts = [
    ['split-a', '拆分验收 A', 3],
    ['split-b', '拆分验收 B', 2],
    ['split-c', '拆分验收 C', 1],
  ]
    .map(
      ([
        slug,
        title,
        id,
      ]) => `INSERT INTO posts(id,author_id,title,slug,summary,content_md,content_html,status,published_at)
      VALUES(${id},1,'${title}','${slug}','拆分验收摘要','拆分验收正文\n\n${code}','${plain}${id === 2 ? '' : highlighted}${id === 3 ? math : ''}${id === 1 ? image : ''}','published',NOW() - INTERVAL '${id} hour');
      INSERT INTO post_tags(post_id,tag_id) VALUES(${id},1);`,
    )
    .join('\n');
  const sql = `INSERT INTO users(id,username,email,password_hash,role) VALUES(1,'splitadmin','split@test.invalid','unused','admin');
    INSERT INTO sessions(user_id,token_hash,expires_at) VALUES(1,'${tokenHash}',NOW()+INTERVAL '1 hour');
    INSERT INTO tags(id,name) VALUES(1,'split');
    ${posts}
    UPDATE posts SET cover_image='/uploads/${uploadName}?v=demo&w=900' WHERE slug='split-c';
    INSERT INTO posts(id,author_id,title,slug,content_md,content_html,status,published_at)
      VALUES(4,1,'运行器验收','split-runner','${code}',
        '<pre data-runnable="true" data-lang="python" data-source="print(1)"><code>print(1)</code></pre>',
        'published',NOW() - INTERVAL '4 hours');
    INSERT INTO posts(id,author_id,title,slug,content_md,content_html,toc_html,status,published_at)
      VALUES(5,1,'目录验收','split-toc','目录验收正文',
        '<h2 id="toc-one">第一节</h2>' || repeat('<p>目录验收正文。</p>', 40) ||
        '<h2 id="toc-two">第二节</h2>' || repeat('<p>目录验收正文。</p>', 40),
        '<ul><li><a href="#toc-one">第一节</a></li><li><a href="#toc-two">第二节</a></li></ul>',
        'published',NOW() - INTERVAL '5 hours');
    BEGIN;
    INSERT INTO notes(id,owner_id,slug,version,published_version,published_at)
      SELECT n,1,'split-moment-' || n,1,1,NOW() FROM generate_series(1,2) n;
    INSERT INTO note_revisions(note_id,version,kind,title,content_md,content_html,summary)
      SELECT n,1,'moment','水合随记 ' || n,'随记水合正文 ' || n,
        '<p>随记水合正文 ' || n || '</p>','随记水合正文 ' || n FROM generate_series(1,2) n;
    SELECT setval('notes_id_seq',2);
    COMMIT;
    SELECT setval('users_id_seq',1); SELECT setval('posts_id_seq',5); SELECT setval('tags_id_seq',1);`;
  const fixture = path.join(runtime, 'fixture.sql');
  fs.writeFileSync(fixture, sql);
  await run(['psql', '-v', 'ON_ERROR_STOP=1', '-d', 'ygg_release_split', '-f', fixture], {
    env: pg,
  });

  browser = await chromium.launch();

  // 慢连接：core 迟到时正文可见，WASM 迟到时复制与灯箱可用。
  {
    const ctx = await browser.newContext({
      permissions: ['clipboard-read', 'clipboard-write'],
      viewport: { width: 390, height: 844 },
      deviceScaleFactor: 1,
    });
    const page = await ctx.newPage();
    const log = instrument(page);
    const css = Promise.withResolvers<void>();
    const core = Promise.withResolvers<void>();
    const wasm = Promise.withResolvers<void>();
    try {
      await page.route('**/style.css*', async (route) => {
        await css.promise;
        await route.continue();
      });
      await page.route('**/yggdrasil-core.js*', async (route) => {
        await core.promise;
        await route.continue();
      });
      await page.route('**/*.wasm', async (route) => {
        await wasm.promise;
        await route.continue();
      });
      await page.goto(`${base}/post/split-c`, { waitUntil: 'commit' });
      await page.locator('template#ygg-reading-hydration').waitFor({ state: 'attached' });
      check('阅读页样式就绪前不启动 WASM 请求', log.wasm.length === 0);
      css.resolve();
      await page.locator('.post-content pre').waitFor({ state: 'visible' });
      await page.waitForFunction(
        () => performance.getEntriesByName('first-contentful-paint').length > 0,
      );
      check('导航脚本下载前已绘制正文', true);
      const cover = page.locator('.entry-cover .blur-img-full');
      await cover.evaluate((node) => (node as HTMLImageElement).decode());
      const selected = new URL(
        await cover.evaluate((node) => (node as HTMLImageElement).currentSrc),
      );
      check(
        'SSR 封面按手机宽度加载并保留版本，核心脚本前已显示',
        selected.search === '?w=480&v=demo' &&
          (await cover.evaluate((node) => getComputedStyle(node).opacity === '1')),
        selected.pathname + selected.search,
      );
      check(
        '没有重复下载封面展示图',
        await page.evaluate(
          (name) =>
            performance.getEntriesByType('resource').filter((entry) => {
              const url = new URL(entry.name);
              return url.pathname.endsWith(name) && url.searchParams.get('w') !== '20';
            }).length === 1,
          uploadName,
        ),
      );
      core.resolve();
      const copy = page.locator('.post-content .copy-code');
      await copy.click();
      check(
        '水合前首次点击可复制正文代码',
        (await page.evaluate(() => navigator.clipboard.readText())).trim() === 'print(1)',
      );
      await cover.click();
      await page.locator('.lightbox-overlay').waitFor({ state: 'visible' });
      check(
        '封面灯箱打开原图',
        (await page.locator('[aria-label="下载原图"]').getAttribute('href')) ===
          `/uploads/${uploadName}`,
      );
      await page.keyboard.press('Escape');
      await page.locator('.lightbox-overlay').waitFor({ state: 'detached' });
      await page.getByAltText('正文插图').click();
      await page.locator('.lightbox-overlay').waitFor({ state: 'visible' });
      await page.keyboard.press('Escape');
      check('水合前可打开正文灯箱', !(await page.locator('html[data-hydrated]').count()));
      wasm.resolve();
      await hydrated(page);
      check('水合后复制按钮唯一', (await copy.count()) === 1);
      check(
        '普通文章不下载运行器正文分包',
        await page.evaluate(() =>
          performance
            .getEntriesByType('resource')
            .every((entry) => !entry.name.includes('runnable_article_body')),
        ),
      );
    } finally {
      css.resolve();
      core.resolve();
      wasm.resolve();
      await ctx.close();
    }
  }

  // 直开含运行器的文章，分包迟到时也要保留 SSR 源码并完成水合。
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    const log = instrument(page);
    const runner = Promise.withResolvers<void>();
    try {
      await page.route('**/split_runnable_article_body_*.wasm', async (route) => {
        await runner.promise;
        await route.continue();
      });
      await page.goto(`${base}/post/split-runner`, { waitUntil: 'commit' });
      const code = page.locator('.runner .runner-placeholder-code code');
      check('运行器分包下载前已显示源码', (await code.textContent()) === 'print(1)');
      runner.resolve();
      await hydrated(page);
      check(
        '含运行器的文章加载分包并正常水合',
        log.wasm.some((p) => p.includes('runnable_article_body')) && scriptErrors(log).length === 0,
        scriptErrors(log).join(' | '),
      );
    } finally {
      runner.resolve();
      await ctx.close();
    }
  }

  // 文章目录不等水合：增强脚本接管 scroll-spy、阅读进度与悬浮条开合，水合不打断已打开的浮层。
  {
    const ctx = await browser.newContext({ viewport: { width: 390, height: 844 } });
    const page = await ctx.newPage();
    const log = instrument(page);
    const wasm = Promise.withResolvers<void>();
    const notHydrated = async () => (await page.locator('html[data-hydrated]').count()) === 0;
    try {
      await page.route('**/*.wasm', async (route) => {
        await wasm.promise;
        await route.continue();
      });
      await page.goto(`${base}/post/split-toc`, { waitUntil: 'domcontentloaded' });
      const pill = page.locator('#post-toc-pill');
      const current = page.locator('.toc-pill-current');
      await page
        .locator('.toc-pill-percent')
        .filter({ hasText: /^\d+%$/ })
        .waitFor();
      // 把第二节放进探测带（视口顶下 80px ~ 30vh）。
      await page.evaluate(() => {
        const heading = document.getElementById('toc-two')!;
        window.scrollTo(0, heading.getBoundingClientRect().top + window.scrollY - 120);
      });
      await page.waitForFunction(
        () => document.querySelector('.toc-pill-current')?.textContent === '第二节',
      );
      check(
        '水合前目录跟随阅读位置',
        (await notHydrated()) &&
          (await page.locator('.toc-pill-percent').textContent()) !== '0%' &&
          (await page.locator('.toc-sidebar a.active').getAttribute('href')) === '#toc-two',
      );

      await pill.click();
      await page.locator('.post-toc.is-open').waitFor();
      await page.waitForFunction(() => document.activeElement?.id === 'post-toc');
      await page.keyboard.press('Escape');
      await page.waitForFunction(
        () =>
          !document.querySelector('.post-toc.is-open') &&
          document.activeElement?.id === 'post-toc-pill',
      );
      await pill.click();
      await page.locator('.toc-sidebar a[href="#toc-one"]').click();
      await page.waitForFunction(() => !document.querySelector('.post-toc.is-open'));
      await page.waitForFunction(() => location.hash === '#toc-one');
      await page.waitForFunction(
        () => document.querySelector('.toc-pill-current')?.textContent === '第一节',
      );
      check('水合前悬浮条可开合，选中小节后收起并跳转', await notHydrated());

      // 页头菜单是原生 popover：水合前可开合。
      const menu = page.locator('#mobile-nav-menu');
      await page.getByRole('button', { name: '打开导航' }).click();
      await menu.waitFor({ state: 'visible' });
      await page.keyboard.press('Escape');
      await menu.waitFor({ state: 'hidden' });
      check('水合前页头菜单可开合', await notHydrated());

      await pill.click();
      await page.locator('.post-toc.is-open').waitFor();
      wasm.resolve();
      await hydrated(page);
      check(
        '水合不收起已打开的目录',
        (await page.locator('.post-toc.is-open').count()) === 1 &&
          (await pill.getAttribute('aria-expanded')) === 'true' &&
          (await current.textContent()) === '第一节',
      );
      await page.locator('.toc-scrim').click({ position: { x: 20, y: 200 } });
      await page.waitForFunction(() => !document.querySelector('.post-toc.is-open'));
      await pill.click();
      await page.locator('.post-toc.is-open').waitFor();
      await page.locator('.toc-sidebar-close').click();
      await page.waitForFunction(() => !document.querySelector('.post-toc.is-open'));
      const pillClosed = (await pill.getAttribute('aria-expanded')) === 'false';
      await page.getByRole('button', { name: '打开导航' }).click();
      await page.locator('#mobile-nav-menu a[href="/archives"]').click();
      await page.waitForURL(`${base}/archives`);
      await page.locator('#mobile-nav-menu').waitFor({ state: 'hidden' });
      check(
        '水合后目录照常开合，菜单选中栏目后跳转并收起，无脚本错误',
        pillClosed && scriptErrors(log).length === 0,
        scriptErrors(log).join(' | '),
      );
    } finally {
      wasm.resolve();
      await ctx.close();
    }
  }

  // 1. 直开 /：主包 + 首页分包，不含文章/后台/登录/图鉴分包。
  {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    const log = instrument(page);
    await page.goto(`${base}/`);
    await hydrated(page);
    check(
      '1 首页直开：加载主包与首页分包',
      log.wasm.includes(mainWasm) && log.wasm.some((p) => p.includes('home_route')),
      names(log.wasm),
    );
    check(
      '1 首页不加载文章/后台/登录/图鉴分包',
      !log.wasm.some((p) =>
        ['post_route', 'admin', 'login', 'showcase'].some((s) => p.includes(s)),
      ),
      names(log.wasm),
    );
    check('1 首页无脚本错误', scriptErrors(log).length === 0, scriptErrors(log).join(' | '));
    check('1 首页无 ≥400 响应', log.failed.length === 0, log.failed.join(', '));
    const markdownStyles = page.locator(
      'head link[href^="/highlight.css"], head link[href^="/katex/katex.min.css"]',
    );
    check('1 首页不加载正文高亮与公式样式', (await markdownStyles.count()) === 0);

    // 2. SPA 导航：页面不重载、主包不再请求，只增量拉文章分包。
    await page.evaluate(() => {
      (window as Window & { __marker?: number }).__marker = 1;
    });
    log.wasm.length = 0;
    await page.locator('a[href="/post/split-a"]').first().click();
    await page.waitForURL(`${base}/post/split-a`);
    await page.waitForSelector('.post-content', { timeout: 15000 });
    await page.waitForLoadState('networkidle');
    check(
      '2 SPA 导航保留页面状态',
      (await page.evaluate(() => (window as Window & { __marker?: number }).__marker)) === 1,
    );
    check(
      '2 导航按需加载文章分包且不再请求主包',
      log.wasm.some((p) => p.includes('post_route')) && !log.wasm.includes(mainWasm),
      names(log.wasm),
    );
    check('2 SPA 导航无脚本错误', scriptErrors(log).length === 0, scriptErrors(log).join(' | '));
    check(
      '2 导航到带代码和公式的文章加载两份样式',
      (await markdownStyles.evaluateAll(
        (links) => links.filter((link) => (link as HTMLLinkElement).sheet).length,
      )) === 2,
    );
    await ctx.close();
  }

  // 3. SSR 头部、404、缓存命中后的水合。
  {
    const first = await fetch(`${base}/post/split-a`);
    const body = await first.text();
    const head = body.slice(0, body.indexOf('</head>'));
    check(
      '3 文章 SSR 在 head 声明两份正文样式',
      head.includes('href="/highlight.css?v=') && head.includes('href="/katex/katex.min.css?v='),
    );
    for (const [route, codeStyle] of [
      ['/post/split-b', false],
      ['/post/split-c', true],
      ['/login', false],
    ] as const) {
      const html = await (await fetch(`${base}${route}`)).text();
      const pageHead = html.split('</head>', 1)[0];
      check(
        `3 ${route} 只声明正文所需的样式`,
        pageHead.includes('href="/highlight.css?v=') === codeStyle &&
          !pageHead.includes('href="/katex/katex.min.css?v='),
      );
    }
    check(
      '3 文章 SSR：200 且 <head> 含文章标题',
      first.status === 200 && /<title>[^<]*拆分验收 A/.test(head),
    );
    const resolved = [...body.matchAll(/__RESOLVED_RESOURCES\[\d+\] = ("(?:[^"\\]|\\.)*")/g)].map(
      (m) => m[1],
    );
    check(
      '3 文章 SSR：每份路由数据只序列化一次',
      resolved.length > 0 && new Set(resolved).size === resolved.length,
      `${resolved.length} 份，去重后 ${new Set(resolved).size}`,
    );
    // 只为当前路由预载视图分包（app::HydrationScriptsWithPreload）：不展开 SSR 期间调用过的
    // 取数函数分包（以前首页会展开数百条，与 CSS 抢带宽，见 docs/首屏性能实测-2026-10-28.md）。
    const homeBody = await (await fetch(`${base}/`)).text();
    for (const [route, routeHead, view] of [
      ['/', homeBody.slice(0, homeBody.indexOf('</head>')), 'split___home_route_view_'],
      ['/post/split-a', head, 'split___post_route_view_'],
    ]) {
      const wasmPreloads = routeHead.match(/<link[^>]*type="application\/wasm"[^>]*>/g) ?? [];
      check(
        `3 ${route} 头部预载主包与本路由视图分包，不含取数函数分包`,
        wasmPreloads.some((l) => l.includes(mainWasm)) &&
          wasmPreloads.some((l) => l.includes(`/pkg/${view}`)) &&
          !wasmPreloads.some((l) => l.includes('/pkg/split_fetch_')),
        `${wasmPreloads.length} 条`,
      );
      check(
        `3 ${route} 头部 modulepreload 分包加载器`,
        routeHead.includes(`<link rel="modulepreload" href="/pkg/__wasm_split.${hashes.split}.js"`),
      );
    }
    for (const entry of [mainWasm, `/pkg/yggdrasil.${hashes.js}.js`]) {
      const r = await fetch(`${base}${entry}`);
      await r.arrayBuffer();
      check(
        `3 内容寻址入口 ${entry} 为 immutable`,
        r.status === 200 && (r.headers.get('cache-control') || '').includes('immutable'),
        `status=${r.status} cache-control=${r.headers.get('cache-control')}`,
      );
    }
    // 固定路径的样式与脚本带内容版本号（static_assets）：当前版本 immutable，旧版本号仍要校验。
    const style = homeBody.match(
      /<link rel="stylesheet" href="(\/style\.css\?v=[0-9a-f]{16})"/,
    )?.[1];
    const styleCurrent = style ? await fetch(`${base}${style}`) : undefined;
    const css = await styleCurrent?.text();
    check(
      '3 版本化样式为 immutable',
      styleCurrent?.status === 200 &&
        (styleCurrent.headers.get('cache-control') || '').includes('immutable'),
      `${style ?? '首页没有带版本号的 /style.css'} cache-control=${styleCurrent?.headers.get('cache-control')}`,
    );
    check(
      '3 站点样式包含导航和主题动画，页面声明跨文档过渡',
      !homeBody.includes(oldCoreStyle) &&
        homeBody.includes('@view-transition{navigation:auto}') &&
        !fs.existsSync(path.join(SITE, oldCoreStyle.slice(1))) &&
        css?.includes('::view-transition-new(vt-section-content)') === true &&
        css.includes('@keyframes tt-expand'),
    );
    const styleStale = await fetch(`${base}/style.css?v=0000000000000000`);
    await styleStale.arrayBuffer();
    check(
      '3 旧版本号的样式每次校验',
      styleStale.headers.get('cache-control') === 'public, no-cache',
      `cache-control=${styleStale.headers.get('cache-control')}`,
    );
    const versions = homeBody.match(
      /<script[^>]*id="ygg-asset-versions"[^>]*>([^<]*)<\/script>/,
    )?.[1];
    check(
      '3 版本表含按需加载的浏览器库',
      !!versions &&
        '/xterm/terminal.js' in JSON.parse(versions) &&
        '/tiptap/editor.js' in JSON.parse(versions) &&
        '/tiptap/comment.js' in JSON.parse(versions) &&
        '/tiptap/comment.css' in JSON.parse(versions),
      versions ?? '缺少版本表',
    );
    const missing = await fetch(`${base}/post/no-such`);
    await missing.text();
    check('3 未知文章返回 404', missing.status === 404, `status=${missing.status}`);
    const badPage = await fetch(`${base}/page/abc`);
    const badPageBody = await badPage.text();
    check(
      '3 非法页码返回 404 且不带文章数据',
      badPage.status === 404 && !badPageBody.includes('\\"posts\\":['),
      `status=${badPage.status}`,
    );
    const badPageAgain = await fetch(`${base}/page/abc`);
    await badPageAgain.text();
    check(
      '3 非法页码不进 SSR 缓存',
      badPageAgain.status === 404 && badPageAgain.headers.get('x-ssr-cache') !== 'HIT',
      `status=${badPageAgain.status} x-ssr-cache=${badPageAgain.headers.get('x-ssr-cache')}`,
    );
    const second = await fetch(`${base}/post/split-a`);
    await second.text();
    check(
      '3 第二次请求命中 SSR 缓存',
      second.headers.get('x-ssr-cache') === 'HIT',
      `x-ssr-cache=${second.headers.get('x-ssr-cache')}`,
    );
    const ctx = await browser.newContext();
    const cachedPage = await ctx.newPage();
    const cachedLog = instrument(cachedPage);
    const resp = await cachedPage.goto(`${base}/post/split-a`);
    await hydrated(cachedPage);
    check(
      '3 缓存命中页正常水合',
      (await resp!.allHeaders())['x-ssr-cache'] === 'HIT' && scriptErrors(cachedLog).length === 0,
      scriptErrors(cachedLog).join(' | '),
    );
    await cachedPage.close();
    const page = await ctx.newPage();
    const log = instrument(page);
    await page.goto(`${base}/post/split-b`);
    await hydrated(page);
    const comment = page.getByRole('form', { name: '发表评论', exact: true });
    await comment.scrollIntoViewIfNeeded();
    const textbox = comment.getByRole('textbox', { name: '评论内容' });
    await textbox.waitFor();
    await textbox.fill('发布验收评论草稿');
    check(
      '3 纯文本评论只下载独立编辑器且可以输入',
      log.tiptap.toSorted().join(',') === '/tiptap/comment.css,/tiptap/comment.js' &&
        (await page.locator('link[href^="/katex/katex.min.css"]').count()) === 0 &&
        (await textbox.textContent()) === '发布验收评论草稿' &&
        scriptErrors(log).length === 0,
      log.tiptap.join(', '),
    );
    const renderMarkdown = '$\\ce{H2O}$\n\n```python\ndef greet():\n    pass\n```';
    await page.evaluate((markdown) => {
      const { TiptapCommentEditor } = window as typeof window & {
        TiptapCommentEditor: {
          _instances: Map<HTMLElement, { setMarkdown(markdown: string): void }>;
        };
      };
      TiptapCommentEditor._instances.values().next().value?.setMarkdown(markdown);
    }, renderMarkdown);
    await comment.locator('.math-node .katex').waitFor();
    await comment.locator('pre .hljs-keyword').first().waitFor();
    const rendererPaths = ['/tiptap/code-highlighter.js', '/tiptap/math-renderer.js'];
    check(
      '3 评论出现公式和代码块后才下载两份渲染模块',
      log.tiptap
        .filter((asset) => rendererPaths.includes(asset))
        .toSorted()
        .join(',') === rendererPaths.join(','),
      log.tiptap.join(', '),
    );
    await page.evaluate(async (markdown) => {
      const browser = window as typeof window & {
        __loadBrowserLibrary(name: 'tiptap'): Promise<void>;
        TiptapEditor: {
          create(host: HTMLElement): { setMarkdown(markdown: string): void };
        };
      };
      await browser.__loadBrowserLibrary('tiptap');
      const host = document.createElement('div');
      host.id = 'test-writer-renderers';
      document.body.appendChild(host);
      browser.TiptapEditor.create(host).setMarkdown(markdown);
    }, renderMarkdown);
    const writer = page.locator('#test-writer-renderers');
    await writer.locator('.math-node .katex').waitFor();
    await writer.locator('pre .hljs-keyword').first().waitFor();
    check(
      '3 同一页面的评论与写作编辑器复用渲染模块和样式',
      log.tiptap.filter((asset) => rendererPaths.includes(asset)).length === 2 &&
        (await page.locator('link[href^="/katex/katex.min.css"]').count()) === 1 &&
        scriptErrors(log).length === 0,
      log.tiptap.join(', '),
    );
    await ctx.close();

    // 随记正文会按需声明 head 资源；空列表无法覆盖 InOrder 提前发送 head 的水合错误。
    const notesBody = await (await fetch(`${base}/notes`)).text();
    const notesHead = notesBody.slice(0, notesBody.indexOf('</head>'));
    check(
      '3 笔记 SSR：head 含正文增强脚本与灯箱资源',
      [
        '/yggdrasil-core/yggdrasil-enhance.js',
        '/lightbox/lightbox.js',
        '/lightbox/lightbox.css',
      ].every((asset) => notesHead.includes(asset)),
    );
    const notesCtx = await browser.newContext();
    const notesPage = await notesCtx.newPage();
    const notesLog = instrument(notesPage);
    await notesPage.goto(`${base}/notes`);
    await hydrated(notesPage);
    check(
      '3 公开随记直开保留正文',
      (await notesPage.locator('.note-moment .post-content').allTextContents()).sort().join('|') ===
        '随记水合正文 1|随记水合正文 2',
    );
    await notesPage.getByRole('button', { name: '主题笔记 0', exact: true }).click();
    await notesPage.getByText('没有找到相关笔记', { exact: true }).waitFor();
    await notesPage.getByRole('button', { name: '全部 2', exact: true }).click();
    await notesPage.locator('.note-moment').first().waitFor();
    await notesPage.locator('.note-moment-link').first().click();
    await notesPage.locator('.note-document').waitFor();
    check(
      '3 随记链接打开对应正文',
      (await notesPage.locator('#note-content').textContent())?.includes('随记水合正文') === true,
    );
    check(
      '3 公开随记水合后筛选与阅读可用，无脚本错误',
      scriptErrors(notesLog).length === 0,
      scriptErrors(notesLog).join(' | '),
    );
    await notesCtx.close();

    // 后台样式只随后台与组件图鉴加载：公开页不带，SPA 进入图鉴时补插。
    const anonymousAdminCss = await fetch(`${base}/admin.css`, { redirect: 'manual' });
    await anonymousAdminCss.arrayBuffer();
    check(
      '3 未登录可取后台样式（图鉴公开）',
      anonymousAdminCss.status === 200 &&
        (anonymousAdminCss.headers.get('content-type') || '').includes('text/css'),
      `status=${anonymousAdminCss.status} content-type=${anonymousAdminCss.headers.get('content-type')}`,
    );
    const aboutCtx = await browser.newContext();
    const aboutPage = await aboutCtx.newPage();
    const aboutLog = instrument(aboutPage);
    await aboutPage.goto(`${base}/about`);
    await hydrated(aboutPage);
    for (const [width, padding] of [
      [390, '24px'],
      [767, '24px'],
      [768, '48px'],
      [1440, '48px'],
    ] as const) {
      await aboutPage.setViewportSize({ width, height: 900 });
      const layout = await aboutPage.locator('.site-shell > main').evaluate((main) => ({
        maxWidth: getComputedStyle(main).maxWidth,
        padding: getComputedStyle(main).paddingBlockStart,
        pageWidth: document.documentElement.scrollWidth,
      }));
      check(
        `3 前台主区在 ${width}px 的宽度和间距`,
        layout.maxWidth === '880px' && layout.padding === padding && layout.pageWidth <= width,
        JSON.stringify(layout),
      );
    }
    check(
      '3 公开页不带后台样式',
      (await aboutPage.evaluate(() => document.getElementById('ygg-admin-css'))) === null,
    );
    await aboutPage.click('a[href="/about/components"]');
    await aboutPage.waitForURL(`${base}/about/components`);
    const showcaseStyled = await aboutPage
      .waitForFunction(
        () =>
          (document.getElementById('ygg-admin-css') as HTMLLinkElement | null)?.sheet?.cssRules
            .length,
        undefined,
        { timeout: 15_000 },
      )
      .then(
        () => true,
        () => false,
      );
    check('3 SPA 进入组件图鉴补载后台样式', showcaseStyled);
    // 地址和样式可能先于懒加载视图就绪，此时主区仍沿用旧页面的宽度。
    await aboutPage.locator('.site-shell > main > .showcase-gallery').waitFor();
    const showcaseMaxWidth = await aboutPage
      .locator('.site-shell > main')
      .evaluate((main) => getComputedStyle(main).maxWidth);
    check('3 组件图鉴主区使用宽版布局', showcaseMaxWidth === '1152px', showcaseMaxWidth);
    check(
      '3 SPA 进入组件图鉴无脚本错误',
      scriptErrors(aboutLog).length === 0,
      scriptErrors(aboutLog).join(' | '),
    );
    await aboutCtx.close();
  }

  // 4. 后台：登录态加载后台分包，未登录 302 到 /login。
  {
    const ctx = await browser.newContext();
    await ctx.addCookies([
      { name: 'session', value: sessionToken, url: base, httpOnly: true, sameSite: 'Lax' },
    ]);
    const page = await ctx.newPage();
    const log = instrument(page);
    await page.goto(`${base}/admin/posts`);
    await hydrated(page);
    check(
      '4 后台直开加载后台分包',
      log.wasm.some((p) => p.includes('admin')),
      names(log.wasm),
    );
    const adminRules = await page.evaluate(
      () =>
        (document.getElementById('ygg-admin-css') as HTMLLinkElement | null)?.sheet?.cssRules
          .length ?? 0,
    );
    check('4 后台直开带后台样式', adminRules > 0, `cssRules=${adminRules}`);
    check('4 后台无脚本错误', scriptErrors(log).length === 0, scriptErrors(log).join(' | '));
    await page.goto(`${base}/admin/write`);
    await hydrated(page);
    await page.locator('#tiptap-editor .ProseMirror').waitFor();
    await page.locator('#tiptap-editor .tiptap-toggle-btn').click();
    check(
      '4 后台只下载写作编辑器且可切换源码',
      log.tiptap.toSorted().join(',') === '/tiptap/editor.css,/tiptap/editor.js' &&
        (await page.locator('link[href^="/katex/katex.min.css"]').count()) === 0 &&
        (await page.locator('#tiptap-editor .tiptap-source-textarea').isVisible()) &&
        scriptErrors(log).length === 0,
      log.tiptap.join(', '),
    );
    await page.goto(`${base}/admin/system`);
    await hydrated(page);
    await Promise.all([
      page.waitForResponse(
        (response) => /\/codemirror\/chunks\/sql\./.test(response.url()) && response.ok(),
      ),
      page.waitForResponse(
        (response) => /\/codemirror\/chunks\/vim\./.test(response.url()) && response.ok(),
      ),
      page.getByText('SQL 控制台', { exact: true }).first().click(),
    ]);
    await page.locator('.cm-editor').waitFor();
    check(
      '4 SQL 控制台加载 SQL 与 Vim 分包，跳过其他语言',
      log.codemirror.includes('/codemirror/editor-module.js') &&
        !log.codemirror.some((file) => /\/(go|rust|javascript|python)\./.test(file)) &&
        scriptErrors(log).length === 0,
      log.codemirror.join(', '),
    );
    await ctx.close();
    const anonymous = await fetch(`${base}/admin`, { redirect: 'manual' });
    check(
      '4 未登录 GET /admin → 302 /login',
      anonymous.status === 302 && anonymous.headers.get('location') === '/login',
      `status=${anonymous.status} location=${anonymous.headers.get('location')}`,
    );
  }

  // 5. 滚动发布：已删除的旧分包从上一发布目录兜底。
  {
    const r = await fetch(`${base}/pkg/${legacy}`);
    await r.arrayBuffer();
    check(
      '5 旧分包由 previous-public 兜底',
      r.status === 200 &&
        r.headers.get('x-previous-release') === '1' &&
        (r.headers.get('cache-control') || '').includes('immutable'),
      `status=${r.status} x-previous-release=${r.headers.get('x-previous-release')} cache-control=${r.headers.get('cache-control')}`,
    );
    for (const [asset, cacheControl] of [
      [oldParser, 'public, max-age=31536000, immutable'],
      ['/codemirror/editor.js', 'public, no-cache'],
      [oldCoreStyle, 'public, no-cache'],
    ]) {
      const previousResponse = await fetch(`${base}${asset}`);
      await previousResponse.text();
      check(
        `5 早先页面可加载 ${asset}`,
        previousResponse.ok &&
          previousResponse.headers.get('x-previous-release') === '1' &&
          previousResponse.headers.get('cache-control') === cacheControl,
      );
    }
  }

  // 6. 体积门槛：每条路由直开所需 .wasm 的 Brotli 字节数之和。
  {
    const sizes: Record<string, { files: string[]; brotli_bytes: number }> = {};
    for (const route of SIZE_ROUTES) {
      const ctx = await browser.newContext();
      const page = await ctx.newPage();
      const log = instrument(page);
      await page.goto(`${base}${route}`);
      await hydrated(page);
      const files = [...new Set(log.wasm)].sort();
      // 水合要的分包都在头部预载，不用等主包实例化后再多等一轮；预载与加载器的 fetch 凭据
      // 模式一致时浏览器复用预载响应，每个 .wasm 只请求一次。
      const preloaded = await page.$$eval('link[rel="preload"][type="application/wasm"]', (links) =>
        links.map((l) => new URL((l as HTMLLinkElement).href).pathname),
      );
      const notPreloaded = files.filter((f) => !preloaded.includes(f));
      check(
        `6 ${route} 水合所需 .wasm 都已预载`,
        notPreloaded.length === 0,
        notPreloaded.length ? `未预载 ${names(notPreloaded)}` : `${preloaded.length} 条`,
      );
      check(
        `6 ${route} 预载被复用，每个 .wasm 只请求一次`,
        log.wasm.length === files.length,
        `${log.wasm.length} 次请求 / ${files.length} 个文件`,
      );
      let brotli = 0;
      for (const file of files) {
        const br = path.join(SITE, `${file}.br`);
        if (!fs.existsSync(br)) throw new Error(`缺 .br 旁车：${file}`);
        brotli += fs.statSync(br).size;
      }
      sizes[route] = { files: files.map((f) => f.replace('/pkg/', '')), brotli_bytes: brotli };
      await ctx.close();
    }
    fs.writeFileSync(path.join(artifacts, 'sizes.json'), JSON.stringify(sizes, null, 2) + '\n');
    for (const [route, info] of Object.entries(sizes)) {
      check(
        `6 体积 ${route} ≤ ${SIZE_LIMIT}`,
        info.brotli_bytes <= SIZE_LIMIT,
        `${info.brotli_bytes} B；${info.files.join(', ')}`,
      );
      check(
        `6 分包数 ${route} ≤ ${WASM_FILE_LIMIT}`,
        info.files.length <= WASM_FILE_LIMIT,
        `${info.files.length} 个 .wasm`,
      );
    }
  }
}

main()
  .catch((error) => {
    console.error(error);
    results.push({ name: 'runtime', ok: false, detail: String(error) });
  })
  .finally(async () => {
    await cleanup();
    const failed = results.filter((r) => !r.ok);
    console.log(
      `\n${results.length - failed.length}/${results.length} 通过；产物目录 ${artifacts}`,
    );
    if (failed.length) {
      console.log('失败项：');
      for (const f of failed) console.log(`  - ${f.name}${f.detail ? `：${f.detail}` : ''}`);
      process.exitCode = 1;
    }
  });
