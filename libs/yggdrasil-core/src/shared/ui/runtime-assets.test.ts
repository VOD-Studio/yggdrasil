import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

let loadScript: typeof import('./runtime-assets').loadScript;
let importModuleWithRetry: typeof import('./runtime-assets').importModuleWithRetry;

describe('runtime-assets', () => {
  beforeEach(async () => {
    vi.resetModules();
    ({ loadScript, importModuleWithRetry } = await import('./runtime-assets'));
    document.head.innerHTML = '';
    document.body.innerHTML = '';
  });

  afterEach(() => {
    vi.restoreAllMocks();
    document.head.innerHTML = '';
    document.body.innerHTML = '';
  });

  it('已标记 yggLoaded 的脚本立即 resolve，不死等 load 事件', async () => {
    const existing = document.createElement('script');
    existing.type = 'application/json';
    existing.src = new URL('/yggdrasil-core/yggdrasil-enhance.js', location.href).href;
    existing.dataset.yggLoaded = '1';
    document.head.append(existing);

    await expect(loadScript('/yggdrasil-core/yggdrasil-enhance.js')).resolves.toBeUndefined();
    expect(document.querySelectorAll('script')).toHaveLength(1);
  });

  it('文档已加载完成且无 isReady 时，复用既有静态脚本不会挂起', async () => {
    Object.defineProperty(document, 'readyState', { value: 'complete', configurable: true });
    const existing = document.createElement('script');
    existing.type = 'application/json';
    existing.src = new URL('/lightbox/lightbox.js', location.href).href;
    document.head.append(existing);

    await expect(loadScript('/lightbox/lightbox.js')).resolves.toBeUndefined();
    expect(existing.dataset.yggLoaded).toBe('1');
  });

  it('importModuleWithRetry 失败后递增 retry 参数绕过浏览器模块负缓存', async () => {
    const urls: string[] = [];
    const importer = vi.fn(async (url: string) => {
      urls.push(url);
      if (urls.length < 3) throw new Error('network failed');
      return { ok: true };
    });

    await expect(importModuleWithRetry('/mod/a.js?v=1', importer)).rejects.toThrow();
    await expect(importModuleWithRetry('/mod/a.js?v=1', importer)).rejects.toThrow();
    await expect(importModuleWithRetry('/mod/a.js?v=1', importer)).resolves.toEqual({ ok: true });

    expect(urls[0]).toMatch(/\/mod\/a\.js\?v=1$/);
    expect(urls[1]).toMatch(/\/mod\/a\.js\?v=1&retry=1$/);
    expect(urls[2]).toMatch(/\/mod\/a\.js\?v=1&retry=2$/);
  });
});
