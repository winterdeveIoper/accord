//! Discord's Markdown as styled terminal text, and styled text in lines.

use ratatui::{
    style::{Color, Style, Stylize},
    text::{Line, Span},
};
use unicode_width::UnicodeWidthChar;
use yapfast_core::blocks::{self, Kind};

type Piece = (String, Style);

/// The inline marks, the longer before those they start with.
const MARKS: [&str; 7] = ["**", "__", "~~", "||", "`", "*", "_"];

/// `text` in lines of at most `limit` columns. Spoilers stay covered until
/// `reveal`. The text must be clean: this styles it and removes nothing.
pub fn markdown(text: &str, base: Style, limit: usize, reveal: bool) -> Vec<Line<'static>> {
    let Some(blocks) = blocks::split(text) else {
        return wrap(&inline(text, base, reveal), limit);
    };
    let mut lines = Vec::new();
    for block in blocks {
        let part = block.text(text);
        let pieces = match block.kind {
            Kind::Code => vec![(part.into_owned(), base.fg(Color::Green))],
            Kind::Heading(1) => inline(&part, base.bold().underlined(), reveal),
            Kind::Heading(_) => inline(&part, base.bold(), reveal),
            Kind::Subtext => inline(&part, base.dim(), reveal),
            Kind::Text => inline(&part, base, reveal),
        };
        let bar = if block.quoted { 2 } else { 0 };
        for mut line in wrap(&pieces, limit.saturating_sub(bar)) {
            if block.quoted {
                line.spans.insert(0, "▏ ".dim());
            }
            lines.push(line);
        }
    }
    lines
}

fn inline(text: &str, style: Style, reveal: bool) -> Vec<Piece> {
    let mut pieces = Vec::new();
    push_inline(text, style, reveal, &mut pieces);
    pieces
}

fn push_inline(text: &str, style: Style, reveal: bool, pieces: &mut Vec<Piece>) {
    let link = style.fg(Color::Blue).underlined();
    let mut plain = String::new();
    let mut at = 0;
    let mut before = ' ';
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        if c == '\\'
            && let Some(next) = rest[1..].chars().next()
            && next.is_ascii_punctuation()
        {
            plain.push(next);
            (before, at) = (next, at + 2);
            continue;
        }
        let (found, length) = if let Some((shown, address, length)) = named_link(rest) {
            let mut found = vec![(shown.to_owned(), link)];
            // Where it leads, as the text could claim to be anywhere.
            let host = address.split('/').nth(2).unwrap_or_default();
            found.push((format!(" ({host})"), style.dim()));
            (found, length)
        } else if rest.starts_with("https://") || rest.starts_with("http://") {
            let length = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>'))
                .unwrap_or(rest.len());
            (vec![(rest[..length].to_owned(), link)], length)
        } else if let Some((mark, inside)) = marked(rest, before) {
            let found = match mark {
                "`" => vec![(inside.to_owned(), style.fg(Color::Green))],
                "||" if !reveal => {
                    let cover = "░".repeat(crate::text::width(inside).max(1));
                    vec![(cover, style.dim())]
                }
                "**" => inline(inside, style.bold(), reveal),
                "__" => inline(inside, style.underlined(), reveal),
                "~~" => inline(inside, style.crossed_out(), reveal),
                "||" => inline(inside, style, reveal),
                _ => inline(inside, style.italic(), reveal),
            };
            (found, inside.len() + 2 * mark.len())
        } else {
            plain.push(c);
            (before, at) = (c, at + c.len_utf8());
            continue;
        };
        if !plain.is_empty() {
            pieces.push((std::mem::take(&mut plain), style));
        }
        pieces.extend(found);
        at += length;
        before = text[..at].chars().next_back().unwrap_or(' ');
    }
    if !plain.is_empty() {
        pieces.push((plain, style));
    }
}

/// The mark `text` starts with and what's inside it, if it's closed.
fn marked(text: &str, before: char) -> Option<(&'static str, &str)> {
    MARKS.into_iter().find_map(|mark| {
        let rest = text.strip_prefix(mark)?;
        let mut end = rest.find(mark)?;
        // `***both***` closes with the last of its stars.
        while mark != "`" && rest[end + mark.len()..].starts_with(&mark[..1]) {
            end += 1;
        }
        let inside = &rest[..end];
        let after = rest[end + mark.len()..].chars().next().unwrap_or(' ');
        let word = mark == "_" && (before.is_alphanumeric() || after.is_alphanumeric());
        let loose = matches!(mark, "*" | "_") && inside.starts_with(char::is_whitespace);
        (!inside.is_empty() && !word && !loose).then_some((mark, inside))
    })
}

/// `[text](https://address)` at the start of `text`: its text, its address
/// and its length.
fn named_link(text: &str) -> Option<(&str, &str, usize)> {
    let (shown, rest) = text.strip_prefix('[')?.split_once("](")?;
    let (address, _) = rest.split_once(')')?;
    let web = address.starts_with("https://") || address.starts_with("http://");
    let plain = !shown.is_empty() && !shown.contains(['[', '\n']) && !address.contains(' ');
    (web && plain).then_some((shown, address, shown.len() + address.len() + 4))
}

/// `pieces` in lines of at most `limit` columns, broken at spaces where one
/// is there, as [`crate::text::wrap`] breaks plain text.
pub fn wrap(pieces: &[Piece], limit: usize) -> Vec<Line<'static>> {
    let limit = limit.max(2);
    let mut lines = Vec::new();
    let mut line: Vec<(char, Style)> = Vec::new();
    let mut used = 0;
    for (text, style) in pieces {
        for c in text.chars() {
            if c == '\n' {
                lines.push(joined(&line));
                line.clear();
                used = 0;
                continue;
            }
            let wide = c.width().unwrap_or(0);
            if used + wide > limit {
                let rest = match line.iter().rposition(|(c, _)| *c == ' ') {
                    Some(space) if c != ' ' => line.split_off(space + 1),
                    _ => Vec::new(),
                };
                lines.push(joined(&line));
                line = rest;
                used = line.iter().map(|(c, _)| c.width().unwrap_or(0)).sum();
                // The word kept may leave no room for a wide character.
                if used + wide > limit {
                    lines.push(joined(&line));
                    line.clear();
                    used = 0;
                }
            }
            line.push((c, *style));
            used += wide;
        }
    }
    lines.push(joined(&line));
    lines
}

fn joined(line: &[(char, Style)]) -> Line<'static> {
    let runs = line.chunk_by(|(_, one), (_, other)| one == other);
    Line::from_iter(runs.map(|run| {
        let text: String = run.iter().map(|(c, _)| c).collect();
        Span::styled(text, run[0].1)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str, limit: usize, reveal: bool) -> Vec<String> {
        let lines = markdown(text, Style::new(), limit, reveal);
        lines.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn styles_what_discord_styles() {
        let lines = markdown("a **b *c*** `*d*` x_y_z", Style::new(), 80, false);
        let styled = |text: &str| {
            let mut spans = lines[0].spans.iter();
            spans.find(|span| span.content == text).unwrap().style
        };
        assert_eq!(styled("b "), Style::new().bold());
        assert_eq!(styled("c"), Style::new().bold().italic());
        assert_eq!(styled("*d*"), Style::new().fg(Color::Green));
        assert_eq!(lines[0].to_string(), "a b c *d* x_y_z");
        assert_eq!(plain(r"\*not\* 2 * 3 * 4", 80, false), ["*not* 2 * 3 * 4"]);
        assert_eq!(plain("> said\nmore", 80, false), ["▏ said", "more"]);
        assert_eq!(plain("```rs\nlet a = 1;\n```", 80, false), ["let a = 1;"]);
    }

    #[test]
    fn covers_spoilers_and_says_where_links_lead() {
        assert_eq!(plain("the ||end||", 80, false), ["the ░░░"]);
        assert_eq!(plain("the ||end||", 80, true), ["the end"]);
        assert_eq!(
            plain("[bank.com](https://evil.example/x)", 80, false),
            ["bank.com (evil.example)"]
        );
    }

    #[test]
    fn never_wider_than_asked_nor_stuck() {
        let odd = "**a __b ||c日本 `d ~~e* _f_ [g](h) \\ > # ```x ".repeat(20);
        for limit in 0..20 {
            for line in plain(&odd, limit, false) {
                assert!(crate::text::width(&line) <= limit.max(4), "{line:?}");
            }
        }
    }
}
