export interface ExecRequest {
  language: string;
  source: string;
  overrides: Record<string, unknown> | null;
}

export type Phase = 'queued' | 'preparing' | 'running';

export type RunOutcome =
  | { kind: 'success' | 'timeout' | 'memory'; duration: number }
  | { kind: 'error'; exitCode: number | null; duration: number }
  | { kind: 'limited' | 'system'; message: string }
  | { kind: 'disconnected' };

interface RunUpdates {
  phase(phase: Phase): void;
  output(channel: 'stdout' | 'stderr', text: string): void;
  result(stdout: string, stderr: string): void;
}

interface Done {
  exit_code: number | null;
  oom_killed: boolean;
  timed_out: boolean;
  duration_ms: number;
  error?: string;
}

interface Result {
  status: string;
  stdout: string;
  stderr: string;
  exit_code: number | null;
  duration_ms: number;
}

interface Task {
  status: string;
  result: Result | null;
}

class ExecResponseError extends Error {}

async function request<T>(endpoint: string, body: object, signal: AbortSignal): Promise<T> {
  const response = await fetch(`/api/${endpoint}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Accept: 'application/json' },
    body: JSON.stringify(body),
    signal,
  });
  const payload = await response.json();
  if (response.ok) return payload as T;
  if (typeof payload?.message === 'string') throw new ExecResponseError(payload.message);
  throw new Error('执行接口响应异常');
}

function streamOutcome(done: Done): RunOutcome {
  const duration = done.duration_ms;
  if (done.timed_out) return { kind: 'timeout', duration };
  if (done.oom_killed) return { kind: 'memory', duration };
  if (typeof done.error === 'string') return { kind: 'system', message: done.error };
  if (done.exit_code === 0) return { kind: 'success', duration };
  return { kind: 'error', duration, exitCode: done.exit_code };
}

function pollOutcome(result: Result): RunOutcome {
  const duration = result.duration_ms;
  switch (result.status) {
    case 'Success':
      return { kind: 'success', duration };
    case 'Timeout':
      return { kind: 'timeout', duration };
    case 'OomKilled':
      return { kind: 'memory', duration };
    case 'Error':
      return { kind: 'error', duration, exitCode: result.exit_code };
    case 'RateLimited':
      return { kind: 'limited', message: '运行太频繁，稍后再试' };
    default:
      return { kind: 'system', message: result.stderr.trim() };
  }
}

function connectStream(
  id: string,
  updates: RunUpdates,
  signal: AbortSignal,
): Promise<RunOutcome | undefined> | undefined {
  let source: EventSource;
  try {
    source = new EventSource(`/api/exec/stream?task_id=${encodeURIComponent(id)}`);
  } catch {
    return undefined;
  }

  let resolve!: (outcome?: RunOutcome) => void;
  const promise = new Promise<RunOutcome | undefined>((complete) => {
    resolve = complete;
  });
  const handlers = new Map<string, EventListener>();
  function finish(outcome?: RunOutcome) {
    source.close();
    for (const [name, handler] of handlers) source.removeEventListener(name, handler);
    signal.removeEventListener('abort', abort);
    resolve(outcome);
  }
  function abort() {
    finish();
  }
  function listen(name: string, handler: EventListener) {
    source.addEventListener(name, handler);
    handlers.set(name, handler);
  }

  try {
    listen('stage', (event) => {
      const phase = (event as MessageEvent<string>).data;
      updates.phase(phase === 'queued' || phase === 'preparing' ? phase : 'running');
    });
    for (const channel of ['stdout', 'stderr'] as const) {
      listen(channel, (event) => {
        updates.output(channel, (event as MessageEvent<string>).data);
        updates.phase('running');
      });
    }
    listen('done', (event) => {
      try {
        const done: Done = JSON.parse((event as MessageEvent<string>).data);
        if (
          typeof done.timed_out !== 'boolean' ||
          typeof done.oom_killed !== 'boolean' ||
          typeof done.duration_ms !== 'number'
        ) {
          throw new Error('运行结果格式异常');
        }
        finish(streamOutcome(done));
      } catch {
        finish({ kind: 'system', message: '运行结果格式异常，请重试' });
      }
    });
    listen('error', () => finish({ kind: 'disconnected' }));
  } catch {
    finish();
    return undefined;
  }
  signal.addEventListener('abort', abort, { once: true });
  if (signal.aborted) finish();
  return promise;
}

function waitToPoll(signal: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    const timer = window.setTimeout(done, 500);
    function done() {
      clearTimeout(timer);
      signal.removeEventListener('abort', done);
      resolve();
    }
    signal.addEventListener('abort', done, { once: true });
  });
}

async function poll(
  id: string,
  updates: RunUpdates,
  signal: AbortSignal,
): Promise<RunOutcome | undefined> {
  try {
    for (let attempt = 0; attempt < 240 && !signal.aborted; attempt++) {
      await waitToPoll(signal);
      if (signal.aborted) return undefined;

      const task = await request<Task>('get_exec_result', { task_id: id }, signal);
      if (task.status === 'Queued' || task.status === 'Running') {
        updates.phase(task.status === 'Queued' ? 'queued' : 'running');
        continue;
      }
      if (!task.result) return { kind: 'system', message: '运行结果缺失，请重试' };
      updates.result(task.result.stdout, task.result.stderr);
      return pollOutcome(task.result);
    }
  } catch {
    // 旧客户端在结果请求失败时结束轮询，交由读者重新运行。
  }
  return signal.aborted ? undefined : { kind: 'disconnected' };
}

export async function execute(
  req: ExecRequest,
  updates: RunUpdates,
  signal: AbortSignal,
): Promise<RunOutcome | undefined> {
  let id: string;
  try {
    id = await request<string>('start_exec_stream', { req }, signal);
  } catch (error) {
    if (signal.aborted) return undefined;
    const message =
      error instanceof ExecResponseError ? error.message : '运行服务暂时不可用，请稍后再试';
    return { kind: /频繁|次数已达上限/.test(message) ? 'limited' : 'system', message };
  }
  if (signal.aborted) return undefined;
  return connectStream(id, updates, signal) ?? poll(id, updates, signal);
}
