//! Forms bots open, and picking several things from a bot's menu.

use serde_json::json;
use yapfast_core::application::{
    CHECKBOX, FILE_UPLOAD, InteractionModal, ModalField, SelectChoice, TEXT_DISPLAY, TEXT_INPUT,
    UNSUPPORTED,
};
use yapfast_discord::{components::Row, interactions::Interaction, message::nonce, ready::PRIVATE};

use crate::{
    app::{Action, App, Place},
    menu::{Ask, Item, Page, Pick},
    text::{clean, wrap},
};

impl App {
    pub fn open_form(&mut self, form: serde_json::Value) {
        let Some(mut form) = InteractionModal::parse(form) else {
            self.notice = Some("The bot's form couldn't be read.".into());
            return;
        };
        if let Some(open) = &self.open
            && form.guild_id.is_none()
            && form.channel_id == open.id
            && open.guild != PRIVATE
        {
            form.guild_id = Some(open.guild.clone());
        }
        self.form = Some(form);
        self.posting = None;
        self.close_menus();
        self.show_menu(Page::Form);
    }

    /// Opens a form for a new post in a forum, made as bots' are.
    pub fn new_post(&mut self, forum: Place) {
        /// Discord's most tags on a post.
        const TAGS: usize = 5;
        let server = self.server(&forum.guild);
        let channel = server.and_then(|server| server.channel(&forum.id));
        let about = channel.and_then(|channel| channel.forum.clone());
        let about = about.unwrap_or_default();
        let field =
            |label: &str, component| json!({"type": 18, "label": label, "component": component});
        let mut fields = vec![
            field(
                "Title",
                json!({"type": TEXT_INPUT, "custom_id": "title", "max_length": 100}),
            ),
            field(
                "Message",
                json!({"type": TEXT_INPUT, "custom_id": "message", "style": 2}),
            ),
            field("Files", json!({"type": FILE_UPLOAD, "custom_id": "files"})),
        ];
        // Those only moderators give are left out.
        let tags = about.tags.iter().filter(|tag| !tag.moderated);
        let tags: Vec<_> = tags
            .map(|tag| json!({"label": tag.name, "value": tag.id}))
            .collect();
        if !tags.is_empty() {
            let most = tags.len().min(TAGS);
            fields.push(field(
                "Tags",
                json!({
                    "type": 3, "custom_id": "tags", "options": tags, "max_values": most,
                    "required": about.require_tag, "min_values": u8::from(about.require_tag),
                }),
            ));
        }
        self.open_form(json!({
            "title": format!("New post in {}", forum.name),
            "id": "", "application_id": "", "channel_id": forum.id, "custom_id": "",
            "guild_id": forum.guild, "components": fields,
        }));
        self.posting = Some(forum);
    }

    pub fn form_items(&self) -> Vec<Item> {
        let Some(form) = &self.form else {
            return vec![Item::heading("Sent.")];
        };
        let mut items = vec![Item::heading(&form.title)];
        for (at, field) in form.fields.iter().enumerate() {
            let must = if field.required { " *" } else { "" };
            let label = format!("{}{must}", field.label);
            let filled = |value: String, pick| Item::new(format!("{label}: {value}"), "", pick);
            let item = match field.kind {
                TEXT_DISPLAY => {
                    let text = clean(&field.value);
                    let lines = wrap(&text, 72, true);
                    items.extend(lines.into_iter().map(Item::heading));
                    continue;
                }
                UNSUPPORTED => Item::heading(format!("{label}: Accord can't fill this in")),
                TEXT_INPUT => {
                    let ask = Ask::Field(at, field.value.clone());
                    filled(field.value.clone(), Pick::Show(Page::Ask(ask)))
                }
                FILE_UPLOAD => {
                    let names = field.files.iter().filter_map(|file| file.file_name());
                    let names: Vec<_> = names.map(|name| name.to_string_lossy()).collect();
                    let ask = Ask::Field(at, String::new());
                    filled(names.join(", "), Pick::Show(Page::Ask(ask)))
                }
                CHECKBOX => {
                    let mark = if field.checked { "☑" } else { "☐" };
                    Item::new(format!("{mark} {label}"), "", Pick::Check(at))
                }
                _ => {
                    let chosen = self.choices(field);
                    let chosen = chosen.iter().filter(|choice| choice.selected);
                    let names: Vec<_> = chosen.map(|choice| &*choice.label).collect();
                    filled(names.join(", "), Pick::Show(Page::Field(at)))
                }
            };
            items.push(item);
            if !field.description.is_empty() {
                items.push(Item::heading(format!("  {}", field.description)));
            }
        }
        items.push(match form.valid() {
            true => Item::new("Send", "", Pick::Do(Action::SubmitForm)),
            false if !form.supported => Item::heading("It can only be sent from Discord's app."),
            false => Item::heading("Fill in what has a * to send it."),
        });
        items
    }

    /// What can be picked for a field, with what is.
    fn choices(&self, field: &ModalField) -> Vec<SelectChoice> {
        let mut choices = field.options.clone();
        let choice = |label: &str, value: &str| SelectChoice {
            label: clean(label),
            value: value.to_owned(),
            ..SelectChoice::default()
        };
        if matches!(field.kind, 5 | 7) {
            // shortcut: those seen in this channel; Discord::search_members
            // finds the others, if someone misses them.
            choices.extend(self.people().map(|(id, name, _)| choice(&name, &id)));
        }
        let server = self.open.as_ref().and_then(|open| self.server(&open.guild));
        if let Some(server) = server {
            if matches!(field.kind, 6 | 7) {
                let roles = server.role_names.iter();
                choices.extend(roles.map(|(id, name)| choice(&format!("@{name}"), id)));
            }
            if field.kind == 8 {
                let shown = self.sections(server).into_iter();
                let shown = shown.flat_map(|(_, places)| places);
                choices.extend(shown.map(|place| choice(&place.name, &place.id)));
            }
        }
        for value in &field.values {
            if !choices.iter().any(|known| known.value == *value) {
                choices.push(choice(value, value));
            }
        }
        for known in &mut choices {
            known.selected = field.values.contains(&known.value);
        }
        choices
    }

    pub fn field_items(&self, at: Option<usize>) -> Vec<Item> {
        let field = match at {
            Some(at) => self.form.as_ref().and_then(|form| form.fields.get(at)),
            None => self.picking.as_ref().map(|(_, field)| field),
        };
        let Some(field) = field else {
            return Vec::new();
        };
        let choices = self.choices(field).into_iter();
        let mut items: Vec<_> = choices
            .map(|choice| {
                let mark = if choice.selected { "●" } else { "○" };
                let label = format!("{mark} {} {}", choice.emoji, choice.label);
                Item::new(label, choice.description, Pick::Toggle(at, choice.value))
            })
            .collect();
        let count = field.values.len();
        let done = format!("{count} picked, of {} at most", field.max_values);
        items.insert(
            0,
            match (at, count >= field.min_values) {
                (Some(_), _) => Item::heading(format!("{done}. Esc goes back.")),
                (None, true) => Item::new("Send", done, Pick::Do(Action::SendPicks)),
                (None, false) => {
                    Item::heading(format!("{done}, and {} at least.", field.min_values))
                }
            },
        );
        items
    }

    /// Picks or unpicks a value. Says whether that's all there is to pick.
    pub fn toggle(&mut self, at: Option<usize>, value: String) -> bool {
        let field = match at {
            Some(at) => self.form.as_mut().and_then(|form| form.fields.get_mut(at)),
            None => self.picking.as_mut().map(|(_, field)| field),
        };
        let Some(field) = field else {
            return true;
        };
        if let Some(known) = field.values.iter().position(|known| *known == value) {
            field.values.remove(known);
        } else if field.max_values <= 1 {
            field.values = vec![value];
            return at.is_some();
        } else if field.values.len() < field.max_values {
            field.values.push(value);
        }
        false
    }

    /// Takes what was typed for a field.
    pub fn fill(&mut self, at: usize, text: String) {
        let form = self.form.as_mut();
        let Some(field) = form.and_then(|form| form.fields.get_mut(at)) else {
            return;
        };
        if field.kind != FILE_UPLOAD {
            // shortcut: on one line, even where the form takes several.
            field.value = text;
        } else if text.trim().is_empty() {
            field.files.clear();
        } else {
            match crate::text::path(&text).filter(|path| path.is_file()) {
                Some(path) => field.files.push(path),
                None => self.notice = Some(format!("There's no file at {}", clean(&text))),
            }
        }
    }

    /// The menu `custom_id` of `message`, to pick several from, or people,
    /// roles or channels.
    pub fn pick_from(&mut self, message: &str, custom_id: &str) {
        let of = self.messages.iter().find(|known| known.id == message);
        let mut rows = of
            .into_iter()
            .flat_map(|message| &message.components)
            .flat_map(|card| &card.rows);
        let field = rows.find_map(|row| match row {
            Row::Select {
                text,
                kind,
                custom_id: id,
                options,
                defaults,
                min_values,
                max_values,
                ..
            } if id == custom_id => Some(ModalField {
                label: text.clone(),
                custom_id: id.clone(),
                kind: *kind,
                options: options
                    .iter()
                    .map(|option| SelectChoice {
                        label: option.label.clone(),
                        value: option.value.clone(),
                        description: option.description.clone().unwrap_or_default(),
                        ..SelectChoice::default()
                    })
                    .collect(),
                values: options
                    .iter()
                    .filter(|option| option.default)
                    .map(|option| option.value.clone())
                    .chain(defaults.iter().cloned())
                    .collect(),
                min_values: *min_values as usize,
                max_values: *max_values as usize,
                ..ModalField::default()
            }),
            _ => None,
        });
        if let Some(field) = field {
            self.picking = Some((message.to_owned(), field));
            self.show_menu(Page::Picks);
        }
    }
}

/// What sends `form`, with the files it carries.
pub fn submission(form: &InteractionModal) -> (Interaction, Vec<std::path::PathBuf>) {
    let (components, files) = form.submitted();
    let names = files.iter().filter_map(|file| file.file_name());
    let form = Interaction::Modal {
        nonce: nonce(),
        guild: form.guild_id.clone(),
        channel: form.channel_id.clone(),
        application: form.application_id.clone(),
        id: form.id.clone(),
        custom_id: form.custom_id.clone(),
        components,
        files: names.map(|name| name.to_string_lossy().into()).collect(),
    };
    (form, files)
}
