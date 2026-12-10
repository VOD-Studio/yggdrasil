#!/usr/bin/env bun
// 从构建好的静态目录装配发布包，并校验原件与预压缩资源。
import { createHash } from 'node:crypto';
import {
  chmodSync,
  copyFileSync,
  cpSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { join, relative, resolve, sep } from 'node:path';
import { brotliDecompressSync } from 'node:zlib';
import { needsBrotliSidecar } from './lib/brotli-assets.ts';

interface Asset {
  path: string;
  sha256: string;
  bytes: number;
}

const ROOT = resolve(import.meta.dir, '..');
const args = process.argv.slice(2);

if (args.includes('--help') || args.includes('-h')) {
  console.log(
    '用法：bun scripts/build-release.ts [--out DIR] [--site DIR] [--server FILE | --verify | --package [--target TRIPLE] [--docs DIR]]',
  );
  process.exit(0);
}

function option(name: string) {
  const index = args.indexOf(name);
  const value = args[index + 1];
  return index >= 0 && value && !value.startsWith('--') ? value : undefined;
}

function pathOption(name: string) {
  const value = option(name);
  return value === undefined ? undefined : resolve(ROOT, value);
}

const out = pathOption('--out') ?? join(ROOT, 'target/release-dist');
const site = pathOption('--site') ?? join(ROOT, 'public');
const manifestName = 'release-manifest.json';
const sha256 = (buf: Buffer) => createHash('sha256').update(buf).digest('hex');
const legacyFiles = new Set([
  'codemirror/editor.js',
  'yggdrasil-core/yggdrasil-core.css',
  'yggdrasil-core/yggdrasil-core.js',
]);

function revision(...args: string[]) {
  const result = Bun.spawnSync(['git', ...args], { cwd: ROOT, stderr: 'ignore' });
  return result.success ? result.stdout.toString().trim() : '';
}

function files(dir: string, prefix = ''): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = prefix + entry.name;
    return entry.isDirectory()
      ? files(join(dir, entry.name), `${path}/`)
      : entry.isFile()
        ? [path]
        : [];
  });
}

function digest(dir: string, path: string) {
  const contents = readFileSync(join(dir, path));
  return { path: `/${path}`, bytes: contents.length, sha256: sha256(contents) };
}

function hasFile(dir: string, name: string) {
  return statSync(join(dir, name), { throwIfNoEntry: false })?.isFile() ?? false;
}

function checkRuntimeAssets(dir: string) {
  for (const path of ['style.css', 'admin.css', 'yggdrasil-core/yggdrasil-public.js']) {
    if (!hasFile(dir, path)) throw new Error(`发布目录缺少 ${path}，先运行 make build-assets`);
  }
}

function verify(directory: string) {
  checkRuntimeAssets(directory);
  const manifest = JSON.parse(readFileSync(join(directory, manifestName), 'utf8')) as {
    format_version: number;
    assets: Asset[];
  };
  if (manifest.format_version !== 2) throw new Error('发布清单版本不匹配');
  const expected = new Map(manifest.assets.map((asset) => [asset.path, asset]));
  if (expected.size !== manifest.assets.length) throw new Error('发布清单含重复路径');
  for (const path of files(directory)) {
    if (path.startsWith('pkg/') || legacyFiles.has(path) || /\.wasm(?:\.br)?$/.test(path)) {
      throw new Error(`发布包含旧前端产物 ${path}`);
    }
    if (needsBrotliSidecar(path) && !hasFile(directory, path + '.br')) {
      throw new Error(`缺少 Brotli 旁车 ${path}.br`);
    }
    if (path.endsWith('.br') || path === manifestName) continue;
    const entry = expected.get(`/${path}`);
    if (!entry && path.startsWith('doc/')) continue;
    if (!entry) throw new Error(`发布清单缺少 ${path}`);
    const actual = digest(directory, path);
    if (entry.sha256 !== actual.sha256 || entry.bytes !== actual.bytes) {
      throw new Error(`资产摘要或大小不匹配 ${path}`);
    }
    if (
      needsBrotliSidecar(path) &&
      sha256(brotliDecompressSync(readFileSync(join(directory, path + '.br')))) !== entry.sha256
    ) {
      throw new Error(`Brotli 旁车与原件不匹配 ${path}`);
    }
    expected.delete(entry.path);
  }
  if (expected.size) throw new Error(`发布缺少 ${[...expected.keys()].join('、')}`);
}

function assemble(staging: string, server: string | undefined) {
  checkRuntimeAssets(site);
  if (server && !statSync(server, { throwIfNoEntry: false })?.isFile()) {
    throw new Error(`缺少服务端程序 ${server}`);
  }
  const destination = join(staging, 'public');
  cpSync(site, destination, {
    recursive: true,
    filter(path) {
      const name = relative(site, path).split(sep).join('/');
      return (
        name !== 'pkg' &&
        name !== 'doc' &&
        name !== manifestName &&
        !legacyFiles.has(name) &&
        !/\.(?:br|wasm|map)$/.test(name)
      );
    },
  });
  if (server) {
    copyFileSync(server, join(staging, 'server'));
    chmodSync(join(staging, 'server'), 0o755);
  }
  const assets = files(destination)
    .sort()
    .map((path) => digest(destination, path));
  const lock = readFileSync(join(ROOT, 'Cargo.lock'));
  const manifest = {
    format_version: 2,
    release_id:
      process.env.YGG_BUILD_GIT_DESCRIBE ||
      revision('describe', '--tags', '--always', '--dirty') ||
      'unknown',
    generated_at: new Date().toISOString(),
    source: {
      git_hash: process.env.YGG_BUILD_GIT_HASH || revision('rev-parse', 'HEAD') || 'unknown',
      dirty: revision('status', '--porcelain').length > 0,
      cargo_lock_sha256: sha256(lock),
      cargo_lock_bytes: lock.length,
    },
    assets,
  };
  writeFileSync(join(destination, manifestName), JSON.stringify(manifest, null, 2) + '\n');
  console.log(`发布装配完成：${assets.length} 个资产（${manifest.release_id}）`);
}

function publish(staging: string, includeServer: boolean) {
  // 同一输出目录只允许一个进程切换产物，切换失败时从这里恢复旧版。
  const trash = join(out, '.release-publish');
  mkdirSync(trash);
  const done: string[] = [];
  let keepBackup = false;
  try {
    for (const name of includeServer ? ['public', 'server', 'hash.txt'] : ['public', 'hash.txt']) {
      const current = join(out, name);
      if (lstatSync(current, { throwIfNoEntry: false })) renameSync(current, join(trash, name));
      done.push(name);
      if (name !== 'hash.txt') renameSync(join(staging, name), current);
    }
  } catch (error) {
    keepBackup = true;
    for (const name of done.reverse()) {
      const current = join(out, name);
      rmSync(current, { recursive: true, force: true });
      const prior = join(trash, name);
      if (lstatSync(prior, { throwIfNoEntry: false })) renameSync(prior, current);
    }
    keepBackup = false;
    throw error;
  } finally {
    if (!keepBackup) rmSync(trash, { recursive: true, force: true });
  }
}

function buildServer(target: string | undefined) {
  const command = ['cargo', 'build', '--release', '--locked', '--bin', 'yggdrasil'];
  if (target) command.push('--target', target);
  const cargo = Bun.spawnSync([...command, '--message-format=json-render-diagnostics'], {
    cwd: ROOT,
    stderr: 'inherit',
  });
  if (!cargo.success) throw new Error(`Cargo 构建失败（${cargo.signalCode ?? cargo.exitCode}）`);

  // 由 Cargo 报告最终程序路径，兼容自定义 target-dir 和目标平台。
  let server: string | undefined;
  for (const line of cargo.stdout.toString().split('\n')) {
    if (!line.startsWith('{')) {
      if (line) console.log(line);
      continue;
    }
    const message = JSON.parse(line) as {
      reason: string;
      target?: { name: string; kind: string[] };
      executable?: string;
    };
    if (
      message.reason === 'compiler-artifact' &&
      message.target?.name === 'yggdrasil' &&
      message.target.kind.includes('bin') &&
      message.executable
    ) {
      server = message.executable;
    }
  }
  if (!server) throw new Error('Cargo 未报告 yggdrasil 程序的路径');
  return server;
}

if (args.includes('--verify')) {
  verify(join(out, 'public'));
  console.log(`发布校验通过（${out}）`);
} else {
  if (out === pathOption('--other-out')) throw new Error('主机和 musl 构建需要使用不同的发布目录');
  const fullPackage = args.includes('--package');
  const server = fullPackage ? buildServer(option('--target')) : pathOption('--server');
  mkdirSync(out, { recursive: true });
  const staging = mkdtempSync(join(out, '.staging-'));
  try {
    assemble(staging, server);
    if (fullPackage) {
      const destination = join(staging, 'public');
      const docs = pathOption('--docs');
      if (docs) cpSync(docs, join(destination, 'doc'), { recursive: true });
      const compression = Bun.spawnSync(
        [process.execPath, join(ROOT, 'scripts/precompress.ts'), destination],
        {
          cwd: ROOT,
          stdout: 'inherit',
          stderr: 'inherit',
        },
      );
      if (!compression.success) throw new Error('发布预压缩失败');
      verify(destination);
    }
    publish(staging, server !== undefined);
    if (fullPackage) console.log(`发布校验通过（${out}）`);
  } finally {
    rmSync(staging, { recursive: true, force: true });
  }
}
