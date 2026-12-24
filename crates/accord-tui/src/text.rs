//! Text from Discord made safe for a terminal, and fitted to its width.

use unicode_width::UnicodeWidthChar;

/// `text` without what could drive the terminal or disguise the text around
/// it: escape sequences' control characters, and bidirectional overrides.
pub fn clean(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' => clean.push_str("    "),
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {}
            c if c.is_control() && c != '\n' || c == crate::pictures::MARK => {}
            c => clean.push(c),
        }
    }
    clean
}

// shortcut: counts characters, not graphemes, so a joined emoji takes more
// room than it's drawn with; move to unicode-segmentation if it shows.
pub fn width(text: &str) -> usize {
    text.chars().map(|c| c.width().unwrap_or(0)).sum()
}

/// `text` in lines of at most `limit` columns, broken at spaces where `words`
/// and one is there.
pub fn wrap(text: &str, limit: usize, words: bool) -> Vec<String> {
    // A wide character needs two columns however narrow the terminal is.
    let limit = limit.max(2);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        let mut used = 0;
        for c in paragraph.chars() {
            let wide = c.width().unwrap_or(0);
            if used + wide > limit {
                let rest = match line.rfind(' ') {
                    Some(space) if words && c != ' ' => line.split_off(space + 1),
                    _ => String::new(),
                };
                lines.push(std::mem::replace(&mut line, rest));
                used = width(&line);
                // The word kept may leave no room for a wide character.
                if used + wide > limit {
                    lines.push(std::mem::take(&mut line));
                    used = 0;
                }
            }
            line.push(c);
            used += wide;
        }
        lines.push(line);
    }
    lines
}

/// `text` on one line, cut to `limit` columns.
pub fn cut(text: &str, limit: usize) -> String {
    let line = clean(text).replace('\n', " ");
    if width(&line) <= limit {
        return line;
    }
    let mut cut = wrap(&line, limit.saturating_sub(1), false).swap_remove(0);
    cut.push('…');
    cut
}

/// The web addresses in `text`.
pub fn links(text: &str) -> impl Iterator<Item = &str> {
    let words = text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '(' | ')'));
    words.filter(|word| word.starts_with("https://") || word.starts_with("http://"))
}

/// Someone who can be tagged: their id, name and username.
pub type Person = (String, String, String);

/// `text` with its `@name`s as mentions, and those left as they are.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tagged {
    pub text: String,
    /// The words after an `@` that start nobody's name.
    pub unknown: Vec<String>,
    /// The names several people go by.
    pub shared: Vec<String>,
}

/// Tags whoever `text` names after an `@`, in any case, by name or username:
/// the longest name that fits, and a username before a name others may have
/// too. Addresses, code, and `@everyone` and `@here` stay as they are.
pub fn tag(text: &str, people: &[Person]) -> Tagged {
    let mut tagged = Tagged::default();
    let mut rest = text;
    let mut code = false;
    while let Some(at) = rest.find(['@', '`']) {
        let (before, after) = (&rest[..at], &rest[at + 1..]);
        let mark = &rest[at..=at];
        tagged.text.push_str(before);
        rest = after;
        let last = tagged.text.chars().next_back();
        let inside = last.is_some_and(|c| c.is_alphanumeric() || "</.@\\".contains(c));
        if mark == "`" {
            code = !code && after.contains('`');
        }
        let word = after.split(char::is_whitespace).next().unwrap_or_default();
        let word = match word.trim_end_matches([',', '.', ':', ';', '!', '?', ')', '*']) {
            // Nothing but those: a name such as `...`.
            "" => word,
            bare => bare,
        };
        if mark == "`" || code || inside || matches!(word, "" | "everyone" | "here") {
            tagged.text.push_str(mark);
            continue;
        }
        let mut best = (0, false);
        let mut ids: Vec<&str> = Vec::new();
        for (id, name, username) in people {
            for (name, unique) in [(name, false), (username, true)] {
                let fit = (starts_with_name(after, name).unwrap_or(0), unique);
                if fit.0 == 0 || fit < best {
                    continue;
                }
                if fit > best {
                    ids.clear();
                    best = fit;
                }
                if !ids.contains(&&**id) {
                    ids.push(id);
                }
            }
        }
        match ids.as_slice() {
            [id] => {
                tagged.text.extend(["<@", id, ">"]);
                rest = &after[best.0..];
                continue;
            }
            [] => tagged.unknown.push(word.to_owned()),
            _ => tagged.shared.push(after[..best.0].to_owned()),
        }
        tagged.text.push_str(mark);
    }
    tagged.text.push_str(rest);
    tagged
}

/// How much of `text`'s start is `name`, when it ends there too: `@Ann` isn't
/// in `@Anna`, nor in `@ann.lee`.
fn starts_with_name(text: &str, name: &str) -> Option<usize> {
    let mut chars = text.chars();
    let same = |c: char, other: char| c.to_lowercase().eq(other.to_lowercase());
    if name.is_empty()
        || !name
            .chars()
            .all(|c| chars.next().is_some_and(|t| same(t, c)))
    {
        return None;
    }
    let rest = chars.as_str();
    let (next, second) = (chars.next(), chars.next());
    let goes_on = next.is_some_and(|c| {
        c.is_alphanumeric()
            || c == '_'
            || name.ends_with(c)
            || (matches!(c, '.' | '-') && second.is_some_and(char::is_alphanumeric))
    });
    (!goes_on).then_some(text.len() - rest.len())
}

/// What a bot's button says; a custom emoji by its name.
pub fn button(button: &yapfast_discord::components::Button) -> String {
    let emoji = button.emoji.as_deref().unwrap_or_default();
    let emoji = match emoji.split(':').nth(1) {
        Some(name) => format!(":{name}:"),
        None => emoji.to_owned(),
    };
    clean(format!("{emoji} {}", button.label).trim())
}

/// The file a person typed or dropped on the terminal, which quotes it.
pub fn path(text: &str) -> Option<std::path::PathBuf> {
    let text = text.trim().trim_start_matches("& ");
    let text = text.trim_matches(['"', '\'']);
    (!text.is_empty()).then(|| text.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_cannot_reach_the_terminal() {
        assert_eq!(
            clean("\x1b]0;gotcha\x07a\u{9b}2J\r\u{202e}b\tc\nd"),
            "]0;gotchaa2Jb    c\nd"
        );
    }

    #[test]
    fn wraps_at_words_and_through_long_ones() {
        assert_eq!(wrap("one two three", 8, true), ["one two ", "three"]);
        assert_eq!(wrap("abcdefghij", 4, true), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("a\n\nb", 9, true), ["a", "", "b"]);
        assert_eq!(wrap("日本語", 4, true), ["日本", "語"]);
        assert_eq!(wrap(" abc日", 4, true), [" ", "abc", "日"]);
        for limit in 0..12 {
            for line in wrap("ab 日本 cdefghijk  lm\nn", limit, true) {
                assert!(width(&line) <= limit.max(2), "{line:?} at {limit}");
            }
        }
    }

    #[test]
    fn tags_who_is_named() {
        let person = |id: &str, name: &str, username: &str| {
            (id.to_owned(), name.to_owned(), username.to_owned())
        };
        let people = [
            person("1", "Ann", "ann_1"),
            person("2", "Ann Lee", "lee"),
            person("3", "...", "dots"),
            person("4", "Sam", "sam.b"),
            person("5", "Sam", "sam"),
            person("6", "Max", "max1"),
            person("7", "max", "max2"),
        ];
        for (typed, sent) in [
            ("@... hi", "<@3> hi"),
            ("hey @...", "hey <@3>"),
            ("@.... @..", "@.... @.."),
            ("@ann, @ANN LEE!", "<@1>, <@2>!"),
            ("**@lee**", "**<@2>**"),
            ("@anna @ann.x @ann's", "@anna @ann.x <@1>'s"),
            ("@sam is the username", "<@5> is the username"),
            (
                "a@lee.com https://x.com/@lee",
                "a@lee.com https://x.com/@lee",
            ),
            ("`@lee` it`s @lee", "`@lee` it`s <@2>"),
            ("<@9> <@&8> @everyone @here", "<@9> <@&8> @everyone @here"),
            ("@max", "@max"),
        ] {
            assert_eq!(tag(typed, &people).text, sent);
        }
        assert_eq!(tag("@max", &people).shared, ["max"]);
        assert_eq!(tag("@who? @here", &people).unknown, ["who"]);
    }

    #[test]
    fn cuts_to_one_line() {
        assert_eq!(cut("a\nb", 5), "a b");
        assert_eq!(cut("abcdef", 4), "abc…");
    }
}
