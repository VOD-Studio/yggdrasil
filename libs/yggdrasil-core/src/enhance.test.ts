/**
 * enhance 入口测试：钉住 P5 §8.2 的全局注册契约与增强调用队列语义。
 *
 * 生产顺序是 core（阻塞）先于 enhance（defer）执行，测试按同一顺序 import 两个
 * 入口，让注册与 flush 走真实代码路径。
 */
import { beforeEach, describe, expect, it, vi } from 'vitest';
import './index';
import './enhance';

const ENHANCE_GLOBALS = [
  '__initPostContent',
  '__initTocSidebar',
  '__disposeTocSidebar',
  '__initChangelogNav',
  '__disposeChangelogNav',
  '__initShowcaseMasonry',
  '__disposeShowcaseMasonry',
] as const;

describe('enhance entry registrations', () => {
  beforeEach(() => {
    window.__pendingEnhanceCalls = [];
    document.body.innerHTML = '';
  });

  it('注册全部增强函数', () => {
    for (const name of ENHANCE_GLOBALS) {
      expect(typeof window[name], name).toBe('function');
    }
  });

  it('flush 只执行已就绪的函数，未就绪的保留在队列里', () => {
    const initToc = vi.spyOn(window, '__initTocSidebar').mockImplementation(() => {});
    window.__pendingEnhanceCalls.push(
      { name: '__initTocSidebar', args: [] },
      { name: '__initChangelogNav', args: [] },
      { name: '__initPostContent', args: ['.post-content'] },
    );
    // 卸掉一个实现，模拟对应脚本尚未加载。
    const changelog = window.__initChangelogNav;
    delete (window as unknown as Record<string, unknown>).__initChangelogNav;

    window.__flushEnhanceCalls?.();

    expect(initToc).toHaveBeenCalledTimes(1);
    expect(window.__pendingEnhanceCalls.map((call) => call.name)).toEqual(['__initChangelogNav']);

    // 对应脚本随后加载完成：注册回来再 flush，滞留项补执行。
    window.__initChangelogNav = changelog;
    window.__flushEnhanceCalls?.();
    expect(window.__pendingEnhanceCalls).toHaveLength(0);
  });

  it('flush 幂等：重复调用不会重复执行已消费的调用', () => {
    const masonry = vi.spyOn(window, '__initShowcaseMasonry').mockImplementation(() => {});
    window.__pendingEnhanceCalls.push({ name: '__initShowcaseMasonry', args: [] });
    window.__flushEnhanceCalls?.();
    window.__flushEnhanceCalls?.();
    expect(masonry).toHaveBeenCalledTimes(1);
  });
});

describe('SSR 直达', () => {
  it('增强脚本加载即接管页面目录，不等组件挂载后的调用', async () => {
    document.body.innerHTML = `
      <div class="post-toc" data-toc-root="true">
        <button class="toc-pill" type="button" aria-expanded="false"></button>
        <nav id="post-toc" class="toc-sidebar" tabindex="-1">
          <div class="toc-sidebar-body"><ul><li><a href="#a">章节 A</a></li></ul></div>
        </nav>
      </div>
      <article class="post-single"><div class="post-content"><h2 id="a">章节 A</h2></div></article>`;
    // 重新执行一遍 IIFE，模拟 SSR HTML 解析完后 defer 脚本首次运行。
    vi.resetModules();
    delete (window as unknown as Record<string, unknown>).__initPostContent;
    await import('./enhance');

    const pill = document.querySelector<HTMLButtonElement>('.toc-pill')!;
    pill.click();
    expect(document.querySelector('.post-toc')!.classList.contains('is-open')).toBe(true);
    expect(pill.getAttribute('aria-expanded')).toBe('true');
    expect(document.querySelector('[data-toc-root]')!.getAttribute('style')).toContain(
      '--toc-progress',
    );
    window.__disposeTocSidebar();
    document.body.innerHTML = '';
  });

  it('笔记左栏的本篇小节同样在加载时接管', async () => {
    document.body.innerHTML = `
      <aside class="note-rail">
        <nav id="note-rail-toc" class="note-sections">
          <div class="toc-sidebar-body"><ul><li><a href="#s1">第一节</a></li></ul></div>
        </nav>
      </aside>
      <div id="note-content"><h2 id="s1">第一节</h2></div>`;
    vi.resetModules();
    delete (window as unknown as Record<string, unknown>).__initPostContent;
    await import('./enhance');

    // happy-dom 不做布局，标题顶距为 0，初始扫描即把它当作已读到的小节。
    expect(document.querySelector('#note-rail-toc a')!.classList.contains('active')).toBe(true);
    window.__disposeTocSidebar('#note-rail-toc');
    document.body.innerHTML = '';
  });
});
