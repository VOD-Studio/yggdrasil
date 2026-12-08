//! 文章封面图片的尺寸与渐进加载资源。

/// 封面缩放、渐进加载与真实宽高。阅读与预览模板共用同一组资源地址。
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
        let ratio_style = upload
            .and_then(|path| path.split(['?', '#']).next())
            .and_then(crate::api::image::get_image_dimensions)
            .map(|(width, height)| format!("--ar:{width} / {height};"))
            .unwrap_or_default();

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
