import { bindBackupTime } from '../../admin/settings/admin-settings-time';
import { bindNumber, bindSelect } from '../../admin/shared/admin-controls';
import { bindSegmented } from '../../shared/ui/segmented';

export type Fixture = (key: string) => DocumentFragment | undefined;

const alertValues = [
  ['success', '已保存，新的想法正在生长。'],
  ['error', '保存失败，网络连接似乎中断了。'],
  ['default', '草稿已自动保存至本地缓存。'],
];

export function bindDemoTabs(
  node: HTMLElement,
  signal: AbortSignal,
  onChoice: (index: number) => void,
) {
  const buttons = [...node.querySelectorAll<HTMLButtonElement>('.segmented-item')];
  for (const [index, button] of buttons.entries()) button.dataset.segmentedValue = String(index);
  const state = bindSegmented(node, signal, (value) => onChoice(Number(value)));
  return (index: number) => state.set(String(index));
}

export function readout(root: HTMLElement, text: string, className = 'showcase-demo-readout') {
  let note = root.querySelector<HTMLParagraphElement>(`.${className}`);
  if (!text) {
    note?.remove();
    return;
  }
  if (!note) {
    note = document.createElement('p');
    note.className = className;
    if (className === 'showcase-preview-copy') note.setAttribute('role', 'status');
    root.append(note);
  }
  note.textContent = text;
}

function titleControl(root: HTMLElement, name: string) {
  return [...root.querySelectorAll<HTMLButtonElement>('button')].find(
    (button) => button.textContent?.trim() === name || button.getAttribute('aria-label') === name,
  );
}

export function bindShowcaseControls(
  root: HTMLElement,
  content: HTMLElement,
  slug: string,
  detail: boolean,
  signal: AbortSignal,
  fixture: Fixture,
  resetting: boolean,
) {
  const code = root
    .closest('.showcase-detail')
    ?.querySelector<HTMLElement>('.showcase-code-panel code');
  const status = root.querySelector<HTMLElement>('.showcase-live-status');
  let toggleCount = 0;
  switch (slug) {
    case 'checkbox': {
      const boxes = [...content.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')];
      if (!detail) return;
      const group = root.querySelector<HTMLElement>('.showcase-live-actions .segmented');
      const box = boxes[0];
      if (!group || !box || !status) return;
      let danger = false;
      const setTab = bindDemoTabs(group, signal, (index) => {
        danger = index === 2;
        box.checked = index !== 0;
        sync();
      });
      const boolean = code?.querySelector<HTMLElement>('.boolean');
      let dangerSource: HTMLSpanElement | undefined;
      let closingTag: Text | undefined;
      if (code && boolean) {
        const suffix = [...code.childNodes].find(
          (node): node is Text => node instanceof Text && node.data.includes('\n        />'),
        );
        if (suffix) {
          closingTag = suffix.splitText(suffix.data.indexOf('\n        />'));
          dangerSource = document.createElement('span');
          dangerSource.textContent = '\n            danger=';
          const checked = document.createElement('span');
          checked.className = 'constant language boolean';
          checked.textContent = 'true';
          dangerSource.append(checked);
        }
      }
      function sync() {
        box.parentElement!.classList.toggle('ygg-cb-danger', danger);
        box.closest('.showcase-check-row')?.classList.toggle('danger', danger);
        status!.textContent = `checked: ${box.checked} · danger: ${danger}`;
        if (boolean) boolean.textContent = String(box.checked);
        if (dangerSource && danger) closingTag?.before(dangerSource);
        else dangerSource?.remove();
        setTab(danger ? 2 : box.checked ? 1 : 0);
      }
      box.addEventListener('change', sync, { signal });
      sync();
      return;
    }
    case 'radio': {
      const input = content.querySelector<HTMLInputElement>('input[value="public"]')!;
      input.checked = true;
      return;
    }
    case 'toggle-switch':
      content.addEventListener(
        'click',
        (event) => {
          const button = (event.target as HTMLElement).closest('[role="switch"]');
          if (button)
            button.setAttribute(
              'aria-checked',
              String(button.getAttribute('aria-checked') !== 'true'),
            );
        },
        { signal },
      );
      return;
    case 'segmented-control': {
      const groups = [...content.querySelectorAll<HTMLElement>('.segmented')];
      const modes: ((value: number) => void)[] = [];
      for (const [index, group] of groups.entries()) {
        const setter = bindDemoTabs(group, signal, (value) => {
          if (index !== 0) for (const set of modes) set(value);
        });
        if (index !== 0) modes.push(setter);
      }
      return;
    }
    case 'alert-box': {
      const group = root.querySelector<HTMLElement>('.segmented');
      const target = content.querySelector<HTMLElement>('.showcase-alert-box-target')!;
      const box = target.querySelector<HTMLElement>('.alert')!;
      const field = root.querySelector<HTMLInputElement>('.showcase-live-field input');
      const span = box.querySelector('span')!;
      const strings = code?.querySelectorAll<HTMLElement>('.string');
      let state = 0;
      const setTab = group ? bindDemoTabs(group, signal, set) : undefined;
      function render(message: string) {
        const [variant] = alertValues[state];
        box.dataset.tone = state === 0 ? 'success' : state === 1 ? 'danger' : '';
        box.setAttribute('role', state === 1 ? 'alert' : 'status');
        const icon = document.querySelector<HTMLTemplateElement>(
          `[data-showcase-alert-icon="${state}"]`,
        );
        if (icon) box.querySelector('svg')?.replaceWith(icon.content.cloneNode(true));
        span.textContent = message;
        if (status) status.textContent = `variant: "${variant}" · message: "${message}"`;
        if (strings?.length === 2) {
          strings[0].textContent = JSON.stringify(message);
          strings[1].textContent = JSON.stringify(variant);
        }
      }
      function set(next: number) {
        state = next;
        const message = alertValues[state][1];
        if (field) field.value = message;
        setTab?.(next);
        render(message);
      }
      target.addEventListener('click', () => set((state + 1) % 3), { signal });
      target.addEventListener(
        'keydown',
        (event) => {
          if (event.key !== 'Enter' && event.key !== ' ') return;
          event.preventDefault();
          set((state + 1) % 3);
        },
        { signal },
      );
      field?.addEventListener('input', () => render(field.value), { signal });
      if (resetting) set(0);
      return;
    }
    case 'form-select': {
      const groups = [...content.querySelectorAll<HTMLElement>('.form-select')];
      for (const [index, select] of groups.entries()) {
        const extra = fixture(`select-${index}`);
        if (!extra) continue;
        const trigger = select.querySelector<HTMLButtonElement>('button')!;
        const id = trigger.id;
        const box = extra.querySelector<HTMLElement>('.listbox')!;
        select.dataset.nativeSelect = '';
        if (!box.querySelector('.listbox-filter')) {
          const filter = document.createElement('div');
          filter.className = 'listbox-filter';
          filter.hidden = true;
          filter.append(document.createElement('input'));
          box.prepend(filter);
        }
        const choices = [...box.querySelectorAll<HTMLElement>('.listbox-option')];
        const mark = box.querySelector('.listbox-check');
        for (const [choice, row] of choices.entries()) {
          row.dataset.value = String(choice);
          if (mark && !row.querySelector('.listbox-check')) row.append(mark.cloneNode(true));
        }
        if (!box.querySelector('.listbox-empty')) {
          const empty = document.createElement('li');
          empty.className = 'listbox-empty';
          empty.setAttribute('role', 'presentation');
          empty.hidden = true;
          empty.textContent = '没有匹配的选项';
          box.querySelector('ul')!.prepend(empty);
        }
        box.hidden = true;
        extra.querySelector<HTMLElement>('.floating-scrim')!.hidden = true;
        box.querySelector('.listbox-scroll')!.setAttribute('aria-labelledby', id);
        select.append(extra);
        bindSelect(select, () => {});
      }
      return;
    }
    case 'time-picker': {
      const host = content.querySelector<HTMLElement>('.time-picker')!;
      const extra = document.querySelector<HTMLTemplateElement>('[data-showcase-time]')!;
      host.append(extra.content.cloneNode(true));
      bindBackupTime(host, signal, () => {}).set('08:30');
      return;
    }
    case 'number-input': {
      const input = content.querySelector<HTMLInputElement>('input')!;
      const wrapper = input.closest('.number-field')!.parentElement!;
      wrapper.setAttribute('data-number-field', '');
      Object.assign(input.dataset, { numberMin: '1', numberMax: '90', numberStep: '1' });
      const [less, more] = wrapper.querySelectorAll<HTMLButtonElement>('button');
      less.dataset.numberStep = '-1';
      more.dataset.numberStep = '1';
      const hint = wrapper.querySelector<HTMLElement>('.field-hint')!;
      hint.dataset.numberHint = hint.textContent ?? '';
      bindNumber(input, () => {}).set(14);
      return;
    }
    case 'table-pager': {
      const [previous, next] = ['上一页', '下一页'].map((label) => titleControl(content, label)!);
      let page = 1;
      const span = content.querySelector('.table-pager-page')!;
      const range = content.querySelector('.table-pager-range')!;
      function show(value: number) {
        page = value;
        span.textContent = `${page} / 3`;
        range.textContent = `第 ${(page - 1) * 20 + 1}–${Math.min(page * 20, 57)} 篇，共 57 篇`;
        previous.disabled = page === 1;
        next.disabled = page === 3;
      }
      previous.addEventListener('click', () => show(page - 1), { signal });
      next.addEventListener('click', () => show(page + 1), { signal });
      return;
    }
    case 'button':
      titleControl(content, '发布文章')?.addEventListener(
        'click',
        (event) => {
          (event.currentTarget as HTMLElement).querySelector('.btn-label')!.textContent = '已发布';
        },
        { signal },
      );
      return;
    case 'icon-button':
      titleControl(content, '收起侧栏')?.addEventListener(
        'click',
        (event) => {
          const button = event.currentTarget as HTMLElement;
          button.setAttribute(
            'aria-pressed',
            String(button.getAttribute('aria-pressed') !== 'true'),
          );
        },
        { signal },
      );
      return;
    case 'load-error':
      content.querySelector('button')?.addEventListener(
        'click',
        (event) => {
          const button = event.currentTarget as HTMLButtonElement;
          const spinner = document.querySelector<HTMLTemplateElement>('[data-showcase-spinner]');
          if (spinner) button.append(spinner.content.cloneNode(true));
          button.disabled = true;
          button.setAttribute('aria-busy', 'true');
          const note = document.createElement('span');
          note.className = 'sr-only';
          note.textContent = '正在重新加载，请稍候。';
          content.querySelector('[role="status"]')!.append(note);
        },
        { signal, once: true },
      );
      return;
    case 'composer':
      content.querySelector('form')?.addEventListener(
        'submit',
        (event) => {
          event.preventDefault();
          const value = content.querySelector('input')!.value.trim();
          readout(
            content.querySelector<HTMLElement>('.showcase-preview-stack')!,
            value ? `已提交：${value}` : '',
            'showcase-preview-copy',
          );
        },
        { signal },
      );
      return;
    case 'composer-input':
      content.querySelector('textarea')?.addEventListener(
        'keydown',
        (event) => {
          if (event.key !== 'Enter' || !(event.metaKey || event.ctrlKey) || event.isComposing)
            return;
          event.preventDefault();
          const box = event.currentTarget as HTMLTextAreaElement;
          if (!box.value.trim()) return;
          const item = document.createElement('li');
          item.textContent = box.value.trim();
          content.querySelector('.showcase-entry-list')!.append(item);
          box.value = '';
        },
        { signal },
      );
      return;
    case 'composer-send':
      titleControl(content, '发送')?.addEventListener(
        'click',
        () => {
          readout(
            content.querySelector<HTMLElement>('.showcase-preview-stack')!,
            `已点击 ${++toggleCount} 次`,
            'showcase-preview-copy',
          );
        },
        { signal },
      );
  }
}
