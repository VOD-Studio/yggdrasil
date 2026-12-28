/** 前台和后台笔记编辑器共用的保存、恢复与会话副本。 */

import { formatActionError } from '../net/fragment';

export type NoteKind = 'moment' | 'topic';
export type NoteAction =
  | 'publish'
  | 'unpublish'
  | 'include_knowledge'
  | 'exclude_knowledge'
  | 'trash'
  | 'restore';

export interface NoteDraft {
  id: number | null;
  expected_version: number | null;
  kind: NoteKind;
  title: string;
  content_md: string;
  tags: string[];
  notebook_ids: number[];
}

export interface SavedNote {
  id: number;
  version: number;
  kind: NoteKind;
  title: string;
  content_md: string;
  content_html: string;
  tags: string[];
  notebook_ids: number[];
  slug: string;
  summary: string;
  created_at: string;
  updated_at: string;
  published_version: number | null;
  knowledge_version: number | null;
  deleted_at: string | null;
}

const blank: NoteDraft = {
  id: null,
  expected_version: null,
  kind: 'moment',
  title: '',
  content_md: '',
  tags: [],
  notebook_ids: [],
};

export function draftFrom(note: SavedNote): NoteDraft {
  return {
    id: note.id,
    expected_version: note.version,
    kind: note.kind,
    title: note.title,
    content_md: note.content_md,
    tags: note.tags,
    notebook_ids: note.notebook_ids,
  };
}

function equalList<T>(left: readonly T[], right: readonly T[]) {
  return left.length === right.length && left.every((value, index) => value === right[index]);
}

function equalDraft(left: NoteDraft, right: NoteDraft) {
  return (
    left.id === right.id &&
    left.expected_version === right.expected_version &&
    left.kind === right.kind &&
    left.title === right.title &&
    left.content_md === right.content_md &&
    equalList(left.tags, right.tags) &&
    equalList(left.notebook_ids, right.notebook_ids)
  );
}

function readDraft(key: string): NoteDraft | null {
  const raw = sessionStorage.getItem(key);
  if (!raw) return null;
  try {
    const draft = JSON.parse(raw) as Partial<NoteDraft> | null;
    if (
      !draft ||
      (draft.kind !== 'topic' && draft.kind !== 'moment') ||
      typeof draft.title !== 'string' ||
      typeof draft.content_md !== 'string' ||
      !Array.isArray(draft.tags) ||
      !draft.tags.every((tag) => typeof tag === 'string') ||
      !Array.isArray(draft.notebook_ids) ||
      !draft.notebook_ids.every(Number.isInteger)
    )
      return null;
    return { ...blank, ...draft } as NoteDraft;
  } catch {
    return null;
  }
}

function mergeNotebooks(
  current: readonly number[],
  before: readonly number[],
  after: readonly number[],
) {
  const prior = new Set(before);
  const wanted = new Set(after);
  const result = new Set(current.filter((id) => !prior.has(id) || wanted.has(id)));
  for (const id of wanted) if (!prior.has(id)) result.add(id);
  return [...result].sort((a, b) => a - b);
}

interface RpcError {
  code?: string;
  message?: unknown;
}

const reasonByStatus: Record<number, string> = {
  413: '内容超过服务器允许的大小',
  429: '请求过于频繁，请稍后再试',
  502: '服务暂时不可用，请稍后再试',
  503: '服务暂时不可用，请稍后再试',
  504: '服务暂时不可用，请稍后再试',
};

export async function notesRpc<T>(
  endpoint: string,
  args: object | string,
  signal?: AbortSignal,
  receipt?: string,
): Promise<T> {
  let response: Response;
  try {
    response = await fetch(`/api/${endpoint}`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Accept: 'application/json',
        ...(receipt ? { 'X-Ygg-Receipt': receipt } : {}),
      },
      body: typeof args === 'string' ? args : JSON.stringify(args),
      signal,
      keepalive: Boolean(receipt),
    });
  } catch {
    throw new DOMException('网络连接中断，请检查网络后重试', 'NetworkError');
  }
  let payload: unknown;
  try {
    payload = await response.json();
  } catch {
    throw new Error(reasonByStatus[response.status] ?? '服务暂时不可用，请稍后再试');
  }
  if (response.ok) return payload as T;
  const error = payload as RpcError | null;
  if (error?.code === 'unavailable') throw new Error('服务暂时不可用');
  if (
    error?.code &&
    ['unauthorized', 'forbidden', 'not_found', 'bad_request', 'internal'].includes(error.code) &&
    typeof error?.message === 'string' &&
    error.message !== '操作失败'
  ) {
    throw new Error(error.message.trim());
  }
  throw new Error(reasonByStatus[response.status] ?? '');
}

const messages = {
  publish: ['发布失败', '公开版本已更新'],
  unpublish: ['撤回失败', '已撤回公开版本'],
  include_knowledge: ['收录失败', '已收录当前版本'],
  exclude_knowledge: ['移出知识库失败', '已移出知识库'],
  trash: ['移入回收站失败', '已移入回收站'],
  restore: ['恢复失败', '已恢复为草稿'],
} satisfies Record<NoteAction, [string, string]>;

const failure = formatActionError;
const UPLOADING_BLOCK_ERROR = '请先等待图片上传完成，或移除失败的图片';

export class NotesEditorState {
  draft: NoteDraft;
  saved: SavedNote | null;
  recovery: NoteDraft | null = null;
  error = '';
  cacheFailed = false;
  uploading = false;
  editorEpoch = 0;

  private readonly key: string;
  private readonly lifetime = new AbortController();
  private timer = 0;
  private running?: Promise<boolean>;
  private leaveAllowedUntil = 0;

  constructor(
    owner: number,
    slot: string,
    initial: SavedNote | null,
    seed: Partial<NoteDraft>,
    private readonly render: () => void,
    private readonly notify: (message: string) => void,
  ) {
    this.key = `ygg.note-draft.${owner}.${slot}`;
    this.saved = initial;
    this.draft = { ...(initial ? draftFrom(initial) : blank), ...seed };
    try {
      const draft = readDraft(this.key);
      if (draft && !equalDraft(draft, this.draft)) this.recovery = draft;
    } catch {
      this.cacheFailed = true;
    }
  }

  get busy() {
    return Boolean(this.running);
  }

  get dirty() {
    return this.saved
      ? !equalDraft(this.draft, draftFrom(this.saved))
      : Boolean(this.draft.title || this.draft.content_md);
  }

  get status() {
    if (this.recovery) return ['recovering', 'muted', '等待选择本地副本'] as const;
    if (this.busy) return ['saving', 'clay', '正在保存…'] as const;
    if (this.error) return ['failed', 'danger', '保存失败 · 点此重试'] as const;
    if (this.dirty) return ['dirty', 'clay', '有未保存修改'] as const;
    if (this.saved) return ['saved', 'muted', `工作稿 v${this.saved.version} · 已保存`] as const;
    return ['empty', 'muted', '新笔记 · 尚未保存'] as const;
  }

  update(changes: Partial<NoteDraft>) {
    this.draft = { ...this.draft, ...changes };
    this.refresh();
  }

  setUploading(uploading: boolean) {
    if (uploading === this.uploading) return;
    this.uploading = uploading;
    if (!uploading && this.error === UPLOADING_BLOCK_ERROR) this.error = '';
    this.refresh();
  }

  chooseRecovery(restore: boolean) {
    const recovery = this.recovery;
    this.recovery = null;
    if (restore && recovery) this.restoreDraft(recovery);
    this.refresh();
  }

  private restoreDraft(draft: NoteDraft) {
    this.draft = this.saved
      ? { ...draft, id: this.saved.id, expected_version: this.saved.version }
      : draft;
    this.editorEpoch++;
  }

  private flush() {
    if (this.recovery) return;
    try {
      if (this.dirty || this.busy || this.uploading) {
        sessionStorage.setItem(this.key, JSON.stringify(this.draft));
      } else {
        sessionStorage.removeItem(this.key);
      }
      this.cacheFailed = false;
    } catch {
      this.cacheFailed = true;
    }
  }

  private readonly beforeUnload = (event: BeforeUnloadEvent) => {
    this.flush();
    if (
      performance.now() >= this.leaveAllowedUntil &&
      (this.dirty || this.busy || this.uploading)
    ) {
      event.preventDefault();
      event.returnValue = '';
    }
  };

  confirmLeaving() {
    this.flush();
    if (!this.dirty && !this.busy && !this.uploading) return true;
    const accepted = confirm(
      '还有未保存内容，或保存 / 上传尚未完成。确定离开？本地恢复副本不等于保存成功。',
    );
    if (accepted) this.leaveAllowedUntil = performance.now() + 1000;
    return accepted;
  }

  private refresh() {
    if (this.lifetime.signal.aborted) return;
    this.flush();
    if (this.dirty || this.busy || this.uploading) {
      window.addEventListener('beforeunload', this.beforeUnload, { signal: this.lifetime.signal });
    } else {
      window.removeEventListener('beforeunload', this.beforeUnload);
    }
    this.render();
    clearTimeout(this.timer);
    if (this.dirty && !this.busy && !this.error && !this.recovery && !this.uploading) {
      this.timer = window.setTimeout(() => void this.persist(), 1200);
    }
  }

  private accept(note: SavedNote, submitted: NoteDraft) {
    this.lifetime.signal.throwIfAborted();
    const saved = draftFrom(note);
    if (equalDraft(this.draft, submitted)) {
      this.draft = saved;
    } else {
      this.draft = {
        ...this.draft,
        id: saved.id,
        expected_version: saved.expected_version,
        notebook_ids: mergeNotebooks(
          saved.notebook_ids,
          submitted.notebook_ids,
          this.draft.notebook_ids,
        ),
      };
    }
    this.saved = note;
  }

  private async saveSnapshot() {
    if (this.saved && !this.dirty) return this.saved;
    const snapshot = this.draft;
    const note = await notesRpc<SavedNote>(
      'save_note',
      { draft: snapshot, before_notebooks: this.saved?.notebook_ids ?? null },
      this.lifetime.signal,
    );
    this.accept(note, snapshot);
    return note;
  }

  private run(
    task: () => Promise<void>,
    errorLabel: string,
    successLabel?: string,
  ): Promise<boolean> {
    if (this.busy || this.recovery || this.lifetime.signal.aborted) return Promise.resolve(false);
    if (this.uploading) {
      this.error = UPLOADING_BLOCK_ERROR;
      this.refresh();
      return Promise.resolve(false);
    }
    const signal = this.lifetime.signal;
    this.running = Promise.resolve()
      .then(task)
      .then(() => {
        if (signal.aborted) return false;
        this.error = '';
        if (successLabel) this.notify(successLabel);
        return true;
      })
      .catch((err: unknown) => {
        if (!signal.aborted) this.error = failure(errorLabel, err);
        return false;
      })
      .finally(() => {
        this.running = undefined;
        this.refresh();
      });
    this.refresh();
    return this.running;
  }

  persist(action?: NoteAction) {
    return this.run(
      async () => {
        const note = await this.saveSnapshot();
        if (!action) return;
        const updated = await notesRpc<SavedNote>(
          'act_on_note',
          { id: note.id, expected_version: note.version, action },
          this.lifetime.signal,
        );
        this.accept(updated, draftFrom(note));
      },
      action ? messages[action][0] : '保存失败',
      action ? messages[action][1] : undefined,
    );
  }

  async settle(action?: NoteAction) {
    if (this.running) await this.running;
    if (this.busy || this.recovery || this.lifetime.signal.aborted) return false;
    return action || this.dirty ? this.persist(action) : !this.uploading;
  }

  restoreRevision(version: number) {
    return this.run(
      async () => {
        const note = await this.saveSnapshot();
        if (this.dirty) {
          throw new Error('保存期间有新的编辑，已保留当前内容，请再次选择历史版本');
        }
        const snapshot = this.draft;
        const predecessor = await notesRpc<SavedNote>(
          'get_owned_note',
          { id: note.id, version },
          this.lifetime.signal,
        );
        this.lifetime.signal.throwIfAborted();
        if (!equalDraft(this.draft, snapshot)) {
          throw new Error('恢复期间有新的编辑，已保留当前内容，请再次选择历史版本');
        }
        this.restoreDraft(draftFrom(predecessor));
        this.refresh();
        await this.saveSnapshot();
      },
      '恢复历史版本失败',
      '历史版本已恢复为新草稿',
    );
  }

  start() {
    this.refresh();
  }

  dispose() {
    this.flush();
    this.lifetime.abort();
    clearTimeout(this.timer);
  }
}
