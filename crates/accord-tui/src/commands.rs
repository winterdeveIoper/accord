//! Accord's own commands, as typed: `/settings`, `/dm Bob`.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use yapfast_discord::ready::PRIVATE;

use crate::{
    app::{Action, App, Place},
    menu::{Ask, Item, Page, Pick},
    server::Change,
    settings::Set,
    text::tag,
};

/// Each by name, what it takes, in brackets if it may be left out, and what
/// it does.
const OWN: [(&str, &str, &str); 35] = [
    (
        "settings",
        "",
        "Pictures, colour, clock, volumes, noise, status",
    ),
    ("help", "", "All of these"),
    ("call", "[name]", "Call the open DM, or someone"),
    ("hangup", "", "Leave the call"),
    ("mute", "", "Turn your microphone on or off"),
    ("deafen", "", "Stop hearing the call, or hear it again"),
    ("share", "", "Share your screen, or stop"),
    ("camera", "", "Turn your camera on or off"),
    ("watch", "", "Watch a screen or camera"),
    ("dm", "name", "Open a DM"),
    ("go", "[name]", "Go to a channel or DM"),
    ("unread", "", "Go to the next channel with something new"),
    ("search", "[words]", "Search here"),
    ("gif", "[words]", "Find a GIF, or those trending"),
    ("sticker", "", "Send a sticker"),
    ("file", "[path]", "Add a file to your message"),
    ("pins", "", "Pinned messages"),
    ("threads", "", "This channel's threads"),
    ("members", "", "Who's here"),
    ("friends", "", "Your friends"),
    ("requests", "", "Message requests"),
    ("add", "[username]", "Add a friend"),
    ("joinserver", "[invite]", "Join a server"),
    ("server", "", "This server's settings"),
    ("nick", "[name]", "Your nickname in this server, - for none"),
    (
        "status",
        "[online, idle, dnd, invisible or a message]",
        "Your status",
    ),
    ("pictures", "", "Show or hide pictures"),
    ("plugins", "", "Plugins"),
    ("account", "[name]", "Switch accounts, link one or log out"),
    ("buddy", "", "Hatch a buddy, and look after it"),
    ("quit", "", "Close Accord"),
    ("me", "text", "Say it in italics"),
    ("spoiler", "text", "Say it covered"),
    ("shrug", "[text]", "¯\\_(ツ)_/¯"),
    ("tableflip", "[text]", "(╯°□°)╯︵ ┻━┻"),
];

/// Accord's own command `typed` uses, and what it's given. One that takes
/// nothing leaves `/mute @someone` to the apps, as two slashes leave any.
pub fn own(typed: &str) -> Option<(&'static str, &str)> {
    let typed = typed.strip_prefix('/')?;
    let (name, given) = typed.split_once(char::is_whitespace).unwrap_or((typed, ""));
    let given = given.trim();
    let (name, takes, _) = OWN
        .iter()
        .find(|(own, ..)| own.eq_ignore_ascii_case(name))?;
    (given.is_empty() || !takes.is_empty()).then_some((name, given))
}

/// What to type for `name`, if it can't be left out.
pub fn needed(name: &str) -> Option<&'static str> {
    let (_, takes, _) = OWN.iter().find(|(own, ..)| *own == name)?;
    (!takes.is_empty() && !takes.starts_with('[')).then_some(takes)
}

/// The message a command stands for, for those that only write one.
pub fn said(name: &str, given: &str) -> Option<String> {
    let after = |face: &str| format!("{given} {face}").trim().to_owned();
    Some(match name {
        "me" => format!("_{given}_"),
        "spoiler" => format!("||{given}||"),
        // Escaped, or Markdown takes its arm off.
        "shrug" => after(r"¯\\\_(ツ)\_/¯"),
        "tableflip" => after("(╯°□°)╯︵ ┻━┻"),
        _ => return None,
    })
}

/// The commands what's typed may become, or the one it uses.
pub fn hints(typed: &str) -> Vec<(String, &'static str)> {
    let Some(typed) = typed.strip_prefix('/') else {
        return Vec::new();
    };
    let name = typed.split(char::is_whitespace).next().unwrap_or_default();
    let whole = name.len() < typed.len();
    let own = OWN.iter().filter(|(own, ..)| match whole {
        true => *own == name,
        false => own.starts_with(name),
    });
    own.map(|(own, takes, does)| (format!("/{own} {takes}").trim_end().to_owned(), *does))
        .collect()
}

/// To pick one of those that start with what's typed.
pub fn items(typed: &str) -> Vec<Item> {
    let typed = typed.trim_start_matches('/');
    let own = OWN.iter().filter(|(own, ..)| own.starts_with(typed));
    own.map(|(own, takes, does)| {
        let pick = match needed(own) {
            Some(_) => Pick::Fill(format!("/{own} ")),
            None => Pick::Run(own),
        };
        Item::new(format!("/{own} {takes}").trim_end(), does, pick)
    })
    .collect()
}

impl App {
    /// Does what the command `name` does with what it's given.
    pub fn run(&mut self, name: &str, given: &str) -> Option<Action> {
        let open = self.open.clone();
        let server = open.filter(|open| open.guild != PRIVATE);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        match name {
            "help" => self.show_menu(Page::Slash),
            "settings" => self.show_menu(Page::Settings),
            "call" if given.is_empty() => {
                if self.joinable().is_none() && self.callable().is_none() {
                    self.notice = Some("Open a DM first, or type /call and a name.".into());
                    return None;
                }
                return self.key(key(KeyCode::F(5)));
            }
            "call" => {
                let user = self.someone(given)?;
                let Some(place) = self.direct_to(&user) else {
                    self.notice = Some(format!("Open a DM with them first: /dm {given}"));
                    return None;
                };
                let what = format!("Call {}", place.name);
                let call = Box::new(Action::Join(place));
                self.show_menu(Page::Sure(what, call));
            }
            "hangup" => return self.key(key(KeyCode::F(4))),
            "mute" => return self.key(key(KeyCode::F(2))),
            "deafen" => return self.key(key(KeyCode::F(3))),
            "share" => return self.key(key(KeyCode::F(8))),
            "camera" => return self.key(key(KeyCode::F(9))),
            "watch" => return self.key(key(KeyCode::F(7))),
            "dm" => {
                let user = self.someone(given)?;
                return match self.direct_to(&user) {
                    Some(place) => self.go(place),
                    None => Some(Action::Message(user)),
                };
            }
            "go" if given.is_empty() => {
                return self.key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
            }
            "go" => {
                self.switcher.set(given.to_owned());
                let found = self.found();
                let whole = |place: &&Place| {
                    let name = place.name.trim_start_matches('#');
                    name.eq_ignore_ascii_case(given.trim_start_matches('#'))
                };
                let Some(place) = found.iter().find(whole).or(found.first()) else {
                    self.notice = Some(format!("Nothing is called “{given}”."));
                    return None;
                };
                return self.go(place.clone());
            }
            "unread" => return Some(Action::NextUnread),
            "search" => return self.ask_or(Ask::Search, given),
            "gif" => return Some(Action::Gifs(given.to_owned())),
            "sticker" => return Some(Action::Stickers),
            "file" => return self.ask_or(Ask::Attach, given),
            "pins" => return Some(Action::Pins),
            "members" => self.show_menu(Page::Members),
            "friends" => self.show_menu(Page::Friends),
            "requests" => self.show_menu(Page::Requests),
            "add" => return self.ask_or(Ask::AddFriend, given),
            "joinserver" => return self.ask_or(Ask::Invite, given),
            "threads" | "server" | "nick" if server.is_none() => {
                self.notice = Some(format!("/{name} is for a server's channels."));
            }
            "threads" => return server.map(Action::Threads),
            "server" => self.show_menu(Page::Server(server?.guild)),
            "nick" => {
                let me = self.snapshot.user_id.clone()?;
                return self.ask_or(Ask::Change(Change::Nick(server?.guild, me)), given);
            }
            "status" => {
                return Some(match &*given.to_lowercase() {
                    "" => {
                        self.show_menu(Page::Status);
                        return None;
                    }
                    "online" => Action::Status("online"),
                    "idle" => Action::Status("idle"),
                    "dnd" => Action::Status("dnd"),
                    "invisible" => Action::Status("invisible"),
                    _ => Action::StatusText(given.to_owned()),
                });
            }
            "pictures" => return Some(Action::Set(Set::Pictures)),
            "plugins" => return Some(Action::Plugins),
            "account" if given.is_empty() => self.show_menu(Page::Accounts),
            "account" => {
                self.list_accounts();
                let account = self.account_called(given.trim_start_matches('@'));
                let account = account.map(|account| account.id.clone());
                if account.is_none() {
                    self.notice = Some(format!("No account called “{given}” is linked."));
                }
                return account.map(Action::Account);
            }
            "buddy" => {
                self.den.open();
                self.show_menu(Page::Buddy);
            }
            "quit" => return Some(Action::Quit),
            // Picked from the list, it waits to be sent.
            _ => self.input.set(said(name, given)?),
        }
        None
    }

    /// Asks for what a command wasn't given.
    fn ask_or(&mut self, ask: Ask, given: &str) -> Option<Action> {
        if given.is_empty() {
            self.show_menu(Page::Ask(ask));
            return None;
        }
        Some(ask.action(given.to_owned()))
    }

    /// The id of the one person called `name`, among friends, DMs and those
    /// here; says so if there's none, or several.
    fn someone(&mut self, name: &str) -> Option<String> {
        let bare = name.trim_start_matches('@');
        let mut people: Vec<_> = self.people().collect();
        {
            let names = self.snapshot.names.read();
            let friends = self.snapshot.friends.iter();
            let dms = self.snapshot.conversations.iter();
            for id in friends.chain(dms.filter_map(|dm| dm.person.as_ref())) {
                if people.iter().all(|(known, ..)| known != id) {
                    let username = names.username(id).unwrap_or_default().to_owned();
                    let name = names.name(PRIVATE, id).unwrap_or(&username).to_owned();
                    people.push((id.clone(), name, username));
                }
            }
        }
        let tagged = tag(&format!("@{bare}"), &people);
        let id = tagged.text.strip_prefix("<@");
        let id = id.and_then(|id| id.strip_suffix('>'));
        if id.is_none() {
            self.notice = Some(match tagged.shared.is_empty() {
                true => format!("You have no friend or DM called “{bare}”."),
                false => format!("Several people are called {bare}: use the username."),
            });
        }
        id.map(str::to_owned)
    }

    fn direct_to(&self, user: &str) -> Option<Place> {
        let mut dms = self.snapshot.conversations.iter();
        let dm = dms.find(|dm| dm.person.as_deref() == Some(user))?;
        self.direct_with(&dm.id)
    }
}
