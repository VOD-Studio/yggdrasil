#!/usr/bin/env bun
/** Homepage anchor regression against a running development site; no content is written. */
import assert from 'node:assert/strict';
import type * as Playwright from 'playwright';
import { launchBrowser, runCli, withPage } from './lib/pw.ts';

const base = (process.env.VT_BASE || 'http://127.0.0.1:8080').replace(/\/$/, '');
const output = process.env.HOME_READING_SCREENSHOTS || '/tmp';

type ReadingWindow = Window & {
  __routeTransitions: {
    entryId(): string | undefined;
    navigationId(): number;
    currentRoute(): string;
  };
};
declare global {
  interface Window {
    __homeReadingDocument: number;
    __homeReadingScrollCalls: (ScrollToOptions | number | undefined)[];
    __homeReadingSamples: number[];
  }
}

async function ready(page: Playwright.Page) {
  await page.waitForFunction(
    () =>
      (window as ReadingWindow).__routeTransitions?.entryId() &&
      document.querySelector('[data-vt-list="true"]') &&
      document.querySelector('a[data-vt-post-link]') &&
      !document.documentElement.classList.contains('is-route-transitioning'),
  );
  await page.waitForTimeout(2200);
}

async function startReading(page: Playwright.Page, reduced = false, keyboard = false) {
  await page.evaluate(() => window.scrollTo({ top: 0, behavior: 'instant' }));
  const link = page.locator('.home-status-link');
  if (keyboard) await link.focus();
  const before = await page.evaluate(() => ({
    entry: (window as ReadingWindow).__routeTransitions.entryId(),
    navigation: (window as ReadingWindow).__routeTransitions.navigationId(),
    history: history.length,
    document: window.__homeReadingDocument,
  }));
  await page.evaluate(() => {
    window.__homeReadingScrollCalls = [];
    window.__homeReadingSamples = [];
    const started = performance.now();
    const sample = () => {
      window.__homeReadingSamples.push(scrollY);
      if (performance.now() - started < 1000) requestAnimationFrame(sample);
    };
    requestAnimationFrame(sample);
  });
  if (keyboard) await link.press('Enter');
  else await link.click();
  await page.waitForTimeout(1100);
  const after = await page.evaluate(() => ({
    entry: (window as ReadingWindow).__routeTransitions.entryId(),
    navigation: (window as ReadingWindow).__routeTransitions.navigationId(),
    history: history.length,
    document: window.__homeReadingDocument,
    hash: location.hash,
    route: (window as ReadingWindow).__routeTransitions.currentRoute(),
    scroll: scrollY,
    gap:
      document.getElementById('home-posts')!.getBoundingClientRect().top -
      document.querySelector('[data-vt-shell="frontend-header"]')!.getBoundingClientRect().bottom,
    calls: window.__homeReadingScrollCalls,
    samples: window.__homeReadingSamples,
  }));
  assert.equal(after.document, before.document, 'reading stays in the current document');
  assert.equal(after.entry, before.entry, 'reading retains the current history entry');
  assert.equal(after.navigation, before.navigation, 'same-page anchors bypass route navigation');
  assert.equal(after.history, before.history, 'repeated anchors do not add history entries');
  assert.equal(after.hash, '#home-posts');
  assert.equal(after.route, '/#home-posts', 'the route coordinator follows the replaced hash');
  assert(after.scroll > 100, 'the page scrolls to the article list');
  assert(
    Math.abs(after.gap - 16) <= 2,
    `the list clears the sticky header: ${JSON.stringify(after)}`,
  );
  assert.equal(after.calls.length, 1, 'no restoration interrupts the requested scroll');
  const scrollCall = after.calls[0];
  assert(scrollCall && typeof scrollCall === 'object', 'anchor scroll must use scroll options');
  assert.equal(scrollCall.behavior, reduced ? 'instant' : 'smooth');
  const intermediate = new Set(after.samples.filter((y) => y > 2 && y < after.scroll - 2));
  if (!reduced) assert(intermediate.size > 3, 'scrolling visibly interpolates across frames');
  return { scroll: after.scroll, animatedFrames: intermediate.size };
}

runCli(async () => {
  const browser = await launchBrowser();
  const scenarios = [
    { name: 'desktop-light', width: 1440, height: 1000, dark: false },
    { name: 'desktop-dark', width: 1440, height: 1000, dark: true },
    { name: 'mobile-light', width: 390, height: 844, dark: false },
    { name: 'mobile-dark', width: 390, height: 844, dark: true },
    { name: 'desktop-reduced', width: 1440, height: 1000, dark: true, reduced: true },
    { name: 'mobile-reduced', width: 390, height: 844, dark: true, reduced: true },
  ];
  try {
    for (const s of scenarios) {
      await withPage(
        browser,
        {
          viewport: { width: s.width, height: s.height },
          reducedMotion: s.reduced ? 'reduce' : 'no-preference',
          defaultTimeout: 90000,
        },
        async ({ page }) => {
          const errors: string[] = [];
          page.on('pageerror', (e) => errors.push(e.message));
          await page.addInitScript((dark) => {
            localStorage.setItem('yggdrasil-theme', dark ? 'dark' : 'light');
            window.__homeReadingDocument = Math.random();
            window.__homeReadingScrollCalls = [];
            const scroll = window.scrollTo.bind(window);
            window.scrollTo = (...args: [options?: ScrollToOptions] | [x: number, y: number]) => {
              window.__homeReadingScrollCalls.push(args[0]);
              if (typeof args[0] === 'number') scroll(args[0], args[1]!);
              else scroll(args[0]);
            };
          }, s.dark);

          await page.goto(`${base}/`);
          await ready(page);
          await page.screenshot({ path: `${output}/home-reading-${s.name}-before.png` });
          const first = await startReading(page, s.reduced);
          await page.screenshot({ path: `${output}/home-reading-${s.name}-after.png` });
          const repeat = await startReading(page, s.reduced, true);

          await page.evaluate(() => window.scrollTo({ top: 0, behavior: 'instant' }));
          await page.locator('.home-corner-link[href="/about"]').click();
          await page.waitForFunction(
            () =>
              document.querySelector('[data-vt-route="/about"]') &&
              !document.documentElement.classList.contains('is-route-transitioning'),
          );
          await page.locator('header a[href="/"]').first().click();
          await ready(page);
          const spa = await startReading(page, s.reduced);

          await page.goto(`${base}/#home-posts`);
          await ready(page);
          const direct = await page.evaluate(() => ({
            scroll: scrollY,
            top: document.getElementById('home-posts')!.getBoundingClientRect().top,
            header: document
              .querySelector('[data-vt-shell="frontend-header"]')!
              .getBoundingClientRect().bottom,
            overflow: document.documentElement.scrollWidth > innerWidth,
          }));
          assert(
            direct.scroll > 100 && direct.top >= direct.header - 2,
            'direct fragment loading leaves the list visible below the header',
          );
          assert(!direct.overflow, 'no horizontal overflow');
          assert.deepEqual(errors, [], 'no browser runtime errors');
          console.log(JSON.stringify({ scenario: s.name, first, repeat, spa, direct }));
        },
      );
    }
  } finally {
    await browser.close();
  }
});
