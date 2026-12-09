import { showNoteToast } from '../../shared/editor/notes-editor-settings';
import { notesRpc } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';
import { mountModal } from '../../shared/ui/modal';
import { bindSelect } from '../shared/admin-controls';
import { openFloatingMenu } from '../shared/admin-floating-menu';

interface NoteGrant {
  read: boolean;
  write: boolean;
  notebook_ids: number[] | null;
}
interface TokenSummary {
  id: string;
  name: string;
  scope: string;
  notes: NoteGrant;
  expires_at: string | null;
}
interface TokenCreated extends TokenSummary {
  plaintext: string;
}
interface ConfigSnippet {
  title: string;
  content: string;
  html: string;
  prompt: string;
}
interface Configs {
  plaintext: string;
  agent_prompt: string;
  snippets: ConfigSnippet[];
}

const root = document.querySelector<HTMLElement>('[data-mcp-page]')!;
const life = new AbortController();
const { signal } = life;
const template = (name: string) =>
  root.querySelector<HTMLTemplateElement>(`[data-mcp-template="${name}"]`)!;
let list = root.querySelector<HTMLElement>('[data-mcp-list]')!;
let chosen = '';
let refreshing: AbortController | undefined;
let dismiss: (() => void) | undefined;
let menuClose: ((restore?: boolean) => void) | undefined;
let copying = false;
let copyFlashTimer = 0;

function formatDate(iso: string) {
  const date = new Date(iso);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

function notesDescription(notes: NoteGrant) {
  if (!notes.read) return '未授权';
  const operation = notes.write ? '读写、公开与收录' : '只读';
  return `${operation} · ${notes.notebook_ids ? `${notes.notebook_ids.length} 个笔记本` : '全部笔记本'}`;
}

function readSummary(row: HTMLElement): TokenSummary {
  return {
    id: row.dataset.mcpId!,
    name: row.dataset.name!,
    scope: row.dataset.scope!,
    notes: {
      read: row.dataset.noteRead === 'true',
      write: row.dataset.noteWrite === 'true',
      notebook_ids: JSON.parse(row.dataset.notebookIds!),
    },
    expires_at: row.querySelector<HTMLElement>('[data-mcp-expiry]')?.dataset.mcpDate ?? null,
  };
}

function mountList() {
  const selector = list.querySelector<HTMLElement>('[data-native-select]');
  if (selector) {
    const picker = bindSelect(selector, (value) => {
      chosen = value;
    });
    if (
      ![...selector.querySelectorAll<HTMLElement>('[data-value]')].some(
        (item) => item.dataset.value === chosen,
      )
    )
      chosen = selector.querySelector<HTMLElement>('[data-value]')?.dataset.value ?? '';
    picker.set(chosen);
  } else chosen = '';
  for (const field of list.querySelectorAll<HTMLElement>('[data-mcp-date]')) {
    const date = formatDate(field.dataset.mcpDate!);
    field.textContent = field.hasAttribute('data-mcp-created') ? `创建于 ${date}` : date;
  }
}

async function refresh() {
  refreshing?.abort();
  const request = new AbortController();
  refreshing = request;
  try {
    const result = await fetch('/admin/fragments/mcp', { signal: request.signal });
    if (!result.ok || result.redirected) throw new Error('服务暂时不可用');
    const inert = document.createElement('template');
    inert.innerHTML = await result.text();
    const next = inert.content.querySelector<HTMLElement>('[data-mcp-list]');
    if (!next) throw new Error('令牌列表响应无效');
    if (request.signal.aborted) return;
    menuClose?.();
    list.replaceWith(next);
    list = next;
    mountList();
  } catch (error) {
    if (!request.signal.aborted) showNoteToast(editorFailure('令牌列表加载失败', error), 'danger');
  } finally {
    if (refreshing === request) refreshing = undefined;
  }
}

async function configs(id: string, request: AbortSignal): Promise<Configs | null> {
  const result = await fetch(`/admin/fragments/mcp-token/${encodeURIComponent(id)}`, {
    method: 'POST',
    signal: request,
  });
  if (result.status === 404) return null;
  if (!result.ok || result.redirected) throw new Error('服务暂时不可用');
  return result.json();
}

async function writeClipboard(text: string) {
  try {
    if (!navigator.clipboard) return false;
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

async function copyPrompt(button: HTMLButtonElement) {
  if (!chosen || copying) return;
  const label = button.querySelector<HTMLElement>('[data-mcp-copy-label]')!;
  const copyIcon = button.querySelector<HTMLElement>('[data-mcp-copy-icon]')!;
  const check = button.querySelector<HTMLElement>('[data-mcp-copy-check]')!;
  copying = true;
  button.disabled = true;
  label.textContent = '准备中…';
  try {
    const config = await configs(chosen, signal);
    if (!config) {
      showNoteToast('这个令牌已失效，请换一个或新建', 'danger');
      return;
    }
    if (!(await writeClipboard(config.agent_prompt))) {
      showNoteToast('浏览器拒绝了剪贴板写入，请在令牌的接入配置里手动复制', 'danger');
      return;
    }
    showNoteToast('已复制接入指令，粘贴给 Agent 即可');
    button.dataset.copied = 'true';
    label.textContent = '已复制';
    copyIcon.hidden = true;
    check.hidden = false;
    await new Promise<void>((end) => {
      copyFlashTimer = window.setTimeout(end, 1600);
    });
  } catch (error) {
    if (!signal.aborted) showNoteToast(editorFailure('读取令牌失败', error), 'danger');
  } finally {
    copying = false;
    delete button.dataset.copied;
    label.textContent = '复制给 Agent';
    copyIcon.hidden = false;
    check.hidden = true;
    button.disabled = !chosen;
  }
}

function showDialog(name: string) {
  dismiss?.();
  const overlay = template(name).content.firstElementChild!.cloneNode(true) as HTMLElement;
  const request = new AbortController();
  const close = mountModal(overlay, root.parentElement!, signal, () => {
    request.abort();
    dismiss = undefined;
  });
  dismiss = close;
  for (const button of overlay.querySelectorAll('[data-mcp-close]'))
    button.addEventListener('click', close);
  return { overlay, close, request: request.signal };
}

function bindLifetime(panel: HTMLElement) {
  const track = panel.querySelector<HTMLElement>('.segmented')!;
  const choices = [...track.querySelectorAll<HTMLButtonElement>('[data-mcp-lifetime]')];
  const thumb = track.querySelector<HTMLElement>('.segmented-thumb')!;
  let active = 2;
  const measure = () => {
    const button = choices[active];
    if (!button.offsetWidth) return;
    thumb.style.transform = `translate(${button.offsetLeft}px, ${button.offsetTop}px)`;
    thumb.style.width = `${button.offsetWidth}px`;
    thumb.style.height = `${button.offsetHeight}px`;
    thumb.style.opacity = '1';
    track.dataset.ready = 'true';
  };
  const select = (index: number) => {
    active = index;
    for (const [i, choice] of choices.entries()) {
      choice.tabIndex = i === index ? 0 : -1;
      choice.setAttribute('aria-checked', String(i === index));
      if (i === index) choice.dataset.active = 'true';
      else delete choice.dataset.active;
    }
    measure();
  };
  for (const [index, choice] of choices.entries())
    choice.addEventListener('click', () => select(index));
  track.addEventListener('keydown', (event) => {
    const last = choices.length - 1;
    const next =
      event.key === 'Home'
        ? 0
        : event.key === 'End'
          ? last
          : event.key === 'ArrowLeft'
            ? (active + last) % choices.length
            : event.key === 'ArrowRight'
              ? (active + 1) % choices.length
              : -1;
    if (next < 0) return;
    event.preventDefault();
    select(next);
    choices[next].focus();
  });
  const observer = new ResizeObserver(measure);
  observer.observe(track);
  measure();
  return {
    current: () => choices[active].dataset.mcpLifetime!,
    dispose: () => observer.disconnect(),
  };
}

function edit(summary?: TokenSummary) {
  const creating = !summary;
  const { overlay, close, request } = showDialog('editor');
  const form = overlay.querySelector('form')!;
  const subtitle = overlay.querySelector<HTMLElement>('[data-mcp-subtitle]')!;
  overlay.querySelector('h2')!.textContent = creating ? '新建令牌' : '编辑令牌权限';
  subtitle.textContent = creating
    ? '创建后会显示令牌明文，之后也可以在列表里重新查看。'
    : `「${summary.name}」继续使用原来的密钥与有效期。`;
  overlay.querySelector<HTMLElement>('[data-mcp-name-section]')!.hidden = !creating;
  const lifetimeSection = overlay.querySelector<HTMLElement>('.mcp-lifetime')!;
  lifetimeSection.hidden = !creating;
  const lifetime = creating ? bindLifetime(lifetimeSection) : undefined;
  request.addEventListener('abort', () => lifetime?.dispose(), { once: true });
  const name = overlay.querySelector<HTMLInputElement>('#mcp-token-name')!;
  const nameError = overlay.querySelector<HTMLElement>('[data-mcp-name-error]')!;
  const booksError = overlay.querySelector<HTMLElement>('[data-mcp-books-error]')!;
  const count = overlay.querySelector<HTMLElement>('.mcp-count')!;
  const save = overlay.querySelector<HTMLButtonElement>('[data-mcp-save]')!;
  const restrict = overlay.querySelector<HTMLElement>('[data-mcp-restrict]')!;
  const booksList = overlay.querySelector<HTMLElement>('.mcp-books')!;
  const switches = (key: string) =>
    overlay.querySelector<HTMLInputElement>(`[data-grant="${key}"]`)!;
  const read = switches('read');
  const write = switches('write');
  const restricted = switches('restricted');
  const cards = [...overlay.querySelectorAll<HTMLButtonElement>('[data-mcp-scope]')];
  const books = new Set(summary?.notes.notebook_ids ?? []);
  let scope = summary?.scope ?? 'read';
  let busy = false;
  let submitted = false;
  read.checked = summary?.notes.read ?? false;
  write.checked = summary?.notes.write ?? false;
  restricted.checked = summary ? summary.notes.notebook_ids !== null : false;

  function render() {
    const length = Array.from(name.value.trim()).length;
    const invalid = creating && (length === 0 || length > 64);
    count.textContent = `${length} / 64`;
    nameError.hidden = !submitted || !invalid;
    nameError.textContent = length
      ? '令牌名称不能超过 64 个字符'
      : '请输入令牌名称，不能只包含空白字符';
    if (submitted && invalid) name.setAttribute('aria-invalid', 'true');
    else name.removeAttribute('aria-invalid');
    restrict.hidden = !read.checked;
    booksList.hidden = !restricted.checked;
    booksError.hidden = !submitted || !read.checked || !restricted.checked || !!books.size;
    save.textContent = creating ? (busy ? '创建中…' : '创建令牌') : busy ? '保存中…' : '保存权限';
    save.disabled = busy || (creating && !length);
    for (const card of cards)
      card.setAttribute('aria-checked', String(card.dataset.mcpScope === scope));
  }

  for (const card of cards)
    card.addEventListener('click', () => {
      scope = card.dataset.mcpScope!;
      render();
    });
  name.addEventListener('input', render);
  read.addEventListener('change', () => {
    if (!read.checked) write.checked = false;
    render();
  });
  write.addEventListener('change', () => {
    if (write.checked) read.checked = true;
    render();
  });
  restricted.addEventListener('change', render);
  void notesRpc<{ id: number; title: string }[]>('owned_notebooks', {}, request).then(
    (available) => {
      if (request.aborted) return;
      const nodes = available.map((book) => {
        const item = document.createElement('button');
        item.type = 'button';
        item.className = 'note-book';
        item.textContent = book.title;
        item.setAttribute('aria-pressed', String(books.has(book.id)));
        item.addEventListener('click', () => {
          if (books.has(book.id)) books.delete(book.id);
          else books.add(book.id);
          item.setAttribute('aria-pressed', String(books.has(book.id)));
          render();
        });
        return item;
      });
      if (nodes.length) booksList.replaceChildren(...nodes);
      else booksList.querySelector('span')!.textContent = '还没有笔记本。';
    },
    () => {
      if (request.aborted) return;
      const text = booksList.querySelector('span')!;
      text.className = 'mcp-error';
      text.textContent = '笔记本加载失败。';
    },
  );
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    submitted = true;
    render();
    const length = Array.from(name.value.trim()).length;
    if (
      busy ||
      (creating && (!length || length > 64)) ||
      (read.checked && restricted.checked && !books.size)
    )
      return;
    const notes = {
      read: read.checked,
      write: read.checked && write.checked,
      notebook_ids: read.checked && restricted.checked ? [...books] : null,
    };
    busy = true;
    render();
    try {
      if (creating) {
        const created = await notesRpc<TokenCreated>(
          'create_mcp_token',
          {
            name: name.value.trim(),
            scope,
            lifetime: lifetime!.current(),
            notes,
          },
          signal,
        );
        void refresh();
        if (request.aborted) return;
        close();
        overlay.remove();
        showToken(created, created.plaintext, true);
      } else {
        await notesRpc('update_mcp_token_permissions', { id: summary.id, scope, notes }, signal);
        if (!request.aborted) close();
        showNoteToast('权限已更新，原令牌继续有效');
        void refresh();
      }
    } catch (error) {
      if (!signal.aborted)
        showNoteToast(editorFailure(creating ? '创建失败' : '保存失败', error), 'danger');
    } finally {
      busy = false;
      render();
    }
  });
  render();
  if (creating) name.focus();
}

function highlightStyles() {
  if (document.getElementById('ygg-highlight-css')) return;
  const link = document.createElement('link');
  link.id = 'ygg-highlight-css';
  link.rel = 'stylesheet';
  link.href = root.dataset.mcpHighlight!;
  document.head.append(link);
}

function splitTitle(title: string) {
  const index = title.indexOf('（');
  return index < 0
    ? [title, '']
    : [
        title.slice(0, index).trim(),
        title
          .slice(index + 1)
          .replace(/）+$/, '')
          .trim(),
      ];
}

async function copyFlash(text: string, label: string) {
  if (await writeClipboard(text)) showNoteToast(`已复制${label}`);
  else showNoteToast('复制失败，请手动选中复制', 'danger');
}

function showToken(summary: TokenSummary, token: string, created: boolean, initial?: Configs) {
  const { overlay, request } = showDialog('token');
  overlay.querySelector('h2')!.textContent = created ? '令牌已创建' : '接入配置';
  overlay.querySelector<HTMLElement>('.mcp-ok')!.hidden = !created;
  const expiry = summary.expires_at ? `${formatDate(summary.expires_at)} 到期` : '永不过期';
  overlay.querySelector('[data-mcp-subtitle]')!.textContent =
    `${summary.name} · ${summary.scope} · 笔记${notesDescription(summary.notes)} · ${expiry}`;
  const plain = overlay.querySelector<HTMLInputElement>('#mcp-plaintext')!;
  const mask = `ygg_${'•'.repeat(20)}${token.slice(-4)}`;
  const controls = (name: string) =>
    overlay.querySelector<HTMLButtonElement>(`[data-mcp-token="${name}"]`)!;
  const set = overlay.querySelector<HTMLElement>('.mcp-clients')!;
  const figure = overlay.querySelector<HTMLElement>('.mcp-snippet')!;
  const indicator = overlay.querySelector<HTMLElement>('[data-mcp-config-status]')!;
  const toggle = controls('toggle');
  let shown = false;
  let active = 0;
  let data: Configs | undefined;

  function render() {
    plain.value = shown ? token : mask;
    const text = shown ? '隐藏令牌' : '显示令牌';
    toggle.setAttribute('aria-label', text);
    toggle.parentElement!.querySelector('.tooltip')!.textContent = text;
    toggle.querySelector<HTMLElement>('[data-mcp-visibility="hide"]')!.hidden = !shown;
    toggle.querySelector<HTMLElement>('[data-mcp-visibility="show"]')!.hidden = shown;
    if (!data?.snippets[active]) return;
    for (const [index, button] of [...set.children].entries())
      button.setAttribute('aria-selected', String(index === active));
    const snippet = data.snippets[active];
    figure.querySelector('[data-mcp-config-path]')!.textContent = splitTitle(snippet.title)[1];
    figure.querySelector('code')!.innerHTML = shown
      ? snippet.html
      : snippet.html.split(token).join(mask);
  }

  function ready(value: Configs) {
    if (request.aborted) return;
    data = value;
    highlightStyles();
    const buttons = value.snippets.map((snippet, index) => {
      const button = document.createElement('button');
      button.type = 'button';
      button.setAttribute('role', 'tab');
      button.textContent = splitTitle(snippet.title)[0];
      button.addEventListener('click', () => {
        active = index;
        render();
      });
      return button;
    });
    set.replaceChildren(...buttons);
    set.hidden = !buttons.length;
    figure.hidden = !buttons.length;
    indicator.hidden = true;
    controls('copy-agent').disabled = !buttons.length;
    render();
  }
  async function load() {
    try {
      const value = await configs(summary.id, request);
      if (!value) throw new Error('这个令牌已失效，无法查看');
      ready(value);
    } catch (error) {
      if (!request.aborted) {
        indicator.className = 'mcp-error';
        indicator.setAttribute('role', 'alert');
        indicator.textContent = editorFailure('配置生成失败', error);
      }
    }
  }

  toggle.addEventListener('click', () => {
    shown = !shown;
    render();
  });
  controls('copy').addEventListener('click', () => void copyFlash(token, '令牌'));
  controls('copy-config').addEventListener('click', () => {
    const snippet = data?.snippets[active];
    if (snippet) void copyFlash(snippet.content, '配置');
  });
  controls('copy-agent').addEventListener('click', () => {
    const snippet = data?.snippets[active];
    if (snippet) void copyFlash(snippet.prompt, '接入指令，粘贴给 Agent 即可');
  });
  render();
  if (initial) ready(initial);
  else void load();
}

async function open(row: HTMLElement) {
  if (row.getAttribute('aria-busy') === 'true') return;
  row.setAttribute('aria-busy', 'true');
  const token = readSummary(row);
  try {
    const response = await configs(token.id, signal);
    if (response) showToken(token, response.plaintext, false, response);
    else showNoteToast('这个令牌已失效，无法查看', 'danger');
  } catch (error) {
    if (!signal.aborted) showNoteToast(editorFailure('读取令牌失败', error), 'danger');
  } finally {
    row.removeAttribute('aria-busy');
  }
}

function revoke(row: HTMLElement) {
  const token = readSummary(row);
  const { overlay, close } = showDialog('revoke');
  overlay.querySelector('[data-mcp-subtitle]')!.textContent =
    `使用「${token.name}」的客户端会立刻无法连接，吊销后不能恢复。`;
  overlay.querySelector('[data-mcp-revoke]')!.addEventListener(
    'click',
    async () => {
      close();
      try {
        await notesRpc('revoke_mcp_token', { id: token.id }, signal);
        showNoteToast(`已吊销「${token.name}」`);
        void refresh();
      } catch (error) {
        if (!signal.aborted) showNoteToast(editorFailure('吊销失败', error), 'danger');
      }
    },
    { once: true },
  );
}

function openMenu(trigger: HTMLButtonElement, last = false) {
  if (trigger.getAttribute('aria-expanded') === 'true') {
    menuClose?.();
    return;
  }
  menuClose?.();
  const panel = template('menu').content.firstElementChild!.cloneNode(true) as HTMLElement;
  if (trigger.closest('[data-inactive]'))
    for (const item of panel.querySelectorAll<HTMLElement>('[role="menuitem"]')) {
      item.setAttribute('aria-disabled', 'true');
      item.title = '令牌已失效';
    }
  menuClose = openFloatingMenu(
    trigger,
    panel,
    () => {
      menuClose = undefined;
    },
    last,
  );
}

root.addEventListener(
  'keydown',
  (event) => {
    const trigger = event.target;
    if (!(trigger instanceof HTMLButtonElement) || !trigger.hasAttribute('data-mcp-menu')) return;
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
    if (trigger.getAttribute('aria-expanded') === 'true') return;
    event.preventDefault();
    openMenu(trigger, event.key === 'ArrowUp');
  },
  { signal },
);
root.addEventListener(
  'click',
  (event) => {
    if (!(event.target instanceof Element)) return;
    const button = event.target.closest<HTMLButtonElement>('button');
    if (!button || button.disabled || button.getAttribute('aria-disabled') === 'true') return;
    if (button.hasAttribute('data-mcp-menu')) {
      openMenu(button);
      return;
    }
    if (button.hasAttribute('data-retry')) {
      void refresh();
      return;
    }
    const row = button.closest<HTMLElement>('[data-mcp-id]');
    if (button.getAttribute('role') === 'menuitem') menuClose?.(true);
    switch (button.dataset.mcpAction) {
      case 'create':
        edit();
        break;
      case 'copy-prompt':
        void copyPrompt(button);
        break;
      case 'open':
        if (row) void open(row);
        break;
      case 'edit':
        if (row) edit(readSummary(row));
        break;
      case 'revoke':
        if (row) revoke(row);
        break;
    }
  },
  { signal },
);

window.addEventListener(
  'pagehide',
  (event) => {
    refreshing?.abort();
    clearTimeout(copyFlashTimer);
    copying = false;
    menuClose?.();
    dismiss?.();
    if (!event.persisted) life.abort();
  },
  { signal },
);
window.addEventListener(
  'pageshow',
  (event) => {
    if (event.persisted) void refresh();
  },
  { signal },
);
mountList();
