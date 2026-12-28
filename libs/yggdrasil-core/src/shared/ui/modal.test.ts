import { afterEach, describe, expect, it, vi } from 'vitest';
import { mountModal } from './modal';

function makeOverlay(id: string) {
  const overlay = document.createElement('div');
  overlay.id = id;
  const panel = document.createElement('div');
  panel.tabIndex = -1;
  const button = document.createElement('button');
  button.textContent = id;
  panel.append(button);
  overlay.append(panel);
  return overlay;
}

describe('mountModal', () => {
  afterEach(() => {
    vi.useRealTimers();
    document.body.innerHTML = '';
  });

  it('叠层模态下按 Escape 只关闭栈顶模态，不影响底层模态', () => {
    const life = new AbortController();
    const closeA = vi.fn();
    const closeB = vi.fn();
    const a = makeOverlay('modal-a');
    const b = makeOverlay('modal-b');
    mountModal(a, document.body, life.signal, closeA);
    mountModal(b, document.body, life.signal, closeB);

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(closeB).toHaveBeenCalledTimes(1);
    expect(closeA).not.toHaveBeenCalled();

    // 栈顶关闭后再按 Escape 才关闭底层模态。
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(closeA).toHaveBeenCalledTimes(1);
    life.abort();
  });

  it('lifetime abort 会取消尚未触发的退场定时器', () => {
    vi.useFakeTimers();
    const life = new AbortController();
    const overlay = makeOverlay('modal-abort');
    const close = mountModal(overlay, document.body, life.signal, vi.fn());
    close();
    expect(overlay.isConnected).toBe(true);
    life.abort();
    expect(overlay.isConnected).toBe(false);
    // 推进定时器后不应出现异常或重复副作用。
    expect(() => vi.advanceTimersByTime(300)).not.toThrow();
  });
});
