#!/usr/bin/env bun
// 从构建好的静态目录装配发布包，并校验原件与预压缩资源。
import { createHash } from 'node:crypto';
import {
  chmodSync,
  copyFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { join, relative, resolve, sep } from 'node:path';
import { brotliDecompressSync } from 'node:zlib';

interface Asset {
  path: string;
  sha256: string;
  bytes: number;
}

const ROOT = resolve(import.meta.dir, '..');
const args = process.argv.slice(2);

if (args.includes('--help') || args.includes('-h')) {
  console.log(
    '用法：bun scripts/build-release.ts [--out DIR] [--site DIR] [--server FILE] [--verify]',
  );
  process.exit(0);
}

function flag(name: string, fallback: string) {
  const index = args.indexOf(name);
  return index >= 0 && args[index + 1] && !args[index + 1].startsWith('--')
    ? resolve(ROOT, args[index + 1])
    : fallback;
}

const out = flag('--out', join(ROOT, 'target/release-dist'));
const site = flag('--site', join(ROOT, 'public'));
const server = flag('--server', '');
const manifestName = 'release-manifest.json';
const compressible = /\.(?:js|css|svg|html|json|xml|webmanifest)$/;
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
    if (compressible.test(path) && !hasFile(directory, path + '.br')) {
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
      compressible.test(path) &&
      sha256(brotliDecompressSync(readFileSync(join(directory, path + '.br')))) !== entry.sha256
    ) {
      throw new Error(`Brotli 旁车与原件不匹配 ${path}`);
    }
    expected.delete(entry.path);
  }
  if (expected.size) throw new Error(`发布缺少 ${[...expected.keys()].join('、')}`);
  console.log(`发布校验通过（${out}）`);
}

if (args.includes('--verify')) {
  verify(join(out, 'public'));
} else {
  checkRuntimeAssets(site);
  if (server && !statSync(server, { throwIfNoEntry: false })?.isFile()) {
    throw new Error(`缺少服务端程序 ${server}`);
  }

  mkdirSync(out, { recursive: true });
  const staging = join(out, `.staging-${process.pid}`);
  const trash = join(out, `.trash-${process.pid}`);
  mkdirSync(staging);
  mkdirSync(trash);
  const done: string[] = [];
  try {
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

    // 逐项切换已完整装配的产物。失败时先恢复配对的上一版。
    for (const name of server ? ['public', 'server', 'hash.txt'] : ['public', 'hash.txt']) {
      const current = join(out, name);
      if (existsSync(current)) renameSync(current, join(trash, name));
      done.push(name);
      if (name !== 'hash.txt') renameSync(join(staging, name), current);
    }
    console.log(`发布装配完成：${assets.length} 个资产（${manifest.release_id}）`);
  } catch (error) {
    for (const name of done.reverse()) {
      const current = join(out, name);
      if (existsSync(current)) rmSync(current, { recursive: true, force: true });
      const prior = join(trash, name);
      if (existsSync(prior)) renameSync(prior, current);
    }
    throw error;
  } finally {
    rmSync(staging, { recursive: true, force: true });
    rmSync(trash, { recursive: true, force: true });
  }
}
