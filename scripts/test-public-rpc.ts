#!/usr/bin/env bun
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { join } from 'node:path';
import { runPsqlSync } from './lib/test-env.ts';

const base = process.env.ADMIN_BASE;
const artifacts = process.env.REGRESSION_ARTIFACT_DIR;
assert(base && artifacts, '请通过 scripts/regression.ts public-rpc 启动隔离站点');

runPsqlSync(
  'ygg_browser_test',
  `
INSERT INTO posts(id,author_id,title,slug,summary,content_md,content_html,toc_html,status,word_count,reading_time,published_at,created_at,updated_at)
VALUES (2,1,'公开文章','rpc-post','摘要','# 第一节','<h2 id="one">第一节</h2>','<ul><li><a href="#one">第一节</a></li></ul>','published',100,1,'2026-01-02','2026-01-01','2026-01-02');
INSERT INTO tags(id,name) VALUES (1,'协议');
INSERT INTO post_tags(post_id,tag_id) VALUES (2,1);
INSERT INTO notes(id,owner_id,slug,version,published_version,published_at,created_at,updated_at)
VALUES (1,1,'rpc-note',1,1,'2026-01-02','2026-01-01','2026-01-02'),
       (2,1,'rpc-private',1,NULL,NULL,'2026-01-01','2026-01-02');
INSERT INTO note_revisions(note_id,version,kind,title,content_md,content_html,toc_html,created_at)
VALUES (1,1,'topic','公开笔记','公开正文','<p>公开正文</p>','','2026-01-02'),
       (2,1,'moment','私密笔记','私密正文','<p>私密正文</p>','','2026-01-02');
INSERT INTO notebooks(id,owner_id,title,is_public,updated_at)
VALUES (1,1,'公开笔记本',TRUE,'2026-01-02');
INSERT INTO notebook_notes(notebook_id,note_id,position) VALUES (1,1,1),(1,2,2);
`,
);

const endpoints: [name: string, payload?: object, status?: number][] = [
  ['get_site_settings'],
  ['get_site_card'],
  ['list_friend_links'],
  ['list_archive_posts', { page: 1 }],
  ['list_published_posts', { page: 1, per_page: 12 }],
  ['get_posts_by_tag', { tag_name: '协议' }],
  ['get_post_by_slug', { slug: 'rpc-post' }],
  ['get_public_post_by_slug', { slug: 'rpc-post' }],
  ['latest_post_outline'],
  ['recommend_for_path', { path: '/post/rpc' }],
  ['search_posts', { query: '  公开文章  ' }],
  ['search_posts', { query: ' ' }],
  ['search_posts', { query: '长'.repeat(201) }],
  ['suggest_posts', { query: '协议' }],
  ['suggest_posts', { query: '%' }],
  ['suggest_posts', { query: '长'.repeat(101) }],
  ['posts_per_year'],
  ['list_tags'],
  ['get_changelog'],
  ['latest_release'],
  ['get_writing_guide'],
  ['get_showcase_data'],
  ['list_notes', { filter: {} }],
  ['list_notebook_entries', { id: 1, page: 1 }],
  ['recent_public_notes'],
  ['get_note', { slug: 'rpc-note' }],
  ['get_note', { slug: 'rpc-private' }, 500],
  ['note_stats'],
  ['get_note_context', { slug: 'rpc-note', book: 1 }],
  ['list_notebooks'],
];
const headers = ['allow', 'cache-control', 'content-type', 'location', 'serverfnerror', 'vary'];
const referer = `${base}/friends?keep=1&__path=old&__err=old`;
const report = [];
for (const [endpoint, payload = {}, status = 200] of endpoints) {
  const body = JSON.stringify(payload);
  const cases = [
    { name: 'json', status, body },
    { name: 'malformed', status: 500, body: '{' },
    { name: 'wrong-shape', status: 500, body: 'null' },
    { name: 'without-json-content-type', status, body, contentType: 'text/plain' },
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
      'X-Real-IP': `192.0.2.${(report.length % 250) + 1}`,
    });
    if (entry.referer) requestHeaders.set('Referer', entry.referer);
    const response: Response = await fetch(`${base}/api/${endpoint}`, {
      method: entry.method ?? 'POST',
      body: entry.body,
      headers: requestHeaders,
      redirect: 'manual',
    });
    const id = `${endpoint} ${body} ${entry.name}`;
    const payload = await response.text();
    assert.equal(response.status, entry.status, `${id}: ${payload.slice(0, 160)}`);
    assert(!payload.includes('私密正文'), id);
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

// 使用测试环境配置的可信代理和独立地址，分别验证两个限流桶的空响应。
for (const [endpoint, client, burst] of [
  ['search_posts', '198.51.100.2', 5],
  ['suggest_posts', '198.51.100.3', 30],
] as const) {
  const query = async (ip: string): Promise<string[]> => {
    const response: Response = await fetch(`${base}/api/${endpoint}`, {
      method: 'POST',
      headers: { Origin: base, 'Content-Type': 'application/json', 'X-Real-IP': ip },
      body: JSON.stringify({ query: '公开文章' }),
    });
    assert.equal(response.status, 200, endpoint);
    const result: { posts: { slug: string }[] } = await response.json();
    return result.posts.map((post) => post.slug);
  };
  assert.deepEqual(await query(client), ['rpc-post'], endpoint);
  const responses = await Promise.all(Array.from({ length: burst * 2 }, () => query(client)));
  assert(
    responses.some((posts) => !posts.length),
    `${endpoint}: 同地址的突发请求未受限流`,
  );
  assert.deepEqual(await query('198.51.100.4'), ['rpc-post'], endpoint);
}

if (process.env.REGRESSION_RPC_REFERENCE) {
  const expected = await Bun.file(process.env.REGRESSION_RPC_REFERENCE).json();
  assert.deepEqual(report, expected, '公开读取接口与正式发布包的响应不一致');
}
const output = join(artifacts, 'public-rpc.json');
await Bun.write(output, JSON.stringify(report, null, 2));
console.log(`公开读取接口 ${report.length} 个场景通过：${output}`);
