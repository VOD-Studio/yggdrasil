import { showNoteToast } from '../../shared/editor/notes-editor-settings';
import { notesRpc } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';
import { bindSegmented } from '../../shared/ui/segmented';
import { bindNumber, bindSelect } from '../shared/admin-controls';
import { backupTimeUtc, bindBackupTime, displayBackupTime } from './admin-settings-time';

type Value = string | number | boolean | null;
type Settings = Record<string, Value>;
type Setter = (value: Value) => void;

const page = document.querySelector<HTMLElement>('#settings-scroll')!;
const lifetime = new AbortController();
const { signal } = lifetime;
const savebar = page.querySelector<HTMLElement>('.settings-savebar')!;
const message = savebar.querySelector<HTMLElement>('[data-settings-message]')!;
const save = savebar.querySelector<HTMLButtonElement>('[data-settings-save]')!;
const discard = savebar.querySelector<HTMLButtonElement>('[data-settings-discard]')!;
const links = [...page.querySelectorAll<HTMLAnchorElement>('[data-settings-nav]')!];
const sections = [...page.querySelectorAll<HTMLElement>('[data-settings-section]')!];
let current = 0;
let scrollTarget = -1;
let scrollTimer = 0;
let frame = 0;
let saving = false;

interface Slot {
  section: HTMLElement;
  endpoint: string;
  baseline: Settings;
  draft: Settings;
  fields: Map<string, Setter>;
  failed: boolean;
}

const slots: Slot[] = [];
for (const section of sections) {
  const initial = section.querySelector<HTMLTemplateElement>('[data-settings-state]');
  if (!initial) continue;
  const value: Settings = JSON.parse(initial.content.textContent!);
  const endpoint = initial.dataset.settingsState!;
  const baseline = display(endpoint, value);
  const slot: Slot = {
    section,
    endpoint,
    baseline,
    draft: { ...baseline },
    fields: new Map(),
    failed: false,
  };
  for (const input of section.querySelectorAll<HTMLElement>('[data-setting-key]')) {
    const key = input.dataset.settingKey!;
    const change = (next: Value) => {
      slot.draft[key] = next;
      update();
    };
    const set = bindField(input, key, change);
    set(slot.draft[key]);
    slot.fields.set(key, set);
  }
  slots.push(slot);
}

function display(endpoint: string, value: Settings): Settings {
  return endpoint === 'backup_settings'
    ? { ...value, time_utc: displayBackupTime(String(value.time_utc)) }
    : value;
}

function bindField(input: HTMLElement, key: string, change: Setter): Setter {
  if (input.hasAttribute('data-number-min')) {
    const element = input as HTMLInputElement;
    const scale = Number(input.dataset.settingScale);
    const control = bindNumber(element, (value) => change(value * scale));
    return (value) => control.set(Math.trunc(Number(value) / scale));
  }
  if (input.getAttribute('role') === 'switch') {
    input.addEventListener(
      'click',
      () => {
        const on = input.getAttribute('aria-checked') !== 'true';
        input.setAttribute('aria-checked', String(on));
        change(on);
      },
      { signal },
    );
    return (value) => input.setAttribute('aria-checked', String(value));
  }
  if (input.getAttribute('role') === 'radiogroup') {
    const radio = bindSegmented(input, signal, (value) => change(Number(value)));
    return (value) => radio.set(String(value));
  }
  const box = input.querySelector<HTMLElement>('[data-native-select]');
  if (box) {
    const select = bindSelect(box, (value) => change(Number(value)));
    return (value) => select.set(String(value));
  }
  if (input.classList.contains('time-picker')) {
    const picker = bindBackupTime(input, signal, change);
    return (value) => picker.set(String(value));
  }

  const element = input as HTMLInputElement;
  if (element.type === 'number' || element.type === 'range') {
    const output = element.parentElement!.querySelector('output');
    element.addEventListener(
      'input',
      () => {
        if (!Number.isFinite(element.valueAsNumber)) return;
        if (output) output.value = element.value;
        change(element.valueAsNumber);
      },
      { signal },
    );
    return (value) => {
      element.value =
        element.type === 'range' ? String(Math.round(Number(value))) : Number(value).toFixed(1);
      if (output) output.value = element.value;
    };
  }
  element.addEventListener(
    'input',
    () => {
      change(key === 'languages' && !element.value.trim() ? null : element.value);
    },
    { signal },
  );
  return (value) => {
    element.value = String(value ?? '');
  };
}

function dirty(slot: Slot) {
  return Object.entries(slot.baseline).some(([key, value]) => slot.draft[key] !== value);
}

function update() {
  const changed = slots.filter(dirty);
  const failed = slots.filter((slot) => slot.failed).length;
  for (const slot of slots) {
    const link = links.find(
      (link) => link.dataset.settingsNav === slot.section.dataset.settingsSection,
    )!;
    if (changed.includes(slot)) link.dataset.dirty = 'true';
    else delete link.dataset.dirty;
    if (slot.failed) slot.section.dataset.failed = 'true';
    else delete slot.section.dataset.failed;
  }
  savebar.hidden = changed.length === 0 && !saving;
  message.textContent = saving
    ? '正在保存…'
    : failed
      ? `${failed} 个分区没有保存成功`
      : `有未保存的更改 · ${changed.length} 个分区`;
  save.textContent = failed ? '重试' : '保存设置';
  save.disabled = saving;
  discard.disabled = saving;
}

function overwrite(slot: Slot, next: Settings) {
  for (const [key, setter] of slot.fields) {
    if (slot.draft[key] !== next[key]) setter(next[key]);
  }
  slot.draft = { ...next };
}

async function submit(slot: Slot, input: Settings): Promise<Settings> {
  if (slot.endpoint === 'image') {
    const { quality, method, ...limit } = input;
    const webp = await notesRpc<Settings>('update_webp_settings', { quality, method }, signal);
    return { ...webp, ...(await notesRpc<Settings>('update_image_limit_settings', limit, signal)) };
  }
  if (slot.endpoint === 'backup_settings') {
    const payload = { ...input, time_utc: backupTimeUtc(String(input.time_utc)) };
    const result = await notesRpc<{ settings: Settings }>(
      'update_backup_settings',
      payload,
      signal,
    );
    return display(slot.endpoint, result.settings);
  }
  if (slot.endpoint === 'site_settings') {
    return notesRpc<Settings>('update_site_settings', { settings: input }, signal);
  }
  return notesRpc<Settings>(`update_${slot.endpoint}`, input, signal);
}

async function submitChanges() {
  if (saving) return;
  const changed = slots.filter(dirty);
  if (!changed.length) return;
  for (const slot of slots) slot.failed = false;
  saving = true;
  update();
  await Promise.all(
    changed.map(async (slot) => {
      try {
        const next = await submit(slot, { ...slot.draft });
        if (signal.aborted) return;
        overwrite(slot, next);
        slot.baseline = next;
      } catch (failure) {
        if (signal.aborted) return;
        slot.failed = true;
        const label = slot.section.querySelector('h2')!.textContent;
        showNoteToast(editorFailure(`「${label}」保存失败`, failure), 'danger');
      }
      update();
    }),
  );
  if (signal.aborted) return;
  saving = false;
  update();
  if (changed.every((slot) => !slot.failed)) {
    showNoteToast(
      changed.some((slot) => slot.section.hasAttribute('data-settings-restart'))
        ? '设置已保存，带「需重启」的部分在重启服务后生效'
        : '设置已保存',
    );
  }
}

function mark(index: number) {
  if (index === current) return;
  links[current].removeAttribute('aria-current');
  current = index;
  links[index].setAttribute('aria-current', 'true');
}

function spy() {
  const top = page.getBoundingClientRect().top + 64;
  let next = 0;
  if (page.scrollTop + page.clientHeight >= page.scrollHeight - 4) {
    next = sections.length - 1;
  } else {
    for (const [index, section] of sections.entries()) {
      if (section.getBoundingClientRect().top > top) break;
      next = index;
    }
  }
  if (scrollTarget !== -1) {
    if (next === scrollTarget) scrollTarget = -1;
    return;
  }
  mark(next);
}

for (const [index, link] of links.entries()) {
  link.addEventListener(
    'click',
    (event) => {
      event.preventDefault();
      mark(index);
      scrollTarget = index;
      clearTimeout(scrollTimer);
      scrollTimer = window.setTimeout(() => {
        scrollTarget = -1;
      }, 1200);
      sections[index].scrollIntoView();
    },
    { signal },
  );
}
page.addEventListener(
  'scroll',
  () => {
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(spy);
  },
  { passive: true, signal },
);
save.addEventListener('click', () => void submitChanges(), { signal });
discard.addEventListener(
  'click',
  () => {
    if (saving) return;
    for (const slot of slots) {
      slot.failed = false;
      overwrite(slot, slot.baseline);
    }
    update();
  },
  { signal },
);
window.addEventListener(
  'pagehide',
  (event) => {
    if (event.persisted) return;
    clearTimeout(scrollTimer);
    cancelAnimationFrame(frame);
    lifetime.abort();
  },
  { signal },
);
