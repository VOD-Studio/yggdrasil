//! 文章封面组件
//!
//! 在文章详情页渲染封面大图，使用 blur-up 双层结构与 lightbox.js 灯箱。
//! 封面为单张（data-single），不参与正文图集切换。

use leptos::prelude::*;

/// 文章封面组件。
///
/// Props：
/// - `src`：封面原图 URL
/// - `post_id`：参与文章共享过渡的文章 ID（可选）
/// - `eager`：首屏封面由浏览器按显示宽度优先加载
///
/// 渲染 `.blur-img` 结构，与正文图片一致；`data-single="true"` 标记为单张，
/// 由 `lightbox.js` 接管点击放大（原地缩放飞出 + 原图展示）。
/// 服务端读取真实尺寸写入 `--ar`，确保占位期间维持正确宽高比。
#[component]
pub fn PostCover(
    #[prop(into)] src: String,
    #[prop(optional, into)] post_id: MaybeProp<i32>,
    #[prop(optional)] eager: bool,
) -> impl IntoView {
    let CoverImage {
        source,
        placeholder,
        srcset,
        sizes,
        ratio_style,
    } = CoverImage::new(src, eager);
    let post_id = post_id.get_untracked();

    view! {
        <figure
            class="entry-cover"
            data-vt-post-id=post_id.map(|id| id.to_string())
            data-vt-role=post_id.map(|_| "cover")
        >
            <span class="blur-img entry-cover-blur lightbox-single" style=ratio_style>
                {placeholder.map(|src| view! { <img class="blur-img-placeholder" src=src alt=""/> })}
                <img
                    class="blur-img-full"
                    alt="封面图片"
                    fetchpriority=eager.then_some("high")
                    sizes=sizes
                    srcset=srcset
                    src=eager.then(|| source.clone())
                    data-src=source
                />
            </span>
        </figure>
    }
}

/// 封面缩放、渐进加载与真实宽高。阅读模板和组件共用同一组资源地址。
pub(crate) struct CoverImage {
    pub(crate) source: String,
    pub(crate) placeholder: Option<String>,
    pub(crate) srcset: Option<String>,
    pub(crate) sizes: Option<&'static str>,
    pub(crate) ratio_style: String,
}

impl CoverImage {
    pub(crate) fn new(source: String, eager: bool) -> Self {
        let upload = source.strip_prefix("/uploads/");
        #[cfg(feature = "server")]
        let ratio_style = upload
            .and_then(|path| path.split(['?', '#']).next())
            .and_then(crate::api::image::get_image_dimensions)
            .map(|(width, height)| format!("--ar:{width} / {height};"))
            .unwrap_or_default();
        #[cfg(not(feature = "server"))]
        let ratio_style = String::new();

        let placeholder = upload.map(|_| width_url(&source, 20));
        let srcset = (eager && upload.is_some()).then(|| {
            [480, 800, 1200]
                .map(|width| format!("{} {width}w", width_url(&source, width)))
                .join(", ")
        });
        let sizes = srcset
            .as_ref()
            .map(|_| "(max-width: 728px) calc(100vw - 3rem), 680px");
        let source = if upload.is_some() {
            width_url(&source, 1200)
        } else {
            source
        };
        Self {
            source,
            placeholder,
            srcset,
            sizes,
            ratio_style,
        }
    }
}

/// 替换已有的宽度参数，保留其余图片变换和版本参数。片段无需发送给图片服务。
fn width_url(src: &str, width: u16) -> String {
    let url = src.split('#').next().unwrap_or(src);
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let mut variant = format!("{path}?w={width}");
    for field in query
        .split('&')
        .filter(|field| !field.is_empty() && field.split('=').next() != Some("w"))
    {
        variant.push('&');
        variant.push_str(field);
    }
    variant
}

#[cfg(test)]
mod tests {
    use super::width_url;

    #[test]
    fn cover_width_preserves_other_image_parameters() {
        assert_eq!(
            width_url("/uploads/a.webp?w=900&format=webp&v=42#p", 480),
            "/uploads/a.webp?w=480&format=webp&v=42"
        );
        assert_eq!(width_url("/uploads/b.jpg", 20), "/uploads/b.jpg?w=20");
    }
}
