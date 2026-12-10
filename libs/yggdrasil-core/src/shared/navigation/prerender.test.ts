import { afterEach, describe, expect, it, vi } from 'vitest';
import { onPageActivate } from './prerender';

describe('onPageActivate', () => {
  afterEach(() => {
    delete (document as unknown as Record<string, unknown>).prerendering;
  });

  it('普通文档立即同步执行回调', () => {
    const fn = vi.fn();
    onPageActivate(fn);
    expect(fn).toHaveBeenCalledTimes(1);
  });

  it('预渲染文档推迟到 prerenderingchange 时执行一次', () => {
    Object.defineProperty(document, 'prerendering', {
      configurable: true,
      value: true,
    });
    const fn = vi.fn();
    onPageActivate(fn);
    expect(fn).not.toHaveBeenCalled();

    document.dispatchEvent(new Event('prerenderingchange'));
    document.dispatchEvent(new Event('prerenderingchange'));
    expect(fn).toHaveBeenCalledTimes(1);
  });
});
