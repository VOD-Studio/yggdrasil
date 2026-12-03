#!/usr/bin/env bun
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import type { BrowserContextOptions } from 'playwright';
import { launchBrowser, runCli, waitHydrated, waitSettled, watchPage, withPage } from './lib/pw.ts';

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
  '/admin/notebooks',
  '/admin/system',
  '/admin/runner',
];

async function main() {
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
            await waitHydrated(page, { timeout: 60000 });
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
          }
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
