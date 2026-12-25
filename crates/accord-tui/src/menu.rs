//! The menus everything but reading and writing is done from: a list to pick
//! from, narrowed by typing. Most are made from [`App`] and made again as it
//! changes; the others hold what Discord answered.

use std::cell::Cell;

use ratatui::crossterm::event::{KeyCode, KeyEvent};
use yapfast_core::{
    plugins::{settings, slots::Slot},
    voice::Device,
};
use yapfast_discord::{
    components::{self, Row},
    member_list::Presence,
    message::Message,
    ready::PRIVATE,
};

use crate::{
    app::{Action, App, Focus, Input, Place},
    buddy::Do,
    commands,
    plugins::{self, Widget},
    server::{Change, channel_items, colour_items},
    text::clean,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    /// What can be done anywhere.
    Commands,
    /// Those that are typed after a `/`.
    Slash,
    Settings,
    Accounts,
    Buddy,
    Colours,
    /// How loud the microphone is, or the speakers.
    Volume(bool),
    Noise,
    Friends,
    /// Someone, by user id and name.
    Person(String, String),
    Requests,
    /// A message request, by channel.
    Request(String),
    Members,
    Message(String),
    React(String),
    Status,
    Microphones,
    Speakers,
    Cameras,
    /// The screens and cameras to watch.
    Stages,
    Quality,
    /// `y` or `n` for something that can't be taken back.
    Sure(String, Box<Action>),
    /// The form a bot opened, one of its fields, and a menu of a bot's to
    /// pick several from.
    Form,
    Field(usize),
    Picks,
    /// A server's settings, by its id.
    Server(String),
    Channels(String),
    /// By id and name, and whether it's a text channel.
    Channel(String, String, bool),
    Roles(String),
    /// A role, and its colours to pick from, by the server's id and its own.
    Role(String, String),
    RoleColours(String, String),
    /// Someone in the open server, by id and name.
    Moderate(String, String),
    Plugins,
    Plugin(String),
    /// What a plugin drew somewhere.
    Drawn(String, Slot),
    /// Something to type.
    Ask(Ask),
    /// What Discord answered, which stays as it came.
    Answer(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    Search,
    Attach,
    AddFriend,
    Invite,
    Gif,
    StatusText,
    BuddyName,
    /// A login, which shows as dots.
    Token,
    /// A field of the open form, and what's in it.
    Field(usize, String),
    Change(Change),
    /// The folder of a plugin.
    Plugin,
    /// A plugin's setting, by its id and the setting's key, and a field it
    /// drew, each with what's in it.
    Setting(String, String, String),
    Widget(Widget, String),
}

impl Ask {
    fn title(&self) -> &'static str {
        match self {
            Self::Search => "Search for",
            Self::Attach => "Path of the file",
            Self::AddFriend => "Their username",
            Self::Invite => "Invite link",
            Self::Gif => "Search for a GIF",
            Self::StatusText => "What to say (- for nothing)",
            Self::BuddyName => "What to call it",
            Self::Token => "Your own token, never anyone else's",
            Self::Field(..) | Self::Setting(..) | Self::Widget(..) => "Your answer",
            Self::Change(change) => change.title(),
            Self::Plugin => "Path of the plugin's folder",
        }
    }

    pub fn action(self, text: String) -> Action {
        match self {
            Self::Search => Action::Search(text),
            Self::Attach => Action::Attach(text),
            Self::AddFriend => Action::AddFriend(text),
            Self::Invite => Action::Invite(text),
            Self::Gif => Action::Gifs(text),
            Self::StatusText => Action::StatusText(text),
            Self::BuddyName => Action::Buddy(Do::Name(text)),
            Self::Token => Action::LinkToken(text),
            Self::Field(..) => Action::Nothing,
            Self::Change(change) => Action::Change(change, text),
            Self::Plugin => Action::ReviewPlugin(text),
            Self::Setting(plugin, key, _) => {
                let value = settings::Input::Text(text);
                Action::Plugin(plugins::Change::Set(plugin, key, value))
            }
            Self::Widget(widget, _) => Action::Plugin(plugins::Change::Use(widget, text)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// A heading, or text to read.
    Nothing,
    Do(Action),
    Go(Place),
    Show(Page),
    /// What a key does to the message the menu is of.
    Key(char),
    /// Does something and leaves the menu open.
    Stay(Action),
    /// Runs one of Accord's own commands with nothing after it.
    Run(&'static str),
    /// Puts text in place of all that's typed.
    Fill(String),
    /// Puts text in place of the word before the cursor, and what to send
    /// for it.
    Complete(String, String),
    /// Picks a value in a field of the open form, or in a bot's menu, or
    /// takes it back.
    Toggle(Option<usize>, String),
    /// Checks or unchecks a field of the open form.
    Check(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    /// Fainter, after the label.
    pub note: String,
    pub pick: Pick,
    /// The address of a picture shown beside the list while it's picked.
    pub picture: Option<String>,
    pub colour: Option<u32>,
}

impl Item {
    pub fn new(label: impl AsRef<str>, note: impl AsRef<str>, pick: Pick) -> Self {
        Self {
            label: clean(label.as_ref()).replace('\n', " "),
            note: clean(note.as_ref()).replace('\n', " "),
            pick,
            picture: None,
            colour: None,
        }
    }

    /// In a role's colour, where 0 is none.
    pub fn coloured(self, colour: u32) -> Self {
        Self {
            colour: (colour != 0).then_some(colour),
            ..self
        }
    }

    pub fn picturing(self, address: String) -> Self {
        Self {
            picture: Some(address),
            ..self
        }
    }

    pub fn heading(label: impl AsRef<str>) -> Self {
        Self::new(label, "", Pick::Nothing)
    }
}

pub struct Menu {
    pub page: Page,
    items: Vec<Item>,
    pub filter: Input,
    /// The row picked, among [`Self::shown`].
    pub row: usize,
    /// The first row on screen, as last drawn.
    pub top: Cell<usize>,
}

impl Menu {
    pub fn new(page: Page, items: Vec<Item>) -> Self {
        let mut menu = Self {
            page,
            items,
            filter: Input::default(),
            row: 0,
            top: Cell::default(),
        };
        menu.settle();
        menu
    }

    /// The items with every word typed in them.
    pub fn shown(&self) -> impl Iterator<Item = &Item> {
        let wanted = self.filter.text.to_lowercase();
        self.items.iter().filter(move |item| {
            if wanted.is_empty() {
                return true;
            }
            let text = format!("{} {}", item.label, item.note).to_lowercase();
            item.pick != Pick::Nothing && wanted.split_whitespace().all(|word| text.contains(word))
        })
    }

    /// Picks the first item what's typed leaves.
    pub fn narrowed(&mut self) {
        self.row = 0;
        self.settle();
    }

    /// Shows every item again, on the one that's picked.
    fn widen(&mut self) {
        let picked = self.shown().nth(self.row);
        let at = picked.and_then(|picked| self.items.iter().position(|item| item == picked));
        self.filter.take();
        self.row = at.unwrap_or(0);
    }

    /// Moves to the first row that does something, from the one it's on.
    fn settle(&mut self) {
        let last = self.shown().count().saturating_sub(1);
        let row = self.row.min(last);
        let next = self
            .shown()
            .skip(row)
            .position(|item| item.pick != Pick::Nothing);
        self.row = next.map_or(row, |next| row + next);
    }

    fn step(&mut self, down: bool) {
        let picks: Vec<_> = self
            .shown()
            .map(|item| item.pick != Pick::Nothing)
            .collect();
        // Text to read scrolls line by line.
        let any = picks.iter().any(|pick| *pick);
        let next = match down {
            true => (self.row + 1..picks.len()).find(|row| picks[*row] || !any),
            false => (0..self.row.min(picks.len()))
                .rev()
                .find(|row| picks[*row] || !any),
        };
        self.row = next.unwrap_or(self.row);
    }

    /// Picks the row at `at`, if it does something.
    pub fn pick_row(&mut self, at: usize) -> bool {
        let does = self
            .shown()
            .nth(at)
            .is_some_and(|item| item.pick != Pick::Nothing);
        if does {
            self.row = at;
        }
        does
    }

    pub fn title(&self) -> String {
        match &self.page {
            Page::Commands | Page::Slash => "Commands".into(),
            Page::Settings => "Settings".into(),
            Page::Accounts => "Accounts".into(),
            Page::Buddy => "Your buddy".into(),
            Page::Colours => "Colour".into(),
            Page::Volume(false) => "Microphone volume".into(),
            Page::Volume(true) => "Speaker volume".into(),
            Page::Noise => "Noise removal".into(),
            Page::Friends => "Friends".into(),
            Page::Person(_, name) => clean(name),
            Page::Requests | Page::Request(_) => "Message requests".into(),
            Page::Members => "Members".into(),
            Page::Message(_) => "This message".into(),
            Page::React(_) => "React with".into(),
            Page::Status => "Show as".into(),
            Page::Microphones => "Microphone".into(),
            Page::Speakers => "Speakers".into(),
            Page::Cameras => "Camera".into(),
            Page::Stages => "Watch".into(),
            Page::Quality => "Stream quality".into(),
            Page::Sure(what, _) => format!("{}?", clean(what)),
            Page::Form => "Fill in".into(),
            Page::Field(_) | Page::Picks => "Pick".into(),
            Page::Server(_) => "Server settings".into(),
            Page::Channels(_) => "Channels".into(),
            Page::Channel(_, name, _) | Page::Moderate(_, name) => clean(name),
            Page::Roles(_) | Page::Role(..) => "Roles".into(),
            Page::RoleColours(..) => "Colour".into(),
            Page::Plugins | Page::Plugin(_) | Page::Drawn(..) => "Plugins".into(),
            Page::Ask(ask) => ask.title().into(),
            Page::Answer(title) => clean(title),
        }
    }
}

fn presence(presence: Presence) -> (&'static str, &'static str) {
    match presence {
        Presence::Online => ("●", "online"),
        Presence::Mobile => ("●", "on a phone"),
        Presence::Idle => ("◐", "idle"),
        Presence::DoNotDisturb => ("⊖", "do not disturb"),
        Presence::Offline => ("○", "offline"),
    }
}

impl App {
    pub fn show_menu(&mut self, page: Page) {
        if page == Page::Accounts {
            self.list_accounts();
        }
        let mut menu = Menu::new(page.clone(), self.items(&page));
        if let Page::Ask(Ask::Field(_, text) | Ask::Setting(_, _, text) | Ask::Widget(_, text)) =
            page
        {
            menu.filter.set(text);
        }
        self.push_menu(menu);
    }

    pub fn push_menu(&mut self, menu: Menu) {
        if self.focus != Focus::Menu {
            self.under = match self.focus {
                Focus::Switcher | Focus::Viewer => self.resting(),
                focus => focus,
            };
        }
        self.menus.push(menu);
        self.focus = Focus::Menu;
    }

    /// Where the keys go with nothing over the channel.
    pub fn resting(&self) -> Focus {
        match self.open {
            Some(_) => Focus::Composer,
            None => Focus::Sidebar,
        }
    }

    pub fn close_menus(&mut self) {
        self.menus.clear();
        if self.focus == Focus::Menu {
            self.focus = self.under;
        }
        if self.focus == Focus::Messages && self.selected.is_none() {
            self.focus = self.resting();
        }
    }

    /// Makes the menu on screen again from what changed.
    pub fn refresh_menu(&mut self) {
        let Some(menu) = self.menus.last() else {
            return;
        };
        let page = menu.page.clone();
        if matches!(page, Page::Answer(_) | Page::React(_)) {
            return;
        }
        let items = self.items(&page);
        if let Some(menu) = self.menus.last_mut()
            && menu.items != items
        {
            menu.items = items;
            menu.settle();
        }
    }

    pub fn menu_key(&mut self, key: KeyEvent) -> Option<Action> {
        let menu = self.menus.last_mut()?;
        match key.code {
            KeyCode::Esc => {
                let closed = self.menus.pop().map(|menu| menu.page);
                if let Some(Page::Drawn(plugin, Slot::Dialog)) = closed {
                    self.drawn
                        .retain(|drawn| drawn.plugin != plugin || drawn.slot != Slot::Dialog);
                    if self.menus.is_empty() {
                        self.close_menus();
                    }
                    let close = plugins::Change::Close(plugin, Slot::Dialog);
                    return Some(Action::Plugin(close));
                }
                match self.menus.is_empty() {
                    true => self.close_menus(),
                    false => self.refresh_menu(),
                }
            }
            KeyCode::Up => menu.step(false),
            KeyCode::Down => menu.step(true),
            KeyCode::Char('y') if let Page::Sure(_, action) = &menu.page => {
                let action = (**action).clone();
                self.close_menus();
                return Some(action);
            }
            KeyCode::Enter => {
                if let Page::Ask(ask) = menu.page.clone() {
                    let text = menu.filter.take();
                    if let Ask::Field(at, _) = ask {
                        self.menus.pop();
                        self.fill(at, text);
                        self.refresh_menu();
                        return None;
                    }
                    if matches!(ask, Ask::Setting(..) | Ask::Widget(..)) {
                        // Back to the others; one may be emptied too.
                        self.menus.pop();
                        return Some(ask.action(text));
                    }
                    self.close_menus();
                    return (!text.trim().is_empty()).then(|| ask.action(text));
                }
                let pick = menu.shown().nth(menu.row)?.pick.clone();
                return self.pick(pick);
            }
            _ => {
                if menu.filter.key(key) {
                    menu.narrowed();
                }
            }
        }
        None
    }

    fn pick(&mut self, pick: Pick) -> Option<Action> {
        let of = self.menus.first().map(|menu| menu.page.clone());
        if let Some(menu) = self.menus.last_mut() {
            menu.widen();
        }
        match pick {
            Pick::Nothing => return None,
            Pick::Show(page) => {
                self.show_menu(page);
                return None;
            }
            Pick::Toggle(at, value) => {
                if self.toggle(at, value) {
                    self.menus.pop();
                }
                self.refresh_menu();
                return None;
            }
            Pick::Stay(action) => return Some(action),
            Pick::Check(at) => {
                let form = self.form.as_mut();
                if let Some(field) = form.and_then(|form| form.fields.get_mut(at)) {
                    field.checked ^= true;
                }
                self.refresh_menu();
                return None;
            }
            _ => self.close_menus(),
        }
        match pick {
            Pick::Do(action) => return Some(action),
            Pick::Go(place) => return self.go(place),
            Pick::Run(name) => {
                // What was typed to find it.
                if self.input.text.starts_with('/') {
                    self.input.take();
                }
                return self.run(name, "");
            }
            Pick::Key(key) => {
                let Some(Page::Message(id)) = of else {
                    return None;
                };
                self.selected = Some(id);
                self.focus = Focus::Messages;
                return self.message_key(KeyEvent::from(KeyCode::Char(key)), None);
            }
            Pick::Fill(text) => {
                self.input.set(text);
                self.focus = Focus::Composer;
            }
            Pick::Complete(shown, sent) => {
                self.complete(&shown, &sent);
                self.focus = Focus::Composer;
            }
            Pick::Nothing | Pick::Show(_) | Pick::Stay(_) | Pick::Toggle(..) | Pick::Check(_) => {}
        }
        None
    }

    fn items(&self, page: &Page) -> Vec<Item> {
        match page {
            Page::Commands => self.commands(),
            Page::Slash => commands::items(""),
            Page::Settings => self.settings_items(),
            Page::Accounts => self.account_items(),
            Page::Buddy => self.buddy_items(),
            Page::Colours => self.colour_choices(),
            Page::Volume(speakers) => self.volume_choices(*speakers),
            Page::Noise => self.noise_choices(),
            Page::Friends => self.friends(),
            Page::Person(id, name) => self.person(id, name),
            Page::Requests => self.requests(),
            Page::Request(channel) => request(channel, self),
            Page::Members => self.member_items(),
            Page::Message(id) => self.message_items(id),
            Page::React(id) => emoji_items(id),
            Page::Status => status_items(),
            Page::Microphones => devices(
                &self.call.microphones,
                &self.call.microphone,
                Action::Microphone,
            ),
            Page::Speakers => devices(&self.call.speakers, &self.call.speaker, Action::Speaker),
            Page::Cameras => devices(&self.call.cameras, &self.call.camera, Action::UseCamera),
            Page::Stages => self.stage_items(),
            Page::Quality => self.quality_items(),
            Page::Sure(_, action) => vec![
                Item::new("No, go back", "Esc", Pick::Do(Action::Nothing)),
                Item::new("Yes", "y", Pick::Do((**action).clone())),
            ],
            Page::Form => self.form_items(),
            Page::Field(at) => self.field_items(Some(*at)),
            Page::Picks => self.field_items(None),
            Page::Server(guild) => self.server_items(guild),
            Page::Channels(guild) => self.channels_items(guild),
            Page::Channel(id, name, text) => channel_items(id, name, *text),
            Page::Roles(guild) => self.roles_items(guild),
            Page::Role(guild, role) => self.role_items(guild, role),
            Page::RoleColours(guild, role) => colour_items(guild, role),
            Page::Moderate(id, name) => self.moderation_items(id, name),
            Page::Plugins => self.plugins_items(),
            Page::Plugin(id) => self.plugin_items(id),
            Page::Drawn(plugin, slot) => self.drawing(plugin, *slot),
            Page::Ask(..) | Page::Answer(_) => Vec::new(),
        }
    }

    fn commands(&self) -> Vec<Item> {
        let act = |label: &str, note: &str, action| Item::new(label, note, Pick::Do(action));
        let show = |label: &str, note: &str, page| Item::new(label, note, Pick::Show(page));
        let mut items = Vec::new();
        if let Some(form) = &self.form {
            let label = format!("Back to the form “{}”", form.title);
            items.push(show(&label, "", Page::Form));
        }
        if self.call.active() {
            let mute = if self.call.muted { "Unmute" } else { "Mute" };
            let deafen = if self.call.deafened {
                "Undeafen"
            } else {
                "Deafen"
            };
            items.extend([
                act(mute, "F2", Action::Mute),
                act(deafen, "F3", Action::Deafen),
                act("Leave the call", "F4", Action::Leave),
            ]);
            items.extend(self.sharing_items());
        }
        if let Some(open) = &self.open {
            if open.guild != PRIVATE {
                items.push(act("Search this server…", "", Action::Nothing));
            } else {
                if !self.in_call(open) {
                    let label = match self.has_call(&open.id) {
                        true => "Join the call",
                        false => "Call",
                    };
                    items.push(act(label, "F5; you join muted", Action::Join(open.clone())));
                }
                items.push(act("Search this conversation…", "", Action::Nothing));
            }
            if let Some(search) = items.last_mut() {
                search.pick = Pick::Show(Page::Ask(Ask::Search));
            }
            items.extend([
                show(
                    "Add a file…",
                    "or drop it here; Alt+V pastes a copied one",
                    Page::Ask(Ask::Attach),
                ),
                show("Send a GIF…", "", Page::Ask(Ask::Gif)),
                act("Trending GIFs", "", Action::Gifs(String::new())),
                act("Send a sticker…", "", Action::Stickers),
                act("Pinned messages", "", Action::Pins),
                show("Members", "", Page::Members),
                act(
                    "Apps' commands",
                    "or type / and press Tab",
                    Action::Commands(String::new()),
                ),
            ]);
            if open.guild != PRIVATE {
                items.push(act("Threads", "", Action::Threads(open.clone())));
                items.push(show(
                    "Server settings…",
                    "",
                    Page::Server(open.guild.clone()),
                ));
            }
        }
        items.extend([
            act("Go to the next unread", "Ctrl+N", Action::NextUnread),
            show("Friends", "", Page::Friends),
            show("Message requests", "", Page::Requests),
            show("Add a friend…", "", Page::Ask(Ask::AddFriend)),
            show("Join a server…", "", Page::Ask(Ask::Invite)),
            show("Show me as…", &self.snapshot.presence, Page::Status),
            act("Microphone…", "", Action::Devices(false)),
            act("Speakers…", "", Action::Devices(true)),
            act("Plugins…", "", Action::Plugins),
            show("Switch accounts…", "/account", Page::Accounts),
            show("Settings…", "/settings", Page::Settings),
            act("Quit", "Ctrl+Q", Action::Quit),
        ]);
        let quit = items.len() - 1;
        items.splice(quit..quit, self.drawing_items());
        items
    }

    fn friends(&self) -> Vec<Item> {
        let mut items = vec![Item::new(
            "+ Add a friend…",
            "",
            Pick::Show(Page::Ask(Ask::AddFriend)),
        )];
        let waiting = self.waiting_requests();
        if waiting > 0 {
            items.push(Item::new(
                format!("Message requests ({waiting})"),
                "",
                Pick::Show(Page::Requests),
            ));
        }
        let requests = &self.snapshot.friend_requests;
        if !requests.is_empty() {
            items.push(Item::heading("Friend requests"));
        }
        for request in requests.iter() {
            let note = match (request.incoming, request.spam) {
                (true, true) => "wants to be your friend, may be spam",
                (true, false) => "wants to be your friend",
                (false, _) => "you asked",
            };
            let page = Page::Person(request.user_id.clone(), request.name.clone());
            items.push(Item::new(&request.name, note, Pick::Show(page)));
        }
        let mut friends: Vec<_> = self.snapshot.friend_list.iter().collect();
        friends.sort_by_key(|friend| friend.presence.unwrap_or_default() == Presence::Offline);
        items.push(Item::heading(format!("Friends ({})", friends.len())));
        for friend in friends {
            let (dot, state) = presence(friend.presence.unwrap_or_default());
            let page = Page::Person(friend.user_id.clone(), friend.name.clone());
            let doing = friend.activity.as_deref().unwrap_or(state);
            items.push(Item::new(
                format!("{dot} {}", friend.name),
                doing,
                Pick::Show(page),
            ));
        }
        items
    }

    fn person(&self, id: &str, name: &str) -> Vec<Item> {
        let id = id.to_owned();
        let me = self.snapshot.user_id.as_ref() == Some(&id);
        let mut items = vec![Item::new(
            "Profile",
            "",
            Pick::Do(Action::Profile(id.clone())),
        )];
        items.extend(self.plugin_person_items(&id));
        if me {
            return items;
        }
        let act = |label, action| Item::new(label, "", Pick::Do(action));
        let sure = |label, what: &str, action| {
            let page = Page::Sure(format!("{what} {name}"), Box::new(action));
            Item::new(label, "", Pick::Show(page))
        };
        let mut requests = self.snapshot.friend_requests.iter();
        let blocked = self.snapshot.blocked.contains(&id);
        match requests.find(|request| request.user_id == id) {
            Some(request) if request.incoming => items.extend([
                act("Accept the friend request", Action::Befriend(id.clone())),
                act("Ignore the friend request", Action::Unrequest(id.clone())),
            ]),
            Some(_) => items.push(act(
                "Take the friend request back",
                Action::Unrequest(id.clone()),
            )),
            None if self.snapshot.friends.contains(&id) => items.push(sure(
                "Remove as a friend…",
                "Remove as a friend:",
                Action::Unfriend(id.clone()),
            )),
            None if !blocked => items.push(act("Add as a friend", Action::Befriend(id.clone()))),
            None => {}
        }
        if blocked {
            items.push(act("Unblock", Action::Block(id.clone(), false)));
        } else {
            items.insert(0, act("Message", Action::Message(id.clone())));
            let mut dms = self.snapshot.conversations.iter();
            let dm = dms.find(|dm| dm.person.as_ref() == Some(&id));
            let place = dm.and_then(|dm| self.direct_with(&dm.id));
            if let Some(place) = place.filter(|place| !self.in_call(place)) {
                items.insert(1, sure("Call…", "Call", Action::Join(place)));
            }
            items.push(sure("Block…", "Block", Action::Block(id.clone(), true)));
        }
        if self.open.as_ref().is_some_and(|open| open.guild != PRIVATE) {
            let page = Page::Moderate(id, name.to_owned());
            items.push(Item::new("Moderate…", "", Pick::Show(page)));
        }
        items
    }

    pub fn waiting_requests(&self) -> usize {
        let dms = self.snapshot.conversations.iter();
        dms.filter(|dm| dm.request && !dm.spam).count()
    }

    fn requests(&self) -> Vec<Item> {
        let mut dms: Vec<_> = self
            .snapshot
            .conversations
            .iter()
            .filter(|dm| dm.request)
            .collect();
        dms.sort_by_key(|dm| dm.spam);
        if dms.is_empty() {
            return vec![Item::heading("No message requests.")];
        }
        let items = dms.into_iter().map(|dm| {
            let note = if dm.spam { "may be spam" } else { "" };
            Item::new(&dm.name, note, Pick::Show(Page::Request(dm.id.clone())))
        });
        items.collect()
    }

    fn member_items(&self) -> Vec<Item> {
        let mut items = Vec::new();
        let mut group = "";
        for member in &self.members {
            if member.group != group {
                group = &member.group;
                items.push(Item::heading(group));
            }
            let (dot, _) = presence(member.presence);
            let note = member.username.as_deref().unwrap_or_default();
            let page = Page::Person(member.user_id.clone(), member.name.clone());
            items.push(Item::new(
                format!("{dot} {}", member.name),
                note,
                Pick::Show(page),
            ));
        }
        if items.is_empty() {
            // A one-to-one DM has no list.
            let open = self.open.as_ref().map(|open| &open.id);
            let mut dms = self.snapshot.conversations.iter();
            if let Some(dm) = dms.find(|dm| Some(&dm.id) == open)
                && let Some(person) = &dm.person
            {
                return self.person(person, &dm.name);
            }
            items.push(Item::heading("Discord hasn't sent the members yet."));
        }
        items
    }

    fn message_items(&self, id: &str) -> Vec<Item> {
        let Some(message) = self.messages.iter().find(|message| message.id == id) else {
            return vec![Item::heading("This message is gone.")];
        };
        let act = |label: String, note: &str, action| Item::new(label, note, Pick::Do(action));
        let mut items = bot_items(message);
        items.extend(poll_items(message));
        if message.system.is_none() {
            items.push(Item::new("Reply", "r", Pick::Key('r')));
        }
        items.push(Item::new(
            "React…",
            "a",
            Pick::Show(Page::React(id.to_owned())),
        ));
        items.push(Item::new("Copy the text", "c", Pick::Key('c')));
        for reaction in &message.reactions {
            let label = match reaction.me {
                true => format!("Take back {}", reaction.key),
                false => format!("React {} too", reaction.key),
            };
            let action = Action::React {
                id: id.to_owned(),
                emoji: reaction.emoji.clone(),
                add: !reaction.me,
            };
            items.push(act(label, &reaction.count.to_string(), action));
        }
        if !crate::pictures::viewable(message).is_empty() {
            items.push(Item::new("View pictures", "v", Pick::Key('v')));
        }
        for file in message.attachments.iter().filter(|file| !file.from_embed) {
            let save = Action::Save(vec![(file.name.clone(), file.url.to_string())]);
            items.push(act(
                format!("Save {}", file.name),
                "among your downloads",
                save,
            ));
            let action = Action::Browse(file.url.to_string());
            items.push(act(
                format!("Open {}", file.name),
                "in your browser",
                action,
            ));
        }
        let links = message
            .embeds
            .iter()
            .filter_map(|embed| embed.url.as_deref());
        for link in crate::text::links(&message.content).chain(links) {
            items.push(act(
                format!("Open {link}"),
                "in your browser",
                Action::Browse(link.to_owned()),
            ));
        }
        if let (Some(thread), Some(open)) = (&message.thread, &self.open) {
            let place = Place {
                guild: open.guild.clone(),
                server: open.server.clone(),
                id: thread.id.clone(),
                name: format!("↳ {}", clean(&thread.name)),
                ..Place::default()
            };
            items.push(Item::new(
                format!("Open thread {}", thread.name),
                "",
                Pick::Go(place),
            ));
        }
        if self.own(message) {
            if message.editable {
                items.push(Item::new("Edit", "e", Pick::Key('e')));
            }
            if !message.undeletable {
                items.push(Item::new("Delete", "d", Pick::Key('d')));
            }
        }
        items.extend(self.plugin_message_items(message));
        let pin = if message.pinned { "Unpin" } else { "Pin" };
        let action = Action::Pin(id.to_owned(), !message.pinned);
        items.push(act(pin.into(), "", action));
        if message.webhook.is_none() {
            let name = self.author(message);
            let page = Page::Person(message.author_id.clone(), name.clone());
            items.push(Item::new(format!("{name}…"), "", Pick::Show(page)));
        }
        items
    }
}

fn request(channel: &str, app: &App) -> Vec<Item> {
    let mut dms = app.snapshot.conversations.iter();
    let Some(dm) = dms.find(|dm| dm.id == channel && dm.request) else {
        return vec![Item::heading("Answered.")];
    };
    let place = Place {
        guild: PRIVATE.into(),
        id: dm.id.clone(),
        name: clean(&dm.name),
        read_only: true,
        request: true,
        ..Place::default()
    };
    let answer = |accept| Pick::Do(Action::Answer(channel.to_owned(), accept));
    vec![
        Item::new("Read it", "they won't know", Pick::Go(place)),
        Item::new("Accept", "you can write to each other", answer(true)),
        Item::new("Ignore", "", answer(false)),
    ]
}

/// A bot message's buttons and menus.
fn bot_items(message: &Message) -> Vec<Item> {
    let mut items = Vec::new();
    let rows = message.components.iter().flat_map(|card| &card.rows);
    let press = |custom_id: &str, kind, values| Action::Press {
        message: message.id.clone(),
        custom_id: custom_id.to_owned(),
        kind,
        values,
    };
    let mut button = |button: &components::Button| {
        let label = crate::text::button(button);
        let pick = match (&button.url, &button.custom_id) {
            _ if button.disabled => return,
            (Some(url), _) => Pick::Do(Action::Browse(url.clone())),
            (None, Some(id)) => Pick::Do(press(id, 2, None)),
            (None, None) => return,
        };
        items.push(Item::new(format!("[ {label} ]"), "", pick));
    };
    let mut menus = Vec::new();
    for row in rows {
        match row {
            Row::Buttons(buttons) => buttons.iter().for_each(&mut button),
            Row::Text {
                beside: Some(components::Beside::Button(beside)),
                ..
            } => button(beside),
            Row::Select {
                text,
                disabled: false,
                kind,
                custom_id,
                max_values,
                ..
            } if *kind != 3 || *max_values > 1 => {
                let pick = Action::PickFrom(message.id.clone(), custom_id.clone());
                menus.push(Item::new(format!("▾ {text}…"), "", Pick::Do(pick)));
            }
            Row::Select {
                text,
                disabled: false,
                custom_id,
                options,
                ..
            } => {
                menus.push(Item::heading(text));
                menus.extend(options.iter().map(|option| {
                    let pick = Pick::Do(press(custom_id, 3, Some(vec![option.value.clone()])));
                    let note = option.description.as_deref().unwrap_or_default();
                    Item::new(format!("▾ {}", option.label), note, pick)
                }));
            }
            _ => {}
        }
    }
    items.extend(menus);
    items
}

fn poll_items(message: &Message) -> Vec<Item> {
    let Some(poll) = message.poll.as_ref().filter(|poll| !poll.finalized) else {
        return Vec::new();
    };
    let items = poll.answers.iter().map(|answer| {
        let mine = poll
            .answers
            .iter()
            .filter(|known| known.me && known.id != answer.id);
        let mut answers: Vec<u64> = match poll.multiselect {
            true => mine.map(|known| known.id).collect(),
            false => Vec::new(),
        };
        if !answer.me {
            answers.push(answer.id);
        }
        let label = match answer.me {
            true => format!("Take back your vote for {}", answer.text),
            false => format!("Vote for {}", answer.text),
        };
        let action = Action::Vote(message.id.clone(), answers);
        Item::new(label, answer.votes.to_string(), Pick::Do(action))
    });
    items.collect()
}

fn emoji_items(message: &str) -> Vec<Item> {
    let items = emojis::iter().map(|emoji| {
        let action = Action::React {
            id: message.to_owned(),
            emoji: emoji.as_str().to_owned(),
            add: true,
        };
        let name = emoji.shortcode().unwrap_or(emoji.name());
        Item::new(format!("{} {}", emoji.as_str(), name), "", Pick::Do(action))
    });
    items.collect()
}

fn status_items() -> Vec<Item> {
    let states = [
        ("Online", "online"),
        ("Idle", "idle"),
        ("Do not disturb", "dnd"),
        ("Invisible", "invisible"),
    ];
    let items = states.map(|(label, state)| Item::new(label, "", Pick::Do(Action::Status(state))));
    items.into()
}

fn devices(known: &[Device], chosen: &Option<String>, action: fn(String) -> Action) -> Vec<Item> {
    if known.is_empty() {
        return vec![Item::heading("Looking for devices…")];
    }
    let items = known.iter().map(|device| {
        let note = if chosen.as_ref() == Some(&device.id) {
            "in use"
        } else {
            ""
        };
        Item::new(&device.name, note, Pick::Do(action(device.id.clone())))
    });
    items.collect()
}
