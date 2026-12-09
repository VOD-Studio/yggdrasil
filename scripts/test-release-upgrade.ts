#!/usr/bin/env bun
// 保持上一版浏览器标签页打开，在同一地址升级应用和数据库。
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { launchBrowser, waitHydrated, waitPageReady, watchPage, withPage } from './lib/pw.ts';
import { EnvGuard, freePort, ROOT, startAppServer, startPostgres } from './lib/test-env.ts';

const baseline = process.argv[2];
assert(baseline, '用法：bun scripts/test-release-upgrade.ts <已解包的 v1.5.2>');
const oldRoot = path.resolve(baseline);
const newRoot = path.resolve(ROOT, process.env.RELEASE_OUT || 'target/release-dist');
const artifacts = path.resolve(
  process.env.REGRESSION_ARTIFACT_DIR ||
    path.join(ROOT, 'target/regressions', `${Date.now()}-release-upgrade`),
);
fs.mkdirSync(artifacts, { recursive: true });

const guard = new EnvGuard('ygg-release-upgrade-');
try {
  const pg = await startPostgres(guard, {
    prefix: 'ygg-release-upgrade',
    hint: artifacts,
  });
  const port = await freePort();
  const base = `http://127.0.0.1:${port}`;
  const env = {
    ...pg.pgEnv,
    DATABASE_URL: pg.dbUrl('postgres'),
    APP_BASE_URL: base,
    IP: '127.0.0.1',
    PORT: String(port),
    COOKIE_SECURE: 'false',
    ADMIN_USERNAME: '',
    ADMIN_PASSWORD: '',
    ADMIN_EMAIL: '',
    MCP_TOKEN_ENC_KEY: '37'.repeat(32),
  };
  const oldPublic = path.join(oldRoot, 'public');
  const previousPublic = path.join(guard.runtime, 'previous-public');
  fs.symlinkSync(oldPublic, previousPublic, 'dir');
  const previous = await startAppServer(guard, {
    bin: path.join(oldRoot, 'yggdrasil'),
    cwd: guard.runtime,
    env: { ...env, LEPTOS_SITE_ROOT: oldPublic, YGG_SITE_ROOT: oldPublic },
    base,
    stdoutLog: path.join(artifacts, 'old.log'),
    stderrLog: path.join(artifacts, 'old-error.log'),
    label: 'v1.5.2',
  });

  const browser = await launchBrowser();
  try {
    await withPage(browser, { base, viewport: { width: 1440, height: 940 } }, async (watched) => {
      const { context, page } = watched;
      const oldPage = watchPage(page, { base });
      await page.goto(`${base}/about`);
      await waitHydrated(page);
      assert(oldPage.wasm.length > 0, '旧页面应加载 v1.5.2 的 WASM');

      const carriedWasm: string[] = [];
      page.on('response', (response) => {
        const pathname = new URL(response.url()).pathname;
        if (
          response.ok() &&
          response.headers()['x-previous-release'] === '1' &&
          pathname.startsWith('/pkg/') &&
          pathname.endsWith('.wasm')
        ) {
          carriedWasm.push(pathname);
        }
      });

      previous.kill('SIGTERM');
      assert.equal(await previous.exited, 0);
      guard.untrackServer(previous);
      await startAppServer(guard, {
        bin: path.join(newRoot, 'server'),
        cwd: guard.runtime,
        env: {
          ...env,
          YGG_SITE_ROOT: path.join(newRoot, 'public'),
          YGG_PREVIOUS_PUBLIC_DIR: previousPublic,
        },
        base,
        stdoutLog: path.join(artifacts, 'new.log'),
        stderrLog: path.join(artifacts, 'new-error.log'),
        label: '待发布版本',
      });

      // 热备预拉或下一次部署可以更新指针，运行中的应用应继续使用启动时的资源。
      const staging = path.join(guard.runtime, 'next-public');
      fs.mkdirSync(staging);
      const stagedLink = path.join(guard.runtime, 'next-link');
      fs.symlinkSync(staging, stagedLink, 'dir');
      fs.renameSync(stagedLink, previousPublic);

      await page.locator('main a[href="/about/components"]').first().click();
      await page.waitForURL(`${base}/about/components`);
      await page.locator('.showcase-search input').fill('Checkbox');
      const checkbox = page.locator('#showcase-checkbox input[type=checkbox]').first();
      assert.equal(await checkbox.isChecked(), true);
      await checkbox.uncheck();
      assert.equal(await checkbox.isChecked(), false);
      assert(carriedWasm.length > 0, '旧标签页应从上一版资源目录下载 WASM 分包');
      assert.deepEqual(oldPage.errors, []);
      console.log('PASS 旧标签页跨升级加载上一版 WASM 并操作图鉴');

      const newPage = await context.newPage();
      const current = watchPage(newPage, { base });
      await newPage.goto(`${base}/about/components/checkbox`);
      await waitPageReady(newPage);
      await newPage.locator('.showcase-live-actions .segmented-item').last().click();
      assert.match(
        (await newPage.locator('.showcase-code-panel code').textContent()) ?? '',
        /danger=true/,
      );
      assert.deepEqual(current.wasm, []);
      assert.deepEqual(current.errors, []);
      console.log('PASS 新标签页使用原生图鉴，全程零应用 WASM');
    });
  } finally {
    await browser.close();
  }
} finally {
  await guard.cleanup();
}
