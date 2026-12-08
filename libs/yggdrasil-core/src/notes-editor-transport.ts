import { notesRpc } from './notes-editor-state';

interface ExecutionOptions {
  language: string;
  source: string;
  overridesJson?: string;
}

interface Task {
  status: string;
  stage: string;
  result?: { duration_ms: number; stdout: string; stderr: string } | null;
}

export function editorFailure(action: string, error: unknown) {
  return error instanceof Error && error.message
    ? `${action}：${error.message}`
    : `${action}，请稍后再试`;
}

export async function uploadNoteEditorImage(
  path: '/api/notes/upload' | '/api/upload',
  file: File,
  signal: AbortSignal,
) {
  const data = new FormData();
  data.append('file', file);
  let response: Response;
  try {
    response = await fetch(path, { method: 'POST', body: data, signal });
  } catch {
    throw new Error('网络连接中断，请检查网络后重试');
  }
  const payload: { success?: boolean; url?: string; error?: string } | null = await response
    .json()
    .catch(() => null);
  if (payload?.success && payload.url) return payload.url;
  throw new Error(
    payload?.error ??
      (response.status === 413
        ? '文件超过服务器允许的大小'
        : `服务器返回了错误（HTTP ${response.status}）`),
  );
}

export async function runEditorCode(options: ExecutionOptions, signal: AbortSignal) {
  let overrides: object | null = null;
  if (options.overridesJson) {
    try {
      const parsed = JSON.parse(options.overridesJson);
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) overrides = parsed;
    } catch {
      // 畸形的配置覆盖沿用语言默认值。
    }
  }
  let id: string;
  try {
    id = await notesRpc<string>(
      'start_exec',
      { req: { language: options.language, source: options.source, overrides } },
      signal,
    );
  } catch (error) {
    throw new Error(editorFailure('运行失败', error));
  }
  for (let attempt = 0; attempt < 60; attempt++) {
    await new Promise<void>((complete) => setTimeout(complete, 500));
    signal.throwIfAborted();
    let task: Task;
    try {
      task = await notesRpc<Task>('get_exec_result', { task_id: id }, signal);
    } catch {
      throw new Error('结果获取异常');
    }
    if (task.status === 'Queued' || task.status === 'Running') continue;
    const status =
      task.status === 'OomKilled'
        ? 'OOM'
        : ['Success', 'Error', 'Timeout', 'Failed'].includes(task.status)
          ? task.status
          : 'Unknown';
    if (!task.result) return `状态: ${status} · ${task.stage}`;
    const { duration_ms, stdout, stderr } = task.result;
    let result = `状态: ${status} · 耗时: ${duration_ms}ms`;
    if (stdout) result += `\nStdout:\n${stdout}`;
    if (stderr) result += `\nStderr:\n${stderr}`;
    return result;
  }
  throw new Error('轮询超时，请重试');
}
