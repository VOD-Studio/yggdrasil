import { openFloatingMenu } from '../../admin/shared/admin-floating-menu';
import { mountModal } from '../../shared/ui/modal';
import { type Fixture, readout } from './showcase-controls';

const mockPosts = ['让想法生根', 'Dioxus 服务端渲染的水合细节', '用 Rust 写一个 6502 模拟器'];

export function bindShowcaseOverlay(
  content: HTMLElement,
  slug: string,
  fixture: Fixture,
  signal: AbortSignal,
) {
  const trigger = content.querySelector<HTMLButtonElement>('button');
  if (!trigger) return;

  if (slug === 'search-palette') {
    trigger.dataset.openSearch = '';
    return;
  }
  if (slug === 'bottom-sheet') {
    const sheet = content.querySelector<HTMLElement>('.sheet');
    if (!sheet) return;
    sheet.addEventListener(
      'click',
      (event) => {
        if ((event.target as HTMLElement).closest('button')) sheet.hidePopover();
      },
      { signal },
    );
    return;
  }

  let close: (() => void) | undefined;
  if (slug === 'menu') {
    function open() {
      if (close) return;
      const panel = fixture('dialog')?.firstElementChild as HTMLElement | undefined;
      if (!panel) return;
      panel.removeAttribute('style');
      close = openFloatingMenu(trigger!, panel, () => {
        close = undefined;
      });
      const ids = ['edit', 'copy', 'archive', 'trash'];
      for (const [index, button] of [
        ...panel.querySelectorAll<HTMLButtonElement>('[role="menuitem"]'),
      ].entries()) {
        button.addEventListener('click', () => {
          if (button.getAttribute('aria-disabled') === 'true') return;
          readout(
            content.querySelector<HTMLElement>('.showcase-centered-demo')!,
            `on_select: ${ids[index]}`,
          );
          close?.();
          if (!signal.aborted) trigger!.focus();
        });
      }
    }
    trigger.addEventListener('click', open, { signal });
    trigger.addEventListener(
      'keydown',
      (event) => {
        if (!close && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
          event.preventDefault();
          open();
        }
      },
      { signal },
    );
    signal.addEventListener('abort', () => close?.(), { once: true });
    return;
  }

  trigger.addEventListener(
    'click',
    (event) => {
      if (close) return;
      const part = fixture('dialog')?.firstElementChild as HTMLElement | undefined;
      if (!part) return;
      if (part.classList.contains('dialog-overlay')) {
        close = mountModal(part, document.body, signal, () => {
          close = undefined;
        });
        for (const button of part.querySelectorAll<HTMLButtonElement>('button')) {
          button.addEventListener('click', () => close?.(), { signal });
        }
        return;
      }
      if (slug === 'admin-palette') {
        const backdrop = document.createElement('div');
        backdrop.className = 'palette-scrim';
        backdrop.append(part);
        part.tabIndex = -1;
        close = mountModal(backdrop, document.body, signal, () => {
          close = undefined;
        });
        bindMockPalette(
          part,
          (title) => {
            readout(
              content.querySelector<HTMLElement>('.showcase-preview-row')!,
              `on_activate: ${title}`,
            );
            close?.();
          },
          () => close?.(),
        );
        return;
      }

      const backdrop = document.createElement('div');
      backdrop.className = slug === 'side-sheet' ? 'sheet-scrim' : 'floating-scrim';
      document.body.append(backdrop, part);
      const modalEvents = new AbortController();
      const finish = () => {
        modalEvents.abort();
        part.remove();
        backdrop.remove();
        trigger.removeAttribute('aria-expanded');
        close = undefined;
      };
      close = finish;
      if (slug === 'popover') {
        const rect = trigger.getBoundingClientRect();
        const x = event.clientX || rect.left + rect.width / 2;
        part.style.left = `${x}px`;
        part.style.bottom = `calc(100vh - ${rect.top}px + 8px)`;
      } else {
        trigger.setAttribute('aria-expanded', 'true');
        part.tabIndex = -1;
        part.querySelector<HTMLElement>('button')?.focus();
      }
      const modalSignal = modalEvents.signal;
      if (slug === 'side-sheet') {
        let start: { x: number; y: number; offset: number } | undefined;
        const stopDrag = () => {
          const pastEdge = (start?.offset ?? 0) < -80;
          start = undefined;
          delete part.dataset.dragging;
          part.style.removeProperty('transform');
          if (pastEdge) {
            finish();
            trigger!.focus();
          }
        };
        part.addEventListener(
          'pointerdown',
          (event) => {
            if (event.button === 0) start = { x: event.clientX, y: event.clientY, offset: 0 };
          },
          { signal: modalSignal },
        );
        part.addEventListener(
          'pointermove',
          (event) => {
            if (!start) return;
            const distance = event.clientX - start.x;
            if (distance < -4 && -distance > Math.abs(event.clientY - start.y)) {
              if (!part.hasPointerCapture(event.pointerId)) part.setPointerCapture(event.pointerId);
              part.dataset.dragging = 'true';
              start.offset = distance + 4;
            } else start.offset = 0;
            if (part.dataset.dragging) part.style.transform = `translateX(${start.offset}px)`;
          },
          { signal: modalSignal },
        );
        part.addEventListener('pointerup', stopDrag, { signal: modalSignal });
        part.addEventListener(
          'pointercancel',
          () => {
            start = undefined;
            stopDrag();
          },
          { signal: modalSignal },
        );
      }
      backdrop.addEventListener('click', finish, { signal: modalSignal });
      part.addEventListener(
        'click',
        (event) => {
          if ((event.target as HTMLElement).closest('button')) {
            finish();
            trigger.focus();
          }
        },
        { signal: modalSignal },
      );
      window.addEventListener(
        'keydown',
        (event) => {
          if (event.key !== 'Escape') return;
          event.preventDefault();
          finish();
          trigger.focus();
        },
        { signal: modalSignal },
      );
      signal.addEventListener('abort', finish, { once: true, signal: modalSignal });
    },
    { signal },
  );
}

function bindMockPalette(panel: HTMLElement, select: (title: string) => void, close: () => void) {
  const input = panel.querySelector<HTMLInputElement>('.palette-input')!;
  const list = panel.querySelector<HTMLElement>('.palette-list')!;
  const initial = [...list.children] as HTMLElement[];
  const option = list.querySelector<HTMLElement>('.palette-option')!;
  let current = 0;

  function rows() {
    return [...list.querySelectorAll<HTMLElement>('.palette-option:not([hidden])')];
  }
  function activate(index: number) {
    const entries = rows();
    if (!entries.length) return;
    current = (index + entries.length) % entries.length;
    for (const [position, row] of entries.entries()) {
      row.classList.toggle('is-active', position === current);
      row.setAttribute('aria-selected', String(position === current));
    }
    entries[current].scrollIntoView({ block: 'nearest' });
  }
  function text(node: HTMLElement) {
    return node.querySelector('.palette-option-title')!.textContent!.trim();
  }

  input.addEventListener('input', () => {
    const query = input.value.trim().toLowerCase();
    list.replaceChildren(...initial.map((node) => node.cloneNode(true)));
    for (const row of rows()) row.hidden = query !== '' && !text(row).toLowerCase().includes(query);
    if (query) {
      for (const post of mockPosts.filter((title) => title.toLowerCase().includes(query))) {
        const row = option.cloneNode(true) as HTMLElement;
        row.removeAttribute('id');
        row.querySelector('.palette-option-title')!.textContent = post;
        row.querySelector('.palette-option-meta')?.remove();
        list.append(row);
      }
    }
    activate(0);
  });
  panel.addEventListener('click', (event) => {
    const target = event.target as HTMLElement;
    const item = target.closest<HTMLElement>('.palette-option');
    if (item) select(text(item));
    else if (target.closest('.palette-esc')) close();
  });
  input.addEventListener('keydown', (event) => {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      activate(current + (event.key === 'ArrowDown' ? 1 : -1));
    } else if (event.key === 'Enter') {
      const entry = rows()[current];
      if (entry) select(text(entry));
    }
  });
  input.focus();
}
