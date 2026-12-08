#!/usr/bin/env bun
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { join } from 'node:path';

const base = process.env.ADMIN_BASE;
const artifacts = process.env.REGRESSION_ARTIFACT_DIR;
assert(base && artifacts, '请通过 scripts/regression.ts public-rpc 启动隔离站点');

const endpoints = [
  'get_site_settings',
  'get_site_card',
  'list_friend_links',
  'list_archive_posts',
  'posts_per_year',
  'list_tags',
  'get_changelog',
  'latest_release',
  'get_writing_guide',
  'get_showcase_data',
];
const headers = ['allow', 'cache-control', 'content-type', 'location', 'serverfnerror', 'vary'];
const referer = `${base}/friends?keep=1&__path=old&__err=old`;
const report = [];
for (const endpoint of endpoints) {
  const body = endpoint === 'list_archive_posts' ? '{"page":1}' : '{}';
  const cases = [
    { name: 'json', status: 200, body },
    { name: 'malformed', status: 500, body: '{' },
    { name: 'wrong-shape', status: 500, body: 'null' },
    { name: 'without-json-content-type', status: 200, body, contentType: 'text/plain' },
    { name: 'form', status: 302, body, accept: 'text/html', referer },
    { name: 'form-error', status: 302, body: '{', accept: 'text/html', referer },
    { name: 'form-no-referer', status: 302, body, accept: 'text/html' },
    { name: 'wrong-method', status: 405, method: 'GET' },
  ];
  if (endpoint === 'get_site_settings') {
    cases.push({ name: 'body-limit', status: 500, body: ' '.repeat(2 * 1024 * 1024 + 1) });
  }
  for (const entry of cases) {
    const requestHeaders = new Headers({
      Origin: base,
      'Content-Type': entry.contentType ?? 'application/json',
      Accept: entry.accept ?? 'application/json',
    });
    if (entry.referer) requestHeaders.set('Referer', entry.referer);
    const response: Response = await fetch(`${base}/api/${endpoint}`, {
      method: entry.method ?? 'POST',
      body: entry.body,
      headers: requestHeaders,
      redirect: 'manual',
    });
    const id = `${endpoint} ${entry.name}`;
    const payload = await response.text();
    assert.equal(response.status, entry.status, `${id}: ${payload.slice(0, 160)}`);
    report.push({
      id,
      status: response.status,
      headers: Object.fromEntries(
        headers.map((header) => [
          header,
          response.headers.get(header)?.replaceAll(base, 'https://baseline.test') ?? null,
        ]),
      ),
      bodySha256: createHash('sha256')
        .update(payload.replaceAll(base, 'https://baseline.test'))
        .digest('hex'),
    });
  }
}

if (process.env.REGRESSION_RPC_REFERENCE) {
  const expected = await Bun.file(process.env.REGRESSION_RPC_REFERENCE).json();
  assert.deepEqual(report, expected, '公开读取接口与正式发布包的响应不一致');
}
const output = join(artifacts, 'public-rpc.json');
await Bun.write(output, JSON.stringify(report, null, 2));
console.log(`公开读取接口 ${report.length} 个场景通过：${output}`);
