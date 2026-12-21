import { showNoteToast } from '../../shared/editor/notes-editor-settings';
import { notesRpc } from '../../shared/editor/notes-editor-state';
import { editorFailure } from '../../shared/editor/notes-editor-transport';

interface ReplyResult {
  success: boolean;
  message: string;
}
interface ModerationResult extends ReplyResult {
  updated_count: number;
}

const root = document.querySelector<HTMLElement>('[data-comment-admin]')!;
const tabs = root.querySelector<HTMLElement>('[data-comment-tabs]')!;
const thumb = tabs.querySelector<HTMLElement>('.segmented-thumb')!;
const choices = Array.from(tabs.querySelectorAll<HTMLButtonElement>('[data-status]'));
const selectAll = root.querySelector<HTMLInputElement>('[data-comment-select-all]')!;
const bar = root.querySelector<HTMLElement>('[data-comment-batch]')!;
const summary = root.querySelector<HTMLElement>('[data-comment-summary]')!;
const navCounts = document.querySelectorAll('.admin-nav-item[aria-current="page"] .admin-nav-count');
const selected = new Set<string>();
const life = new AbortController();
const { signal } = life;
const local = (type: string) => root.querySelector<HTMLTemplateElement>(`[data-comment-${type}]`)!;
let list = root.querySelector<HTMLElement>('[data-comment-rows]')!;
let page = Number(list.dataset.page);
let status = list.dataset.status ?? '';
let reading: AbortController | undefined;
let reply: HTMLFormElement | undefined;
let replyTrigger: HTMLButtonElement | undefined;
let replyingTo = '';
let busy = false;

function rows() {
  return [...list.querySelectorAll<HTMLElement>('[data-comment-id]')];
}

function drawSelection() {
  const items = rows();
  selectAll.parentElement!.hidden = !items.length;
  selectAll.checked =
    items.length > 0 && items.every((row) => selected.has(row.dataset.commentId!));
  for (const row of items) {
    const checked = selected.has(row.dataset.commentId!);
    row.querySelector<HTMLInputElement>('[data-comment-select]')!.checked = checked;
    if (checked) row.dataset.selected = 'true';
    else delete row.dataset.selected;
    for (const button of row.querySelectorAll<HTMLButtonElement>('.admin-comment-actions button'))
      button.disabled = busy;
  }
  bar.hidden = !selected.size;
  bar.querySelector('.batch-bar-count')!.textContent = `已选 ${selected.size} 条`;
  for (const button of bar.querySelectorAll<HTMLButtonElement>('[data-comment-bulk]')) {
    const action = button.dataset.commentBulk;
    button.hidden =
      status === 'trash' ? action !== 'restore' : action === status || action === 'restore';
    button.disabled = busy;
  }
}

const datePart = (value: number) => String(value).padStart(2, '0');
function localDates() {
  for (const time of list.querySelectorAll('time')) {
    const date = new Date(time.dateTime);
    time.textContent = `${date.getFullYear()}-${datePart(date.getMonth() + 1)}-${datePart(date.getDate())} ${datePart(date.getHours())}:${datePart(date.getMinutes())}`;
  }
}

function measureThumb() {
  const button = choices.find((choice) => choice.dataset.status === status);
  if (!button?.offsetWidth) {
    thumb.style.opacity = '0';
    delete tabs.dataset.ready;
    return;
  }
  thumb.style.transform = `translate(${button.offsetLeft}px, ${button.offsetTop}px)`;
  thumb.style.width = `${button.offsetWidth}px`;
  thumb.style.height = `${button.offsetHeight}px`;
  thumb.style.opacity = '1';
  tabs.dataset.ready = 'true';
}

function drawTabs() {
  for (const [index, choice] of choices.entries()) {
    const active = choice.dataset.status === status;
    choice.tabIndex = active || (!status && !index) ? 0 : -1;
    choice.setAttribute('aria-selected', String(active));
    if (active) choice.dataset.active = 'true';
    else delete choice.dataset.active;
  }
  measureThumb();
}

function closeReply() {
  reply?.remove();
  replyTrigger?.setAttribute('aria-expanded', 'false');
  replyingTo = '';
  reply = undefined;
  replyTrigger = undefined;
}

async function load() {
  reading?.abort();
  const request = new AbortController();
  reading = request;
  const panel = list.querySelector('.admin-comment-list');
  panel?.setAttribute('aria-busy', 'true');
  if (!rows().length && Number(list.dataset[status] ?? 0))
    list.replaceChildren(local('skeleton').content.cloneNode(true));
  const params = new URLSearchParams({ page: String(page) });
  if (status) params.set('status', status);
  try {
    const response = await fetch(`/admin/fragments/comments?${params}`, { signal: request.signal });
    if (!response.ok || response.redirected) throw new Error('评论列表加载失败');
    const fragment = document.createElement('template');
    fragment.innerHTML = await response.text();
    const next = fragment.content.querySelector<HTMLElement>('[data-comment-rows]');
    if (!next) throw new Error('评论列表响应无效');
    if (request.signal.aborted) return;
    if (reply) {
      const row = next.querySelector<HTMLElement>(`[data-comment-id="${replyingTo}"]`);
      const trigger = row?.querySelector<HTMLButtonElement>('[data-comment-action="reply"]');
      if (row && trigger) {
        replyTrigger = trigger;
        trigger.setAttribute('aria-expanded', 'true');
        row.querySelector('.admin-comment-body')!.append(reply);
      } else closeReply();
    }
    list.replaceWith(next);
    list = next;
    status = list.dataset.status!;
    page = Number(list.dataset.page);
    if (list.dataset.failed === 'false') {
      summary.textContent =
        list.querySelector<HTMLTemplateElement>('[data-comment-info]')!.content.textContent;
      for (const choice of choices) {
        const count = choice.querySelector<HTMLElement>('.segmented-count')!;
        count.textContent = list.dataset[choice.dataset.status!]!;
        count.hidden = false;
      }
      // 侧栏和移动端抽屉优先显示待审数，清零后只计已通过的评论。
      const { pending, approved } = list.dataset;
      const hasPending = Number(pending) > 0;
      for (const badge of navCounts) {
        badge.textContent = hasPending ? `${pending} 待审` : approved!;
        badge.classList.toggle('admin-nav-count-alert', hasPending);
      }
    }
    drawTabs();
    localDates();
    drawSelection();
  } catch {
    if (!request.signal.aborted) {
      closeReply();
      list.replaceChildren(local('error').content.cloneNode(true));
      drawSelection();
    }
  } finally {
    panel?.removeAttribute('aria-busy');
    if (reading === request) reading = undefined;
  }
}

function selectTab(next: string) {
  if (next === status) return;
  status = next;
  page = 1;
  closeReply();
  selected.clear();
  drawSelection();
  drawTabs();
  void load();
}

for (const choice of choices)
  choice.addEventListener('click', () => selectTab(choice.dataset.status!), { signal });
tabs.addEventListener(
  'keydown',
  (event) => {
    const current = Math.max(
      0,
      choices.findIndex((choice) => choice.dataset.status === status),
    );
    const last = choices.length - 1;
    const next =
      event.key === 'Home'
        ? 0
        : event.key === 'End'
          ? last
          : event.key === 'ArrowLeft'
            ? (current + last) % choices.length
            : event.key === 'ArrowRight'
              ? (current + 1) % choices.length
              : -1;
    if (next < 0) return;
    event.preventDefault();
    choices[next].focus();
    selectTab(choices[next].dataset.status!);
  },
  { signal },
);
const observer = new ResizeObserver(measureThumb);
observer.observe(tabs);
signal.addEventListener('abort', () => observer.disconnect(), { once: true });

function refresh() {
  selected.clear();
  drawSelection();
  void load();
}

async function moderate(ids: string[], action: string) {
  if (busy || !ids.length || ids.some((id) => !/^-?\d+$/.test(id))) return;
  busy = true;
  drawSelection();
  try {
    // 使用服务端下发的十进制字串，避免 JSON 的 64 位评论 ID 被浮点取整。
    const argument =
      action === 'restore'
        ? `{"ids":[${ids.join(',')}]}`
        : `{"ids":[${ids.join(',')}],"status":${JSON.stringify(action)}}`;
    const result = await notesRpc<ModerationResult>(
      action === 'restore' ? 'restore_comments' : 'batch_update_comment_status',
      argument,
      signal,
    );
    if (!result.success) {
      showNoteToast(result.message, 'danger');
      return;
    }
    const count = result.updated_count;
    showNoteToast(
      action === 'approved'
        ? `已通过 ${count} 条评论`
        : action === 'spam'
          ? `已把 ${count} 条标为垃圾`
          : action === 'trash'
            ? `已把 ${count} 条移到回收站`
            : result.message,
    );
    refresh();
  } catch (error) {
    if (!signal.aborted) showNoteToast(editorFailure('操作失败', error), 'danger');
  } finally {
    busy = false;
    drawSelection();
  }
}

function openReply(row: HTMLElement, trigger: HTMLButtonElement) {
  const id = row.dataset.commentId!;
  const wasOpen = replyingTo === id;
  closeReply();
  if (wasOpen) return;
  const form = local('reply').content.firstElementChild!.cloneNode(true) as HTMLFormElement;
  const textarea = form.querySelector('textarea')!;
  const send = form.querySelector('button')!;
  const author = row.dataset.commentAuthor!;
  textarea.setAttribute('aria-label', `回复 ${author}`);
  textarea.placeholder = `回复 ${author}…（⌘↵ 发送）`;
  reply = form;
  replyTrigger = trigger;
  replyingTo = id;
  trigger.setAttribute('aria-expanded', 'true');
  row.querySelector('.admin-comment-body')!.append(form);
  textarea.focus();
  let composing = false;
  let sending = false;
  const update = () => {
    send.disabled = sending || !textarea.value.trim();
  };
  textarea.addEventListener('input', update);
  textarea.addEventListener('compositionstart', () => {
    composing = true;
  });
  textarea.addEventListener('compositionend', () => {
    composing = false;
  });
  textarea.addEventListener('keydown', (event) => {
    if (composing || event.isComposing || event.keyCode === 229 || event.key === 'Process') return;
    if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
      event.preventDefault();
      form.requestSubmit();
    }
  });
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    if (send.disabled || sending || !/^-?\d+$/.test(id)) return;
    const values = {
      post_id: Number(row.dataset.commentPost),
      author_name: '',
      author_email: '',
      author_url: null,
      content_md: textarea.value.trim(),
      honeypot: '',
    };
    sending = true;
    update();
    try {
      const args = `{"parent_id":${id},${JSON.stringify(values).slice(1)}`;
      const result = await notesRpc<ReplyResult>('create_comment', args, signal);
      if (result.success) {
        showNoteToast('回复已发表');
        if (reply === form) closeReply();
        refresh();
      } else showNoteToast(result.message, 'danger');
    } catch (error) {
      if (!signal.aborted) showNoteToast(editorFailure('回复失败', error), 'danger');
    } finally {
      sending = false;
      update();
    }
  });
}

root.addEventListener(
  'change',
  (event) => {
    const input = event.target;
    if (!(input instanceof HTMLInputElement) || input.type !== 'checkbox') return;
    const items = input === selectAll ? rows() : [input.closest<HTMLElement>('[data-comment-id]')!];
    for (const row of items) {
      const id = row.dataset.commentId!;
      if (input.checked) selected.add(id);
      else selected.delete(id);
    }
    drawSelection();
  },
  { signal },
);

root.addEventListener(
  'click',
  (event) => {
    if (!(event.target instanceof Element)) return;
    const button = event.target.closest<HTMLButtonElement>('button');
    if (!button || button.disabled) return;
    if (button.hasAttribute('data-retry')) {
      void load();
      return;
    }
    if (button.dataset.commentBulk) {
      void moderate([...selected], button.dataset.commentBulk);
      return;
    }
    const action = button.dataset.commentAction;
    if (!action) return;
    if (action === 'previous' || action === 'next') {
      page += action === 'next' ? 1 : -1;
      void load();
      return;
    }
    if (action === 'clear') {
      selected.clear();
      drawSelection();
      return;
    }
    const row = button.closest<HTMLElement>('[data-comment-id]');
    if (!row) return;
    if (action === 'reply') openReply(row, button);
    else void moderate([row.dataset.commentId!], action);
  },
  { signal },
);

window.addEventListener(
  'pagehide',
  (event) => {
    reading?.abort();
    closeReply();
    if (!event.persisted) life.abort();
  },
  { signal },
);
window.addEventListener(
  'pageshow',
  (event) => {
    if (event.persisted) void load();
  },
  { signal },
);

localDates();
drawTabs();
drawSelection();
