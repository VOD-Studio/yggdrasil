import { bindSegmented, type SegmentedControl } from '../ui/segmented';
import { applyResolvedTheme, startThemeTransition } from './theme-transition';

export type ThemeMode = 'light' | 'dark' | 'system';
type Origin = [x: number, y: number];

const THEME_KEY = 'yggdrasil-theme';

export function bindThemeChoices(): (mode: ThemeMode, origin?: Origin) => void {
  const html = document.documentElement;
  const media = matchMedia('(prefers-color-scheme: dark)');
  let mode = (html.dataset.themeMode ?? 'system') as ThemeMode;
  const controls: SegmentedControl[] = [];

  function isDark(value: ThemeMode) {
    return value === 'dark' || (value === 'system' && media.matches);
  }

  function render() {
    html.dataset.themeMode = mode;
    for (const control of controls) control.set(mode);
  }

  function choose(next: ThemeMode, origin: Origin = [innerWidth / 2, innerHeight / 2]) {
    if (mode === next) return;
    if (isDark(mode) !== isDark(next)) startThemeTransition(...origin);
    mode = next;
    try {
      if (mode === 'system') localStorage.removeItem(THEME_KEY);
      else localStorage.setItem(THEME_KEY, mode);
    } catch {
      // 使用内存中的页面偏好。
    }
    render();
  }

  for (const element of document.querySelectorAll<HTMLElement>('.theme-seg .segmented')) {
    let pointer: Origin | undefined;
    controls.push(
      bindSegmented(element, undefined, undefined, mode, {
        selector: '[data-theme-choice]',
        readValue: (option) => option.dataset.themeChoice!,
        hideWhenHidden: true,
        onPointerDown: (event) => {
          pointer = [event.clientX, event.clientY];
        },
        onActivate: (_option, value, event) => {
          const origin = event instanceof MouseEvent && event.detail ? pointer : undefined;
          pointer = undefined;
          choose(value as ThemeMode, origin);
          return true;
        },
      }),
    );
  }

  function syncColor() {
    const dark = isDark(mode);
    if (html.classList.contains('dark') !== dark) applyResolvedTheme(dark);
  }
  media.addEventListener('change', () => {
    if (mode === 'system') syncColor();
  });
  window.addEventListener('pageshow', (event) => {
    if (event.persisted) {
      try {
        const saved = localStorage.getItem(THEME_KEY);
        mode = saved === 'dark' || saved === 'light' ? saved : 'system';
      } catch {
        // 保留页面被冻结之前的偏好。
      }
      render();
    }
    syncColor();
  });
  render();
  return choose;
}
