import { bindSegmented } from '../../shared/ui/segmented';

const root = document.querySelector<HTMLElement>('.admin-runner')!;
const holder = root.querySelector<HTMLElement>('.runner-admin-runner')!;
const initial = holder.firstElementChild!.cloneNode(true) as HTMLElement;
const track = root.querySelector<HTMLElement>('.runner-admin-langs .segmented')!;
const buttons = Array.from(track.querySelectorAll<HTMLButtonElement>('[data-runner-choice]'));
const input = root.querySelector<HTMLTextAreaElement>('#runner-overrides')!;
const hint = root.querySelector<HTMLElement>('[data-runner-overrides-ok]')!;
const error = root.querySelector<HTMLElement>('[data-runner-overrides-error]')!;
const lifetime = new AbortController();

const ALLOWED_OVERRIDE_KEYS = new Set([
  'cpu_cores',
  'memory_mb',
  'timeout_secs',
  'output_bytes',
  'allow_network',
]);

function overrides(): Record<string, unknown> | null {
  const raw = input.value.trim();
  if (!raw) return null;
  try {
    const data: unknown = JSON.parse(raw);
    if (!data || typeof data !== 'object' || Array.isArray(data)) return null;
    const record = data as Record<string, unknown>;
    if (!Object.keys(record).every((key) => ALLOWED_OVERRIDE_KEYS.has(key))) return null;
    if (
      'cpu_cores' in record &&
      !(
        typeof record.cpu_cores === 'number' &&
        Number.isFinite(record.cpu_cores) &&
        record.cpu_cores > 0
      )
    ) {
      return null;
    }
    for (const name of ['memory_mb', 'timeout_secs', 'output_bytes'] as const) {
      if (name in record) {
        const value = record[name];
        if (
          !(typeof value === 'number' && Number.isInteger(value) && value >= 0 && value < 2 ** 64)
        )
          return null;
      }
    }
    if ('allow_network' in record && typeof record.allow_network !== 'boolean') return null;
    return record;
  } catch {
    // 解析失败继续用沙箱默认限制。
  }
  return null;
}

input.addEventListener('input', () => {
  const parsed = overrides();
  const invalid = !!input.value.trim() && !parsed;
  if (invalid) input.setAttribute('aria-invalid', 'true');
  else input.removeAttribute('aria-invalid');
  hint.hidden = invalid;
  error.hidden = !invalid;
  const activeRunner = holder.firstElementChild;
  if (activeRunner instanceof HTMLElement) {
    activeRunner.dataset.runnerOverrides = JSON.stringify(parsed);
  }
});

function mountLanguage(active: HTMLElement) {
  const runner = initial.cloneNode(true) as HTMLElement;
  const language = active.dataset.runnerChoice!;
  const source = active.dataset.example!;
  runner.dataset.runnerSource = JSON.stringify(source);
  runner.dataset.runnerLanguage = language;
  runner.dataset.runnerOverrides = JSON.stringify(overrides());
  runner.querySelector('.runner-lang')!.textContent = language;
  runner.querySelector('.runner-placeholder-code code')!.textContent = source;
  const lines = source.split('\n').length;
  runner.querySelector('.runner-placeholder-gutter')!.textContent = Array.from(
    { length: lines },
    (_, index) => `${index + 1}\n`,
  ).join('');
  const placeholder = runner.querySelector<HTMLElement>('.runner-placeholder')!;
  placeholder.style.setProperty('--runner-lines', String(lines));
  placeholder.style.setProperty('--runner-digits', String(String(lines).length));
  window.__disposeNativeRunners?.(holder);
  holder.replaceChildren(runner);
  window.__mountNativeRunners?.(holder);
}

const langTabs = bindSegmented(
  track,
  lifetime.signal,
  (_value, active) => mountLanguage(active),
  undefined,
  {
    selector: '[data-runner-choice]',
    readValue: (el) => el.dataset.runnerChoice!,
  },
);

window.addEventListener('pagehide', (event) => {
  window.__disposeNativeRunners?.(holder);
  if (!event.persisted) lifetime.abort();
});
window.addEventListener('pageshow', (event) => {
  if (!event.persisted) return;
  input.value = '';
  input.dispatchEvent(new Event('input'));
  langTabs.setIndex(0);
  mountLanguage(buttons[0]);
});
