import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as net from 'node:net';
import * as os from 'node:os';
import * as path from 'node:path';

export const ROOT = path.resolve(import.meta.dir, '../..');

export async function freePort(): Promise<number> {
  const listener = net.createServer();
  const listening = Promise.withResolvers<void>();
  listener.listen(0, '127.0.0.1', listening.resolve);
  await listening.promise;
  const port = (listener.address() as net.AddressInfo).port;
  const closed = Promise.withResolvers<void>();
  listener.close(() => closed.resolve());
  await closed.promise;
  return port;
}

export async function waitFor(
  check: () => Promise<boolean>,
  description: string,
  opts: { attempts?: number; intervalMs?: number; timeoutMs?: number; hint?: string } = {},
): Promise<void> {
  const intervalMs = opts.intervalMs ?? 500;
  if (opts.timeoutMs !== undefined) {
    const start = Date.now();
    do {
      if (await check()) return;
      await Bun.sleep(intervalMs);
    } while (Date.now() - start < opts.timeoutMs);
  } else {
    const attempts = opts.attempts ?? 120;
    for (let i = 0; i < attempts; i++) {
      if (await check()) return;
      await Bun.sleep(intervalMs);
    }
  }
  throw new Error(`Timed out waiting for ${description}${opts.hint ? `; see ${opts.hint}` : ''}`);
}

export async function capture(
  args: string[],
  opts: { cwd?: string; env?: NodeJS.ProcessEnv; stdin?: string } = {},
): Promise<string> {
  const proc = Bun.spawn(args, {
    cwd: opts.cwd ?? ROOT,
    env: opts.env ?? process.env,
    stdin: opts.stdin !== undefined ? 'pipe' : undefined,
    stdout: 'pipe',
    stderr: 'pipe',
  });
  if (opts.stdin !== undefined && proc.stdin) {
    proc.stdin.write(opts.stdin);
    proc.stdin.end();
  }
  const [out, err, code] = await Promise.all([
    new Response(proc.stdout).text(),
    new Response(proc.stderr).text(),
    proc.exited,
  ]);
  if (code !== 0) throw new Error(`${args[0]} exited ${code}: ${err.trim()}`);
  return out.trim();
}

export async function runPsql(
  db: string,
  sqlText: string,
  env: NodeJS.ProcessEnv = process.env,
): Promise<string> {
  return capture(['psql', '-X', '-v', 'ON_ERROR_STOP=1', '-A', '-t', '-d', db], {
    env,
    stdin: sqlText,
  });
}

export function runPsqlSync(db: string, sqlText: string): string {
  return execFileSync('psql', ['-d', db, '-At', '-v', 'ON_ERROR_STOP=1', '-c', sqlText], {
    encoding: 'utf8',
  }).trim();
}

export class EnvGuard {
  readonly runtime: string;
  private child: Bun.Subprocess | null = null;
  private readonly servers = new Set<Bun.Subprocess>();
  private readonly containers: string[] = [];
  private readonly hooks: (() => Promise<void> | void)[] = [];
  private cleaned = false;

  constructor(prefix: string) {
    this.runtime = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
    for (const signal of ['SIGINT', 'SIGTERM'] as const) {
      process.on(signal, async () => {
        await this.cleanup();
        process.exit(1);
      });
    }
  }

  onCleanup(fn: () => Promise<void> | void): void {
    this.hooks.push(fn);
  }

  trackContainer(name: string): void {
    this.containers.push(name);
  }

  trackServer(proc: Bun.Subprocess): void {
    this.servers.add(proc);
  }

  untrackServer(proc: Bun.Subprocess): void {
    this.servers.delete(proc);
  }

  async run(args: string[], opts: { cwd?: string; env?: NodeJS.ProcessEnv } = {}): Promise<void> {
    this.child = Bun.spawn(args, {
      cwd: opts.cwd ?? ROOT,
      env: opts.env ?? process.env,
      stdout: 'inherit',
      stderr: 'inherit',
    });
    const code = await this.child.exited;
    this.child = null;
    if (code !== 0) throw new Error(`${args[0]} exited ${code}`);
  }

  async cleanup(): Promise<void> {
    if (this.cleaned) return;
    this.cleaned = true;
    if (this.child) {
      this.child.kill();
      await this.child.exited;
      this.child = null;
    }
    for (const fn of this.hooks.toReversed()) {
      await Promise.resolve(fn()).catch(() => {});
    }
    for (const proc of this.servers) {
      proc.kill();
      await proc.exited;
    }
    this.servers.clear();
    for (const name of this.containers) {
      await capture(['docker', 'rm', '-fv', name]).catch(() => {});
    }
    fs.rmSync(this.runtime, { recursive: true, force: true });
  }
}

export interface PostgresHandle {
  container: string;
  port: string;
  pgEnv: NodeJS.ProcessEnv;
  dbUrl: (db: string) => string;
}

export async function startPostgres(
  guard: EnvGuard,
  opts: {
    prefix: string;
    password?: string;
    image?: string;
    cpus?: string;
    dbName?: string;
    extraArgs?: string[];
    hint?: string;
  },
): Promise<PostgresHandle> {
  const password = opts.password ?? 'regression';
  const image = opts.image ?? 'postgres:18.7-alpine';
  const container = `${opts.prefix}-${process.pid}-${Date.now()}`;
  const args = [
    'docker',
    'run',
    '-d',
    '--name',
    container,
    ...(opts.cpus ? ['--cpuset-cpus', opts.cpus] : []),
    '-e',
    `POSTGRES_PASSWORD=${password}`,
    '-p',
    '127.0.0.1::5432',
    image,
    ...(opts.extraArgs ?? []),
  ];
  await capture(args);
  guard.trackContainer(container);
  const port = (await capture(['docker', 'port', container, '5432/tcp'])).split(':').at(-1);
  if (!port) throw new Error(`Failed to resolve PostgreSQL port for ${container}`);
  const pgEnv: NodeJS.ProcessEnv = {
    ...process.env,
    PGHOST: '127.0.0.1',
    PGPORT: port,
    PGUSER: 'postgres',
    PGPASSWORD: password,
  };
  await waitFor(
    async () => {
      const p = Bun.spawn(['pg_isready'], { env: pgEnv, stdout: 'ignore', stderr: 'ignore' });
      return (await p.exited) === 0;
    },
    'PostgreSQL',
    { hint: opts.hint },
  );
  if (opts.dbName) {
    await guard.run(['createdb', opts.dbName], { env: pgEnv });
  }
  return {
    container,
    port,
    pgEnv,
    dbUrl: (db: string) => `postgresql://postgres:${password}@127.0.0.1:${port}/${db}`,
  };
}

export async function startAppServer(
  guard: EnvGuard,
  opts: {
    bin: string;
    cwd: string;
    env: NodeJS.ProcessEnv;
    base: string;
    stdoutLog: string;
    stderrLog: string;
    cpus?: string;
    label?: string;
    hint?: string;
    timeoutMs?: number;
  },
): Promise<Bun.Subprocess> {
  const cmd = opts.cpus ? ['taskset', '-c', opts.cpus, opts.bin] : [opts.bin];
  const proc = Bun.spawn(cmd, {
    cwd: opts.cwd,
    env: opts.env,
    stdout: Bun.file(opts.stdoutLog),
    stderr: Bun.file(opts.stderrLog),
  });
  guard.trackServer(proc);
  await waitFor(
    async () => {
      if (proc.exitCode !== null) {
        throw new Error(
          `${opts.label ?? 'Server'} exited (${proc.exitCode}); see ${opts.hint ?? opts.stderrLog}`,
        );
      }
      return fetch(`${opts.base}/readyz`)
        .then((r) => r.ok)
        .catch(() => false);
    },
    opts.label ?? 'test site',
    opts.timeoutMs !== undefined
      ? { timeoutMs: opts.timeoutMs, intervalMs: 100, hint: opts.hint }
      : { hint: opts.hint },
  );
  return proc;
}
