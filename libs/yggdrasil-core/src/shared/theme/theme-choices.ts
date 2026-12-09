import { applyResolvedTheme, startThemeTransition } from './theme-transition';

export type ThemeMode = 'light' | 'dark' | 'system';
type Origin = [x: number, y: number];

const THEME_KEY = 'yggdrasil-theme';

interface ThemeTrack {
  element: HTMLElement;
  thumb: HTMLElement;
  buttons: HTMLButtonElement[];
}

export function bindThemeChoices(): (mode: ThemeMode, origin?: Origin) => void {
  const html = document.documentElement;
  const media = matchMedia('(prefers-color-scheme: dark)');
  const tracks: ThemeTrack[] = [
    ...document.querySelectorAll<HTMLElement>('.theme-seg .segmented'),
  ].map((element) => ({
    element,
    thumb: element.querySelector<HTMLElement>('.segmented-thumb')!,
    buttons: [...element.querySelectorAll<HTMLButtonElement>('[data-theme-choice]')],
  }));
  let mode = (html.dataset.themeMode ?? 'system') as ThemeMode;

  function isDark(value: ThemeMode) {
    return value === 'dark' || (value === 'system' && media.matches);
  }

  function measure({ element, thumb, buttons }: ThemeTrack) {
    const active = buttons.find((button) => button.dataset.themeChoice === mode);
    if (!active?.offsetWidth) {
      delete element.dataset.ready;
      thumb.style.opacity = '0';
      return;
    }
    thumb.style.transform = `translate(${active.offsetLeft}px, ${active.offsetTop}px)`;
    thumb.style.width = `${active.offsetWidth}px`;
    thumb.style.height = `${active.offsetHeight}px`;
    thumb.style.opacity = '1';
    element.dataset.ready = 'true';
  }

  function render() {
    html.dataset.themeMode = mode;
    for (const track of tracks) {
      for (const button of track.buttons) {
        const active = button.dataset.themeChoice === mode;
        button.setAttribute('aria-checked', String(active));
        if (active) button.dataset.active = 'true';
        else delete button.dataset.active;
        button.tabIndex = active ? 0 : -1;
      }
      measure(track);
    }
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

  const observer = new ResizeObserver(() => {
    for (const track of tracks) measure(track);
  });
  for (const track of tracks) {
    const { element, buttons } = track;
    observer.observe(element);
    let pointer: Origin | undefined;
    element.addEventListener('pointerdown', (event) => {
      pointer = [event.clientX, event.clientY];
    });
    element.addEventListener('click', (event) => {
      if (!(event.target instanceof Element)) return;
      const button = event.target.closest<HTMLButtonElement>('[data-theme-choice]');
      if (button)
        choose(button.dataset.themeChoice as ThemeMode, event.detail ? pointer : undefined);
      pointer = undefined;
    });
    element.addEventListener('keydown', (event) => {
      const current = buttons.findIndex((button) => button.dataset.themeChoice === mode);
      let next: number;
      switch (event.key) {
        case 'ArrowLeft':
          next = (current + buttons.length - 1) % buttons.length;
          break;
        case 'ArrowRight':
          next = (current + 1) % buttons.length;
          break;
        case 'Home':
          next = 0;
          break;
        case 'End':
          next = buttons.length - 1;
          break;
        default:
          return;
      }
      event.preventDefault();
      const button = buttons[next];
      choose(button.dataset.themeChoice as ThemeMode);
      button.focus();
    });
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
