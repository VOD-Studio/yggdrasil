//! Markdown 与文本处理工具。
//!
//! 提供移除 Markdown 标记、字数统计、自动生成摘要等功能。

/// 查找从 `start` 起配对的 Markdown 链接/图片语法 `[...](...)`，
/// 返回 `(内文字节起止, 闭合右括号后的字节位置)`。
/// 与原正则 `\[([^\]]*)\]\([^)]*\)` 行为一致。
#[inline]
fn match_bracket_paren(bytes: &[u8], open_bracket: usize) -> Option<(usize, usize, usize)> {
    debug_assert_eq!(bytes[open_bracket], b'[');
    let mut i = open_bracket + 1;
    while i < bytes.len() && bytes[i] != b']' {
        i += 1;
    }
    if i >= bytes.len() || bytes.get(i + 1) != Some(&b'(') {
        return None;
    }
    let text_start = open_bracket + 1;
    let text_end = i;
    let mut j = i + 2;
    while j < bytes.len() && bytes[j] != b')' {
        j += 1;
    }
    if j >= bytes.len() {
        return None;
    }
    Some((text_start, text_end, j + 1))
}

/// 将片段中非 `*`/`_` 的内容以合并空白的形式追加到 `out`。
fn push_normalized_fragment(s: &str, out: &mut String, pending_space: &mut bool) {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            // 链接文字内可能嵌套行内代码，保持与先去行内代码再解链接一致。
            b'`' => {
                if let Some(rel) = bytes[i + 1..].iter().position(|&b| b == b'`') {
                    i = i + 1 + rel + 1;
                    continue;
                }
                if *pending_space && !out.is_empty() {
                    out.push(' ');
                }
                *pending_space = false;
                out.push('`');
                i += 1;
            }
            b'*' | b'_' => {
                i += 1;
            }
            b if b < 0x80 => {
                if b.is_ascii_whitespace() {
                    *pending_space = true;
                } else {
                    if *pending_space && !out.is_empty() {
                        out.push(' ');
                    }
                    *pending_space = false;
                    out.push(b as char);
                }
                i += 1;
            }
            _ => {
                let ch = s[i..].chars().next().expect("UTF-8 字符边界有效");
                if ch.is_whitespace() {
                    *pending_space = true;
                } else {
                    if *pending_space && !out.is_empty() {
                        out.push(' ');
                    }
                    *pending_space = false;
                    out.push(ch);
                }
                i += ch.len_utf8();
            }
        }
    }
}

/// 去除 Markdown 标记，返回近似纯文本（单遍确定性扫描，零正则开销）。
///
/// 处理顺序语义与历史实现一致：代码块 → 行内代码 → 图片 → 链接（保留文字）→ 开头标题 → 加粗/斜体 → 合并空白。
pub fn strip_markdown(md: &str) -> String {
    let bytes = md.as_bytes();
    let mut out = String::with_capacity(md.len().min(4096));
    let mut pending_space = false;
    let mut heading_checked = false;
    let mut i = 0;

    while i < bytes.len() {
        // 1. 围栏代码块 ```...```
        if bytes[i..].starts_with(b"```") {
            if let Some(rel) = md[i + 3..].find("```") {
                i = i + 3 + rel + 3;
                continue;
            }
        }
        // 2. 行内代码 `...`
        if bytes[i] == b'`' {
            if let Some(rel) = bytes[i + 1..].iter().position(|&b| b == b'`') {
                i = i + 1 + rel + 1;
                continue;
            }
        }
        // 3. 图片 ![alt](url)
        if bytes[i] == b'!' && bytes.get(i + 1) == Some(&b'[') {
            if let Some((_, _, end)) = match_bracket_paren(bytes, i + 1) {
                i = end;
                continue;
            }
        }
        // 4. 文首标题 ^#{1,6}\s*（跳过前面的代码块/图片后再检查）
        if !heading_checked && out.is_empty() && !pending_space {
            heading_checked = true;
            if bytes[i] == b'#' {
                let mut hashes = 0usize;
                while i + hashes < bytes.len() && bytes[i + hashes] == b'#' && hashes < 6 {
                    hashes += 1;
                }
                i += hashes;
                while i < bytes.len() {
                    let ch = md[i..].chars().next().expect("UTF-8 边界有效");
                    if ch.is_whitespace() {
                        i += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                continue;
            }
        }
        // 5. 链接 [text](url) → 保留 text
        if bytes[i] == b'[' {
            if let Some((text_start, text_end, end)) = match_bracket_paren(bytes, i) {
                push_normalized_fragment(&md[text_start..text_end], &mut out, &mut pending_space);
                i = end;
                continue;
            }
        }
        // 6. 强调标记 * / _ 与空白折叠
        let b = bytes[i];
        if b == b'*' || b == b'_' {
            i += 1;
        } else if b < 0x80 {
            if b.is_ascii_whitespace() {
                pending_space = true;
            } else {
                if pending_space && !out.is_empty() {
                    out.push(' ');
                }
                pending_space = false;
                out.push(b as char);
            }
            i += 1;
        } else {
            let ch = md[i..].chars().next().expect("UTF-8 字符边界有效");
            if ch.is_whitespace() {
                pending_space = true;
            } else {
                if pending_space && !out.is_empty() {
                    out.push(' ');
                }
                pending_space = false;
                out.push(ch);
            }
            i += ch.len_utf8();
        }
    }

    out
}

/// 基于已去标记的纯文本统计有效字数。
///
/// 中文字符每个计 1；英文字母按连续字母串计 1 个词；空文本返回 1。
pub fn count_words_plain(plain: &str) -> u32 {
    let mut count = 0u32;
    let mut in_word = false;

    for c in plain.chars() {
        // CJK 统一表意文字范围（基本区）
        if c as u32 >= 0x4E00 && c as u32 <= 0x9FFF {
            count += 1;
            in_word = false;
        } else if c.is_alphabetic() {
            if !in_word {
                count += 1;
                in_word = true;
            }
        } else {
            in_word = false;
        }
    }
    count.max(1)
}

/// 统计 Markdown 文本的有效字数。
///
/// 中文字符每个计 1；英文字母按连续字母串计 1 个词。
/// 空文本返回 1，避免摘要或列表中出现 0 字的显示问题。
pub fn count_words(md: &str) -> u32 {
    count_words_plain(&strip_markdown(md))
}

/// 由字数估算阅读时长（分钟）。
///
/// 按每分钟 200 字计算，至少返回 1 分钟。
pub fn reading_time(word_count: u32) -> u32 {
    (word_count / 200).max(1)
}

/// 从已去标记的纯文本截取前 200 个字符作为自动摘要。
pub fn summary_from_plain(plain: &str) -> String {
    plain.chars().take(200).collect()
}

/// 自动生成文本摘要，取去除 Markdown 后的前 200 个字符。
pub fn auto_summary(md: &str) -> String {
    summary_from_plain(&strip_markdown(md))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_markdown_removes_code_blocks() {
        let input = "before```code here```after";
        assert_eq!(strip_markdown(input), "beforeafter");
    }

    #[test]
    fn strip_markdown_removes_inline_code() {
        assert_eq!(strip_markdown("text `code` more"), "text more");
    }

    #[test]
    fn strip_markdown_removes_images() {
        assert_eq!(strip_markdown("![alt](url)"), "");
    }

    #[test]
    fn strip_markdown_keeps_link_text() {
        assert_eq!(
            strip_markdown("[click me](https://example.com)"),
            "click me"
        );
    }

    #[test]
    fn strip_markdown_removes_headings() {
        assert_eq!(strip_markdown("## Hello"), "Hello");
    }

    #[test]
    fn strip_markdown_removes_bold_and_italic() {
        assert_eq!(
            strip_markdown("**bold** *italic* __bold__ _italic_"),
            "bold italic bold italic"
        );
    }

    #[test]
    fn strip_markdown_empty_input() {
        assert_eq!(strip_markdown(""), "");
    }

    #[test]
    fn strip_markdown_mixed() {
        let md = "# Title\n\nSome **bold** and `code` [link](url)\n\n![img](img.png)";
        let result = strip_markdown(md);
        assert_eq!(result, "Title Some bold and link");
    }

    #[test]
    fn count_words_english() {
        assert_eq!(count_words("hello world"), 2);
    }

    #[test]
    fn count_words_chinese() {
        assert_eq!(count_words("你好世界"), 4);
    }

    #[test]
    fn count_words_mixed() {
        let count = count_words("Hello 你好 world 世界");
        assert_eq!(count, 6);
    }

    #[test]
    fn count_words_with_markdown() {
        let count = count_words("# Hello **World**\n\nSome `code` here");
        assert_eq!(count, 4);
    }

    #[test]
    fn count_words_empty_returns_one() {
        assert_eq!(count_words(""), 1);
    }

    #[test]
    fn reading_time_defaults_to_one() {
        assert_eq!(reading_time(0), 1);
        assert_eq!(reading_time(1), 1);
        assert_eq!(reading_time(199), 1);
    }

    #[test]
    fn reading_time_scales_by_two_hundred() {
        assert_eq!(reading_time(200), 1);
        assert_eq!(reading_time(201), 1);
        assert_eq!(reading_time(400), 2);
        assert_eq!(reading_time(1000), 5);
    }

    #[test]
    fn auto_summary_truncates_at_200_chars() {
        let long_md: String = "a ".repeat(200);
        let summary = auto_summary(&long_md);
        assert_eq!(summary.chars().count(), 200);
    }

    #[test]
    fn auto_summary_short_input() {
        assert_eq!(auto_summary("short"), "short");
    }

    #[test]
    fn auto_summary_strips_markdown() {
        let summary = auto_summary("**bold** and `code`");
        assert_eq!(summary, "bold and");
    }
}
