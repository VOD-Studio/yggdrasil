import assert from 'node:assert/strict';
import { median, summarize } from './bench-statistics';

export const NOTES_ROUTE = '/notes';
export const NOTEBOOK_ROUTE = '/notes/book/1';
const NOTEBOOK_PAGE = '/api/notes/book/1/entries-html?page=2';
const LEGACY_NOTEBOOK_PAGE = '/api/list_notebook_entries';
const REORDER_ROUTE = '/api/reorder_notebook';
const SEARCH_ROUTE = '/api/search/results-html';
const LEGACY_SEARCH_ROUTE = '/api/search_posts';
const SUGGEST_ROUTE = '/api/suggest_posts';
const LOGS_ROUTE = '/admin/fragments/logs';
const UPDATE_ROUTE = '/api/update_post';
const REFILL_ROUTE = '/post/bench-refill';
const SEARCH_GROUPS = 9;
const SEARCH_POSTS = 6_000;
const LOG_COUNTS = { default: 100_000, maximum: 1_000_000 };
const LOG_SAMPLE_COUNT = 6;
const LOG_TARGETS = 24;
const LOG_ID_OFFSET = 1_000;
const LOG_RARE_OFFSET = 5_000;
const NOTE_COUNT = 44;
const BURST_SIZE = 16;
const SAVE_SAMPLES = 6;
const REORDER_OFFSET = 20_000;
const REORDER_SMALL = 100;
const REORDER_LARGE = 4_096;
const REORDER_LARGEST = 8_192;
const TAG_NAMES = Array.from({ length: 16 }, (_, i) => `bench-tag-${i + 1}`);
const NOTES_MARKER = '基准笔记正文';
const REFILL_MARKER = '基准回填正文';
const NOTE_MARKER = '基准公开笔记本';

export const WORKLOADS = [
  { name: 'notes /notes', kind: 'notes', route: NOTES_ROUTE },
  { name: 'notes /notes/book/1', kind: 'notes', route: NOTEBOOK_ROUTE },
  { name: 'notes 笔记本下一页', kind: 'notes', route: NOTEBOOK_PAGE },
  {
    name: 'reorder 100 swap',
    kind: 'reorder',
    route: REORDER_ROUTE,
    book: 2,
    size: REORDER_SMALL,
    reverse: false,
  },
  {
    name: 'reorder 4096 swap',
    kind: 'reorder',
    route: REORDER_ROUTE,
    book: 3,
    size: REORDER_LARGE,
    reverse: false,
  },
  {
    name: 'reorder 4096 reverse',
    kind: 'reorder',
    route: REORDER_ROUTE,
    book: 3,
    size: REORDER_LARGE,
    reverse: true,
  },
  {
    name: 'reorder 8192 swap',
    kind: 'reorder',
    route: REORDER_ROUTE,
    book: 4,
    size: REORDER_LARGEST,
    reverse: false,
  },
  { name: 'search 搜索结果', kind: 'search', route: SEARCH_ROUTE },
  { name: 'search burst 搜索结果', kind: 'search-burst', route: SEARCH_ROUTE },
  { name: 'suggest 搜索面板稀有词', kind: 'suggest', route: SUGGEST_ROUTE, common: false },
  { name: 'suggest 搜索面板常见词', kind: 'suggest', route: SUGGEST_ROUTE, common: true },
  { name: 'logs rare 日志稀有词', kind: 'logs', route: LOGS_ROUTE, common: false },
  { name: 'logs common 日志常见词', kind: 'logs', route: LOGS_ROUTE, common: true },
  { name: 'logs page 日志首屏', kind: 'logs-page', route: '/admin/logs' },
  { name: 'markdown edit /api/update_post', kind: 'markdown', route: UPDATE_ROUTE },
  { name: 'write /api/update_post unchanged', kind: 'write', route: UPDATE_ROUTE, changed: false },
  { name: 'write /api/update_post changed', kind: 'write', route: UPDATE_ROUTE, changed: true },
  { name: 'cold /post/bench-refill', kind: 'cold', route: REFILL_ROUTE },
] as const;
export type Workload = (typeof WORKLOADS)[number];

export const FIXTURE_SCALE = {
  notes: NOTE_COUNT,
  notebookReorderSizes: [REORDER_SMALL, REORDER_LARGE, REORDER_LARGEST],
  searchPosts: SEARCH_POSTS,
  searchGroups: SEARCH_GROUPS,
  logRows: process.env.BENCH_LOG_SCALE === 'maximum' ? LOG_COUNTS.maximum : LOG_COUNTS.default,
  searchBurstConcurrency: BURST_SIZE,
  refillConcurrency: BURST_SIZE,
  tagWriteSamples: SAVE_SAMPLES,
};

export function workloadFixtures(workloads: Workload[], browser: boolean) {
  const has = (kind: Workload['kind']) => workloads.some((item) => item.kind === kind);
  const hasSearch = has('search') || has('search-burst') || has('suggest');
  const notes =
    (browser || has('notes')) &&
    `INSERT INTO notebooks(id, owner_id, title, is_public) VALUES(1, 1, '${NOTE_MARKER}', TRUE);
     INSERT INTO notes(id, owner_id, slug, version, published_version, published_at)
       SELECT g, 1, 'bench-note-'||g, 1, 1, NOW()-g*INTERVAL '1 minute'
       FROM generate_series(1, ${NOTE_COUNT}) g;
     INSERT INTO note_revisions(note_id, version, kind, title, content_md, content_html, toc_html, summary, tags, created_at)
       SELECT g, 1, CASE WHEN g%7=0 THEN 'topic' ELSE 'moment' END, '基准笔记 '||g,
         '${NOTES_MARKER}', '<p>${NOTES_MARKER} '||g||'</p>'||repeat('<p>重复段落用于测量笔记流传输。</p>', 45)||
         '<pre><code class="language-text">示例代码</code></pre>',
         CASE WHEN g%7=0 THEN '<ul><li><a href="#section">小节</a></li></ul>' ELSE '' END,
         '笔记摘要 '||g, ARRAY['基准'], NOW()-g*INTERVAL '1 minute'
       FROM generate_series(1, ${NOTE_COUNT}) g;
     INSERT INTO notebook_notes(notebook_id, note_id, position)
       SELECT 1, g, g FROM generate_series(1, ${NOTE_COUNT}) g;`;
  const reorder =
    has('reorder') &&
    `INSERT INTO notebooks(id, owner_id, title)
       VALUES (2, 1, '排序基准 100'), (3, 1, '排序基准 4096'), (4, 1, '排序基准 8192');
     INSERT INTO notes(id, owner_id, slug, version)
       SELECT ${REORDER_OFFSET}+g, 1, 'bench-reorder-'||g, 1 FROM generate_series(1, ${REORDER_LARGEST}) g;
     INSERT INTO note_revisions(note_id, version, kind, title, content_md, content_html, toc_html, summary)
       SELECT ${REORDER_OFFSET}+g, 1, 'moment', '排序基准 '||g, '正文', '<p>正文</p>', '', '正文'
       FROM generate_series(1, ${REORDER_LARGEST}) g;
     INSERT INTO notebook_notes(notebook_id, note_id, position)
       SELECT b.id, ${REORDER_OFFSET}+g, g-1
       FROM (VALUES (2, ${REORDER_SMALL}), (3, ${REORDER_LARGE}), (4, ${REORDER_LARGEST})) b(id, size)
       CROSS JOIN LATERAL generate_series(1, b.size) g;`;
  const tags =
    (hasSearch || has('write')) &&
    `INSERT INTO tags(id, name) SELECT 100+g, 'bench-tag-'||g FROM generate_series(1, 100) g;`;
  const search =
    hasSearch &&
    `INSERT INTO posts(id, author_id, title, slug, summary, content_md, content_html, status, published_at)
       SELECT 10000+g, 1, '基准搜索 benchsearch'||(g%${SEARCH_GROUPS})||' '||g, 'bench-search-'||g,
         '搜索摘要', repeat('代表性的正文检索语料与标点。', 24), '<p>搜索正文</p>',
         'published', NOW()-INTERVAL '90 days'-g*INTERVAL '1 second'
       FROM generate_series(1, ${SEARCH_POSTS}) g;
     INSERT INTO post_tags(post_id, tag_id)
       SELECT 10000+g, 101+(g+k)%100
       FROM generate_series(1, ${SEARCH_POSTS}) g CROSS JOIN generate_series(1, 8) k;`;
  const write =
    (has('write') || has('cold')) &&
    `INSERT INTO posts(id, author_id, title, slug, content_md, content_html, status, published_at)
       VALUES(70, 1, '基准标签保存', 'bench-tag-save', '正文。', '<p>正文。</p>', 'published', NOW()-INTERVAL '80 days');`;
  const writeTags =
    has('write') &&
    'INSERT INTO post_tags(post_id, tag_id) SELECT 70, 100+g FROM generate_series(1, 16) g;';
  const refill =
    has('cold') &&
    `INSERT INTO posts(id, author_id, title, slug, content_md, content_html, status, published_at)
       VALUES(71, 1, '${REFILL_MARKER}', 'bench-refill', '${REFILL_MARKER}',
         repeat('<p>${REFILL_MARKER}</p>', 15000), 'published', NOW()-INTERVAL '80 days');`;
  const logs =
    (has('logs') || has('logs-page')) &&
    `INSERT INTO settings (key, value) VALUES ('logs_max_rows', '${FIXTURE_SCALE.logRows}')
       ON CONFLICT (key) DO UPDATE SET value=EXCLUDED.value;
     INSERT INTO logs(id, ts, level, target, message)
       SELECT g+${LOG_ID_OFFSET}, date_trunc('day', NOW()) + g*INTERVAL '1 millisecond',
         CASE WHEN incident OR g%17=0 THEN 'WARN' ELSE 'INFO' END,
         'bench::worker_' || (g%${LOG_TARGETS}),
         CASE WHEN incident THEN 'Request failed: upstream deadline exceeded, incident=deadline-x' || (g-${LOG_RARE_OFFSET})
         ELSE 'Request completed method=GET path=/post/example status=200 duration_ms=' || (g%800) ||
              ' request_id=' || substr(md5(g::text), 1, 12) END
       FROM generate_series(1, ${FIXTURE_SCALE.logRows}) g
       CROSS JOIN LATERAL (SELECT g BETWEEN ${LOG_RARE_OFFSET + 1} AND ${LOG_RARE_OFFSET + LOG_SAMPLE_COUNT} AS incident) mark;
     SELECT setval('logs_id_seq', ${LOG_ID_OFFSET + FIXTURE_SCALE.logRows});`;
  return [notes, reorder, tags, search, write, writeTags, refill, logs].filter(Boolean).join('\n');
}

interface Sample {
  ttfbMs: number;
  elapsedMs: number;
  decodedBytes: number;
  cache: string | null;
}

export interface WorkloadRun {
  round: number;
  endpoint: string;
  samples: Sample[];
  sqlCalls: number;
  cacheMisses: number | null;
  burstMs: number | null;
  medianMs: number | null;
}

interface Target {
  native: boolean;
  base: string;
  sql: (source: string) => Promise<string>;
  token: string;
}

async function request(target: Target, route: string, input?: object, admin = false) {
  const headers: Record<string, string> = { 'Accept-Encoding': 'identity' };
  if (input) {
    headers.Origin = target.base;
    headers['Content-Type'] = 'application/json';
  }
  if (admin) headers.Cookie = `session=${target.token}`;
  const start = performance.now();
  const response = await fetch(target.base + route, {
    method: input ? 'POST' : 'GET',
    headers,
    body: input ? JSON.stringify(input) : undefined,
    signal: AbortSignal.timeout(30_000),
  });
  const ttfbMs = performance.now() - start;
  const body = await response.arrayBuffer();
  const sample: Sample = {
    ttfbMs,
    elapsedMs: performance.now() - start,
    decodedBytes: body.byteLength,
    cache: response.headers.get('x-ssr-cache'),
  };
  return { status: response.status, sample, text: () => new TextDecoder().decode(body) };
}

async function countQueries(target: Target, pattern: string) {
  return Number(
    await target.sql(
      `SELECT COALESCE(sum(calls), 0)::bigint FROM pg_stat_statements
      WHERE dbid=(SELECT oid FROM pg_database WHERE datname=current_database()) AND query ~* '${pattern}';`,
    ),
  );
}

async function saveTags(target: Target, tags: string[]) {
  const response = await request(
    target,
    UPDATE_ROUTE,
    {
      post_id: 70,
      title: '基准标签保存',
      slug: 'bench-tag-save',
      content_md: '正文。',
      status: 'published',
      tags,
      summary: null,
      cover_image: null,
    },
    true,
  );
  assert.equal(response.status, 200, UPDATE_ROUTE);
  assert.equal(JSON.parse(response.text()).success, true, UPDATE_ROUTE);
  return response.sample;
}

async function sampleNotes(target: Target, workload: Workload, samples: Sample[]) {
  const route = workload.route;
  const entries = route === NOTEBOOK_PAGE;
  let endpoint: string = route;
  if (entries && !target.native) {
    const probe = await request(target, LEGACY_NOTEBOOK_PAGE, { id: 1, page: 2 });
    endpoint = [404, 405].includes(probe.status) ? '/api/list_notes' : LEGACY_NOTEBOOK_PAGE;
  }
  const input =
    endpoint === LEGACY_NOTEBOOK_PAGE
      ? { id: 1, page: 2 }
      : endpoint === '/api/list_notes'
        ? { filter: { notebook_id: 1, page: 2 } }
        : undefined;
  const pattern = 'FROM (notes n|notebooks b|notebook_notes bn)';
  const before = await countQueries(target, pattern);
  for (let i = 0; i < 4; i++) {
    const response = await request(target, endpoint, input);
    assert.equal(response.status, 200, endpoint);
    if (entries && target.native) {
      assert.equal(response.text().match(/class="notebook-entry"/g)?.length, 20, endpoint);
      assert(response.text().includes(`data-total="${NOTE_COUNT}"`), endpoint);
    } else if (entries) {
      const body = JSON.parse(response.text());
      assert.equal(body.notes.length, 20, endpoint);
      assert.equal(body.total, NOTE_COUNT, endpoint);
    } else {
      assert(response.text().includes(route === NOTES_ROUTE ? NOTES_MARKER : NOTE_MARKER), route);
    }
    samples.push(response.sample);
  }
  return { endpoint, sqlCalls: (await countQueries(target, pattern)) - before };
}

function searchRequest(target: Target, query: string) {
  return target.native
    ? request(target, `${SEARCH_ROUTE}?q=${encodeURIComponent(query)}`)
    : request(target, LEGACY_SEARCH_ROUTE, { query });
}

function verifySearch(target: Target, text: string) {
  if (target.native) {
    assert.equal(text.match(/href="\/post\/bench-search-[^"]+"/g)?.length, 50, SEARCH_ROUTE);
    return;
  }
  const body = JSON.parse(text);
  assert.equal(body.posts.length, 50, LEGACY_SEARCH_ROUTE);
  assert(
    body.posts.every(
      (post: { slug: string; tags: string[] }) =>
        post.slug.startsWith('bench-search-') && post.tags.length === 8,
    ),
    LEGACY_SEARCH_ROUTE,
  );
}

async function sampleSearch(target: Target, samples: Sample[]) {
  const search = async (group: number) => {
    const response = await searchRequest(target, `benchsearch${group}`);
    assert.equal(response.status, 200);
    verifySearch(target, response.text());
    return response.sample;
  };
  await search(0);
  const pattern = 'word_similarity';
  const before = await countQueries(target, pattern);
  for (let i = 1; i < SEARCH_GROUPS; i++) samples.push(await search(i));
  const calls = (await countQueries(target, pattern)) - before;
  assert.equal(calls, samples.length, '每个搜索词应执行一次 PostgreSQL 检索');
  return calls;
}

async function sampleSearchBurst(target: Target, samples: Sample[]) {
  // 串行搜索基准使用带数字后缀的词。这个词本轮首次查询，能命中全部检索语料。
  const pattern = 'word_similarity';
  const before = await countQueries(target, pattern);
  const start = performance.now();
  const responses = await Promise.all(
    Array.from({ length: BURST_SIZE }, () => searchRequest(target, 'benchsearch')),
  );
  const burstMs = performance.now() - start;
  const calls = (await countQueries(target, pattern)) - before;
  const payload = responses[0].text();
  verifySearch(target, payload);
  for (const response of responses) {
    assert.equal(response.status, 200);
    assert.equal(response.text(), payload, '并发搜索结果应一致');
    samples.push(response.sample);
  }
  return { sqlCalls: calls, burstMs };
}

async function sampleSuggestions(target: Target, common: boolean, samples: Sample[]) {
  const suggest = async (i: number) => {
    const id = 1000 + i;
    const group = common ? i : id % SEARCH_GROUPS;
    const response = await request(target, SUGGEST_ROUTE, {
      query: common ? `benchsearch${group}` : `benchsearch${group} ${id}`,
    });
    assert.equal(response.status, 200, SUGGEST_ROUTE);
    const { posts } = JSON.parse(response.text());
    const expectedIds = common
      ? Array.from({ length: 8 }, (_, n) => (group || SEARCH_GROUPS) + n * SEARCH_GROUPS)
      : [id];
    assert.deepEqual(
      posts.map((post: { slug: string }) => post.slug),
      expectedIds.map((id) => `bench-search-${id}`),
    );
    assert(
      posts.every((post: { tags: string[] }) => post.tags.length === 8),
      SUGGEST_ROUTE,
    );
    return response.sample;
  };
  await suggest(0);
  const pattern = 'SELECT p.slug, p.title, p.summary, p.published_at';
  const before = await countQueries(target, pattern);
  for (let i = 1; i <= SAVE_SAMPLES; i++) samples.push(await suggest(i));
  const calls = (await countQueries(target, pattern)) - before;
  assert.equal(calls, samples.length, '每个建议关键词应执行一次 PostgreSQL 检索');
  return calls;
}

async function sampleLogs(target: Target, common: boolean, samples: Sample[]) {
  const history = async (i: number) => {
    const last = LOG_ID_OFFSET + FIXTURE_SCALE.logRows - i * 200;
    const query = new URLSearchParams(
      common
        ? { q: 'Request completed', before: String(last + 1) }
        : { q: `deadline-x${i}`, levels: 'ERROR,WARN,INFO' },
    );
    const response = await request(target, `${LOGS_ROUTE}?${query}`, undefined, true);
    assert.equal(response.status, 200, LOGS_ROUTE);
    const html = response.text();
    assert(html.includes('data-failed="false"'), LOGS_ROUTE);
    const ids = Array.from(html.matchAll(/data-id="(\d+)"/g), (match) => Number(match[1]));
    assert.deepEqual(
      ids,
      common
        ? Array.from({ length: 200 }, (_, n) => last - 199 + n)
        : [LOG_ID_OFFSET + LOG_RARE_OFFSET + i],
    );
    return response.sample;
  };
  if (common) await history(0);
  const pattern = 'SELECT id, ts, level, target, message FROM logs';
  const before = await countQueries(target, pattern);
  for (let i = 1; i <= LOG_SAMPLE_COUNT; i++) samples.push(await history(i));
  const calls = (await countQueries(target, pattern)) - before;
  assert.equal(calls, samples.length, '每页应执行一次日志查询');
  return calls;
}

async function sampleLogsPage(target: Target, samples: Sample[]) {
  const pattern = 'target FROM logs';
  const before = await countQueries(target, pattern);
  const response = await request(target, '/admin/logs', undefined, true);
  assert.equal(response.status, 200, '/admin/logs');
  const html = response.text();
  for (let n = 0; n < LOG_TARGETS; n++) {
    assert(html.includes(`value="bench::worker_${n}"`), `缺少日志模块 bench::worker_${n}`);
  }
  samples.push(response.sample);
  const calls = (await countQueries(target, pattern)) - before;
  assert.equal(calls, 1, '每轮首次打开日志页应查询一次模块列表');
  return calls;
}

async function sampleMarkdownEdit(target: Target, samples: Sample[]) {
  const slug = 'bench-all-features';
  const fixture = await Bun.file(
    new URL('../benches/fixtures/all-features.md', import.meta.url),
  ).text();
  const [postId, diagramCount] = (
    await target.sql(
      `SELECT id, regexp_count(content_html, 'class="mermaid-diagram"')
       FROM posts WHERE slug='${slug}';`,
    )
  )
    .split('|')
    .map(Number);
  assert(postId > 0 && diagramCount > 0, '基准文章应含已渲染的图表');
  const edit = async (revision: number) => {
    const response = await request(
      target,
      UPDATE_ROUTE,
      {
        post_id: postId,
        title: '基准：all-features',
        slug,
        content_md: `${fixture}\n\n基准正文改动 ${revision}\n`,
        status: 'published',
        tags: ['bench'],
        summary: null,
        cover_image: null,
      },
      true,
    );
    assert.equal(response.status, 200, UPDATE_ROUTE);
    assert.equal(JSON.parse(response.text()).success, true, UPDATE_ROUTE);
    return response.sample;
  };
  await edit(0);
  const pattern = '^UPDATE posts SET';
  const before = await countQueries(target, pattern);
  for (let i = 1; i <= SAVE_SAMPLES; i++) samples.push(await edit(i));
  const calls = (await countQueries(target, pattern)) - before;
  const stored = await target.sql(
    `SELECT regexp_count(content_html, 'class="mermaid-diagram"'), content_html LIKE '%基准正文改动 ${SAVE_SAMPLES}%'
     FROM posts WHERE id=${postId};`,
  );
  assert.equal(stored, `${diagramCount}|t`);
  return calls;
}

async function sampleReorder(
  target: Target,
  { book, size, reverse }: Extract<Workload, { kind: 'reorder' }>,
  samples: Sample[],
) {
  const original = Array.from({ length: size }, (_, i) => REORDER_OFFSET + i + 1);
  const changed = [...original];
  if (reverse) {
    changed.reverse();
  } else {
    const middle = size >> 1;
    [changed[middle - 1], changed[middle]] = [changed[middle], changed[middle - 1]];
  }
  const save = async (noteIds: number[]) => {
    const response = await request(target, REORDER_ROUTE, { id: book, note_ids: noteIds }, true);
    assert.equal(response.status, 200, response.text());
    return response.sample;
  };
  const verify = async (expected: number[]) => {
    const order = await target.sql(
      `SELECT json_agg(note_id ORDER BY position)
       FROM notebook_notes WHERE notebook_id=${book};`,
    );
    assert.deepEqual(JSON.parse(order), expected);
  };

  await save(original);
  const pattern = 'UPDATE notebook_notes';
  const before = await countQueries(target, pattern);
  for (let i = 0; i < 4; i++) {
    const order = i % 2 === 0 ? changed : original;
    samples.push(await save(order));
    await verify(order);
  }
  return (await countQueries(target, pattern)) - before;
}

async function sampleWrites(target: Target, changed: boolean, samples: Sample[]) {
  await saveTags(target, TAG_NAMES);
  const pattern =
    '^(INSERT INTO (post_tags|tags)|DELETE FROM post_tags|SELECT id FROM tags|SELECT t.name, t.id FROM tags)';
  const before = await countQueries(target, pattern);
  const alternate = [...TAG_NAMES.slice(0, -1), 'bench-tag-17'];
  let tags = TAG_NAMES;
  for (let i = 0; i < SAVE_SAMPLES; i++) {
    tags = changed && i % 2 === 0 ? alternate : TAG_NAMES;
    samples.push(await saveTags(target, tags));
  }
  const calls = (await countQueries(target, pattern)) - before;
  const saved = JSON.parse(
    await target.sql(
      'SELECT json_agg(t.name ORDER BY t.name) FROM tags t JOIN post_tags pt ON pt.tag_id=t.id WHERE pt.post_id=70;',
    ),
  );
  assert.deepEqual(saved, [...tags].sort());
  return calls;
}

async function sampleRefill(target: Target, samples: Sample[]) {
  const initial = await request(target, REFILL_ROUTE);
  assert.equal(initial.status, 200, REFILL_ROUTE);
  const warm = await request(target, REFILL_ROUTE);
  assert.equal(warm.sample.cache, 'HIT', REFILL_ROUTE);
  // 同一实例更新已发布的文章后同步失效公开 HTML。失效后直接发出并发请求。
  await saveTags(target, []);
  const pattern = 'FROM posts';
  const before = await countQueries(target, pattern);
  const start = performance.now();
  const responses = await Promise.all(
    Array.from({ length: BURST_SIZE }, () => request(target, REFILL_ROUTE)),
  );
  const burstMs = performance.now() - start;
  const calls = (await countQueries(target, pattern)) - before;
  for (const response of responses) {
    assert.equal(response.status, 200, REFILL_ROUTE);
    assert(['HIT', 'MISS'].includes(response.sample.cache ?? ''), REFILL_ROUTE);
    assert(response.text().includes(REFILL_MARKER), REFILL_ROUTE);
    samples.push(response.sample);
  }
  const cacheMisses = samples.filter((sample) => sample.cache === 'MISS').length;
  assert(cacheMisses > 0, '并发回填必须从失效状态开始');
  return { cacheMisses, burstMs, sqlCalls: calls };
}

export async function measureWorkload(
  target: Target,
  workload: Workload,
  round: number,
): Promise<WorkloadRun> {
  const samples: Sample[] = [];
  let endpoint: string = workload.route;
  if (!target.native && endpoint === SEARCH_ROUTE) endpoint = LEGACY_SEARCH_ROUTE;
  let sqlCalls: number;
  let cacheMisses = null;
  let burstMs = null;
  switch (workload.kind) {
    case 'notes':
      ({ endpoint, sqlCalls } = await sampleNotes(target, workload, samples));
      break;
    case 'search':
      sqlCalls = await sampleSearch(target, samples);
      break;
    case 'search-burst':
      ({ sqlCalls, burstMs } = await sampleSearchBurst(target, samples));
      break;
    case 'suggest':
      sqlCalls = await sampleSuggestions(target, workload.common, samples);
      break;
    case 'logs':
      sqlCalls = await sampleLogs(target, workload.common, samples);
      break;
    case 'logs-page':
      sqlCalls = await sampleLogsPage(target, samples);
      break;
    case 'markdown':
      sqlCalls = await sampleMarkdownEdit(target, samples);
      break;
    case 'reorder':
      sqlCalls = await sampleReorder(target, workload, samples);
      break;
    case 'write':
      sqlCalls = await sampleWrites(target, workload.changed, samples);
      break;
    case 'cold':
      ({ cacheMisses, burstMs, sqlCalls } = await sampleRefill(target, samples));
      break;
  }
  return {
    round,
    endpoint,
    samples,
    sqlCalls,
    cacheMisses,
    burstMs,
    medianMs: median(samples.map((sample) => sample.elapsedMs)),
  };
}

export function summarizeWorkload(runs: WorkloadRun[]) {
  return {
    elapsedMs: summarize(runs.map((run) => run.medianMs)),
    ttfbMs: summarize(runs.map((run) => median(run.samples.map((sample) => sample.ttfbMs)))),
    decodedBytes: summarize(
      runs.map((run) => median(run.samples.map((sample) => sample.decodedBytes))),
    ),
    sqlCallsPerRequest: summarize(runs.map((run) => run.sqlCalls / run.samples.length)),
    cacheMisses: summarize(runs.map((run) => run.cacheMisses)),
    burstMs: summarize(runs.map((run) => run.burstMs)),
  };
}
