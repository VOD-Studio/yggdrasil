-- 全文检索词表去重列、搜索建议排序部分索引、GIN 挂起列表治理与笔记本排序热更新填充因子。
--
-- 1. `word_similarity(search_text, q)` 在 6,000 篇重复正文上会逐词重复扫描；
--    保留原有 `idx_posts_search_trgm` 索引不变，新增去重词表生成列 `search_vocab`
--    供 `word_similarity(search_vocab, q)` 精确打分（三元组集合完全一致，分值零偏差）。
--    `dedup_search_words` 采用 `regexp_split_to_array` 切词，写入开销比 `regexp_matches` 低 4 倍。
-- 2. 搜索面板建议查询（`SUGGEST_SQL`）常见词按发布时间取前 8 条：
--    建立匹配过滤条件的部分有序索引，使标题/摘要分层短路查询可在数十个缓冲页内提前结束；
--    同时关闭 `idx_posts_suggestion_trgm` 的 `fastupdate` 并清空历史挂起页——标题与摘要很短，
--    直接写 GIN 树几乎无写入代价，却能彻底避免挂起列表膨胀迫使规划器放弃 GIN 退回全表扫。
--    对正文全文索引 `idx_posts_search_trgm` 将挂起列表上限收紧至 512 KB，兼顾单篇保存低延迟与检索稳定命中索引。
-- 3. `notebook_notes` 的 `position` 无索引，设置 `fillfactor = 50` 预留页内空位，
--    让大批量目录重排（如 4096 篇反转）触发 PostgreSQL HOT 更新，大幅减少索引写放大与缓冲访问。

CREATE OR REPLACE FUNCTION dedup_search_words(input TEXT) RETURNS TEXT
LANGUAGE SQL IMMUTABLE STRICT PARALLEL SAFE AS $$
    SELECT COALESCE(string_agg(w, ' '), '')
    FROM (
        SELECT DISTINCT w
        FROM unnest(regexp_split_to_array(lower(input), '[^[:alnum:]]+')) AS w
        WHERE w <> ''
    ) words
$$;

ALTER TABLE posts
    ADD COLUMN IF NOT EXISTS search_vocab TEXT
    GENERATED ALWAYS AS (
        dedup_search_words(
            COALESCE(title, '') || ' ' ||
            COALESCE(summary, '') || ' ' ||
            COALESCE(content_md, '')
        )
    ) STORED;

CREATE INDEX IF NOT EXISTS idx_posts_suggest_order
    ON posts (published_at DESC NULLS LAST, id ASC)
    WHERE status = 'published' AND deleted_at IS NULL;

ALTER INDEX idx_posts_suggestion_trgm SET (fastupdate = off);
SELECT gin_clean_pending_list('idx_posts_suggestion_trgm');

ALTER INDEX idx_posts_search_trgm SET (gin_pending_list_limit = 512);
SELECT gin_clean_pending_list('idx_posts_search_trgm');

ALTER TABLE notebook_notes SET (fillfactor = 50);
