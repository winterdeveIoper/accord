//! Apps' slash commands as typed: `/ban user:@name reason:being rude`.

use std::path::PathBuf;

use serde_json::{Value, json};
use yapfast_discord::commands::{CommandOption, Variant, option};

use crate::commands;

/// Whether `text` uses `variant`, and what follows its name.
fn rest<'a>(variant: &Variant<'_>, text: &'a str) -> Option<&'a str> {
    let rest = text.strip_prefix('/')?.strip_prefix(&*variant.name())?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// The command `text` uses, the longest name first, and what it's given.
pub fn find<'a, 'b>(
    variants: impl IntoIterator<Item = Variant<'a>>,
    text: &'b str,
) -> Option<(Variant<'a>, &'b str)> {
    variants
        .into_iter()
        .filter_map(|variant| rest(&variant, text).map(|rest| (variant, rest)))
        .min_by_key(|(_, rest)| rest.len())
}

/// How an app's or plugin's command is typed: after two slashes where
/// Accord's own of that name goes first.
pub fn typed(name: &str) -> String {
    let own = commands::own(name).is_some();
    format!("{}{name} ", if own { "/" } else { "" })
}

/// What a command takes, to type after its name.
pub fn usage(variant: &Variant<'_>) -> String {
    let names = variant.options.iter().map(|option| match option.required {
        true => format!("{}:", option.name),
        false => format!("[{}:]", option.name),
    });
    names.collect::<Vec<_>>().join(" ")
}

/// The options in `text` as `/interactions` takes them, and their files.
/// `id` finds the user, channel or role an option of that kind names.
pub fn options(
    variant: &Variant<'_>,
    text: &str,
    id: impl Fn(u8, &str) -> Option<String>,
) -> Result<(Value, Vec<PathBuf>), String> {
    // Where each option's name starts and its value does.
    let mut starts: Vec<(usize, usize, &CommandOption)> = Vec::new();
    for option in variant.options {
        let name = format!("{}:", option.name);
        let found = text.match_indices(&name).map(|(at, _)| at);
        let mut found = found.filter(|at| {
            text[..*at]
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace)
        });
        if let Some(at) = found.next() {
            starts.push((at, at + name.len(), option));
        }
    }
    starts.sort_by_key(|(at, ..)| *at);
    let first = starts.first().map_or(text.len(), |(at, ..)| *at);
    let mut given: Vec<(&CommandOption, &str)> = Vec::new();
    for (index, (_, start, option)) in starts.iter().enumerate() {
        let end = starts.get(index + 1).map_or(text.len(), |(at, ..)| *at);
        given.push((option, text[*start..end].trim()));
    }
    let loose = text[..first].trim();
    if !loose.is_empty() {
        let missing =
            |option: &&CommandOption| given.iter().all(|(known, _)| known.name != option.name);
        let option = variant.options.iter().find(missing);
        let option =
            option.ok_or_else(|| format!("/{} doesn't take “{loose}”.", variant.name()))?;
        given.push((option, loose));
    }
    let mut files = Vec::new();
    let mut values = Vec::new();
    for option in variant.options {
        match given.iter().find(|(known, _)| known.name == option.name) {
            Some((_, text)) if !text.is_empty() => {
                let value = value(option, text, &id, &mut files)
                    .ok_or_else(|| format!("{}: can't be “{text}”.", option.name))?;
                values.push(json!({"type": option.kind, "name": option.name, "value": value}));
            }
            _ if option.required => {
                return Err(format!("/{} needs {}", variant.name(), usage(variant)));
            }
            _ => {}
        }
    }
    let mut nested = Value::Array(values);
    for (depth, name) in variant.path.iter().rev().enumerate() {
        let kind = match depth {
            0 => option::SUB_COMMAND,
            _ => option::SUB_COMMAND_GROUP,
        };
        nested = json!([{"type": kind, "name": name, "options": nested}]);
    }
    Ok((nested, files))
}

fn value(
    option: &CommandOption,
    text: &str,
    id: impl Fn(u8, &str) -> Option<String>,
    files: &mut Vec<PathBuf>,
) -> Option<Value> {
    if !option.choices.is_empty() {
        let mut choices = option.choices.iter();
        return choices
            .find(|choice| choice.name.eq_ignore_ascii_case(text))
            .map(|choice| choice.value.clone());
    }
    match option.kind {
        option::INTEGER => text.parse::<i64>().ok().map(Value::from),
        option::NUMBER => text.parse::<f64>().ok().map(Value::from),
        option::BOOLEAN => match &*text.to_lowercase() {
            "true" | "yes" => Some(true.into()),
            "false" | "no" => Some(false.into()),
            _ => None,
        },
        option::USER | option::CHANNEL | option::ROLE | option::MENTIONABLE => {
            id(option.kind, text).map(Value::from)
        }
        option::ATTACHMENT => {
            files.push(crate::text::path(text).filter(|path| path.is_file())?);
            Some((files.len() - 1).into())
        }
        _ => Some(text.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yapfast_discord::commands::CommandIndex;

    #[test]
    fn reads_what_was_typed_and_refuses_what_it_cannot() {
        let string = |name: &str| json!({"type": 3, "name": name, "description": ""});
        let index = CommandIndex::parse(
            &json!({"applications": [{"id": "9", "name": "App", "description": ""}],
            "application_commands": [
                {"id": "1", "type": 1, "application_id": "9", "name": "ban", "description": "",
                 "version": "1", "options": [
                    {"type": 6, "name": "user", "description": "", "required": true},
                    string("reason"),
                    {"type": 4, "name": "days", "description": ""}]},
                {"id": "2", "type": 1, "application_id": "9", "name": "config", "description": "",
                 "version": "1", "options": [{"type": 1, "name": "set", "description": "",
                    "options": [string("value")]}]},
            ]}),
            false,
        );
        let all = || index.commands.iter().flat_map(|command| command.variants());
        let id = |_: u8, name: &str| (name == "@Bob").then(|| "7".to_owned());

        let (ban, rest) = find(all(), "/ban user:@Bob days:2 reason:rude: very").unwrap();
        let (values, _) = options(&ban, rest, id).unwrap();
        assert_eq!(
            values,
            json!([{"type": 6, "name": "user", "value": "7"},
                {"type": 3, "name": "reason", "value": "rude: very"},
                {"type": 4, "name": "days", "value": 2}])
        );
        // What has no name goes to the first option.
        assert_eq!(options(&ban, "@Bob", id).unwrap().0[0]["value"], "7");
        assert!(options(&ban, "reason:x", id).is_err());
        assert!(options(&ban, "user:@Nobody", id).is_err());
        assert!(options(&ban, "user:@Bob days:many", id).is_err());

        let (set, rest) = find(all(), "/config set dark mode").unwrap();
        assert_eq!(
            options(&set, rest, id).unwrap().0,
            json!([{"type": 1, "name": "set",
                "options": [{"type": 3, "name": "value", "value": "dark mode"}]}])
        );
        assert!(find(all(), "/banned").is_none());
    }
}
