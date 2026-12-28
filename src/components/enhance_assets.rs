//! 根据正文 HTML 判定需要的语法高亮与数学公式样式。

const HIGHLIGHT_MARKER: &str = "<!--ygg-highlight-->";
const KATEX_MARKER: &str = "<!--ygg-katex-->";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct MarkdownStyles {
    pub(crate) highlight: bool,
    pub(crate) katex: bool,
}

impl MarkdownStyles {
    pub(crate) fn include(&mut self, other: Self) {
        self.highlight |= other.highlight;
        self.katex |= other.katex;
    }

    pub(crate) fn for_html(html: &str) -> Self {
        Self {
            highlight: html.contains("<pre>")
                || html.contains("<pre ")
                || html.contains(HIGHLIGHT_MARKER),
            katex: html.contains(r#"class="katex"#) || html.contains(KATEX_MARKER),
        }
    }

    pub(crate) fn highlight_css(self) -> Option<String> {
        self.highlight
            .then(|| crate::static_assets::url(crate::static_assets::HIGHLIGHT_CSS))
    }

    pub(crate) fn katex_css(self) -> Option<String> {
        self.katex
            .then(|| crate::static_assets::url(crate::static_assets::KATEX_CSS))
    }
}
