import { resumeFriendWrite } from '../shared/friends/friend-write-recovery';
import { initAnchorClick } from '../shared/navigation/anchor-click';
import { onPageActivate } from '../shared/navigation/prerender';
import { skipActiveAnimation } from '../shared/navigation/view-transition-lifecycle';
import { bindThemeChoices } from '../shared/theme/theme-choices';
import { ensureStyle, importModuleWithRetry } from '../shared/ui/runtime-assets';
import { initSheets } from '../shared/ui/sheet';
import type { SearchPalette } from './search-palette';

const template = document.querySelector<HTMLTemplateElement>('#site-search-palette')!;
const setTheme = bindThemeChoices();
let palette: Promise<SearchPalette> | undefined;
let isSearchOpen = false;

async function openSearch() {
  skipActiveAnimation();
  const url = template.dataset.module!;
  palette ??= (async () => {
    const [, { createPalette }] = await Promise.all([
      template.dataset.style ? ensureStyle(template.dataset.style, true) : Promise.resolve(),
      importModuleWithRetry<typeof import('./search-palette')>(url),
    ]);
    return createPalette(template, setTheme, (open) => {
      isSearchOpen = open;
    });
  })();
  try {
    (await palette).open();
  } catch {
    palette = undefined;
    location.assign('/search');
  }
}

document.addEventListener('click', (event) => {
  if (!(event.target instanceof Element)) return;
  if (event.target.closest('[data-open-search]')) {
    event.preventDefault();
    void openSearch();
  } else if (event.target.closest('[data-return-home]')) {
    location.assign('/');
  } else if (event.target.closest('[data-scroll-top]')) {
    window.scrollTo({ top: 0, behavior: 'smooth' });
    if (location.hash) history.replaceState(history.state, '', location.pathname + location.search);
  }
});

window.addEventListener('keydown', (event) => {
  if (!(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== 'k') return;
  const target = event.target;
  const editable =
    target instanceof HTMLElement &&
    (target.isContentEditable || target.matches('input, textarea, select'));
  if (editable && !isSearchOpen) return;
  event.preventDefault();
  if (!isSearchOpen) void openSearch();
});

window.__skipViewTransition = skipActiveAnimation;
// 先收起抽屉再处理同页锚点：解除 html 的滚动锁并完成焦点归还，再滚向目标标题。
initSheets();
initAnchorClick();
onPageActivate(resumeFriendWrite);
document.documentElement.dataset.pageReady = 'true';
