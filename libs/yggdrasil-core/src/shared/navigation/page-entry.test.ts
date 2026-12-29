import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import earlyNavigation from './early-navigation.js?raw';

// 使用独立文档执行实际内联脚本，每个用例都有新的事件监听环境。
const testWindow = () =>
  Object.assign(new EventTarget(), {
    matchMedia: vi.fn(() => ({ matches: false })),
  });
let win: ReturnType<typeof testWindow>;
let doc: Document;
const install = () => new Function('window', 'document', earlyNavigation)(win, doc);

function reveal(transition: ViewTransition | null = null): void {
  const event = new Event('pagereveal');
  Object.defineProperty(event, 'viewTransition', { value: transition });
  win.dispatchEvent(event);
}

function nativeTransition(): ViewTransition {
  return {
    ready: Promise.resolve(),
    updateCallbackDone: Promise.resolve(),
    finished: Promise.resolve(),
    skipTransition: vi.fn(),
    types: new Set<string>(),
  } as ViewTransition;
}

beforeEach(() => {
  win = testWindow();
  doc = document.implementation.createHTMLDocument('');
  doc.documentElement.removeAttribute('data-vt-enter-handled');
  doc.body.innerHTML = '<main data-vt-route="/about"></main>';
  install();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe('page entry snapshot handling', () => {
  it('suppresses a cross-document reveal synchronously before its new snapshot', () => {
    reveal(nativeTransition());
    expect(doc.querySelector('main')?.hasAttribute('data-vt-enter-handled')).toBe(true);
  });

  it('keeps ordinary first loads and unsupported pagereveal events unchanged', () => {
    reveal();
    win.dispatchEvent(new Event('pagereveal'));
    expect(doc.querySelector('[data-vt-enter-handled]')).toBeNull();
  });

  it('retains the reduced-motion fallback without marking its entry', () => {
    vi.mocked(win.matchMedia).mockReturnValue({ matches: true } as MediaQueryList);
    reveal(nativeTransition());
    expect(doc.querySelector('[data-vt-enter-handled]')).toBeNull();
  });

  it('native completion does not reenable this mount and replay its entrance', async () => {
    const transition = nativeTransition();
    reveal(transition);
    await transition.finished;
    expect(doc.querySelector('main')?.hasAttribute('data-vt-enter-handled')).toBe(true);
  });

  it('跨文档过渡中止时完成导航且不产生未处理的拒绝', () => {
    for (const type of ['pageswap', 'pagereveal']) {
      const reject = () => Promise.reject(new DOMException('跳过过渡', 'InvalidStateError'));
      const viewTransition = {
        ready: reject(),
        finished: reject(),
        updateCallbackDone: reject(),
      };
      const handled = Object.values(viewTransition).map((promise) => vi.spyOn(promise, 'catch'));
      const event = new Event(type);
      Object.defineProperty(event, 'viewTransition', { value: viewTransition });
      win.dispatchEvent(event);
      expect(handled.every((catchSpy) => catchSpy.mock.calls.length === 1)).toBe(true);
    }
  });

  it('marks the document before a streaming route wrapper exists', () => {
    doc.body.innerHTML = '';
    reveal(nativeTransition());
    expect(doc.documentElement.hasAttribute('data-vt-enter-handled')).toBe(true);
  });

  it('is idempotent across repeated registration', () => {
    const wrapper = doc.querySelector<HTMLElement>('main')!;
    const mark = vi.spyOn(wrapper, 'setAttribute');
    install();
    reveal(nativeTransition());
    expect(mark).toHaveBeenCalledOnce();
  });

  it('仅在存在滚动位移时给正文挂裁剪标记，转场结束后清理', async () => {
    doc.body.innerHTML =
      '<div data-vt-route="/archives"><header data-vt-shell="frontend-header"></header><main></main></div>';
    const main = doc.querySelector<HTMLElement>('main')!;
    let scrollY = 0;
    Object.defineProperty(win, 'scrollY', { configurable: true, get: () => scrollY });
    Object.defineProperty(win, 'navigation', {
      configurable: true,
      value: {
        activation: {
          from: { url: 'https://example.test/notes' },
          entry: { url: 'https://example.test/archives' },
        },
      },
    });
    let resolveFinished!: () => void;
    const finished = new Promise<void>((resolve) => {
      resolveFinished = resolve;
    });
    reveal({ ...nativeTransition(), finished });
    expect(doc.documentElement.dataset.vtSection).toBe('forward');
    expect(doc.documentElement.dataset.vtDocumentSection).toBe('incoming');
    expect(main.hasAttribute('data-vt-clipped')).toBe(false);
    expect(main.style.getPropertyValue('--vt-section-scroll')).toBe('');

    scrollY = 240;
    win.dispatchEvent(new Event('scroll'));
    expect(main.hasAttribute('data-vt-clipped')).toBe(true);
    expect(main.style.getPropertyValue('--vt-section-scroll')).toBe('240px');

    resolveFinished();
    await finished;
    expect(main.hasAttribute('data-vt-clipped')).toBe(false);
    expect(main.style.getPropertyValue('--vt-section-scroll')).toBe('');
    expect(doc.documentElement.hasAttribute('data-vt-section')).toBe(false);
  });

  it('转场期间按下同源导航链接会先结束当前入站转场，避免与下一次 pageswap 冲突', () => {
    doc.body.innerHTML =
      '<div data-vt-route="/notes"><a id="nav" href="/archives">归档</a><a id="ext" href="/feed.xml" target="_blank">RSS</a><a id="hash" href="#top">顶部</a></div>';
    let resolveFinished!: () => void;
    const finished = new Promise<void>((resolve) => {
      resolveFinished = resolve;
    });
    const transition = { ...nativeTransition(), finished };
    reveal(transition);

    const dispatchDown = (el: Element, init: MouseEventInit = { button: 0 }) => {
      const event = new MouseEvent('pointerdown', { bubbles: true, ...init });
      el.dispatchEvent(event);
    };
    dispatchDown(doc.getElementById('ext')!);
    dispatchDown(doc.getElementById('hash')!);
    dispatchDown(doc.getElementById('nav')!, { button: 2 });
    dispatchDown(doc.getElementById('nav')!, { button: 0, metaKey: true });
    expect(transition.skipTransition).not.toHaveBeenCalled();

    dispatchDown(doc.getElementById('nav')!);
    expect(transition.skipTransition).toHaveBeenCalledOnce();
    resolveFinished();
  });
});
