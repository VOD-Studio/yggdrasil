// 同页锚点保留地址并平滑滚动，计入固定页头高度。

import { scrollToHeading } from './scroll-to-heading';

let installed = false;

/**
 * 安装全局 hash 锚点点击拦截器。幂等：重复调用安全。
 *
 * 在捕获阶段处理同页链接，防止下层监听器再次处理。
 */
export function initAnchorClick(): void {
  if (installed) return;
  installed = true;

  window.addEventListener(
    'click',
    (event) => {
      // 只处理无修饰键的左键点击（中键/ctrl/cmd 点击交给浏览器新窗口行为）。
      if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
        return;
      }

      const target = event.target;
      if (!(target instanceof Element)) return;

      // 从点击点向上找最近的 <a>（点击可能落在 <a> 内的子元素上）。
      const anchor = target.closest('a');
      if (!anchor) return;

      // 组件自行处理点击（on:click + prevent_default）的锚点：完全放行，
      // 不 stopPropagation，否则组件的 handler 收不到事件。
      if (anchor.closest('[data-app-anchor]')) return;

      const href = anchor.getAttribute('href');
      // 只接管同页 hash 锚点：href 以 # 开头且非空（排除纯 "#" 和 "#top" 之外的真锚点）。
      // 外链、路径链接、空 hash 都交给浏览器/路由器原行为。
      if (!href?.startsWith('#') || href === '#') return;

      const raw = href.slice(1);
      let id = raw;
      try {
        id = decodeURIComponent(raw);
      } catch {
        // 非法百分号编码（如 #%E0%A4%A）退回原始 ID，避免阻断点击流程。
      }
      const localRoot = anchor.closest<HTMLElement>('[data-local-anchor-scroll]');
      if (localRoot) {
        const localTarget = Array.from(localRoot.querySelectorAll<HTMLElement>('[id]')).find(
          (node) => node.id === id,
        );
        if (!localTarget) return;
        event.stopPropagation();
        event.preventDefault();
        const top =
          localRoot.scrollTop +
          localTarget.getBoundingClientRect().top -
          localRoot.getBoundingClientRect().top;
        localRoot.scrollTo({ top, behavior: 'smooth' });
        return;
      }
      const el = document.getElementById(id);
      if (!el) return; // 目标不存在：放行，交还原生行为（不滚动但不刷新）

      // 阻止重复处理同一链接。
      event.stopPropagation();
      event.preventDefault();

      // 平滑滚动到目标标题，手动扣除 sticky header 高度（见 scroll-to-heading.ts）。
      scrollToHeading(el, true);

      // 更新 URL hash 但不产生历史记录抖动：replaceState 不触发 popstate/hashchange。
      // 这样地址栏显示当前章节，刷新页面也能 scrollToHash 回到原位。
      if (window.location.hash !== href) {
        history.replaceState(history.state, '', href);
      }
    },
    true, // capture
  );
}
