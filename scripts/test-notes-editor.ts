#!/usr/bin/env bun
/**
 * 运行：make regression-build && make test-browser BROWSER_SUITE=notes
 * 由 scripts/regression.ts 启动隔离 PostgreSQL、应用和管理员 session，准备 Bun、
 * Playwright Chromium 与 psql；不连接生产数据库。直接运行时必须提供同样的
 * ADMIN_BASE / ADMIN_SESSION / PLAYWRIGHT_MODULE / REGRESSION_ARTIFACT_DIR，
 * 以及指向一次性 ygg_browser_test 的 PG* 环境，应用 APP_BASE_URL 必须与 ADMIN_BASE 同源。
 * 批量回归只选择本次创建的两条笔记，并在 finally 中按准确 ID 清理。
 * Real database saves, with delays/failures injected only where named in the report.
 */
import assert from 'node:assert/strict';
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
  waitPageReady,
  withPage,
} from './lib/pw.ts';
import { runPsqlSync } from './lib/test-env.ts';

interface Note {
  id: number;
  version: number;
  published_version: number | null;
  knowledge_version: number | null;
}

const base = process.env.ADMIN_BASE!;
const artifacts = process.env.REGRESSION_ARTIFACT_DIR!;
const { report, pass, write } = createReporter(path.join(artifacts, 'notes.json'));
const sql = (statement: string) => runPsqlSync('ygg_browser_test', statement);
const latestNote = (): Note =>
  JSON.parse(sql('SELECT row_to_json(n) FROM notes n ORDER BY id DESC LIMIT 1'));
const noteTitle = (id: number) =>
  sql(
    `SELECT r.title FROM note_revisions r JOIN notes n ON n.id=r.note_id AND n.version=r.version WHERE n.id=${id}`,
  );

const VIEW_PRESETS = {
  'desktop-light': { width: 1440, height: 1000, scheme: 'light', motion: 'no-preference' },
  'desktop-dark': { width: 1440, height: 1000, scheme: 'dark', motion: 'no-preference' },
  'mobile-light': { width: 390, height: 844, scheme: 'light', motion: 'reduce' },
  'mobile-dark': { width: 390, height: 844, scheme: 'dark', motion: 'reduce' },
} as const;

const btn = (scope: Playwright.Page | Playwright.Locator, name: string) =>
  scope.getByRole('button', { name, exact: true });
const isApi = (r: Playwright.Request | Playwright.Response, prefix: string) =>
  apiName(r.url()).startsWith(prefix);
// 页头保存状态：已保存且没有新的修改。
const saved = (page: Playwright.Page) =>
  page.locator('.write-status[data-state="saved"]').waitFor();
const shot = (page: Playwright.Page, name: string, opts: Playwright.PageScreenshotOptions = {}) =>
  page.screenshot({ path: path.join(artifacts, `${name}.png`), ...opts });

async function setView(page: Playwright.Page, preset: keyof typeof VIEW_PRESETS) {
  const { width, height, scheme, motion } = VIEW_PRESETS[preset];
  await page.setViewportSize({ width, height });
  await page.emulateMedia({ colorScheme: scheme, reducedMotion: motion });
}

async function gotoReady(page: Playwright.Page, route: string) {
  await page.goto(`${base}${route}`);
  await waitPageReady(page);
}

async function verifyFrontSourceToggle(page: Playwright.Page) {
  const editor = page.locator('.note-edit[data-variant="document"]');
  const toggle = editor.getByTitle('切换 Markdown 源码');
  await toggle.scrollIntoViewIfNeeded();
  assert(
    await toggle.evaluate((button) => {
      const { right, top, height } = button.getBoundingClientRect();
      return button.contains(document.elementFromPoint(right - 2, top + height / 2));
    }),
    '源码切换按钮的右侧应完整显示并可点击',
  );
  await toggle.click();
  await editor.locator('.tiptap-source-textarea').waitFor();
  await editor.getByTitle('切换富文本').click();
  await editor.locator('.ProseMirror').waitFor();
}

async function apiPost<T = unknown>(
  page: Playwright.Page,
  name: string,
  body: unknown,
): Promise<T> {
  const response = await page.request.post(`${base}/api/${name}`, {
    headers: { Origin: base },
    data: body,
  });
  assert(response.ok(), `${name}: ${response.status()} ${await response.text()}`);
  return response.json() as Promise<T>;
}

const delayApiOnce = (page: Playwright.Page, prefix: string, ms = 700) =>
  page.route(
    (url) => url.pathname.startsWith('/api/') && apiName(url.href).startsWith(prefix),
    async (route) => {
      await Bun.sleep(ms);
      await route.fallback().catch(() => {});
    },
    { times: 1 },
  );

// 前台就地编辑：访客看不到入口；发布框、随记与阅读页的编辑都写入真实数据库。
async function frontEditing(
  page: Playwright.Page,
  browser: Playwright.Browser,
  spy: FaultInjector,
) {
  const prefix = `前台回归-${crypto.randomUUID().slice(0, 8)}`;
  const created = (): Note[] =>
    JSON.parse(
      sql(`SELECT coalesce(json_agg(row_to_json(n) ORDER BY n.id), '[]') FROM notes n
        WHERE EXISTS (SELECT 1 FROM note_revisions r WHERE r.note_id=n.id
          AND (r.content_md LIKE '%${prefix}%' OR r.title LIKE '%${prefix}%'))`),
    );
  const editClosed = () => page.locator('.note-edit').waitFor({ state: 'detached' });

  try {
    await withPage(browser, {}, async ({ page: visitor }) => {
      visitor.on('pageerror', (e) => report.errors.push(`visitor: ${e.message}`));
      await gotoReady(visitor, '/notes');
      assert.equal(await visitor.locator('.notes-compose').count(), 0);
      assert.equal(await visitor.locator('.note-moment-edit, .note-document-actions').count(), 0);
      assert.equal(await visitor.locator('link[href*="admin.css"]').count(), 0);
      pass('visitors get no front-end editing controls or admin styles');

      await setView(page, 'desktop-light');
      await gotoReady(page, '/notes');
      const box = page.getByLabel('写一条随记');
      await box.fill(`${prefix} 第一条随记`);
      await page.getByLabel('随记标签').fill('回归, 前台');
      await shot(page, 'notes-front-compose');
      spy.failOnce('actonnote', 503, 'Regression publish failure');
      await btn(page, '发布').click();
      const retry = btn(page, '重试发布');
      await retry.waitFor();
      let rows = created();
      assert.equal(rows.length, 1);
      assert.equal(rows[0]!.published_version, null);
      await retry.click();
      const moment = page.locator('.note-moment').filter({ hasText: `${prefix} 第一条随记` });
      await moment.waitFor();
      rows = created();
      assert.equal(rows.length, 1, '重试不得重复建草稿');
      assert.equal(rows[0]!.published_version, rows[0]!.version);
      assert.equal(await box.inputValue(), '');
      pass('quick publish retries only the publish step after a failure');

      await moment.hover();
      await btn(moment, '编辑').click();
      const momentBody = moment.locator('.note-edit .ProseMirror');
      await momentBody.waitFor();
      await momentBody.click();
      await page.keyboard.press('End');
      await page.keyboard.type('，补充一句');
      await saved(page);
      const draft = created()[0]!;
      assert(draft.version > (draft.published_version ?? 0));
      await btn(moment, '发布更新').click();
      await editClosed();
      await page.locator('.note-moment').filter({ hasText: '补充一句' }).waitFor();
      const republished = created()[0]!;
      assert.equal(republished.published_version, republished.version);
      pass('moments edit in place and republish from the stream');

      const slug = sql(`SELECT slug FROM notes WHERE id=${republished.id}`);
      const retitled = `${prefix} 改过的标题`;
      await gotoReady(page, `/notes/${slug}`);
      await btn(page, '编辑').click();
      const title = page.getByLabel('笔记标题');
      await title.waitFor();
      await title.fill(retitled);
      await saved(page);
      await shot(page, 'notes-front-reading-edit');
      await btn(page, '完成').click();
      await editClosed();
      await page.getByText('有未发布的修改', { exact: true }).waitFor();
      assert.notEqual(await page.locator('.note-document-title').textContent(), retitled);
      await gotoReady(visitor, `/notes/${slug}`);
      assert.notEqual(await visitor.locator('.note-document-title').textContent(), retitled);
      await btn(page, '编辑').click();
      await btn(page, '发布更新').click();
      await editClosed();
      assert.equal(await page.locator('.note-document-title').textContent(), retitled);
      assert.equal(await page.getByText('有未发布的修改', { exact: true }).count(), 0);
      assert.equal(await page.title(), `${retitled} · 笔记`);
      await visitor.goto(`${base}/notes/${slug}`);
      await visitor.getByRole('heading', { name: retitled }).waitFor();
      pass('reading page keeps the public version until the in-place edit is published');

      await gotoReady(page, '/notes');
      await box.fill(`${prefix} 展开的正文`);
      await page.getByRole('button', { name: '展开完整编辑器' }).click();
      const card = page.locator('.note-edit-card');
      await card.locator('.ProseMirror').waitFor();
      assert.equal(await card.locator('.ProseMirror').textContent(), `${prefix} 展开的正文`);
      await card.getByRole('radio', { name: '主题笔记', exact: true }).click();
      await card.getByLabel('笔记标题').fill(`${prefix} 展开的主题`);
      await saved(page);
      await btn(card, '发布').click();
      await page.waitForURL(/\/notes\/[0-9a-f]{32}$/);
      await page.getByRole('heading', { name: `${prefix} 展开的主题` }).waitFor();
      const topic = created().find((row) => row.id !== republished.id)!;
      assert.equal(topic.published_version, topic.version);
      pass('expanded compose publishes a topic note and opens it');

      await btn(page, '编辑').click();
      await page.locator('.note-edit .ProseMirror').waitFor();
      await page.locator('#note-edit-settings').click();
      const drawer = page.locator('#note-edit-drawer');
      await btn(drawer, `预览 v${topic.version}`).click();
      const desktopPreview = page.getByRole('dialog', { name: `历史版本 v${topic.version}` });
      await desktopPreview.getByText(`${prefix} 展开的正文`, { exact: true }).waitFor();
      await page.keyboard.press('Escape');
      await desktopPreview.waitFor({ state: 'detached' });
      await drawer.waitFor();
      await btn(drawer, '关闭设置').click();
      await drawer.waitFor({ state: 'detached' });

      await setView(page, 'desktop-dark');
      await verifyFrontSourceToggle(page);
      pass('桌面前台编辑按钮完整显示，能在富文本和源码之间切换');
      await page.locator('#note-edit-settings').click();
      const closeSettings = btn(drawer, '关闭设置');
      await closeSettings.hover();
      const tipSelector = '#note-edit-drawer .write-drawer-head [role="tooltip"]';
      await page.waitForFunction((selector) => {
        const tip = document.querySelector(selector);
        return tip !== null && getComputedStyle(tip).opacity === '1';
      }, tipSelector);
      const tip = await page.locator(tipSelector).boundingBox();
      const panel = await drawer.locator('.note-drawer').boundingBox();
      assert(tip && panel);
      assert(
        tip.x >= panel.x &&
          tip.y >= panel.y &&
          tip.x + tip.width <= panel.x + panel.width &&
          tip.y + tip.height <= panel.y + panel.height,
        '关闭设置的提示应完整显示在面板内',
      );
      await closeSettings.click();
      await drawer.waitFor({ state: 'detached' });
      pass('桌面设置提示完整显示，点击关闭后可重新打开');
      await btn(page, '完成').click();
      await editClosed();

      await withPage(
        browser,
        { base, adminSession: process.env.ADMIN_SESSION!, isMobile: true, hasTouch: true },
        async ({ page: mobile }) => {
          mobile.on('pageerror', (e) => report.errors.push(`mobile: ${e.message}`));
          await setView(mobile, 'mobile-dark');
          await gotoReady(mobile, new URL(page.url()).pathname);
          await btn(mobile, '编辑').tap();
          await verifyFrontSourceToggle(mobile);
          pass('手机前台编辑按钮完整显示，能在富文本和源码之间切换');
          await mobile.locator('#note-edit-settings').tap();
          const sheet = mobile.locator('#note-edit-sheet:popover-open');
          const preview = btn(sheet, `预览 v${topic.version}`);
          await preview.tap();
          const dialog = mobile.getByRole('dialog', { name: `历史版本 v${topic.version}` });
          await dialog.getByText(`${prefix} 展开的正文`, { exact: true }).waitFor();
          await shot(mobile, 'notes-front-mobile-history');
          await mobile.keyboard.press('Escape');
          await dialog.waitFor({ state: 'detached' });
          await sheet.waitFor();
          await shot(mobile, 'notes-front-mobile-sheet');
          await btn(sheet, '关闭设置').tap();
          await mobile.locator('#note-edit-sheet .note-drawer').waitFor({ state: 'detached' });
          await mobile.locator('#note-edit-settings').tap();
          await sheet.waitFor();
          await mobile.keyboard.press('Escape');
          await mobile.locator('#note-edit-sheet').waitFor({ state: 'hidden' });
          await btn(mobile, '完成').tap();
          await mobile.locator('.note-edit').waitFor({ state: 'detached' });
          pass('手机历史预览关闭后，设置抽屉仍可通过按钮和 Esc 关闭');

          const mobileCodeMoment = await apiPost<Note>(page, 'save_note', {
            draft: {
              id: null,
              expected_version: null,
              kind: 'moment',
              title: `${prefix} 手机代码块`,
              content_md: [
                '普通代码：',
                '```rust\nfn main() { println!("hi"); }\n```',
                '可运行代码：',
                '```python runnable\ndef greet(name):\n    return f"Hello, {name}"\n\nprint(greet("Yggdrasil"))\n```',
                '1. 有序列表：',
                '   ```rust\n   let n = 1;\n   ```',
                '   - 嵌套列表：',
                '     ```rust\n     println!("{n}");\n     ```',
              ].join('\n\n'),
              tags: ['手机'],
              notebook_ids: [],
            },
          });
          await apiPost(page, 'act_on_note', {
            id: mobileCodeMoment.id,
            expected_version: mobileCodeMoment.version,
            action: 'publish',
          });

          // 先拦截 CodeMirror，核对可运行块占位与普通代码块在手机端 /notes 的圆角与对齐。
          await mobile.route('**/codemirror/**', (route) => route.abort());
          await setView(mobile, 'mobile-light');
          await gotoReady(mobile, '/notes');
          const streamCard = mobile
            .locator('.note-moment')
            .filter({ hasText: `${prefix} 手机代码块` });
          await streamCard.locator('.post-content > div > pre .copy-code').waitFor();
          const placeholderCheck = await streamCard.evaluate((card) => {
            const kinds = document.querySelector<HTMLElement>('.notes-kinds')!;
            const activeKind = kinds.querySelector<HTMLElement>(
              '.notes-side-item[aria-pressed="true"]',
            )!;
            const kindsRect = kinds.getBoundingClientRect();
            const activeRect = activeKind.getBoundingClientRect();
            const cardRect = card.getBoundingClientRect();
            const plainPre = card.querySelector<HTMLElement>('.post-content > div > pre')!;
            const preRect = plainPre.getBoundingClientRect();
            const listed = card.querySelector<HTMLElement>('.post-content li li > pre')!;
            const listedRect = listed.getBoundingClientRect();
            const runner = card.querySelector<HTMLElement>('.runner')!;
            const runnerRect = runner.getBoundingClientRect();
            const gutter = runner.querySelector<HTMLElement>('.runner-placeholder-gutter')!;
            const codePre = runner.querySelector<HTMLElement>('.runner-placeholder-code')!;
            const gutterRect = gutter.getBoundingClientRect();
            const codeRect = codePre.getBoundingClientRect();
            return {
              overflowX: document.documentElement.scrollWidth > window.innerWidth,
              activeInsideKinds: activeRect.left > kindsRect.left && activeRect.top > kindsRect.top,
              preRadius: Number.parseFloat(getComputedStyle(plainPre).borderTopLeftRadius),
              preAligned:
                Math.abs(preRect.left - cardRect.left) < 1 &&
                Math.abs(preRect.right - cardRect.right) < 1,
              listedInset:
                listedRect.left > preRect.left &&
                listedRect.right <= preRect.right + 0.5 &&
                Number.parseFloat(getComputedStyle(listed).borderTopLeftRadius) >= 10,
              runnerRadius: Number.parseFloat(getComputedStyle(runner).borderTopLeftRadius),
              runnerAligned:
                Math.abs(runnerRect.left - cardRect.left) < 1 &&
                Math.abs(runnerRect.right - cardRect.right) < 1,
              placeholderInsideRunner:
                gutterRect.left >= runnerRect.left - 0.5 &&
                codeRect.left >= gutterRect.right - 0.5 &&
                codeRect.right <= runnerRect.right + 0.5,
              runnerCopyButtons: runner.querySelectorAll('.copy-code').length,
            };
          });
          assert.equal(placeholderCheck.overflowX, false, '手机笔记页不应横向溢出');
          assert(placeholderCheck.activeInsideKinds, '筛选类型选中态边框不应被滚动容器裁切');
          assert(placeholderCheck.preRadius >= 10, '手机笔记流普通代码块应保留圆角');
          assert(placeholderCheck.preAligned, '手机笔记流普通代码块应与随记正文左右对齐');
          assert(placeholderCheck.listedInset, '随记流的嵌套代码块应保留列表缩进和圆角');
          assert(placeholderCheck.runnerRadius >= 10, '手机笔记流可运行代码块应保留圆角');
          assert(placeholderCheck.runnerAligned, '手机笔记流可运行代码块应与随记正文左右对齐');
          assert(
            placeholderCheck.placeholderInsideRunner,
            '可运行块占位行号与代码应完整落在容器内',
          );
          assert.equal(placeholderCheck.runnerCopyButtons, 0, '可运行块占位不应叠加 .copy-code');

          // 放行 CodeMirror，核对滚动进视口后编辑器行号对齐与标题栏无溢出。
          await mobile.unroute('**/codemirror/**');
          await gotoReady(mobile, '/notes');
          const mountedRunner = streamCard.locator('.runner');
          await mountedRunner.scrollIntoViewIfNeeded();
          await mountedRunner.locator('.cm-editor').waitFor();
          const mountedCheck = await mountedRunner.evaluate((runner) => {
            const head = runner.querySelector<HTMLElement>('.runner-head')!;
            const lines = [...runner.querySelectorAll<HTMLElement>('.cm-line')].map(
              (el) => el.getBoundingClientRect().height,
            );
            const gutters = [
              ...runner.querySelectorAll<HTMLElement>('.cm-lineNumbers .cm-gutterElement'),
            ]
              .map((el) => el.getBoundingClientRect().height)
              .filter((height) => height > 0);
            return {
              headOverflow: head.scrollWidth > head.clientWidth + 1,
              lineCount: lines.length,
              gutterAligned:
                gutters.length === lines.length &&
                gutters.every((height, i) => Math.abs(height - lines[i]!) < 1),
            };
          });
          assert.equal(mountedCheck.headOverflow, false, '手机可运行块标题栏不应溢出');
          assert(
            mountedCheck.lineCount >= 4 && mountedCheck.gutterAligned,
            '行号高度应与代码行对齐',
          );
          await shot(mobile, 'notes-front-mobile-stream');
          pass('手机笔记流代码块与可运行块保留圆角、占位无裁切且行号对齐');

          await streamCard.getByRole('link', { name: '打开这条随记' }).tap();
          const listed = mobile.locator('#note-content li > pre');
          await listed.first().scrollIntoViewIfNeeded();
          await listed.first().locator('.copy-code').waitFor();
          for (const width of [390, 744, 767, 768]) {
            await mobile.setViewportSize({ width, height: 844 });
            const blocks = await listed.evaluateAll((nodes) =>
              nodes.map((node) => {
                const rect = node.getBoundingClientRect();
                const item = node.parentElement!.getBoundingClientRect();
                const text = document.createRange();
                text.selectNodeContents(node.querySelector('code')!);
                return {
                  left: rect.left,
                  right: document.documentElement.clientWidth - rect.right,
                  textLeft: text.getBoundingClientRect().left,
                  inList: Math.abs(rect.left - item.left) < 1 && Math.abs(rect.right - item.right) < 1,
                  radius: Number.parseFloat(getComputedStyle(node).borderTopLeftRadius),
                };
              }),
            );
            assert.equal(blocks.length, 2, '笔记详情应同时显示一级和嵌套列表代码');
            for (const block of blocks) {
              if (width <= 767) {
                assert(
                  Math.abs(block.left) < 0.5 && Math.abs(block.right) < 0.5,
                  `${width}px 列表代码应贴边`,
                );
                assert.equal(block.radius, 0);
                assert(Math.abs(block.textLeft - 24) < 1, '代码文字应与笔记正文左对齐');
              } else {
                assert(block.inList && block.radius >= 10, '双栏笔记的代码块应留在列表内');
              }
            }
          }
          pass('笔记详情列表代码在手机贴边，768px 起恢复列表缩进');
        },
      );
    });
  } finally {
    await setView(page, 'desktop-light');
    const ids = created().map((row) => row.id);
    if (ids.length) sql(`DELETE FROM notes WHERE id IN (${ids.join(',')})`);
  }
}

async function batchNotes(page: Playwright.Page, spy: FaultInjector) {
  const fixtures: Note[] = [];
  const prefix = `批量回归-${crypto.randomUUID()}`;
  const titles = [`${prefix}-甲`, `${prefix}-乙`];
  const read = (id: number) => apiPost<Note>(page, 'get_owned_note', { id, version: null });
  const selection = (index: number) =>
    page.getByRole('checkbox', { name: `选择笔记「${titles[index]}」`, exact: true });
  const toolbar = page.getByRole('toolbar', { name: '笔记批量操作' });
  const search = page.getByPlaceholder('搜索标题、正文或标签');
  const selectAll = page.getByRole('checkbox', { name: '全选本页笔记', exact: true });
  const selectFixtures = async () => {
    await selection(0).waitFor();
    await selection(1).waitFor();
    await selectAll.check();
    assert(await selection(0).isChecked());
    assert(await selection(1).isChecked());
  };
  const assertStates = async (pub: boolean, know: boolean) => {
    for (const fixture of fixtures) {
      const current = await read(fixture.id);
      assert.equal(current.published_version, pub ? current.version : null);
      assert.equal(current.knowledge_version, know ? current.version : null);
    }
  };
  const act = async (label: string, confirm?: string) => {
    const writesBefore = spy.count('batchactonnotes');
    const response = page.waitForResponse((r) => apiName(r.url()) === 'batchactonnotes');
    const refreshed = page.waitForResponse(
      (r) =>
        r.ok() &&
        (apiName(r.url()) === 'listownednotes' ||
          new URL(r.url()).pathname === '/admin/fragments/notes'),
    );
    await btn(toolbar, label).click();
    if (confirm) {
      const dialog = page.getByRole('alertdialog');
      await dialog.waitFor();
      assert.match(await dialog.innerText(), /当前工作稿/);
      // 打开 ConfirmDialog 不得提前发送批量写入。
      assert.equal(spy.count('batchactonnotes'), writesBefore);
      await btn(dialog, confirm).click();
    }
    assert((await response).ok(), `批量操作失败：${label}`);
    await refreshed;
    await toolbar.waitFor({ state: 'hidden' });
    assert.equal(await selection(0).isChecked(), false);
    assert.equal(await selection(1).isChecked(), false);
  };

  try {
    for (const fixtureTitle of titles) {
      fixtures.push(
        await apiPost<Note>(page, 'save_note', {
          draft: {
            id: null,
            expected_version: null,
            kind: 'topic',
            title: fixtureTitle,
            content_md: `隔离笔记正文 ${prefix}`,
            tags: [],
            notebook_ids: [],
          },
        }),
      );
    }
    await page.goto(`${base}/admin/notes`);
    const filtered = page.waitForResponse((response) => {
      if (!response.ok()) return false;
      const url = new URL(response.url());
      if (url.pathname === '/admin/fragments/notes') return url.searchParams.get('q') === prefix;
      return (
        apiName(response.url()) === 'listownednotes' &&
        response.request().postDataJSON().filter.query === prefix
      );
    });
    await search.fill(prefix);
    await filtered;
    await selection(0).waitFor();
    await selection(1).waitFor();
    // 精确限定本次 fixture，避免全选影响其他笔记。
    assert.equal(await page.getByRole('checkbox', { name: /^选择笔记「/ }).count(), 2);
    await selection(0).check();
    await btn(toolbar, '取消选择').click();
    assert.equal(await selection(0).isChecked(), false);
    await toolbar.waitFor({ state: 'hidden' });
    pass('batch cancel selection clears checked notes');

    await selection(0).check();
    await search.fill(titles[1]!);
    await selection(0).waitFor({ state: 'hidden' });
    assert.equal(await selection(1).isChecked(), false);
    await toolbar.waitFor({ state: 'hidden' });
    await search.fill(prefix);

    const transitions: {
      label: string;
      confirm?: string;
      expect?: [pub: boolean, know: boolean];
      passMsg?: string;
    }[] = [
      {
        label: '设为公开',
        confirm: '确认公开',
        expect: [true, false],
        passMsg: 'batch publish confirms current drafts and resets selection',
      },
      { label: '收录到 AI 知识库', confirm: '确认收录', expect: [true, true] },
      {
        label: '设为私密',
        expect: [false, true],
        passMsg: 'batch private leaves knowledge snapshots intact',
      },
      // 再公开后移出知识库，以非空公开版本证明两个状态互不影响。
      { label: '设为公开', confirm: '确认公开' },
      {
        label: '移出 AI 知识库',
        expect: [true, false],
        passMsg: 'batch exclusion leaves public snapshots intact',
      },
    ];
    for (const step of transitions) {
      await selectFixtures();
      await act(step.label, step.confirm);
      if (step.expect) await assertStates(...step.expect);
      if (step.passMsg) pass(step.passMsg);
    }
    pass('search filter clears page-local batch selection');
  } finally {
    if (fixtures.length) {
      sql(`DELETE FROM notes WHERE id IN (${fixtures.map((fixture) => fixture.id).join(',')})`);
    }
  }
}

async function batchNotebooks(page: Playwright.Page) {
  const prefix = `目录回归-${crypto.randomUUID()}`;
  const bookTitle = `${prefix} 笔记本`;
  const title = (index: number) => `${prefix} ${String(index).padStart(2, '0')}`;
  const open = btn(page, '添加笔记');
  const dialog = page.getByRole('dialog', { name: '添加笔记' });
  const search = dialog.getByRole('searchbox', { name: '搜索标题、正文或标签' });
  const noteRow = (index: number) => dialog.getByText(title(index), { exact: true });
  const pick = (index: number) =>
    dialog.getByRole('checkbox', { name: `选择笔记「${title(index)}」` });
  const add = btn(dialog, '加入');
  const addResponse = () => page.waitForResponse((r) => apiName(r.url()) === 'addnotebooknotes');
  const saveNotebook = async () => {
    await btn(page, '保存').click();
    await btn(page, '已保存').waitFor();
  };

  try {
    sql(`WITH fixture AS (
      INSERT INTO notes(owner_id,slug,version)
      SELECT 1, '${prefix}-' || lpad(i::text,2,'0'), 1 FROM generate_series(1,24) AS g(i)
      ORDER BY i RETURNING id,slug
    )
    INSERT INTO note_revisions(note_id,version,kind,title,content_md,content_html)
    SELECT id,1,CASE WHEN right(slug,2)='01' THEN 'moment' ELSE 'topic' END,
      '${prefix} ' || right(slug,2), '正文', '<p>正文</p>' FROM fixture`);
    const ids: number[] = JSON.parse(
      sql(`SELECT json_agg(id ORDER BY slug) FROM notes WHERE slug LIKE '${prefix}-%'`),
    );
    const idsFor = (...indices: number[]) => indices.map((index) => ids[index - 1]!);
    await setView(page, 'desktop-light');
    await page.goto(`${base}/admin/notebooks`);
    await page.getByRole('heading', { name: '还没有笔记本' }).waitFor();
    await page.locator('.admin-page-actions').getByRole('button', { name: '新建笔记本' }).click();
    await page.getByLabel('名称', { exact: true }).fill(bookTitle);
    await page.getByRole('button', { name: '创建笔记本' }).click();
    await page.getByText('这个笔记本还没有笔记。').waitFor();
    await page.getByRole('switch', { name: '公开展示这个笔记本' }).click();
    await saveNotebook();
    const bookId = Number(sql(`SELECT id FROM notebooks WHERE title='${bookTitle}'`));
    const storedOrder = () =>
      sql(
        `SELECT string_agg(note_id::text, ',' ORDER BY position) FROM notebook_notes WHERE notebook_id=${bookId}`,
      );
    const directory = page.locator('.admin-notebook-row-title');

    await open.click();
    await search.fill(prefix);
    await pick(24).waitFor();
    await dialog.getByText('访客可在目录中看到已发布的笔记。').waitFor();
    assert(await add.isDisabled());
    await noteRow(24).click();
    assert(await pick(24).isChecked());
    const selectPage = dialog.getByRole('checkbox', { name: '全选本页可加入的笔记' });
    assert(await selectPage.evaluate((input: HTMLInputElement) => input.indeterminate));
    await selectPage.check();
    await dialog.getByText('已选 20 篇', { exact: true }).waitFor();
    await selectPage.uncheck();
    await pick(24).check();
    await pick(23).check();
    await shot(page, 'notebook-picker-desktop', { animations: 'disabled' });
    const initial = addResponse();
    await add.click();
    assert.equal((await (await initial).json()).added, 2);
    await dialog.waitFor({ state: 'hidden' });
    assert.deepEqual(await directory.allTextContents(), [title(24), title(23)]);
    assert(await open.evaluate((button) => button === document.activeElement));
    await page.getByRole('button', { name: `上移「${title(23)}」` }).click();

    await open.click();
    await search.fill(prefix);
    await noteRow(24).waitFor();
    const joined = dialog.locator('li').filter({ hasText: title(24) });
    assert.match((await joined.textContent()) ?? '', /已加入/);
    await dialog.getByRole('radio', { name: '未加入', exact: true }).click();
    await pick(22).check();
    assert.equal(await joined.count(), 0);
    await btn(dialog, '下一页').click();
    await pick(1).focus();
    await page.keyboard.press('Space');
    assert(await pick(1).isChecked());
    await search.fill(title(3));
    await pick(3).waitFor();
    await dialog.getByRole('radio', { name: '已选', exact: true }).click();
    assert.deepEqual(await dialog.locator('.notebook-picker-row-title').allTextContents(), [
      title(22),
      title(1),
    ]);

    // 选择后被另一页面移入回收站的笔记让整批失败，恢复后可用原勾选重试。
    const [last, staleEditor] = idsFor(1, 22);
    const trashed = await apiPost<Note>(page, 'act_on_note', {
      id: last,
      expected_version: 1,
      action: 'trash',
    });
    const failed = addResponse();
    await add.click();
    assert.equal((await failed).ok(), false);
    await dialog
      .getByRole('alert')
      .getByText(/已移入回收站/)
      .waitFor();
    assert.equal(storedOrder(), idsFor(24, 23).join(','));
    assert(await pick(22).isChecked());
    assert(await pick(1).isChecked());
    await apiPost(page, 'act_on_note', {
      id: last,
      expected_version: trashed.version,
      action: 'restore',
    });

    await setView(page, 'mobile-dark');
    await shot(page, 'notebook-picker-mobile', { animations: 'disabled' });
    const retried = addResponse();
    await add.click();
    assert.equal((await (await retried).json()).added, 2);
    await dialog.waitFor({ state: 'hidden' });
    assert.deepEqual(await directory.allTextContents(), [
      title(23),
      title(24),
      title(22),
      title(1),
    ]);
    await page.locator('.admin-notebook-item-meta').filter({ hasText: /4 篇/ }).waitFor();
    assert.equal(storedOrder(), idsFor(24, 23, 22, 1).join(','));
    await saveNotebook();
    assert.equal(storedOrder(), idsFor(23, 24, 22, 1).join(','));

    const savedNote = await apiPost<{ notebook_ids: number[] }>(page, 'save_note', {
      before_notebooks: [],
      draft: {
        id: staleEditor,
        expected_version: 1,
        kind: 'topic',
        title: title(22),
        content_md: '从较早打开的编辑器保存正文',
        notebook_ids: [],
      },
    });
    assert.deepEqual(savedNote.notebook_ids, [bookId]);
    const duplicate = await apiPost<{ added: number }>(page, 'add_notebook_notes', {
      id: bookId,
      note_ids: idsFor(22, 1),
    });
    assert.equal(duplicate.added, 0);
    assert.equal(storedOrder(), idsFor(23, 24, 22, 1).join(','));
    pass('notebook picker preserves cross-page selection and directory edits on batch add');

    sql(`UPDATE notes SET published_version=version, published_at=NOW()
      WHERE slug LIKE '${prefix}-%'`);
    await gotoReady(page, '/notes');
    const more = btn(page, '更早的记录');
    await more.waitFor();
    const release = Promise.withResolvers<void>();
    await page.route(
      '**/api/notes/stream-html?*',
      async (route) => {
        await release.promise;
        await route.fallback();
      },
      { times: 1 },
    );
    const moments = page.getByRole('button', { name: /^随记/ });
    try {
      await moments.click();
      await page.locator('.notes-stream[aria-busy="true"]').waitFor();
      assert(await more.isDisabled(), '筛选尚未返回时不能继续翻旧列表');
    } finally {
      release.resolve();
    }
    await page.locator('.notes-stream[aria-busy="false"]').waitFor();
    assert.equal(await moments.getAttribute('aria-pressed'), 'true');
    const cards = page.locator('.notes-stream article');
    assert((await cards.count()) > 0);
    assert.equal(await cards.count(), await page.locator('.notes-stream .note-moment').count());
    await page.getByRole('button', { name: /^全部/ }).click();
    await more.click();
    await cards.nth(20).waitFor();
    pass('切换笔记类型期间不能翻旧列表，返回全部后可以继续翻页');
  } finally {
    sql(
      `DELETE FROM notebooks WHERE title='${bookTitle}'; DELETE FROM notes WHERE slug LIKE '${prefix}-%'`,
    );
  }
}

async function main() {
  const browser = await launchBrowser();
  const { page } = await openPage(browser, {
    base,
    adminSession: process.env.ADMIN_SESSION!,
    defaultTimeout: 30000,
  });
  page.on('pageerror', (e) => report.errors.push(e.message));
  page.on('dialog', (dialog) => dialog.accept());
  const spy = await attachApiSpy(page);
  report.requests = spy.requests;
  const titleInput = page.getByLabel('笔记标题');
  const bodyEditor = page.locator('#note-tiptap .ProseMirror');

  try {
    await page.goto(`${base}/admin/notes/new`);
    await bodyEditor.waitFor();
    const nativeEditor = (await page.locator('[data-note-editor-initial]').count()) > 0;
    const goEditor = (route: string) =>
      nativeEditor ? page.goto(`${base}${route}`) : navigateTo(page, route);
    await titleInput.fill('第一版');
    await bodyEditor.fill('正文保持私密');
    await saved(page);
    const id = latestNote().id;
    const initialVersion = latestNote().version;
    assert.equal(latestNote().published_version, null);
    assert.equal(latestNote().knowledge_version, null);
    pass('autosave creates a private working draft');

    // 暂停首次加载，观察笔记标题与正文骨架，再验证失败后的重试。
    const failEditorLoad = Promise.withResolvers<void>();
    await page.route(
      '**/tiptap/editor.js*',
      async (route) => {
        await failEditorLoad.promise;
        await route.abort();
      },
      { times: 1 },
    );
    await page.goto(`${base}/admin/notes/edit/${id}`, { waitUntil: 'domcontentloaded' });
    const loading = page.getByRole('status', { name: '正在加载正文编辑器' });
    await loading.locator('.skeleton').first().waitFor();
    assert.equal(await titleInput.inputValue(), '第一版');
    failEditorLoad.resolve();
    const retryEditor = btn(page, '重新加载');
    await retryEditor.waitFor();
    await loading.waitFor({ state: 'hidden' });
    await retryEditor.click();
    await bodyEditor.waitFor();
    await loading.waitFor({ state: 'hidden' });
    assert.equal(await bodyEditor.innerText(), '正文保持私密');
    pass('笔记正文加载时显示骨架，加载失败后可重试并恢复正文');

    await delayApiOnce(page, 'savenote');
    const started = page.waitForRequest((r) => isApi(r, 'savenote'));
    await titleInput.fill('提交中的版本');
    await started;
    await titleInput.fill('保存期间继续输入');
    await saved(page);
    assert.equal(noteTitle(id), '保存期间继续输入');
    assert.equal(await titleInput.inputValue(), '保存期间继续输入');
    pass('delayed save preserves new typing and subsequently saves it');

    spy.failOnce('savenote', 503, 'Regression save failure');
    await titleInput.fill('失败后仍保留');
    await page.getByRole('alert').waitFor();
    assert.equal(await titleInput.inputValue(), '失败后仍保留');
    const retry = page.waitForResponse((r) => isApi(r, 'savenote') && r.ok());
    await btn(page, '保存草稿').click();
    await retry;
    await saved(page);
    assert.equal(noteTitle(id), '失败后仍保留');
    pass('failed save retains content and explicit retry persists it');

    await btn(page, '发布到前台').click();
    await btn(page, '更新公开版').waitFor();
    const published = latestNote().published_version;
    await btn(page, '收录当前版本').click();
    await btn(page, '移出').waitFor();
    const knowledge = latestNote().knowledge_version;
    await titleInput.fill('只修改工作稿');
    await bodyEditor.fill('工作稿的新正文');
    await page.waitForResponse((r) => isApi(r, 'savenote') && r.ok());
    await saved(page);
    assert.equal(latestNote().published_version, published);
    assert.equal(latestNote().knowledge_version, knowledge);
    pass('autosave leaves public and knowledge snapshots unchanged');

    const beforePreview = latestNote();
    const preview = btn(page, `预览 v${initialVersion}`);
    const dialog = page.getByRole('dialog', { name: `历史版本 v${initialVersion}` });
    spy.failOnce('getownednote', 503, 'Regression preview failure');
    await delayApiOnce(page, 'getownednote');
    await preview.click();
    await dialog.getByRole('status').waitFor();
    await dialog.getByRole('alert').filter({ hasText: '版本预览加载失败' }).waitFor();
    await btn(dialog, '重新加载').click();
    await dialog.getByRole('heading', { name: '第一版', exact: true }).waitFor();
    await dialog.locator('.md-content').getByText('正文保持私密', { exact: true }).waitFor();
    await shot(page, 'notes-desktop-history');
    await page.keyboard.press('Escape');
    await dialog.waitFor({ state: 'hidden' });
    assert(await preview.evaluate((el) => el === document.activeElement));
    assert.equal(await titleInput.inputValue(), '只修改工作稿');
    assert.equal(await bodyEditor.textContent(), '工作稿的新正文');
    assert.deepEqual(latestNote(), beforePreview);
    pass('历史版本可重试并只读显示旧标题与正文，关闭后回到触发按钮');

    const restore = btn(page, `恢复 v${initialVersion}`);
    await restore.waitFor();
    await delayApiOnce(page, 'getownednote');
    const fetching = page.waitForRequest((r) => isApi(r, 'getownednote'));
    await restore.click();
    await fetching;
    await titleInput.fill('历史加载时继续编辑');
    await page.getByRole('alert').filter({ hasText: '恢复期间有新的编辑' }).waitFor();
    assert.equal(await titleInput.inputValue(), '历史加载时继续编辑');
    pass('delayed history fetch cannot overwrite newer local edits');
    await btn(page, '保存草稿').click();
    await saved(page);
    const beforeRestore = latestNote().version;
    await restore.click();
    await page.getByText('历史版本已恢复为新草稿', { exact: true }).waitFor();
    assert.equal(noteTitle(id), '第一版');
    assert(latestNote().version > beforeRestore);
    assert.equal(latestNote().published_version, published);
    assert.equal(latestNote().knowledge_version, knowledge);
    pass('history restoration writes a new draft version without publishing');

    // Force a real optimistic-lock conflict by advancing the server revision.
    sql(`INSERT INTO note_revisions(note_id,version,kind,title,content_md,content_html,toc_html,summary,tags)
      SELECT note_id,version+1,kind,'外部修改',content_md,content_html,toc_html,summary,tags FROM note_revisions
      WHERE note_id=${id} AND version=(SELECT version FROM notes WHERE id=${id});
      UPDATE notes SET version=version+1 WHERE id=${id};`);
    await titleInput.fill('本地冲突内容');
    await page.getByRole('alert').filter({ hasText: '笔记已在别处修改' }).waitFor();
    assert.equal(await titleInput.inputValue(), '本地冲突内容');
    assert.equal(noteTitle(id), '外部修改');
    pass('real version conflict retains local text and server revision');
    await shot(page, 'notes-conflict', { fullPage: true });

    await page.reload();
    const recover = btn(page, '恢复未保存内容');
    await recover.waitFor();
    await recover.click();
    await saved(page);
    assert.equal(await titleInput.inputValue(), '本地冲突内容');
    pass('reload offers and restores the unsaved session draft');

    await goEditor(`/admin/notes/edit/${id}`);
    await bodyEditor.waitFor();
    for (const preset of ['desktop-dark', 'mobile-light'] as const) {
      await setView(page, preset);
      await shot(page, `notes-${preset}`, { fullPage: true });
    }
    await delayApiOnce(page, 'savenote');
    const leavingSave = page.waitForRequest((r) => isApi(r, 'savenote'));
    await titleInput.fill('离开旧笔记时的请求');
    await leavingSave;
    await goEditor('/admin/notes/new');
    await page.waitForURL('**/admin/notes/new');
    await bodyEditor.waitFor();
    await page.waitForTimeout(1000);
    assert.equal(await titleInput.inputValue(), '');
    assert.equal(await bodyEditor.textContent(), '');
    pass('leaving during save cannot populate the next editor with an old response');

    await setView(page, 'desktop-light');
    await frontEditing(page, browser, spy);
    await batchNotes(page, spy);
    await batchNotebooks(page);
    assert.deepEqual(report.errors, []);
  } finally {
    write();
    await browser.close();
  }
}

runCli(main);
