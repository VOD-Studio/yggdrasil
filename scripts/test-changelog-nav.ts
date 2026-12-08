#!/usr/bin/env bun
// Run against make dev; no content or account changes are made.
import assert from 'node:assert/strict';
import type { Page } from 'playwright';
import { launchBrowser, runCli, withPage } from './lib/pw.ts';

const base = process.env.CHANGELOG_BASE || 'http://localhost:8080';
const output = process.env.CHANGELOG_SCREENSHOTS || '/tmp';
const expectNative = process.env.REGRESSION_CHANGELOG_NATIVE === '1';

async function waitForStableProgress(page: Page) {
  await page.waitForFunction(() => {
    const panel = document.querySelector('.changelog-nav-panel')!;
    const bar = panel.querySelector('.changelog-nav-progress span')!;
    const progress = Number(getComputedStyle(panel).getPropertyValue('--nav-progress'));
    const scale = new DOMMatrixReadOnly(getComputedStyle(bar).transform).a;
    return Math.abs(progress - scale) < 0.000001;
  });
}
declare global {
  interface Window {
    __changelogDocument: number;
  }
}

runCli(async () => {
  const browser = await launchBrowser();
  const scenarios = [
    { name: 'desktop-light', width: 1440, height: 1000, dark: false },
    { name: 'desktop-dark', width: 1440, height: 1000, dark: true },
    { name: 'desktop-short', width: 1280, height: 680, dark: true },
    { name: 'mobile-light', width: 390, height: 844, dark: false },
    { name: 'mobile-dark', width: 390, height: 844, dark: true },
    { name: 'mobile-reduced', width: 390, height: 844, dark: true, reduced: true },
  ];
  try {
    for (const s of scenarios) {
      await withPage(
        browser,
        {
          viewport: { width: s.width, height: s.height },
          reducedMotion: s.reduced ? 'reduce' : 'no-preference',
          colorScheme: s.dark ? 'dark' : 'light',
          defaultTimeout: 15000,
        },
        async ({ page }) => {
          const errors: string[] = [];
          page.on('pageerror', (e) => errors.push(e.message));
          await page.addInitScript(
            ({ dark, origin }) => {
              if (location.origin !== origin) return;
              localStorage.setItem('yggdrasil-theme', dark ? 'dark' : 'light');
              window.__changelogDocument = Math.random();
            },
            { dark: s.dark, origin: new URL(base).origin },
          );

          const wasm = new Set<string>();
          page.on('request', (request) => {
            if (new URL(request.url()).pathname.endsWith('.wasm')) wasm.add(request.url());
          });
          const response = await page.goto(`${base}/changelog`);
          assert.equal(response?.status(), 200);
          await page.waitForSelector('.changelog-nav[data-ready]');
          await page.waitForTimeout(500);
          const native = (await page.locator('html[data-page-ready="true"]').count()) === 1;
          if (expectNative) assert(native, '更新日志应来自原生模板');
          if (native) {
            assert.equal(wasm.size, 0, '更新日志首屏不应请求 WASM');
            const scripts = await page.locator('script').allTextContents();
            assert(scripts.every((body) => !body.includes('__RESOLVED_RESOURCES')));
          }
          const marker = await page.evaluate(() => window.__changelogDocument);
          const nav = page.locator('.changelog-nav');
          const scroller = page.locator('.changelog-nav-scroll');
          const links = page.locator('.changelog-nav-link');
          const count = await links.count();
          assert(count > 15, 'requires the real long version history');
          const bounds = await nav.boundingBox();
          assert(bounds, 'directory must have a layout box');
          const mobile = s.width < 1024;
          assert(
            bounds.y + bounds.height <= s.height - 8,
            'directory must fit the viewport before scrolling',
          );
          assert(
            await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
            'no page horizontal overflow',
          );
          await waitForStableProgress(page);
          await page.screenshot({
            path: `${output}/changelog-${s.name}.png`,
            animations: 'disabled',
          });

          if (!s.reduced) {
            const motion = await page.evaluate(async () => {
              const navEl = document.querySelector('.changelog-nav')!;
              const navLinks = [
                ...navEl.querySelectorAll<HTMLAnchorElement>('.changelog-nav-link'),
              ];
              const indicator = navEl.querySelector('.changelog-nav-indicator')!;
              const start = getComputedStyle(indicator).transform;
              const card = document.getElementById(navLinks[1].hash.slice(1))!;
              window.scrollTo({
                top: card.getBoundingClientRect().top + scrollY - 80,
                behavior: 'instant',
              });
              await new Promise((r) => setTimeout(r, 100));
              const during = getComputedStyle(indicator).transform;
              await new Promise((r) => setTimeout(r, 400));
              return { start, during, end: getComputedStyle(indicator).transform };
            });
            assert.notEqual(motion.start, motion.during, 'indicator starts moving');
            assert.notEqual(motion.during, motion.end, 'indicator animates between positions');
            await page.evaluate(() => window.scrollTo({ top: 0, behavior: 'instant' }));
            await page.waitForTimeout(500);
          }

          const pageTop = await page.evaluate(() => scrollY);
          await scroller.hover();
          await page.mouse.wheel(mobile ? 20000 : 0, mobile ? 0 : 20000);
          await page.waitForTimeout(400);
          const directoryEnd = await scroller.evaluate((el) => ({
            atEnd: el.scrollTop + el.clientHeight >= el.scrollHeight - 2,
            atRight: el.scrollLeft + el.clientWidth >= el.scrollWidth - 2,
            hasStartFade: el.hasAttribute('data-overflow-start'),
            hasEndFade: el.hasAttribute('data-overflow-end'),
          }));
          assert(
            mobile ? directoryEnd.atRight : directoryEnd.atEnd,
            'oldest versions must be reachable inside directory',
          );
          assert(
            directoryEnd.hasStartFade && !directoryEnd.hasEndFade,
            'overflow fades follow the directory edges',
          );
          assert.equal(
            await page.evaluate(() => scrollY),
            pageTop,
            'directory scrolling does not move the page',
          );
          await page.mouse.wheel(mobile ? 1000 : 0, mobile ? 0 : 1000);
          await page.waitForTimeout(150);
          assert.equal(
            await page.evaluate(() => scrollY),
            pageTop,
            'wheel at directory edge does not escape to the page',
          );

          const target = links.nth(count - 3);
          const hash = await target.getAttribute('href');
          assert(hash, 'version link must have a fragment');
          await target.click();
          await page.mouse.move(s.width - 20, 200);
          await page.waitForFunction(
            (h) =>
              document.querySelector('.changelog-nav-link[aria-current]')?.getAttribute('href') ===
              h,
            hash,
          );
          await page.waitForTimeout(s.reduced ? 100 : 1500);
          assert.equal(
            await page.evaluate(() => window.__changelogDocument),
            marker,
            'anchor clicks do not reload the document',
          );
          assert.equal(await page.evaluate(() => location.hash), hash);
          const landing = await page.evaluate((h) => {
            const card = document.getElementById(h.slice(1))!.getBoundingClientRect();
            const directory = document.querySelector('.changelog-nav')!.getBoundingClientRect();
            const header = document
              .querySelector('[data-vt-shell="frontend-header"]')!
              .getBoundingClientRect();
            const scrollerRect = document
              .querySelector('.changelog-nav-scroll')!
              .getBoundingClientRect();
            const link = document
              .querySelector('.changelog-nav-link[aria-current]')!
              .getBoundingClientRect();
            return {
              top: card.top,
              below: innerWidth < 1024 ? directory.bottom : header.bottom,
              visible:
                innerWidth < 1024
                  ? link.left >= scrollerRect.left && link.right <= scrollerRect.right
                  : link.top >= scrollerRect.top && link.bottom <= scrollerRect.bottom,
              transition: getComputedStyle(document.querySelector('.changelog-nav-indicator')!)
                .transitionDuration,
            };
          }, hash);
          assert(
            landing.top >= landing.below + 8,
            `version heading is below sticky controls: ${JSON.stringify(landing)}`,
          );
          assert(landing.visible, 'active version remains visible in the directory');
          assert.equal(landing.transition, s.reduced ? '0s' : '0.32s, 0.32s');
          await waitForStableProgress(page);
          await page.screenshot({
            path: `${output}/changelog-${s.name}-old-version.png`,
            animations: 'disabled',
          });

          // 从空白页直开，避免 Chromium 把当前 URL 的重复导航当成同文档锚点跳转。
          await page.goto('about:blank');
          await page.goto(`${base}/changelog${hash}`);
          await page.waitForSelector('.changelog-nav[data-ready]');
          await page.waitForFunction(
            (h) =>
              document.querySelector('.changelog-nav-link[aria-current]')?.getAttribute('href') ===
              h,
            hash,
          );
          assert.notEqual(
            await page.evaluate(() => window.__changelogDocument),
            marker,
            'direct hash navigation loads a fresh document',
          );
          await page.waitForTimeout(2200);
          await page.evaluate(() =>
            window.scrollTo({ top: document.documentElement.scrollHeight, behavior: 'instant' }),
          );
          await page.waitForFunction(() =>
            [...document.querySelectorAll('.changelog-nav-link')]
              .at(-1)!
              .hasAttribute('aria-current'),
          );
          assert.equal(
            await page.locator('[data-nav-position]').textContent(),
            `${count} / ${count}`,
          );

          const spaMarker = await page.evaluate(() => window.__changelogDocument);
          if (mobile) await page.getByRole('button', { name: '打开导航' }).click();
          await page
            .locator(
              '[data-vt-shell="frontend-header"] a[href="/archives"]:visible, #mobile-nav-menu a[href="/archives"]:visible',
            )
            .first()
            .click();
          await page.waitForURL(`${base}/archives`);
          await page.locator('footer a[href="/changelog"]').click();
          await page.waitForSelector('.changelog-nav[data-ready]');
          const returnedMarker = await page.evaluate(() => window.__changelogDocument);
          if (native) assert.notEqual(returnedMarker, spaMarker);
          else assert.equal(returnedMarker, spaMarker, 'SPA remount keeps the same document');
          assert.equal(await page.locator('.changelog-nav-link[aria-current]').count(), 1);
          assert.deepEqual(errors, []);
          console.log(
            `PASS ${s.name}: bounded directory, independent scrolling, anchor landing, active follow, direct hash, SPA remount`,
          );
        },
      );
    }
  } finally {
    await browser.close();
  }
});
