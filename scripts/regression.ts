#!/usr/bin/env bun
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { runCli } from './lib/pw.ts';
import { EnvGuard, freePort, ROOT, startAppServer, startPostgres } from './lib/test-env.ts';

const mode = process.argv[2] || 'database';
const suites: Record<string, string> = {
  slash: 'test-slash-menu.ts',
  smoke: 'test-maintenance.ts',
  admin: 'test-admin-editor.ts',
  lightbox: 'test-lightbox.ts',
  showcase: 'test-components-showcase.ts',
  notes: 'test-notes-editor.ts',
  backup: 'test-backup-ui.ts',
  runner: 'test-runner-ui.ts',
  auth: 'test-auth-pages.ts',
  'public-shell': 'test-public-shell.ts',
  changelog: 'test-changelog-nav.ts',
  'writing-guide': 'test-writing-guide.ts',
  'public-rpc': 'test-public-rpc.ts',
};
if (mode !== 'database' && !suites[mode]) throw new Error(`Unknown suite: ${mode}`);

const artifacts = path.resolve(
  process.env.REGRESSION_ARTIFACT_DIR ||
    path.join(ROOT, 'target/regressions', `${Date.now()}-${mode}`),
);
fs.mkdirSync(artifacts, { recursive: true });
const guard = new EnvGuard('ygg-regression-');

function withFixturePgDump(container: string, env: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const docker = Bun.which('docker');
  assert(docker, '数据库回归需要 Docker');
  const bin = path.join(guard.runtime, 'fixture-bin');
  fs.mkdirSync(bin);
  // 使用测试数据库同版本的 pg_dump，产物才能由该版本的 PostgreSQL 恢复。
  fs.writeFileSync(
    path.join(bin, 'pg_dump'),
    `#!${process.execPath}
const result = Bun.spawnSync([
  ${JSON.stringify(docker)}, 'exec',
  '-e', 'PGHOST=127.0.0.1', '-e', 'PGPORT=5432',
  '-e', 'PGUSER', '-e', 'PGPASSWORD', '-e', 'PGDATABASE', '-e', 'PGSSLMODE',
  ${JSON.stringify(container)}, 'pg_dump', ...process.argv.slice(2),
], { stdout: 'inherit', stderr: 'inherit' });
process.exit(result.exitCode);
`,
    { mode: 0o755 },
  );
  return { ...env, PATH: `${bin}:${env.PATH ?? ''}` };
}

async function main() {
  const pg = await startPostgres(guard, { prefix: 'ygg-regression', hint: artifacts });
  const pgEnv =
    mode === 'database' || mode === 'backup' ? withFixturePgDump(pg.container, pg.pgEnv) : pg.pgEnv;
  if (mode === 'database') {
    await guard.run(['bash', 'scripts/test-databases.sh'], { env: pgEnv });
    return;
  }

  const release = process.env.REGRESSION_RELEASE_DIR;
  let serverBin = path.join(ROOT, 'target/debug/yggdrasil');
  let siteRoot = path.join(ROOT, 'public');
  if (release) {
    const assembledServer = path.resolve(release, 'server');
    serverBin = fs.existsSync(assembledServer)
      ? assembledServer
      : path.resolve(release, 'yggdrasil');
    siteRoot = path.resolve(release, 'public');
  }
  if (!fs.existsSync(serverBin) || !fs.existsSync(siteRoot)) {
    throw new Error(
      release ? `发布目录缺少程序或 public 目录：${release}` : 'Run make regression-build first',
    );
  }
  const nativeRelease = !release || !fs.existsSync(path.join(siteRoot, 'pkg'));
  await guard.run(['createdb', 'ygg_browser_test'], { env: pg.pgEnv });

  const appPort = await freePort();
  const base = `http://127.0.0.1:${appPort}`;
  fs.mkdirSync(path.join(guard.runtime, 'uploads'));
  fs.copyFileSync(
    path.join(ROOT, 'public/images/samples/clay-circle.webp'),
    path.join(guard.runtime, 'uploads/fixture.webp'),
  );

  const env: NodeJS.ProcessEnv = {
    ...pgEnv,
    DATABASE_URL: pg.dbUrl('ygg_browser_test'),
    IP: '127.0.0.1',
    PORT: String(appPort),
    APP_BASE_URL: base,
    COOKIE_SECURE: 'false',
    SSR_CACHE_SECS: '0',
    YGG_SITE_ROOT: siteRoot,
    LEPTOS_SITE_ROOT: siteRoot, // 供 v1.5.2 基线使用。
    MCP_TOKEN_ENC_KEY: '42'.repeat(32),
    ADMIN_USERNAME: '',
    ADMIN_PASSWORD: '',
    ADMIN_EMAIL: '',
    CODE_RUNNER_LANGUAGES: 'python',
  };
  if (mode === 'public-rpc') {
    env.TRUSTED_PROXY_COUNT = '1';
    env.RATE_LIMIT_STRICT_PER_SEC = '1';
    env.RATE_LIMIT_STRICT_BURST = '5';
  }
  let appEnv = env;
  if (mode === 'backup') {
    const psql = Bun.which('psql');
    if (!psql) throw new Error('Backup regression requires psql');
    const pgBin = path.join(guard.runtime, 'pg-bin');
    fs.mkdirSync(pgBin);
    fs.symlinkSync(psql, path.join(pgBin, 'psql'));
    appEnv = { ...env, PATH: pgBin };
  }

  const app = await startAppServer(guard, {
    bin: serverBin,
    cwd: guard.runtime,
    env: appEnv,
    base,
    stdoutLog: path.join(artifacts, 'server.log'),
    stderrLog: path.join(artifacts, 'server-error.log'),
    hint: artifacts,
  });

  if (mode !== 'auth') {
    const hash = createHash('sha256').update('regression-admin').digest('hex');
    const fixture = path.join(guard.runtime, 'fixture.sql');
    fs.writeFileSync(
      fixture,
      `INSERT INTO users(id,username,email,password_hash,role) VALUES(1,'regression','regression@test.invalid','unused','admin');
INSERT INTO sessions(user_id,token_hash,expires_at) VALUES(1,'${hash}',NOW()+INTERVAL '1 hour');
INSERT INTO posts(id,author_id,title,slug,summary,content_md,content_html,status,cover_image)
  VALUES(1,1,'回归测试文章','regression-post','摘要','回归正文','<p>回归正文</p>','draft','/uploads/fixture.webp');
SELECT setval('posts_id_seq',1); SELECT setval('users_id_seq',1);
INSERT INTO assets(id,path,filename,mime,size_bytes,width,height)
  VALUES('00000000-0000-4000-8000-000000000001','fixture.webp','fixture.webp','image/webp',1,100,100);
INSERT INTO asset_refs(asset_id,post_id) VALUES('00000000-0000-4000-8000-000000000001',1);`,
    );
    await guard.run(['psql', '-v', 'ON_ERROR_STOP=1', '-d', 'ygg_browser_test', '-f', fixture], {
      env: pg.pgEnv,
    });
  }

  await guard.run(['bun', path.join(ROOT, 'scripts', suites[mode])], {
    env: {
      ...env,
      ADMIN_BASE: base,
      VT_BASE: base,
      SHOWCASE_BASE: base,
      SHOWCASE_ARTIFACT_DIR: artifacts,
      REGRESSION_AUTH_NATIVE: process.env.REGRESSION_AUTH_NATIVE ?? (nativeRelease ? '1' : '0'),
      REGRESSION_PUBLIC_NATIVE: process.env.REGRESSION_PUBLIC_NATIVE ?? (nativeRelease ? '1' : '0'),
      REGRESSION_CHANGELOG_NATIVE:
        process.env.REGRESSION_CHANGELOG_NATIVE ?? (nativeRelease ? '1' : '0'),
      CHANGELOG_BASE: base,
      CHANGELOG_SCREENSHOTS: artifacts,
      WRITING_QA_DIR: artifacts,
      ADMIN_POST_ID: '1',
      ADMIN_SESSION: 'regression-admin',
      ADMIN_ARTIFACT_DIR: artifacts,
      REGRESSION_ARTIFACT_DIR: artifacts,
      REGRESSION_RUNTIME: guard.runtime,
      REGRESSION_DB_NAME: 'ygg_browser_test',
    },
  });

  if (mode === 'smoke') {
    const live = await fetch(`${base}/api/logs/stream`, {
      headers: { Cookie: 'session=regression-admin' },
      signal: AbortSignal.timeout(10_000),
    });
    assert.equal(live.status, 200);
    assert.match(live.headers.get('content-type') ?? '', /^text\/event-stream/);
    const drained = live.text();
    app.kill('SIGTERM');
    const [exitCode] = await Promise.all([app.exited, drained]);
    assert.equal(exitCode, 0, '保持 SSE 连接时仍应优雅退出');
  }
}

runCli(main, async () => {
  await guard.cleanup();
  console.log(`Regression artifacts: ${artifacts}`);
});
