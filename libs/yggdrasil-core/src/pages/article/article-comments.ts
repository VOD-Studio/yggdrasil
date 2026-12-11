import {
  loadPending,
  type PendingComment,
  parseCommentJson,
  readAuthor,
  relativeCommentTime,
  removePending,
  saveAuthor,
  savePending,
} from '../../shared/comments/comment-storage';
import { avatar, type CommentDraft, mountCommentForm, type Viewer } from './article-comment-form';
import { appendPendingComment, mountCommentStickerMotion } from './article-sticker-media';

interface CommentRow {
  id: string;
  parent: string | null;
  created: string;
  element: HTMLElement;
}

interface ActiveReply {
  id: string;
  slot: HTMLElement;
  button: HTMLButtonElement;
  label: string;
  form: ReturnType<typeof mountCommentForm>;
}

function orderRows(rows: CommentRow[]): CommentRow[] {
  const ids = new Set(rows.map((row) => row.id));
  const families = new Map<string | null, CommentRow[]>();
  for (const row of rows) {
    const parent = row.parent && ids.has(row.parent) ? row.parent : null;
    const family = families.get(parent) ?? [];
    family.push(row);
    families.set(parent, family);
  }
  for (const family of families.values()) {
    family.sort((a, b) => (a.created < b.created ? -1 : a.created > b.created ? 1 : 0));
  }
  const order: CommentRow[] = [];
  function visit(parent: string | null) {
    for (const row of families.get(parent) ?? []) {
      order.push(row);
      visit(row.id);
    }
  }
  visit(null);
  return order;
}

declare global {
  interface Window {
    __initLightbox: (selectors: string | string[]) => void;
  }
}

function addStyles(url?: string) {
  if (!url) return;
  const href = new URL(url, location.href).href;
  const links = document.head.querySelectorAll<HTMLLinkElement>('link[rel="stylesheet"]');
  if ([...links].some((link) => link.href === href)) return;
  const link = document.createElement('link');
  link.rel = 'stylesheet';
  link.href = url;
  document.head.append(link);
}

export function initArticleComments(section: HTMLElement) {
  const post = section.dataset.postComments!;
  const count = section.querySelector<HTMLElement>('.comment-count')!;
  const slot = section.querySelector<HTMLElement>('[data-comment-list]')!;
  const list = document.createElement('div');
  list.className = 'comment-list';
  const templates = (name: string) =>
    section.querySelector<HTMLTemplateElement>(`[data-comment-${name}]`)!;
  const avatarError = templates('avatar-error');
  const lifetime = new AbortController();
  const { signal } = lifetime;
  const syncStickerMotion = mountCommentStickerMotion(list, signal);

  let viewer: Viewer | null = null;
  let approved = new Map<string, CommentRow>();
  let pending = loadPending(post);
  let total: number | undefined;
  let reply: ActiveReply | undefined;
  let refreshRequest: AbortController | undefined;
  let pendingTimer = 0;
  let polling = false;
  const drafts = new Map<string, CommentDraft>();
  const pendingNodes = new Map<string, CommentRow>();

  function createDraft(): CommentDraft {
    return { author: readAuthor(), content: '' };
  }

  function closeReply() {
    if (!reply) return;
    reply.form.dispose();
    reply.slot.hidden = true;
    reply.slot.classList.remove('comment-reply-form');
    reply.slot.replaceChildren();
    reply.button.setAttribute('aria-expanded', 'false');
    reply.button.setAttribute('aria-label', reply.label);
    reply.button.textContent = '回复';
    reply = undefined;
  }

  function pendingRow(comment: PendingComment): CommentRow {
    const old = pendingNodes.get(comment.id);
    if (old) {
      old.element.querySelector('time')!.textContent = relativeCommentTime(comment.created_at);
      return old;
    }
    const element = document.createElement('div');
    const depth = comment.parent_id ? comment.depth : 0;
    element.className = `comment${depth > 0 ? ' is-child' : ''} is-pending`;
    if (depth > 1) element.style.setProperty('--comment-indent', String(Math.min(depth, 5) - 1));
    const face = document.createElement('div');
    avatar(face, comment.author_name, comment.avatar_url, 'comment-avatar', avatarError);
    const main = document.createElement('div');
    main.className = 'comment-main';
    const head = document.createElement('div');
    head.className = 'comment-head';
    let author: HTMLElement;
    if (comment.author_url && /^https?:\/\//i.test(comment.author_url)) {
      const link = document.createElement('a');
      link.href = comment.author_url;
      link.rel = 'nofollow noopener';
      link.target = '_blank';
      author = link;
    } else {
      author = document.createElement('span');
    }
    author.className = 'comment-author';
    author.textContent = comment.author_name;
    const time = document.createElement('time');
    time.className = 'comment-time';
    time.dateTime = comment.created_at;
    time.title = comment.created_at;
    time.textContent = relativeCommentTime(comment.created_at);
    const badge = document.createElement('span');
    badge.className = 'comment-badge is-pending';
    badge.title = '刚提交的评论只有你自己能看到，审核通过后对所有人显示。';
    badge.textContent = '审核中';
    head.append(author, time, badge);
    const content = document.createElement('div');
    content.className = 'comment-body';
    appendPendingComment(content, comment.content_md);
    main.append(head, content);
    element.append(face.firstElementChild!, main);
    const row = { id: comment.id, parent: comment.parent_id, created: comment.created_at, element };
    pendingNodes.set(row.id, row);
    return row;
  }

  function renderList() {
    if (total === undefined) return;
    const rows = orderRows([...approved.values(), ...pending.map(pendingRow)]);
    count.textContent = String(total + pending.length);
    count.hidden = false;
    if (!rows.length) {
      list.replaceChildren();
      slot.replaceChildren(templates('empty').content.cloneNode(true));
      syncStickerMotion();
      return;
    }
    for (const [index, { element }] of rows.entries()) {
      const current = list.children[index] ?? null;
      if (current !== element) list.insertBefore(element, current);
    }
    while (list.children.length > rows.length) list.lastElementChild!.remove();
    if (slot.firstElementChild !== list) slot.replaceChildren(list);
    syncStickerMotion();
    window.__initLightbox?.('.comment-list .comment-body');
  }

  function avatarFallback(image: HTMLImageElement) {
    function replace() {
      const placeholder = avatarError.content.firstElementChild!.cloneNode(true) as HTMLElement;
      placeholder.classList.add('comment-avatar');
      placeholder.querySelector('svg')?.classList.add('avatar-placeholder-icon');
      placeholder.setAttribute('aria-label', image.alt);
      image.replaceWith(placeholder);
    }
    image.addEventListener('error', replace, { once: true, signal });
  }

  function removeApproved(ids: Set<string>) {
    if (!ids.size) return;
    for (const id of ids) pendingNodes.delete(id);
    pending = pending.filter(({ id }) => !ids.has(id));
    removePending(post, ids);
  }

  async function refresh() {
    refreshRequest?.abort();
    const request = new AbortController();
    refreshRequest = request;
    const timer = window.setTimeout(() => {
      if (total === undefined && !request.signal.aborted) {
        slot.replaceChildren(templates('loading').content.cloneNode(true));
      }
    }, 200);
    try {
      const response = await fetch(`/api/article/comments/${post}`, { signal: request.signal });
      if (!response.ok) throw new Error('读取评论失败');
      const wrapper = document.createElement('template');
      wrapper.innerHTML = await response.text();
      if (request.signal.aborted || signal.aborted) return;
      const body = wrapper.content.querySelector<HTMLTemplateElement>('[data-comment-response]');
      if (!body) throw new Error('评论列表响应异常');

      const next = new Map<string, CommentRow>();
      for (const element of body.content.querySelectorAll<HTMLElement>('[data-comment-id]')) {
        const id = element.dataset.commentId!;
        const old = approved.get(id);
        // 保留同一评论的 DOM，避免刷新列表时销毁正在编辑的回复。
        if (old) next.set(id, old);
        else {
          element.querySelectorAll<HTMLImageElement>('img.avatar-image').forEach(avatarFallback);
          next.set(id, {
            id,
            parent: element.dataset.parentId ?? null,
            created: element.querySelector('time')!.dateTime,
            element,
          });
        }
      }
      if (reply && !next.has(reply.id)) closeReply();
      approved = next;
      total = Number(body.dataset.count);
      removeApproved(new Set(pending.filter(({ id }) => approved.has(id)).map(({ id }) => id)));
      addStyles(body.dataset.highlight);
      addStyles(body.dataset.katex);
      renderList();
    } catch {
      if (!request.signal.aborted && !signal.aborted) {
        closeReply();
        total = undefined;
        count.hidden = true;
        slot.replaceChildren(templates('error').content.cloneNode(true));
      }
    } finally {
      clearTimeout(timer);
    }
  }

  function pollPending() {
    if (pendingTimer || polling || signal.aborted || !pending.length) return;
    polling = true;
    void (async () => {
      try {
        const ids = pending.map(({ id }) => id).filter((id) => /^\d+$/.test(id));
        const response = await fetch('/api/check_pending_status', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json', Accept: 'application/json' },
          body: `{"ids":[${ids.join(',')}]}`,
          signal,
        });
        if (!response.ok) return;
        const statuses = parseCommentJson<{ id: string; status: string }[]>(await response.text());
        const settled = new Set(
          statuses.filter(({ status }) => status !== 'pending').map(({ id }) => id),
        );
        if (settled.size) {
          removeApproved(settled);
          await refresh();
        }
      } catch {
        // 审核查询失败时保留本地占位，下一轮继续尝试。
      } finally {
        polling = false;
        if (pending.length && !signal.aborted) {
          pendingTimer = window.setTimeout(() => {
            pendingTimer = 0;
            pollPending();
          }, 30_000);
        }
      }
    })();
  }

  function makeForm(root: HTMLElement, parent: string | null, draft: CommentDraft) {
    return mountCommentForm(root, {
      post: Number(post),
      parent,
      draft,
      viewer,
      section,
      success(result, author, content) {
        if (author) saveAuthor(author);
        if (author && result.comment_id) {
          const now = new Date().toISOString().replace(/Z$/, '+00:00');
          const comment: PendingComment = {
            id: result.comment_id,
            parent_id: parent,
            depth: result.depth ?? 0,
            author_name: author.name,
            author_url: author.url.trim() ? author.url : null,
            avatar_url: result.avatar_url ?? '',
            content_md: content,
            created_at: now,
            stored_at: now,
          };
          savePending(post, comment);
          if (!pending.some(({ id }) => id === comment.id)) pending.push(comment);
          renderList();
          pollPending();
        }
        if (parent && reply?.id === parent) closeReply();
        void refresh();
      },
      cancel: closeReply,
    });
  }

  const top = makeForm(
    section.querySelector<HTMLElement>('[data-comment-form]')!,
    null,
    createDraft(),
  );
  list.addEventListener(
    'click',
    (event) => {
      if (!(event.target instanceof Element)) return;
      const button = event.target.closest<HTMLButtonElement>('.comment-reply');
      const row = button?.closest<HTMLElement>('[data-comment-id]');
      if (!button || !row) return;
      const id = row.dataset.commentId!;
      const wasOpen = reply?.id === id;
      closeReply();
      if (wasOpen) return;
      const slot = row.querySelector<HTMLElement>('[data-comment-reply-slot]')!;
      const root = templates('reply').content.firstElementChild!.cloneNode(true) as HTMLElement;
      const indent = Number(row.dataset.indent);
      if (indent) root.style.marginLeft = `-${indent * 16}px`;
      slot.append(root);
      slot.hidden = false;
      slot.classList.add('comment-reply-form');
      const draft = drafts.get(id) ?? createDraft();
      drafts.set(id, draft);
      const label = button.getAttribute('aria-label')!;
      button.setAttribute('aria-expanded', 'true');
      button.setAttribute('aria-label', '收起回复');
      button.textContent = '收起回复';
      reply = { id, slot, button, label, form: makeForm(root, id, draft) };
    },
    { signal },
  );

  void (async () => {
    try {
      const response = await fetch('/api/get_current_user', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', Accept: 'application/json' },
        body: '{}',
        signal,
      });
      if (!response.ok) return;
      const result: { user: Viewer | null } = await response.json();
      if (signal.aborted) return;
      viewer = result.user;
      top.setViewer(viewer);
      reply?.form.setViewer(viewer);
    } catch {
      // 会话探测失败时保留匿名表单。
    }
  })();
  void refresh();
  pollPending();
  window.addEventListener(
    'pagehide',
    (event) => {
      if (event.persisted) return;
      lifetime.abort();
      refreshRequest?.abort();
      clearTimeout(pendingTimer);
      top.dispose();
      closeReply();
    },
    { signal },
  );
}
