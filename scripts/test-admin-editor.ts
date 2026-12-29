#!/usr/bin/env bun
/**
 * Real admin UI acceptance against an already running disposable development site.
 * Writes one existing article. ADMIN_POST_ID and ADMIN_SESSION must point at test fixtures.
 *
 * ADMIN_BASE=http://127.0.0.1:8080 ADMIN_POST_ID=1 \
 * ADMIN_SESSION=post-write-regression PLAYWRIGHT_MODULE=/path/to/playwright \
 * CHROMIUM_PATH=/path/to/chromium bun scripts/test-admin-editor.ts
 * Optional ADMIN_ARTIFACT_DIR stores screenshots and a JSON report.
 * Does not install dependencies or start/stop the server. Load/save error scenarios
 * inject HTTP 503; successful loading, saving, asset selection, config generation,
 * clipboard operations and log streaming use the application.
 */
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import type * as Playwright from 'playwright';
import {
  apiName,
  attachApiSpy,
  createReporter,
  type FaultInjector,
  launchBrowser,
  openPage,
  runCli,
  navigateTo,
  waitSettled,
} from './lib/pw.ts';

interface EditorInstance {
  getMarkdown(): string;
  destroy(...args: unknown[]): unknown;
}
interface EditorModule {
  _instances: Map<HTMLElement, EditorInstance>;
  create(...args: unknown[]): EditorInstance;
  __adminInstrumented?: boolean;
}
interface StreamRecord {
  url: string;
  closed: boolean;
  opened: boolean;
}
interface RegressionStats {
  editorCreates: number;
  editorDestroys: number;
  streams: StreamRecord[];
  document: string;
}
type ScriptWindow = Window &
  typeof globalThis & {
    __routeTransitions: { push(route: string): void };
    __adminRegression: RegressionStats;
    TiptapEditor: EditorModule;
    __originalEditor: EditorInstance | undefined;
  };
interface Variant {
  name?: string;
  viewport: Playwright.ViewportSize;
  scheme: Playwright.BrowserContextOptions['colorScheme'];
  motion?: Playwright.BrowserContextOptions['reducedMotion'];
}
interface Layout {
  name: string;
  width: number;
  documentWidth: number;
  editorWidth: number;
  dark: boolean;
}
interface PostFixture {
  title: string;
  slug: string;
  summary: string | null;
  content_md: string;
  cover_image: string;
  tags: string[];
}

const BASE = (process.env.ADMIN_BASE || 'http://127.0.0.1:8080').replace(/\/$/, '');
const BASE_ORIGIN = new URL(BASE).origin;
const POST_ID = Number(process.env.ADMIN_POST_ID);
const SESSION = process.env.ADMIN_SESSION || 'post-write-regression';
assert(
  Number.isInteger(POST_ID) && POST_ID > 0,
  'ADMIN_POST_ID must name an existing disposable test article',
);
const ARTIFACTS =
  process.env.ADMIN_ARTIFACT_DIR || fs.mkdtempSync(path.join(os.tmpdir(), 'yggdrasil-admin-'));
fs.mkdirSync(ARTIFACTS, { recursive: true });
const EDIT_PATH = `/admin/write/${POST_ID}`;
const TITLE = '后台浏览器回归文章';
const BODY = '后台编辑器回归正文，保存失败后仍保留这段内容。';

const { pass, write } = createReporter(path.join(ARTIFACTS, 'report.json'));
const screenshots: string[] = [];
const requests: { stage: string; method: string; path: string }[] = [];
const pageErrors: { stage: string; message: string }[] = [];
const layout: Layout[] = [];
let stage = 'startup';
let nativeWrite = false;

function fixtureSql(statement: string) {
  assert.equal(process.env.REGRESSION_DB_NAME, 'ygg_browser_test');
  assert(process.env.REGRESSION_RUNTIME && process.env.PGHOST && process.env.PGPORT);
  const result = Bun.spawnSync([
    'psql',
    '-v',
    'ON_ERROR_STOP=1',
    '-d',
    'ygg_browser_test',
    '-c',
    statement,
  ]);
  assert.equal(result.exitCode, 0, result.stderr.toString());
}
let currentPage: Playwright.Page | undefined;

const btn = (scope: Playwright.Page | Playwright.Locator, name: string) =>
  scope.getByRole('button', { name, exact: true });
const heading = (page: Playwright.Page, name: string) =>
  page.getByRole('heading', { name, exact: true });
const isApi = (response: Playwright.Response, name: string) =>
  new URL(response.url()).pathname.startsWith('/api/') && apiName(response.url()).startsWith(name);

async function screenshot(page: Playwright.Page, name: string) {
  const filename = path.join(ARTIFACTS, `${name}.png`);
  await page.screenshot({ path: filename, fullPage: false, animations: 'disabled' });
  screenshots.push(filename);
}

// 编辑器挂载、文章回填完成，页头保存状态为「已保存」。
async function editorReady(page: Playwright.Page) {
  await page.locator('#tiptap-editor .ProseMirror').waitFor({ timeout: 90000 });
  await page.locator('.write-status', { hasText: '已保存' }).waitFor();
  await waitSettled(page);
}

async function verifyEditorScrollAcrossModes(page: Playwright.Page) {
  const rich = page.locator('#tiptap-editor .ProseMirror');
  const source = page.locator('#tiptap-editor .tiptap-source-textarea');
  const toSource = page.getByTitle('切换 Markdown 源码');
  const toRich = page.getByTitle('切换富文本');

  // 写作页现在随正文增高。给编辑器限定高度，验证独立滚动容器中的切换行为。
  const fixedHeight = await page.addStyleTag({
    content: `
      #tiptap-editor :is(.ProseMirror, .tiptap-source-textarea) {
        height: 240px;
        min-height: 0;
        overflow-y: auto;
        field-sizing: fixed;
      }`,
  });
  await toSource.click();
  await source.fill(
    Array.from({ length: 60 }, (_, i) => `第 ${i + 1} 段编辑器滚动回归。`).join('\n\n'),
  );
  const setPosition = (editor: Playwright.Locator, ratio: number) =>
    editor.evaluate((el, position) => {
      const extent = el.scrollHeight - el.clientHeight;
      el.scrollTop = extent * position;
      return extent;
    }, ratio);
  const expectPosition = (selector: string, ratio: number) =>
    page.waitForFunction(
      ({ selector, ratio }) => {
        const editor = document.querySelector<HTMLElement>(selector);
        if (!editor) return false;
        const extent = editor.scrollHeight - editor.clientHeight;
        return extent > 0 && Math.abs(editor.scrollTop / extent - ratio) < 0.03;
      },
      { selector, ratio },
    );

  assert((await setPosition(source, 0.7)) > 0);
  await toRich.click();
  await rich.waitFor();
  await expectPosition('#tiptap-editor .ProseMirror', 0.7);
  assert((await setPosition(rich, 0.25)) > 0);
  await toSource.click();
  await source.waitFor();
  await expectPosition('#tiptap-editor .tiptap-source-textarea', 0.25);
  assert(await source.evaluate((el) => document.activeElement === el), '切换后焦点进入源码');
  await toRich.click();
  await rich.waitFor();
  await fixedHeight.evaluate((style) => style.parentNode?.removeChild(style));
}

async function verifyCodeBlockSelectAll(page: Playwright.Page) {
  const rich = page.locator('#tiptap-editor .ProseMirror');
  const source = page.locator('#tiptap-editor .tiptap-source-textarea');
  const toSource = page.getByTitle('切换 Markdown 源码');
  const toRich = page.getByTitle('切换富文本');
  const selectAllKey = process.platform === 'darwin' ? 'Meta+a' : 'Control+a';
  const codeText = 'const alpha = 1;\nconst beta = 2;';

  await toSource.click();
  await source.fill(`代码前段落\n\n\`\`\`ts\n${codeText}\n\`\`\`\n\n代码后段落`);
  await toRich.click();
  await rich.waitFor();

  const code = rich.locator('.tiptap-codeblock pre code');
  await code.waitFor();
  // 等待按需语法高亮装饰生效，覆盖高亮 span 存在时的选区行为。
  await code.locator('.hljs-keyword').first().waitFor();

  const selectedText = () => page.evaluate(() => window.getSelection()?.toString() ?? '');

  await code.click();
  await page.keyboard.press(selectAllKey);
  assert.equal(await selectedText(), codeText, '首次全选只选中当前代码块文本');

  await page.keyboard.press(selectAllKey);
  const fullSelection = await selectedText();
  assert(fullSelection.includes('代码前段落'), '第二次全选应扩展到代码前段落');
  assert(fullSelection.includes(codeText), '第二次全选应保留代码块内容');
  assert(fullSelection.includes('代码后段落'), '第二次全选应扩展到代码后段落');

  // 回到代码块内首次全选后删除，只清空代码块内容，不误删外部段落。
  await code.click();
  await page.keyboard.press(selectAllKey);
  await page.keyboard.press('Backspace');
  const md = await editorMarkdown(page);
  assert(md.includes('代码前段落') && md.includes('代码后段落'), '清空代码块后保留外部段落');
  assert(!md.includes('const alpha'), '清空代码块后不再残留原代码');
}

async function verifyCodeBlockIndent(page: Playwright.Page) {
  const rich = page.locator('#tiptap-editor .ProseMirror');
  const source = page.locator('#tiptap-editor .tiptap-source-textarea');
  const toSource = page.getByTitle('切换 Markdown 源码');
  const toRich = page.getByTitle('切换富文本');
  const selectAllKey = process.platform === 'darwin' ? 'Meta+a' : 'Control+a';

  // 1. 可运行 Rust 代码块：回车自动缩进 + 输入闭合花括号自动回退对齐
  await toSource.click();
  await source.fill('```rust runnable\nfn main() {\n```');
  await toRich.click();
  await rich.waitFor();

  const code = rich.locator('.tiptap-codeblock pre code');
  await code.waitFor();
  await code.locator('.hljs-keyword').first().waitFor();

  await code.click();
  await page.keyboard.press('End');
  await page.keyboard.press('Enter');
  await page.keyboard.type('if true {');
  await page.keyboard.press('Enter');
  await page.keyboard.type('println!("ok");');
  await page.keyboard.press('Enter');
  await page.keyboard.type('}');
  await page.keyboard.press('Enter');
  await page.keyboard.type('}');

  const rustExpected = [
    'fn main() {',
    '    if true {',
    '        println!("ok");',
    '    }',
    '}',
  ].join('\n');
  assert.equal(
    await code.textContent(),
    rustExpected,
    '可运行代码块应支持回车自动缩进与闭合括号自动对齐',
  );

  // 2. 普通代码块：成对括号回车展开 + Tab / Shift+Tab 多行缩进（不切走焦点）
  await toSource.click();
  await source.fill('```ts\nconst a = 1;\nconst b = 2;\n```');
  await toRich.click();
  await rich.waitFor();
  await code.waitFor();
  await code.locator('.hljs-keyword').first().waitFor();

  await code.click();
  await page.keyboard.press(selectAllKey);
  await page.keyboard.press('Tab');
  assert.equal(await code.textContent(), '  const a = 1;\n  const b = 2;', 'Tab 应缩进选中多行');
  assert(
    await rich.evaluate((el) => el.contains(document.activeElement)),
    'Tab 后焦点应保持在编辑器内',
  );

  await page.keyboard.press('Shift+Tab');
  assert.equal(await code.textContent(), 'const a = 1;\nconst b = 2;', 'Shift+Tab 应反缩进多行');

  // Tab/Shift+Tab 保留了整个代码块选区，直接输入覆盖块内文本并验证成对括号间回车展开
  await page.keyboard.type('function f() {}');
  await page.keyboard.press('ArrowLeft');
  await page.keyboard.press('Enter');
  await page.keyboard.type('return 1;');
  assert.equal(
    await code.textContent(),
    'function f() {\n  return 1;\n}',
    '成对花括号中间回车应展开并缩进中间行',
  );
}

async function spa(page: Playwright.Page, route: string) {
  const native = await page.locator('html[data-page-ready="true"]').count();
  if (native) {
    const link = page.locator(`.admin-side-slot a[href="${route}"]`);
    if (await link.count()) await link.click();
    else await page.goto(`${BASE}${route}`);
  } else {
    await page.waitForFunction(() => Boolean((window as ScriptWindow).__routeTransitions?.push));
    await navigateTo(page, route);
  }
  await page.waitForURL(`${BASE}${route}`);
  await waitSettled(page);
}

const editorCounts = (page: Playwright.Page) =>
  page.evaluate(() => ({
    creates: (window as ScriptWindow).__adminRegression.editorCreates,
    destroys: (window as ScriptWindow).__adminRegression.editorDestroys,
    active: (window as ScriptWindow).TiptapEditor?._instances?.size || 0,
  }));

const editorDocument = (page: Playwright.Page) =>
  page.evaluate(() => (window as ScriptWindow).__adminRegression.document);

const editorMarkdown = (page: Playwright.Page) =>
  page.evaluate(() =>
    (window as ScriptWindow).TiptapEditor._instances
      .get(document.getElementById('tiptap-editor')!)!
      .getMarkdown(),
  );

const coverLoaded = (page: Playwright.Page) =>
  page.waitForFunction(() => {
    const img = document.querySelector<HTMLImageElement>('.write-cover img');
    return img?.complete && img.naturalWidth > 0;
  });

const tripleClick = (locator: Playwright.Locator) =>
  locator.evaluate((button: HTMLButtonElement) => {
    button.click();
    button.click();
    button.click();
  });

const delayApiOnce = (page: Playwright.Page, prefix: string, ms: number) =>
  page.route(
    (url) => url.pathname.startsWith('/api/') && apiName(url.href).startsWith(prefix),
    async (route) => {
      await Bun.sleep(ms);
      await route.fallback().catch(() => {});
    },
    { times: 1 },
  );

function instrumentAdmin() {
  const w = window as ScriptWindow;
  const stats: RegressionStats = {
    editorCreates: 0,
    editorDestroys: 0,
    streams: [],
    document: Math.random().toString(36),
  };
  w.__adminRegression = stats;
  // Wrap the IIFE's global assignment before the lazy library loader resolves.
  let editorModule: EditorModule | undefined;
  Object.defineProperty(w, 'TiptapEditor', {
    configurable: true,
    get: () => editorModule,
    set(value: EditorModule | undefined) {
      editorModule = value;
      if (!value?.create || value.__adminInstrumented) return;
      value.__adminInstrumented = true;
      const create = value.create;
      value.create = function (...args) {
        const instance = create.apply(this, args);
        if (instance) {
          stats.editorCreates++;
          const destroy = instance.destroy;
          let destroyed = false;
          instance.destroy = function (...destroyArgs) {
            if (!destroyed) {
              destroyed = true;
              stats.editorDestroys++;
            }
            return destroy.apply(this, destroyArgs);
          };
        }
        return instance;
      };
    },
  });
  const OriginalEventSource = w.EventSource;
  w.EventSource = class extends OriginalEventSource {
    __adminStream: StreamRecord;
    constructor(...args: ConstructorParameters<typeof EventSource>) {
      super(...args);
      this.__adminStream = { url: String(args[0]), closed: false, opened: false };
      this.addEventListener('open', () => {
        this.__adminStream.opened = true;
      });
      stats.streams.push(this.__adminStream);
    }
    override close() {
      this.__adminStream.closed = true;
      return super.close();
    }
  };
  w.addEventListener('DOMContentLoaded', () => {
    w.addEventListener('pagehide', () => {
      if (location.pathname === '/admin/logs') {
        sessionStorage.setItem(
          'admin-regression-logs-closed',
          String(stats.streams.length > 0 && stats.streams.every((stream) => stream.closed)),
        );
      }
    });
  });
}

async function withAdminPage<T>(
  browser: Playwright.Browser,
  variant: Variant,
  fn: (ctx: { page: Playwright.Page; spy: FaultInjector }) => Promise<T>,
): Promise<T> {
  const { context, page } = await openPage(browser, {
    base: BASE,
    adminSession: SESSION,
    viewport: variant.viewport,
    colorScheme: variant.scheme,
    reducedMotion: variant.motion ?? 'no-preference',
    permissions: ['clipboard-read', 'clipboard-write'],
    defaultTimeout: 20000,
    initScript: instrumentAdmin,
  });
  currentPage = page;
  page.on('pageerror', (error) => pageErrors.push({ stage, message: error.message }));
  page.on('request', (request) => {
    const url = new URL(request.url());
    if (url.origin === BASE_ORIGIN && url.pathname.startsWith('/api/')) {
      requests.push({ stage, method: request.method(), path: url.pathname });
    }
  });
  const spy = await attachApiSpy(page);
  try {
    return await fn({ page, spy });
  } finally {
    await context.close();
  }
}

// 会话查询失败不得当作未登录；验证成功前不挂载编辑器或发出文章请求。
async function verifyAuth(browser: Playwright.Browser) {
  for (const scenario of [
    { name: 'service-error', viewport: { width: 1440, height: 1000 }, anonymous: false },
    { name: 'network-error', viewport: { width: 390, height: 844 }, anonymous: true },
  ]) {
    stage = `auth-${scenario.name}`;
    const { promise: pendingRetry, resolve: releaseRetry } = Promise.withResolvers<void>();
    const { promise: startedRetry, resolve: retryStarted } = Promise.withResolvers<void>();
    await withAdminPage(browser, { ...scenario, scheme: 'light' }, async ({ page }) => {
      let attempts = 0;
      await page.route('**/api/get_current_user', async (route) => {
        attempts++;
        if (attempts === 1) {
          if (scenario.name === 'network-error') return route.abort('failed');
          return route.fulfill({
            status: 503,
            contentType: 'text/html',
            body: '<h1>503 Service Unavailable</h1>',
          });
        }
        retryStarted();
        await pendingRetry;
        return scenario.anonymous
          ? route.fulfill({ contentType: 'application/json', body: '{"user":null}' })
          : route.continue();
      });
      try {
        await page.goto(`${BASE}${EDIT_PATH}`, { waitUntil: 'domcontentloaded', timeout: 90000 });
        const failure = page.getByRole('group', { name: '登录状态验证失败', exact: true });
        await failure.waitFor({ timeout: 90000 });
        await waitSettled(page);
        assert.equal(page.url(), `${BASE}${EDIT_PATH}`, 'lookup errors must retain the admin URL');
        assert.equal(await page.locator('#write-title').count(), 0);
        assert(
          !requests.some(
            (r) =>
              r.stage === stage &&
              ['get_post_by_id', 'get_admin_nav_counts'].includes(r.path.split('/').pop()!),
          ),
          'unverified sessions must not start admin data requests',
        );
        await screenshot(page, stage);
        const retry = btn(failure, '重新加载');
        await tripleClick(retry);
        await startedRetry;
        assert.equal(attempts, 2, 'duplicate retry clicks must issue only one request');
        assert(await retry.isDisabled(), 'retry must be disabled while the lookup is pending');
        assert.equal(await page.locator('#write-title').count(), 0);
        releaseRetry();
        if (scenario.anonymous) {
          await page.waitForURL(`${BASE}/login`);
          await page.locator('#login-username').waitFor();
          pass('network failure stays in admin; explicit anonymous retry redirects to login');
        } else {
          await editorReady(page);
          assert.equal(page.url(), `${BASE}${EDIT_PATH}`);
          assert.equal(await failure.count(), 0);
          await spa(page, '/admin/posts');
          await heading(page, '文章').waitFor();
          assert.equal(
            attempts,
            2,
            'successful verification must be reused within the admin layout',
          );
          pass(
            'service failure blocks admin data; one retry restores the real session and navigation',
          );
        }
      } finally {
        releaseRetry();
      }
    });
  }
}

async function verifyNativeAuth(browser: Playwright.Browser) {
  stage = 'auth-ssr';
  const options = { viewport: { width: 1440, height: 1000 }, scheme: 'light' } as const;
  await withAdminPage(browser, options, async ({ page }) => {
    await page.context().clearCookies();
    await page.goto(`${BASE}${EDIT_PATH}`);
    await page.waitForURL(`${BASE}/login`);
    assert.equal(await page.locator('#write-title').count(), 0);
  });
  if (process.env.REGRESSION_DB_NAME === 'ygg_browser_test') {
    await withAdminPage(browser, options, async ({ page }) => {
      fixtureSql('ALTER TABLE sessions RENAME TO unavailable_sessions');
      try {
        const response = await page.goto(`${BASE}${EDIT_PATH}`);
        assert.equal(response?.headers()['cache-control'], 'private, no-store');
        await page.getByRole('group', { name: '登录状态验证失败' }).waitFor();
        assert.equal(await page.locator('#write-title').count(), 0);
      } finally {
        fixtureSql('ALTER TABLE unavailable_sessions RENAME TO sessions');
      }
      await btn(page, '重新加载').click();
      await editorReady(page);
    });
  }
  pass('native admin gate protects document and supports retry after a session database failure');
}

async function postFixture(page: Playwright.Page) {
  const json = await page.locator('template[data-write-initial]').evaluate((el: HTMLTemplateElement) =>
    el.content.textContent,
  );
  const { draft } = JSON.parse(json!) as {
    draft: Omit<PostFixture, 'content_md' | 'tags'> & { content: string; tags: string };
  };
  return {
    ...draft,
    content_md: draft.content,
    tags: draft.tags.split(',').map((tag) => tag.trim()).filter(Boolean),
  };
}

async function runDesktopFlow(page: Playwright.Page, spy: FaultInjector) {
  const titleInput = page.locator('#write-title');
  const summaryInput = page.locator('#write-summary');
  const waitEditorsCleared = () =>
    page.waitForFunction(() => !(window as ScriptWindow).TiptapEditor?._instances.size);

  stage = 'editor-backfill';
  const read = nativeWrite
    ? undefined
    : page.waitForResponse((response) => isApi(response, 'getpostbyid'));
  const pageResponse = await page.goto(`${BASE}${EDIT_PATH}`, {
    waitUntil: 'domcontentloaded',
    timeout: 90000,
  });
  const fixture = read
    ? ((await (await read).json()) as { post: PostFixture | null }).post
    : await postFixture(page);
  assert(fixture, 'test article must exist');
  if (nativeWrite) {
    assert.equal(pageResponse?.headers()['cache-control'], 'private, no-store');
    assert((await pageResponse?.text())?.includes('data-write-initial'));
    assert(!requests.some((r) => r.stage === stage && r.path.endsWith('/get_post_by_id')));
  }
  await editorReady(page);
  assert.equal(await titleInput.inputValue(), fixture.title);
  assert.equal(await page.locator('#write-slug').inputValue(), fixture.slug);
  assert.equal(await summaryInput.inputValue(), fixture.summary || '');
  assert.equal(
    (await editorMarkdown(page)).trim(),
    fixture.content_md.trim(),
    'loaded Markdown must reach the editor',
  );
  assert.deepEqual(await editorCounts(page), { creates: 1, destroys: 0, active: 1 });
  await page.evaluate(() => {
    (window as ScriptWindow).__originalEditor = (
      window as ScriptWindow
    ).TiptapEditor._instances.get(document.getElementById('tiptap-editor')!)!;
  });
  pass('edit route backfills real article metadata and Markdown once');
  await coverLoaded(page);
  await screenshot(page, 'light-editor-backfill');

  stage = 'editor-source-scroll';
  await verifyEditorScrollAcrossModes(page);
  pass('源码与富文本切换时双向保留滚动位置');

  stage = 'editor-codeblock-select-all';
  await verifyCodeBlockSelectAll(page);
  pass('代码块内首次 Mod+A 全选代码块，第二次扩展为全选文档');

  stage = 'editor-codeblock-indent';
  await verifyCodeBlockIndent(page);
  pass('代码块与可运行代码块支持回车自动缩进、闭合括号对齐及 Tab/Shift+Tab 缩进');

  stage = 'editor-input';
  const actions = page.locator('.write-cover-actions');
  await titleInput.fill(TITLE);
  await summaryInput.fill('后台浏览器回归摘要');
  const tagInput = page.locator('#write-tag-input');
  await tagInput.fill('Rust，测试；表单');
  await tagInput.press('Enter');
  await btn(actions, '移除').click();
  await btn(actions, '输入链接').click();
  await page.getByLabel('封面图片链接').fill('/images/samples/clay-circle.webp');
  await btn(page, '确认').click();
  await coverLoaded(page);
  await page.locator('#tiptap-editor .ProseMirror').fill(BODY);
  await page.waitForFunction(
    (body) =>
      (window as ScriptWindow).TiptapEditor._instances
        .get(document.getElementById('tiptap-editor')!)!
        .getMarkdown()
        .includes(body),
    BODY,
  );
  assert(
    await page.evaluate(
      () =>
        (window as ScriptWindow).__originalEditor ===
        (window as ScriptWindow).TiptapEditor._instances.get(
          document.getElementById('tiptap-editor')!,
        )!,
    ),
    'metadata/cover/body input must retain the existing editor handle',
  );
  assert.deepEqual(await editorCounts(page), { creates: 1, destroys: 0, active: 1 });
  assert.equal(
    await page.locator('.write-cover-loading:visible').count(),
    0,
    'body changes must not restart the loaded cover preview',
  );
  await page.locator('.write-status', { hasText: '有未保存的修改' }).waitFor();
  pass('metadata, cover and body input retain editor and loaded cover');

  stage = 'cover-picker';
  const pickerResponse = page.waitForResponse((response) => isApi(response, 'listpickerassets'));
  await btn(actions, '素材库').click();
  const pickerList = await pickerResponse;
  assert(pickerList.ok());
  const selection = (await pickerList.json()) as { assets: { path: string }[] };
  const choice = selection.assets.find((asset) => `/uploads/${asset.path}` === fixture.cover_image);
  assert(choice, 'picker returns the fixture');
  assert.deepEqual(Object.keys(choice).sort(), ['alt', 'filename', 'path']);
  const picker = page.getByRole('dialog', { name: '选择封面图' });
  await picker.waitFor();
  await picker.locator(`button:has(img[src^="${fixture.cover_image}"])`).click();
  await picker.waitFor({ state: 'hidden' });
  assert.equal(
    await page.locator('.write-cover img').getAttribute('data-src'),
    fixture.cover_image,
  );
  assert.equal((await editorCounts(page)).creates, 1);
  pass('cover asset picker loads real assets and updates the form');

  stage = 'save-failure';
  await delayApiOnce(page, 'updatepost', 350);
  spy.failOnce('updatepost', 503, 'Acceptance save failure');
  const attemptsBefore = spy.count('updatepost');
  await tripleClick(btn(page, '存草稿'));
  await page.locator('.write-status[data-tone="danger"]').waitFor();
  assert.equal(
    spy.count('updatepost') - attemptsBefore,
    1,
    'rapid duplicate clicks must start one request',
  );
  assert.equal(await titleInput.inputValue(), TITLE);
  assert((await editorMarkdown(page)).includes(BODY));
  await screenshot(page, 'light-save-failure');
  pass('failed save retains editable data and duplicate clicks issue one request');

  stage = 'save-success';
  const save = page.waitForResponse((response) => isApi(response, 'updatepost'));
  // 失败状态可点重试，按失败时的状态再保存一次。
  await page.locator('button.write-status').click();
  assert.equal(
    (await (await save).json()).success,
    true,
    'retry must save to the disposable database',
  );
  await page.locator('.write-status', { hasText: '已保存' }).waitFor();
  assert.equal(new URL(page.url()).pathname, EDIT_PATH, 'saving keeps the editor open');
  const initialDocument = await editorDocument(page);
  await spa(page, '/admin/posts');
  await waitEditorsCleared();
  const sameDocument = (await editorDocument(page)) === initialDocument;
  assert.deepEqual(
    await editorCounts(page),
    sameDocument ? { creates: 1, destroys: 1, active: 0 } : { creates: 0, destroys: 0, active: 0 },
  );
  const reread = nativeWrite
    ? undefined
    : page.waitForResponse((response) => isApi(response, 'getpostbyid'));
  await spa(page, EDIT_PATH);
  const persisted = reread
    ? ((await (await reread).json()) as { post: PostFixture }).post
    : await postFixture(page);
  assert(persisted);
  await editorReady(page);
  assert.equal(persisted.title, TITLE);
  assert(persisted.content_md.includes(BODY));
  assert.deepEqual([...persisted.tags].sort(), ['Rust', '测试', '表单'].sort());
  assert.equal(persisted.summary, '后台浏览器回归摘要');
  assert.equal(persisted.cover_image, fixture.cover_image);
  assert.deepEqual(
    await editorCounts(page),
    sameDocument ? { creates: 2, destroys: 1, active: 1 } : { creates: 1, destroys: 0, active: 1 },
  );
  await page.getByRole('link', { name: '返回文章列表', exact: true }).click();
  await page.waitForURL(`${BASE}/admin/posts`);
  await waitEditorsCleared();
  assert.deepEqual(
    await editorCounts(page),
    sameDocument ? { creates: 2, destroys: 2, active: 0 } : { creates: 0, destroys: 0, active: 0 },
  );
  pass('real retry persists one snapshot; leaving and reopening retain one active editor');

  stage = 'load-failure-retry';
  const fixtureDatabase = process.env.REGRESSION_DB_NAME === 'ygg_browser_test';
  if (!nativeWrite || fixtureDatabase) {
    if (nativeWrite) fixtureSql('ALTER TABLE post_tags RENAME TO unavailable_post_tags');
    else spy.failOnce('getpostbyid', 503, 'Acceptance load failure');
    try {
      await spa(page, EDIT_PATH);
      await heading(page, '文章加载失败').waitFor();
      assert.equal(await page.locator('#tiptap-editor .ProseMirror').count(), 0);
      await screenshot(page, 'light-load-failure');
    } finally {
      if (nativeWrite) fixtureSql('ALTER TABLE unavailable_post_tags RENAME TO post_tags');
    }
    await btn(page, '重新加载').click();
    await editorReady(page);
    assert.equal(await titleInput.inputValue(), TITLE);
    pass('failed load presents retry and then initializes the real article');
  }

  stage = 'mcp-copy';
  await spa(page, '/admin/mcp');
  await heading(page, 'MCP 接入').waitFor();
  await btn(page, '新建令牌').click();
  let tokenRequest: Promise<Playwright.Request> | undefined;
  if (nativeWrite) {
    const lifetime = page.getByRole('radiogroup', { name: '有效期' });
    const thirtyDays = lifetime.getByRole('radio', { name: '30 天' });
    assert.equal(await thirtyDays.getAttribute('aria-checked'), 'true');
    await thirtyDays.press('Home');
    const oneDay = lifetime.getByRole('radio', { name: '1 天' });
    assert.equal(await oneDay.getAttribute('aria-checked'), 'true');
    assert(await oneDay.evaluate((radio) => radio === document.activeElement));
    await oneDay.press('Escape');
    await page.locator('.mcp-form').waitFor({ state: 'detached' });
    await btn(page, '新建令牌').click();
    assert.equal(await thirtyDays.getAttribute('aria-checked'), 'true');
    await thirtyDays.press('ArrowRight');
    assert.equal(await lifetime.getByRole('radio', { name: '90 天' }).getAttribute('aria-checked'), 'true');
    tokenRequest = page.waitForRequest((request) => apiName(request.url()) === 'createmcptoken');
  }
  await page.getByLabel('名称').fill('browser-regression');
  await btn(page, '创建令牌').click();
  await heading(page, '令牌已创建').waitFor();
  if (tokenRequest) {
    assert.equal((await tokenRequest).postDataJSON().lifetime, 'days90');
    pass('MCP 有效期支持键盘操作，重开恢复默认值，并提交当前选中项');
  }
  await btn(page, '显示令牌').click();
  const plaintext = await page.locator('#mcp-plaintext').inputValue();
  assert.match(plaintext, /^ygg_/);
  await page.locator('.mcp-snippet').waitFor();
  await btn(page, '复制一句话接入指令').click();
  await page.getByText(/已复制接入指令/).waitFor();
  assert((await page.evaluate(() => navigator.clipboard.readText())).includes(plaintext));
  await screenshot(page, 'light-mcp-config');
  pass('MCP token creation shows plaintext, client configs and copies a real agent prompt');
  await btn(page, '完成').click();
  await page.locator('.mcp-token-dialog').waitFor({ state: 'detached' });

  if (nativeWrite && fixtureDatabase) {
    stage = 'dashboard-posts';
    fixtureSql(`INSERT INTO posts(author_id,title,slug,content_md,content_html,status,published_at)
      VALUES(1,'已发布的对照文章','dashboard-published','正文','<p>正文</p>','published',NOW())`);
    for (const [label, status, title] of [
      ['草稿', 'draft', TITLE],
      ['已发布', 'published', '已发布的对照文章'],
    ]) {
      await spa(page, '/admin');
      await page.locator('.dash-tile').filter({ hasText: label }).click();
      await page.waitForURL(`${BASE}/admin/posts?status=${status}`);
      await waitSettled(page);
      const tab = page.getByRole('tab', { name: label, exact: true });
      assert.equal(await tab.getAttribute('aria-selected'), 'true');
      const rows = page.locator('tr[data-post-title]');
      assert.equal(await rows.count(), 1);
      assert.equal(await rows.getAttribute('data-post-title'), title);
    }
    await page.getByRole('tab', { name: '全部', exact: true }).click();
    await page.waitForURL(`${BASE}/admin/posts`);
    await page.locator('tr[data-post-title]').nth(1).waitFor();
    pass('仪表盘草稿和已发布卡片直达对应列表，切回全部时清除地址筛选');

    stage = 'preview-viewport';
    await spa(page, `/admin/preview/${encodeURIComponent(persisted.slug)}`);
    const preview = page.locator('[data-preview-source]');
    const track = preview.getByRole('radiogroup', { name: '预览宽度' });
    const desktop = track.getByRole('radio', { name: '桌面' });
    const mobile = track.getByRole('radio', { name: '手机' });
    await desktop.press('ArrowRight');
    assert.equal(await preview.getAttribute('data-width'), 'mobile');
    assert.equal(await mobile.getAttribute('aria-checked'), 'true');
    await preview.getByRole('button', { name: '发布', exact: true }).click();
    await preview.getByRole('link', { name: '查看文章' }).waitFor();
    assert.equal(await preview.getAttribute('data-width'), 'mobile');
    assert.equal(await mobile.getAttribute('aria-checked'), 'true');
    await mobile.press('Home');
    assert.equal(await preview.getAttribute('data-width'), 'desktop');
    assert(await desktop.evaluate((radio) => radio === document.activeElement));
    pass('文章预览支持键盘切换，发布后替换片段时保留选中的预览宽度');
  }

  stage = 'assets-smoke';
  await spa(page, '/admin/assets');
  await heading(page, '素材').waitFor();
  await page.locator('.asset-tile').first().waitFor();
  await page.locator('.asset-tile-open').first().click();
  const detail = page.locator('.asset-detail');
  await detail.getByText('引用', { exact: true }).waitFor();
  assert((await detail.locator('.asset-ref').count()) > 0);
  assert(await detail.getByRole('button', { name: '删除' }).isDisabled());
  await screenshot(page, 'light-assets-references');
  await page.getByRole('tab', { name: /未引用/ }).click();
  await heading(page, '没有未引用的素材').waitFor();
  pass('asset grid, protected references and filter tabs render and respond');

  stage = 'logs-smoke';
  await spa(page, '/admin/logs');
  await heading(page, '运行日志').waitFor();
  const streamCount = () =>
    page.evaluate(() => (window as ScriptWindow).__adminRegression.streams.length);
  await page.waitForFunction(
    () => (window as ScriptWindow).__adminRegression.streams.at(-1)?.opened,
  );
  await page.getByText('已连接', { exact: true }).waitFor();
  const beforeFilters = await streamCount();
  await btn(page, 'DEBUG').click();
  await page.waitForFunction(
    (before) => (window as ScriptWindow).__adminRegression.streams.length > before,
    beforeFilters,
  );
  const beforeSearch = await streamCount();
  const search = page.getByPlaceholder('搜索日志内容，Enter 生效');
  await search.fill('后台回归');
  await search.press('Enter');
  await page.waitForFunction(
    (before) =>
      (window as ScriptWindow).__adminRegression.streams.length > before &&
      (window as ScriptWindow).__adminRegression.streams.at(-1)?.opened,
    beforeSearch,
  );
  assert(
    await page.evaluate(() =>
      (window as ScriptWindow).__adminRegression.streams
        .slice(0, -1)
        .every((stream) => stream.closed),
    ),
    'filter remount must close earlier EventSource instances',
  );
  await screenshot(page, 'light-logs-filter');
  const nativeLogs = (await page.locator('html[data-page-ready="true"]').count()) > 0;
  await spa(page, '/admin/posts');
  assert(
    await page.evaluate((native) => {
      if (native) return sessionStorage.getItem('admin-regression-logs-closed') === 'true';
      return (window as ScriptWindow).__adminRegression.streams.every((stream) => stream.closed);
    }, nativeLogs),
    'leaving logs must close the remaining EventSource',
  );
  pass('log level/search filtering reconnects once and closes prior streams on remount/unmount');

  stage = 'friend-save-after-unmount';
  await spa(page, '/admin/friends');
  await heading(page, '添加友链').waitFor();
  await page.getByLabel('站点名称').fill('回归友链');
  await page.locator('#friend-url').fill('https://friend.example.com');
  const endpoint = '**/api/create_friend_link';
  const deliver = Promise.withResolvers<void>();
  await page.route(
    endpoint,
    async (route) => {
      const response = await route.fetch();
      await deliver.promise;
      await route.fulfill({ response });
    },
    { times: 1 },
  );
  try {
    const request = page.waitForRequest(
      (r) => new URL(r.url()).pathname === '/api/create_friend_link',
    );
    await btn(page, '添加').click();
    await request;
    await spa(page, '/admin/posts');
    await heading(page, '添加友链').waitFor({ state: 'detached' });
  } finally {
    deliver.resolve();
  }
  await page.getByText('友链已添加', { exact: true }).waitFor();
  assert.deepEqual(pageErrors, []);
  pass('离开友链管理后迟到的保存响应不会中断后台');
}

async function verifyLayoutVariants(browser: Playwright.Browser) {
  const variants: (Variant & { name: string })[] = [
    { name: 'dark', viewport: { width: 1280, height: 820 }, scheme: 'dark' },
    { name: 'mobile', viewport: { width: 390, height: 844 }, scheme: 'light' },
    { name: 'reduced', viewport: { width: 1200, height: 820 }, scheme: 'light', motion: 'reduce' },
  ];
  for (const variant of variants) {
    stage = variant.name;
    await withAdminPage(browser, variant, async ({ page }) => {
      await page.goto(`${BASE}${EDIT_PATH}`, { waitUntil: 'domcontentloaded', timeout: 90000 });
      await editorReady(page);
      assert.equal(await page.locator('#write-title').inputValue(), TITLE);
      const metrics: Layout = await page.evaluate(
        (name) => ({
          name,
          width: innerWidth,
          documentWidth: document.documentElement.scrollWidth,
          editorWidth: document
            .querySelector<HTMLElement>('#tiptap-editor')!
            .getBoundingClientRect().width,
          dark: document.documentElement.classList.contains('dark'),
        }),
        variant.name,
      );
      layout.push(metrics);
      assert.equal(
        metrics.dark,
        variant.scheme === 'dark',
        'theme must match the browser preference',
      );
      assert(metrics.documentWidth <= metrics.width, 'no horizontal page scroll');
      await screenshot(page, `${variant.name}-editor`);
      const drawer = page.locator('[data-vt-scroll="admin-write-settings"]:visible');
      if (variant.name === 'mobile') {
        assert(metrics.editorWidth >= 180, 'narrow screens must start with a usable editor');
        assert.equal(await drawer.count(), 0, 'narrow screens start with the drawer closed');
        await btn(page, '属性').click();
        await drawer.waitFor();
        await page.locator('#write-summary').fill('侧栏状态检查');
        await page.waitForTimeout(100);
        assert.equal(
          await drawer.count(),
          1,
          'form changes must retain the user-selected drawer state',
        );
        await page.locator('#write-summary').fill('后台浏览器回归摘要');
        await screenshot(page, 'mobile-settings');
      }
      await btn(page, '收起属性').click();
      await drawer.waitFor({ state: 'hidden' });
      await screenshot(page, `${variant.name}-focused-editor`);
      assert(
        await page
          .locator('#tiptap-editor')
          .evaluate((el) => el.getBoundingClientRect().width >= 180),
        'focused editor must retain usable width',
      );
    });
    pass(`${variant.name}: direct load, backfill and focus toggle`);
  }
}

async function main() {
  const browser = await launchBrowser({ sandbox: false });
  let failure: string | undefined;
  try {
    const response = await fetch(`${BASE}${EDIT_PATH}`, {
      headers: { Cookie: `session=${SESSION}` },
    });
    nativeWrite = (await response.text()).includes('data-write-initial');
    if (nativeWrite) await verifyNativeAuth(browser);
    else await verifyAuth(browser);
    await withAdminPage(
      browser,
      { viewport: { width: 1440, height: 1000 }, scheme: 'light' },
      ({ page, spy }) => runDesktopFlow(page, spy),
    );
    await verifyLayoutVariants(browser);
    assert.deepEqual(pageErrors, [], 'browser must not report uncaught application errors');
  } catch (error) {
    failure = String(error instanceof Error ? error.stack || error : error);
    if (currentPage && !currentPage.isClosed()) {
      await screenshot(currentPage, 'failure').catch(() => {});
    }
    throw error;
  } finally {
    await browser.close();
    write({
      base: BASE,
      postId: POST_ID,
      artifactDir: ARTIFACTS,
      screenshots,
      requests,
      pageErrors,
      layout,
      ...(failure ? { failure } : {}),
    });
    console.log('Artifacts:', ARTIFACTS);
  }
}

runCli(main);
