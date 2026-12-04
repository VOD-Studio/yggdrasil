import { describe, expect, test } from 'bun:test';
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { stripVTControlCharacters } from 'node:util';
import { buildDiagnostics } from './check-build.ts';

describe('发布构建诊断门禁', () => {
  test.each([
    'warning: unused import',
    'warning[E0308]: mismatched types',
    '\x1b[33mwarning\x1b[0m: broken intra-doc link',
    '2026-10-27T00:00:00Z  WARN wasm_split: overlong segment',
    'warn: peer dependency mismatch',
    '▲ [WARNING] unsupported CSS selector',
    '(!) Some chunks are larger than the limit',
    'error: could not compile yggdrasil',
    '[ERROR] Build failed',
    'Error: asset missing',
    'make: *** [Makefile:114: build] Error 2',
    '1 warning generated.',
  ])('拒绝诊断：%s', (line) => {
    expect(buildDiagnostics(`正常输出\n${line}\n构建结束`)).toEqual([
      stripVTControlCharacters(line),
    ]);
  });

  test('正常输出中的文件路径、类型名和命令不是诊断', () => {
    expect(
      buildDiagnostics(
        [
          'Compiling yggdrasil v1.0.1',
          'Generated target/doc/yggdrasil/api/error/index.html',
          'Bundled src/error.ts → public/error.js',
          'ApiError ServerFnError error_reason warnings.rs',
          'Finished release profile [optimized]',
        ].join('\r\n'),
      ),
    ).toEqual([]);
  });
});

test.each([
  [
    '双流交错且诊断跨 chunk',
    `
    process.stderr.write('war');
    setTimeout(() => {
      console.log('normal output');
      setTimeout(() => process.stderr.write('ning: split diagnostic\\n'), 30);
    }, 30);
  `,
    1,
  ],
  ['无诊断但构建失败', "console.log('compile stopped'); process.exit(23);", 1],
  ['正常构建', "console.log('Finished release profile');", 0],
])('命令退出状态：%s', (name, source, exitCode) => {
  const root = mkdtempSync(join(tmpdir(), 'ygg-build-gate-'));
  try {
    mkdirSync(join(root, 'scripts'));
    mkdirSync(join(root, 'bin'));
    copyFileSync(join(import.meta.dir, 'check-build.ts'), join(root, 'scripts/check-build.ts'));
    writeFileSync(join(root, 'bin/make'), `#!${Bun.which('bun')}\n${source}`, { mode: 0o755 });
    const result = Bun.spawnSync(['bun', join(root, 'scripts/check-build.ts')], {
      env: { ...process.env, PATH: `${join(root, 'bin')}:${process.env.PATH}` },
      stdout: 'pipe',
      stderr: 'pipe',
    });
    expect(result.exitCode).toBe(exitCode);
    if (name === '双流交错且诊断跨 chunk') {
      expect(result.stderr.toString()).toContain('warning: split diagnostic');
    } else if (exitCode === 1) {
      expect(readFileSync(join(root, 'target/build.log'), 'utf8')).toBe('compile stopped\n');
    }
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('文档装配支持带空格的编译与发布目录', () => {
  const repo = join(import.meta.dir, '..');
  const root = mkdtempSync(join(tmpdir(), 'ygg-doc-'));
  const source = join(root, '编译 目录');
  const output = join(root, '发布 目录', 'doc');
  try {
    for (const dir of ['rustdoc-theme', 'styles', 'libs']) {
      symlinkSync(join(repo, dir), join(root, dir), 'dir');
    }
    mkdirSync(join(root, 'bin'));
    mkdirSync(output, { recursive: true });
    writeFileSync(join(output, '旧文档.html'), '旧版输出');
    writeFileSync(
      join(root, 'bin/cargo'),
      `#!${Bun.which('bun')}
      const args = process.argv.slice(2);
      const target = args[args.indexOf('--target-dir') + 1];
      if (args[0] !== 'doc' || target !== ${JSON.stringify(source)}) process.exit(1);
      const fs = require('node:fs');
      const path = require('node:path');
      const doc = path.join(target, 'doc', 'yggdrasil');
      fs.mkdirSync(doc, { recursive: true });
      fs.writeFileSync(path.join(doc, 'index.html'), 'rustdoc 输出');
      `,
      { mode: 0o755 },
    );
    const result = Bun.spawnSync(
      [
        'make',
        '-f',
        join(repo, 'Makefile'),
        '-I',
        repo,
        'doc',
        `DOC_TARGET_DIR=${source}`,
        `DOC_OUT=${output}`,
      ],
      {
        cwd: root,
        env: { ...process.env, CI: 'true', PATH: `${join(root, 'bin')}:${process.env.PATH}` },
      },
    );
    expect(result.stderr.toString()).toBe('');
    expect(result.exitCode).toBe(0);
    expect(readFileSync(join(output, 'index.html'), 'utf8')).toContain('yggdrasil/index.html');
    expect(readFileSync(join(output, 'yggdrasil/index.html'), 'utf8')).toBe('rustdoc 输出');
    expect(existsSync(join(output, '旧文档.html'))).toBe(false);
    for (const asset of ['theme.css', 'doc-boot.js', 'doc-shell.js']) {
      expect(readFileSync(join(output, asset)).length).toBeGreaterThan(0);
    }
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
