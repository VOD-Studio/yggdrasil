#!/usr/bin/env bun
// Read-only browser regression. VT_BASE=http://localhost:8080 bun scripts/test-writing-guide.ts
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import path from 'node:path';
import {
  launchBrowser,
  runCli,
  waitPageReady,
  waitSettled,
  watchPage,
  withPage,
} from './lib/pw.ts';

const base = (process.env.VT_BASE || 'http://localhost:8080').replace(/\/$/, '');
const output = process.env.WRITING_QA_DIR || '/tmp/yggdrasil-writing-qa';

runCli(async () => {
  await fs.mkdir(output, { recursive: true });
  const source = await fs.readFile(
    path.join(__dirname, '../public/skills/yggdrasil-writing/SKILL.md'),
    'utf8',
  );
  const browser = await launchBrowser();
  const variants = [
    {
      name: 'desktop-light',
      width: 1440,
      colorScheme: 'light' as const,
      reducedMotion: 'no-preference' as const,
    },
    {
      name: 'desktop-dark',
      width: 1440,
      colorScheme: 'dark' as const,
      reducedMotion: 'no-preference' as const,
    },
    {
      name: 'mobile-light',
      width: 390,
      colorScheme: 'light' as const,
      reducedMotion: 'reduce' as const,
    },
    {
      name: 'mobile-dark',
      width: 390,
      colorScheme: 'dark' as const,
      reducedMotion: 'reduce' as const,
    },
  ];
  try {
    for (const v of variants) {
      await withPage(
        browser,
        {
          viewport: { width: v.width, height: 1000 },
          colorScheme: v.colorScheme,
          reducedMotion: v.reducedMotion,
          permissions: ['clipboard-read', 'clipboard-write'],
        },
        async ({ context, page }) => {
          const requests = watchPage(page, { base });
          let documents = 0;
          page.on('request', (r) => {
            if (
              r.isNavigationRequest() &&
              r.frame() === page.mainFrame() &&
              new URL(r.url()).pathname.startsWith('/about')
            ) {
              documents++;
            }
          });
          await page.goto(`${base}/about/writing`);
          await page.locator('.writing-content h2').first().waitFor();
          await waitPageReady(page, 90_000);
          const nativeGuide = await page.locator('html[data-page-ready="true"]').count();
          if (nativeGuide) {
            assert.deepEqual(requests.wasm, [], '写作指南首屏无需 WASM');
            assert.equal(
              requests.requests.filter((url) => url.includes('get_writing_guide')).length,
              0,
              '写作指南首屏无需重复读取正文',
            );
          }
          await page.getByRole('tab', { name: 'OMP', exact: true }).click();
          await page.waitForFunction(() =>
            document.querySelector('.writing-config-meta > code')?.textContent?.includes('.omp'),
          );
          await page.keyboard.press('End');
          assert.equal(await page.locator('[role="tab"]:focus').textContent(), 'OpenCode');
          await page.keyboard.press('ArrowRight');
          assert.equal(await page.locator('[role="tab"]:focus').textContent(), 'Codex');

          assert.equal(await page.locator('main h1').count(), 1);
          assert.equal(await page.locator('.writing-content table').count(), 1);
          assert.equal(await page.locator('.writing-content [data-runnable]').count(), 0);
          assert.equal(
            await page
              .locator('.writing-content')
              .getByText('description:', { exact: false })
              .count(),
            0,
          );
          assert(!/claude/i.test(await page.locator('.writing-page').innerText()));

          const rawResponse = await context.request.get(
            `${base}/skills/yggdrasil-writing/SKILL.md`,
          );
          assert.equal(rawResponse.status(), 200);
          assert.equal(await rawResponse.text(), source);

          const installPrompt = await page.locator('.writing-install-prompt').innerText();
          assert.match(installPrompt, /https?:\/\/\S+\/skills\/yggdrasil-writing\/SKILL\.md/);
          assert(installPrompt.includes('用户全局 skill'));
          assert(installPrompt.includes('~/.agents/skills/yggdrasil-writing/SKILL.md'));
          assert(!installPrompt.includes('\n'));
          await page.getByRole('button', { name: /复制安装指令/ }).click();
          await page.waitForFunction(
            () =>
              document.querySelector('.writing-install [role="status"]')?.textContent === '已复制',
          );
          assert.equal(await page.evaluate(() => navigator.clipboard.readText()), installPrompt);
          await page.locator('.writing-install').evaluate((el) =>
            scrollTo({
              top: scrollY + el.getBoundingClientRect().top - 100,
              behavior: 'instant',
            }),
          );
          await page
            .locator('.writing-install')
            .screenshot({ path: path.join(output, `${v.name}-install.png`) });

          const copySkill = page.getByRole('button', { name: /复制全文/ }).first();
          await copySkill.click();
          await page.waitForFunction(
            () =>
              document.querySelector('.writing-actions [role="status"]')?.textContent === '已复制',
          );
          assert.equal(await page.evaluate(() => navigator.clipboard.readText()), source);

          for (const client of ['Codex', 'OMP', 'OpenCode']) {
            await page.getByRole('tab', { name: client, exact: true }).click();
            const code = page.locator('.writing-config-code');
            await page.waitForFunction(
              (name) =>
                document.querySelector('.writing-config-code')?.getAttribute('aria-label') ===
                `${name} MCP 配置`,
              client,
            );
            const config = await code.innerText();
            assert(config.includes('YOUR_YGGDRASIL_TOKEN'));
            if (client === 'OMP')
              assert.equal(JSON.parse(config).mcpServers.yggdrasil.type, 'http');
            if (client === 'OpenCode')
              assert.equal(JSON.parse(config).mcp.yggdrasil.type, 'remote');
            if (client === 'Codex') assert(config.includes('[mcp_servers.yggdrasil]'));
            await page.getByRole('button', { name: /复制配置/ }).click();
            await page.waitForFunction(
              () =>
                document.querySelector('.writing-config-meta [role="status"]')?.textContent ===
                '已复制',
            );
            assert.equal(await page.evaluate(() => navigator.clipboard.readText()), config);
          }

          const downloadEvent = page.waitForEvent('download');
          await page.getByRole('link', { name: '下载 SKILL.md' }).click();
          const download = await downloadEvent;
          assert.equal(download.suggestedFilename(), 'SKILL.md');
          const downloadPath = await download.path();
          assert(downloadPath, 'download must have a local file');
          assert.equal(await fs.readFile(downloadPath, 'utf8'), source);

          await page.getByRole('button', { name: '展开全文' }).click();
          assert.equal(
            await page.locator('.writing-content').getAttribute('data-expanded'),
            'true',
          );
          const headingLink =
            v.width < 768
              ? page.getByRole('link', { name: '先读全文' })
              : page
                  .getByRole('navigation', { name: '技能目录' })
                  .getByRole('link', { name: '可运行代码块', exact: true });
          const hash = await headingLink.getAttribute('href');
          assert(hash, 'heading link must have a fragment');
          await headingLink.click();
          await page.waitForFunction((expected) => location.hash === expected, hash);
          assert(await page.locator(hash).isVisible());

          await page.locator('.writing-back').click();
          await page.locator('.about-entry[href="/about/writing"]').waitFor();
          await waitSettled(page);
          const nativeAbout = await page.locator('html[data-page-ready="true"]').count();
          await page.locator('.about-entry[href="/about/writing"]').focus();
          await page.keyboard.press('Enter');
          await page.locator('.writing-content').waitFor();
          await waitSettled(page);
          await page.goBack();
          await page.locator('.about-entry[href="/about/writing"]').waitFor();
          await waitSettled(page);
          await page
            .locator('.about-entry[href="/about/writing"]')
            .screenshot({ path: path.join(output, `${v.name}-entry.png`), animations: 'disabled' });
          await page.goForward();
          await page.locator('.writing-content').waitFor();
          await waitSettled(page);
          assert.equal(
            await page.evaluate(() => document.documentElement.classList.contains('dark')),
            v.colorScheme === 'dark',
          );
          if (nativeAbout) {
            assert(documents >= 3, '关于与写作指南之间应切换文档');
          } else {
            assert.equal(documents, 1, '关于与写作指南从旧站点进入时应保留 SPA');
          }
          assert(
            await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
            'page must not overflow horizontally',
          );

          await page.evaluate(() => scrollTo({ top: 0, behavior: 'instant' }));
          await page.screenshot({ path: path.join(output, `${v.name}.png`), fullPage: false });
          await page
            .locator('.writing-connect')
            .screenshot({ path: path.join(output, `${v.name}-config.png`) });

          for (const unavailable of [true, false]) {
            await page.evaluate(
              (missing) =>
                Object.defineProperty(navigator, 'clipboard', {
                  configurable: true,
                  value: missing
                    ? undefined
                    : { writeText: () => Promise.reject(new Error('Denied')) },
                }),
              unavailable,
            );
            await copySkill.click();
            await page.waitForFunction(() =>
              document
                .querySelector('.writing-actions [role="status"]')
                ?.textContent?.includes('复制失败'),
            );
          }
          assert.deepEqual(requests.errors, []);
          console.log(
            `PASS ${v.name}: render, copy, configs, download, anchors, SPA, clipboard failures`,
          );
        },
      );
    }
  } finally {
    await browser.close();
  }
});
