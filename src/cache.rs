//! 基于 moka 的内存缓存层。
//!
//! 仅在启用 `server` feature 时编译，为文章列表、标签、单篇文章、统计信息、
//! 评论、会话用户以及搜索结果提供按键缓存与失效能力。
//! 缓存使用 `std::sync::LazyLock` 全局实例，按不同业务数据设置独立的 TTL。

#![cfg(feature = "server")]

use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use moka::future::Cache;

use crate::api::error::{ApiError, AppError};
use crate::api::feed::{FeedCache, RenderedFeed};
use crate::api::posts::{
    ArchiveResponse, PostListResponse, PostOutline, PostSuggestion, YearCount,
};
use crate::models::comment::PublicComment;
use crate::models::friend_link::FriendLink;
use crate::models::note::{NoteStats, Notebook};
use crate::models::post::{PostListItem, PostStats, Tag};
use crate::models::public_post::PublicPost;
use crate::models::settings::{ImageCacheSettings, SecuritySettings, SiteSettings};
use crate::models::user::SessionUser;

// ============================================================================
// 笔记世代缓存（避免跨实例失效时在途旧查询回填新世代）
// ============================================================================

struct PublicNoteCache<T> {
    generation: AtomicU64,
    entries: Cache<u64, T>,
}

impl<T: Clone + Send + Sync + 'static> PublicNoteCache<T> {
    fn new() -> Self {
        Self {
            generation: AtomicU64::new(0),
            entries: Cache::builder()
                .max_capacity(2)
                .time_to_live(Duration::from_secs(60))
                .build(),
        }
    }

    async fn get(
        &self,
        load: impl std::future::Future<Output = Result<T, AppError>>,
    ) -> Result<T, ApiError> {
        self.entries
            .try_get_with(self.generation.load(Ordering::Acquire), async {
                load.await.map_err(ApiError::from)
            })
            .await
            .map_err(|error| (*error).clone())
    }

    fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

static NOTE_STATS_CACHE: LazyLock<PublicNoteCache<NoteStats>> = LazyLock::new(PublicNoteCache::new);
static PUBLIC_NOTEBOOKS_CACHE: LazyLock<PublicNoteCache<Vec<Notebook>>> =
    LazyLock::new(PublicNoteCache::new);

pub(crate) async fn note_stats() -> Result<NoteStats, ApiError> {
    NOTE_STATS_CACHE
        .get(crate::api::notes::store::stats(8))
        .await
}

pub(crate) async fn public_notebooks() -> Result<Vec<Notebook>, ApiError> {
    use crate::api::notes::store::{notebooks, Access};
    PUBLIC_NOTEBOOKS_CACHE.get(notebooks(Access::Public)).await
}

pub(crate) fn invalidate_note_stats() {
    NOTE_STATS_CACHE.invalidate();
}

pub(crate) fn invalidate_public_notebooks() {
    PUBLIC_NOTEBOOKS_CACHE.invalidate();
}

// ============================================================================
// 缓存 Key、统计与通用封装
// ============================================================================

/// 文章列表缓存键，区分分页列表与已发布总数。
#[derive(Debug, Clone, Hash, Eq, PartialEq)]
pub enum CacheKey {
    /// 已发布文章分页列表。
    PublishedPosts { page: i32, per_page: i32 },
    /// 已发布文章总数。
    TotalPublishedPosts,
}

/// 单个缓存的命中/未命中计数。
pub struct CacheStats {
    pub name: &'static str,
    hits: AtomicU64,
    misses: AtomicU64,
}

impl CacheStats {
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
        }
    }

    fn record<T>(&self, value: Option<T>) -> Option<T> {
        let counter = if value.is_some() {
            &self.hits
        } else {
            &self.misses
        };
        counter.fetch_add(1, Ordering::Relaxed);
        value
    }

    fn snapshot(&self, entry_count: u64) -> CacheStatSnapshot {
        let hits = self.hits.load(Ordering::Relaxed);
        let misses = self.misses.load(Ordering::Relaxed);
        let total = hits + misses;
        CacheStatSnapshot {
            name: self.name,
            entry_count,
            hits,
            misses,
            hit_rate: if total == 0 {
                0.0
            } else {
                hits as f64 / total as f64
            },
        }
    }
}

/// 缓存统计快照项（序列化给前端展示）。
#[derive(Debug)]
pub struct CacheStatSnapshot {
    pub name: &'static str,
    pub entry_count: u64,
    pub hits: u64,
    pub misses: u64,
    pub hit_rate: f64,
}

/// 缓存读世代令牌：未命中或查库前捕获，回填时与当前世代比对，
/// 确保失效前开始的查询无法把旧结果写回新世代。
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct CacheGen(u64);

/// 封装 `moka::future::Cache`、世代隔离与可选命中率统计。
pub struct TrackedCache<K, V> {
    generation: AtomicU64,
    inner: Cache<(u64, K), V>,
    stats: Option<CacheStats>,
}

type SlotCache<V> = TrackedCache<(), V>;

impl<K, V> TrackedCache<K, V>
where
    K: Eq + Hash + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    fn new(max_capacity: u64, ttl_secs: u64, stat_name: Option<&'static str>) -> Self {
        Self {
            generation: AtomicU64::new(0),
            inner: Cache::builder()
                .max_capacity(max_capacity)
                .time_to_live(Duration::from_secs(ttl_secs))
                .build(),
            stats: stat_name.map(CacheStats::new),
        }
    }

    pub(crate) fn generation(&self) -> CacheGen {
        CacheGen(self.generation.load(Ordering::Acquire))
    }

    async fn get(&self, key: K) -> (CacheGen, Option<V>) {
        let generation = self.generation();
        let value = self.inner.get(&(generation.0, key)).await;
        let value = match &self.stats {
            Some(stats) => stats.record(value),
            None => value,
        };
        (generation, value)
    }

    async fn insert(&self, generation: CacheGen, key: K, value: V) -> bool {
        if self.generation.load(Ordering::Acquire) != generation.0 {
            return false;
        }
        self.inner.insert((generation.0, key), value).await;
        true
    }

    async fn invalidate(&self, key: K) {
        let generation = self.generation.load(Ordering::Acquire);
        self.inner.invalidate(&(generation, key)).await;
    }

    pub fn invalidate_all(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.inner.invalidate_all();
    }

    fn snapshot(&self) -> Option<CacheStatSnapshot> {
        self.stats
            .as_ref()
            .map(|stats| stats.snapshot(self.inner.entry_count()))
    }
}

// ============================================================================
// 缓存实例声明（集中定义容量、TTL、统计名与标准读写 API）
// ============================================================================

macro_rules! define_caches {
    () => {};
    (
        slot $name:ident : $val:ty, cap = $cap:expr, ttl = $ttl:expr, stats = $stats:expr,
        get = $get:ident, set = $set:ident $(, gen = $gen:ident)? $(, invalidate = $inv:ident)? ;
        $($rest:tt)*
    ) => {
        static $name: LazyLock<SlotCache<$val>> =
            LazyLock::new(|| TrackedCache::new($cap, $ttl, $stats));
        pub async fn $get() -> (CacheGen, Option<$val>) {
            $name.get(()).await
        }
        pub async fn $set(generation: CacheGen, value: $val) {
            let _ = $name.insert(generation, (), value).await;
        }
        $(pub fn $gen() -> CacheGen {
            $name.generation()
        })?
        $(pub fn $inv() {
            $name.invalidate_all();
        })?
        define_caches!($($rest)*);
    };
    (
        mapped $vis:vis $name:ident : $key:ty => $val:ty, cap = $cap:expr, ttl = $ttl:expr, stats = $stats:expr,
        get = $get:ident ($arg:ident : $arg_ty:ty),
        set = $set:ident => $owned:expr $(, invalidate = $inv:ident)? ;
        $($rest:tt)*
    ) => {
        $vis static $name: LazyLock<TrackedCache<$key, $val>> =
            LazyLock::new(|| TrackedCache::new($cap, $ttl, $stats));
        pub async fn $get($arg: $arg_ty) -> (CacheGen, Option<$val>) {
            $name.get($owned).await
        }
        pub async fn $set(generation: CacheGen, $arg: $arg_ty, value: $val) {
            let _ = $name.insert(generation, $owned, value).await;
        }
        $(pub fn $inv() {
            $name.invalidate_all();
        })?
        define_caches!($($rest)*);
    };
    (
        keyed $name:ident : $key:ty => $val:ty, cap = $cap:expr, ttl = $ttl:expr, stats = $stats:expr
        $(, invalidate = $inv:ident)? ;
        $($rest:tt)*
    ) => {
        static $name: LazyLock<TrackedCache<$key, $val>> =
            LazyLock::new(|| TrackedCache::new($cap, $ttl, $stats));
        $(pub fn $inv() {
            $name.invalidate_all();
        })?
        define_caches!($($rest)*);
    };
}

define_caches! {
    // 单槽缓存
    slot TAG_LIST_CACHE: Vec<Tag>, cap = 50, ttl = 300, stats = Some("标签"),
        get = get_tag_list, set = set_tag_list, invalidate = invalidate_all_tags;
    slot FRIEND_LINKS_CACHE: Vec<FriendLink>, cap = 50, ttl = 300, stats = Some("友链"),
        get = get_friend_links, set = set_friend_links, invalidate = invalidate_friend_links;
    slot POST_STATS_CACHE: PostStats, cap = 10, ttl = 60, stats = Some("文章统计"),
        get = get_post_stats, set = set_post_stats, invalidate = invalidate_post_stats;
    // 管理后台需要较实时数据，TTL 仅 10 秒
    slot PENDING_COUNT_CACHE: i64, cap = 10, ttl = 10, stats = Some("待审评论数"),
        get = get_pending_count, set = set_pending_count;
    // 配置极少变更，但前台页脚每页读取，缓存兜底 DB
    slot SITE_SETTINGS_CACHE: SiteSettings, cap = 2, ttl = 600, stats = Some("站点配置"),
        get = get_site_settings, set = set_site_settings, invalidate = invalidate_site_settings;
    // 安全配置（CSRF/cookie/代理/会话）：TTL 仅作 DB 兜底，面板保存会主动失效
    slot SECURITY_SETTINGS_CACHE: SecuritySettings, cap = 2, ttl = 15, stats = None,
        get = get_security_settings, set = set_security_settings, gen = security_settings_generation;
    slot IMAGE_CACHE_SETTINGS_CACHE: ImageCacheSettings, cap = 2, ttl = 60, stats = None,
        get = get_image_cache_settings, set = set_image_cache_settings, gen = image_cache_settings_generation,
        invalidate = invalidate_image_cache_settings;
    // 日志 target 去重列表，避免每次打开日志查看器做全表 DISTINCT
    slot LOG_TARGETS_CACHE: Vec<String>, cap = 2, ttl = 60, stats = None,
        get = get_log_targets, set = set_log_targets, invalidate = invalidate_log_targets;
    // 关于页每年篇数与首页最新目录预览，随文章列表一起失效
    slot YEAR_COUNTS_CACHE: Vec<YearCount>, cap = 1, ttl = 60, stats = None,
        get = get_year_counts, set = set_year_counts;
    slot OUTLINE_CACHE: Option<PostOutline>, cap = 1, ttl = 60, stats = Some("最新目录"),
        get = get_latest_outline, set = set_latest_outline;

    // 按键缓存（标准单值读写）
    mapped ARCHIVE_CACHE: i32 => ArchiveResponse, cap = 100, ttl = 60, stats = None,
        get = get_archive(page: i32), set = set_archive => page;
    mapped SINGLE_POST_CACHE: String => PublicPost, cap = 200, ttl = 600, stats = Some("单篇文章"),
        get = get_post_by_slug(slug: &str), set = set_post_by_slug => slug.to_string();
    mapped COMMENT_CACHE: i32 => Vec<PublicComment>, cap = 200, ttl = 60, stats = Some("评论"),
        get = get_comments_by_post(post_id: i32), set = set_comments_by_post => post_id;
    mapped pub SESSION_CACHE: String => SessionUser, cap = 1000, ttl = 300, stats = Some("会话用户"),
        get = get_session_user(token_hash: &str), set = set_session_user => token_hash.to_string(),
        invalidate = invalidate_all_sessions;
    mapped SUGGEST_CACHE: String => Vec<PostSuggestion>, cap = 500, ttl = 30, stats = Some("搜索建议"),
        get = get_suggestions(query: &str), set = set_suggestions => normalize_search_key(query),
        invalidate = invalidate_suggestions;

    // 按键缓存（多参数值读写）
    keyed POST_LIST_CACHE: CacheKey => (Vec<PostListItem>, i64), cap = 100, ttl = 60, stats = Some("文章列表");
    keyed TAG_POSTS_CACHE: String => (Vec<PostListItem>, i64), cap = 100, ttl = 120, stats = Some("标签文章");
    keyed SEARCH_CACHE: String => PostListResponse, cap = 200, ttl = 10, stats = Some("搜索");
}

/// 全局 Feed 成品单槽，按内容世代失效，不设置周期 TTL。
static FEED_CACHE: LazyLock<FeedCache> = LazyLock::new(FeedCache::default);
static FEED_STATS: CacheStats = CacheStats::new("Feed");

/// 聚合所有缓存的统计快照（供 `get_server_status` 调用）。
pub fn cache_stats() -> Vec<CacheStatSnapshot> {
    [
        POST_LIST_CACHE.snapshot(),
        TAG_LIST_CACHE.snapshot(),
        SINGLE_POST_CACHE.snapshot(),
        POST_STATS_CACHE.snapshot(),
        TAG_POSTS_CACHE.snapshot(),
        COMMENT_CACHE.snapshot(),
        PENDING_COUNT_CACHE.snapshot(),
        SESSION_CACHE.snapshot(),
        SEARCH_CACHE.snapshot(),
        SUGGEST_CACHE.snapshot(),
        OUTLINE_CACHE.snapshot(),
        Some(FEED_STATS.snapshot(FEED_CACHE.entry_count())),
        FRIEND_LINKS_CACHE.snapshot(),
        SITE_SETTINGS_CACHE.snapshot(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

// ============================================================================
// 自定义读写与 Feed API
// ============================================================================

pub async fn get_post_list(key: &CacheKey) -> (CacheGen, Option<(Vec<PostListItem>, i64)>) {
    POST_LIST_CACHE.get(key.clone()).await
}

pub async fn set_post_list(
    generation: CacheGen,
    key: &CacheKey,
    posts: Vec<PostListItem>,
    total: i64,
) {
    let _ = POST_LIST_CACHE
        .insert(generation, key.clone(), (posts, total))
        .await;
}

pub async fn get_total_published_posts() -> (CacheGen, Option<i64>) {
    let (generation, value) = POST_LIST_CACHE.get(CacheKey::TotalPublishedPosts).await;
    (generation, value.map(|(_, total)| total))
}

pub async fn set_total_published_posts(generation: CacheGen, total: i64) {
    let _ = POST_LIST_CACHE
        .insert(generation, CacheKey::TotalPublishedPosts, (vec![], total))
        .await;
}

pub async fn get_posts_by_tag(tag: &str) -> (CacheGen, Option<(Vec<PostListItem>, i64)>) {
    TAG_POSTS_CACHE.get(tag.to_string()).await
}

pub async fn set_posts_by_tag(
    generation: CacheGen,
    tag: &str,
    posts: Vec<PostListItem>,
    total: i64,
) {
    let _ = TAG_POSTS_CACHE
        .insert(generation, tag.to_string(), (posts, total))
        .await;
}

pub async fn invalidate_session_user(token_hash: &str) {
    SESSION_CACHE.invalidate(token_hash.to_string()).await;
}

/// 规范化搜索查询键：trim、转小写、截断至 200 字符。
pub fn normalize_search_key(query: &str) -> String {
    query.trim().to_lowercase().chars().take(200).collect()
}

/// 同一世代内的并发未命中共用一次查询。旧世代的在途查询完成后只写入原有键。
pub(crate) async fn load_search_results(
    query: &str,
    load: impl std::future::Future<Output = Result<PostListResponse, ApiError>>,
) -> Result<PostListResponse, ApiError> {
    let normalized = normalize_search_key(query);
    let (generation, cached) = SEARCH_CACHE.get(normalized.clone()).await;
    if let Some(result) = cached {
        return Ok(result);
    }
    SEARCH_CACHE
        .inner
        .try_get_with((generation.0, normalized), load)
        .await
        .map_err(|error| (*error).clone())
}

pub fn invalidate_search_results() {
    SEARCH_CACHE.invalidate_all();
}

pub fn get_feed() -> (u64, Option<Arc<RenderedFeed>>) {
    let (generation, feed) = FEED_CACHE.snapshot();
    (generation, FEED_STATS.record(feed))
}

/// 读取 Feed 世代，不计缓存访问统计。
pub fn feed_generation() -> u64 {
    FEED_CACHE.generation()
}

/// 仅在内容世代未变化时发布 Feed 成品。
pub fn set_feed(expected_generation: u64, feed: Arc<RenderedFeed>) -> bool {
    FEED_CACHE.publish(expected_generation, feed)
}

/// 清空 Feed 成品并推进世代，阻止在途旧构建重新发布。
pub fn invalidate_feed() {
    FEED_CACHE.invalidate();
}

// ============================================================================
// 组合缓存失效
// ============================================================================

/// 失效安全配置缓存并顺带清空依赖 `APP_BASE_URL` 的 Feed 成品。
pub fn invalidate_security_settings() {
    SECURITY_SETTINGS_CACHE.invalidate_all();
    invalidate_feed();
}

/// 清空所有文章分页列表缓存，以及随列表失效的首页目录预览与每年篇数。
pub fn invalidate_post_lists() {
    ARCHIVE_CACHE.invalidate_all();
    POST_LIST_CACHE.invalidate_all();
    OUTLINE_CACHE.invalidate_all();
    YEAR_COUNTS_CACHE.invalidate_all();
}

/// 清空文章相关缓存，供文章域变更和全库变更复用。
pub fn invalidate_all_post_caches() {
    invalidate_post_lists();
    invalidate_all_tags();
    invalidate_post_stats();
    invalidate_search_results();
    invalidate_suggestions();
    invalidate_feed();
    SINGLE_POST_CACHE.invalidate_all();
    TAG_POSTS_CACHE.invalidate_all();
}

/// 清空公开评论和待审核计数缓存。
pub fn invalidate_all_comments() {
    COMMENT_CACHE.invalidate_all();
    PENDING_COUNT_CACHE.invalidate_all();
}

/// 清除由共享设置表派生的运行时缓存。
pub fn invalidate_shared_settings() {
    invalidate_site_settings();
    invalidate_security_settings();
    invalidate_image_cache_settings();
}

/// 数据库内容版本变化时清除本节点的派生数据；不再向数据库发通知，避免回路。
pub fn invalidate_shared_content() {
    invalidate_all_post_caches();
    invalidate_all_comments();
    invalidate_friend_links();
    invalidate_shared_settings();
    invalidate_note_stats();
    invalidate_public_notebooks();
    crate::ssr_cache::invalidate_ssr_all_public();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::post::PostStatus;
    use crate::models::user::UserRole;
    use serial_test::serial;

    fn sample_post_item(title: &str, slug: &str) -> PostListItem {
        let now = chrono::Utc::now();
        PostListItem {
            id: 1,
            author_id: 1,
            title: title.into(),
            slug: slug.into(),
            summary: None,
            status: PostStatus::Published,
            published_at: None,
            created_at: now,
            updated_at: now,
            deleted_at: None,
            tags: vec!["rust".into()],
            cover_image: None,
            reading_time: 1,
            word_count: 10,
        }
    }

    fn sample_public_post(id: i32, title: &str, slug: &str) -> PublicPost {
        let now = chrono::Utc::now();
        PublicPost {
            id,
            author_id: 1,
            title: title.into(),
            slug: slug.into(),
            summary: None,
            content_html: None,
            published_at: None,
            created_at: now,
            updated_at: now,
            tags: vec![],
            cover_image: None,
            reading_time: 1,
            word_count: 10,
            toc_html: None,
            prev_post: None,
            next_post: None,
        }
    }

    #[test]
    fn cache_key_equality_and_search_normalization() {
        let k1 = CacheKey::PublishedPosts {
            page: 1,
            per_page: 10,
        };
        assert_eq!(
            k1,
            CacheKey::PublishedPosts {
                page: 1,
                per_page: 10
            }
        );
        assert_ne!(
            k1,
            CacheKey::PublishedPosts {
                page: 2,
                per_page: 10
            }
        );

        for (raw, expected) in [
            ("  Rust ", "rust"),
            ("Rust", "rust"),
            ("  rust ", "rust"),
            ("", ""),
        ] {
            assert_eq!(normalize_search_key(raw), expected);
        }
        let normalized = normalize_search_key(&"a".repeat(250));
        assert_eq!(normalized.len(), 200);
        assert!(normalized.chars().all(|c| c == 'a'));
        assert_eq!(
            normalize_search_key("  Dioxus Fullstack "),
            normalize_search_key("dioxus fullstack")
        );
    }

    #[tokio::test]
    #[serial]
    async fn post_domain_caches_roundtrip_and_invalidation() {
        let key = CacheKey::PublishedPosts {
            page: 999,
            per_page: 99,
        };
        let (gen, _) = get_post_list(&key).await;
        set_post_list(
            gen,
            &key,
            vec![sample_post_item("List Item", "list-item")],
            1,
        )
        .await;
        let (_, hit) = get_post_list(&key).await;
        let (posts, total) = hit.expect("post list hit");
        assert_eq!(
            (posts.len(), posts[0].title.as_str(), total),
            (1, "List Item", 1)
        );

        let (gen, _) = get_tag_list().await;
        set_tag_list(
            gen,
            vec![Tag {
                id: 1,
                name: "rust".into(),
                post_count: 5,
            }],
        )
        .await;
        assert_eq!(
            get_tag_list().await.1.expect("tag list hit")[0].name,
            "rust"
        );

        let (gen, _) = get_post_by_slug("test").await;
        set_post_by_slug(gen, "test", sample_public_post(1, "Test", "test")).await;
        assert_eq!(
            get_post_by_slug("test")
                .await
                .1
                .expect("single post hit")
                .title,
            "Test"
        );
        SINGLE_POST_CACHE.invalidate("test".to_string()).await;
        assert!(get_post_by_slug("test").await.1.is_none());

        let (gen, _) = get_post_stats().await;
        set_post_stats(
            gen,
            PostStats {
                total: 10,
                drafts: 3,
                published: 7,
                trash: 2,
                recent_30d: 4,
                monthly_published: Vec::new(),
            },
        )
        .await;
        assert_eq!(
            get_post_stats().await.1.expect("post stats hit").total,
            10
        );

        let (gen, _) = get_posts_by_tag("renamed-tag").await;
        set_posts_by_tag(gen, "renamed-tag", vec![], 0).await;
        load_search_results("removed article", async {
            Ok(PostListResponse {
                posts: vec![sample_post_item("Removed Article", "removed-article")],
                total: 1,
            })
        })
        .await
        .unwrap();
        invalidate_all_post_caches();
        assert!(get_post_list(&key).await.1.is_none());
        assert!(get_posts_by_tag("renamed-tag").await.1.is_none());
        assert!(get_tag_list().await.1.is_none());
        assert_eq!(
            load_search_results("removed article", async {
                Ok(PostListResponse {
                    posts: vec![],
                    total: 0,
                })
            })
            .await
            .unwrap()
            .total,
            0
        );
    }

    #[tokio::test]
    #[serial]
    async fn comment_session_and_search_caches_roundtrip_and_invalidation() {
        let (gen, _) = get_comments_by_post(42).await;
        set_comments_by_post(
            gen,
            42,
            vec![PublicComment {
                id: 1,
                parent_id: None,
                depth: 0,
                author_name: "Alice".into(),
                author_url: None,
                avatar_url: "https://example.com/avatar".into(),
                is_author: false,
                content_html: Some("<p>Hello</p>".into()),
                created_at: "刚刚".into(),
                created_at_iso: "2026-01-01T00:00:00Z".into(),
            }],
        )
        .await;
        assert_eq!(
            get_comments_by_post(42)
                .await
                .1
                .expect("comments hit")
                .len(),
            1
        );
        COMMENT_CACHE.invalidate(42).await;
        assert!(get_comments_by_post(42).await.1.is_none());

        let (gen, _) = get_pending_count().await;
        set_pending_count(gen, 7).await;
        assert_eq!(get_pending_count().await.1, Some(7));
        PENDING_COUNT_CACHE.invalidate(()).await;
        assert!(get_pending_count().await.1.is_none());

        let user = SessionUser {
            id: 42,
            username: "cached_user".into(),
            email: "cached@example.com".into(),
            display_name: None,
            avatar_url: None,
            role: UserRole::Admin,
            created_at: chrono::Utc::now(),
            session_generation: 0,
        };
        let (gen, _) = get_session_user("sha256_token_hash").await;
        set_session_user(gen, "sha256_token_hash", user.clone()).await;
        let cached = get_session_user("sha256_token_hash")
            .await
            .1
            .expect("session hit");
        assert_eq!(cached, user);
        invalidate_session_user("sha256_token_hash").await;
        assert!(get_session_user("sha256_token_hash").await.1.is_none());

        load_search_results("Rust", async {
            Ok(PostListResponse {
                posts: vec![sample_post_item("Search Result", "search-result")],
                total: 1,
            })
        })
        .await
        .unwrap();
        let PostListResponse { posts, total } =
            load_search_results(" rust ", async { panic!("同一搜索词应该命中") })
                .await
                .unwrap();
        assert_eq!(
            (posts.len(), posts[0].title.as_str(), total),
            (1, "Search Result", 1)
        );
    }

    #[tokio::test]
    #[serial]
    async fn concurrent_searches_share_only_the_current_generation() {
        use tokio::sync::oneshot;

        let (started_tx, started_rx) = oneshot::channel();
        let (release_tx, release_rx) = oneshot::channel();
        let query = "search fill race";
        let first = tokio::spawn(load_search_results(query, async {
            started_tx.send(()).unwrap();
            release_rx.await.unwrap();
            Ok(PostListResponse {
                posts: vec![sample_post_item("Old", "old")],
                total: 1,
            })
        }));
        started_rx.await.unwrap();
        let mut joined = std::pin::pin!(load_search_results(" SEARCH FILL RACE ", async {
            panic!("并发搜索应共用旧世代查询")
        }));
        assert!(futures::poll!(joined.as_mut()).is_pending());

        invalidate_search_results();
        let current = load_search_results(query, async {
            Ok(PostListResponse {
                posts: vec![sample_post_item("New", "new")],
                total: 1,
            })
        })
        .await
        .unwrap();
        assert_eq!(current.posts[0].slug, "new");
        release_tx.send(()).unwrap();
        assert_eq!(first.await.unwrap().unwrap().posts[0].slug, "old");
        assert_eq!(joined.await.unwrap().posts[0].slug, "old");
        let after = load_search_results(query, async { panic!("旧世代不能覆盖新结果") })
            .await
            .unwrap();
        assert_eq!(after.posts[0].slug, "new");
    }

    #[tokio::test]
    #[serial]
    async fn stale_read_cannot_backfill_tracked_cache_after_invalidation() {
        invalidate_all_post_caches();
        let (stale_gen, hit) = get_post_by_slug("race-slug").await;
        assert!(hit.is_none());

        // 并发写入触发失效，推进世代。
        invalidate_all_post_caches();

        // 失效前开始的旧查询试图回填旧标题，必须被丢弃且不可被后续读取命中。
        set_post_by_slug(
            stale_gen,
            "race-slug",
            sample_public_post(1, "旧标题", "race-slug"),
        )
        .await;
        let (fresh_gen, after_stale) = get_post_by_slug("race-slug").await;
        assert!(after_stale.is_none());
        assert_ne!(fresh_gen, stale_gen);

        // 新世代写入后，旧世代再次尝试回填也不能覆盖新值。
        set_post_by_slug(
            fresh_gen,
            "race-slug",
            sample_public_post(1, "新标题", "race-slug"),
        )
        .await;
        set_post_by_slug(
            stale_gen,
            "race-slug",
            sample_public_post(1, "旧标题", "race-slug"),
        )
        .await;
        assert_eq!(
            get_post_by_slug("race-slug")
                .await
                .1
                .expect("fresh hit")
                .title,
            "新标题"
        );

        // 单槽配置缓存同理（包括直接捕获世代的强制写入路径）。
        let stale_sec_gen = security_settings_generation();
        invalidate_security_settings();
        set_security_settings(
            stale_sec_gen,
            SecuritySettings {
                app_base_url: "https://stale.example".into(),
                ..Default::default()
            },
        )
        .await;
        assert!(get_security_settings().await.1.is_none());
    }

    #[test]
    fn cache_stats_preserves_all_fourteen_names_in_order() {
        let names: Vec<&str> = cache_stats().into_iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            [
                "文章列表",
                "标签",
                "单篇文章",
                "文章统计",
                "标签文章",
                "评论",
                "待审评论数",
                "会话用户",
                "搜索",
                "搜索建议",
                "最新目录",
                "Feed",
                "友链",
                "站点配置",
            ]
        );
    }
}
