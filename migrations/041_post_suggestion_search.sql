-- 搜索面板按标题或摘要取候选，与全文索引分开，避免正文命中放大候选集。
CREATE INDEX idx_posts_suggestion_trgm
    ON posts USING GIN (title gin_trgm_ops, summary gin_trgm_ops)
    WHERE status = 'published' AND deleted_at IS NULL;
