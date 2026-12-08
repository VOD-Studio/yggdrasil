/// 面包屑中的一级。最后一级是当前页（不可点击，标 `aria-current`）；中间级 `to` 为
/// `None` 时是不可点击的分组名（如后台的「内容」）。
///
/// `to` 是站内路径（`<a href>`），原先泛型的 `Route` 由调用方 `.to_string()` 转成地址；
/// [`Crumb::link`] 直接接受任何 `ToString`（含 `Route`）。
#[derive(Clone, Debug, PartialEq)]
pub struct Crumb {
    pub label: String,
    pub to: Option<String>,
}

impl Crumb {
    pub fn link(label: impl Into<String>, to: impl ToString) -> Self {
        Self {
            label: label.into(),
            to: Some(to.to_string()),
        }
    }

    pub fn current(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            to: None,
        }
    }

    /// 不可点击的中间级（分组名）。
    pub fn text(label: impl Into<String>) -> Self {
        Self::current(label)
    }
}
