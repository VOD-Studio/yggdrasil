#!/usr/bin/env bun
// release HTTP 与浏览器基准（同机 A/B 配对置换检验）。详见 docs/ 或 BENCH_* 环境变量。
import { createHash, randomInt } from 'node:crypto';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import type { Browser } from 'playwright';
import {
  BROWSER_PROFILE,
  BROWSER_ROUTES,
  type BrowserRun,
  compareBrowser,
  measureBrowser,
  summarizeBrowser,
} from './bench-browser';
import { adjustComparisons, comparePaired, MIN_REQUESTS, summarize } from './bench-statistics';
import {
  FIXTURE_SCALE,
  measureWorkload,
  summarizeWorkload,
  WORKLOADS,
  type WorkloadRun,
  workloadFixtures,
} from './bench-workloads';
import { launchBrowser } from './lib/pw.ts';
import {
  capture,
  EnvGuard,
  freePort,
  ROOT,
  startAppServer,
  startPostgres,
} from './lib/test-env.ts';

const PG_IMAGE = 'postgres:18.7-alpine';
const FIXTURES = ['plain-prose', 'tables-prose', 'math-heavy', 'all-features'];
const FILLER_COUNT = 56;
const ADMIN_TOKEN = 'bench-http-admin';
const ROUTES = ['/', '/archives', ...FIXTURES.map((n) => `/post/bench-${n}`)];
const UNCACHEABLE_ROUTES: string[] = [];
const CALIBRATION_MIN_RATE = 1;
const SIZE_TOLERANCE = 0.05;
const PERCENTILES = { p50: 'p50', p90: 'p90', p95: 'p95', p99: 'p99', p999: 'p99.9' } as const;
type Percentile = keyof typeof PERCENTILES;

function intEnv(name: string, fallback: number, min: number, max = Number.POSITIVE_INFINITY) {
  const raw = process.env[name];
  if (raw === undefined || raw === '') return fallback;
  const n = Number(raw);
  if (!Number.isInteger(n) || n < min || n > max) {
    throw new Error(
      `${name} 必须是 ${min}..${max === Number.POSITIVE_INFINITY ? '∞' : max} 的整数，当前 ${raw}`,
    );
  }
  return n;
}

function parseCpus(name: string, spec: string, cpuCount: number): number[] {
  const out: number[] = [];
  for (const part of spec.split(',')) {
    const m = /^(\d+)(?:-(\d+))?$/.exec(part.trim());
    if (!m) throw new Error(`${name}=${spec} 无法解析，写法如 0-3 或 4,5`);
    const from = Number(m[1]);
    const to = m[2] === undefined ? from : Number(m[2]);
    if (to < from) throw new Error(`${name}=${spec} 范围倒置`);
    for (let i = from; i <= to; i++) out.push(i);
  }
  for (const cpu of out) {
    if (cpu >= cpuCount) {
      throw new Error(
        `${name}=${spec} 含 CPU${cpu}，本机只有 ${cpuCount} 个逻辑 CPU；请设置 BENCH_SERVER_CPUS/BENCH_DB_CPUS/BENCH_CLIENT_CPUS`,
      );
    }
  }
  return [...new Set(out)];
}

function loadConfig() {
  const loadFactor = Number(process.env.BENCH_LOAD_FACTOR || 0.5);
  if (!(loadFactor > 0 && loadFactor < 1))
    throw new Error(`BENCH_LOAD_FACTOR 必须满足 0<f<1，当前 ${process.env.BENCH_LOAD_FACTOR}`);
  const targets = (process.env.BENCH_TARGETS || 'target/release-dist')
    .split(',')
    .map((s) => s.trim())
    .filter(Boolean);
  if (targets.length < 1 || targets.length > 2)
    throw new Error(`BENCH_TARGETS 需要 1 或 2 个目录，当前 ${targets.length} 个`);
  const cpuCount = os.cpus().length;
  const spec = {
    server: process.env.BENCH_SERVER_CPUS || '0-3',
    db: process.env.BENCH_DB_CPUS || '4,5',
    client: process.env.BENCH_CLIENT_CPUS || '6,7,14,15',
  };
  const groups = {
    server: parseCpus('BENCH_SERVER_CPUS', spec.server, cpuCount),
    db: parseCpus('BENCH_DB_CPUS', spec.db, cpuCount),
    client: parseCpus('BENCH_CLIENT_CPUS', spec.client, cpuCount),
  };
  const names = Object.keys(groups) as (keyof typeof groups)[];
  for (let i = 0; i < names.length; i++) {
    for (let j = i + 1; j < names.length; j++) {
      const shared = groups[names[i]].filter((c) => groups[names[j]].includes(c));
      if (shared.length > 0)
        throw new Error(`CPU 组 ${names[i]} 与 ${names[j]} 相交（CPU${shared.join(',')}）`);
    }
  }
  return {
    targets,
    rounds: intEnv('BENCH_ROUNDS', 12, 1, 16),
    durationSecs: intEnv('BENCH_DURATION_SECS', 10, 1),
    warmupSecs: intEnv('BENCH_WARMUP_SECS', 3, 1),
    calibrationSecs: intEnv('BENCH_CALIBRATION_SECS', 10, 1),
    loadFactor,
    connections: intEnv('BENCH_CONNECTIONS', 32, 1),
    only: process.env.BENCH_ONLY || '',
    ratesFrom: process.env.BENCH_RATES_FROM || '',
    cpus: spec,
    pinnedCpus: [...new Set([...groups.server, ...groups.db, ...groups.client])].sort(
      (a, b) => a - b,
    ),
    clientCpuCount: groups.client.length,
  };
}

interface Target {
  label: 'A' | 'B';
  dir: string;
  bin: string;
  releaseId: string;
  native: boolean;
  gitHash: string;
  dirty: boolean;
  database: string;
  base: string;
  port: number;
  proc: Bun.Subprocess | null;
}
interface Scenario {
  name: string;
  url: string;
  mode: 'cached' | 'ssr';
  route: string;
}
interface RunResult {
  round: number;
  p50: number | null;
  p90: number | null;
  p95: number | null;
  p99: number | null;
  p999: number | null;
  requestCount: number;
  rps: number;
  bytesPerRequest: number;
  saturated: boolean;
}
interface OhaJson {
  summary: { requestsPerSec: number; sizePerRequest: number };
  latencyPercentiles: Record<string, number>;
  statusCodeDistribution: Record<string, number>;
  errorDistribution: Record<string, number>;
}

const readText = (file: string) => {
  try {
    return fs.readFileSync(file, 'utf8').trim();
  } catch {
    return null;
  }
};

const guard = new EnvGuard('ygg-bench-http-');

async function main() {
  const startedAt = new Date().toISOString();
  const config = loadConfig();
  const browserMode = process.argv.includes('--browser');
  const only = config.only ? new RegExp(config.only) : null;
  const selected = ({ name }: { name: string }) => !only || only.test(name);
  const browserRoutes = browserMode ? BROWSER_ROUTES.filter((r) => selected({ name: r })) : [];
  // 日志基准用到 2.0 后台片段和成批历史记录，通过 BENCH_ONLY 选跑。
  const workloads = browserMode
    ? []
    : WORKLOADS.filter((w) => selected(w) && (only || !w.name.startsWith('logs ')));
  const scenarios: Scenario[] = (browserMode ? [] : (['cached', 'ssr'] as const))
    .flatMap((mode) =>
      ROUTES.map((route) => ({
        name: `${mode} ${route}`,
        url: mode === 'cached' ? route : `${route}?bench=ssr`,
        mode,
        route,
      })),
    )
    .filter((s) => (s.mode === 'ssr' || !UNCACHEABLE_ROUTES.includes(s.route)) && selected(s));
  if (!scenarios.length && !workloads.length && !browserRoutes.length) {
    throw new Error(`BENCH_ONLY=${config.only} 没有匹配任何场景`);
  }

  for (const tool of [
    'taskset',
    'psql',
    'pg_isready',
    'createdb',
    'docker',
    ...(scenarios.length ? ['oha'] : []),
    ...(scenarios.length || browserRoutes.length ? ['curl'] : []),
  ]) {
    if (!Bun.which(tool)) {
      throw new Error(
        tool === 'oha'
          ? '缺少 oha：cargo install --locked oha@1.16.0（或 pacman -S oha）'
          : `缺少 ${tool}`,
      );
    }
  }

  const targets: Target[] = config.targets.map((dir, i) => {
    const abs = path.resolve(ROOT, dir);
    const bin = ['server', 'yggdrasil'].map((name) => path.join(abs, name)).find(fs.existsSync);
    if (!bin) throw new Error('发布目录缺少服务端程序：' + abs);
    const manifest = JSON.parse(
      fs.readFileSync(path.join(abs, 'public/release-manifest.json'), 'utf8'),
    );
    const label = i === 0 ? 'A' : 'B';
    return {
      label,
      dir: abs,
      bin,
      releaseId: String(manifest.release_id),
      native: manifest.format_version === 2,
      gitHash: String(manifest.source?.git_hash),
      dirty: Boolean(manifest.source?.dirty),
      database: `ygg_bench_${label.toLowerCase()}`,
      base: '',
      port: 0,
      proc: null,
    };
  });

  let rates: Record<string, number> | null = null;
  if (config.ratesFrom && scenarios.length) {
    const previous = JSON.parse(fs.readFileSync(path.resolve(ROOT, config.ratesFrom), 'utf8'));
    rates = {};
    for (const s of scenarios) {
      const found = (previous.scenarios as { name: string; rate: number }[]).find(
        (p) => p.name === s.name,
      );
      if (!found || !Number.isSafeInteger(found.rate) || found.rate < 1)
        throw new Error(`BENCH_RATES_FROM 缺少场景 ${s.name} 的有效 rate`);
      rates[s.name] = found.rate;
    }
  }

  const governors: Record<string, string | null> = {};
  for (const cpu of config.pinnedCpus) {
    const gov = readText(`/sys/devices/system/cpu/cpu${cpu}/cpufreq/scaling_governor`);
    governors[`cpu${cpu}`] = gov;
    if (gov !== 'performance')
      console.warn(`警告：CPU${cpu} governor=${gov ?? '未知'}，结果噪声会变大`);
  }
  const loadavg = Number((readText('/proc/loadavg') || '0').split(' ')[0]);
  if (loadavg > 1.0) console.warn(`警告：系统负载 ${loadavg}，请关闭 make dev/浏览器等后台负载`);
  const ohaVersion = scenarios.length ? await capture(['oha', '--version']) : null;

  const stamp = new Date().toISOString().replace(/[:.]/g, '-');
  const artifacts = path.join(ROOT, 'target/bench', `${stamp}-${browserMode ? 'browser' : 'http'}`);
  fs.mkdirSync(scenarios.length ? path.join(artifacts, 'oha') : artifacts, { recursive: true });

  console.log(`等待 PostgreSQL（${PG_IMAGE}）…`);
  const pg = await startPostgres(guard, {
    prefix: 'ygg-bench-http',
    password: 'bench',
    image: PG_IMAGE,
    cpus: config.cpus.db,
    extraArgs: workloads.length ? ['-c', 'shared_preload_libraries=pg_stat_statements'] : [],
    hint: artifacts,
  });
  const pgImageId = await capture(['docker', 'inspect', '-f', '{{.Image}}', pg.container]);
  for (const t of targets) await guard.run(['createdb', t.database], { env: pg.pgEnv });
  const sqlFor = (t: Target, source: string) =>
    capture(['psql', '-XAtq', '-v', 'ON_ERROR_STOP=1', '-d', t.database, '-c', source], {
      env: pg.pgEnv,
    });

  const startServer = async (t: Target, tag: string) => {
    if (t.port === 0) {
      t.port = await freePort();
      t.base = `http://127.0.0.1:${t.port}`;
    }
    const cwd = path.join(guard.runtime, `app-${t.label}`);
    fs.mkdirSync(path.join(cwd, 'uploads'), { recursive: true });
    t.proc = await startAppServer(guard, {
      bin: t.bin,
      cwd,
      cpus: config.cpus.server,
      base: t.base,
      label: `服务端 ${t.label}`,
      hint: artifacts,
      stdoutLog: path.join(artifacts, `server-${t.label}-${tag}.log`),
      stderrLog: path.join(artifacts, `server-${t.label}-${tag}-error.log`),
      env: {
        ...pg.pgEnv,
        DATABASE_URL: pg.dbUrl(t.database),
        IP: '127.0.0.1',
        PORT: String(t.port),
        APP_BASE_URL: t.base,
        COOKIE_SECURE: 'false',
        SSR_CACHE_SECS: '3600',
        COMPRESSION_ALGORITHMS: 'br, gzip',
        YGG_SITE_ROOT: path.join(t.dir, 'public'),
        LEPTOS_SITE_ROOT: path.join(t.dir, 'public'), // v1.5.2 基线
        MCP_TOKEN_ENC_KEY: '42'.repeat(32),
        ADMIN_USERNAME: '',
        ADMIN_PASSWORD: '',
        ADMIN_EMAIL: '',
        RUST_LOG: 'info',
        YGG_PREVIOUS_PUBLIC_DIR: undefined,
        EDGEONE_ZONE_ID: undefined,
        TENCENTCLOUD_SECRET_ID: undefined,
        TENCENTCLOUD_SECRET_KEY: undefined,
        RATE_LIMIT_STRICT_PER_SEC: '1000',
        RATE_LIMIT_STRICT_BURST: '1000',
      },
    });
  };
  const stopServer = async (t: Target) => {
    if (!t.proc) return;
    t.proc.kill();
    await t.proc.exited;
    guard.untrackServer(t.proc);
    t.proc = null;
  };
  for (const t of targets) {
    await startServer(t, 'r0');
    console.log(
      `启动服务端 ${t.label}：${t.base}（${t.releaseId} ${t.gitHash.slice(0, 8)}${t.dirty ? '-dirty' : ''}）`,
    );
  }

  const bodies = FIXTURES.map((n) =>
    fs.readFileSync(path.join(ROOT, 'benches/fixtures', `${n}.md`), 'utf8'),
  );
  for (const b of bodies)
    if (b.includes('$ygg_bench$')) throw new Error('语料含 dollar quote 标记 $ygg_bench$');
  const tokenHash = createHash('sha256').update(ADMIN_TOKEN).digest('hex');
  const quote = (s: string) => `$ygg_bench$${s}$ygg_bench$`;
  const fixturePosts = FIXTURES.map(
    (n, k) =>
      `INSERT INTO posts(id,author_id,title,slug,summary,content_md,content_html,status,published_at) VALUES(${k + 1},1,${quote(`基准：${n}`)},'bench-${n}',${quote('基准语料')},${quote(bodies[k])},NULL,'published',NOW() - INTERVAL '${k + 1} minutes');`,
  ).join('\n');
  const total = FIXTURES.length + FILLER_COUNT;
  const sql = `BEGIN;
INSERT INTO users(id,username,email,password_hash,role) VALUES(1,'benchadmin','bench@test.invalid','unused','admin');
INSERT INTO sessions(user_id,token_hash,expires_at) VALUES(1,'${tokenHash}',NOW()+INTERVAL '1 day');
INSERT INTO tags(id,name) VALUES(1,'bench');
${fixturePosts}
INSERT INTO posts(id,author_id,title,slug,summary,content_md,content_html,status,published_at)
  SELECT ${FIXTURES.length}+g,1,'基准填充 '||lpad(g::text,2,'0'),'bench-filler-'||lpad(g::text,2,'0'),${quote('基准语料')},${quote(bodies[0])},NULL,'published',NOW() - (g||' days')::interval FROM generate_series(1,${FILLER_COUNT}) g;
INSERT INTO post_tags(post_id,tag_id) SELECT id,1 FROM posts;
${workloadFixtures(workloads, browserMode)}
SELECT setval('users_id_seq',1); SELECT setval('posts_id_seq',(SELECT max(id) FROM posts)); SELECT setval('tags_id_seq',(SELECT max(id) FROM tags));
COMMIT;
${workloads.length ? 'CREATE EXTENSION pg_stat_statements; ANALYZE;' : ''}`;
  const seedSha256 = createHash('sha256').update(sql).digest('hex');
  const seedFile = path.join(guard.runtime, 'seed.sql');
  fs.writeFileSync(seedFile, sql);

  for (const t of targets) {
    await guard.run(
      ['psql', '-Xq', '-o', '/dev/null', '-v', 'ON_ERROR_STOP=1', '-d', t.database, '-f', seedFile],
      { env: pg.pgEnv },
    );
    if (workloads.some((w) => w.kind === 'logs' || w.kind === 'logs-page')) {
      await sqlFor(t, 'VACUUM (ANALYZE) logs');
    }
    let cursor: number | null = 0;
    let rebuilt = 0;
    let failed = 0;
    const errors: string[] = [];
    while (cursor !== null) {
      const res = await fetch(`${t.base}/api/rebuild_content_html`, {
        method: 'POST',
        headers: {
          Cookie: `session=${ADMIN_TOKEN}`,
          Origin: t.base,
          'Content-Type': 'application/json',
        },
        body: JSON.stringify({ rebuild_all: false, after_id: cursor }),
      });
      const text = await res.text();
      if (!res.ok) throw new Error(`rebuild_content_html ${t.label}: ${res.status} ${text}`);
      const r = JSON.parse(text) as {
        rebuilt: number;
        failed: number;
        errors: string[];
        next_after_id: number | null;
      };
      rebuilt += r.rebuilt;
      failed += r.failed;
      errors.push(...r.errors);
      cursor = r.next_after_id;
    }
    if (rebuilt !== total || failed !== 0)
      throw new Error(
        `渲染 ${t.label}：rebuilt=${rebuilt}/${total} failed=${failed} ${errors.join(' | ')}`,
      );
    const missing = await sqlFor(t, 'SELECT count(*) FROM posts WHERE content_html IS NULL');
    if (missing !== '0') throw new Error(`渲染 ${t.label}：仍有 ${missing} 篇 content_html 为空`);
    console.log(`已渲染 ${t.label}：${rebuilt} 篇`);
  }

  const titleOf = async (url: string) =>
    /<title[^>]*>([^<]*)<\/title>/
      .exec(await (await fetch(url, { headers: { 'accept-encoding': 'br' } })).text())?.[1]
      ?.trim() ?? '';
  const curlProbe = async (url: string) => {
    const [status, bytes, encoding, cache, contentLength] = (
      await capture([
        'curl',
        '-sS',
        '-o',
        '/dev/null',
        '-H',
        'accept-encoding: br',
        '-w',
        '%{http_code}|%{size_download}|%header{content-encoding}|%header{x-ssr-cache}|%header{content-length}',
        url,
      ])
    ).split('|');
    return { status, bytes: Number(bytes), encoding, cache, contentLength: Number(contentLength) };
  };
  async function probe(t: Target, s: Scenario) {
    const url = `${t.base}${s.url}`;
    let r = await curlProbe(url);
    const precompressed = () =>
      r.cache === 'HIT' && r.encoding === 'br' && r.bytes > 0 && r.contentLength === r.bytes;
    if (s.mode === 'cached') {
      const deadline = performance.now() + 30_000;
      while (r.status === '200' && !precompressed() && performance.now() < deadline) {
        await Bun.sleep(200);
        r = await curlProbe(url);
      }
    }
    const fail = (why: string): never => {
      throw new Error(
        `探针失败 ${t.label} ${s.name}：${why}（status=${r.status} encoding=${r.encoding} x-ssr-cache=${r.cache}）`,
      );
    };
    if (r.status !== '200') fail('状态不是 200');
    if (r.encoding !== 'br') fail('content-encoding 不是 br');
    const expected = s.mode === 'cached' ? 'HIT' : 'BYPASS';
    if (r.cache !== expected) {
      const html = await (await fetch(url, { headers: { 'accept-encoding': 'br' } })).text();
      fail(
        `x-ssr-cache 应为 ${expected}；未压缩 HTML ${html.length} 字符（超过 2 MiB 的页面不进 SSR 缓存）`,
      );
    }
    if (s.mode === 'cached' && !precompressed()) fail('预压缩 br 变体未就绪');
    if (!(r.bytes > 0)) fail('响应体为空');
    const title = await titleOf(url);
    if (!title) fail('页面没有 <title>');
    if (s.mode === 'ssr') {
      const cachedTitle = await titleOf(`${t.base}${s.route}`);
      if (title !== cachedTitle)
        fail(
          `<title> 与缓存版本不一致：${JSON.stringify(title)} vs ${JSON.stringify(cachedTitle)}`,
        );
    }
    return { bytes: r.bytes, title };
  }

  async function oha(
    t: Target,
    s: Scenario,
    phase: string,
    secs: number,
    rate: number | null,
    probed: { bytes: number },
  ): Promise<OhaJson> {
    const slug = s.name.replace(/[^a-zA-Z0-9]+/g, '-').replace(/^-|-$/g, '');
    const file = path.join(artifacts, 'oha', `${t.label}-${slug}-${phase}.json`);
    await capture([
      'taskset',
      '-c',
      config.cpus.client,
      'oha',
      '--no-tui',
      '--output-format',
      'json',
      '-o',
      file,
      '--worker-threads',
      String(config.clientCpuCount),
      '-c',
      String(config.connections),
      '-z',
      `${secs}s`,
      '-w',
      '--disable-compression',
      '-H',
      'accept-encoding: br',
      ...(rate === null ? [] : ['-q', String(rate), '--latency-correction']),
      `${t.base}${s.url}`,
    ]);
    const json = JSON.parse(fs.readFileSync(file, 'utf8')) as OhaJson;
    const codes = Object.keys(json.statusCodeDistribution);
    if (codes.length !== 1 || codes[0] !== '200')
      throw new Error(
        `${t.label} ${s.name} ${phase}：状态码分布 ${JSON.stringify(json.statusCodeDistribution)}`,
      );
    if (Object.keys(json.errorDistribution).length > 0)
      throw new Error(
        `${t.label} ${s.name} ${phase}：错误 ${JSON.stringify(json.errorDistribution)}`,
      );
    const size = json.summary.sizePerRequest;
    if (Math.abs(size - probed.bytes) > probed.bytes * SIZE_TOLERANCE) {
      throw new Error(
        `${t.label} ${s.name} ${phase}：oha 每请求 ${size} B 与探针 br 体积 ${probed.bytes} B 相差超过 ${SIZE_TOLERANCE * 100}%`,
      );
    }
    return json;
  }

  const capacity: Record<string, number | null> = {};
  const rateOf: Record<string, number> = {};
  const probeBytes: Record<string, Record<string, number>> = {};
  if (rates) {
    console.log('复用 BENCH_RATES_FROM 的 rate，跳过校准');
    for (const s of scenarios) {
      rateOf[s.name] = rates[s.name];
      capacity[s.name] = null;
    }
  } else {
    for (const s of scenarios) {
      const probed = await probe(targets[0], s);
      const json = await oha(targets[0], s, 'calibration', config.calibrationSecs, null, probed);
      const capacityRps = json.summary.requestsPerSec;
      const rate = Math.floor(capacityRps * config.loadFactor);
      if (rate < CALIBRATION_MIN_RATE)
        throw new Error(`${s.name}：容量 ${capacityRps} rps，rate 不足 1`);
      capacity[s.name] = capacityRps;
      rateOf[s.name] = rate;
      console.log(`校准 ${s.name}：容量 ${Math.round(capacityRps)} rps → rate ${rate}`);
    }
  }

  let browser: Browser | null = null;
  if (browserRoutes.length) {
    browser = await launchBrowser({
      args: ['--no-proxy-server', '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'],
    });
    guard.onCleanup(() => browser?.close());
  }
  const initBucket = <T>() => Object.fromEntries(targets.map((t) => [t.label, [] as T[]]));
  const runs: Record<string, Record<string, RunResult[]>> = Object.fromEntries(
    scenarios.map((s) => [s.name, initBucket<RunResult>()]),
  );
  const workloadRuns: Record<string, Record<string, WorkloadRun[]>> = Object.fromEntries(
    workloads.map((w) => [w.name, initBucket<WorkloadRun>()]),
  );
  const browserRuns: Record<string, Record<string, BrowserRun[]>> = Object.fromEntries(
    browserRoutes.map((r) => [r, initBucket<BrowserRun>()]),
  );
  const orders: Record<string, Target['label'][][]> = {};
  const roundOrder = (name: string) => {
    const order = targets.length === 2 && randomInt(2) ? [...targets].reverse() : targets;
    orders[name] ??= [];
    orders[name].push(order.map((t) => t.label));
    return order;
  };

  for (let round = 0; round < config.rounds; round++) {
    for (const t of targets) await stopServer(t);
    for (const t of targets) await startServer(t, `r${round + 1}`);
    for (const s of scenarios) {
      const rate = rateOf[s.name];
      for (const t of roundOrder(s.name)) {
        const probed = await probe(t, s);
        probeBytes[s.name] ??= {};
        probeBytes[s.name][t.label] = probed.bytes;
        await oha(t, s, `warmup${round + 1}`, config.warmupSecs, rate, probed);
        const json = await oha(t, s, `round${round + 1}`, config.durationSecs, rate, probed);
        const requestCount = json.statusCodeDistribution['200'];
        const ms = (metric: Percentile) => {
          if (requestCount < MIN_REQUESTS[metric]) return null;
          const v = json.latencyPercentiles[PERCENTILES[metric]];
          if (!Number.isFinite(v))
            throw new Error(
              `${t.label} ${s.name}：oha 缺少 latencyPercentiles.${PERCENTILES[metric]}`,
            );
          return v * 1000;
        };
        const rps = json.summary.requestsPerSec;
        const res: RunResult = {
          round: round + 1,
          p50: ms('p50'),
          p90: ms('p90'),
          p95: ms('p95'),
          p99: ms('p99'),
          p999: ms('p999'),
          requestCount,
          rps,
          bytesPerRequest: json.summary.sizePerRequest,
          saturated: rps < 0.95 * rate,
        };
        if (res.saturated)
          console.warn(
            `警告：${t.label} ${s.name} 第 ${round + 1} 轮 rps=${Math.round(rps)} < 95% × rate ${rate}，已饱和`,
          );
        runs[s.name][t.label].push(res);
      }
    }
    for (const w of workloads) {
      for (const t of roundOrder(w.name)) {
        workloadRuns[w.name][t.label].push(
          await measureWorkload(
            { base: t.base, native: t.native, token: ADMIN_TOKEN, sql: (src) => sqlFor(t, src) },
            w,
            round + 1,
          ),
        );
      }
    }
    if (browser) {
      for (const route of browserRoutes) {
        for (const t of roundOrder(route)) {
          if (ROUTES.includes(route)) {
            await probe(t, { name: route, route, url: route, mode: 'cached' });
          } else {
            const res = await fetch(t.base + route, { signal: AbortSignal.timeout(30_000) });
            await res.arrayBuffer();
            if (!res.ok) throw new Error(`浏览器预热失败 ${t.label} ${route}：${res.status}`);
          }
          browserRuns[route][t.label].push(
            await measureBrowser(
              browser,
              t.base + route,
              round + 1,
              route.startsWith('/admin/') ? ADMIN_TOKEN : undefined,
            ),
          );
        }
      }
    }
    console.log(`第 ${round + 1}/${config.rounds} 轮完成`);
  }

  const summarizeRuns = (list: RunResult[]) => {
    const valid = list.filter((r) => !r.saturated);
    return {
      p50: summarize(valid.map((r) => r.p50)),
      p90: summarize(valid.map((r) => r.p90)),
      p95: summarize(valid.map((r) => r.p95)),
      p99: summarize(valid.map((r) => r.p99)),
      p999: summarize(valid.map((r) => r.p999)),
      rps: summarize(list.map((r) => r.rps)),
      bytesPerRequest: summarize(valid.map((r) => r.bytesPerRequest)),
      saturatedRounds: list.length - valid.length,
    };
  };

  const scenarioResults = scenarios.map((s) => {
    const { A, B } = runs[s.name];
    return {
      ...s,
      rate: rateOf[s.name],
      capacityRps: capacity[s.name],
      probeBytes: probeBytes[s.name],
      orders: orders[s.name],
      runs: runs[s.name],
      summary: Object.fromEntries(
        targets.map((t) => [t.label, summarizeRuns(runs[s.name][t.label])]),
      ),
      comparison: B && {
        p50: comparePaired(A, B, (r) => r.p50),
        p99: comparePaired(A, B, (r) => r.p99),
      },
    };
  });
  const workloadResults = workloads.map((w) => {
    const samples = workloadRuns[w.name];
    return {
      ...w,
      orders: orders[w.name],
      runs: samples,
      summary: Object.fromEntries(
        targets.map((t) => [t.label, summarizeWorkload(samples[t.label])]),
      ),
      comparison: samples.B && comparePaired(samples.A, samples.B, (r) => r.medianMs),
    };
  });
  const browserResults = browserRoutes.map((route) => {
    const samples = browserRuns[route];
    return {
      route,
      orders: orders[route],
      runs: samples,
      summary: Object.fromEntries(
        targets.map((t) => [
          t.label,
          {
            cold: summarizeBrowser(samples[t.label], 'cold'),
            warm: summarizeBrowser(samples[t.label], 'warm'),
          },
        ]),
      ),
      comparison: samples.B && compareBrowser(samples.A, samples.B),
    };
  });
  adjustComparisons([
    ...scenarioResults.flatMap((r) => (r.comparison ? Object.values(r.comparison) : [])),
    ...workloadResults.flatMap((r) => (r.comparison ? [r.comparison] : [])),
    ...browserResults.flatMap((r) => r.comparison?.map((c) => c.result) ?? []),
  ]);

  fs.writeFileSync(
    path.join(artifacts, 'results.json'),
    `${JSON.stringify(
      {
        meta: {
          startedAt,
          finishedAt: new Date().toISOString(),
          machine: {
            cpu: os.cpus()[0].model,
            kernel: os.release(),
            governors,
            boost: readText('/sys/devices/system/cpu/cpufreq/boost'),
            loadavg,
          },
          cpus: config.cpus,
          tools: { bun: Bun.version, oha: ohaVersion, chromium: browser?.version() ?? null },
          browserProfile: browserMode ? BROWSER_PROFILE : null,
          pgImage: PG_IMAGE,
          pgImageId,
          fixtures: { seedSha256, markdown: FIXTURES, fillerPosts: FILLER_COUNT, ...FIXTURE_SCALE },
          config: {
            rounds: config.rounds,
            durationSecs: config.durationSecs,
            warmupSecs: config.warmupSecs,
            calibrationSecs: config.calibrationSecs,
            loadFactor: config.loadFactor,
            connections: config.connections,
            only: config.only || null,
            ratesFrom: config.ratesFrom || null,
          },
        },
        targets: targets.map(({ label, dir, releaseId, gitHash, dirty }) => ({
          label,
          dir,
          releaseId,
          gitHash,
          dirty,
        })),
        scenarios: scenarioResults,
        workloads: workloadResults,
        browser: browserResults,
      },
      null,
      2,
    )}\n`,
  );

  const ms = (n: number | null) => (n === null ? '—' : n.toFixed(3));
  const sign = (n: number | null) => (n === null ? '—' : `${n > 0 ? '+' : ''}${n.toFixed(1)}%`);
  const lines: string[] = [];
  if (scenarioResults.length && targets.length === 1) {
    lines.push(
      '| 场景 | rate | p50 (ms) | p99 (ms) | p99.9 (ms) | rps | 负载未达标轮次 |',
      '|---|---:|---:|---:|---:|---:|---:|',
    );
    for (const r of scenarioResults) {
      const a = r.summary.A;
      lines.push(
        `| ${r.name} | ${r.rate} | ${ms(a.p50.median)} | ${ms(a.p99.median)} | ${ms(a.p999.median)} | ${a.rps.median?.toFixed(1)} | ${a.saturatedRounds} |`,
      );
    }
  } else if (scenarioResults.length) {
    lines.push(
      '| 场景 | rate | A p50 | B p50 | Δp50 | A p99 | B p99 | Δp99 | 判定 |',
      '|---|---:|---:|---:|---:|---:|---:|---:|---|',
    );
    for (const r of scenarioResults) {
      const c = r.comparison as NonNullable<typeof r.comparison>;
      const verdict =
        c.p50.verdict === c.p99.verdict
          ? c.p50.verdict
          : `p50 ${c.p50.verdict} / p99 ${c.p99.verdict}`;
      lines.push(
        `| ${r.name} | ${r.rate} | ${ms(r.summary.A.p50.median)} | ${ms(r.summary.B.p50.median)} | ${sign(c.p50.deltaPct)} | ${ms(r.summary.A.p99.median)} | ${ms(r.summary.B.p99.median)} | ${sign(c.p99.deltaPct)} | ${verdict} |`,
      );
    }
  }
  if (scenarioResults.length)
    console.log(
      'p50 / p90 / p95 / p99 / p99.9 每轮至少需要 20 / 100 / 200 / 1000 / 10000 个成功请求',
    );
  if (workloadResults.length) {
    lines.push(
      '',
      '| 场景 | 产物 | 耗时 p50 (ms) | TTFB p50 (ms) | 解码后字节 | SQL 次数/请求 | 每批 MISS | 整批 (ms) |',
      '|---|---|---:|---:|---:|---:|---:|---:|',
    );
    for (const r of workloadResults) {
      for (const t of targets) {
        const s = r.summary[t.label];
        lines.push(
          `| ${r.name} | ${t.label} | ${ms(s.elapsedMs.median)} | ${ms(s.ttfbMs.median)} | ${s.decodedBytes.median ?? '—'} | ${s.sqlCallsPerRequest.median} | ${s.cacheMisses.median ?? '—'} | ${ms(s.burstMs.median)} |`,
        );
      }
      if (r.comparison)
        console.log(
          `${r.name} 配对耗时变化 ${r.comparison.deltaPct ?? '—'}%（${r.comparison.pairs} 对，${r.comparison.verdict}）`,
        );
    }
  }
  if (browserResults.length) {
    lines.push(
      '| 页面 | 产物 | 浏览器缓存 | TTFB (ms) | FCP (ms) | LCP (ms) | 交互就绪 (ms) | 传输字节 | WASM 传输字节 |',
      '|---|---|---|---:|---:|---:|---:|---:|---:|',
    );
    for (const r of browserResults) {
      for (const t of targets) {
        for (const mode of ['cold', 'warm'] as const) {
          const s = r.summary[t.label][mode];
          lines.push(
            `| ${r.route} | ${t.label} | ${mode} | ${ms(s.ttfbMs.median)} | ${ms(s.fcpMs.median)} | ${ms(s.lcpMs.median)} | ${ms(s.interactiveMs.median)} | ${s.transferBytes.median} | ${s.wasmTransferBytes.median} |`,
          );
        }
      }
      for (const { mode, metric, result } of r.comparison ?? []) {
        console.log(
          `${r.route} ${mode} ${metric} 配对变化 ${result.deltaPct ?? '—'}%（${result.pairs} 对，${result.verdict}）`,
        );
      }
    }
  }
  console.log(`\n${lines.join('\n')}\n\n产物目录：${artifacts}`);
}

main()
  .catch((error) => {
    console.error(error instanceof Error ? error.message : error);
    process.exitCode = 1;
  })
  .finally(() => guard.cleanup());
