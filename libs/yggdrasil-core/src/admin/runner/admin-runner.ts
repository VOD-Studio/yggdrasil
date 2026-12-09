const root = document.querySelector<HTMLElement>('.admin-runner')!;
const holder = root.querySelector<HTMLElement>('.runner-admin-runner')!;
const initial = holder.firstElementChild!.cloneNode(true) as HTMLElement;
const track = root.querySelector<HTMLElement>('.runner-admin-langs .segmented')!;
const thumb = track.querySelector<HTMLElement>('.segmented-thumb')!;
const buttons = Array.from(track.querySelectorAll<HTMLButtonElement>('[data-runner-choice]'));
const input = root.querySelector<HTMLTextAreaElement>('#runner-overrides')!;
const hint = root.querySelector<HTMLElement>('[data-runner-overrides-ok]')!;
const error = root.querySelector<HTMLElement>('[data-runner-overrides-error]')!;
let current = 0;

function overrides(): Record<string, unknown> | null {
  const raw = input.value.trim();
  if (!raw) return null;
  try {
    const data = JSON.parse(raw);
    if (
      typeof data?.cpu_cores === 'number' &&
      Number.isFinite(data.cpu_cores) &&
      ['memory_mb', 'timeout_secs', 'output_bytes'].every(
        (name) => Number.isInteger(data[name]) && data[name] >= 0 && data[name] < 2 ** 64,
      ) &&
      typeof data.allow_network === 'boolean'
    )
      return data;
  } catch {
    // 解析失败继续用沙箱默认限制。
  }
  return null;
}

input.addEventListener('input', () => {
  const invalid = !!input.value.trim() && !overrides();
  if (invalid) input.setAttribute('aria-invalid', 'true');
  else input.removeAttribute('aria-invalid');
  hint.hidden = invalid;
  error.hidden = !invalid;
});

function measure() {
  const active = buttons[current];
  thumb.style.transform = `translate(${active.offsetLeft}px, ${active.offsetTop}px)`;
  thumb.style.width = `${active.offsetWidth}px`;
  thumb.style.height = `${active.offsetHeight}px`;
  thumb.style.opacity = '1';
  track.dataset.ready = 'true';
}

function select(index: number) {
  if (current === index) return;
  current = index;
  const active = buttons[current];
  for (const button of buttons) {
    button.tabIndex = button === active ? 0 : -1;
    button.setAttribute('aria-selected', String(button === active));
    if (button === active) button.dataset.active = 'true';
    else delete button.dataset.active;
  }
  measure();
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

for (const [index, button] of buttons.entries())
  button.addEventListener('click', () => select(index));
track.addEventListener('keydown', (event) => {
  const next =
    event.key === 'ArrowLeft'
      ? (current + buttons.length - 1) % buttons.length
      : event.key === 'ArrowRight'
        ? (current + 1) % buttons.length
        : event.key === 'Home'
          ? 0
          : event.key === 'End'
            ? buttons.length - 1
            : -1;
  if (next < 0) return;
  event.preventDefault();
  select(next);
  buttons[next].focus();
});
const observer = new ResizeObserver(measure);
observer.observe(track);
window.addEventListener('pagehide', (event) => {
  window.__disposeNativeRunners?.(holder);
  if (!event.persisted) observer.disconnect();
});
window.addEventListener('pageshow', (event) => {
  if (!event.persisted) return;
  current = -1;
  input.value = '';
  input.dispatchEvent(new Event('input'));
  select(0);
});
measure();
