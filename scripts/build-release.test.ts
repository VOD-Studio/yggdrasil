import { expect, test } from 'bun:test';
import {
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';

test('并行发布共用资源，使用 Cargo 报告的程序路径，失败时保留上一份产物', () => {
  const repo = join(import.meta.dir, '..');
  const root = mkdtempSync(join(tmpdir(), 'ygg-release-build-'));
  const env = { ...process.env, CI: 'true', PATH: `${join(root, 'bin')}:${process.env.PATH}` };
  const host = 'target/release-dist';
  const linux = 'target/release-dist-linux';
  const triple = 'x86_64-unknown-linux-musl';

  function write(path: string, data: string, mode?: number) {
    const file = join(root, path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, data, { mode });
  }

  function make(args: string[], stage?: string) {
    return Bun.spawnSync(
      ['make', '--no-print-directory', ...args, 'RELEASE_DOCS=0', 'CARGO_TARGET_DIR=自定义 目录'],
      { cwd: root, env: { ...env, RELEASE_TEST_FAIL: stage } },
    );
  }

  function snapshot(dir: string) {
    return Object.fromEntries(
      ['server', 'public/release-manifest.json', 'public/style.css', 'public/style.css.br'].map(
        (name) => [name, readFileSync(join(root, dir, name))],
      ),
    );
  }

  try {
    for (const file of [
      'Makefile',
      'mk/assets.mk',
      'mk/docker.mk',
      'scripts/build-release.ts',
      'scripts/lib/brotli-assets.ts',
    ]) {
      mkdirSync(dirname(join(root, file)), { recursive: true });
      copyFileSync(join(repo, file), join(root, file));
    }
    copyFileSync(join(repo, 'scripts/precompress.ts'), join(root, 'scripts/real-precompress.ts'));
    write(
      'scripts/precompress.ts',
      `
if (process.env.RELEASE_TEST_FAIL === 'compress') throw new Error('模拟压缩失败');
if (process.env.RELEASE_TEST_FAIL !== 'verify') await import('./real-precompress.ts');
`,
    );
    write(
      'bin/bun',
      `#!/bin/sh
case "$1" in
  scripts/build-release.ts) exec '${process.execPath}' "$@" ;;
  run) echo assets >> ../commands.log ;;
esac
`,
      0o755,
    );
    write(
      'bin/cargo',
      `#!${process.execPath}
const fs = require('node:fs');
const path = require('node:path');
if (process.env.RELEASE_TEST_FAIL === 'cargo') process.exit(0);
const args = process.argv.slice(2);
const target = args.includes('--target') ? args[args.indexOf('--target') + 1] : 'host';
const executable = path.resolve(process.env.CARGO_TARGET_DIR, target, 'yggdrasil');
fs.mkdirSync(path.dirname(executable), { recursive: true });
fs.writeFileSync(executable, target);
console.log(JSON.stringify({ reason: 'compiler-artifact', target: { name: 'yggdrasil', kind: ['bin'] }, executable }));
`,
      0o755,
    );
    for (const file of [
      'Cargo.lock',
      'libs/node_modules/katex/dist/katex.min.css',
      'libs/node_modules/katex/dist/fonts/fixture.woff2',
      'public/admin.css',
      'public/style.css',
      'public/yggdrasil-core/yggdrasil-public.js',
      'target/release/yggdrasil',
      `target/${triple}/release/yggdrasil`,
    ]) {
      write(file, '旧内容');
    }

    const parallel = make(['-j2', 'build', 'build-linux']);
    expect(parallel.stderr.toString()).toBe('');
    expect(parallel.exitCode).toBe(0);
    expect(readFileSync(join(root, 'commands.log'), 'utf8')).toBe('assets\n');
    const earlier = snapshot(host);
    expect(earlier.server.toString()).toBe('host');
    expect(snapshot(linux).server.toString()).toBe(triple);

    write('public/style.css', '新内容');
    for (const [stage, error] of [
      ['cargo', 'Cargo 未报告 yggdrasil 程序的路径'],
      ['compress', '模拟压缩失败'],
      ['verify', '缺少 Brotli 旁车'],
    ]) {
      const failure = make(['build'], stage);
      expect(failure.exitCode).not.toBe(0);
      expect(failure.stderr.toString()).toContain(error);
      expect(snapshot(host)).toEqual(earlier);
      expect(readdirSync(join(root, host)).sort()).toEqual(['public', 'server']);
    }

    const legacyOverride = make(['build-linux', 'RELEASE_OUT=自定义 发布']);
    expect(legacyOverride.stderr.toString()).toBe('');
    expect(legacyOverride.exitCode).toBe(0);
    expect(snapshot('自定义 发布').server.toString()).toBe(triple);

    const collision = make(['-j2', 'build', 'build-linux', `RELEASE_LINUX_OUT=./${host}`]);
    expect(collision.exitCode).not.toBe(0);
    expect(collision.stderr.toString()).toContain('需要使用不同的发布目录');
    expect(snapshot(host)).toEqual(earlier);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
