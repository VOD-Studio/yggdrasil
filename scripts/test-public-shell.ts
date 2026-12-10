#!/usr/bin/env bun
import assert from 'node:assert/strict';
import { join } from 'node:path';
import type { Page } from 'playwright';
import { launchBrowser, waitHydrated, waitPageReady, waitSettled, withPage } from './lib/pw.ts';
import { runPsqlSync } from './lib/test-env.ts';

const base = process.env.ADMIN_BASE;
const artifacts = process.env.REGRESSION_ARTIFACT_DIR;
const native = process.env.REGRESSION_PUBLIC_NATIVE === '1';
assert(base && artifacts, '请通过 scripts/regression.ts public-shell 启动隔离站点');

runPsqlSync(
  'ygg_browser_test',
  `
  INSERT INTO posts(author_id,title,slug,summary,content_md,content_html,status,published_at)
  VALUES (1,'读懂 Rust Waker','shell-waker','怎么通知 Rust 执行器','正文中的 Rust 片段','<p>正文</p>','published','2026-01-03'),
         (1,'阅读笔记','shell-older','旧文章',
          repeat('这里是文章开头。', 30) || E'\\n\\n    const scene = new THREE.Scene();\\n    const pattern = "%_.*";\\n',
          '<p>正文</p>','published','2024-01-03');
  INSERT INTO tags(name) VALUES ('Rust'),('读书');
  INSERT INTO post_tags(post_id,tag_id)
  SELECT p.id, t.id FROM posts p JOIN tags t ON t.name = 'Rust' WHERE p.slug = 'shell-waker'
  UNION ALL
  SELECT p.id, t.id FROM posts p JOIN tags t ON t.name = '读书' WHERE p.slug IN ('shell-waker','shell-older');
  INSERT INTO settings(key,value) VALUES ('site_github_url','https://github.com/yggdrasil-fixture')
  ON CONFLICT(key) DO UPDATE SET value = EXCLUDED.value;
  `,
);

async function ready(page: Page) {
  if (native) {
    await page.locator('html[data-page-ready="true"]').waitFor({ state: 'attached' });
  } else {
    await waitHydrated(page);
  }
}

async function waitForDocumentNavigation(page: Page, url: string) {
  await page.waitForURL(url);
  await waitPageReady(page);
  // 先让新文档触发 pagereveal，再等待转场完成，避免连续前进或后退打断它。
  await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
  await waitSettled(page);
}

async function screenshot(page: Page, name: string) {
  await page.mouse.move(0, 0);
  return page.screenshot({
    path: join(artifacts!, `${name}.png`),
    animations: 'disabled',
    fullPage: true,
  });
}

const browser = await launchBrowser();
try {
  for (const mobile of [false, true]) {
    for (const colorScheme of ['light', 'dark'] as const) {
      const name = `${mobile ? 'mobile' : 'desktop'}-${colorScheme}`;
      await withPage(
        browser,
        {
          viewport: mobile ? { width: 390, height: 844 } : { width: 1440, height: 1000 },
          colorScheme,
          reducedMotion: mobile ? 'reduce' : 'no-preference',
        },
        async ({ page }) => {
          const requests: string[] = [];
          const errors: string[] = [];
          page.on('request', (request) => requests.push(new URL(request.url()).pathname));
          page.on('pageerror', (error) => errors.push(`${page.url()}: ${error.message}`));
          const response = await page.goto(`${base}/about`);
          assert.equal(response?.status(), 200);
          await ready(page);
          assert.equal(await page.title(), '关于 · Yggdrasil');
          assert.equal(await page.locator('.site-nav [aria-current="page"]').textContent(), '关于');
          assert.equal(
            await page.locator('.about-prose-muted').textContent(),
            '从 2024 年的第一篇写到现在，一共 2 篇。',
          );
          assert.deepEqual(await page.locator('.about-tag-name').allTextContents(), [
            '读书',
            'Rust',
          ]);
          assert.equal(
            await page.locator('.about-year-bars').getAttribute('aria-label'),
            '2024 年 1 篇，2025 年 0 篇，2026 年 1 篇',
          );
          assert.equal(
            await page.getByRole('link', { name: 'GitHub' }).getAttribute('href'),
            'https://github.com/yggdrasil-fixture',
          );
          assert.equal(
            await page.locator('meta[property="og:url"]').getAttribute('content'),
            `${base}/about`,
          );
          if (native) {
            assert(!(await response!.text()).includes('palette-input-row'));
            assert(!requests.some((path) => path.startsWith('/pkg/')));
            assert(!requests.some((path) => path.endsWith('yggdrasil-palette.js')));
            assert(!requests.some((path) => path.startsWith('/api/')));
          }
          await screenshot(page, name);

          if (mobile) {
            const menu = page.getByRole('button', { name: '打开导航' });
            await menu.click();
            const drawer = page.getByRole('dialog', { name: '导航' });
            await drawer.waitFor();
            assert.equal(await drawer.locator('a[aria-current="page"]').textContent(), '关于');
            await screenshot(page, `${name}-drawer`);
            await drawer.getByRole('button', { name: '向下拖动或点按关闭' }).click();
            await drawer.waitFor({ state: 'hidden' });
          }

          const trigger = mobile
            ? page.getByRole('button', { name: '搜索', exact: true })
            : page.getByRole('link', { name: '搜索', exact: true });
          await trigger.click();
          const dialog = page.getByRole('dialog', { name: '搜索' });
          const input = dialog.getByRole('combobox');
          await input.waitFor();
          assert.equal(await input.evaluate((node) => node === document.activeElement), true);
          if (native)
            assert.equal(
              requests.filter((path) => path.endsWith('yggdrasil-palette.js')).length,
              1,
            );
          await screenshot(page, `${name}-palette`);
          await input.fill('Rust');
          const post = dialog.getByRole('option', { name: /读懂 Rust Waker/ });
          const tag = dialog
            .getByRole('group', { name: '标签' })
            .getByRole('option', { name: /^Rust/ });
          await post.waitFor();
          await tag.waitFor();
          assert.equal(await post.locator('mark').first().textContent(), 'Rust');
          await screenshot(page, `${name}-results`);
          await input.press('Shift+Tab');
          assert.equal(
            await dialog
              .getByRole('button', { name: '全文搜索「Rust」' })
              .evaluate((node) => node === document.activeElement),
            true,
          );
          await page.keyboard.press('Tab');
          assert.equal(await input.evaluate((node) => node === document.activeElement), true);
          await dialog.getByRole('tab', { name: /^标签/ }).click();
          assert.equal(await post.count(), 0);
          await tag.waitFor();
          await dialog.getByRole('tab', { name: /^全部/ }).click();
          await post.waitFor();
          await input.press('ArrowDown');
          assert.equal(await input.getAttribute('aria-activedescendant'), 'palette-opt-1');
          await input.press('Enter');
          await page.waitForURL(`${base}/tags/Rust`);
          await dialog.waitFor({ state: 'detached' });
          await waitSettled(page);
          assert.equal(
            await page.evaluate(() => localStorage.getItem('yggdrasil-search-recent')),
            '["Rust"]',
          );
          await page.goBack();
          await page.waitForURL(`${base}/about`);
          await ready(page);
          await page.keyboard.press('Control+k');
          await input.waitFor();
          assert.equal(await input.inputValue(), '');
          await dialog
            .getByRole('group', { name: '最近搜索' })
            .getByRole('option', { name: /^Rust/ })
            .waitFor();
          await input.press('Escape');
          await dialog.waitFor({ state: 'hidden' });

          if (native) {
            const searchUrl = new URL('/search?q=const', base).href;
            const articleUrl = new URL('/post/shell-older', base).href;
            const searchResponse = await page.goto(searchUrl);
            await ready(page);
            assert.match(await searchResponse!.text(), /<mark>const<\/mark>/);
            const card = page.locator('.search-result[href="/post/shell-older"]');
            const excerpt = card.locator('.search-result-summary');
            assert.match(await excerpt.innerText(), /const scene = new THREE\.Scene\(\);/);
            const mark = excerpt.locator('mark').first();
            assert.equal(await mark.textContent(), 'const');
            assert.equal(
              await mark.evaluate((node) => getComputedStyle(node).backgroundColor),
              colorScheme === 'dark' ? 'rgba(217, 119, 87, 0.28)' : 'rgba(217, 119, 87, 0.18)',
            );
            await screenshot(page, name + '-search-excerpt');

            const field = page.getByRole('searchbox', { name: '搜索文章' });
            await field.fill('rust');
            const summary = page.locator(
              '.search-result[href="/post/shell-waker"] .search-result-summary',
            );
            await summary.locator('mark').waitFor();
            assert.equal(await summary.innerText(), '怎么通知 Rust 执行器');
            await field.fill('%_.*');
            await excerpt.locator('mark').filter({ hasText: '%_.*' }).waitFor();
            assert.equal(await page.locator('.search-result').count(), 1);

            await card.click();
            await waitForDocumentNavigation(page, articleUrl);
            await page.goBack();
            await waitForDocumentNavigation(page, searchUrl);
            await excerpt.locator('mark').first().waitFor();
            await page.goForward();
            await waitForDocumentNavigation(page, articleUrl);
            await page.goto(new URL('/about', base).href);
            await ready(page);
          }

          if (mobile) await page.getByRole('button', { name: '打开导航' }).click();
          const opposite = colorScheme === 'light' ? 'dark' : 'light';
          const radio = page.getByRole('radio', {
            name: opposite === 'dark' ? '深色' : '浅色',
            exact: true,
          });
          await radio.click();
          const color = (scheme: string) =>
            `html[data-theme-mode="${scheme}"]${scheme === 'dark' ? '.dark' : ':not(.dark)'}`;
          await page.locator(color(opposite)).waitFor({ state: 'attached' });
          if (mobile) await page.keyboard.press('Escape');
          await page.locator('footer button').click();
          await page.waitForFunction(() => scrollY === 0);
          assert.deepEqual(errors, []);
          console.log(`PASS ${name} 关于页、公共导航、搜索和外观`);
        },
      );
    }
  }
  await withPage(browser, {}, async ({ page }) => {
    await page.addInitScript(() => {
      window.addEventListener('pagereveal', () => {
        requestAnimationFrame(() => {
          const root = document.documentElement;
          root.dataset.observedSection = root.dataset.vtSection ?? '';
        });
      });
    });
    await page.goto(base);
    await waitPageReady(page);
    await page.locator('.site-nav a[href="/about"]').click();
    await page.waitForURL(`${base}/about`);
    await ready(page);
    if (native) {
      await page.locator('html[data-observed-section="forward"]').waitFor({ state: 'attached' });
      await page.locator('html[data-vt-document-section]').waitFor({ state: 'detached' });
    }
    await page.getByRole('link', { name: '组件图鉴', exact: false }).click();
    await page.waitForURL(`${base}/about/components`);
    await ready(page);
    assert.equal(await page.locator('link#ygg-admin-css').count(), 1);
  });
} finally {
  await browser.close();
}
