#!/usr/bin/env bun
// 使用实际发布包验证路由、浏览器交互、资源、缓存与滚动更新。
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import type * as Playwright from 'playwright';
import {
  launchBrowser,
  type PageWatch,
  waitPageReady,
  waitSettled,
  watchPage,
  withPage,
} from './lib/pw.ts';
import { EnvGuard, freePort, ROOT, startAppServer, startPostgres } from './lib/test-env.ts';

const RELEASE_OUT = path.resolve(ROOT, process.env.RELEASE_OUT || 'target/release-dist');
const SITE = path.join(RELEASE_OUT, 'public');
const SERVER_BIN = path.join(RELEASE_OUT, 'server');
const PUBLIC_ROUTES = [
  '/',
  '/page/2',
  '/post/split-a',
  '/archives',
  '/tags',
  '/tags/split',
  '/notes',
  '/notes/book/1',
  '/notes/split-moment-1?book=1',
  '/about',
  '/about/components',
  '/about/components/button',
  '/about/writing',
  '/friends',
  '/changelog',
  '/search',
  '/login',
  '/register',
];
const ADMIN_ROUTES = [
  '/admin',
  '/admin/assets',
  '/admin/comments',
  '/admin/comments/2',
  '/admin/friends',
  '/admin/logs',
  '/admin/mcp',
  '/admin/notebooks',
  '/admin/notes',
  '/admin/notes/new',
  '/admin/notes/edit/1',
  '/admin/posts',
  '/admin/posts/trash',
  '/admin/preview/split-a',
  '/admin/profile',
  '/admin/runner',
  '/admin/settings',
  '/admin/system',
  '/admin/write',
  '/admin/write/3',
];

const artifacts = path.resolve(
  process.env.REGRESSION_ARTIFACT_DIR ||
    path.join(ROOT, 'target/regressions', `${Date.now()}-release`),
);
fs.mkdirSync(artifacts, { recursive: true });
const guard = new EnvGuard('ygg-release-');

const results: { name: string; ok: boolean; detail: string }[] = [];
const check = (name: string, ok: boolean, detail = '') => {
  results.push({ name, ok: !!ok, detail });
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? `  — ${detail}` : ''}`);
};
const scriptErrors = (log: PageWatch) =>
  [
    ...log.errors.map((e) => `pageerror: ${e}`),
    ...log.consoleErrors.map((e) => `console: ${e}`),
  ].filter((e) => !e.includes('Failed to load resource'));
const names = (paths: string[]) => paths.map((p) => p.replace('/pkg/', '')).join(', ');
async function holdRoute(page: Playwright.Page, pattern: string) {
  const gate = Promise.withResolvers<void>();
  await page.route(pattern, async (route) => {
    await gate.promise;
    await route.continue();
  });
  return gate;
}

async function main() {
  for (const required of [SERVER_BIN, SITE, path.join(SITE, 'release-manifest.json')]) {
    if (!fs.existsSync(required)) throw new Error(`缺少 ${required}，先运行 make build`);
  }
  const files = fs.readdirSync(SITE, { recursive: true, encoding: 'utf8' });
  const legacyFiles = files.filter(
    (file) => file.startsWith('pkg/') || /\.wasm(\.br)?$/.test(file),
  );
  check(
    '0 发布包无旧浏览器运行时',
    legacyFiles.length === 0 && !fs.existsSync(path.join(RELEASE_OUT, 'hash.txt')),
    legacyFiles.join(', '),
  );

  const sourceMaps = fs
    .readdirSync(SITE, { recursive: true, encoding: 'utf8' })
    .filter((f) => /\.(?:js|css)\.map$/.test(f));
  check('0 发布浏览器资产不包含 source map', sourceMaps.length === 0, sourceMaps.join(', '));
  const commentBytes = fs.statSync(path.join(SITE, 'tiptap/comment.js.br')).size;
  const editorBytes = fs.statSync(path.join(SITE, 'tiptap/editor.js.br')).size;
  check(
    '0 评论编辑器 JS 比后台编辑器小',
    commentBytes < editorBytes,
    `${commentBytes} / ${editorBytes} B`,
  );

  const pg = await startPostgres(guard, {
    prefix: 'ygg-release',
    dbName: 'ygg_release_test',
    hint: artifacts,
  });
  const appPort = await freePort();
  const base = `http://127.0.0.1:${appPort}`;
  const previous = path.join(guard.runtime, 'previous-public');
  const legacy = 'legacy_chunk.AbCdEfGhIjKlMnOpQrStUv.wasm';
  const oldParser = '/codemirror/chunks/python.oldChunk1234.js';
  const oldCoreStyle = '/yggdrasil-core/yggdrasil-core.css';
  const oldCoreScript = '/yggdrasil-core/yggdrasil-core.js';
  const oldEnhance = '/yggdrasil-core/yggdrasil-enhance.js';
  const oldEnhanceSource = 'window.legacyEnhance = true;';
  const oldEnhanceDigest = createHash('sha256').update(oldEnhanceSource).digest('hex');
  for (const [rel, content] of [
    [`pkg/${legacy}`, Buffer.alloc(16, 7)],
    [oldParser.slice(1), 'export {};'],
    ['codemirror/editor.js', 'var CodeMirrorEditor = {};'],
    [oldCoreStyle.slice(1), '.legacy-style{}'],
    [oldCoreScript.slice(1), 'window.legacyCore = true;'],
    [oldEnhance.slice(1), oldEnhanceSource],
  ] as const) {
    const dest = path.join(previous, rel);
    fs.mkdirSync(path.dirname(dest), { recursive: true });
    fs.writeFileSync(dest, content);
  }
  fs.writeFileSync(
    path.join(previous, 'release-manifest.json'),
    JSON.stringify({
      format_version: 2,
      assets: [{ path: oldEnhance, sha256: oldEnhanceDigest, bytes: oldEnhanceSource.length }],
    }),
  );
  fs.mkdirSync(path.join(guard.runtime, 'uploads'));

  await startAppServer(guard, {
    bin: SERVER_BIN,
    cwd: guard.runtime,
    env: {
      ...pg.pgEnv,
      DATABASE_URL: pg.dbUrl('ygg_release_test'),
      IP: '127.0.0.1',
      PORT: String(appPort),
      APP_BASE_URL: base,
      COOKIE_SECURE: 'false',
      SSR_CACHE_SECS: '60',
      YGG_SITE_ROOT: SITE,
      MCP_TOKEN_ENC_KEY: '42'.repeat(32),
      ADMIN_USERNAME: '',
      ADMIN_PASSWORD: '',
      ADMIN_EMAIL: '',
      YGG_PREVIOUS_PUBLIC_DIR: previous,
    },
    base,
    stdoutLog: path.join(artifacts, 'server.log'),
    stderrLog: path.join(artifacts, 'server-error.log'),
    label: 'release server',
    hint: artifacts,
  });

  const sessionToken = 'release-split-admin';
  const tokenHash = createHash('sha256').update(sessionToken).digest('hex');
  const uploadName = 'reading-cover.webp';
  fs.copyFileSync(
    path.join(SITE, 'images/samples/clay-circle.webp'),
    path.join(guard.runtime, 'uploads', uploadName),
  );
  const code = '```python\nprint(1)\n```';
  const plain = '<p>拆分验收正文</p>';
  const highlighted = '<pre><code class="language-python">print(1)\n</code></pre>';
  const image = '<img src="/images/samples/clay-circle.webp" alt="正文插图">';
  const math = '<p><span class="katex"><span class="katex-html">x²</span></span></p>';
  const footnote =
    '<aside class="footnote-definition" id="fn:layout"><sup class="footnote-definition-label">1</sup> ' +
    `<p>${'多段脚注的第一段需要在窄屏上自然换行。'.repeat(5)}</p><p>脚注末段。</p>\n` +
    '<a class="fn-backref" href="#fnref:layout-1">↩</a> ' +
    '<a class="fn-backref" href="#fnref:layout-2">↩<sup class="fn-backref-num">2</sup></a></aside>';
  const postsSql = (
    [
      ['split-a', '拆分验收 A', 3],
      ['split-b', '拆分验收 B', 2],
      ['split-c', '拆分验收 C', 1],
    ] as const
  )
    .map(
      ([
        slug,
        title,
        id,
      ]) => `INSERT INTO posts(id,author_id,title,slug,summary,content_md,content_html,status,published_at)
VALUES(${id},1,'${title}','${slug}','拆分验收摘要','拆分验收正文\n\n${code}','${plain}${id === 2 ? '' : highlighted}${id === 3 ? math : ''}${id === 1 ? image + footnote : ''}','published',NOW() - INTERVAL '${id} hour');
INSERT INTO post_tags(post_id,tag_id) VALUES(${id},1);`,
    )
    .join('\n');
  const fixture = path.join(guard.runtime, 'fixture.sql');
  fs.writeFileSync(
    fixture,
    `INSERT INTO users(id,username,email,password_hash,role) VALUES(1,'splitadmin','split@test.invalid','unused','admin');
INSERT INTO sessions(user_id,token_hash,expires_at) VALUES(1,'${tokenHash}',NOW()+INTERVAL '1 hour');
INSERT INTO tags(id,name) VALUES(1,'split');
${postsSql}
UPDATE posts SET cover_image='/uploads/${uploadName}?v=demo&w=900' WHERE slug='split-c';
INSERT INTO posts(id,author_id,title,slug,content_md,content_html,status,published_at)
  VALUES(4,1,'运行器验收','split-runner','${code}','<pre data-runnable="true" data-lang="python" data-source="print(1)"><code>print(1)</code></pre>','published',NOW() - INTERVAL '4 hours');
INSERT INTO posts(id,author_id,title,slug,content_md,content_html,toc_html,status,published_at)
  VALUES(5,1,'目录验收','split-toc','目录验收正文','<h2 id="toc-one">第一节</h2>' || repeat('<p>目录验收正文。</p>', 40) || '<h2 id="toc-two">第二节</h2>' || repeat('<p>目录验收正文。</p>', 40),'<ul><li><a href="#toc-one">第一节</a></li><li><a href="#toc-two">第二节</a></li></ul>','published',NOW() - INTERVAL '5 hours');
BEGIN;
INSERT INTO notes(id,owner_id,slug,version,published_version,published_at) SELECT n,1,'split-moment-' || n,1,1,NOW() FROM generate_series(1,2) n;
INSERT INTO note_revisions(note_id,version,kind,title,content_md,content_html,summary) SELECT n,1,'moment','水合随记 ' || n,'随记水合正文 ' || n,'<p>随记水合正文 ' || n || '</p>','随记水合正文 ' || n FROM generate_series(1,2) n;
INSERT INTO notebooks(id,owner_id,title,is_public) VALUES (1,1,'发布验收笔记本',true);
INSERT INTO notebook_notes(notebook_id,note_id,position) VALUES (1,1,1),(1,2,2);
SELECT setval('notes_id_seq',2);
COMMIT;
SELECT setval('users_id_seq',1); SELECT setval('posts_id_seq',5); SELECT setval('tags_id_seq',1);`,
  );
  await guard.run(['psql', '-v', 'ON_ERROR_STOP=1', '-d', 'ygg_release_test', '-f', fixture], {
    env: pg.pgEnv,
  });

  const browser = await launchBrowser();
  guard.onCleanup(() => browser.close());

  // 慢连接下，正文可在公共脚本抵达前阅读，复制与灯箱独立于评论脚本。
  await withPage(
    browser,
    {
      blockFonts: false,
      permissions: ['clipboard-read', 'clipboard-write'],
      viewport: { width: 390, height: 844 },
      deviceScaleFactor: 1,
    },
    async ({ page }) => {
      const log = watchPage(page, { base });
      const css = await holdRoute(page, '**/style.css*');
      const core = await holdRoute(page, '**/yggdrasil-public.js*');
      const article = await holdRoute(page, '**/yggdrasil-article.js*');
      try {
        await page.goto(`${base}/post/split-c`, { waitUntil: 'commit' });
        await page.locator('.post-content pre').waitFor({ state: 'attached' });
        check('阅读页样式就绪前不启动 WASM 请求', log.wasm.length === 0);
        check(
          '阅读页样式就绪前不下载评论脚本',
          log.requests.every((url) => !url.includes('/yggdrasil-article.js')),
        );
        css.resolve();
        await page.locator('.post-content pre').waitFor({ state: 'visible' });
        await page.waitForFunction(
          () => performance.getEntriesByName('first-contentful-paint').length > 0,
        );
        check('导航脚本下载前已绘制正文', true);
        check(
          '手机脚注段落纵向排列，带编号回链和末段同行',
          await page.locator('.post-content .footnote-definition').evaluate((note) => {
            const [first, last] = note.querySelectorAll('p');
            const link = note.querySelector('.fn-backref:has(.fn-backref-num)');
            if (!first || !last || !link) return false;
            const firstRect = first.getBoundingClientRect();
            const lastRect = last.getBoundingClientRect();
            const linkRect = link.getBoundingClientRect();
            return (
              lastRect.top >= firstRect.bottom &&
              Math.abs(firstRect.left - lastRect.left) < 1 &&
              linkRect.left >= lastRect.right &&
              linkRect.top < lastRect.bottom &&
              linkRect.height <= Number.parseFloat(getComputedStyle(link).lineHeight) + 1
            );
          }),
        );
        const cover = page.locator('.entry-cover .blur-img-full');
        await cover.evaluate((n) => (n as HTMLImageElement).decode());
        const selected = new URL(await cover.evaluate((n) => (n as HTMLImageElement).currentSrc));
        check(
          'SSR 封面按手机宽度加载并保留版本，核心脚本前已显示',
          selected.search === '?w=480&v=demo' &&
            (await cover.evaluate((n) => getComputedStyle(n).opacity === '1')),
          selected.pathname + selected.search,
        );
        check(
          '没有重复下载封面展示图',
          await page.evaluate(
            (name) =>
              performance.getEntriesByType('resource').filter((e) => {
                const u = new URL(e.name);
                return u.pathname.endsWith(name) && u.searchParams.get('w') !== '20';
              }).length === 1,
            uploadName,
          ),
        );
        core.resolve();
        await waitPageReady(page);
        const copy = page.locator('.post-content .copy-code');
        await copy.click();
        check(
          '评论脚本抵达前首次点击可复制正文代码',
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
        check('正文灯箱可打开，全程无需 WASM', log.wasm.length === 0);
        article.resolve();
        await page.waitForLoadState('load');
        check('评论脚本就绪后复制按钮唯一', (await copy.count()) === 1);
        check(
          '普通文章不下载运行器正文分包',
          await page.evaluate(() =>
            performance
              .getEntriesByType('resource')
              .every((e) => !e.name.includes('/yggdrasil-article-runner.js')),
          ),
        );
      } finally {
        css.resolve();
        core.resolve();
        article.resolve();
      }
    },
  );

  // 直开含运行器的文章，按需脚本迟到时仍保留 SSR 源码。
  await withPage(browser, { blockFonts: false }, async ({ page }) => {
    const log = watchPage(page);
    const runner = await holdRoute(page, '**/yggdrasil-article-runner.js*');
    try {
      await page.goto(`${base}/post/split-runner`, { waitUntil: 'commit' });
      check(
        '运行器分包下载前已显示源码',
        (await page.locator('.runner .runner-placeholder-code code').textContent()) === 'print(1)',
      );
      const loading = page.waitForResponse('**/yggdrasil-article-runner.js*');
      runner.resolve();
      const response = await loading;
      await waitPageReady(page);
      await page.locator('.runner .cm-editor').waitFor();
      check(
        '含运行器的文章加载编辑器且无需 WASM',
        response.ok() && log.wasm.length === 0 && scriptErrors(log).length === 0,
        scriptErrors(log).join(' | '),
      );
    } finally {
      runner.resolve();
    }
  });

  // 增强脚本接管目录、阅读进度与浮层，评论加载不打断浮层。
  await withPage(
    browser,
    { blockFonts: false, viewport: { width: 390, height: 844 } },
    async ({ page }) => {
      const log = watchPage(page);
      const comments = await holdRoute(page, '**/api/article/comments/*');
      const skeleton = page.locator('.comment-section .comment-skeleton-lines .skeleton').first();
      try {
        await page.goto(`${base}/post/split-toc`, { waitUntil: 'domcontentloaded' });
        const pill = page.locator('#post-toc-pill');
        const current = page.locator('.toc-pill-current');
        await skeleton.waitFor();
        await page
          .locator('.toc-pill-percent')
          .filter({ hasText: /^\d+%$/ })
          .waitFor();
        await page.evaluate(() => {
          const heading = document.getElementById('toc-two')!;
          window.scrollTo(0, heading.getBoundingClientRect().top + window.scrollY - 120);
        });
        await page.waitForFunction(
          () => document.querySelector('.toc-pill-current')?.textContent === '第二节',
        );
        check(
          '评论返回前目录跟随阅读位置',
          (await skeleton.isVisible()) &&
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
        check('评论返回前悬浮条可开合，选中小节后收起并跳转', await skeleton.isVisible());

        const menu = page.locator('#mobile-nav-menu');
        await page.getByRole('button', { name: '打开导航' }).click();
        await menu.waitFor({ state: 'visible' });
        await page.keyboard.press('Escape');
        await menu.waitFor({ state: 'hidden' });
        check('评论返回前页头菜单可开合', await skeleton.isVisible());

        await pill.click();
        await page.locator('.post-toc.is-open').waitFor();
        comments.resolve();
        await page.locator('.comment-section .comment-empty').waitFor();
        check(
          '评论更新不收起已打开的目录',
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
        await menu.waitFor({ state: 'hidden' });
        check(
          '目录照常开合，菜单选中栏目后跳转并收起，无 WASM 及脚本错误',
          pillClosed && log.wasm.length === 0 && scriptErrors(log).length === 0,
          scriptErrors(log).join(' | '),
        );
      } finally {
        comments.resolve();
      }
    },
  );

  // 1 & 2. 原生首页与文章的跨文档导航，以及旧页面内的分包复用
  await withPage(browser, { blockFonts: false }, async ({ page }) => {
    const log = watchPage(page);
    await page.goto(`${base}/`);
    await waitPageReady(page);
    check('1 首页直开无需 WASM', log.wasm.length === 0, names(log.wasm));
    check('1 首页无脚本错误', scriptErrors(log).length === 0, scriptErrors(log).join(' | '));
    check(
      '1 首页无 ≥400 响应',
      log.httpErrors.length === 0,
      log.httpErrors.map((e) => `${e.status} ${new URL(e.url).pathname}`).join(', '),
    );
    const markdownStyles = page.locator(
      'head link[href^="/highlight.css"], head link[href^="/katex/katex.min.css"]',
    );
    check('1 首页不加载正文高亮与公式样式', (await markdownStyles.count()) === 0);

    await page.locator('a[href="/post/split-a"]').first().click();
    await page.waitForURL(`${base}/post/split-a`);
    await waitPageReady(page);
    await waitSettled(page);
    check('2 首页进入文章也无需 WASM', log.wasm.length === 0, names(log.wasm));
    check(
      '2 导航到带代码和公式的文章加载两份样式',
      (await markdownStyles.evaluateAll(
        (ls) => ls.filter((l) => (l as HTMLLinkElement).sheet).length,
      )) === 2,
    );

    await page.locator('.site-nav a[href="/notes"]').click();
    await page.waitForURL(`${base}/notes`);
    await waitPageReady(page);
    await waitSettled(page);
    check('2 从文章进入笔记流也无需 WASM', log.wasm.length === 0, names(log.wasm));
    await page.goto(`${base}/about/components`);
    await waitPageReady(page);
    const search = page.locator('.showcase-search input');
    await search.fill('Button');
    await page.locator('a[href="/about/components/button"]').first().click();
    await page.waitForURL(`${base}/about/components/button`);
    await waitPageReady(page);
    await waitSettled(page);
    check('2 图鉴清单及详情均为原生页面', log.wasm.length === 0, names(log.wasm));
    check('2 图鉴详情预览已渲染', (await page.locator('#preview button').count()) > 0);
    await page.goBack();
    await page.waitForURL(`${base}/about/components`);
    await waitPageReady(page);
    await waitSettled(page);
    await page.waitForFunction(
      () => document.querySelector<HTMLInputElement>('.showcase-search input')?.value === 'Button',
    );
    check('2 返回图鉴保留筛选词', (await search.inputValue()) === 'Button');
    check('2 跨文档导航无脚本错误', scriptErrors(log).length === 0, scriptErrors(log).join(' | '));
  });

  // 3. SSR 头部、404、缓存命中、评论编辑器按需加载、公开随记与后台样式按需补载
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
      const pageHead = (await (await fetch(`${base}${route}`)).text()).split('</head>', 1)[0];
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
    check(
      '3 文章 SSR：正文只输出一次，无水合数据或 WASM 预载',
      body.split('<p>拆分验收正文</p>').length === 2 &&
        !body.includes('__RESOLVED_RESOURCES') &&
        !head.includes('application/wasm'),
    );

    const homeBody = await (await fetch(`${base}/`)).text();
    check(
      '3 首页与文章首屏不加载后台样式',
      !homeBody.includes('href="/admin.css') && !head.includes('href="/admin.css'),
    );
    for (const route of ['/about/components', '/about/components/button']) {
      const markup = await (await fetch(`${base}${route}`)).text();
      check(
        `3 ${route} 直接输出内容与版本化交互脚本`,
        markup.includes('yggdrasil-showcase.js?v=') &&
          markup.includes('admin.css?v=') &&
          markup.includes('组件图鉴') &&
          !/(?:\/pkg\/|application\/wasm)/.test(markup),
      );
    }
    const oldCatalogue = await fetch(`${base}/api/get_showcase_data`, {
      method: 'POST',
      headers: { Origin: base, 'Content-Type': 'application/json' },
      body: '{}',
    });
    check('3 退役的图鉴 JSON 接口返回 404', oldCatalogue.status === 404);
    const searchPalette = await (await fetch(`${base}/about/components/search-palette`)).text();
    check('3 原生搜索面板示例显示 HTML', searchPalette.includes('>HTML</'));
    const style = homeBody.match(
      /<link rel="stylesheet" href="(\/style\.css\?v=[0-9a-f]{16})"/,
    )?.[1];
    const styleCurrent = style ? await fetch(`${base}${style}`) : undefined;
    const css = await styleCurrent?.text();
    check(
      '3 版本化样式为 immutable',
      styleCurrent?.status === 200 &&
        (styleCurrent.headers.get('cache-control') || '').includes('immutable'),
      `${style ?? '缺少版本号'} cache-control=${styleCurrent?.headers.get('cache-control')}`,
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
    const versions = body.match(/<script[^>]*id="ygg-asset-versions"[^>]*>([^<]*)<\/script>/)?.[1];
    check(
      '3 版本表含按需加载的浏览器库',
      !!versions &&
        [
          '/xterm/terminal.js',
          '/tiptap/editor.js',
          '/tiptap/comment.js',
          '/tiptap/comment.css',
        ].every((k) => k in JSON.parse(versions)),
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

    await withPage(browser, { blockFonts: false }, async ({ context, page }) => {
      const cachedLog = watchPage(page);
      const resp = await page.goto(`${base}/post/split-a`);
      await waitPageReady(page);
      check(
        '3 缓存命中页正常就绪且无 WASM',
        (await resp!.allHeaders())['x-ssr-cache'] === 'HIT' &&
          cachedLog.wasm.length === 0 &&
          scriptErrors(cachedLog).length === 0,
        scriptErrors(cachedLog).join(' | '),
      );

      const p2 = await context.newPage();
      const log = watchPage(p2);
      await p2.goto(`${base}/post/split-b`);
      await waitPageReady(p2);
      const comment = p2.getByRole('form', { name: '发表评论', exact: true });
      await comment.scrollIntoViewIfNeeded();
      const textbox = comment.getByRole('textbox', { name: '评论内容' });
      await textbox.waitFor();
      await textbox.fill('发布验收评论草稿');
      check(
        '3 纯文本评论只下载独立编辑器且可以输入',
        log.tiptap.toSorted().join(',') === '/tiptap/comment.css,/tiptap/comment.js' &&
          (await p2.locator('link[href^="/katex/katex.min.css"]').count()) === 0 &&
          (await textbox.textContent()) === '发布验收评论草稿' &&
          scriptErrors(log).length === 0,
        log.tiptap.join(', '),
      );
      const renderMarkdown = '$\\ce{H2O}$\n\n```python\ndef greet():\n    pass\n```';
      await p2.evaluate((md) => {
        (
          window as unknown as {
            TiptapCommentEditor: { _instances: Map<HTMLElement, { setMarkdown(m: string): void }> };
          }
        ).TiptapCommentEditor._instances
          .values()
          .next()
          .value?.setMarkdown(md);
      }, renderMarkdown);
      await comment.locator('.math-node .katex').waitFor();
      await comment.locator('pre .hljs-keyword').first().waitFor();
      const rendererPaths = ['/tiptap/code-highlighter.js', '/tiptap/math-renderer.js'];
      check(
        '3 评论出现公式和代码块后才下载两份渲染模块',
        log.tiptap
          .filter((a) => rendererPaths.includes(a))
          .toSorted()
          .join(',') === rendererPaths.join(','),
        log.tiptap.join(', '),
      );
      await p2.evaluate(async (md) => {
        const w = window as unknown as {
          __loadBrowserLibrary(name: 'tiptap'): Promise<void>;
          TiptapEditor: { create(host: HTMLElement): { setMarkdown(m: string): void } };
        };
        await w.__loadBrowserLibrary('tiptap');
        const host = document.createElement('div');
        host.id = 'test-writer-renderers';
        document.body.appendChild(host);
        w.TiptapEditor.create(host).setMarkdown(md);
      }, renderMarkdown);
      const writer = p2.locator('#test-writer-renderers');
      await writer.locator('.math-node .katex').waitFor();
      await writer.locator('pre .hljs-keyword').first().waitFor();
      check(
        '3 同一页面的评论与写作编辑器复用渲染模块和样式',
        log.tiptap.filter((a) => rendererPaths.includes(a)).length === 2 &&
          (await p2.locator('link[href^="/katex/katex.min.css"]').count()) === 1 &&
          scriptErrors(log).length === 0,
        log.tiptap.join(', '),
      );
    });

    const notesHead = (await (await fetch(`${base}/notes`)).text()).split('</head>', 1)[0];
    const notebook = await fetch(`${base}/notes/book/1`);
    const notebookBody = await notebook.text();
    check(
      '3 单页笔记本直达含目录与阅读链接，无分页脚本或水合数据',
      notebook.ok &&
        notebookBody.includes('href="/notes/split-moment-1?book=1"') &&
        !notebookBody.includes('yggdrasil-notebook.js') &&
        !notebookBody.includes('__RESOLVED_RESOURCES'),
    );
    const reader = await fetch(`${base}/notes/split-moment-1?book=1`);
    const readerBody = await reader.text();
    check(
      '3 公开笔记正文仅输出一次，带笔记本目录且不缓存读者页面',
      reader.ok &&
        reader.headers.get('cache-control') === 'no-store' &&
        readerBody.split('<p>随记水合正文 1</p>').length === 2 &&
        readerBody.includes('id="note-directory-sheet"') &&
        !readerBody.includes('yggdrasil-note-reader.js') &&
        !readerBody.includes('__RESOLVED_RESOURCES'),
    );
    check(
      '3 笔记 SSR：head 含正文增强脚本与灯箱资源',
      [
        '/yggdrasil-core/yggdrasil-enhance.js',
        '/lightbox/lightbox.js',
        '/lightbox/lightbox.css',
      ].every((a) => notesHead.includes(a)),
    );
    await withPage(browser, { blockFonts: false }, async ({ page }) => {
      const log = watchPage(page);
      await page.goto(`${base}/notes`);
      await waitPageReady(page);
      check('3 公开笔记流无需 WASM', log.wasm.length === 0, names(log.wasm));
      check(
        '3 公开随记直开保留正文',
        (await page.locator('.note-moment .post-content').allTextContents())
          .map((text) => text.trim())
          .sort()
          .join('|') === '随记水合正文 1|随记水合正文 2',
      );
      await page.getByRole('button', { name: '主题笔记 0', exact: true }).click();
      await page.getByText('没有找到相关笔记', { exact: true }).waitFor();
      await page.getByRole('button', { name: '全部 2', exact: true }).click();
      await page.locator('.note-moment').first().waitFor();
      await page.locator('.note-moment-link').first().click();
      await page.locator('.note-document').waitFor();
      check(
        '3 随记链接打开对应正文',
        (await page.locator('#note-content').textContent())?.includes('随记水合正文') === true,
      );
      check(
        '3 公开随记筛选与阅读可用，无脚本错误',
        scriptErrors(log).length === 0,
        scriptErrors(log).join(' | '),
      );
    });

    const anonymousAdminCss = await fetch(`${base}/admin.css`, { redirect: 'manual' });
    await anonymousAdminCss.arrayBuffer();
    check(
      '3 未登录可取后台样式（图鉴公开）',
      anonymousAdminCss.status === 200 &&
        (anonymousAdminCss.headers.get('content-type') || '').includes('text/css'),
      `status=${anonymousAdminCss.status}`,
    );
    await withPage(browser, { blockFonts: false }, async ({ page }) => {
      const log = watchPage(page);
      await page.goto(`${base}/about`);
      await waitPageReady(page);
      for (const [width, padding] of [
        [390, '24px'],
        [767, '24px'],
        [768, '48px'],
        [1440, '48px'],
      ] as const) {
        await page.setViewportSize({ width, height: 900 });
        const layout = await page.locator('.site-shell > main').evaluate((main) => ({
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
        (await page.evaluate(() => document.getElementById('ygg-admin-css'))) === null,
      );
      await page.click('a[href="/about/components"]');
      await page.waitForURL(`${base}/about/components`);
      const showcaseStyled = await page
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
      check('3 关于页进入组件图鉴时加载后台样式', showcaseStyled);
      await page.locator('.site-shell > main > .showcase-gallery').waitFor();
      const showcaseMaxWidth = await page
        .locator('.site-shell > main')
        .evaluate((main) => getComputedStyle(main).maxWidth);
      check('3 组件图鉴主区使用宽版布局', showcaseMaxWidth === '1152px', showcaseMaxWidth);
      check(
        '3 关于页进入组件图鉴无脚本错误',
        scriptErrors(log).length === 0,
        scriptErrors(log).join(' | '),
      );
    });
  }

  // 4. 后台鉴权与编辑器/SQL 按需加载
  await withPage(browser, { blockFonts: false }, async ({ context, page }) => {
    await context.addCookies([
      { name: 'session', value: sessionToken, url: base, httpOnly: true, sameSite: 'Lax' },
    ]);
    const log = watchPage(page, { base });
    const dashboard = await page.goto(`${base}/admin`);
    await waitPageReady(page);
    const dashboardBody = (await dashboard?.text()) ?? '';
    check(
      '4 仪表盘首屏带统计且无需 WASM 或浏览器 API',
      dashboardBody.includes('每月发布篇数') &&
        dashboardBody.includes('拆分验收 A') &&
        log.wasm.length === 0 &&
        log.requests.every((path) => !path.startsWith('/api/')),
    );
    check(
      '4 仪表盘仅在打开命令面板时加载其脚本',
      log.requests.every((path) => !path.includes('yggdrasil-admin-palette.js')),
    );
    await page.locator('.admin-side-slot .admin-search').click();
    await page.getByRole('dialog', { name: '命令面板' }).waitFor();
    check(
      '4 命令面板仅加载自己的脚本',
      log.requests.some((path) => path.includes('yggdrasil-admin-palette.js')) &&
        log.wasm.length === 0,
    );
    await page.keyboard.press('Escape');
    log.requests.length = 0;
    const profile = await page.goto(`${base}/admin/profile`);
    await waitPageReady(page);
    check(
      '4 个人资料首屏带已登录资料且无需 WASM 或浏览器 API',
      ((await profile?.text()) ?? '').includes('当前登录账号的展示资料与登录密码。') &&
        log.wasm.length === 0 &&
        log.requests.every((path) => !path.startsWith('/api/')),
    );
    const strength = [
      ['', '0', '至少 8 位。'],
      ['abcde', '1', '还差 3 位。'],
      ['一二三四五六七八', '2', '可以再长一些，或加入符号。'],
      ['abcdefghijkl', '3', '可以再长一些，或加入符号。'],
      ['abcdefghijk!', '4', '强度不错。'],
    ];
    let matches = true;
    for (const [password, level, hint] of strength) {
      await page.locator('#profile-pw1').fill(password);
      matches &&= (await page.locator('.admin-profile-meter').getAttribute('data-level')) === level;
      matches &&= (await page.locator('#profile-pw1-hint').textContent()) === hint;
    }
    check('4 资料页按字符显示原密码强度提示', matches);

    log.requests.length = 0;
    const runner = await page.goto(`${base}/admin/runner`);
    await waitPageReady(page);
    await page.locator('.runner-admin-main .cm-editor').waitFor();
    check(
      '4 后台运行器首屏带熟悉的试跑环境和限制且无需 WASM 或浏览器 API',
      ((await runner?.text()) ?? '').includes('资源上限') &&
        log.wasm.length === 0 &&
        log.requests.every((path) => !path.startsWith('/api/')),
    );
    check(
      '4 后台运行器保留语言选项卡和源码',
      (await page.getByRole('tab', { name: 'Python', selected: true }).count()) === 1 &&
        ((await page.locator('.runner-admin-main .cm-content').textContent()) ?? '').includes(
          'Hello from author sandbox',
        ),
    );

    log.requests.length = 0;
    const logs = await page.goto(`${base}/admin/logs`);
    await waitPageReady(page);
    await page.getByText('已连接', { exact: true }).waitFor();
    check(
      '4 运行日志首屏直接输出历史区，仅连接实时流',
      ((await logs?.text()) ?? '').includes('data-logs-rows') &&
        log.wasm.length === 0 &&
        log.requests.some((path) => path.startsWith('/api/logs/stream?')) &&
        log.requests.every(
          (path) => !path.startsWith('/api/') || path.startsWith('/api/logs/stream?'),
        ),
    );

    log.requests.length = 0;
    const posts = await page.goto(`${base}/admin/posts`);
    await waitPageReady(page);
    check(
      '4 文章列表首屏含真实文章且无需 WASM 或浏览器 API',
      ((await posts?.text()) ?? '').includes('拆分验收 A') &&
        posts?.headers()['cache-control'] === 'private, no-store' &&
        log.wasm.length === 0 &&
        log.requests.every((path) => !path.startsWith('/api/')),
    );
    const adminRules = await page.evaluate(
      () =>
        (document.getElementById('ygg-admin-css') as HTMLLinkElement | null)?.sheet?.cssRules
          .length ?? 0,
    );
    check('4 后台直开带后台样式', adminRules > 0, `cssRules=${adminRules}`);
    check('4 后台无脚本错误', scriptErrors(log).length === 0, scriptErrors(log).join(' | '));

    log.requests.length = 0;
    const trash = await page.goto(`${base}/admin/posts/trash`);
    await waitPageReady(page);
    check(
      '4 回收站首屏直接输出列表状态且无需 WASM 或浏览器 API',
      ((await trash?.text()) ?? '').includes('回收站是空的') &&
        log.wasm.length === 0 &&
        log.requests.every((path) => !path.startsWith('/api/')),
    );

    log.requests.length = 0;
    const moderation = await page.goto(`${base}/admin/comments/2`);
    await waitPageReady(page);
    check(
      '4 评论管理按原路径直出分页和状态，无需 WASM 或浏览器 API',
      ((await moderation?.text()) ?? '').includes('data-comment-rows') &&
        (await page.locator('[data-comment-rows]').getAttribute('data-page')) === '2' &&
        log.wasm.length === 0 &&
        log.requests.every((path) => !path.startsWith('/api/')),
    );

    log.requests.length = 0;
    const access = await page.goto(`${base}/admin/mcp`);
    await waitPageReady(page);
    check(
      '4 MCP 接入直出令牌列表状态，浏览器按需读取配置',
      ((await access?.text()) ?? '').includes('已签发的令牌') &&
        log.wasm.length === 0 &&
        log.requests.every(
          (path) => !path.startsWith('/api/') && !path.startsWith('/admin/fragments/'),
        ),
    );

    log.requests.length = 0;
    const preview = await page.goto(`${base}/admin/preview/split-a`);
    await waitPageReady(page);
    check(
      '4 后台预览直接输出文章并禁止共享缓存，无需 WASM 或浏览器 API',
      ((await preview?.text()) ?? '').includes('拆分验收 A') &&
        preview?.headers()['cache-control'] === 'private, no-store' &&
        log.wasm.length === 0 &&
        log.requests.every((path) => !path.startsWith('/api/')),
    );

    log.requests.length = 0;
    const writer = await page.goto(`${base}/admin/write`);
    await waitPageReady(page);
    check(
      '4 写作首屏直接输出编辑表单，无需 WASM 或浏览器 API',
      ((await writer?.text()) ?? '').includes('data-write-initial') &&
        writer?.headers()['cache-control'] === 'private, no-store' &&
        log.wasm.length === 0 &&
        log.requests.every((path) => !path.startsWith('/api/')),
    );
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

    log.requests.length = 0;
    const notes = await page.goto(`${base}/admin/notes`);
    await waitPageReady(page);
    check(
      '4 笔记列表直接输出工作稿摘要、筛选和快速记录，无需 WASM 或浏览器 API',
      ((await notes?.text()) ?? '').includes('data-note-list-rows') &&
        notes?.headers()['cache-control'] === 'private, no-store' &&
        log.wasm.length === 0 &&
        log.requests.every((path) => !path.startsWith('/api/')),
    );

    for (const route of ['/admin/notes/new', '/admin/notes/edit/1']) {
      log.requests.length = 0;
      const noteEditor = await page.goto(`${base}${route}`);
      await waitPageReady(page);
      await page.locator('#note-tiptap .ProseMirror').waitFor();
      check(
        `4 ${route} 直接输出笔记编辑器数据，无需 WASM 或浏览器 API`,
        ((await noteEditor?.text()) ?? '').includes('data-note-editor-initial') &&
          noteEditor?.headers()['cache-control'] === 'private, no-store' &&
          log.wasm.length === 0 &&
          log.requests.every((path) => !path.startsWith('/api/')),
      );
    }

    for (const [route, marker] of [
      ['/admin/notebooks', 'data-book-grid-root'],
      ['/admin/assets', 'data-asset-list data-page'],
      ['/admin/settings', 'data-settings-section="ratelimit"'],
    ] as const) {
      log.requests.length = 0;
      const response = await page.goto(`${base}${route}`);
      await waitPageReady(page);
      check(
        `4 ${route} 直接输出列表，无需 WASM 或首屏取数`,
        ((await response?.text()) ?? '').includes(marker) &&
          response?.headers()['cache-control'] === 'private, no-store' &&
          log.wasm.length === 0 &&
          log.requests.every((path) => !/^\/(api|admin\/fragments)\//.test(path)),
      );
    }

    log.codemirror.length = 0;
    log.requests.length = 0;
    const system = await page.goto(`${base}/admin/system`);
    await waitPageReady(page);
    check(
      '4 系统首屏直出服务器指标，编辑器及其他分区按需加载',
      ((await system?.text()) ?? '').includes('data-sys-status') &&
        system?.headers()['cache-control'] === 'private, no-store' &&
        log.wasm.length === 0 &&
        log.codemirror.length === 0 &&
        log.requests.every((path) => !/^\/(api|admin\/fragments)\//.test(path)),
    );
    await Promise.all([
      page.waitForResponse((r) => /\/codemirror\/chunks\/sql\./.test(r.url()) && r.ok()),
      page.waitForResponse((r) => /\/codemirror\/chunks\/vim\./.test(r.url()) && r.ok()),
      page.getByText('SQL 控制台', { exact: true }).first().click(),
    ]);
    await page.locator('.cm-editor').waitFor();
    check(
      '4 SQL 控制台加载 SQL 与 Vim 分包，跳过其他语言',
      log.codemirror.includes('/codemirror/editor-module.js') &&
        !log.codemirror.some((f) => /\/(go|rust|javascript|python)\./.test(f)) &&
        scriptErrors(log).length === 0,
      log.codemirror.join(', '),
    );
  });
  const anonymous = await fetch(`${base}/admin`, { redirect: 'manual' });
  check(
    '4 未登录 GET /admin → 302 /login',
    anonymous.status === 302 && anonymous.headers.get('location') === '/login',
    `status=${anonymous.status} location=${anonymous.headers.get('location')}`,
  );

  // 5. 原生发布资源按版本回退，已经退役的浏览器入口返回 404。
  const parser = await fetch(base + oldParser);
  check(
    '5 上一份原生发布的 CodeMirror 分包可以按哈希加载',
    parser.ok &&
      parser.headers.get('x-previous-release') === '1' &&
      parser.headers.get('cache-control')?.includes('immutable') === true &&
      (await parser.text()) === 'export {};',
  );
  for (const asset of [`/pkg/${legacy}`, '/codemirror/editor.js', oldCoreStyle, oldCoreScript]) {
    const response = await fetch(base + asset);
    check(
      `5 退役入口 ${asset} 返回 404`,
      response.status === 404 &&
        !response.headers.has('x-previous-release') &&
        (await response.text()) === '',
    );
  }

  const previousUrl = `${base}${oldEnhance}?v=${oldEnhanceDigest.slice(0, 16)}`;
  const oldVersion = await fetch(previousUrl);
  check(
    '5 上一份原生发布的固定路径按内容摘要返回原始字节',
    oldVersion.ok &&
      oldVersion.headers.get('x-previous-release') === '1' &&
      oldVersion.headers.get('cache-control')?.includes('immutable') === true &&
      (await oldVersion.text()) === oldEnhanceSource,
  );
  const current = await fetch(base + oldEnhance);
  check(
    '5 无旧版本参数时返回当前脚本',
    current.ok &&
      !current.headers.has('x-previous-release') &&
      (await current.text()) !== oldEnhanceSource,
  );
  const missingChunk = await fetch(base + '/pkg/missing.wasm');
  check(
    '5 旧分包路径为空 404',
    missingChunk.status === 404 &&
      !missingChunk.headers.get('cache-control')?.includes('immutable') &&
      (await missingChunk.text()) === '',
  );

  const sizes: Record<string, { files: string[]; brotli_bytes: number }> = {};
  for (const route of [...PUBLIC_ROUTES, ...ADMIN_ROUTES]) {
    await withPage(
      browser,
      {
        base,
        adminSession: ADMIN_ROUTES.includes(route) ? sessionToken : undefined,
      },
      async ({ page }) => {
        const log = watchPage(page, { base });
        const response = await page.goto(base + route);
        await waitPageReady(page);
        const legacyRuntime = await page.evaluate(() => {
          const wasmPreload = document.querySelector('link[type="application/wasm"]');
          const hydration = [...document.scripts].some((script) =>
            script.textContent?.includes('__RESOLVED_RESOURCES'),
          );
          return Boolean(wasmPreload || hydration);
        });
        const resources = [...new Set(log.requests.map((url) => url.split('?')[0]))];
        const scripts = resources.filter(
          (file) => file.startsWith('/yggdrasil-core/') && file.endsWith('.js'),
        );
        const bytes = scripts.reduce(
          (total, script) => total + fs.statSync(path.join(SITE, script + '.br')).size,
          0,
        );
        check(
          `6 ${route} 正常打开，无 WASM、水合数据、旧入口或脚本错误`,
          response?.ok() === true &&
            (await page.evaluate(() => location.pathname)) ===
              (route === '/tags' ? '/archives' : route.split('?')[0]) &&
            resources.every((file) => !file.startsWith('/pkg/')) &&
            log.wasm.length === 0 &&
            !legacyRuntime &&
            scriptErrors(log).length === 0,
          `HTTP ${response?.status()}，交互脚本 ${bytes} B；${scriptErrors(log).join(' | ')}`,
        );
        sizes[route] = { files: scripts, brotli_bytes: bytes };
      },
    );
  }
  fs.writeFileSync(path.join(artifacts, 'sizes.json'), JSON.stringify(sizes, null, 2) + '\n');
}

main()
  .catch((error) => {
    console.error(error);
    results.push({ name: 'runtime', ok: false, detail: String(error) });
  })
  .finally(async () => {
    await guard.cleanup();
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
