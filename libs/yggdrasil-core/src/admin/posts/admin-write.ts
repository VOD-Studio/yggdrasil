import { assetUrl } from '@yggdrasil/shared';
import type { pickAssets } from '../../shared/assets/notes-asset-picker';
import { loadBrowserLibrary } from '../../shared/browser-library';
import { showNoteToast } from '../../shared/editor/notes-editor-settings';
import { notesRpc } from '../../shared/editor/notes-editor-state';
import {
  editorFailure,
  runEditorCode,
  uploadNoteEditorImage,
} from '../../shared/editor/notes-editor-transport';
import { openFloatingMenu } from '../shared/admin-floating-menu';
import { bindWriteCover } from './admin-write-cover';

type Status = 'draft' | 'published';
interface Draft {
  title: string;
  summary: string;
  slug: string;
  tags: string;
  cover_image: string;
  status: Status;
  content: string;
}
interface Initial {
  id: number | null;
  owner: number;
  published_at: string | null;
  updated_at: string | null;
  draft: Draft;
}
interface WriteResult {
  success: boolean;
  message: string;
  post_id?: number | null;
  slug?: string | null;
  updated_at?: string | null;
}
type Editor = ReturnType<typeof window.TiptapEditor.create> & { getMarkdown(): string };
type UploadEvent = Parameters<Parameters<typeof window.TiptapEditor.create>[1]['onUploadEvent']>[0];

const frame = document.querySelector<HTMLElement>('[data-write-frame]')!;
const leaveMessage =
  '还有未保存内容，或保存 / 上传尚未完成。确定离开？本地恢复副本不等于保存成功。';
const fields = ['title', 'summary', 'slug', 'tags', 'cover_image', 'status', 'content'] as const;
const delimiters = /[,，;；]/;
const splitTags = (input: string) =>
  input
    .split(delimiters)
    .map((tag) => tag.trim())
    .filter(Boolean);
const equal = (a: Draft, b: Draft) => fields.every((name) => a[name] === b[name]);
const groups = new Intl.NumberFormat('en-US');
const dateDisplay = new Intl.DateTimeFormat('sv-SE', {
  year: 'numeric',
  month: '2-digit',
  day: '2-digit',
});

mountFrame();

function mountFrame() {
  const form = frame.querySelector<HTMLElement>('[data-write-page]');
  if (form) {
    mountWriter(form);
    return;
  }
  const returnButton = frame.querySelector<HTMLButtonElement>('[data-write-shortcut]');
  returnButton?.addEventListener('click', () =>
    location.assign(returnButton.dataset.writeShortcut!),
  );
  const retry = frame.querySelector<HTMLButtonElement>('[data-write-retry]');
  const skeleton = frame.querySelector<HTMLTemplateElement>('[data-write-retry-skeleton]');
  retry?.addEventListener('click', async () => {
    const failure = frame.firstElementChild!;
    frame.replaceChildren(skeleton!.content.cloneNode(true));
    try {
      const response = await fetch(retry.dataset.writeRetry!, { cache: 'no-store' });
      if (!response.ok) throw new Error();
      frame.innerHTML = await response.text();
      mountFrame();
    } catch {
      frame.replaceChildren(failure);
    }
  });
}

function mountWriter(root: HTMLElement) {
  const query = <T extends HTMLElement>(selector: string) => root.querySelector<T>(selector)!;
  const data = <T extends HTMLElement>(name: string) => query<T>(`[data-write-${name}]`);
  const action = (name: string) => data<HTMLButtonElement>(`action="${name}"`);
  const input = <T extends HTMLInputElement | HTMLTextAreaElement>(name: string) =>
    query<T>(`#write-${name}`);
  const initial: Initial = JSON.parse(data<HTMLTemplateElement>('initial').content.textContent!);
  const controller = new AbortController();
  const { signal } = controller;
  const host = query('#tiptap-editor');
  const wrap = query('.write-editor-wrap');
  const drawer = query('#write-drawer');
  const title = input<HTMLTextAreaElement>('title');
  const slug = input<HTMLInputElement>('slug');
  const summary = input<HTMLTextAreaElement>('summary');
  const tagInput = input<HTMLInputElement>('tag-input');
  const retry = action('retry-save');
  const statusNode = data('status');
  const saveDraft = data<HTMLButtonElement>('save="draft"');
  const publish = data<HTMLButtonElement>('save="published"');
  const preview = data<HTMLAnchorElement>('preview');
  const starterNodes = [...root.querySelectorAll<HTMLElement>('[data-write-starters]')];
  const uploads = data('uploads');
  const errorTemplate = data<HTMLTemplateElement>('upload-error');
  const failures = new Map<string, HTMLElement>();

  let id = initial.id;
  let updatedAt = initial.updated_at;
  let publishedAt = initial.published_at;
  let draft = { ...initial.draft };
  let saved = { ...draft };
  let savedAt = '';
  let ready = false;
  let initializing = false;
  let saving = false;
  let deleting = false;
  let pickerActive = false;
  let pickerUploading = false;
  let permitLeave = false;
  let inFlight = 0;
  let uploadErrors = 0;
  let starterDismissed = false;
  let storageTimer = 0;
  let recovery: Draft | undefined;
  let failed: { message: string; status: Status } | undefined;
  let editor: Editor | undefined;
  let assetPicker: Promise<typeof pickAssets> | undefined;
  let menuClose: ((restore?: boolean) => void) | undefined;
  let previousTags: string | undefined;
  let previousLength = -1;
  let previousContent: string | undefined;

  const picker = () => {
    if (!assetPicker) {
      const url = assetUrl('/yggdrasil-core/yggdrasil-asset-picker.js');
      assetPicker = import(/* @vite-ignore */ url).then(
        (mod: { pickAssets: typeof pickAssets }) => mod.pickAssets,
        (error: unknown) => {
          assetPicker = undefined;
          throw error;
        },
      );
    }
    return assetPicker;
  };

  const cover = bindWriteCover(root, signal, picker, (value) => {
    draft.cover_image = value;
    changed();
  });

  const draftKey = () => `ygg.note-draft.${initial.owner}.post-${id ?? 'new'}`;
  const dirty = () => !equal(draft, saved);
  const busy = () => saving || deleting || inFlight > 0 || cover.uploading() || pickerUploading;

  function flush() {
    window.clearTimeout(storageTimer);
    if (recovery) return;
    try {
      if (dirty()) sessionStorage.setItem(draftKey(), JSON.stringify(draft));
      else sessionStorage.removeItem(draftKey());
      data('cache-failed').hidden = true;
    } catch {
      data('cache-failed').hidden = false;
    }
  }

  function changed() {
    render();
    window.clearTimeout(storageTimer);
    storageTimer = window.setTimeout(flush, 180);
  }

  try {
    const raw = sessionStorage.getItem(draftKey());
    const candidate: Draft | null = raw ? JSON.parse(raw) : null;
    if (
      candidate &&
      fields.every((key) => typeof candidate[key] === 'string') &&
      !equal(candidate, draft)
    ) {
      recovery = Object.fromEntries(fields.map((key) => [key, candidate[key]])) as unknown as Draft;
    }
  } catch {
    // 存储受限或有旧的损坏副本时仍可编辑正文。
  }

  function complete() {
    return Boolean(draft.title.trim() && draft.content.trim());
  }

  function canSave() {
    return ready && !saving && !deleting && !recovery && complete();
  }

  function render() {
    const published = saved.status === 'published';
    statusNode.hidden = Boolean(failed && !recovery);
    retry.hidden = !statusNode.hidden;
    if (failed) retry.title = failed.message;
    const label = recovery
      ? '等待选择'
      : saving
        ? '正在保存…'
        : dirty()
          ? '有未保存的修改'
          : id === null
            ? '尚未保存'
            : savedAt
              ? `已保存 · ${savedAt}`
              : '已保存';
    statusNode.dataset.tone = recovery || saving || dirty() ? 'clay' : 'muted';
    if (saving) statusNode.dataset.pulse = 'true';
    else delete statusNode.dataset.pulse;
    statusNode.querySelector('[role=status]')!.textContent = label;
    data('crumb').textContent = draft.title.trim() ? draft.title : id === null ? '新建' : '未命名';
    preview.hidden = id === null;
    preview.href = `/admin/preview/${encodeURIComponent(saved.slug)}`;
    saveDraft.hidden = published;
    data('more').hidden = !published;
    publish.textContent = published ? '更新' : '发布';
    saveDraft.disabled = publish.disabled = !canSave();
    for (const button of [saveDraft, publish]) {
      if (complete()) button.removeAttribute('title');
      else button.title = '填写标题和正文后才能保存';
    }
    action('trash').hidden = id === null;
    data('recovery').hidden = !recovery;
    title.readOnly = wrap.inert = Boolean(recovery);
    action('restore-local').disabled = !ready;
    const starters =
      id === null && ready && !recovery && !starterDismissed && !draft.content.trim();
    for (const node of starterNodes) node.hidden = !starters;
    if (starters) wrap.dataset.empty = 'true';
    else delete wrap.dataset.empty;
    const link = data('meta-slug');
    link.classList.toggle('write-meta-slug', Boolean(saved.slug));
    link.textContent = saved.slug ? `/post/${saved.slug}` : '保存后生成链接';
    data('meta-date').textContent =
      published && publishedAt
        ? `已发布于 ${dateDisplay.format(new Date(publishedAt)).replace(/-/g, '.')}`
        : '草稿 · 未发布';
    renderStats();
  }

  function renderStats() {
    if (previousTags !== draft.tags) {
      previousTags = draft.tags;
      const tags = splitTags(draft.tags);
      const meta = data('meta-tags');
      meta.hidden = tags.length === 0;
      meta.textContent = `${tags.length} 个标签`;
      tagInput.placeholder = tags.length === 0 ? '添加标签…' : '';
      for (const old of tagInput.parentElement!.querySelectorAll('.write-tag')) old.remove();
      const model = data<HTMLTemplateElement>('tag');
      for (const tag of tags) {
        const chip = model.content.firstElementChild!.cloneNode(true) as HTMLElement;
        chip.prepend(tag);
        const remove = chip.querySelector('button')!;
        remove.setAttribute('aria-label', `移除标签 ${tag}`);
        remove.dataset.removeTag = tag;
        tagInput.before(chip);
      }
    }
    const length = Array.from(draft.summary).length;
    if (previousLength !== length) {
      previousLength = length;
      data('summary-length').textContent = `${length} 字`;
    }
    if (previousContent !== draft.content) {
      previousContent = draft.content;
      let words = 0;
      for (const char of draft.content) {
        if (!/\p{White_Space}/u.test(char)) words++;
      }
      data('word-count').textContent =
        `${groups.format(words)} 字 · 约 ${Math.max(1, Math.floor(words / 300))} 分钟`;
    }
  }

  function recordUpload(event: UploadEvent) {
    inFlight = event.counts.uploading;
    uploadErrors = event.counts.error;
    failures.get(event.uploadId)?.remove();
    failures.delete(event.uploadId);
    if (event.kind !== 'error') return;
    const alert = errorTemplate.content.firstElementChild!.cloneNode(true) as HTMLElement;
    alert.firstElementChild!.textContent = `图片上传失败：${event.fileName} — ${event.errorMsg || '上传失败'}`;
    alert.querySelector('button')!.dataset.removeUpload = event.uploadId;
    failures.set(event.uploadId, alert);
    uploads.append(alert);
  }

  async function openImages() {
    if (pickerActive || !editor) return;
    pickerActive = true;
    try {
      const open = await picker();
      const picks = await open(
        root,
        signal,
        (pending) => {
          pickerUploading = pending;
        },
        '选择图片',
        true,
      );
      if (!signal.aborted && picks.length) editor.insertImagesFromLibrary(JSON.stringify(picks));
    } catch (error) {
      if (!signal.aborted) showNoteToast(editorFailure('打开素材库失败', error), 'danger');
    } finally {
      pickerActive = pickerUploading = false;
    }
  }

  async function connectEditor() {
    if (initializing) return;
    initializing = true;
    ready = false;
    data('library-error').hidden = data('editor-error').hidden = true;
    data('loading').hidden = false;
    try {
      await loadBrowserLibrary('tiptap');
    } catch {
      if (!signal.aborted) data('library-error').hidden = false;
      data('loading').hidden = true;
      initializing = false;
      return;
    }
    if (signal.aborted) return;
    try {
      editor?.destroy();
      const options = {
        placeholder: '开始写作，或输入 / 插入代码、图表、公式和图片',
        onUpdate(markdown: string) {
          if (!ready) return;
          draft.content = markdown;
          changed();
        },
        onReady() {},
        onUploadEvent: recordUpload,
        onImageUpload: (file: File) => uploadNoteEditorImage('/api/upload', file, signal),
        onRunCode: (options: Parameters<typeof runEditorCode>[0]) => runEditorCode(options, signal),
        onRenderMermaid: (source: string) =>
          notesRpc<string>('render_mermaid_preview', { source }, signal),
        checkRoundtrip: (original: string, roundtrip: string) =>
          notesRpc<boolean>('check_markdown_roundtrip', { original, roundtrip }, signal),
        onPickFromLibrary: openImages,
      };
      editor = window.TiptapEditor.create(host, options) as Editor;
      if (draft.content) await editor.setMarkdown(draft.content);
      if (signal.aborted) return;
      draft.content = saved.content = editor.getMarkdown();
      ready = true;
      changed();
    } catch {
      if (!signal.aborted) data('editor-error').hidden = false;
    } finally {
      data('loading').hidden = true;
      initializing = false;
    }
  }

  async function submit(status: Status) {
    if (!canSave() || !editor) return;
    const fail = (message: string) => {
      failed = { status, message };
      showNoteToast(message, 'danger');
      render();
    };
    if (inFlight) return fail(`有 ${inFlight} 张图片正在上传，请等待完成后再保存`);
    if (uploadErrors) return fail(`有 ${uploadErrors} 张图片上传失败，请移除或重试后再保存`);
    if (cover.uploading()) return fail('封面图正在上传，请等待完成后再保存');
    if (pickerUploading) return fail('图片正在上传，请等待完成后再保存');
    const sent = { ...draft, status };
    const body = editor.getMarkdown();
    if (!sent.title.trim()) return fail('标题不能为空');
    if (body.includes('](blob:') || body.includes('data-upload-state')) {
      return fail('检测到未完成上传的图片，请处理后保存');
    }
    if (!body.trim()) return fail('内容不能为空');
    const wasPublished = saved.status === 'published';
    const args = {
      title: sent.title.trim(),
      slug: sent.slug.trim() || null,
      summary: sent.summary.trim() || null,
      content_md: body,
      status,
      tags: splitTags(sent.tags),
      cover_image: sent.cover_image.trim() || null,
    };
    saving = true;
    failed = undefined;
    render();
    try {
      const result =
        id === null
          ? await notesRpc<WriteResult>('create_post', args, signal)
          : await notesRpc<WriteResult>(
              'update_post',
              {
                ...args,
                post_id: id,
                expected_updated_at: updatedAt,
              },
              signal,
            );
      if (signal.aborted) return;
      if (!result.success) return fail(result.message);
      const wasNew = id === null;
      updatedAt = result.updated_at ?? updatedAt;
      saved = { ...sent, content: body, slug: result.slug ?? sent.slug };
      if (draft.slug === sent.slug) slug.value = draft.slug = saved.slug;
      if (draft.content === sent.content) draft.content = body;
      draft.status = status;
      const now = new Date();
      if (status === 'published' && !publishedAt) publishedAt = now.toISOString();
      savedAt = [now.getHours(), now.getMinutes()].map((n) => String(n).padStart(2, '0')).join(':');
      if (!wasPublished && status === 'published') showNoteToast('已发布');
      if (wasPublished && status === 'draft') showNoteToast('已转为草稿');
      if (wasNew && result.post_id != null) {
        try {
          sessionStorage.removeItem(draftKey());
        } catch {
          // 保存已经完成，存储不可用时仍然更新当前页面地址。
        }
        id = result.post_id;
        const route = `/admin/write/${id}`;
        history.replaceState(history.state, '', route);
        const surface = document.querySelector<HTMLElement>('[data-vt-route]');
        if (surface) surface.dataset.vtRoute = route;
      }
      flush();
    } catch (error) {
      if (!signal.aborted) fail(editorFailure('保存失败', error));
    } finally {
      saving = false;
      if (!signal.aborted) render();
    }
  }

  async function moveToTrash() {
    if (id === null || saving || deleting) return;
    deleting = true;
    render();
    try {
      const result = await notesRpc<WriteResult>('delete_post', { post_id: id }, signal);
      if (!result.success) {
        showNoteToast(result.message, 'danger');
        return;
      }
      deleting = false;
      if (!allowLeave()) {
        showNoteToast('已移到回收站');
        return;
      }
      try {
        sessionStorage.setItem('ygg.admin-post-toast', '已移到回收站');
      } catch {
        showNoteToast('已移到回收站');
      }
      permitLeave = true;
      location.assign('/admin/posts');
    } catch (error) {
      if (!signal.aborted) showNoteToast(editorFailure('移到回收站失败', error), 'danger');
    } finally {
      deleting = false;
      if (!signal.aborted) render();
    }
  }

  function applyLocal() {
    if (!recovery || !ready || !editor) return;
    draft = recovery;
    recovery = undefined;
    title.value = draft.title;
    summary.value = draft.summary;
    slug.value = draft.slug;
    cover.set(draft.cover_image);
    void editor.setMarkdown(draft.content);
    changed();
  }

  function drawerOpen(open: boolean, motion = true) {
    drawer.hidden = !open;
    if (motion) drawer.dataset.enter = 'true';
    action('drawer').setAttribute('aria-pressed', String(open));
  }

  function menu(last = false) {
    if (menuClose) {
      menuClose();
      return;
    }
    const panel = data<HTMLTemplateElement>('menu').content.firstElementChild!.cloneNode(
      true,
    ) as HTMLElement;
    menuClose = openFloatingMenu(
      action('more'),
      panel,
      () => {
        menuClose = undefined;
      },
      last,
    );
  }

  function commitTag() {
    if (tagInput.value.trim()) {
      draft.tags = [...new Set([...splitTags(draft.tags), ...splitTags(tagInput.value)])].join(
        ', ',
      );
      changed();
    }
    tagInput.value = '';
  }

  function removeTag(tag: string) {
    draft.tags = splitTags(draft.tags)
      .filter((item) => item !== tag)
      .join(', ');
    changed();
  }

  function allowLeave() {
    flush();
    return (!dirty() && !busy()) || confirm(leaveMessage);
  }

  title.addEventListener(
    'input',
    () => {
      if (/[\n\r]/.test(title.value)) title.value = title.value.replace(/[\n\r]/g, '');
      draft.title = title.value;
      changed();
    },
    { signal },
  );
  title.addEventListener(
    'keydown',
    (event) => {
      if (event.key !== 'Enter' || event.isComposing) return;
      event.preventDefault();
      editor?.focus();
    },
    { signal },
  );
  for (const field of ['slug', 'summary'] as const) {
    const control = input(field);
    control.addEventListener(
      'input',
      () => {
        draft[field] = control.value;
        changed();
      },
      { signal },
    );
  }
  tagInput.addEventListener(
    'input',
    () => {
      if (delimiters.test(tagInput.value)) commitTag();
    },
    { signal },
  );
  tagInput.addEventListener('blur', commitTag, { signal });
  tagInput.addEventListener(
    'keydown',
    (event) => {
      if (event.isComposing) return;
      if (event.key === 'Enter') {
        event.preventDefault();
        commitTag();
      } else if (event.key === 'Backspace' && !tagInput.value) {
        const tags = splitTags(draft.tags);
        const last = tags[tags.length - 1];
        if (last) removeTag(last);
      }
    },
    { signal },
  );
  action('more').addEventListener(
    'keydown',
    (event) => {
      if (menuClose || !['ArrowDown', 'ArrowUp'].includes(event.key)) return;
      event.preventDefault();
      menu(event.key === 'ArrowUp');
    },
    { signal },
  );
  root.addEventListener(
    'click',
    (event) => {
      const button = (event.target as Element).closest<HTMLButtonElement>('button');
      if (!button) return;
      const { writeSave, writeAction, removeTag: tag, removeUpload } = button.dataset;
      if (tag !== undefined) removeTag(tag);
      if (removeUpload !== undefined) {
        editor?.removeUploadByUploadId(removeUpload);
        failures.get(removeUpload)?.remove();
        failures.delete(removeUpload);
      }
      if (writeSave === 'draft' || writeSave === 'published') void submit(writeSave);
      if (button.hasAttribute('data-write-starter') && editor) {
        starterDismissed = true;
        const markdown = button.querySelector('template')!.content.textContent ?? '';
        if (markdown) {
          draft.content = markdown;
          void editor.setMarkdown(markdown);
        }
        editor.focus();
        changed();
      }
      switch (writeAction) {
        case 'drawer':
          drawerOpen(drawer.hidden === true);
          break;
        case 'close-drawer':
          drawerOpen(false);
          break;
        case 'retry-save':
          if (failed) void submit(failed.status);
          break;
        case 'restore-local':
          applyLocal();
          break;
        case 'ignore-local':
          recovery = undefined;
          changed();
          break;
        case 'reload-editor':
          void connectEditor();
          break;
        case 'more':
          menu();
          break;
        case 'unpublish':
          menuClose?.(true);
          void submit('draft');
          break;
        case 'trash':
          void moveToTrash();
          break;
      }
    },
    { signal },
  );
  root.addEventListener(
    'keydown',
    (event) => {
      if (!(event.ctrlKey || event.metaKey) || event.key !== 's') return;
      event.preventDefault();
      void submit(saved.status);
    },
    { signal },
  );
  document.addEventListener(
    'click',
    (event) => {
      if (
        event.defaultPrevented ||
        event.button !== 0 ||
        event.ctrlKey ||
        event.metaKey ||
        event.altKey ||
        event.shiftKey
      )
        return;
      const anchor = (event.target as Element).closest<HTMLAnchorElement>('a[href]');
      if (!anchor || anchor.download || (anchor.target && anchor.target !== '_self')) return;
      const url = new URL(anchor.href);
      if (
        url.origin !== location.origin ||
        (url.pathname === location.pathname && url.search === location.search)
      )
        return;
      if (!allowLeave()) {
        event.preventDefault();
        event.stopImmediatePropagation();
        return;
      }
      permitLeave = true;
      window.setTimeout(() => {
        permitLeave = false;
      }, 1000);
    },
    { capture: true, signal },
  );
  window.addEventListener(
    'beforeunload',
    (event) => {
      flush();
      if (!permitLeave && (dirty() || busy())) {
        event.preventDefault();
        event.returnValue = '';
      }
    },
    { signal },
  );
  window.addEventListener(
    'pagehide',
    (event) => {
      flush();
      if (event.persisted) return;
      controller.abort();
      editor?.destroy();
    },
    { signal },
  );

  drawerOpen(matchMedia('(min-width: 1024px)').matches, false);
  render();
  void connectEditor();
}
