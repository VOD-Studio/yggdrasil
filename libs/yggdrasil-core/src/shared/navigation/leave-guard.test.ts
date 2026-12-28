import { afterEach, describe, expect, it, vi } from 'vitest';
import { bindLeaveGuard } from './leave-guard';

describe('bindLeaveGuard', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('点击目标不是 Element（例如 Text 或 document）时不抛错', () => {
    const life = new AbortController();
    const canLeave = vi.fn(() => false);
    bindLeaveGuard(life.signal, canLeave);

    expect(() => document.dispatchEvent(new MouseEvent('click', { bubbles: true }))).not.toThrow();
    expect(canLeave).not.toHaveBeenCalled();
    life.abort();
  });

  it('畸形 href 的链接不会在构造 URL 时抛错', () => {
    const life = new AbortController();
    const canLeave = vi.fn(() => false);
    bindLeaveGuard(life.signal, canLeave);

    const anchor = document.createElement('a');
    anchor.setAttribute('href', 'http://[::1');
    Object.defineProperty(anchor, 'href', { value: 'http://[::1', configurable: true });
    document.body.append(anchor);

    const event = new MouseEvent('click', { bubbles: true, cancelable: true });
    expect(() => anchor.dispatchEvent(event)).not.toThrow();
    expect(canLeave).not.toHaveBeenCalled();
    life.abort();
  });
});
