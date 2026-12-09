import { describe, expect, it, vi } from 'vitest';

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
