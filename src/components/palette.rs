//! 搜索与命令面板的大小写无关高亮、匹配及摘要。

pub fn contains_ci(text: &str, query: &str) -> bool {
    let q = query.trim();
    q.is_empty() || text.to_lowercase().contains(&q.to_lowercase())
}

/// 按忽略大小写的命中切分文本，`true` 段需要高亮。按字符比较，中文与西文都适用。
pub fn highlight(text: &str, query: &str) -> Vec<(String, bool)> {
    let q: Vec<char> = query.trim().to_lowercase().chars().collect();
    let chars: Vec<char> = text.chars().collect();
    if q.is_empty() {
        return vec![(text.to_string(), false)];
    }
    let lower: Vec<char> = chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let mut out = Vec::new();
    let mut plain = String::new();
    let mut i = 0;
    while i < chars.len() {
        if i + q.len() <= chars.len() && lower[i..i + q.len()] == q[..] {
            if !plain.is_empty() {
                out.push((std::mem::take(&mut plain), false));
            }
            out.push((chars[i..i + q.len()].iter().collect(), true));
            i += q.len();
        } else {
            plain.push(chars[i]);
            i += 1;
        }
    }
    if !plain.is_empty() {
        out.push((plain, false));
    }
    out
}

/// 摘要片段：截取第一处命中前后 `radius` 个字，两端被截断时加省略号；
/// 没有命中时取开头。
pub fn snippet(text: &str, query: &str, radius: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let q: Vec<char> = query.trim().to_lowercase().chars().collect();
    let lower: Vec<char> = chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let hit = (!q.is_empty())
        .then(|| {
            (0..chars.len()).find(|&i| i + q.len() <= chars.len() && lower[i..i + q.len()] == q[..])
        })
        .flatten()
        .unwrap_or(0);
    let start = hit.saturating_sub(radius);
    let end = (hit + q.len() + radius).min(chars.len());
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.extend(&chars[start..end]);
    if end < chars.len() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlight_marks_every_case_insensitive_hit() {
        assert_eq!(
            highlight("Rust 与 rust", "RUST"),
            vec![
                ("Rust".into(), true),
                (" 与 ".into(), false),
                ("rust".into(), true)
            ]
        );
        assert_eq!(
            highlight("源码剖析", "剖析"),
            vec![("源码".into(), false), ("剖析".into(), true)]
        );
        assert_eq!(highlight("无命中", ""), vec![("无命中".into(), false)]);
    }

    #[test]
    fn snippet_centers_on_the_first_hit_with_ellipses() {
        let text = "一二三四五六七八九十命中词十一十二十三十四十五";
        assert_eq!(snippet(text, "命中", 3), "…八九十命中词十一…");
        assert_eq!(snippet("命中在开头", "命中", 2), "命中在开…");
        // 没有命中时取开头。
        assert_eq!(snippet("没有命中的一段话", "zz", 2), "没有命中…");
    }
}
