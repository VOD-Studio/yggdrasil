import { initAnchorClick } from './anchor-click';
import { resumeFriendWrite } from './friend-write-recovery';
import type { SearchPalette } from './search-palette';
import { initSheets } from './sheet';
import { bindThemeChoices } from './theme-choices';
import { skipActiveAnimation } from './view-transition-lifecycle';

const template = document.querySelector<HTMLTemplateElement>('#site-search-palette')!;
const setTheme = bindThemeChoices();
let palette: Promise<SearchPalette> | undefined;
let isSearchOpen = false;

async function openSearch() {
  skipActiveAnimation();
  const url = template.dataset.module!;
  palette ??= import(/* @vite-ignore */ url).then(
    ({ createPalette }: typeof import('./search-palette')) =>
      createPalette(template, setTheme, (open) => {
        isSearchOpen = open;
      }),
  );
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
initAnchorClick();
resumeFriendWrite();
initSheets();
document.documentElement.dataset.pageReady = 'true';
