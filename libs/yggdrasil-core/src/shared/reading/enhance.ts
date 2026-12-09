import { initPostContent } from './post-content';
import { disposeTocSidebar, initPageTocs, initTocSidebar } from './toc-sidebar';

/** 正文与目录的交互，仅由需要的页面加载。 */
declare global {
  interface Window {
    __initPostContent: typeof initPostContent;
    __initTocSidebar: typeof initTocSidebar;
    __disposeTocSidebar: typeof disposeTocSidebar;
  }
}

// 按需装入时保留已有实例，让增强状态和监听器共用一份。
if (!window.__initPostContent) {
  window.__initPostContent = initPostContent;
  initPostContent('article.post-single .post-content');
  initPostContent('[data-note-reader-page] article.note-document .post-content');
  // SSR 直达：文章目录与笔记左栏的本篇小节已在 HTML 里，增强脚本一加载就接管 scroll-spy、
  // 阅读进度与悬浮条开合。同一个目录只初始化一次。
  initPageTocs();
  window.__initTocSidebar = initTocSidebar;
  window.__disposeTocSidebar = disposeTocSidebar;
}
