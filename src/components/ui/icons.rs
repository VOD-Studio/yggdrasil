//! Lucide 图标（ISC 许可，见 `public/icons/LICENSE-lucide.txt`）。
//!
//! 全站统一 1.5 线宽、`currentColor` 描边，颜色随文字。图标数据由
//! `libs/shared/scripts/generate-icons.ts` 生成到 `icons_data.rs`。
#[path = "icons_data.rs"]
mod data;

pub use data::IconName;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_drawable_body() {
        for icon in IconName::ALL {
            let body = icon.body();
            assert!(body.starts_with('<'), "{} 没有图形", icon.slug());
            assert!(!body.contains("<script"), "{} 含脚本", icon.slug());
            assert!(!body.contains("stroke-width"), "{} 自带线宽", icon.slug());
        }
    }

    #[test]
    fn slugs_are_unique() {
        let mut slugs: Vec<_> = IconName::ALL.iter().map(|i| i.slug()).collect();
        slugs.sort_unstable();
        slugs.dedup();
        assert_eq!(slugs.len(), IconName::ALL.len());
    }
}
