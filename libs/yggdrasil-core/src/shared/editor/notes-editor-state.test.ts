import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { draftFrom, NotesEditorState, type SavedNote } from './notes-editor-state';

const initial: SavedNote = {
  id: 3,
  version: 1,
  kind: 'topic',
  title: '笔记',
  content_md: '原文',
  content_html: '<p>原文</p>',
  tags: [],
  notebook_ids: [1],
  slug: 'note',
  summary: '',
  created_at: '2026-12-07T00:00:00Z',
  updated_at: '2026-12-07T00:00:00Z',
  published_version: 1,
  knowledge_version: null,
  deleted_at: null,
};

const ok = (note: SavedNote) => new Response(JSON.stringify(note));
const editor = () => new NotesEditorState(2, '3', initial, {}, vi.fn(), vi.fn());

function responseGate() {
  let resolve!: (response: Response) => void;
  const promise = new Promise<Response>((complete) => {
    resolve = complete;
  });
  return { promise, resolve };
}

describe('笔记工作稿保存', () => {
  beforeEach(() => {
    sessionStorage.clear();
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it('在保存响应回到页面时保留新输入及新的笔记本选择', async () => {
    const request = responseGate();
    const fetch = vi.fn(() => request.promise);
    vi.stubGlobal('fetch', fetch);
    const state = editor();
    state.update({ content_md: '提交的内容' });
    const saving = state.persist();
    await Promise.resolve();
    expect(fetch).toHaveBeenCalledTimes(1);
    state.update({ content_md: '之后的新输入', notebook_ids: [3] });
    request.resolve(ok({ ...initial, version: 2, content_md: '提交的内容', notebook_ids: [1, 9] }));
    expect(await saving).toBe(true);
    expect(state.draft).toMatchObject({
      expected_version: 2,
      content_md: '之后的新输入',
      notebook_ids: [3, 9],
    });
    state.dispose();
  });

  it('读回已在原版写入的恢复副本，自动保存携带当前工作稿版本', async () => {
    sessionStorage.setItem(
      'ygg.note-draft.2.3',
      JSON.stringify({ ...draftFrom(initial), expected_version: 0, content_md: '恢复的内容' }),
    );
    const fetch = vi.fn(async (_: string, _options: RequestInit) =>
      ok({ ...initial, version: 2, content_md: '恢复的内容' }),
    );
    vi.stubGlobal('fetch', fetch);
    const state = editor();
    state.start();
    await vi.advanceTimersByTimeAsync(1300);
    expect(fetch).not.toHaveBeenCalled();
    state.chooseRecovery(true);
    await vi.advanceTimersByTimeAsync(1300);
    const [, request] = fetch.mock.calls[0];
    expect(JSON.parse(String(request.body)).draft).toMatchObject({
      expected_version: 1,
      content_md: '恢复的内容',
    });
    expect(state.status[0]).toBe('saved');
    state.dispose();
  });

  it('查看历史期间开始输入会保留原地编辑', async () => {
    const request = responseGate();
    const fetch = vi.fn(() => request.promise);
    vi.stubGlobal('fetch', fetch);
    const state = editor();
    const restoring = state.restoreRevision(1);
    await Promise.resolve();
    await Promise.resolve();
    state.update({ content_md: '历史加载期间的输入' });
    request.resolve(ok({ ...initial, content_md: '上一版' }));
    expect(await restoring).toBe(false);
    expect(state.draft.content_md).toBe('历史加载期间的输入');
    expect(state.error).toContain('恢复期间有新的编辑');
    expect(fetch).toHaveBeenCalledTimes(1);
    state.dispose();
  });

  it('编辑器离开后忽略尚未返回的保存结果', async () => {
    const request = responseGate();
    vi.stubGlobal(
      'fetch',
      vi.fn(() => request.promise),
    );
    const state = editor();
    state.update({ content_md: '本地未保存内容' });
    const saving = state.persist();
    await Promise.resolve();
    state.dispose();
    request.resolve(ok({ ...initial, version: 2 }));
    expect(await saving).toBe(false);
    expect(state.saved?.version).toBe(1);
    expect(sessionStorage.getItem('ygg.note-draft.2.3')).toContain('本地未保存内容');
  });

  it('图片上传阻塞保存后，上传结束会自动清除错误并恢复自动保存', async () => {
    const fetch = vi.fn(async () => ok({ ...initial, version: 2, content_md: '带图内容' }));
    vi.stubGlobal('fetch', fetch);
    const state = editor();
    state.update({ content_md: '带图内容' });
    state.setUploading(true);
    expect(await state.persist()).toBe(false);
    expect(state.error).toContain('图片上传');

    state.setUploading(false);
    expect(state.error).toBe('');
    await vi.advanceTimersByTimeAsync(1300);
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(state.status[0]).toBe('saved');
    state.dispose();
  });
});
