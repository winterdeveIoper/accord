//! Plugins without a window: their commands, menu rows and settings, what they
//! do to messages as they're sent, what they hear of messages, and what they
//! draw, as menus of the same buttons and fields. Pictures over the window,
//! and most calls that ask Accord for something, need the window.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use yapfast_core::plugins::{
    Input, PluginState, grants, installing,
    page::{Installed, permission_lines},
    settings::{self, Edit, Value},
    slots::{Hidden, Output, Slot},
    ui::{Cell, Kind, NetworkName, Row, Subject, Target, Tree},
};
use yapfast_discord::{message::Message, ready::PRIVATE};
use yapfast_plugin_api::{
    PluginId,
    call::CommandInvocation,
    capability::{HostPattern, Permissions},
    manifest::PluginManifest,
};

use crate::{
    app::{Action, App},
    menu::{Ask, Item, Page, Pick},
    slash,
    text::{clean, wrap},
};

/// What a plugin drew somewhere, until it takes it away.
pub struct Drawn {
    pub plugin: String,
    pub slot: Slot,
    pub tree: Tree,
}

/// What a plugin makes of a message.
pub struct Noted {
    pub plugin: String,
    pub tree: Option<Tree>,
    pub hide: Hidden,
}

/// A control a plugin drew, and what it's drawn on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Widget {
    pub plugin: String,
    pub slot: Slot,
    pub id: String,
    pub subject: String,
}

/// How plugins know a message.
pub fn message_id(message: &str) -> String {
    format!("d:{message}")
}

/// Something done to an installed plugin, by its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Turn(String, bool),
    Remove(String),
    /// Lets it reach a host, or not.
    Host(String, String, bool),
    /// Sets one of its settings, by its key.
    Set(String, String, settings::Input),
    /// Uses a control it drew, with its value.
    Use(Widget, String),
    /// Closes a dialog of its.
    Close(String, Slot),
    /// Picks its row of a menu: the row's action, and what the menu is of.
    Row(String, String, String),
    /// Installs the plugin in a folder, once its permissions were read.
    Load(PathBuf),
}

impl Change {
    pub fn make(self, plugins: &mut PluginState) -> Result<String> {
        let id = |id: &str| PluginId::parse(id).map_err(|error| anyhow!("{error}"));
        match self {
            Self::Turn(plugin, on) => {
                plugins.set_enabled(&id(&plugin)?, on)?;
                Ok(if on { "On." } else { "Off." }.into())
            }
            Self::Remove(plugin) => {
                plugins.uninstall(&id(&plugin)?, true)?;
                Ok("Removed.".into())
            }
            Self::Host(plugin, host, allow) => {
                let host: HostPattern = host.parse().map_err(|error| anyhow!("{error}"))?;
                plugins.answer_consent(&id(&plugin)?, &host, allow, grants::Lasts::Session)?;
                Ok(String::new())
            }
            Self::Set(plugin, key, value) => {
                let plugin = id(&plugin)?;
                plugins.set_setting(
                    &plugin,
                    Edit::Set {
                        key: key.clone(),
                        value,
                    },
                );
                let mut pages = plugins.page().installed.into_iter();
                let page = pages.find(|page| page.id == plugin.as_str());
                let refused = page.and_then(|mut page| page.settings.refused.remove(&key));
                Ok(refused.map_or(String::new(), |refused| refused.message))
            }
            Self::Use(widget, value) => {
                plugins.deliver(&Input::Widget {
                    plugin: widget.plugin,
                    slot: widget.slot,
                    id: widget.id,
                    value,
                    subject: widget.subject,
                });
                Ok(String::new())
            }
            Self::Close(plugin, slot) => {
                plugins.deliver(&Input::Dismissed {
                    plugin,
                    slot,
                    toast: None,
                });
                Ok(String::new())
            }
            Self::Row(plugin, action, target) => {
                plugins.deliver(&Input::Menu {
                    plugin,
                    action,
                    target,
                    emoji: None,
                });
                Ok(String::new())
            }
            Self::Load(folder) => {
                let plugin = plugins.load_folder(&folder)?;
                Ok(format!("{plugin} is on, and loads again when it changes."))
            }
        }
    }
}

/// What the plugin in `folder` may do, before it's installed.
pub fn review(folder: &Path) -> Result<Vec<Item>> {
    let found = installing::from_folder(folder).map_err(|reason| anyhow!(reason))?;
    let manifest = PluginManifest::parse(&found.manifest).context("its manifest is broken")?;
    let mut items = vec![Item::heading(format!(
        "{} {}",
        manifest.name, manifest.version
    ))];
    items.extend(permissions(&manifest.permissions));
    items.extend([
        Item::new("No, go back", "", Pick::Do(Action::Nothing)),
        Item::new(
            "Install it and turn it on",
            "",
            Pick::Do(Action::Plugin(Change::Load(folder.into()))),
        ),
    ]);
    Ok(items)
}

fn permissions(asked: &Permissions) -> Vec<Item> {
    let capabilities = asked.capabilities.iter().map(|one| one.to_string());
    let hosts = asked.network.iter().map(|host| host.to_string());
    let (capabilities, hosts): (Vec<_>, Vec<_>) = (capabilities.collect(), hosts.collect());
    let lines = permission_lines(&capabilities, &hosts);
    if lines.is_empty() {
        return vec![Item::heading("It asks for no permissions.")];
    }
    let lines = lines.iter().flat_map(|line| wrap(&line.text, 70, true));
    lines
        .map(|line| Item::heading(format!("• {line}")))
        .collect()
}

impl App {
    /// The plugin command `typed` runs, if one has its name.
    pub fn plugin_command(&self, typed: &str) -> Option<(PluginId, CommandInvocation)> {
        let name = typed.strip_prefix('/')?.split_whitespace().next()?;
        let commands = self.plugins.as_ref()?.commands();
        let (plugin, command) = commands
            .into_iter()
            .find(|(_, command)| command.name == name)?;
        let open = self.open.as_ref();
        let room = open.map(|open| yapfast_core::discord::room_id(&open.guild, &open.id));
        let invocation = CommandInvocation {
            name: command.name,
            // As the window runs them.
            options: serde_json::Map::new(),
            room,
        };
        Some((plugin, invocation))
    }

    pub fn plugin_command_items(&self, typed: &str) -> Vec<Item> {
        let commands = self
            .plugins
            .iter()
            .flat_map(|plugins| plugins.commands_named());
        let items = commands.filter_map(|(_, plugin, command)| {
            let name = format!("/{}", command.name);
            let note = format!("{} ({plugin})", command.description.unwrap_or_default());
            let starts = name.starts_with(typed);
            starts.then(|| Item::new(&name, note, Pick::Fill(slash::typed(&name))))
        });
        items.collect()
    }

    fn installed(&self) -> Vec<Installed> {
        let page = self
            .plugins
            .as_ref()
            .map(|plugins| plugins.page().installed);
        page.unwrap_or_default()
    }

    pub fn plugins_items(&self) -> Vec<Item> {
        let mut items = vec![Item::new(
            "+ Install one from a folder…",
            "",
            Pick::Show(Page::Ask(Ask::Plugin)),
        )];
        items.extend(self.installed().into_iter().map(|plugin| {
            let mark = if plugin.enabled { "●" } else { "○" };
            let label = format!("{mark} {} {}", plugin.name, plugin.version);
            Item::new(
                label,
                plugin.status.text(),
                Pick::Show(Page::Plugin(plugin.id)),
            )
        }));
        if items.len() == 1 {
            items.push(Item::heading("None is installed."));
        }
        items
    }

    pub fn plugin_items(&self, id: &str) -> Vec<Item> {
        let mut installed = self.installed().into_iter();
        let Some(plugin) = installed.find(|plugin| plugin.id == id) else {
            return vec![Item::heading("It's removed.")];
        };
        let turn = if plugin.enabled {
            "Turn off"
        } else {
            "Turn on"
        };
        let change = |change| Action::Plugin(change);
        let remove = Box::new(change(Change::Remove(id.into())));
        let mut items = vec![
            Item::new(
                turn,
                "",
                Pick::Do(change(Change::Turn(id.into(), !plugin.enabled))),
            ),
            Item::new(
                "Remove…",
                "with what it saved",
                Pick::Show(Page::Sure(format!("Remove {}", plugin.name), remove)),
            ),
        ];
        items.extend(settings_items(&plugin, &[]));
        let drawn = self.drawn.iter().filter(|drawn| drawn.plugin == id);
        for drawn in drawn.filter(|drawn| drawn.slot == Slot::SettingsPage) {
            items.extend(self.drawn_items(drawn));
        }
        let lines = wrap(&plugin.description, 70, true);
        items.extend(lines.into_iter().map(Item::heading));
        let asked = PluginId::parse(id)
            .ok()
            .and_then(|id| self.plugins.as_ref()?.permissions(&id));
        items.extend(asked.iter().flat_map(permissions));
        if let Some(last) = plugin.log.last() {
            items.push(Item::heading(format!("It last said: {}", last.text)));
        }
        items
    }

    /// Keeps what a plugin drew, or lets go of it.
    pub fn take_drawing(&mut self, output: Output) {
        match output {
            Output::SetSlot {
                plugin,
                slot: Slot::Toast,
                tree,
            } => {
                let mut words = Vec::new();
                if let Some(card) = &tree.toast {
                    words.push(card.title.clone());
                }
                words.extend(texts(&tree.rows));
                words.retain(|text| !text.is_empty());
                self.notice = Some(clean(&words.join(" ")));
                if let Some(plugins) = &mut self.plugins {
                    plugins.deliver(&Input::Dismissed {
                        plugin,
                        slot: Slot::Toast,
                        toast: tree.subject,
                    });
                }
            }
            Output::SetSlot { plugin, slot, tree } => {
                self.drawn.retain(|drawn| {
                    (&drawn.plugin, drawn.slot) != (&plugin, slot)
                        || (slot != Slot::Dialog && drawn.tree.subject != tree.subject)
                });
                self.drawn.push(Drawn {
                    plugin: plugin.clone(),
                    slot,
                    tree,
                });
                let page = Page::Drawn(plugin, slot);
                if slot == Slot::Dialog && !self.menus.iter().any(|menu| menu.page == page) {
                    self.show_menu(page);
                }
            }
            Output::ClearSlot {
                plugin,
                slot,
                subject,
            } => {
                self.drawn.retain(|drawn| {
                    (&drawn.plugin, drawn.slot) != (&plugin, slot)
                        || (subject.is_some() && drawn.tree.subject != subject)
                });
                self.leave_drawings();
            }
            Output::Decorate {
                plugin,
                message,
                tree,
                hide,
                inline: _,
            } => {
                let noted = self.noted.entry(message).or_default();
                noted.retain(|noted| noted.plugin != plugin);
                if tree.is_some() || hide != Hidden::default() {
                    noted.push(Noted { plugin, tree, hide });
                }
            }
            // Marks on the window's lists, and changes to its looks.
            _ => {}
        }
    }

    /// Lets go of all that `plugin`, or every plugin, drew.
    pub fn forget_drawings(&mut self, plugin: Option<&PluginId>) {
        let goes = |of: &str| plugin.is_none_or(|plugin| plugin.as_str() == of);
        self.drawn.retain(|drawn| !goes(&drawn.plugin));
        for noted in self.noted.values_mut() {
            noted.retain(|noted| !goes(&noted.plugin));
        }
        self.leave_drawings();
    }

    /// Closes the menus of drawings that are gone.
    fn leave_drawings(&mut self) {
        let drawn = &self.drawn;
        self.menus.retain(|menu| match &menu.page {
            Page::Drawn(plugin, slot) => drawn
                .iter()
                .any(|drawn| (&drawn.plugin, drawn.slot) == (plugin, *slot)),
            _ => true,
        });
        if self.menus.is_empty() {
            self.close_menus();
        }
    }

    pub fn plugin_name(&self, id: &str) -> String {
        let id = PluginId::parse(id).ok();
        let name = id.and_then(|id| self.plugins.as_ref()?.name(&id));
        clean(&name.unwrap_or_else(|| "A plugin".into()))
    }

    /// The drawings that show around the window, to open from the commands.
    pub fn drawing_items(&self) -> Vec<Item> {
        let mut pages: Vec<(&str, Slot)> = Vec::new();
        for drawn in &self.drawn {
            let of = (&*drawn.plugin, drawn.slot);
            // The settings' are on the plugin's own page.
            if drawn.slot != Slot::SettingsPage && !pages.contains(&of) {
                pages.push(of);
            }
        }
        let items = pages.into_iter().map(|(plugin, slot)| {
            let page = Page::Drawn(plugin.to_owned(), slot);
            let label = format!("{}…", self.plugin_name(plugin));
            Item::new(label, slot.id(), Pick::Show(page))
        });
        items.collect()
    }

    pub fn drawing(&self, plugin: &str, slot: Slot) -> Vec<Item> {
        let drawn = self.drawn.iter();
        let drawn = drawn.filter(|drawn| drawn.plugin == plugin && drawn.slot == slot);
        drawn.flat_map(|drawn| self.drawn_items(drawn)).collect()
    }

    fn drawn_items(&self, drawn: &Drawn) -> Vec<Item> {
        let room = || {
            let open = self.open.as_ref();
            open.map(|open| yapfast_core::discord::room_id(&open.guild, &open.id))
        };
        let subject = match drawn.slot {
            Slot::Composer => room(),
            _ => drawn.tree.subject.clone(),
        };
        let widget = Widget {
            plugin: drawn.plugin.clone(),
            slot: drawn.slot,
            id: String::new(),
            subject: subject.unwrap_or_default(),
        };
        let mut items = Vec::new();
        self.lay(&drawn.tree.rows, &widget, &mut items);
        items
    }

    /// What plugins drew under a message or for its hover bar, and their rows
    /// of its menu.
    pub fn plugin_message_items(&self, message: &Message) -> Vec<Item> {
        let id = message_id(&message.id);
        let mut items = Vec::new();
        for noted in self.noted.get(&id).into_iter().flatten() {
            let Some(tree) = &noted.tree else { continue };
            let widget = Widget {
                plugin: noted.plugin.clone(),
                slot: Slot::Message,
                id: String::new(),
                subject: id.clone(),
            };
            self.lay(&tree.rows, &widget, &mut items);
        }
        let bar = self.drawn.iter();
        for drawn in bar.filter(|drawn| drawn.slot == Slot::HoverBar) {
            let widget = Widget {
                plugin: drawn.plugin.clone(),
                slot: Slot::HoverBar,
                id: String::new(),
                subject: id.clone(),
            };
            self.lay(&drawn.tree.rows, &widget, &mut items);
        }
        let about = Subject {
            own: self.own(message),
            has_attachment: !message.attachments.is_empty(),
            has_embeds: !message.embeds.is_empty(),
            is_bot: message.bot,
            ..self.subject()
        };
        items.extend(self.plugin_rows(Target::Message, &id, &about));
        items
    }

    pub fn plugin_person_items(&self, user: &str) -> Vec<Item> {
        let roles = self.held_roles(user);
        let about = Subject {
            own: self.snapshot.user_id.as_deref() == Some(user),
            is_bot: self.snapshot.names.read().is_bot(user),
            roles: &roles,
            ..self.subject()
        };
        let id = yapfast_core::discord::sender_id(user);
        self.plugin_rows(Target::User, &id, &about)
    }

    fn subject(&self) -> Subject<'static> {
        Subject {
            network: NetworkName::Discord,
            own: false,
            dm: self.open.as_ref().is_some_and(|open| open.guild == PRIVATE),
            has_attachment: false,
            has_embeds: false,
            voice: false,
            is_bot: false,
            roles: &[],
            granted: &[],
        }
    }

    fn plugin_rows(&self, menu: Target, target: &str, about: &Subject<'_>) -> Vec<Item> {
        let plugins = self.plugins.iter();
        let manifests = plugins.flat_map(|plugins| plugins.interfaces());
        let items = manifests.flat_map(|manifest| {
            let rows = manifest.menus.into_iter();
            let rows = rows.filter(|row| row.target.covers(menu) && row.when.matches(about));
            let items = rows.map(|row| {
                let change = Change::Row(manifest.id.clone(), row.action, target.to_owned());
                let pick = Pick::Do(Action::Plugin(change));
                Item::new(row.label, &manifest.name, pick)
            });
            items.collect::<Vec<_>>()
        });
        items.collect()
    }

    /// Lays out what a plugin drew as a list.
    fn lay(&self, rows: &[Row], widget: &Widget, items: &mut Vec<Item>) {
        for row in rows {
            self.lay_cells(&row.cells, widget, items);
        }
    }

    fn lay_cells(&self, cells: &[Cell], widget: &Widget, items: &mut Vec<Item>) {
        // Words side by side stay on one line.
        let mut line = String::new();
        let end_line = |line: &mut String, items: &mut Vec<Item>| {
            let words = std::mem::take(line);
            if !words.trim().is_empty() {
                let lines = wrap(&clean(&words), 70, true);
                items.extend(lines.into_iter().map(Item::heading));
            }
        };
        for cell in cells {
            if is_words(cell.kind) {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(&cell.text);
                continue;
            }
            end_line(&mut line, items);
            let widget = Widget {
                id: cell.id.clone(),
                ..widget.clone()
            };
            let send =
                |value: String| Pick::Stay(Action::Plugin(Change::Use(widget.clone(), value)));
            let named = match (&*cell.text, &*cell.tooltip) {
                ("", "") => &cell.icon,
                ("", tooltip) => tooltip,
                (text, _) => text,
            };
            let label = |mark: &str| format!("{mark}{named}");
            let control = |label: String, pick| match cell.enabled && !cell.id.is_empty() {
                true => Item::new(label, &cell.description, pick),
                false => Item::heading(label),
            };
            match cell.kind {
                Kind::Button | Kind::Tile => {
                    items.push(control(format!("[ {named} ]"), send(String::new())));
                }
                Kind::Link => items.push(control(label("→ "), send(cell.value.clone()))),
                Kind::Toggle => {
                    let mark = if cell.checked { "☑ " } else { "☐ " };
                    items.push(control(label(mark), send((!cell.checked).to_string())));
                }
                Kind::Select | Kind::Segmented | Kind::Dropdown => {
                    if !named.is_empty() {
                        items.push(Item::heading(named));
                    }
                    items.extend(cell.options.iter().map(|option| {
                        let mark = if *option == cell.value { "●" } else { "○" };
                        control(format!("  {mark} {option}"), send(option.clone()))
                    }));
                }
                Kind::Input | Kind::Number | Kind::Textarea | Kind::Slider | Kind::Color => {
                    let name = if named.is_empty() { &cell.id } else { named };
                    let ask = Ask::Widget(widget.clone(), cell.value.clone());
                    let label = format!("{name}: {}", cell.value);
                    items.push(control(label, Pick::Show(Page::Ask(ask))));
                }
                Kind::Item if !cell.id.is_empty() => {
                    let mark = if cell.selected { "● " } else { "" };
                    items.push(control(label(mark), send(String::new())));
                    self.lay_cells(&cell.cells, &widget, items);
                }
                Kind::Item | Kind::Setting | Kind::Empty | Kind::Section | Kind::Grid => {
                    for text in [&cell.text, &cell.description] {
                        end_line(&mut text.clone(), items);
                    }
                    self.lay_cells(&cell.cells, &widget, items);
                    self.lay(&cell.rows, &widget, items);
                }
                Kind::Tabs => {
                    for tab in &cell.tabs {
                        items.push(Item::heading(format!("── {}", tab.label)));
                        self.lay(&tab.rows, &widget, items);
                    }
                }
                Kind::List => {
                    items.extend(cell.items.iter().enumerate().map(|(at, item)| {
                        let mark = match cell.ordered {
                            true => format!("{}.", at + 1),
                            false => "•".into(),
                        };
                        Item::heading(format!("{mark} {item}"))
                    }));
                }
                Kind::Table => {
                    let rows = std::iter::once(&cell.header).chain(&cell.table);
                    let rows = rows.filter(|row| !row.is_empty());
                    items.extend(rows.map(|row| Item::heading(row.join("  │  "))));
                }
                Kind::Progress => {
                    let value: f32 = cell.value.parse().unwrap_or_default();
                    let range = (cell.max - cell.min).max(f32::EPSILON);
                    let done = ((value - cell.min) / range).clamp(0.0, 1.0);
                    let bar = "▰".repeat((done * 10.0) as usize);
                    items.push(Item::heading(format!("{named} {bar:▱<10}")));
                }
                Kind::SettingsForm => {
                    let mut installed = self.installed().into_iter();
                    if let Some(plugin) = installed.find(|plugin| plugin.id == widget.plugin) {
                        items.extend(settings_items(&plugin, &cell.options));
                    }
                }
                // shortcut: pictures are left out, as only the window reads
                // them from the plugin's package.
                _ => {}
            }
        }
        end_line(&mut line, items);
    }
}

fn is_words(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Text
            | Kind::Heading
            | Kind::Caption
            | Kind::Title
            | Kind::Muted
            | Kind::Code
            | Kind::Badge
            | Kind::Swatch
            | Kind::Spinner
    )
}

/// The words of what a plugin drew, without its controls.
pub fn texts(rows: &[Row]) -> Vec<String> {
    let mut found = Vec::new();
    for row in rows {
        let words = row.cells.iter().filter(|cell| is_words(cell.kind));
        let words: Vec<_> = words.map(|cell| &*cell.text).collect();
        found.push(words.join(" "));
        for cell in &row.cells {
            found.extend(texts(&cell.rows));
        }
    }
    found.retain(|line| !line.trim().is_empty());
    found
}

/// A plugin's own settings: those of `keys`, or all of them.
fn settings_items(plugin: &Installed, keys: &[String]) -> Vec<Item> {
    let form = &plugin.settings;
    let states = form.schema.states(&form.values);
    let mut items = Vec::new();
    for (setting, state) in form.schema.settings.iter().zip(states) {
        let wanted = keys.is_empty() || keys.contains(&setting.key);
        if setting.hidden || !state.shown || !wanted {
            continue;
        }
        let set = |value| Change::Set(plugin.id.clone(), setting.key.clone(), value);
        let control = |label: String, pick| match state.enabled {
            true => Item::new(label, &setting.description, pick),
            false => Item::heading(label),
        };
        let label = &setting.label;
        let value = form.values.get(&setting.key);
        let ask = |shown: &str, value: String| {
            let ask = Ask::Setting(plugin.id.clone(), setting.key.clone(), value);
            control(format!("{label}: {shown}"), Pick::Show(Page::Ask(ask)))
        };
        items.push(match (&setting.kind, value) {
            (settings::Kind::Heading, _) => Item::heading(format!("── {label}")),
            (settings::Kind::Select { options, .. }, Some(Value::Text(chosen))) => {
                items.push(Item::heading(label));
                items.extend(options.iter().map(|option| {
                    let mark = if option.value == *chosen {
                        "●"
                    } else {
                        "○"
                    };
                    let value = settings::Input::Text(option.value.clone());
                    let pick = Pick::Stay(Action::Plugin(set(value)));
                    control(format!("  {mark} {}", option.label), pick)
                }));
                continue;
            }
            (_, Some(Value::Bool(on))) => {
                let mark = if *on { "☑" } else { "☐" };
                let pick = Pick::Stay(Action::Plugin(set(settings::Input::Bool(!on))));
                control(format!("{mark} {label}"), pick)
            }
            // What's kept hidden isn't shown to be typed over either.
            (settings::Kind::String(text), Some(Value::Text(value))) if text.secret => {
                let shown = if value.is_empty() { "" } else { "••••" };
                ask(shown, String::new())
            }
            (settings::Kind::Pick { .. }, _)
            | (_, None | Some(Value::List(_) | Value::Many(_))) => {
                Item::heading(format!("{label}: set it in the Accord window"))
            }
            (_, Some(Value::Text(value))) => ask(value, value.clone()),
            (_, Some(Value::Number(value))) => ask(&value.to_string(), value.to_string()),
            (_, Some(Value::Integer(value))) => ask(&value.to_string(), value.to_string()),
        });
    }
    items
}
