import { loadBrowserLibrary } from '../../shared/browser-library';
import {
  type AuthorInfo,
  commentJson,
  parseCommentJson,
} from '../../shared/comments/comment-storage';
import { mountStickerPicker } from './article-sticker-picker';

export interface Viewer {
  username: string;
  display_name: string | null;
  avatar_url: string | null;
}

export interface CommentReply {
  success: boolean;
  message: string;
  comment_id: string | null;
  avatar_url: string | null;
  depth: number | null;
}

interface Notice {
  message: string;
  kind: 'success' | 'error';
}

export interface CommentDraft {
  author: AuthorInfo;
  content: string;
  notice?: Notice;
}

interface UploadEvent {
  kind: 'error' | 'success' | 'removed';
  errorMsg?: string;
  counts: { uploading: number; error: number };
}

interface Editor {
  setMarkdown(source: string): Promise<void>;
  insertUploading(file: File): void;
  rememberStickerSelection(): void;
  insertSticker(src: string, alt: string): boolean;
  destroy(): void;
}

declare global {
  interface Window {
    TiptapCommentEditor: {
      create(
        host: HTMLElement,
        options: {
          placeholder: string;
          onUpdate(markdown: string): void;
          onImageUpload(file: File): Promise<string>;
          onUploadEvent(event: UploadEvent): void;
        },
      ): Editor;
    };
  }
}

interface Options {
  post: number;
  parent: string | null;
  draft: CommentDraft;
  viewer: Viewer | null;
  section: HTMLElement;
  success(reply: CommentReply, author: AuthorInfo | null, content: string): void;
  cancel(): void;
}

export function avatar(
  container: Element,
  name: string,
  url: string | null,
  className: string,
  fallback: HTMLTemplateElement,
) {
  if (!url?.trim()) {
    const initial = document.createElement('span');
    initial.className = `${className} avatar-initial`;
    initial.textContent = [...name][0]?.toUpperCase() ?? '?';
    container.replaceChildren(initial);
    return;
  }
  const image = document.createElement('img');
  image.className = `${className} avatar-image`;
  image.alt = `${name} 的头像`;
  image.loading = 'lazy';
  image.decoding = 'async';
  image.addEventListener(
    'error',
    () => {
      const placeholder = fallback.content.firstElementChild!.cloneNode(true) as HTMLElement;
      placeholder.classList.add(className);
      placeholder.setAttribute('aria-label', image.alt);
      placeholder.querySelector('svg')?.classList.add('avatar-placeholder-icon');
      image.replaceWith(placeholder);
    },
    { once: true },
  );
  image.src = url;
  container.replaceChildren(image);
}

export function mountCommentForm(root: HTMLElement, options: Options) {
  const lifetime = new AbortController();
  const { signal } = lifetime;
  const { post, parent, draft, section } = options;
  const editorHost = root.querySelector<HTMLElement>('.comment-editor-mount')!;
  const loading = root.querySelector<HTMLElement>('.comment-editor-loading')!;
  const failed = root.querySelector<HTMLElement>('[data-comment-library-error]')!;
  const message = root.querySelector<HTMLElement>('[data-comment-message]')!;
  const hint = root.querySelector<HTMLElement>('[data-comment-hint]')!;
  const uploading = root.querySelector<HTMLElement>('[data-comment-uploading]')!;
  const guests = root.querySelector<HTMLElement>('.comment-fields')!;
  const identity = root.querySelector<HTMLElement>('[data-comment-identity]')!;
  const name = root.querySelector<HTMLInputElement>('[data-comment-name]')!;
  const email = root.querySelector<HTMLInputElement>('[data-comment-email]')!;
  const url = root.querySelector<HTMLInputElement>('[data-comment-url]')!;
  const trap = root.querySelector<HTMLTextAreaElement>('[data-comment-trap]')!;
  const picker = root.querySelector<HTMLInputElement>('[data-comment-images]')!;
  const submitButton = root.querySelector<HTMLButtonElement>('[data-comment-submit]')!;
  const spinner = submitButton.querySelector<HTMLElement>('.btn-spinner')!;

  let viewer = options.viewer;
  let editor: Editor | undefined;
  let loadingEditor: Promise<void> | undefined;
  let submitting = false;
  let uploads = { uploading: 0, error: 0 };

  for (const [input, value] of [
    [name, draft.author.name],
    [email, draft.author.email],
    [url, draft.author.url],
  ] as const) {
    input.value = value;
    if (parent) input.id = input.id.replace(/-reply$/, `-${parent}`);
  }
  if (parent) {
    const label = root.querySelector<HTMLLabelElement>('label[for]')!;
    picker.id = picker.id.replace(/-reply$/, `-${parent}`);
    label.htmlFor = picker.id;
    const stickerPanel = root.querySelector<HTMLElement>('[data-comment-sticker-picker]')!;
    stickerPanel.id = stickerPanel.id.replace(/-reply$/, `-${parent}`);
    root
      .querySelector('[data-comment-sticker-trigger]')!
      .setAttribute('popovertarget', stickerPanel.id);
  }
  const stickerTrigger = mountStickerPicker(
    root,
    signal,
    () => editor?.rememberStickerSelection(),
    async (src, alt) => {
      await load();
      if (signal.aborted || submitting) return false;
      if (editor?.insertSticker(src, alt)) return true;
      showNotice({ kind: 'error', message: '无法在当前位置插入表情，请重试' });
      return false;
    },
  );

  function setViewer(next: Viewer | null) {
    viewer = next;
    guests.hidden = !!viewer;
    identity.hidden = !viewer;
    if (viewer) {
      const label = viewer.display_name ?? viewer.username;
      identity.querySelector('[data-comment-identity-name]')!.textContent = label;
      avatar(
        identity.querySelector('[data-comment-identity-avatar]')!,
        label,
        viewer.avatar_url,
        'comment-identity-avatar',
        section.querySelector<HTMLTemplateElement>('[data-comment-avatar-error]')!,
      );
    }
    renderBusy();
  }

  function showNotice(next?: Notice) {
    draft.notice = next;
    message.hidden = !next;
    message.replaceChildren();
    if (!next) return;
    const template = section.querySelector<HTMLTemplateElement>(
      `[data-comment-form-${next.kind}]`,
    )!;
    const content = template.content.cloneNode(true) as DocumentFragment;
    content.querySelector('.form-alert > span')!.textContent = next.message;
    message.append(content);
  }

  function renderBusy() {
    submitButton.disabled = !editor || submitting || uploads.uploading > 0 || uploads.error > 0;
    if (submitting) submitButton.setAttribute('aria-busy', 'true');
    else submitButton.removeAttribute('aria-busy');
    stickerTrigger.disabled = submitting;
    for (const field of [name, email, url]) field.disabled = submitting;
    spinner.hidden = !submitting;
    uploading.hidden = !uploads.uploading;
    hint.hidden = !!viewer || !!uploads.uploading;
  }

  async function upload(file: File): Promise<string> {
    uploads.uploading += 1;
    renderBusy();
    const data = new FormData();
    data.set('image', file);
    const reply = await fetch('/api/comments/upload', { method: 'POST', body: data, signal });
    const body = await reply.json().catch(() => null);
    if (!reply.ok || !body?.success) {
      throw new Error(body?.error ?? `上传失败（HTTP ${reply.status}）`);
    }
    if (!body.url) throw new Error('上传成功但未返回图片地址');
    return body.url;
  }

  function updateUploads(event: UploadEvent) {
    uploads = event.counts;
    if (signal.aborted) return;
    renderBusy();
    if (event.kind === 'error') {
      showNotice({ message: `图片上传失败：${event.errorMsg ?? '上传失败'}`, kind: 'error' });
    } else if (draft.notice?.message.startsWith('图片上传失败')) {
      showNotice();
    }
  }

  async function mountEditor() {
    failed.hidden = true;
    loading.hidden = false;
    try {
      await loadBrowserLibrary('tiptap-comment');
    } catch {
      if (!signal.aborted) failed.hidden = false;
      return;
    }
    if (signal.aborted) return;
    try {
      editor = window.TiptapCommentEditor.create(editorHost, {
        placeholder: parent ? '写下你的回复…' : '写下你的想法…',
        onUpdate(markdown) {
          draft.content = markdown;
        },
        onImageUpload: upload,
        onUploadEvent: updateUploads,
      });
      if (draft.content) await editor.setMarkdown(draft.content);
      loading.hidden = true;
      renderBusy();
    } catch {
      showNotice({ message: '评论编辑器加载失败，请刷新页面重试', kind: 'error' });
    }
  }

  function load() {
    if (editor || signal.aborted) return Promise.resolve();
    loadingEditor ??= mountEditor().finally(() => {
      loadingEditor = undefined;
    });
    return loadingEditor;
  }

  async function submit() {
    if (!editor || submitting) return;
    let error: string | undefined;
    const content = draft.content;
    const author = viewer ? null : { name: name.value, email: email.value, url: url.value };
    if (uploads.uploading) error = `有 ${uploads.uploading} 张图片正在上传，请等待完成后再发表`;
    else if (uploads.error) error = `有 ${uploads.error} 张图片上传失败，请重试或移除后再发表`;
    else if (content.includes('](blob:')) error = '检测到未完成上传的图片，请处理后再发表';
    else if (!content.trim()) error = '请填写评论内容';
    else if (author && (!author.name.trim() || !author.email.trim())) error = '请填写昵称和邮箱';
    if (trap.value) return;
    if (error) {
      showNotice({ message: error, kind: 'error' });
      return;
    }
    submitting = true;
    showNotice();
    renderBusy();
    try {
      const response = await fetch('/api/create_comment', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', Accept: 'application/json' },
        body: commentJson({
          post_id: post,
          parent_id: parent,
          author_name: author?.name ?? '',
          author_email: author?.email ?? '',
          author_url: author?.url.trim() ? author.url : null,
          content_md: content,
          honeypot: trap.value,
        }),
        signal,
      });
      if (!response.ok) throw new Error('评论提交失败');
      const reply = parseCommentJson<CommentReply>(await response.text());
      if (signal.aborted) return;
      if (reply.success) {
        draft.content = '';
        await editor.setMarkdown('');
        showNotice({ message: reply.message, kind: 'success' });
        options.success(reply, author, content);
      } else {
        showNotice({ message: reply.message, kind: 'error' });
      }
    } catch {
      if (!signal.aborted) showNotice({ message: '提交失败，请稍后重试', kind: 'error' });
    } finally {
      submitting = false;
      if (!signal.aborted) renderBusy();
    }
  }

  root.addEventListener('focusin', () => void load(), { signal });
  root.addEventListener('pointerdown', () => void load(), { signal });
  root.addEventListener(
    'keydown',
    (event) => {
      if (
        !event.isComposing &&
        event.keyCode !== 229 &&
        !(
          event.target instanceof Element && event.target.closest('[data-comment-sticker-picker]')
        ) &&
        (event.ctrlKey || event.metaKey) &&
        event.key === 'Enter'
      ) {
        event.preventDefault();
        void submit();
      }
    },
    { signal },
  );
  submitButton.addEventListener('click', () => void submit(), { signal });
  root
    .querySelector('[data-comment-cancel]')
    ?.addEventListener('click', options.cancel, { signal });
  failed.querySelector('button')!.addEventListener('click', () => void load(), { signal });
  picker.addEventListener(
    'change',
    async () => {
      const files = [...(picker.files ?? [])];
      picker.value = '';
      await load();
      if (!signal.aborted) for (const file of files) editor?.insertUploading(file);
    },
    { signal },
  );

  const observer = parent
    ? undefined
    : new IntersectionObserver(
        (entries) => {
          if (entries.some((entry) => entry.isIntersecting)) {
            observer?.disconnect();
            void load();
          }
        },
        { rootMargin: '300px' },
      );
  observer?.observe(root);
  if (parent) void load();
  showNotice(draft.notice);
  setViewer(viewer);

  return {
    setViewer,
    dispose() {
      draft.author = { name: name.value, email: email.value, url: url.value };
      lifetime.abort();
      observer?.disconnect();
      editor?.destroy();
      editor = undefined;
    },
  };
}
