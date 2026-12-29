#!/usr/bin/env bun
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import type { BrowserContextOptions } from 'playwright';
import {
  launchBrowser,
  runCli,
  waitPageReady,
  waitSettled,
  watchPage,
  withPage,
} from './lib/pw.ts';
import { runPsqlSync } from './lib/test-env.ts';

const base = process.env.ADMIN_BASE!;
const artifacts = process.env.REGRESSION_ARTIFACT_DIR!;
const ROUTES = [
  '/',
  '/archives',
  '/friends',
  '/about',
  '/search',
  '/about/writing',
  '/notes',
  '/admin/notes',
  '/admin/logs',
  '/admin/notebooks',
  '/admin/system',
  '/admin/runner',
];

async function adminApi(endpoint: string) {
  const response = await fetch(`${base}/api/${endpoint}`, {
    method: 'POST',
    headers: {
      Cookie: `session=${process.env.ADMIN_SESSION}`,
      Origin: base,
      'Content-Type': 'application/json',
    },
    body: '{}',
  });
  assert.equal(response.status, 200, endpoint);
  return response.json();
}

async function verifyAssetRebuild() {
  const sql = (statement: string) => runPsqlSync('ygg_browser_test', statement);
  const uploads = path.join(process.env.REGRESSION_RUNTIME!, 'uploads');
  fs.writeFileSync(path.join(uploads, 'unreadable.webp'), '损坏的图片');
  sql(`
    UPDATE assets SET filename = '上传原名.webp', alt = '保留说明' WHERE path = 'fixture.webp';
    INSERT INTO assets (id, path, filename, mime, size_bytes, width, height)
    VALUES ('00000000-0000-4000-8000-000000000002', 'unreadable.webp', '损坏.webp', 'image/webp', 20, 200, 100),
           ('00000000-0000-4000-8000-000000000003', 'missing.webp', '已移除.webp', 'image/webp', 20, 200, 100);
  `);

  const rebuild = () => adminApi('rebuild_assets_index');
  const first = await rebuild();
  assert.equal(first.success, true);
  assert.equal(first.updated, 1);
  assert.equal(first.removed, 1);
  assert.equal(first.skipped, 1);
  assert.equal(
    sql("SELECT path || ':' || filename || ':' || COALESCE(alt, '') FROM assets ORDER BY path"),
    'fixture.webp:上传原名.webp:保留说明\nunreadable.webp:损坏.webp:',
  );
  assert.equal(sql('SELECT count(*) FROM asset_refs WHERE post_id = 1'), '1');

  const second = await rebuild();
  assert.equal(second.success, true);
  assert.equal(second.updated, 0);
  assert.equal(second.removed, 0);
  assert.equal(second.skipped, 1);
}

async function main() {
  await verifyAssetRebuild();
  runPsqlSync('ygg_browser_test', "INSERT INTO notebooks(owner_id,title) VALUES(1,'读书笔记')");
  const browser = await launchBrowser();
  const report = {
    pages: [] as { name: string; route: string }[],
    errors: [] as string[],
    requests: [] as string[],
  };
  const variants: (BrowserContextOptions & { name: string })[] = [
    { name: 'desktop-light', viewport: { width: 1440, height: 1000 }, colorScheme: 'light' },
    {
      name: 'mobile-dark',
      viewport: { width: 390, height: 844 },
      hasTouch: true,
      colorScheme: 'dark',
      reducedMotion: 'reduce',
    },
  ];
  try {
    for (const { name, ...options } of variants) {
      await withPage(
        browser,
        { ...options, base, adminSession: process.env.ADMIN_SESSION! },
        async ({ page }) => {
          const log = watchPage(page, { base });
          for (const route of ROUTES) {
            const response = await page.goto(base + route);
            assert.equal(response?.status(), 200, `${route} 应返回 200`);
            assert.equal(new URL(page.url()).pathname, route, `${route} 不应重定向`);
            await waitPageReady(page, 60_000);
            await page
              .locator(`[data-vt-route="${route}"]`)
              .waitFor({ state: 'attached', timeout: 60000 });
            await page.getByRole('main').first().waitFor({ timeout: 60000 });
            if (route === '/about/writing')
              await page.getByRole('heading', { name: '写作指南', exact: true }).waitFor();
            if (route === '/admin/notes') await page.getByLabel('快速记录').waitFor();
            if (route === '/admin/runner')
              await page.locator('.cm-editor').waitFor({ timeout: 60000 });
            await waitSettled(page);
            assert(!page.url().includes('/login'), `Unauthorized fixture at ${route}`);
            await page.screenshot({
              path: path.join(artifacts, `${name}-${route.replaceAll('/', '-')}.png`),
              fullPage: true,
            });
            report.pages.push({ name, route });
            if (options.hasTouch && route === '/admin/notes') {
              for (const label of ['按公开状态筛选', '按知识库收录筛选', '按笔记本筛选']) {
                const button = page.getByRole('button', { name: label });
                await button.tap();
                const menu = page.getByRole('listbox', { name: label });
                await menu.waitFor();
                await page.keyboard.press('Escape');
                await menu.waitFor({ state: 'hidden' });
              }
            }
            if (options.hasTouch && route === '/admin/logs') {
              const target = page.getByRole('button', { name: '按 target 筛选' });
              await target.tap();
              const menu = page.getByRole('listbox', { name: '按 target 筛选' });
              await menu.getByRole('option', { name: /^yggdrasil::/ }).first().tap();
              await menu.waitFor({ state: 'hidden' });
              assert.match(await target.innerText(), /^yggdrasil::/);
              assert.equal(await page.locator('.admin-scroll').evaluate((el) => el.scrollLeft), 0);
              const nav = page.getByRole('button', { name: '打开后台导航' });
              assert((await nav.boundingBox())!.x >= 0, '选择日志来源后导航按钮不应移出屏幕');
            }
            if (route === '/admin/system') {
              const refresh = page.getByRole('button', { name: '自动刷新', exact: true });
              await refresh.click();
              const menu = page.getByRole('listbox', { name: '自动刷新', exact: true });
              await menu.waitFor();
              await menu.evaluate(async (list) => {
                await Promise.all(list.parentElement!.getAnimations().map((a) => a.finished));
              });
              const triggerBox = (await refresh.boundingBox())!;
              const menuBox = (await menu.boundingBox())!;
              assert(
                Math.abs(menuBox.y - triggerBox.y - triggerBox.height - 6) < 1,
                '刷新选项应出现在按钮下方',
              );
              assert(
                Math.abs(menuBox.x + menuBox.width / 2 - triggerBox.x - triggerBox.width / 2) < 1,
                '刷新选项应与按钮水平居中',
              );
              await menu.getByRole('option', { name: '手动刷新', exact: true }).click();
              assert.equal((await refresh.textContent())?.trim(), '手动刷新');
              await menu.waitFor({ state: 'hidden' });

              await page.getByRole('tab', { name: '数据库', exact: true }).click();
              const metric = page.locator('.sys-metric').filter({
                has: page.getByText('连接', { exact: true }),
              });
              await metric.getByText(/^[1-9]\d* \/ [1-9]\d*$/).waitFor();
              const connections = page.getByRole('region', { name: '活跃连接' });
              await connections.getByRole('cell', { name: /^\d+\.\d 秒$/ }).first().waitFor();
            }
          }
          const missing = await page.goto(`${base}/post/missing-regression-post`);
          assert.equal(missing?.status(), 404);
          await waitPageReady(page);
          await page.getByRole('heading', { name: '这个页面不存在' }).waitFor();
          await page.getByRole('button', { name: '返回首页' }).click();
          await page.waitForURL(`${base}/`);
          await page.locator('[data-vt-route="/"]').waitFor({ state: 'attached' });
          report.errors.push(...log.errors);
          report.requests.push(...log.requests);
        },
      );
    }
    assert.deepEqual(report.errors, []);
  } finally {
    fs.writeFileSync(path.join(artifacts, 'smoke.json'), JSON.stringify(report, null, 2));
    await browser.close();
  }
}

runCli(main);
