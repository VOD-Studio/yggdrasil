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
INSERT INTO comments(post_id,author_name,author_email,content_md,content_html,status,created_at,updated_at)
VALUES (2,'已审核','public@example.invalid','公开评论','<p>公开评论</p>','approved','2026-01-03','2026-01-03'),
       (2,'待审核','pending@example.invalid','待审正文','<p>待审正文</p>','pending','2026-01-03','2026-01-03');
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

const removed = [
  'get_site_settings',
  'get_site_card',
  'list_friend_links',
  'list_archive_posts',
  'list_published_posts',
  'get_posts_by_tag',
  'get_post_by_slug',
  'get_public_post_by_slug',
  'latest_post_outline',
  'recommend_for_path',
  'search_posts',
  'posts_per_year',
  'get_changelog',
  'latest_release',
  'get_writing_guide',
  'get_showcase_data',
  'list_notes',
  'list_notebook_entries',
  'recent_public_notes',
  'get_note',
  'note_stats',
  'get_note_context',
  'list_notebooks',
  'get_comments',
  'list_owned_notes',
  'get_post_by_id',
  'list_mcp_tokens',
];
for (const endpoint of removed) {
  const response: Response = await fetch(`${base}/api/${endpoint}`, {
    method: 'POST',
    headers: { Origin: base, 'Content-Type': 'application/json', Cookie: 'session=regression-admin' },
    body: '{}',
  });
  assert.equal(response.status, 404, endpoint);
}

const comments = await (await fetch(`${base}/api/article/comments/2`)).text();
assert(comments.includes('公开评论'));
assert(!comments.includes('待审正文'));
const entries = await (await fetch(`${base}/api/notes/book/1/entries-html`)).text();
assert(entries.includes('公开笔记'));
assert(!entries.includes('私密笔记'));
assert.equal((await fetch(`${base}/notes/rpc-private`)).status, 404);

const endpoints: [name: string, payload?: object, status?: number][] = [
  ['suggest_posts', { query: '协议' }],
  ['suggest_posts', { query: '%' }],
  ['suggest_posts', { query: '长'.repeat(101) }],
  ['list_tags'],
  ['check_pending_status', { ids: [2, 1, 999, 2] }],
  ['check_pending_status', { ids: [] }],
  [
    'create_comment',
    {
      post_id: 2,
      parent_id: null,
      author_name: '访客',
      author_email: 'reader@example.invalid',
      author_url: null,
      content_md: '测试评论',
      honeypot: '不可填',
    },
  ],
];
const headers = ['allow', 'cache-control', 'content-type', 'vary'];
const report = [];
for (const [endpoint, payload = {}, status = 200] of endpoints) {
  const body = JSON.stringify(payload);
  const cases = [
    { name: 'json', status, body },
    { name: 'malformed', status: 500, body: '{' },
    { name: 'wrong-shape', status: 500, body: 'null' },
    { name: 'without-json-content-type', status, body, contentType: 'text/plain' },
    { name: 'json-with-html-accept', status, body, accept: 'text/html' },
    { name: 'wrong-method', status: 405, method: 'GET' },
  ];
  if (endpoint === 'list_tags') {
    cases.push({ name: 'body-limit', status: 500, body: ' '.repeat(2 * 1024 * 1024 + 1) });
  }
  for (const entry of cases) {
    const requestHeaders = new Headers({
      Origin: base,
      'Content-Type': entry.contentType ?? 'application/json',
      Accept: entry.accept ?? 'application/json',
      'X-Real-IP': `192.0.2.${(report.length % 250) + 1}`,
    });
    const response: Response = await fetch(`${base}/api/${endpoint}`, {
      method: entry.method ?? 'POST',
      body: entry.body,
      headers: requestHeaders,
      redirect: 'manual',
    });
    const id = `${endpoint} ${body} ${entry.name}`;
    const payload = await response.text();
    assert.equal(response.status, entry.status, `${id}: ${payload.slice(0, 160)}`);
    assert(!response.headers.has('serverfnerror'));
    assert(!response.headers.has('location'));
    assert(!payload.includes('私密正文'), id);
    assert(!payload.includes('待审正文'), id);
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

// 搜索页面片段和建议接口各自验证可信代理限流。
for (const [endpoint, client, burst] of [
  ['/api/search/results-html?q=公开文章', '198.51.100.2', 5],
  ['/api/suggest_posts', '198.51.100.3', 30],
] as const) {
  const query = async (ip: string): Promise<boolean> => {
    const suggest = endpoint === '/api/suggest_posts';
    const response = await fetch(base + endpoint, {
      method: suggest ? 'POST' : 'GET',
      headers: { Origin: base, 'Content-Type': 'application/json', 'X-Real-IP': ip },
      body: suggest ? JSON.stringify({ query: '公开文章' }) : undefined,
    });
    assert.equal(response.status, 200, endpoint);
    if (suggest) {
      const result: { posts: { slug: string }[] } = await response.json();
      return result.posts.some((post) => post.slug === 'rpc-post');
    }
    return (await response.text()).includes('href="/post/rpc-post"');
  };
  assert(await query(client), endpoint);
  const responses = await Promise.all(Array.from({ length: burst * 2 }, () => query(client)));
  assert(responses.some((found) => !found), `${endpoint}: 同地址的突发请求未受限流`);
  assert(await query('198.51.100.4'), endpoint);
}

const submit = async (cookie?: string): Promise<Response> => {
  const headers = new Headers({
    Origin: base,
    'Content-Type': 'application/json',
    'User-Agent': 'Yggdrasil public RPC regression',
    'X-Real-IP': '198.51.100.10',
  });
  if (cookie) headers.set('Cookie', cookie);
  return fetch(`${base}/api/create_comment`, {
    method: 'POST',
    headers,
    body: JSON.stringify({
      post_id: 2,
      parent_id: 1,
      author_name: cookie ? '' : '公开访客',
      author_email: cookie ? '' : 'reader@example.invalid',
      author_url: null,
      content_md: '回复已审核评论',
      honeypot: '',
    }),
  });
};
const guest = await submit();
assert.equal(guest.status, 200);
const guestReply = await guest.json();
assert.equal(guestReply.message, '评论已提交，等待审核');
assert.equal(guestReply.depth, 1);
const duplicate = await submit();
assert.equal(duplicate.status, 200);
assert.equal((await duplicate.json()).error_code, 'duplicate');
const owner = await submit('session=regression-admin');
assert.equal(owner.status, 200);
const ownerReply = await owner.json();
assert.equal(ownerReply.message, '评论已发布');
assert.equal(ownerReply.depth, 1);
assert.equal(
  runPsqlSync(
    'ygg_browser_test',
    `SELECT id, status, coalesce(user_id, 0), ip_address, user_agent FROM comments WHERE id > 2 ORDER BY id`,
  ),
  `${guestReply.comment_id}|pending|0|198.51.100.10|Yggdrasil public RPC regression\n${ownerReply.comment_id}|approved|1|198.51.100.10|Yggdrasil public RPC regression`,
);

const output = join(artifacts, 'public-rpc.json');
await Bun.write(output, JSON.stringify(report, null, 2));
console.log(`公开接口 ${report.length} 个协议场景、${removed.length} 个退役接口及搜索限流、评论提交通过：${output}`);
