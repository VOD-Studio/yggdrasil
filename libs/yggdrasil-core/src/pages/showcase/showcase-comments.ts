import { loadBrowserLibrary } from '../../shared/browser-library';
import { relativeCommentTime } from '../../shared/comments/comment-storage';
import type { Fixture } from './showcase-controls';

const forms = '.comment-form';
const modeLabels: Record<string, string[]> = {
  'comment-list': ['仅已审核', '空列表', '多分支与孤儿容错'],
  'comment-section': ['仅已审核', '空列表'],
  'comment-item': ['展开回复与草稿', '身份与外链', '深层缩进与边界 (depth=20)'],
  'comment-card-shell': [
    '顶层评论 (depth=0)',
    '嵌套回复 (depth=1)',
    '深层嵌套 (depth=2)',
    '待审核 (muted)',
  ],
};

export function bindShowcaseComments(
  root: HTMLElement,
  slug: string,
  detail: boolean,
  fixture: Fixture,
  signal: AbortSignal,
) {
  const content = root.querySelector<HTMLElement>('.showcase-preview-instance') ?? root;
  const original = [...content.children]
    .filter((element) => element.tagName !== 'TEMPLATE')
    .map((element) => element.cloneNode(true) as HTMLElement);
  const drafts = new Map<HTMLElement, string>();
  let mounts = new AbortController();
  let reply: HTMLElement | undefined;
  let replyOwner: HTMLElement | undefined;
  let replyPanel: HTMLElement | undefined;
  let replyButton: HTMLButtonElement | undefined;
  let replyLabel = '';
  let replyController: AbortController | undefined;
  let replyText = '';

  function closeReply(remember = true) {
    if (remember && replyOwner) drafts.set(replyOwner, replyText);
    replyController?.abort();
    replyPanel?.remove();
    if (replyButton) {
      replyButton.textContent = '回复';
      replyButton.setAttribute('aria-expanded', 'false');
      replyButton.setAttribute('aria-label', replyLabel);
    }
    reply = undefined;
    replyOwner = undefined;
    replyPanel = undefined;
    replyButton = undefined;
    replyText = '';
  }

  function sync() {
    mounts.abort();
    mounts = new AbortController();
    for (const form of content.querySelectorAll<HTMLElement>(forms)) {
      if (form.classList.contains('is-reply')) {
        reply = form;
        replyPanel = form.closest<HTMLElement>('.comment-reply-form') ?? undefined;
        replyOwner = form.closest<HTMLElement>('.comment') ?? undefined;
        replyButton = replyOwner?.querySelector<HTMLButtonElement>('.comment-reply') ?? undefined;
        replyLabel = `回复 ${replyOwner?.querySelector('.comment-author')?.textContent?.trim()} 的评论`;
        replyController = new AbortController();
        form
          .querySelector<HTMLButtonElement>('.btn-ghost')
          ?.addEventListener('click', () => closeReply(), { signal: replyController.signal });
        bindForm(form, replyController.signal, drafts.get(replyOwner!) ?? '');
      } else {
        bindForm(form, mounts.signal, '');
      }
    }
  }

  function mode(name: string) {
    closeReply();
    drafts.clear();
    const index = modeLabels[slug]?.indexOf(name) ?? -1;
    const model = index !== -1 ? fixture(`mode-${index}`) : null;
    const next = model ?? document.createDocumentFragment();
    if (!model) next.append(...original.map((node) => node.cloneNode(true)));
    if (detail) content.replaceChildren(next);
    else {
      for (const node of [...content.children]) if (node.tagName !== 'TEMPLATE') node.remove();
      content.prepend(next);
    }
    sync();
  }

  function pending(
    form: HTMLElement,
    markdown: string,
    author: string,
    website: string | undefined,
    parent?: HTMLElement,
  ) {
    const scope = form.closest<HTMLElement>('.showcase-comment-demo') ?? content;
    let list = scope.querySelector<HTMLElement>('.comment-list');
    if (!list) {
      list = document.createElement('div');
      list.className = 'comment-list';
      const empty = scope.querySelector('.comment-empty');
      if (empty) empty.replaceWith(list);
      else form.after(list);
    }
    const entry = document.createElement('div');
    const child = Boolean(parent);
    entry.className = `comment${child ? ' is-child' : ''} is-pending`;
    if (parent?.classList.contains('is-child')) {
      const indent = Number(parent.style.getPropertyValue('--comment-indent'));
      entry.style.setProperty('--comment-indent', String(Math.min(indent + 1, 4)));
    }
    const avatar = document.createElement('span');
    avatar.className = 'comment-avatar avatar-initial';
    avatar.textContent = Array.from(author)[0]?.toUpperCase() ?? '?';
    const main = document.createElement('div');
    main.className = 'comment-main';
    const title = document.createElement('div');
    title.className = 'comment-head';
    const name =
      website && /^https?:\/\//i.test(website)
        ? document.createElement('a')
        : document.createElement('span');
    name.className = 'comment-author';
    name.textContent = author;
    if (name instanceof HTMLAnchorElement && website) {
      name.href = website;
      name.rel = 'nofollow noopener';
      name.target = '_blank';
    }
    const badge = document.createElement('span');
    badge.className = 'comment-badge is-pending';
    badge.title = '刚提交的评论只有你自己能看到，审核通过后对所有人显示。';
    badge.textContent = '审核中';
    const time = document.createElement('time');
    time.className = 'comment-time';
    time.dateTime = new Date().toISOString();
    time.title = time.dateTime;
    time.textContent = relativeCommentTime(time.dateTime);
    title.append(name, time, badge);
    const body = document.createElement('div');
    body.className = 'comment-body';
    for (const [index, line] of markdown.split('\n').entries()) {
      if (index > 0) body.append(document.createElement('br'));
      body.append(line);
    }
    main.append(title, body);
    entry.append(avatar, main);
    if (parent) {
      const depth = parent.classList.contains('is-child')
        ? Number(parent.style.getPropertyValue('--comment-indent')) + 1
        : 0;
      let next = parent.nextElementSibling as HTMLElement | null;
      while (
        next?.classList.contains('is-child') &&
        Number(next.style.getPropertyValue('--comment-indent')) + 1 > depth
      ) {
        next = next.nextElementSibling as HTMLElement | null;
      }
      list.insertBefore(entry, next);
    } else {
      list.append(entry);
    }
    const count = scope.querySelector('.comment-count');
    if (count) count.textContent = String(Number(count.textContent) + 1);
  }

  function bindForm(form: HTMLElement, life: AbortSignal, initial: string) {
    const host = form.querySelector<HTMLElement>('.comment-editor-mount');
    if (!host) return;
    let editor: ReturnType<Window['TiptapCommentEditor']['create']> | undefined;
    let loading = false;
    let text = initial;
    const buttons = [...form.querySelectorAll<HTMLButtonElement>('button')];
    const send = buttons.find((button) =>
      ['发表', '回复'].includes(button.textContent?.trim() ?? ''),
    );
    const author = form.querySelector<HTMLInputElement>('input[placeholder="昵称"]');
    const email = form.querySelector<HTMLInputElement>('input[type="email"]');
    const website = form.querySelector<HTMLInputElement>('input[type="url"]');
    function notice(message: string, success = false) {
      let row = form.querySelector<HTMLElement>('.comment-form-message');
      if (!row) {
        row = document.createElement('div');
        row.className = 'comment-form-message';
        row.setAttribute('aria-live', 'polite');
        form.prepend(row);
      }
      const alert = document.createElement('div');
      alert.className = 'alert form-alert';
      alert.dataset.tone = success ? 'success' : 'danger';
      alert.setAttribute('role', success ? 'status' : 'alert');
      const icon = document.querySelector<HTMLTemplateElement>(
        `[data-showcase-alert-icon="${success ? 0 : 1}"]`,
      );
      if (icon) alert.append(icon.content.cloneNode(true));
      const text = document.createElement('span');
      text.textContent = message;
      alert.append(text);
      row.replaceChildren(alert);
    }

    async function load() {
      if (editor || loading || life.aborted) return;
      loading = true;
      try {
        await loadBrowserLibrary('tiptap-comment');
        if (life.aborted) return;
        editor = window.TiptapCommentEditor.create(host!, {
          placeholder: form.classList.contains('is-reply') ? '写下你的回复…' : '写下你的想法…',
          onUpdate(markdown) {
            text = markdown;
            if (form === reply) replyText = markdown;
          },
          onImageUpload: async () => {
            throw new Error('图鉴仅演示文本评论');
          },
          onUploadEvent: () => {},
        });
        await editor.setMarkdown(initial);
        form.querySelector('.comment-editor-loading')?.remove();
        if (send) send.disabled = false;
      } catch {
        if (!life.aborted) notice('评论编辑器加载失败，请刷新页面重试');
      } finally {
        loading = false;
      }
    }
    life.addEventListener('abort', () => editor?.destroy(), { once: true });
    send?.addEventListener(
      'click',
      () => {
        if (!text.trim()) {
          notice('请填写评论内容');
          return;
        }
        if (!author?.value.trim() || !email?.value.trim()) {
          notice('请填写昵称和邮箱');
          return;
        }
        if (slug === 'comment-form' || slug === 'comment-section') {
          pending(
            form,
            text,
            author.value,
            website?.value,
            form === reply ? replyOwner : undefined,
          );
        }
        const message = '已加入本地演示列表，内容不会保存';
        if (form === reply) {
          if (replyOwner) drafts.delete(replyOwner);
          closeReply(false);
        } else {
          notice(message, true);
          text = '';
          void editor?.setMarkdown('');
        }
      },
      { signal: life },
    );
    if (detail || form === reply) void load();
    else {
      const observer = new IntersectionObserver((entries) => {
        if (!entries.some((entry) => entry.isIntersecting)) return;
        observer.disconnect();
        void load();
      });
      observer.observe(form);
      life.addEventListener('abort', () => observer.disconnect(), { once: true });
    }
  }

  content.addEventListener(
    'click',
    (event) => {
      const button = (event.target as HTMLElement).closest<HTMLButtonElement>('button');
      if (!button) return;
      if (button.classList.contains('showcase-comment-control')) {
        mode(button.textContent!.trim());
        return;
      }
      if (button.classList.contains('comment-reply')) {
        const article = button.closest<HTMLElement>('.comment');
        if (!article) return;
        const same = article === replyOwner;
        closeReply();
        if (same) return;
        replyLabel = button.getAttribute('aria-label') ?? '回复';
        replyButton = button;
        replyOwner = article;
        button.setAttribute('aria-expanded', 'true');
        button.textContent = '收起回复';
        if (slug === 'comment-card-shell') {
          const target = document.createElement('div');
          target.className = 'showcase-comment-target';
          const dot = document.createElement('span');
          dot.className = 'showcase-comment-target-dot';
          const label = document.createElement('span');
          label.textContent = 'children 插槽生效中：可挂载回复表单或快捷操作栏。';
          target.append(dot, label);
          button.after(target);
          replyPanel = target;
          return;
        }
        const form = fixture('form')?.firstElementChild as HTMLElement | undefined;
        if (!form) {
          closeReply(false);
          return;
        }
        button.setAttribute('aria-label', '收起回复');
        const wrapper = document.createElement('div');
        wrapper.className = 'comment-reply-form';
        const indent = Number(article.style.getPropertyValue('--comment-indent'));
        if (indent) form.style.marginLeft = `-${indent * 16}px`;
        wrapper.append(form);
        article.querySelector('.comment-main')?.append(wrapper);
        reply = form;
        replyPanel = wrapper;
        replyText = drafts.get(article) ?? '';
        replyController = new AbortController();
        form.querySelector('.btn-ghost')?.addEventListener('click', () => closeReply());
        bindForm(form, replyController.signal, replyText);
        return;
      }
      if (button.closest('.comment-order')) {
        for (const choice of button.parentElement!.querySelectorAll('button')) {
          choice.setAttribute('aria-pressed', String(choice === button));
          choice.classList.toggle('is-active', choice === button);
        }
        const list = content.querySelector('.comment-list');
        if (list) list.append(...[...list.children].reverse());
      }
    },
    { signal },
  );
  signal.addEventListener(
    'abort',
    () => {
      mounts.abort();
      closeReply(false);
    },
    { once: true },
  );
  sync();
}
