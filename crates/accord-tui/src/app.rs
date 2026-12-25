//! What the terminal shows, and what keys and Discord's events do to it.
//! Nothing here waits or talks to Discord: a key gives an [`Action`], which
//! `client` carries out.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use yapfast_core::{
    application::{InteractionModal, ModalField},
    plugins::PluginState,
    stream_worker::Source,
    voice,
};
use yapfast_discord::{
    api::upload_limit,
    marked::{MarkedChannel, MarkedServer},
    member_list::ListedMember,
    message::{Message, Page, Reply},
    ready::{Access, PRIVATE},
    server_settings::Roles,
    service::{Live, Snapshot, Status, VoiceMember},
    token,
};

use crate::{
    accounts::Linking,
    buddy, commands,
    files::{self, Attached, MOST},
    menu::{self, Item, Menu, Pick},
    mouse::Areas,
    pictures::{self, Picture, Pictures},
    plugins,
    server::{Change, Listing, Moderation, RoleEdit},
    settings,
    stage::Stage,
    text::{Person, Tagged, clean, tag},
};

/// How many messages the open channel keeps while its newest are on screen.
const KEPT: usize = 400;
/// How long someone counts as typing after Discord says so.
const TYPING: Duration = Duration::from_secs(10);

/// What opening a channel does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Text,
    /// Joins its call, then shows its chat.
    Voice,
    /// Lists its posts.
    Forum,
}

/// A channel, thread or DM to open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    /// The server's id, or [`PRIVATE`].
    pub guild: String,
    pub id: String,
    pub name: String,
    /// The server's name, for the switcher; empty for a DM.
    pub server: String,
    pub unread: bool,
    pub mentions: u64,
    pub read_only: bool,
    pub kind: Kind,
    /// A message request, which reading doesn't mark read.
    pub request: bool,
}

/// A line of the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Heading(String),
    /// Opens the friends menu, with how many wait for an answer.
    Friends(usize),
    /// Someone in the voice channel above.
    Person(String),
    /// A folder of servers.
    Folder {
        id: String,
        name: String,
        color: Option<u32>,
        open: bool,
        unread: bool,
        mentions: u64,
    },
    Server {
        id: String,
        name: String,
        /// In the folder above.
        foldered: bool,
        open: bool,
        unread: bool,
        mentions: u64,
    },
    Place(Place),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Sidebar,
    Composer,
    /// On a message, to answer, edit or delete it.
    Messages,
    Switcher,
    Menu,
    /// On a picture, over everything.
    Viewer,
    /// On someone's screen or camera, over everything.
    Stage,
}

/// What the composer's text is for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    New,
    Reply {
        id: String,
        author: String,
    },
    Edit(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Quit,
    /// Goes on as another linked account, by its id.
    Account(String),
    LinkAccount,
    LinkToken(String),
    StopLinking,
    LogOut,
    Buddy(buddy::Do),
    Open,
    Older,
    Send {
        text: String,
        reply: Option<String>,
    },
    Edit {
        id: String,
        text: String,
    },
    Delete(String),
    Browse(String),
    Copy(String),
    /// What was asked about isn't done.
    Nothing,
    React {
        id: String,
        emoji: String,
        add: bool,
    },
    /// All the answers to a poll this account now has.
    Vote(String, Vec<u64>),
    Pin(String, bool),
    /// Uses a bot's button or menu.
    Press {
        message: String,
        custom_id: String,
        kind: u64,
        values: Option<Vec<String>>,
    },
    /// Adds the file at a path to the message being written.
    Attach(String),
    /// Adds what was copied, which may be files or a picture.
    Paste,
    /// Saves files, each by name and address, among the downloads.
    Save(Vec<(String, String)>),
    /// Runs an app's command as typed.
    Command(String),
    /// Lists the apps' commands starting so.
    Commands(String),
    /// Lists a forum's posts or a channel's threads.
    Threads(Place),
    Pins,
    Search(String),
    Profile(String),
    Message(String),
    Befriend(String),
    AddFriend(String),
    Unrequest(String),
    Unfriend(String),
    Block(String, bool),
    /// Accepts or ignores a message request.
    Answer(String, bool),
    /// Joins a voice channel or a DM's call.
    Join(Place),
    Decline(String),
    Leave,
    Mute,
    Deafen,
    /// Lists microphones, or speakers.
    Devices(bool),
    Microphone(String),
    Speaker(String),
    Status(&'static str),
    /// The words beside this account's name, or none for `-`.
    StatusText(String),
    /// Shows a screen or camera of the call, or none.
    Watch(Option<Stage>),
    /// Lists what can be shared.
    Share,
    ShareThis(Source),
    StopShare,
    ShareSize(voice::Resolution),
    ShareRate(u32),
    ShareSound(bool),
    /// Turns the camera on or off.
    Camera,
    Cameras,
    UseCamera(String),
    /// Lists GIFs for these words, or those trending without any.
    Gifs(String),
    /// Sends a GIF, by its address.
    Gif(String),
    Stickers,
    Sticker(String),
    Invite(String),
    JoinServer(String),
    /// Sends the open form.
    SubmitForm,
    /// Opens a bot's menu to pick several from, by message and its own id.
    PickFrom(String, String),
    SendPicks,
    /// Names or writes something of a server's.
    Change(Change, String),
    Moderate(Moderation),
    /// Lists something of a server's, by its id.
    List(String, Listing),
    /// Fetches a server's roles, to list or to show again.
    Roles(String),
    /// Changes a role, by its server's id and its own.
    Role(String, String, RoleEdit),
    /// Lists a server's audit log, from the entry before this one.
    Audit(String, Option<String>),
    /// Opens the form for a forum's new post.
    NewPost(Place),
    /// Makes an invite to a channel.
    NewInvite(String),
    Plugins,
    /// Reads what the plugin in a folder may do.
    ReviewPlugin(String),
    Plugin(plugins::Change),
    /// Changes a setting of the terminal's.
    Set(settings::Set),
    NextUnread,
}

#[derive(Default)]
pub struct Input {
    pub text: String,
    /// A byte offset into `text`, always at a character's start.
    pub cursor: usize,
}

impl Input {
    pub fn insert(&mut self, text: &str) {
        self.text.insert_str(self.cursor, text);
        self.cursor += text.len();
    }

    pub fn set(&mut self, text: String) {
        self.cursor = text.len();
        self.text = text;
    }

    pub fn take(&mut self) -> String {
        self.cursor = 0;
        std::mem::take(&mut self.text)
    }

    fn before(&self) -> usize {
        self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(at, _)| at)
    }

    fn after(&self) -> usize {
        self.text[self.cursor..]
            .chars()
            .next()
            .map_or(self.cursor, |c| self.cursor + c.len_utf8())
    }

    /// Whether `key` was one that edits text.
    pub fn key(&mut self, key: KeyEvent) -> bool {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('u') if control && !alt => {
                self.text.drain(..self.cursor);
                self.cursor = 0;
            }
            KeyCode::Char('w') if control && !alt => {
                let kept = self.text[..self.cursor].trim_end();
                let start = kept
                    .char_indices()
                    .rfind(|(_, c)| c.is_whitespace())
                    .map_or(0, |(at, c)| at + c.len_utf8());
                self.text.drain(start..self.cursor);
                self.cursor = start;
            }
            // AltGr comes as Ctrl and Alt together, and types.
            KeyCode::Char(c) if control == alt => self.insert(c.encode_utf8(&mut [0; 4])),
            KeyCode::Backspace => {
                let before = self.before();
                self.text.drain(before..self.cursor);
                self.cursor = before;
            }
            KeyCode::Delete => {
                let after = self.after();
                self.text.drain(self.cursor..after);
            }
            KeyCode::Left => self.cursor = self.before(),
            KeyCode::Right => self.cursor = self.after(),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.text.len(),
            _ => return false,
        }
        true
    }
}

pub struct App {
    pub snapshot: Arc<Snapshot>,
    pub focus: Focus,
    pub rows: Vec<Row>,
    /// The sidebar's row the keys act on.
    pub row: usize,
    /// The servers whose channels show.
    expanded: HashSet<String>,
    pub open: Option<Place>,
    /// The open channel's, oldest first.
    pub messages: Vec<Message>,
    pub loading: bool,
    /// The snowflake older history is before, while there is any.
    pub older: Option<u64>,
    /// How many lines the newest message's end is below the view.
    pub scroll: usize,
    /// The message selected, by id.
    pub selected: Option<String>,
    /// The message `d` was pressed on, which `y` deletes.
    deleting: Option<String>,
    pub input: Input,
    pub mode: Mode,
    /// What was typed in other channels and not sent.
    drafts: HashMap<String, (String, Vec<Attached>)>,
    /// What goes with the message being written.
    pub files: Vec<Attached>,
    pub switcher: Input,
    pub switcher_row: usize,
    /// The first rows on screen of the sidebar and the switcher, as last drawn.
    pub tops: [Cell<usize>; 2],
    /// The wheel moved the sidebar from its picked row, until the next key.
    pub wheeled: bool,
    pub areas: Areas,
    /// The last message read before the open channel was opened, if there were
    /// more: a line goes under it.
    read_to: Option<u64>,
    /// The messages that came below while scrolled up.
    pub below: usize,
    pub typing: Vec<(String, Instant)>,
    /// Something to tell, until the next key.
    pub notice: Option<String>,
    /// The page Discord's captcha waits on.
    pub captcha: Option<String>,
    /// The messages' area as last drawn, which scrolling counts in.
    pub view: (usize, usize),
    /// The open menus, the one on screen last.
    pub menus: Vec<Menu>,
    /// Where the keys go once the menus close.
    pub under: Focus,
    /// An answer to show as a menu is coming, unless a key is pressed first.
    pub waiting: bool,
    /// The open channel's members, as far as Discord sent them.
    pub members: Vec<ListedMember>,
    pub pictures: Pictures,
    pub settings: settings::Settings,
    /// The pictures on show in full, by address and name, and which of them.
    pub viewer: (Vec<(String, String)>, usize),
    pub call: voice::State,
    /// The screen or camera on show, and its newest frame.
    pub stage: Option<Stage>,
    pub frame: Option<Picture>,
    /// The room frames have, in pixels, as last drawn.
    pub stage_size: (u32, u32),
    /// Chosen for the next share, before there's one to change.
    pub chosen_quality: Option<voice::StreamQuality>,
    /// The form a bot opened, until it's sent.
    pub form: Option<InteractionModal>,
    /// The forum the open form is a new post of, rather than a bot's.
    pub posting: Option<Place>,
    /// The roles of the server whose settings are open, by its id, and
    /// whether a change of one is on its way.
    pub roles: Option<(String, Roles)>,
    pub saving_role: bool,
    /// The bot's menu being picked from, with its message.
    pub picking: Option<(String, ModalField)>,
    pub plugins: Option<PluginState>,
    pub drawn: Vec<plugins::Drawn>,
    /// What plugins make of the open channel's messages, by the id they know
    /// each by; all of those they were asked about are here.
    pub noted: HashMap<String, Vec<plugins::Noted>>,
    /// A DM Discord is opening, to show once it's listed.
    pub awaited: Option<String>,
    /// Something wants this account's attention: ring the terminal's bell.
    pub bell: bool,
    /// Those linked on this device. The active one is the one shown here, also
    /// once the window goes on as another.
    pub accounts: token::Listing,
    /// Another account being linked.
    pub linking: Option<Linking>,
    pub den: buddy::Den,
    /// The names completed in the composer, and what's sent for them.
    completed: Vec<(String, String)>,
}

impl App {
    pub fn new(snapshot: Arc<Snapshot>) -> Self {
        let mut app = Self {
            snapshot,
            focus: Focus::Sidebar,
            rows: Vec::new(),
            row: 0,
            expanded: HashSet::new(),
            open: None,
            messages: Vec::new(),
            loading: false,
            older: None,
            scroll: 0,
            selected: None,
            deleting: None,
            input: Input::default(),
            mode: Mode::New,
            drafts: HashMap::new(),
            files: Vec::new(),
            switcher: Input::default(),
            switcher_row: 0,
            tops: Default::default(),
            wheeled: false,
            areas: Areas::default(),
            read_to: None,
            below: 0,
            typing: Vec::new(),
            notice: None,
            captcha: None,
            view: (80, 20),
            menus: Vec::new(),
            under: Focus::Sidebar,
            waiting: false,
            members: Vec::new(),
            pictures: Pictures::default(),
            settings: settings::Settings::default(),
            viewer: (Vec::new(), 0),
            call: voice::State::default(),
            stage: None,
            frame: None,
            stage_size: (0, 0),
            chosen_quality: None,
            form: None,
            posting: None,
            roles: None,
            saving_role: false,
            picking: None,
            plugins: None,
            drawn: Vec::new(),
            noted: HashMap::new(),
            awaited: None,
            bell: false,
            accounts: token::Listing::default(),
            linking: None,
            den: buddy::Den::default(),
            completed: Vec::new(),
        };
        app.lay_rows();
        app
    }

    /// Takes in a newer snapshot. Says whether the open channel has to load
    /// again, having missed messages while disconnected.
    pub fn take(&mut self, snapshot: Arc<Snapshot>) -> bool {
        let back = self.snapshot.status != Status::Online && snapshot.status == Status::Online;
        let ringing = self.ringing().map(|place| place.id);
        self.snapshot = snapshot;
        let now = self.ringing().map(|place| place.id);
        self.bell |= now.is_some() && now != ringing;
        self.lay_rows();
        self.refresh_menu();
        if let Some(open) = &self.open
            && let Some(now) = self.places().into_iter().find(|place| place.id == open.id)
        {
            self.open = Some(now);
        }
        back && self.open.is_some()
    }

    pub fn server(&self, guild: &str) -> Option<&MarkedServer> {
        self.snapshot
            .servers
            .iter()
            .find(|server| server.id == guild)
    }

    /// The DM whose call rings this account.
    pub fn ringing(&self) -> Option<Place> {
        let me = self.snapshot.user_id.as_ref()?;
        let mut dms = self.snapshot.conversations.iter();
        let dm = dms.find(|dm| dm.ringing.iter().any(|person| person.user_id == *me))?;
        self.direct().find(|place| place.id == dm.id)
    }

    /// The DM whose call F5 joins: one ringing, else one going on that this
    /// account isn't in, as after declining it or from before Accord opened.
    pub fn joinable(&self) -> Option<Place> {
        self.ringing().or_else(|| {
            let dms = self.snapshot.conversations.iter();
            let on = dms.filter(|dm| dm.call && !dm.request);
            let shown = on.filter(|dm| !dm.muted || self.is_open(&dm.id));
            let dm = shown.min_by_key(|dm| !self.is_open(&dm.id))?;
            self.direct_with(&dm.id).filter(|_| !self.call.active())
        })
    }

    /// The open DM, for F5 to start a call in.
    pub fn callable(&self) -> Option<Place> {
        let open = self.open.as_ref()?;
        let can = open.guild == PRIVATE && !open.request && !self.in_call(open);
        can.then(|| open.clone())
    }

    /// Whom the call this account is in rings.
    pub fn calling(&self) -> String {
        let me = self.snapshot.user_id.as_ref();
        let room = |id: &str| yapfast_core::discord::room_id(PRIVATE, id);
        let mut dms = self.snapshot.conversations.iter();
        let dm = dms.find(|dm| self.call.room.as_deref() == Some(&*room(&dm.id)));
        let rung = dm.into_iter().flat_map(|dm| &dm.ringing);
        let others = rung.filter(|person| Some(&person.user_id) != me);
        let names: Vec<_> = others.map(|person| clean(&person.name)).collect();
        names.join(", ")
    }

    /// Whether a DM has a call going on.
    pub fn has_call(&self, channel: &str) -> bool {
        let mut dms = self.snapshot.conversations.iter();
        dms.any(|dm| dm.id == channel && dm.call)
    }

    /// Who is in a voice channel or a DM's call.
    fn people_in(&self, channel: &str) -> impl Iterator<Item = &VoiceMember> {
        self.snapshot.voice.get(channel).into_iter().flatten()
    }

    pub fn names_in(&self, channel: &str) -> String {
        let names: Vec<_> = self
            .people_in(channel)
            .map(|one| clean(&one.name))
            .collect();
        names.join(", ")
    }

    pub fn direct_with(&self, channel: &str) -> Option<Place> {
        self.direct().find(|place| place.id == channel)
    }

    pub fn in_call(&self, place: &Place) -> bool {
        let room = yapfast_core::discord::room_id(&place.guild, &place.id);
        self.call.active() && self.call.room == Some(room)
    }

    fn direct(&self) -> impl Iterator<Item = Place> + '_ {
        let conversations = self.snapshot.conversations.iter();
        // Message requests stay out: opening one here would mark it read
        // without offering to accept or ignore it.
        conversations.filter(|dm| !dm.request).map(|dm| Place {
            guild: PRIVATE.into(),
            id: dm.id.clone(),
            name: clean(&dm.name),
            unread: dm.unread && !dm.muted,
            mentions: dm.mentions,
            ..Place::default()
        })
    }

    /// A server's channels as Discord orders them: those in no category,
    /// then each category's under its name, the voice channels last in each.
    pub fn sections(&self, server: &MarkedServer) -> Vec<(Option<String>, Vec<Place>)> {
        let adult = self
            .snapshot
            .account
            .as_ref()
            .is_some_and(|account| account.nsfw_allowed);
        let mut categories: Vec<_> = server.categories.iter().collect();
        categories.sort_by_key(|(id, category)| (category.position, id.parse().unwrap_or(0_u64)));
        let mut sections = vec![(None, None)];
        sections.extend(
            categories
                .into_iter()
                .map(|(id, category)| (Some(id), Some(clean(&category.name)))),
        );
        let sections = sections.into_iter().map(|(id, name)| {
            let mut places = Vec::new();
            let shown = |channel: &MarkedChannel<'_>| {
                channel
                    .parent
                    .as_ref()
                    .filter(|id| server.categories.contains_key(*id))
                    == id
                    && channel.marks.access != Access::Hidden
                    && (adult || !channel.nsfw)
            };
            for channel in server.text_channels().filter(shown) {
                let id = &channel.id;
                let kind = match channel.forum {
                    Some(_) => Kind::Forum,
                    None => Kind::Text,
                };
                let mark = if kind == Kind::Forum { "≡ " } else { "#" };
                places.push(place(server, &channel, mark, kind));
                for thread in server.threads() {
                    let joined = thread.thread.as_ref().is_some_and(|thread| thread.joined);
                    if joined && thread.parent.as_ref() == Some(id) && !thread.marks.quiet {
                        places.push(place(server, &thread, "↳ ", Kind::Text));
                    }
                }
            }
            let voice = server.voice_channels().filter(shown);
            places.extend(voice.map(|channel| place(server, &channel, "♪ ", Kind::Voice)));
            (name, places)
        });
        sections.filter(|(_, places)| !places.is_empty()).collect()
    }

    fn channels(&self, server: &MarkedServer) -> impl Iterator<Item = Place> {
        self.sections(server)
            .into_iter()
            .flat_map(|(_, places)| places)
    }

    fn places(&self) -> Vec<Place> {
        let servers = self.snapshot.servers.iter();
        self.direct()
            .chain(servers.flat_map(|server| self.channels(server)))
            .collect()
    }

    /// The switcher's places: those whose name has what was typed in it, in
    /// order, the unread first.
    pub fn found(&self) -> Vec<Place> {
        let wanted = self.switcher.text.to_lowercase();
        let mut found = self.places();
        found.retain(|place| {
            let name = format!("{} {}", place.server, place.name).to_lowercase();
            wanted.split_whitespace().all(|word| name.contains(word))
        });
        found.sort_by_key(|place| (place.mentions == 0, !place.unread));
        found
    }

    fn lay_rows(&mut self) {
        // The row acted on stays the same as others come and go around it.
        let at = self.rows.get(self.row).and_then(row_id).map(str::to_owned);
        let requests = self.snapshot.friend_requests.iter();
        let waiting = requests.filter(|request| request.incoming && !request.spam);
        let mut rows = vec![Row::Friends(waiting.count() + self.waiting_requests())];
        rows.push(Row::Heading("DIRECT MESSAGES".into()));
        for place in self.direct() {
            let people: Vec<_> = self.people_in(&place.id).map(person_row).collect();
            rows.push(Row::Place(place));
            rows.extend(people);
        }
        rows.push(Row::Heading("SERVERS".into()));
        // A folder's servers sit together, so its row comes before the first.
        let mut last = None;
        for server in &self.snapshot.servers {
            let mut folders = self.snapshot.folders.iter();
            let folder = folders.find(|folder| folder.servers.contains(&server.id));
            if let Some(folder) = folder
                && last != Some(&folder.id)
            {
                rows.push(self.folder_row(folder));
            }
            last = folder.map(|folder| &folder.id);
            if folder.is_some_and(|folder| !self.expanded.contains(&folder_key(&folder.id))) {
                continue;
            }
            let sections = self.sections(server);
            let places = || sections.iter().flat_map(|(_, places)| places);
            let open = self.expanded.contains(&server.id);
            rows.push(Row::Server {
                id: server.id.clone(),
                name: clean(&server.name),
                foldered: folder.is_some(),
                open,
                unread: !server.marks.muted && places().any(|place| place.unread),
                mentions: places().map(|place| place.mentions).sum(),
            });
            if !open {
                continue;
            }
            for (name, places) in sections {
                rows.extend(name.map(Row::Heading));
                for place in places {
                    let people: Vec<_> = match place.kind {
                        Kind::Voice => self.people_in(&place.id).map(person_row).collect(),
                        _ => Vec::new(),
                    };
                    rows.push(Row::Place(place));
                    rows.extend(people);
                }
            }
        }
        self.rows = rows;
        if let Some(at) = at
            && let Some(row) = self.rows.iter().position(|row| row_id(row) == Some(&at))
        {
            self.row = row;
        }
        self.row = self.row.min(self.rows.len() - 1);
    }

    fn folder_row(&self, folder: &yapfast_discord::settings::Folder) -> Row {
        let servers = || folder.servers.iter().filter_map(|id| self.server(id));
        let name = match &folder.name {
            Some(name) if !name.is_empty() => clean(name),
            _ => servers()
                .map(|server| clean(&server.name))
                .collect::<Vec<_>>()
                .join(", "),
        };
        Row::Folder {
            id: folder_key(&folder.id),
            name,
            color: folder.color,
            open: self.expanded.contains(&folder_key(&folder.id)),
            unread: servers().any(|server| {
                !server.marks.muted && self.channels(server).any(|place| place.unread)
            }),
            mentions: servers()
                .flat_map(|server| self.channels(server))
                .map(|place| place.mentions)
                .sum(),
        }
    }

    /// Shows `place`, its messages still to come.
    pub fn show(&mut self, place: Place) {
        if let Some(left) = &self.open {
            let id = left.id.clone();
            let mut draft = self.input.take();
            let files = std::mem::take(&mut self.files);
            // An edit isn't a message to send later.
            if matches!(self.mode, Mode::Edit(_)) {
                draft.clear();
            }
            if !draft.trim().is_empty() || !files.is_empty() {
                self.drafts.insert(id, (draft, files));
            }
        }
        self.mode = Mode::New;
        let (draft, files) = self.drafts.remove(&place.id).unwrap_or_default();
        self.input.set(draft);
        self.files = files;
        if place.guild != PRIVATE {
            self.expanded.insert(place.guild.clone());
            let mut folders = self.snapshot.folders.iter();
            if let Some(folder) = folders.find(|folder| folder.servers.contains(&place.guild)) {
                self.expanded.insert(folder_key(&folder.id));
            }
        }
        let id = place.id.clone();
        self.read_to = self.unread_after(&place);
        self.wheeled = false;
        self.open = Some(place);
        self.lay_rows();
        if let Some(row) = self.rows.iter().position(|row| row_id(row) == Some(&id)) {
            self.row = row;
        }
        self.messages.clear();
        self.noted.clear();
        self.members.clear();
        self.awaited = None;
        self.typing.clear();
        self.loading = true;
        self.older = None;
        self.scroll = 0;
        self.selected = None;
        self.deleting = None;
        self.focus = Focus::Composer;
    }

    /// The last message read in `place`, if there are newer ones.
    fn unread_after(&self, place: &Place) -> Option<u64> {
        let mut dms = self.snapshot.conversations.iter();
        let (unread, last) = match dms.find(|dm| dm.id == place.id) {
            Some(dm) => (dm.unread, dm.last_read),
            None => {
                let mut channels = self.server(&place.guild)?.channels();
                let channel = channels.find(|channel| channel.id == place.id)?;
                (channel.marks.unread, channel.marks.last_read)
            }
        };
        (unread && last > 0).then_some(last)
    }

    /// Whether the message at `at` is the first that was new here.
    pub fn first_new(&self, at: usize) -> bool {
        let Some((read, before)) = self.read_to.zip(at.checked_sub(1)) else {
            return false;
        };
        self.messages[before].order() <= read && self.messages[at].order() > read
    }

    /// Opens the first channel with something new, those that mention this
    /// account before the others.
    pub fn next_unread(&mut self) -> Option<Action> {
        let muted = |place: &Place| {
            let server = self.server(&place.guild);
            server.is_some_and(|server| server.marks.muted)
        };
        let new = |place: &Place| place.mentions > 0 || (place.unread && !muted(place));
        let places = self.places().into_iter();
        let next = places
            .filter(|place| place.kind == Kind::Text && !self.is_open(&place.id) && new(place))
            .min_by_key(|place| place.mentions == 0);
        let Some(next) = next else {
            self.notice = Some("You're all caught up.".into());
            return None;
        };
        self.go(next)
    }

    /// Unread mentions and DMs, everywhere.
    pub fn waiting_count(&self) -> u64 {
        let rows = self.rows.iter().map(|row| match row {
            Row::Place(place) if place.guild == PRIVATE => place.mentions,
            Row::Folder { mentions, .. } => *mentions,
            Row::Server {
                mentions,
                foldered: false,
                ..
            } => *mentions,
            _ => 0,
        });
        rows.sum()
    }

    pub fn is_open(&self, channel: &str) -> bool {
        self.open.as_ref().is_some_and(|open| open.id == channel)
    }

    /// The newest page. What's older than it goes, since there may be more
    /// between the two than either has; what came live meanwhile stays.
    pub fn newest_page(&mut self, page: Page) {
        self.loading = false;
        self.older = page.oldest.filter(|_| page.full);
        let last = page.messages.last().map_or(0, Message::order);
        let mut messages = page.messages;
        messages.extend(
            self.messages
                .drain(..)
                .filter(|message| message.order() > last),
        );
        self.messages = messages;
        self.scroll = 0;
        self.forget_missing_selection();
    }

    pub fn older_page(&mut self, page: Page) {
        self.loading = false;
        self.older = page.oldest.filter(|_| page.full);
        let first = self.messages.first().map_or(u64::MAX, Message::order);
        let older = page
            .messages
            .into_iter()
            .filter(|message| message.order() < first);
        self.messages.splice(0..0, older);
    }

    /// Puts a new message in its place, once, however often it's told of.
    pub fn add(&mut self, message: Message) {
        let at = self
            .messages
            .partition_point(|known| known.order() < message.order());
        if self
            .messages
            .get(at)
            .is_some_and(|known| known.id == message.id)
        {
            return;
        }
        self.typing.retain(|(name, _)| *name != message.author);
        let newest = at == self.messages.len();
        self.messages.insert(at, message);
        if self.scroll > 0 && newest {
            // What's being read stays where it is.
            self.scroll += self.message_lines(at, self.view.0).len();
            self.below += 1;
        } else if self.messages.len() > KEPT && self.selected.is_none() {
            self.messages.drain(..self.messages.len() - KEPT);
            self.older = self.messages.first().map(Message::order);
        }
    }

    /// Whether `live` changed anything on screen.
    pub fn live(&mut self, live: Live) -> bool {
        let changed = self.take_live(live);
        if changed {
            self.refresh_menu();
        }
        changed
    }

    fn take_live(&mut self, live: Live) -> bool {
        match live {
            Live::Created(message) if self.is_open(&message.channel_id) => self.add(message),
            Live::Updated(mut message) if self.is_open(&message.channel_id) => {
                let Some(known) = self.message_mut(&message.id) else {
                    return false;
                };
                // Updates don't carry these when they didn't change.
                message.reactions = std::mem::take(&mut known.reactions);
                if matches!(message.reply, Some(Reply::Unknown { .. })) {
                    message.reply = known.reply.take();
                }
                if message.poll.as_ref().is_some_and(|poll| !poll.counted) {
                    message.poll = known.poll.take();
                }
                *known = message;
            }
            Live::Deleted { channel, id } if self.is_open(&channel) => {
                self.messages.retain(|message| message.id != id);
                self.forget_missing_selection();
            }
            Live::Reaction {
                channel,
                message,
                key,
                emoji,
                animated,
                me,
                added,
                ..
            } if self.is_open(&channel) => {
                let Some(known) = self.message_mut(&message) else {
                    return false;
                };
                known.react(&key, &emoji, animated, me, added);
            }
            Live::ReactionsCleared {
                channel,
                message,
                key,
            } if self.is_open(&channel) => {
                let Some(known) = self.message_mut(&message) else {
                    return false;
                };
                known
                    .reactions
                    .retain(|reaction| key.as_ref().is_some_and(|key| *key != reaction.key));
            }
            Live::Typing { channel, name, .. } if self.is_open(&channel) => {
                self.typing.retain(|(known, _)| *known != name);
                self.typing.push((name, Instant::now() + TYPING));
            }
            Live::Vote {
                channel,
                message,
                answer,
                me,
                added,
            } if self.is_open(&channel) => {
                let Some(known) = self.message_mut(&message) else {
                    return false;
                };
                known.vote(answer, me, added);
            }
            Live::Members {
                channel, members, ..
            } if self.is_open(&channel) => {
                self.members = members;
                return self.focus == Focus::Menu;
            }
            Live::Notify { guild, message } if !self.is_open(&message.channel_id) => {
                let names = self.snapshot.names.read();
                let server = guild.as_deref().and_then(|guild| self.server(guild));
                let text = names.render(server.map(|server| &**server), &message.content);
                let name = names.name(guild.as_deref().unwrap_or(PRIVATE), &message.author_id);
                let name = name.unwrap_or(&message.author);
                let notice = match text.is_empty() {
                    true => format!("{name} sent something"),
                    false => format!("{name}: {text}"),
                };
                let notice = clean(&notice);
                drop(names);
                self.notice = Some(notice);
                self.den.say("psst! look!");
                self.bell |= self.snapshot.presence != "dnd";
            }
            Live::InteractionFailure { reason, .. } => {
                let reason = yapfast_discord::interactions::failure_reason(reason);
                self.notice = Some(reason.into());
            }
            Live::InteractionModal(form) => self.open_form(form),
            Live::InteractionPage(_) => {
                self.notice = Some("This opens an app's page, which a terminal can't show.".into());
            }
            Live::Captcha(page) => self.captcha = page,
            Live::Names => return !self.messages.is_empty(),
            _ => return false,
        }
        true
    }

    /// Lets go of those who stopped typing.
    pub fn expire_typing(&mut self) {
        let now = Instant::now();
        self.typing.retain(|(_, until)| *until > now);
    }

    fn message_mut(&mut self, id: &str) -> Option<&mut Message> {
        self.messages.iter_mut().find(|message| message.id == id)
    }

    fn selected_at(&self) -> Option<usize> {
        let id = self.selected.as_ref()?;
        self.messages.iter().position(|message| message.id == *id)
    }

    fn forget_missing_selection(&mut self) {
        if self.selected.is_some() && self.selected_at().is_none() {
            self.leave_messages();
        }
    }

    pub fn leave_messages(&mut self) {
        self.selected = None;
        self.deleting = None;
        if self.focus == Focus::Messages {
            self.focus = Focus::Composer;
        }
    }

    /// Gives back a text that `channel` didn't take, before whatever was typed
    /// since; one meant to `edit` a message goes on doing so where it can.
    pub fn give_back(
        &mut self,
        channel: &str,
        text: String,
        mut files: Vec<Attached>,
        edit: Option<String>,
        reason: String,
    ) {
        self.notice = Some(reason);
        if let Some(id) = edit
            && self.is_open(channel)
            && self.input.text.is_empty()
            && self.mode == Mode::New
        {
            self.mode = Mode::Edit(id);
            self.input.set(text);
            return;
        }
        let join = |kept: &str| match (&*text, kept) {
            ("", kept) => kept.to_owned(),
            (text, "") => text.to_owned(),
            (text, kept) => format!("{text}\n{kept}"),
        };
        if self.is_open(channel) && !matches!(self.mode, Mode::Edit(_)) {
            let joined = join(&self.input.text);
            self.input.set(joined);
            files.append(&mut self.files);
            self.files = files;
        } else {
            let kept = self.drafts.entry(channel.to_owned()).or_default();
            kept.0 = join(&kept.0);
            files.append(&mut kept.1);
            kept.1 = files;
        }
    }

    /// Adds files to the message being written, as far as Discord takes them.
    pub fn attach(&mut self, files: Vec<Attached>) {
        let Some(open) = &self.open else {
            return;
        };
        let account = self.snapshot.account.as_ref();
        let boosts = self.server(&open.guild).map(|server| server.premium_tier);
        let limit = upload_limit(account.map_or(0, |account| account.premium_type), boosts);
        for file in files {
            if file.size > limit {
                let most = limit / (1024 * 1024);
                self.notice = Some(format!(
                    "{} is over the {most} MB you can send here.",
                    clean(&file.name)
                ));
            } else if self.files.len() == MOST {
                self.notice = Some(format!("A message takes {MOST} files at most."));
            } else {
                self.files.push(file);
            }
        }
        self.leave_messages();
        self.focus = Focus::Composer;
    }

    pub fn paste(&mut self, text: &str) {
        if self.linking.is_some() {
            return;
        }
        if matches!(
            self.focus,
            Focus::Composer | Focus::Messages | Focus::Sidebar
        ) && self.open.is_some()
            && let Some(files) = files::dropped(text)
        {
            self.attach(files);
            return;
        }
        let text = clean(&text.replace("\r\n", "\n").replace('\r', "\n"));
        match self.focus {
            Focus::Switcher => self.switcher.insert(&text.replace('\n', " ")),
            Focus::Composer => self.input.insert(&text),
            Focus::Menu => {
                if let Some(menu) = self.menus.last_mut() {
                    menu.filter.insert(&text.replace('\n', " "));
                    menu.narrowed();
                }
            }
            Focus::Sidebar | Focus::Messages | Focus::Viewer | Focus::Stage => {}
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Option<Action> {
        let control = key.modifiers == KeyModifiers::CONTROL;
        if self.linking.is_some() {
            return match key.code {
                KeyCode::Char('q') if control => Some(Action::Quit),
                KeyCode::Esc => Some(Action::StopLinking),
                _ => None,
            };
        }
        self.notice = self.den.key();
        self.waiting = false;
        self.wheeled = false;
        let deleting = self.deleting.take();
        match key.code {
            KeyCode::Char('q') if control => return Some(Action::Quit),
            // Copies, and never quits: that's what it does everywhere else.
            KeyCode::Char('c') if control => {
                let copied = self.copied();
                if copied.is_none() {
                    let help = "Nothing to copy: pick a message with ↑ first. Ctrl+Q quits.";
                    self.notice = Some(help.into());
                }
                return copied.map(Action::Copy);
            }
            KeyCode::Char('p') if control => {
                self.show_commands();
                return None;
            }
            KeyCode::F(1) => {
                self.show_commands();
                return None;
            }
            KeyCode::F(2) => return Some(Action::Mute),
            KeyCode::F(3) => return Some(Action::Deafen),
            KeyCode::F(4) => return Some(Action::Leave),
            KeyCode::F(5) => {
                if let Some(place) = self.joinable() {
                    return Some(Action::Join(place));
                }
                if let Some(place) = self.callable() {
                    // It rings someone, which a key pressed by mistake mustn't.
                    let what = format!("Call {}", place.name);
                    let call = Box::new(Action::Join(place));
                    self.show_menu(menu::Page::Sure(what, call));
                }
                return None;
            }
            KeyCode::F(6) => return self.ringing().map(|place| Action::Decline(place.id)),
            KeyCode::F(7) => return self.watch(),
            KeyCode::F(8) if self.call.sharing.is_some() => return Some(Action::StopShare),
            KeyCode::F(8) => return Some(Action::Share),
            KeyCode::F(9) => return Some(Action::Camera),
            KeyCode::Char('k') if control && self.stage.is_none() => {
                self.menus.clear();
                self.leave_messages();
                self.switcher.take();
                self.switcher_row = 0;
                self.focus = Focus::Switcher;
                return None;
            }
            KeyCode::Char('n') if control && self.stage.is_none() => {
                self.menus.clear();
                self.leave_messages();
                self.focus = self.resting();
                return Some(Action::NextUnread);
            }
            KeyCode::PageUp => return self.scroll_up(self.view.1.saturating_sub(2).max(1)),
            KeyCode::PageDown => {
                self.scroll = self
                    .scroll
                    .saturating_sub(self.view.1.saturating_sub(2).max(1));
                return None;
            }
            _ => {}
        }
        match self.focus {
            Focus::Sidebar => self.sidebar_key(key),
            Focus::Composer => self.composer_key(key),
            Focus::Messages => self.message_key(key, deleting),
            Focus::Switcher => self.switcher_key(key),
            Focus::Menu => self.menu_key(key),
            Focus::Viewer => self.viewer_key(key),
            Focus::Stage => self.stage_key(key),
        }
    }

    /// What Ctrl+C copies: the picked message or menu row, or what's typed.
    fn copied(&self) -> Option<String> {
        let text = match self.focus {
            Focus::Messages => self.message_text(&self.messages[self.selected_at()?]),
            Focus::Menu => {
                let menu = self.menus.last()?;
                menu.shown().nth(menu.row)?.label.clone()
            }
            Focus::Composer => self.input.text.clone(),
            Focus::Viewer => self.viewer.0.get(self.viewer.1)?.0.clone(),
            Focus::Sidebar | Focus::Switcher | Focus::Stage => return None,
        };
        (!text.is_empty()).then_some(text)
    }

    /// A message as text, with names for its mentions; its files' addresses
    /// if it has no words.
    fn message_text(&self, message: &Message) -> String {
        let content = message.left_out.as_ref().unwrap_or(&message.content);
        if content.is_empty() {
            let files = message.attachments.iter().map(|file| &*file.url);
            return files.collect::<Vec<_>>().join("\n");
        }
        let server = self.open.as_ref().and_then(|open| self.server(&open.guild));
        let names = self.snapshot.names.read();
        clean(&names.render(server.map(|server| &**server), content))
    }

    fn show_commands(&mut self) {
        self.menus.clear();
        self.show_menu(menu::Page::Commands);
    }

    fn viewer_key(&mut self, key: KeyEvent) -> Option<Action> {
        let (pictures, at) = &mut self.viewer;
        match key.code {
            KeyCode::Right | KeyCode::Down => *at = (*at + 1).min(pictures.len().max(1) - 1),
            KeyCode::Left | KeyCode::Up => *at = at.saturating_sub(1),
            KeyCode::Char('o') => return Some(Action::Browse(pictures.get(*at)?.0.clone())),
            KeyCode::Char('s') => {
                let (address, name) = pictures.get(*at)?.clone();
                return Some(Action::Save(vec![(name, address)]));
            }
            _ => {
                self.focus = match self.selected {
                    Some(_) => Focus::Messages,
                    None => self.resting(),
                };
            }
        }
        None
    }

    fn sidebar_key(&mut self, key: KeyEvent) -> Option<Action> {
        match key.code {
            KeyCode::Up => self.step_row(false),
            KeyCode::Down => self.step_row(true),
            KeyCode::Tab | KeyCode::Esc if self.open.is_some() => self.focus = Focus::Composer,
            // With nothing open there's nowhere to type one.
            KeyCode::Char('/') if self.open.is_none() => self.show_menu(menu::Page::Slash),
            KeyCode::Char('/') => {
                self.focus = Focus::Composer;
                return self.composer_key(key);
            }
            KeyCode::Enter | KeyCode::Right | KeyCode::Left => match self.rows.get(self.row)? {
                Row::Place(place) if key.code != KeyCode::Left => {
                    let place = place.clone();
                    return self.go(place);
                }
                Row::Place(place) => {
                    let guild = place.guild.clone();
                    self.fold(&guild, false);
                }
                Row::Friends(_) => self.show_menu(menu::Page::Friends),
                Row::Server { id, open, .. } | Row::Folder { id, open, .. } => {
                    let open = match key.code {
                        KeyCode::Right => true,
                        KeyCode::Left => false,
                        _ => !open,
                    };
                    let id = id.clone();
                    self.fold(&id, open);
                }
                Row::Heading(_) | Row::Person(_) => {}
            },
            _ => {}
        }
        None
    }

    fn fold(&mut self, guild: &str, open: bool) {
        if open {
            self.expanded.insert(guild.to_owned());
        } else {
            self.expanded.remove(guild);
        }
        self.lay_rows();
        // Folded from one of its channels, whose row is gone.
        if let Some(row) = self.rows.iter().position(|row| row_id(row) == Some(guild)) {
            self.row = row;
        }
    }

    fn step_row(&mut self, down: bool) {
        let mut row = self.row;
        loop {
            row = match down {
                true if row + 1 < self.rows.len() => row + 1,
                false if row > 0 => row - 1,
                _ => return,
            };
            if !matches!(self.rows[row], Row::Heading(_) | Row::Person(_)) {
                self.row = row;
                return;
            }
        }
    }

    /// Opens `place`, or goes back to it if it's open.
    pub fn go(&mut self, place: Place) -> Option<Action> {
        match place.kind {
            Kind::Forum => return Some(Action::Threads(place)),
            Kind::Voice if !self.in_call(&place) => return Some(Action::Join(place)),
            _ => {}
        }
        if self.is_open(&place.id) {
            self.focus = Focus::Composer;
            return None;
        }
        self.show(place);
        Some(Action::Open)
    }

    fn switcher_key(&mut self, key: KeyEvent) -> Option<Action> {
        match key.code {
            KeyCode::Esc => {
                self.focus = match self.open {
                    Some(_) => Focus::Composer,
                    None => Focus::Sidebar,
                };
            }
            KeyCode::Up => self.switcher_row = self.switcher_row.saturating_sub(1),
            KeyCode::Down => {
                self.switcher_row = (self.switcher_row + 1).min(self.found().len().max(1) - 1);
            }
            KeyCode::Enter => {
                let row = self.switcher_row;
                let place = self.found().into_iter().nth(row)?;
                // Joining a call opens nothing that would take its place.
                self.focus = self.resting();
                return self.go(place);
            }
            _ => {
                if self.switcher.key(key) {
                    self.switcher_row = 0;
                }
            }
        }
        None
    }

    fn composer_key(&mut self, key: KeyEvent) -> Option<Action> {
        let newline = KeyModifiers::ALT | KeyModifiers::SHIFT;
        match key.code {
            KeyCode::Enter if key.modifiers.intersects(newline) => self.input.insert("\n"),
            KeyCode::Enter => return self.submit(),
            KeyCode::Tab if self.input.text.starts_with('/') => {
                return Some(Action::Commands(self.input.text.replacen("//", "/", 1)));
            }
            KeyCode::Tab => self.offer(),
            // Terminals keep Ctrl+V for text.
            KeyCode::Char('v') if key.modifiers == KeyModifiers::ALT => return Some(Action::Paste),
            KeyCode::Char('v') if key.modifiers == KeyModifiers::CONTROL => {
                return Some(Action::Paste);
            }
            KeyCode::Backspace if self.input.text.is_empty() => {
                self.files.pop();
            }
            KeyCode::Esc if matches!(self.mode, Mode::Edit(_)) => {
                self.mode = Mode::New;
                self.input.take();
            }
            KeyCode::Esc if self.mode != Mode::New => self.mode = Mode::New,
            KeyCode::Esc => self.scroll = 0,
            KeyCode::Up if self.input.text.is_empty() && !self.messages.is_empty() => {
                self.mode = Mode::New;
                self.focus = Focus::Messages;
                self.select(self.messages.len() - 1);
            }
            _ => {
                self.input.key(key);
            }
        }
        None
    }

    fn submit(&mut self) -> Option<Action> {
        let open = self.open.as_ref()?;
        let editing = matches!(self.mode, Mode::Edit(_));
        if self.input.text.trim().is_empty() && (self.files.is_empty() || editing) {
            return None;
        }
        if !editing && let Some((name, given)) = commands::own(&self.input.text) {
            if let Some(takes) = commands::needed(name).filter(|_| given.is_empty()) {
                self.notice = Some(format!("Type more: /{name} {takes}"));
                return None;
            }
            match commands::said(name, given) {
                Some(said) => self.input.set(said),
                None => {
                    let given = given.to_owned();
                    self.input.take();
                    return self.run(name, &given);
                }
            }
        }
        if open.read_only && self.mode == Mode::New {
            self.notice = Some("You can't send messages in this channel.".into());
            return None;
        }
        let typed = self.input.take();
        self.scroll = 0;
        if self.mode == Mode::New && typed.starts_with('/') {
            // Two are for an app's command that's called as one of Accord's.
            return Some(Action::Command(typed.replacen("//", "/", 1)));
        }
        let tagged = self.outgoing(typed);
        if let Some(name) = tagged.shared.first() {
            self.notice = Some(format!(
                "Several people are called {name}, so none was tagged. Tab after @{name} picks one."
            ));
        }
        let text = tagged.text;
        Some(match std::mem::take(&mut self.mode) {
            Mode::New => Action::Send { text, reply: None },
            Mode::Reply { id, .. } => Action::Send {
                text,
                reply: Some(id),
            },
            Mode::Edit(id) => Action::Edit { id, text },
        })
    }

    /// Completes the word before the cursor: `@` someone, `#` a channel or
    /// `:` an emoji. Without one, Tab goes to the sidebar.
    fn offer(&mut self) {
        let word = self.word().to_owned();
        let found = self.completions(&word);
        match found.as_slice() {
            [] => self.focus = Focus::Sidebar,
            [(shown, sent)] => self.complete(&shown.clone(), &sent.clone()),
            many => {
                let items = many.iter().map(|(shown, sent)| {
                    Item::new(shown, "", Pick::Complete(shown.clone(), sent.clone()))
                });
                let items = items.collect();
                self.push_menu(Menu::new(menu::Page::Answer("Which one?".into()), items));
            }
        }
    }

    fn word(&self) -> &str {
        let before = &self.input.text[..self.input.cursor];
        let start = before.rfind(char::is_whitespace);
        start.map_or(before, |at| before[at..].trim_start())
    }

    fn completions(&self, word: &str) -> Vec<(String, String)> {
        const MOST: usize = 50;
        let mut chars = word.chars();
        let mark = chars.next();
        let wanted = chars.as_str().to_lowercase();
        let starts = |name: &str| name.to_lowercase().starts_with(&wanted);
        let open = self.open.as_ref();
        let mut found: Vec<(String, String)> = match mark {
            Some('@') => {
                let people = self.people();
                let people = people.filter(|(_, name, username)| starts(name) || starts(username));
                people
                    .map(|(id, name, _)| (format!("@{}", clean(&name)), format!("<@{id}>")))
                    .collect()
            }
            Some('#') => {
                let server = open.and_then(|open| self.server(&open.guild));
                let channels = server.into_iter().flat_map(|server| self.channels(server));
                let channels = channels.filter(|place| place.name.starts_with('#'));
                channels
                    .filter(|place| starts(&place.name[1..]))
                    .map(|place| (place.name, format!("<#{}>", place.id)))
                    .collect()
            }
            Some(':') if wanted.len() > 1 => emojis::iter()
                .filter(|emoji| emoji.shortcodes().any(|name| name.starts_with(&*wanted)))
                .map(|emoji| (emoji.as_str().to_owned(), emoji.as_str().to_owned()))
                .collect(),
            _ => Vec::new(),
        };
        found.truncate(MOST);
        found
    }

    /// Everyone who may be mentioned here: id, name and username, once each.
    pub fn people(&self) -> impl Iterator<Item = Person> {
        let mut known = HashSet::new();
        let mut people = Vec::new();
        // A DM lists no members, and they may not have written yet.
        let open = self.open.as_ref();
        let mut dms = self.snapshot.conversations.iter();
        if let Some(dm) = dms.find(|dm| open.is_some_and(|open| open.id == dm.id)) {
            let names = self.snapshot.names.read();
            for id in dm.person.iter().chain(&dm.members) {
                if known.insert(id.clone()) {
                    let username = names.username(id).unwrap_or_default().to_owned();
                    let name = names.name(PRIVATE, id).unwrap_or(&username).to_owned();
                    people.push((id.clone(), name, username));
                }
            }
        }
        for member in &self.members {
            if known.insert(member.user_id.clone()) {
                let username = member.username.clone().unwrap_or_default();
                people.push((member.user_id.clone(), member.name.clone(), username));
            }
        }
        for message in self.messages.iter().rev() {
            if message.webhook.is_none() && known.insert(message.author_id.clone()) {
                let name = self.author(message);
                people.push((message.author_id.clone(), name, message.author.clone()));
            }
        }
        people.into_iter()
    }

    /// Puts `shown` in place of the word before the cursor.
    pub fn complete(&mut self, shown: &str, sent: &str) {
        let start = self.input.cursor - self.word().len();
        self.input.text.drain(start..self.input.cursor);
        self.input.cursor = start;
        self.input.insert(shown);
        self.input.insert(" ");
        let pair = (shown.to_owned(), sent.to_owned());
        if shown != sent {
            self.completed.retain(|(known, _)| *known != pair.0);
            self.completed.push(pair);
            // `@Ann Lee` before `@Ann`.
            self.completed
                .sort_by_key(|(shown, _)| std::cmp::Reverse(shown.len()));
        }
    }

    /// What's typed as Discord takes it: names as mentions, those completed
    /// and those typed out after an `@`.
    pub fn outgoing(&self, mut text: String) -> Tagged {
        for (shown, sent) in &self.completed {
            text = text.replace(shown, sent);
        }
        if !text.contains('@') {
            return Tagged {
                text,
                ..Tagged::default()
            };
        }
        tag(&text, &self.people().collect::<Vec<_>>())
    }

    /// The id of who or what `name` is, for a command's option.
    pub fn named(&self, kind: u8, name: &str) -> Option<String> {
        use yapfast_discord::commands::option;
        let completed = self.completed.iter().find(|(shown, _)| shown == name);
        let name = completed.map_or(name, |(_, sent)| sent);
        let id = name.trim_matches(|c| "<@#&!>".contains(c));
        if id.len() > 14 && id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Some(id.to_owned());
        }
        let bare = name.trim_start_matches(['@', '#']);
        let server = self.open.as_ref().and_then(|open| self.server(&open.guild));
        let same = |other: &str| other.eq_ignore_ascii_case(bare);
        let person = || {
            let mut people = self.people();
            let found = people.find(|(_, name, username)| same(name) || same(username));
            found.map(|(id, ..)| id)
        };
        let role = || {
            let mut roles = server?.role_names.iter();
            roles.find(|(_, name)| same(name)).map(|(id, _)| id.clone())
        };
        match kind {
            option::USER => person(),
            option::ROLE => role(),
            option::MENTIONABLE => person().or_else(role),
            option::CHANNEL => server?
                .channels()
                .find(|channel| same(&channel.name))
                .map(|channel| channel.id.clone()),
            _ => None,
        }
    }

    /// Someone's roles in the open server, as far as Discord told them.
    pub fn held_roles(&self, user: &str) -> Vec<String> {
        let guild = self.open.as_ref().map_or("", |open| &open.guild);
        self.snapshot.names.read().roles(guild, user).to_vec()
    }

    pub fn own(&self, message: &Message) -> bool {
        self.snapshot.user_id.as_ref() == Some(&message.author_id)
    }

    pub fn message_key(&mut self, key: KeyEvent, deleting: Option<String>) -> Option<Action> {
        let at = self.selected_at()?;
        let message = &self.messages[at];
        let own = self.own(message);
        match key.code {
            KeyCode::Up if at > 0 => self.select(at - 1),
            KeyCode::Up => return self.load_older(),
            KeyCode::Down if at + 1 < self.messages.len() => self.select(at + 1),
            KeyCode::Down | KeyCode::Esc | KeyCode::Tab => {
                self.leave_messages();
                self.scroll = 0;
            }
            KeyCode::Enter => {
                let page = menu::Page::Message(message.id.clone());
                self.show_menu(page);
            }
            KeyCode::Char('c') => {
                let text = self.message_text(message);
                return Some(Action::Copy(text));
            }
            KeyCode::Char('a') => {
                let page = menu::Page::React(message.id.clone());
                self.show_menu(page);
            }
            KeyCode::Char('v') => {
                let pictures = pictures::viewable(message);
                if pictures.is_empty() {
                    self.notice = Some("No pictures here.".into());
                } else {
                    self.viewer = (pictures, 0);
                    self.focus = Focus::Viewer;
                }
            }
            KeyCode::Char('r') if message.system.is_none() => {
                self.mode = Mode::Reply {
                    id: message.id.clone(),
                    author: self.author(message),
                };
                self.leave_messages();
            }
            KeyCode::Char('e') if own && message.editable && !self.input.text.is_empty() => {
                self.notice = Some("Send or clear what you're writing first.".into());
            }
            KeyCode::Char('e') if own && message.editable => {
                self.mode = Mode::Edit(message.id.clone());
                let text = message
                    .left_out
                    .as_ref()
                    .unwrap_or(&message.content)
                    .clone();
                self.input.set(text);
                self.leave_messages();
            }
            KeyCode::Char('d') if own && !message.undeletable => {
                self.deleting = Some(message.id.clone());
                self.notice = Some("Delete this message for everyone? y to delete".into());
            }
            KeyCode::Char('y') if deleting.as_ref() == Some(&message.id) => {
                return deleting.map(Action::Delete);
            }
            KeyCode::Char('s') => {
                let files = saved(message);
                if files.is_empty() {
                    self.notice = Some("No files here.".into());
                } else {
                    return Some(Action::Save(files));
                }
            }
            KeyCode::Char('o') => {
                let link = message.attachments.iter().map(|file| &*file.url).next();
                let link = link.or_else(|| message.embeds.iter().find_map(|e| e.url.as_deref()));
                let link = link.or_else(|| crate::text::links(&message.content).next());
                match link.filter(|link| link.starts_with("https://")) {
                    Some(link) => return Some(Action::Browse(link.to_owned())),
                    None => self.notice = Some("Nothing to open here.".into()),
                }
            }
            _ => {}
        }
        None
    }

    pub fn select(&mut self, at: usize) {
        self.selected = Some(self.messages[at].id.clone());
        let (width, height) = self.view;
        let below: usize = (at + 1..self.messages.len())
            .map(|at| self.message_lines(at, width).len())
            .sum();
        let own = self.message_lines(at, width).len();
        // Its end shows, unless that would hide its start.
        if below + own > self.scroll + height {
            self.scroll = below + own - height;
        } else if below < self.scroll {
            self.scroll = below;
        }
    }

    pub fn scroll_up(&mut self, lines: usize) -> Option<Action> {
        let all: usize = (0..self.messages.len())
            .map(|at| self.message_lines(at, self.view.0).len())
            .sum();
        let top = all.saturating_sub(self.view.1);
        self.scroll = (self.scroll + lines).min(top);
        if self.scroll == top {
            return self.load_older();
        }
        None
    }

    fn load_older(&mut self) -> Option<Action> {
        if self.loading || self.older.is_none() {
            return None;
        }
        self.loading = true;
        Some(Action::Older)
    }

    /// The name `message`'s author goes by where it was sent.
    pub fn author(&self, message: &Message) -> String {
        let guild = self.open.as_ref().map_or(PRIVATE, |open| &open.guild);
        if message.webhook.is_some() {
            return clean(&message.author);
        }
        let names = self.snapshot.names.read();
        clean(
            names
                .name(guild, &message.author_id)
                .unwrap_or(&message.author),
        )
    }
}

/// A message's files to save, or its links' pictures if it has none.
fn saved(message: &Message) -> Vec<(String, String)> {
    let own = |own: bool| {
        let files = message.attachments.iter();
        let files = files.filter(move |file| file.from_embed != own);
        files.map(|file| (file.name.clone(), file.url.to_string()))
    };
    let files: Vec<_> = own(true).collect();
    match files.is_empty() {
        true => own(false).collect(),
        false => files,
    }
}

/// A folder's place among what's unfolded, apart from the servers' ids.
fn folder_key(id: &str) -> String {
    format!("folder {id}")
}

fn place(server: &MarkedServer, channel: &MarkedChannel<'_>, mark: &str, kind: Kind) -> Place {
    Place {
        guild: server.id.clone(),
        id: channel.id.clone(),
        name: format!("{mark}{}", clean(&channel.name)),
        server: clean(&server.name),
        unread: channel.marks.unread && !channel.marks.muted,
        mentions: channel.marks.mentions,
        read_only: channel.marks.access == Access::Locked,
        kind,
        request: false,
    }
}

fn person_row(member: &VoiceMember) -> Row {
    let state = match member {
        member if member.deafened => " (deafened)",
        member if member.muted => " (muted)",
        member if member.streaming => " (live)",
        _ => "",
    };
    Row::Person(format!("{}{state}", clean(&member.name)))
}

fn row_id(row: &Row) -> Option<&str> {
    match row {
        Row::Heading(_) | Row::Person(_) => None,
        Row::Friends(_) => Some("friends"),
        Row::Server { id, .. } | Row::Folder { id, .. } => Some(id),
        Row::Place(place) => Some(&place.id),
    }
}
