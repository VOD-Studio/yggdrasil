-- 后台按任意位置的关键字筛选和导出日志。GIN 支持原有的 ILIKE 匹配。
CREATE INDEX idx_logs_message_trgm ON logs USING GIN (message gin_trgm_ops);
