/**
 * toc-sidebar 测试：钉住 scroll-spy 的配对、激活切换、回退、幂等重入与悬浮条开合。
 * happy-dom 无 IntersectionObserver，vi.stubGlobal 捕获回调手动注入。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { disposeTocSidebar, initTocSidebar, readingProgress } from './toc-sidebar';

const disconnect = vi.fn();
const observe = vi.fn();
let intersectCallback:
  | ((entries: Array<{ target: HTMLElement; isIntersecting: boolean }>) => void)
  | null = null;

function stubIo(): void {
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      constructor(cb: (entries: Array<{ target: HTMLElement; isIntersecting: boolean }>) => void) {
        intersectCallback = cb;
      }
      observe(el: Element) {
        observe(el);
      }
      disconnect() {
        disconnect();
      }
    },
  );
}

function setupDom(): {
  h2a: HTMLElement;
  h2b: HTMLElement;
  linkA: HTMLAnchorElement;
  linkB: HTMLAnchorElement;
} {
  document.body.innerHTML = `
    <div data-toc-root>
    <nav class="toc-sidebar">
      <div class="toc-sidebar-body">
        <ul>
          <li><a href="#a">章节 A</a></li>
          <li><a href="#b">章节 B</a></li>
        </ul>
      </div>
    </nav>
    <button><span data-toc-current></span><span data-toc-percent></span></button>
    </div>
    <article class="post-content">
      <h2 id="a">章节 A</h2>
      <h2 id="b">章节 B</h2>
    </article>`;
  return {
    h2a: document.getElementById('a')!,
    h2b: document.getElementById('b')!,
    linkA: document.querySelector<HTMLAnchorElement>('a[href="#a"]')!,
    linkB: document.querySelector<HTMLAnchorElement>('a[href="#b"]')!,
  };
}

/** 钉住元素的视口顶距（happy-dom 不做布局，rect 全零需手动给）。 */
function mockTop(el: HTMLElement, top: number): void {
  el.getBoundingClientRect = () =>
    ({
      top,
      bottom: top,
      left: 0,
      right: 0,
      width: 0,
      height: 0,
      x: 0,
      y: top,
      toJSON: () => ({}),
    }) as DOMRect;
}

describe('initTocSidebar', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
    observe.mockClear();
    disconnect.mockClear();
    intersectCallback = null;
    stubIo();
  });
  afterEach(() => {
    document.body.innerHTML = '';
    // 无 nav 分支：dispose 上一次并复位模块级 disposePrev。
    initTocSidebar();
    document.body.innerHTML = '';
  });

  it('无 nav.toc-sidebar 时不抛错、不建 observer', () => {
    expect(() => initTocSidebar()).not.toThrow();
    expect(observe).not.toHaveBeenCalled();
    expect(intersectCallback).toBeNull();
  });

  it('正确配对目录链接与标题，初始无激活项（全文在顶线之下）', () => {
    const { h2a, h2b, linkA, linkB } = setupDom();
    mockTop(h2a, 500);
    mockTop(h2b, 900);

    initTocSidebar();

    expect(observe).toHaveBeenCalledTimes(2);
    expect(intersectCallback).not.toBeNull();
    expect(linkA.classList.contains('active')).toBe(false);
    expect(linkB.classList.contains('active')).toBe(false);
  });

  it('IO 回调驱动激活切换并维护 aria-current', () => {
    const { h2a, h2b, linkA, linkB } = setupDom();
    mockTop(h2a, 500);
    mockTop(h2b, 900);
    initTocSidebar();

    intersectCallback!([{ target: h2b, isIntersecting: true }]);
    expect(linkB.classList.contains('active')).toBe(true);
    expect(linkB.getAttribute('aria-current')).toBe('true');
    expect(linkA.classList.contains('active')).toBe(false);

    // b 离开探测带、a 进入 → 激活移到 a，b 的 aria-current 被移除。
    intersectCallback!([
      { target: h2b, isIntersecting: false },
      { target: h2a, isIntersecting: true },
    ]);
    expect(linkA.classList.contains('active')).toBe(true);
    expect(linkA.getAttribute('aria-current')).toBe('true');
    expect(linkB.classList.contains('active')).toBe(false);
    expect(linkB.getAttribute('aria-current')).toBeNull();
  });

  it('带内无标题时回退到顶线之上最后一个标题', () => {
    const { h2a, h2b, linkA, linkB } = setupDom();
    mockTop(h2a, -200); // 已滚过顶线
    mockTop(h2b, 500); // 顶线之下
    initTocSidebar();
    // 初始同步激活即应落在 a。
    expect(linkA.classList.contains('active')).toBe(true);

    // 两个标题都不在带内（处于长节中部）→ 保持回退到 a。
    intersectCallback!([
      { target: h2a, isIntersecting: false },
      { target: h2b, isIntersecting: false },
    ]);
    expect(linkA.classList.contains('active')).toBe(true);
    expect(linkB.classList.contains('active')).toBe(false);
  });

  it('同一个 nav 重复 init 直接返回，保留激活态', () => {
    const { h2a, h2b, linkB } = setupDom();
    mockTop(h2a, 500);
    mockTop(h2b, 900);

    initTocSidebar();
    intersectCallback!([{ target: h2b, isIntersecting: true }]);
    // SSR 直达时增强脚本先接管，水合后组件再调一次：不重建，不清掉激活项。
    initTocSidebar();

    expect(disconnect).not.toHaveBeenCalled();
    expect(observe).toHaveBeenCalledTimes(2);
    expect(linkB.classList.contains('active')).toBe(true);
  });

  it('nav 换成新节点时先 dispose 上一次再重新扫描', () => {
    const first = setupDom();
    mockTop(first.h2a, 500);
    mockTop(first.h2b, 900);
    initTocSidebar();

    // 换文章：PostToc 随文章重建，同一选择器匹配到新的 nav。
    const second = setupDom();
    mockTop(second.h2a, 500);
    mockTop(second.h2b, 900);
    initTocSidebar();

    expect(disconnect).toHaveBeenCalledTimes(1);
    // 第二次 init 只观察新 DOM 的 2 个标题（第一次的 observe 记录已含 2 次）。
    expect(observe).toHaveBeenCalledTimes(4);
    expect(observe.mock.calls.slice(2).map(([element]) => element)).toEqual([
      second.h2a,
      second.h2b,
    ]);
  });

  it('局部目录初始化和清理不接管页面目录', () => {
    setupDom();
    document.body.insertAdjacentHTML(
      'beforeend',
      `<div id="sample-scroll"><nav id="sample-toc" class="toc-sidebar"><div class="toc-sidebar-body"><a href="#sample-a">样例</a></div></nav><article id="sample-content"><h2 id="sample-a">样例</h2></article></div>`,
    );
    initTocSidebar();
    expect(observe).toHaveBeenCalledTimes(2);

    initTocSidebar('#sample-toc', '#sample-content', '#sample-scroll');
    expect(observe).toHaveBeenCalledTimes(3);
    expect(disconnect).not.toHaveBeenCalled();

    disposeTocSidebar('#sample-toc');
    expect(disconnect).toHaveBeenCalledTimes(1);
    disposeTocSidebar();
    expect(disconnect).toHaveBeenCalledTimes(2);
  });

  it('页面目录初始化不会选中排在前面的图鉴目录', () => {
    const { h2a, h2b } = setupDom();
    document.body.insertAdjacentHTML(
      'afterbegin',
      '<nav id="showcase-post-toc-nav-card" class="toc-sidebar"><div class="toc-sidebar-body"><a href="#sample-a">样例</a></div></nav><h2 id="sample-a">样例</h2>',
    );
    mockTop(h2a, 500);
    mockTop(h2b, 900);
    initTocSidebar();
    expect(observe.mock.calls.map(([element]) => element.id)).toEqual(['a', 'b']);
  });

  it('IntersectionObserver 不存在时不抛错，初始同步激活仍生效', () => {
    const { h2a, h2b, linkA } = setupDom();
    mockTop(h2a, -200);
    mockTop(h2b, 500);
    vi.stubGlobal('IntersectionObserver', undefined);

    expect(() => initTocSidebar()).not.toThrow();
    expect(linkA.classList.contains('active')).toBe(true);
  });
});

describe('当前小节与阅读进度', () => {
  beforeEach(() => {
    stubIo();
  });
  afterEach(() => {
    initTocSidebar();
    document.body.innerHTML = '';
  });

  it('激活项的文字同步到目录根内的当前小节标签', () => {
    const { h2a, h2b } = setupDom();
    mockTop(h2a, 500);
    mockTop(h2b, 900);
    initTocSidebar();
    const current = document.querySelector('[data-toc-current]')!;
    expect(current.textContent).toBe('');
    intersectCallback!([{ target: h2b, isIntersecting: true }]);
    expect(current.textContent).toBe('章节 B');
  });

  it('初始化即写入进度变量与百分比', () => {
    setupDom();
    initTocSidebar();
    const root = document.querySelector<HTMLElement>('[data-toc-root]')!;
    expect(root.style.getPropertyValue('--toc-progress')).not.toBe('');
    expect(document.querySelector('[data-toc-percent]')!.textContent).toMatch(/^\d+%$/);
  });

  it('正文在内部滚动容器里时，进度跟随容器滚动而非窗口', () => {
    const { h2a } = setupDom();
    const content = document.querySelector<HTMLElement>('.post-content')!;
    const scroller = document.createElement('div');
    scroller.style.overflowY = 'auto';
    content.replaceWith(scroller);
    scroller.append(content);
    Object.defineProperty(scroller, 'clientHeight', { value: 800 });
    const rect = (top: number, height: number): DOMRect =>
      ({ top, height, bottom: top + height }) as DOMRect;
    scroller.getBoundingClientRect = () => rect(0, 800);
    let contentTop = 80;
    content.getBoundingClientRect = () => rect(contentTop, 2000);
    mockTop(h2a, 500);
    vi.stubGlobal('requestAnimationFrame', (cb: () => void) => {
      cb();
      return 1;
    });

    initTocSidebar();
    const label = document.querySelector('[data-toc-percent]')!;
    expect(label.textContent).toBe('0%');
    contentTop = 80 - 640;
    scroller.dispatchEvent(new Event('scroll'));
    expect(label.textContent).toBe('50%');
  });

  it('进度按正文相对视口顶线计算并夹在 0–1', () => {
    expect(readingProgress(500, 2000, 800)).toBe(0);
    expect(readingProgress(80, 2000, 800)).toBe(0);
    expect(readingProgress(80 - 640, 2000, 800)).toBeCloseTo(0.5);
    expect(readingProgress(-5000, 2000, 800)).toBe(1);
    // 正文比视口还短：顶线越过正文顶部即读完。
    expect(readingProgress(100, 300, 800)).toBe(0);
    expect(readingProgress(60, 300, 800)).toBe(1);
  });
});

describe('悬浮条开合', () => {
  function setupPostToc(): {
    root: HTMLElement;
    pill: HTMLButtonElement;
    nav: HTMLElement;
    link: HTMLAnchorElement;
  } {
    document.body.innerHTML = `
      <div class="post-toc" data-toc-root="true">
        <button id="post-toc-pill" class="toc-pill" type="button" aria-expanded="false">
          <span class="toc-pill-title">目录</span><span data-toc-current></span>
        </button>
        <div class="toc-scrim" aria-hidden="true"></div>
        <nav id="post-toc" class="toc-sidebar" tabindex="-1">
          <div class="toc-sidebar-head">
            <button class="toc-sidebar-close" type="button"><svg><path d="M0 0"></path></svg></button>
          </div>
          <div class="toc-sidebar-body"><ul><li><a href="#a">章节 A</a></li></ul></div>
        </nav>
      </div>
      <article class="post-content"><h2 id="a">章节 A</h2></article>`;
    return {
      root: document.querySelector<HTMLElement>('[data-toc-root]')!,
      pill: document.querySelector<HTMLButtonElement>('.toc-pill')!,
      nav: document.querySelector<HTMLElement>('nav.toc-sidebar')!,
      link: document.querySelector<HTMLAnchorElement>('.toc-sidebar-body a')!,
    };
  }

  const isOpen = (root: HTMLElement, pill: HTMLElement): boolean => {
    const open = root.classList.contains('is-open');
    expect(pill.getAttribute('aria-expanded')).toBe(String(open));
    return open;
  };

  const key = (target: Element, name: string): void => {
    target.dispatchEvent(new KeyboardEvent('keydown', { key: name, bubbles: true }));
  };

  beforeEach(() => {
    stubIo();
    vi.stubGlobal('requestAnimationFrame', (cb: () => void) => {
      cb();
      return 1;
    });
  });
  afterEach(() => {
    document.body.innerHTML = '';
    initTocSidebar();
    vi.unstubAllGlobals();
  });

  it('点悬浮条打开并把焦点移进目录，Esc 收起并还给悬浮条', () => {
    const { root, pill, nav } = setupPostToc();
    initTocSidebar();
    expect(isOpen(root, pill)).toBe(false);

    pill
      .querySelector('.toc-pill-title')!
      .dispatchEvent(new MouseEvent('click', { bubbles: true }));
    expect(isOpen(root, pill)).toBe(true);
    expect(document.activeElement).toBe(nav);

    key(nav, 'Escape');
    expect(isOpen(root, pill)).toBe(false);
    expect(document.activeElement).toBe(pill);
  });

  it('遮罩与关闭键收起浮层', () => {
    const { root, pill } = setupPostToc();
    initTocSidebar();

    pill.click();
    root.querySelector<HTMLElement>('.toc-scrim')!.click();
    expect(isOpen(root, pill)).toBe(false);

    pill.click();
    // 点在关闭键的图标上也算。
    root
      .querySelector('.toc-sidebar-close path')!
      .dispatchEvent(new MouseEvent('click', { bubbles: true }));
    expect(isOpen(root, pill)).toBe(false);
    expect(document.activeElement).toBe(pill);
  });

  it('选中小节后收起，焦点留给链接', () => {
    const { root, pill, nav, link } = setupPostToc();
    initTocSidebar();

    pill.click();
    nav
      .querySelector('.toc-sidebar-head')!
      .dispatchEvent(new PointerEvent('pointerup', { bubbles: true }));
    expect(isOpen(root, pill), '点在小节之外不收起').toBe(true);
    link.dispatchEvent(new PointerEvent('pointerup', { bubbles: true }));
    expect(isOpen(root, pill)).toBe(false);
    expect(document.activeElement).toBe(nav);

    pill.click();
    link.focus();
    key(link, 'Enter');
    expect(isOpen(root, pill)).toBe(false);
    expect(document.activeElement).toBe(link);
  });

  it('同一个 nav 重复 init 不打断已打开的浮层', () => {
    const { root, pill } = setupPostToc();
    initTocSidebar();
    pill.click();

    initTocSidebar();
    expect(isOpen(root, pill)).toBe(true);
    key(pill, 'Escape');
    expect(isOpen(root, pill)).toBe(false);
  });

  it('dispose 收起浮层并解除监听', () => {
    const { root, pill } = setupPostToc();
    initTocSidebar();
    pill.click();

    disposeTocSidebar();
    expect(isOpen(root, pill)).toBe(false);
    pill.click();
    expect(isOpen(root, pill)).toBe(false);
  });
});
