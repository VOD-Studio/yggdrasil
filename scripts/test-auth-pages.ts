#!/usr/bin/env bun
import assert from 'node:assert/strict';
import { join } from 'node:path';
import type { BrowserContextOptions, Page } from 'playwright';
import { launchBrowser, navigateTo, withPage } from './lib/pw.ts';

const base = process.env.ADMIN_BASE;
const artifacts = process.env.REGRESSION_ARTIFACT_DIR;
assert(base && artifacts, '请通过 scripts/regression.ts auth 启动隔离站点');

async function authReady(page: Page, heading: string) {
  await page.getByRole('heading', { name: heading, exact: true }).waitFor();
  await page.locator('html[data-page-ready], html[data-hydrated]').waitFor({ state: 'attached' });
}

const browser = await launchBrowser();
try {
  const variants: (BrowserContextOptions & { name: string })[] = [
    { name: 'desktop-light', viewport: { width: 1440, height: 1000 }, colorScheme: 'light' },
    {
      name: 'mobile-dark',
      viewport: { width: 390, height: 844 },
      colorScheme: 'dark',
      reducedMotion: 'reduce',
    },
  ];
  for (const { name, ...options } of variants) {
    await withPage(browser, options, async ({ page }) => {
      for (const [path, heading] of [
        ['/login', '登录'],
        ['/register', '注册'],
      ]) {
        const wasm = new Set<string>();
        const track = (request: { url(): string }) => {
          if (new URL(request.url()).pathname.endsWith('.wasm')) wasm.add(request.url());
        };
        page.on('request', track);
        const response = await page.goto(base + path);
        assert.equal(response?.status(), 200);
        await authReady(page, heading);
        if (process.env.REGRESSION_AUTH_NATIVE === '1') {
          assert.equal(wasm.size, 0, `${path} 不应请求 WASM`);
          assert.equal(await page.locator('html[data-page-ready]').count(), 1);
        }
        page.off('request', track);
        await page.screenshot({
          path: join(artifacts, `${name}${path.replaceAll('/', '-')}.png`),
          animations: 'disabled',
        });
        const original = options.colorScheme === 'dark' ? 'dark' : 'light';
        const switched = original === 'dark' ? 'light' : 'dark';
        const color = (scheme: string) => `html${scheme === 'dark' ? '.dark' : ':not(.dark)'}`;
        await page.emulateMedia({ colorScheme: switched });
        await page.locator(color(switched)).waitFor({ state: 'attached' });
        await page.emulateMedia({ colorScheme: original });
        await page.locator(color(original)).waitFor({ state: 'attached' });
      }
    });
  }

  await withPage(browser, {}, async ({ page }) => {
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(`${page.url()} ${error.name}: ${error.message}`));
    await page.goto(`${base}/notes`);
    await page.locator('html[data-hydrated], html[data-page-ready]').waitFor({ state: 'attached' });
    await navigateTo(page, '/login');
    await authReady(page, '登录');
    await page.getByRole('button', { name: '登录', exact: true }).click();
    await page.getByRole('alert').getByText('请填写用户名和密码。').waitFor();
    assert(await page.locator('.auth-mascot').evaluate((el) => el.classList.contains('is-upset')));
    const password = page.getByLabel('密码', { exact: true });
    await page.getByRole('button', { name: '显示密码' }).click();
    assert.equal(await password.getAttribute('type'), 'text');
    await page.getByRole('button', { name: '隐藏密码' }).click();
    assert.equal(await password.getAttribute('type'), 'password');
    await page.getByRole('link', { name: '去注册' }).click();
    await authReady(page, '注册');
    const username = page.locator('#register-username');
    const email = page.locator('#register-email');
    const registerPassword = page.locator('#register-password');
    const confirm = page.locator('#register-confirm');
    await username.fill('ab');
    await email.focus();
    await page.getByText('用户名长度需在 3–50 个字符之间').waitFor();
    assert.equal(await username.getAttribute('aria-describedby'), 'register-username-error');
    await username.fill('auth_regression');
    await email.fill('auth@example.invalid');
    await registerPassword.fill('regression-2026');
    await confirm.fill('regression-2025');
    const submit = page.getByRole('button', { name: '创建账号' });
    await submit.click();
    await page.getByText('两次输入的密码不一致').waitFor();
    assert.equal(await confirm.getAttribute('aria-invalid'), 'true');
    await confirm.fill('regression-2026');
    await submit.click();
    await page.getByRole('status').getByText('注册成功，').waitFor();
    await page.getByRole('link', { name: '现在去登录' }).click();
    await authReady(page, '登录');
    await page.getByLabel('用户名或邮箱', { exact: true }).fill('auth_regression');
    await password.fill('incorrect');
    const login = page.getByRole('button', { name: '登录', exact: true });
    const requestStarted = Promise.withResolvers<void>();
    const unblockRequest = Promise.withResolvers<void>();
    await page.route(
      '**/api/login',
      async (route) => {
        requestStarted.resolve();
        await unblockRequest.promise;
        await route.continue();
      },
      { times: 1 },
    );
    await login.click();
    try {
      await requestStarted.promise;
      assert(await login.isDisabled());
      assert(await password.isDisabled());
      assert.equal(await login.getAttribute('aria-busy'), 'true');
    } finally {
      unblockRequest.resolve();
    }
    await page.getByRole('alert').getByText('Invalid credentials').waitFor();
    await password.fill('regression-2026');
    await login.click();
    await page.waitForURL(`${base}/admin`);
    const session = (await page.context().cookies(base)).find(
      (cookie) => cookie.name === 'session',
    );
    assert(session?.httpOnly && session.sameSite === 'Lax' && session.path === '/');
    const current = await page.request.post(`${base}/api/get_current_user`, {
      headers: { Origin: base },
      data: {},
    });
    assert.equal(current.status(), 200);
    assert.equal((await current.json()).user.username, 'auth_regression');
    const crossOriginLogout = await page.request.post(`${base}/api/logout`, {
      headers: { Origin: 'https://other.example.invalid' },
      data: {},
    });
    assert.equal(crossOriginLogout.status(), 403);
    await page.getByRole('button', { name: '退出登录', exact: true }).click();
    await page.waitForURL(`${base}/login`);
    assert(!(await page.context().cookies(base)).some((cookie) => cookie.name === 'session'));
    const protectedPage = await page.request.get(`${base}/admin`, { maxRedirects: 0 });
    assert.equal(protectedPage.status(), 302);
    await page.goBack();
    await page.waitForURL(`${base}/login`);
    await authReady(page, '登录');
    const retryRegistration = await page.request.post(`${base}/api/register`, {
      headers: { Origin: base },
      data: { username: 'other', email: 'other@example.invalid', password: 'regression-2026' },
    });
    assert.equal(retryRegistration.status(), 200);
    assert.deepEqual(await retryRegistration.json(), {
      success: false,
      message: 'Registration is closed',
      token: null,
    });
    assert.deepEqual(errors, []);
  });
  console.log(`认证页面交互与截图通过：${artifacts}`);
} finally {
  await browser.close();
}
