#!/usr/bin/env bun
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import {
  apiName,
  attachApiSpy,
  createReporter,
  launchBrowser,
  openPage,
  runCli,
} from './lib/pw.ts';
import { runPsqlSync } from './lib/test-env.ts';

const base = process.env.ADMIN_BASE!;
const artifacts = process.env.REGRESSION_ARTIFACT_DIR!;
const runtime = process.env.REGRESSION_RUNTIME!;
const sql = (statement: string) => runPsqlSync('ygg_browser_test', statement);

async function main() {
  const browser = await launchBrowser();
  const { report, pass, write } = createReporter(path.join(artifacts, 'backup.json'));
  const { context, page } = await openPage(browser, {
    base,
    adminSession: process.env.ADMIN_SESSION!,
    defaultTimeout: 30000,
  });
  page.on('pageerror', (e) => report.errors.push(e.message));
  const spy = await attachApiSpy(page);
  report.requests = spy.requests;

  const create = page.getByRole('button', { name: '创建备份', exact: true });
  const finished = () =>
    page.waitForFunction(() =>
      [...document.querySelectorAll('button')].some(
        (b) => b.textContent!.trim() === '创建备份' && !b.disabled,
      ),
    );
  const expectBackupFailure = async (reason: RegExp) => {
    const failed = page.waitForResponse(
      async (r) =>
        apiName(r.url()) === 'gettaskprogress' && r.ok() && (await r.json()).status === 'Failed',
    );
    await create.click();
    const progress = await (await failed).json();
    assert.equal(progress.result_filename, null);
    assert.match(progress.error, reason);
    await page
      .getByRole('status')
      .filter({ hasText: '数据库备份失败' })
      .getByText(reason)
      .waitFor();
    await finished();
    assert.equal(await page.locator('tbody tr').count(), 0);
    const files = fs
      .readdirSync(path.join(runtime, 'backups'), { withFileTypes: true, recursive: true })
      .filter((entry) => !entry.isDirectory())
      .map((entry) => entry.name);
    assert.deepEqual(files, [], '失败的任务不得留下 SQL、素材包或暂存文件');
  };

  try {
    await page.goto(`${base}/admin/system`);
    await page.getByRole('tab', { name: '备份', exact: true }).click();
    await create.waitFor();
    spy.failOnce('createbackup', 503, 'Regression create failure');
    await create.click();
    await page.getByRole('alert').filter({ hasText: '备份失败' }).waitFor();
    await finished();
    pass('creation failure is visible and releases the operation lock');

    await expectBackupFailure(/数据库备份需要 pg_dump，请安装 PostgreSQL 客户端/);
    pass('missing pg_dump fails the real task without publishing SQL or uploads');

    const pgDump = Bun.which('pg_dump');
    assert(pgDump, 'backup regression requires a real pg_dump on the host PATH');
    const appPgDump = path.join(runtime, 'pg-bin', 'pg_dump');
    fs.writeFileSync(appPgDump, '#!/bin/sh\nprintf "%s" "partial dump"\nexit 7\n', { mode: 0o755 });
    await expectBackupFailure(/pg_dump 导出失败:.*\b7\b/);
    pass('nonzero pg_dump exit discards partial stdout and reports its status with empty stderr');

    fs.unlinkSync(appPgDump);
    fs.symlinkSync(pgDump, appPgDump);

    await create.click();
    const row = page.locator('tbody tr').first();
    await row.waitFor();
    await finished();
    const filename = (await row.locator('td').first().textContent())!.trim();
    assert.match(filename, /\.sql$/);
    assert.equal(await row.locator('td').nth(2).textContent(), 'pg_dump');
    await row.getByRole('link', { name: '素材', exact: true }).waitFor();
    assert(spy.count('gettaskprogress') > 0);
    pass('real pg_dump backup completes through progress polling and appears in the list');

    const download = await context.request.get(`${base}/api/database/backups/${filename}`);
    assert(download.ok());
    const backup = await download.body();
    assert(backup.toString().includes('-- YGGDRASIL BACKUP v1'));

    sql("UPDATE posts SET title='after backup' WHERE id=1");
    await row.getByRole('button', { name: '恢复', exact: true }).click();
    const restored = page.waitForResponse(async (response) => {
      if (apiName(response.url()) !== 'gettaskprogress' || !response.ok()) return false;
      const task = await response.json();
      return task.kind === 'Restore' && (task.status === 'Done' || task.status === 'Failed');
    });
    await page.getByRole('button', { name: '确认恢复', exact: true }).click();
    const progress = await (await restored).json();
    assert.equal(progress.status, 'Done', progress.error ?? progress.stage);
    await page.getByText('100%', { exact: true }).waitFor();
    await finished();
    assert.equal(sql('SELECT title FROM posts WHERE id=1'), '回归测试文章');
    assert.equal(spy.count('restorebackup'), 1);
    pass('confirmed restore makes one request and restores the actual database snapshot');

    await page.locator('input[type=file]').setInputFiles({
      name: 'manual_regression_import.sql',
      mimeType: 'application/sql',
      buffer: backup,
    });
    const imported = page.locator('tbody tr').filter({ hasText: 'manual_regression_import.sql' });
    await imported.waitFor();
    pass('authenticated import registers a real signed backup and refreshes the list');
    await imported.getByRole('button', { name: '删除', exact: true }).click();
    await page.getByRole('button', { name: '确认删除', exact: true }).click();
    await imported.waitFor({ state: 'detached' });
    pass('confirmed deletion removes the imported backup');

    const salvageFilename = 'renamed_legacy_export.sql';
    const salvage = Buffer.from(
      '-- YGGDRASIL BACKUP v1\n-- created_at: 2026-08-10\n-- mode: sql-fallback\n\n-- table: posts\n1,旧数据\n',
    );
    const importing = page.waitForResponse(
      (r) => apiName(r.url()) === 'import' && r.request().method() === 'POST',
    );
    await page.locator('input[type=file]').setInputFiles({
      name: salvageFilename,
      mimeType: 'application/sql',
      buffer: salvage,
    });
    const importResponse = await importing;
    assert(importResponse.ok(), await importResponse.text());
    const salvageRow = page.locator('tbody tr').filter({ hasText: salvageFilename });
    await salvageRow.getByText('仅供数据抢救', { exact: true }).waitFor();
    await finished();
    assert(await salvageRow.getByRole('button', { name: '恢复', exact: true }).isDisabled());
    const save = page.waitForEvent('download');
    await salvageRow.getByRole('link', { name: '下载', exact: true }).click();
    const saved = await (await save).path();
    assert(saved);
    assert.deepEqual(fs.readFileSync(saved), salvage);
    await page.screenshot({ path: path.join(artifacts, 'backup-salvage.png'), fullPage: true });

    const refused = await page.request.post(`${base}/api/restore_backup`, {
      headers: { Origin: base },
      data: { filename: salvageFilename, confirm: true },
    });
    assert(!refused.ok(), '恢复接口必须拒绝抢救文件，不得返回任务 ID');
    assert.match(await refused.text(), /这是仅供数据抢救的旧导出，不能直接恢复数据库/);
    assert.equal(sql('SELECT title FROM posts WHERE id=1'), '回归测试文章');
    pass('renamed legacy export is downloadable byte for byte but cannot be restored');
    await salvageRow.getByRole('button', { name: '删除', exact: true }).click();
    await page.getByRole('button', { name: '确认删除', exact: true }).click();
    await salvageRow.waitFor({ state: 'detached' });
    pass('confirmed deletion still removes a salvage-only export');

    spy.failOnce('gettaskprogress', 503, 'Regression progress failure');
    await create.click();
    await page.getByRole('alert').filter({ hasText: '获取备份进度失败' }).waitFor();
    await finished();
    pass('poll failure is visible and permits subsequent operations');
    const refreshed = page.waitForResponse(
      (r) => apiName(r.url()).startsWith('listbackups') && r.ok(),
    );
    await page.getByRole('button', { name: '刷新列表', exact: true }).click();
    await refreshed;
    await page.getByRole('alert').waitFor({ state: 'detached' });
    pass('successful explicit refresh clears the previous error');

    await create.click();
    const started = spy.count('gettaskprogress');
    await page.getByRole('tab', { name: '数据库', exact: true }).click();
    await page.waitForTimeout(2000);
    assert.equal(spy.count('gettaskprogress'), started);
    await page.getByRole('tab', { name: '备份', exact: true }).click();
    await create.waitFor();
    await create.click();
    await page.getByText('100%', { exact: true }).waitFor();
    await finished();
    pass('unmount stops polling and re-entry can start a new backup');

    for (const v of [
      { name: 'light', width: 1440, height: 1000, scheme: 'light' },
      { name: 'mobile-dark', width: 390, height: 844, scheme: 'dark' },
    ] as const) {
      await page.setViewportSize({ width: v.width, height: v.height });
      await page.emulateMedia({ colorScheme: v.scheme, reducedMotion: 'reduce' });
      await page.screenshot({ path: path.join(artifacts, `backup-${v.name}.png`), fullPage: true });
    }
    assert.deepEqual(report.errors, []);
  } finally {
    write();
    await browser.close();
  }
}

runCli(main);
