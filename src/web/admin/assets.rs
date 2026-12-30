//! 素材网格与详情按需渲染。列表只传显示字段，引用来源随选中的素材获取。

use askama::Template;
use axum::extract::{OriginalUri, Path, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Extension;
use serde::Deserialize;
use uuid::Uuid;

use crate::api::admin_stats;
use crate::api::assets::list::{self, AssetCard, AssetCardPage};
use crate::api::assets::types::ASSETS_PER_PAGE;
use crate::api::settings;
use crate::components::admin_layout::AdminPage;
use crate::db::pool::get_conn;
use crate::models::asset::{AssetDto, AssetFilter, AssetRef, AssetRefPostStatus, AssetSort};
use crate::models::settings::UploadSettings;
use crate::models::user::SessionUser;
use crate::routes::Route;
use crate::static_assets;
use crate::utils::format_bytes;
use crate::web::{render, Document};

use super::{auth_error, AdminShell};

pub(super) async fn page(uri: OriginalUri, user: Option<Extension<SessionUser>>) -> Response {
    let Some(Extension(user)) = user else {
        return auth_error(uri, AdminPage::Assets);
    };
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let (grid, counts, upload_settings) = tokio::join!(
        Grid::load(GridQuery {
            dock: Some(true),
            ..GridQuery::default()
        }),
        admin_stats::load_admin_nav_counts(),
        async {
            let Ok(client) = get_conn().await else {
                return UploadSettings::default();
            };
            settings::load_upload_settings(&client)
                .await
                .unwrap_or_default()
        }
    );
    render(&AssetDocument {
        doc: Document::new("Yggdrasil Blog", route),
        shell: AdminShell::new(AdminPage::Assets, Some(&user), counts.ok()),
        script: static_assets::url(static_assets::ADMIN_ASSETS_JS),
        grid,
        concurrency: upload_settings.concurrency,
        max_file_size_mb: upload_settings.max_file_size_mb,
    })
}

pub(super) async fn grid(
    user: Option<Extension<SessionUser>>,
    Query(query): Query<GridQuery>,
) -> Response {
    if user.is_none() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    render(&Grid::load(query).await)
}

pub(super) async fn detail(
    user: Option<Extension<SessionUser>>,
    Path(id): Path<String>,
) -> Response {
    if user.is_none() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let Ok(id) = Uuid::parse_str(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match list::load_asset_detail(id).await {
        Ok(Some(asset)) => render(&AssetDetail::new(asset)),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

#[derive(Default, Deserialize)]
pub(super) struct GridQuery {
    filter: Option<String>,
    q: Option<String>,
    sort: Option<String>,
    page: Option<i32>,
    dock: Option<bool>,
    active: Option<String>,
}

#[derive(Template)]
#[template(path = "admin/assets/admin_assets.html")]
struct AssetDocument<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    script: String,
    grid: Grid,
    concurrency: i32,
    max_file_size_mb: u32,
}

#[derive(Template)]
#[template(path = "admin/assets/admin_assets_grid.html")]
struct Grid {
    page: i32,
    data: Option<AssetCardPage>,
    first: Option<AssetDetail>,
    filtered: bool,
    orphans: bool,
}

impl Grid {
    async fn load(query: GridQuery) -> Self {
        let filter = match query.filter.as_deref() {
            Some("used") => AssetFilter::Used,
            Some("orphan") => AssetFilter::Orphan,
            _ => AssetFilter::All,
        };
        let sort = if query.sort.as_deref() == Some("size") {
            AssetSort::SizeDesc
        } else {
            AssetSort::CreatedDesc
        };
        let input = query.q.as_deref().unwrap_or_default();
        let page = query.page.unwrap_or(1).clamp(1, 100_000);
        let data = list::list_asset_cards(filter, input, sort, page).await.ok();
        let selected = data.as_ref().and_then(|data| {
            query
                .active
                .filter(|id| data.cards.iter().any(|card| &card.id == id))
                .or_else(|| {
                    query
                        .dock
                        .unwrap_or(false)
                        .then(|| data.cards.first().map(|asset| asset.id.clone()))
                        .flatten()
                })
                .and_then(|id| Uuid::parse_str(&id).ok())
        });
        let first = if let Some(id) = selected {
            list::load_asset_detail(id)
                .await
                .ok()
                .flatten()
                .map(AssetDetail::new)
        } else {
            None
        };
        Self {
            page,
            data,
            first,
            filtered: !input.is_empty(),
            orphans: filter == AssetFilter::Orphan,
        }
    }

    fn summary(&self) -> String {
        self.data.as_ref().map_or_else(String::new, |data| {
            let mut text = format!(
                "{} 张图片 · 已引用 {} · 未引用 {}",
                data.used + data.orphan,
                data.used,
                data.orphan
            );
            if data.purgeable > 0 {
                text.push_str(&format!(" · 可清理 {}", data.purgeable));
            }
            text
        })
    }

    fn count(&self, kind: &str) -> Option<i64> {
        self.data.as_ref().map(|data| match kind {
            "used" => data.used,
            "orphan" => data.orphan,
            _ => data.used + data.orphan,
        })
    }

    fn pages(&self) -> i32 {
        self.data.as_ref().map_or(1, |data| {
            ((data.total + i64::from(ASSETS_PER_PAGE) - 1) / i64::from(ASSETS_PER_PAGE))
                .clamp(1, 100_000) as i32
        })
    }

    fn range(&self, total: &i64) -> String {
        if self.pages() <= 1 {
            format!("共 {total} 张")
        } else {
            let count = i64::from(ASSETS_PER_PAGE);
            let first = i64::from(self.page - 1) * count + 1;
            let last = (i64::from(self.page) * count).min(*total);
            format!("第 {first}–{last} 张，共 {total} 张")
        }
    }

    fn purgeable(&self) -> i64 {
        self.data.as_ref().map_or(0, |data| data.purgeable)
    }

    fn purge_description(&self) -> String {
        self.data.as_ref().map_or_else(String::new, |data| format!(
            "{} 张上传满 7 天且没有任何引用的图片会被删除，释放 {}。上传不满 7 天的保留，以免误删还没保存的草稿里的图片。",
            data.purgeable,
            format_bytes(data.purgeable_bytes),
        ))
    }

    fn meta(&self, card: &AssetCard) -> String {
        let reference = match card.reference_type {
            1 => "笔记",
            2 => "文章",
            3 => "评论",
            4 => "头像",
            5 => "友链",
            _ => "未引用",
        };
        let format = format_bytes(card.size_bytes);
        if card.references > 1 {
            format!("{format} · {reference}等 {} 处", card.references)
        } else {
            format!("{format} · {reference}")
        }
    }
}

#[derive(Template)]
#[template(path = "admin/assets/admin_asset_detail.html")]
struct AssetDetail {
    file: AssetDto,
    size: String,
    references: Vec<RefDisplay>,
}

impl AssetDetail {
    fn new(file: AssetDto) -> Self {
        let size = format_bytes(file.asset.size_bytes);
        let references = file.refs.iter().map(RefDisplay::new).collect();
        Self {
            file,
            size,
            references,
        }
    }
}

struct RefDisplay {
    kind: String,
    label: String,
    url: Option<String>,
    blank: bool,
}

impl RefDisplay {
    fn new(reference: &AssetRef) -> Self {
        let (kind, label, url, blank) = match reference {
            AssetRef::Note { note_id, title } => (
                "笔记 · 含历史版本".into(),
                title.clone(),
                Some(Route::EditNote { id: *note_id }.to_string()),
                false,
            ),
            AssetRef::Post {
                post_id,
                title,
                slug,
                status,
            } => Self::post_ref("文章", title.clone(), *post_id, slug, *status, true),
            AssetRef::Comment {
                author_name,
                post_id,
                post_title,
                post_slug,
                post_status,
                ..
            } => Self::post_ref(
                "评论",
                format!("{author_name} 于《{post_title}》"),
                *post_id,
                post_slug,
                *post_status,
                false,
            ),
            AssetRef::UserAvatar { label, .. } => ("头像".into(), label.clone(), None, false),
            AssetRef::FriendAvatar { name, .. } => (
                "友链".into(),
                name.clone(),
                Some(Route::FriendsAdmin.to_string()),
                false,
            ),
        };
        Self {
            kind,
            label,
            url,
            blank,
        }
    }

    fn post_ref(
        kind: &str,
        label: String,
        id: i32,
        slug: &str,
        status: AssetRefPostStatus,
        show_status: bool,
    ) -> (String, String, Option<String>, bool) {
        let public = status == AssetRefPostStatus::Published;
        let mut kind = kind.to_owned();
        if let Some(status) = status.note().filter(|_| show_status) {
            kind.push_str(" · ");
            kind.push_str(status);
        }
        let url = if public {
            Route::PostDetail {
                slug: slug.to_owned(),
            }
        } else {
            Route::WriteEdit { id }
        };
        (kind, label, Some(url.to_string()), public)
    }
}
