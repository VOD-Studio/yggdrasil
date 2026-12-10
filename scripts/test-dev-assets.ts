#!/usr/bin/env bun
// Exercise the real Make dependency graph without Rust/JS compilation or downloads.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';

const root = fs.mkdtempSync(path.join(os.tmpdir(), 'yggdrasil-dev-assets-test-'));
const packages = [
  'shared',
  'codemirror-editor',
  'lightbox',
  'tiptap-editor',
  'xterm-terminal',
  'yggdrasil-core',
];
// Mock builds write exactly the outputs Make checks, so new outputs cannot drift from mk/assets.mk.
const outputs: Record<string, string[]> = {};
const assetsMakefile = fs.readFileSync(path.join(__dirname, '../mk/assets.mk'), 'utf8');
for (const [, name, files] of assetsMakefile.matchAll(/^DEV_OUTPUTS_(\S+) (?::|\+)= (.+)$/gm)) {
  if (name === 'yggdrasil-core') continue;
  outputs[name] ??= [];
  outputs[name].push(...files.trim().split(/\s+/));
}
outputs['yggdrasil-core'] = [
  'public/yggdrasil-core/yggdrasil-public.js',
  'public/yggdrasil-core/yggdrasil-public.js.map',
];
for (const name of packages.filter((name) => name !== 'shared')) {
  assert.ok(outputs[name]?.length, `mk/assets.mk has no DEV_OUTPUTS_${name}`);
}
function write(file: string, content = '') {
  const target = path.join(root, file);
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.writeFileSync(target, content);
}
function step(expected: string[], makeArgs: string[] = []) {
  write('commands.log');
  const result = spawnSync('make', [...makeArgs, 'dev-assets'], {
    cwd: root,
    encoding: 'utf8',
    env: { ...process.env, PATH: `${path.join(root, 'bin')}:${process.env.PATH}` },
  });
  assert.equal(result.status, 0, result.stderr + result.stdout);
  assert.doesNotMatch(result.stderr, /jobserver|forced in submake/);
  const commands = fs.readFileSync(path.join(root, 'commands.log'), 'utf8').trim().split('\n');
  assert.deepEqual(
    commands.filter((line) => line.startsWith('build ')).sort(),
    expected.map((name) => `build ${name}`).sort(),
    result.stdout,
  );
  assert.equal(commands.filter((line) => line === 'install').length, 1);
  assert.deepEqual(commands.filter((line) => line.startsWith('css ')).sort(), [
    'css public/admin.css',
    'css public/changelog.css',
    'css public/notes.css',
    'css public/palette.css',
    'css public/runner.css',
    'css public/style.css',
    'css public/writing-guide.css',
  ]);
  return commands;
}
async function edit(file: string, content = 'changed') {
  // GNU Make 3.81 on macOS can use second-resolution timestamps.
  await new Promise((resolve) => setTimeout(resolve, 1100));
  write(file, content);
}
async function main() {
  write('Makefile', fs.readFileSync(path.join(__dirname, '../Makefile'), 'utf8'));
  fs.cpSync(path.join(__dirname, '../mk'), path.join(root, 'mk'), { recursive: true });
  for (const file of [
    'Cargo.toml',
    'Cargo.lock',
    'build.rs',
    'input.css',
    'input-admin.css',
    'libs/package.json',
    'libs/bun.lock',
    'libs/bunfig.toml',
    'libs/tsconfig.base.json',
    'libs/vite-iife.ts',
    'libs/yggdrasil-core/entries.json',
    'libs/shared/scripts/generate-code-themes.ts',
    'libs/shared/src/code-palette.ts',
    'libs/patches/example.patch',
  ])
    write(file);
  for (const name of packages) {
    write(`libs/${name}/package.json`);
    write(`libs/${name}/tsconfig.json`);
    write(`libs/${name}/src/index.ts`);
  }
  const mock = `#!${process.execPath}
const fs = require('node:fs');
const path = require('node:path');
const root = ${JSON.stringify(root)};
const outputs = ${JSON.stringify(outputs)};
const command = path.basename(process.argv[1]);
const args = process.argv.slice(2);
function write(file, content = 'built') {
  const target = path.join(root, file);
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.writeFileSync(target, content);
}
function record(line) { fs.appendFileSync(path.join(root, 'commands.log'), line + '\\n'); }
if (command === 'bun' && args[0] === 'install') {
  if (!args.includes('--frozen-lockfile')) process.exit(1);
  record('install');
  for (const file of ['libs/node_modules/.bun/marker', 'libs/node_modules/katex/dist/katex.min.css',
    'libs/node_modules/katex/dist/fonts/example.woff2']) {
    if (!fs.existsSync(path.join(root, file))) write(file);
  }
} else if (command === 'bun' && args[0] === 'build') {
  const out = args.find((arg) => arg.startsWith('--outfile=')).slice('--outfile='.length);
  record('css ' + out); write(out);
} else if (command === 'bun' && args[0] === 'libs/shared/scripts/generate-code-themes.ts') {
  if (args[1] !== '--site-only') process.exit(1);
  record('highlight'); write('public/highlight.css');
} else if (command === 'bun') {
  const name = path.basename(process.cwd());
  record('build ' + name);
  if (fs.existsSync(path.join(root, 'fail-' + name))) process.exit(1);
  for (const file of outputs[name] || []) write(file);
  if (name === 'yggdrasil-core') {
    write('target/dev-assets/yggdrasil-core.outputs', outputs[name].join('\\n'));
  }
  if (name === 'codemirror-editor') {
    const chunk = 'chunks/python.Bchx529C_GzG.js';
    write('public/codemirror/' + chunk);
    write('public/codemirror/' + chunk + '.map');
    fs.writeFileSync(path.join(root, 'public/codemirror/.vite/manifest.json'),
      JSON.stringify({ python: { file: chunk } }, null, 2));
  }
}
`;
  for (const tool of ['bun', 'cargo']) {
    write(`bin/${tool}`, mock);
    fs.chmodSync(path.join(root, `bin/${tool}`), 0o755);
  }
  assert.ok(step(packages).includes('highlight'));
  assert.ok(!step([], ['-j2']).includes('highlight'));
  await edit('styles/pages/notes-public.css');
  step([]); // 独立页面样式更新时，无需重建 JavaScript 库。
  await edit('libs/tiptap-editor/src/index.ts');
  step(['tiptap-editor']);
  await edit('libs/yggdrasil-core/entries.json');
  step(['yggdrasil-core']);
  await edit('libs/shared/src/index.ts');
  step(packages);
  fs.unlinkSync(path.join(root, 'public/codemirror/editor-module.js'));
  step(['codemirror-editor']);
  fs.unlinkSync(path.join(root, 'public/codemirror/chunks/python.Bchx529C_GzG.js.map'));
  step(['codemirror-editor']);
  fs.unlinkSync(path.join(root, 'public/yggdrasil-core/yggdrasil-public.js.map'));
  step(['yggdrasil-core']);
  fs.unlinkSync(path.join(root, 'target/dev-assets/yggdrasil-core.outputs'));
  step(['yggdrasil-core']);
  fs.unlinkSync(path.join(root, 'public/tiptap/math-renderer.js.map'));
  step(['tiptap-editor']);
  await edit('libs/lightbox/src/removed.ts');
  step(['lightbox']);
  await new Promise((resolve) => setTimeout(resolve, 1100));
  fs.unlinkSync(path.join(root, 'libs/lightbox/src/removed.ts'));
  step(['lightbox']);
  await edit('libs/lightbox/vite.config.ts');
  step(['lightbox']);
  await edit('libs/yggdrasil-core/bundle.ts');
  step(['yggdrasil-core']);
  await new Promise((resolve) => setTimeout(resolve, 1100));
  fs.unlinkSync(path.join(root, 'libs/lightbox/vite.config.ts'));
  step(['lightbox']);
  await edit('libs/vite-iife.ts');
  step(packages);
  fs.unlinkSync(path.join(root, 'public/katex/fonts/example.woff2'));
  step([]);
  assert.ok(fs.existsSync(path.join(root, 'public/katex/fonts/example.woff2')));
  await edit('libs/bun.lock');
  assert.ok(!step(packages).includes('highlight'));
  await edit('libs/shared/src/code-palette.ts');
  assert.ok(step(packages).includes('highlight'));
  await edit('Cargo.lock');
  assert.ok(!step([]).includes('highlight'));
  fs.rmSync(path.join(root, 'libs/node_modules'), { recursive: true });
  step(packages);
  await edit('libs/tiptap-editor/src/index.ts');
  write('fail-tiptap-editor');
  const before = fs.statSync(path.join(root, 'target/dev-assets/tiptap-editor.stamp')).mtimeMs;
  const failed = spawnSync('make', ['dev-assets'], {
    cwd: root,
    encoding: 'utf8',
    env: { ...process.env, PATH: `${path.join(root, 'bin')}:${process.env.PATH}` },
  });
  assert.notEqual(failed.status, 0);
  assert.equal(
    fs.statSync(path.join(root, 'target/dev-assets/tiptap-editor.stamp')).mtimeMs,
    before,
  );
  fs.unlinkSync(path.join(root, 'fail-tiptap-editor'));
  step(['tiptap-editor']);
  step([]);
  console.log(
    'PASS: unchanged assets skip compilation; source, shared code, dependencies, missing outputs and failed builds invalidate correctly',
  );
}
main()
  .finally(() => fs.rmSync(root, { recursive: true, force: true }))
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
