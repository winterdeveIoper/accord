use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{
        Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
};
use tokio::sync::mpsc;
use yapfast_discord::{
    client::{TEST_SECOND_TOKEN, TEST_TOKEN},
    marked::{ChannelMarks, MarkedServer},
    message::{Message, Page, Shown},
    ready::{Access, Channel, Server},
    service::{Discord, Live, Snapshot, Status},
    token,
};

use super::Client;
use crate::{
    app::{Action, App, Focus, Mode, Row},
    menu::{Ask, Item, Menu, Page as MenuPage, Pick},
    server::Listing,
    settings::{Set, Settings},
    ui,
};

const ME: &str = "1";

fn channel(id: &str, name: &str) -> Channel {
    Channel {
        id: id.into(),
        name: name.into(),
        ..Channel::default()
    }
}

fn message(id: u64, author: &str, content: &str) -> Message {
    Message {
        id: (id << 22).to_string(),
        channel_id: "10".into(),
        author_id: author.into(),
        author: format!("user{author}"),
        content: content.into(),
        editable: true,
        ..Message::default()
    }
}

fn page(messages: Vec<Message>, full: bool) -> Page {
    Page {
        oldest: messages.first().map(Message::order),
        messages,
        full,
        newest: false,
    }
}

/// In #general of a server that also has #random and a hidden channel.
fn app() -> App {
    let server = Server {
        id: "5".into(),
        name: "Server".into(),
        text_channels: vec![
            channel("10", "general"),
            channel("11", "random"),
            channel("12", "secret"),
        ],
        ..Server::default()
    };
    let server = MarkedServer::marked(server, Default::default(), |channel| ChannelMarks {
        access: match channel.id.as_str() {
            "12" => Access::Hidden,
            _ => Access::Join,
        },
        ..ChannelMarks::default()
    });
    let mut app = App::new(Arc::new(Snapshot {
        status: Status::Online,
        user_id: Some(ME.into()),
        servers: vec![server],
        blocked: Arc::from(["9".to_owned()]),
        ..Snapshot::default()
    }));
    find(&mut app, "general");
    app
}

fn press(app: &mut App, code: KeyCode) -> Option<Action> {
    app.key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn find(app: &mut App, name: &str) {
    app.key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    app.paste(name);
    assert_eq!(press(app, KeyCode::Enter), Some(Action::Open));
}

fn drawn(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| ui::draw(app, frame)).unwrap();
    screen(&terminal)
}

fn screen(terminal: &Terminal<TestBackend>) -> String {
    let buffer = terminal.backend().buffer();
    let width = usize::from(buffer.area.width);
    let rows = buffer.content().chunks(width);
    rows.map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>() + "\n")
        .collect()
}

/// Does `kind` with the mouse where `what` is on screen.
fn point(app: &mut App, kind: MouseEventKind, what: &str) -> Option<Action> {
    let screen = drawn(app, 100, 30);
    let mut lines = screen.lines().enumerate();
    let (row, at) = lines
        .find_map(|(row, line)| Some((row, line.find(what)?, line)))
        .map(|(row, at, line)| (row, line[..at].chars().count()))
        .unwrap_or_else(|| panic!("no {what} in\n{screen}"));
    app.mouse(MouseEvent {
        kind,
        column: at as u16,
        row: row as u16,
        modifiers: KeyModifiers::NONE,
    })
}

#[test]
fn the_mouse_opens_scrolls_and_picks() {
    const CLICK: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
    let mut app = app();
    let words = |at| message(at, "2", &format!("said {at:02}"));
    app.newest_page(page((1..=40).map(words).collect(), false));
    assert_eq!(point(&mut app, CLICK, "said 40"), None);
    let picked = app.messages.last().map(|message| message.id.clone());
    assert_eq!((app.focus, &app.selected), (Focus::Messages, &picked));
    point(&mut app, CLICK, "said 40");
    assert_eq!(app.focus, Focus::Menu);
    point(&mut app, CLICK, "SERVERS");
    assert_eq!(app.focus, Focus::Messages, "beside it closes it");
    app.paste("ignored");
    point(&mut app, CLICK, "Message #general");
    assert_eq!((app.focus, app.scroll), (Focus::Composer, 0));

    point(&mut app, MouseEventKind::ScrollUp, "said 40");
    assert_eq!(app.scroll, 3);
    app.live(Live::Created(message(41, "2", "said 41")));
    assert!(!drawn(&mut app, 100, 30).contains("said 41"));
    point(&mut app, CLICK, "1 new");
    assert!(drawn(&mut app, 100, 30).contains("said 41"));

    app.input.set("half".into());
    point(&mut app, CLICK, "said 41");
    app.messages.last_mut().unwrap().author_id = ME.into();
    press(&mut app, KeyCode::Char('e'));
    assert_eq!(app.input.text, "half", "an edit takes no draft's place");
    assert_eq!(point(&mut app, CLICK, "#random"), Some(Action::Open));
    assert!(app.is_open("11"));
}

#[test]
fn whats_new_is_found_and_has_a_line() {
    let server = Server {
        id: "5".into(),
        name: "Server".into(),
        text_channels: vec![channel("10", "read"), channel("11", "new")],
        ..Server::default()
    };
    let server = MarkedServer::marked(server, Default::default(), |channel| ChannelMarks {
        access: Access::Join,
        unread: channel.id == "11",
        mentions: u64::from(channel.id == "11") * 2,
        last_read: 2 << 22,
        ..ChannelMarks::default()
    });
    let mut app = App::new(Arc::new(Snapshot {
        status: Status::Online,
        user_id: Some(ME.into()),
        servers: vec![server],
        ..Snapshot::default()
    }));
    assert_eq!(app.waiting_count(), 2);
    assert_eq!(app.next_unread(), Some(Action::Open));
    assert!(app.is_open("11"));
    let words = |at| message(at, "2", &format!("said {at}"));
    app.newest_page(page((1..=4).map(words).collect(), false));
    let lines = |app: &App| -> Vec<String> {
        let all = (0..4).flat_map(|at| app.message_lines(at, 40));
        all.map(|line| line.to_string()).collect()
    };
    let shown = lines(&app);
    let new = shown.iter().position(|line| line.contains("── New"));
    let after = |what: &str| shown.iter().position(|line| line.contains(what));
    assert!(after("said 2") < new && new < after("said 3"));
    assert_eq!(app.next_unread(), None, "it's the open one");
    find(&mut app, "read");
    app.newest_page(page((1..=4).map(words).collect(), false));
    assert!(!lines(&app).concat().contains("New"));
}

#[test]
fn a_long_message_is_counted() {
    let mut app = app();
    app.input.set("a".repeat(1700));
    assert!(!drawn(&mut app, 100, 30).contains("/2000"));
    app.input.set("é".repeat(1990));
    assert!(drawn(&mut app, 100, 30).contains(" 1990/2000 "));
}

#[test]
fn a_hidden_channel_is_nowhere() {
    let app = app();
    assert!(
        app.rows
            .iter()
            .any(|row| matches!(row, Row::Place(place) if place.name == "#random"))
    );
    assert!(!format!("{:?}", app.rows).contains("secret"));
}

#[test]
fn a_draft_stays_with_its_channel() {
    let mut app = app();
    app.paste("for general");
    find(&mut app, "random");
    assert_eq!(app.input.text, "");
    find(&mut app, "general");
    assert_eq!(app.input.text, "for general");
}

#[test]
fn a_message_that_was_not_sent_comes_back() {
    let mut app = app();
    app.paste("line one\r\nline two");
    let sent = press(&mut app, KeyCode::Enter);
    let text = "line one\nline two".to_owned();
    assert_eq!(
        sent,
        Some(Action::Send {
            text: text.clone(),
            reply: None
        })
    );
    assert_eq!(app.input.text, "");
    app.paste("next");
    app.give_back("10", text, Vec::new(), None, "no".into());
    assert_eq!(app.input.text, "line one\nline two\nnext");
    // A failed edit goes on as an edit, never as a new message.
    app.input.take();
    app.give_back(
        "10",
        "fixed".into(),
        Vec::new(),
        Some("7".into()),
        "no".into(),
    );
    assert_eq!(app.mode, Mode::Edit("7".into()));
}

#[test]
fn deleting_takes_two_keys_on_one_own_message() {
    let mut app = app();
    app.newest_page(page(
        vec![message(1, "2", "theirs"), message(2, ME, "mine")],
        false,
    ));
    press(&mut app, KeyCode::Up);
    assert_eq!(app.focus, Focus::Messages);
    assert_eq!(press(&mut app, KeyCode::Char('y')), None);
    press(&mut app, KeyCode::Char('d'));
    press(&mut app, KeyCode::Up);
    assert_eq!(press(&mut app, KeyCode::Char('y')), None);
    press(&mut app, KeyCode::Char('d'));
    assert_eq!(press(&mut app, KeyCode::Char('y')), None, "someone else's");
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('d'));
    let id = (2_u64 << 22).to_string();
    assert_eq!(
        press(&mut app, KeyCode::Char('y')),
        Some(Action::Delete(id))
    );
}

#[test]
fn live_messages_join_the_page_once_and_in_order() {
    let mut app = app();
    app.live(Live::Created(message(4, "2", "d")));
    app.newest_page(page(vec![message(2, "2", "b"), message(3, "2", "c")], true));
    app.live(Live::Created(message(4, "2", "d")));
    app.older_page(page(vec![message(1, "2", "a")], false));
    let order: Vec<_> = app
        .messages
        .iter()
        .map(|message| message.content.as_str())
        .collect();
    assert_eq!(order, ["a", "b", "c", "d"]);
    assert_eq!(app.older, None);
    let mut elsewhere = message(5, "2", "not here");
    elsewhere.channel_id = "11".into();
    assert!(!app.live(Live::Created(elsewhere)));
}

#[test]
fn a_menu_narrows_skips_headings_and_goes_back() {
    let mut app = app();
    press(&mut app, KeyCode::F(1));
    app.paste("friends");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.menus.len(), 2);
    let menu = app.menus.last().unwrap();
    assert_eq!(menu.shown().nth(menu.row).unwrap().label, "+ Add a friend…");
    press(&mut app, KeyCode::Enter);
    app.paste("maya");
    let action = press(&mut app, KeyCode::Enter);
    assert_eq!(action, Some(Action::AddFriend("maya".into())));
    assert_eq!((app.menus.len(), app.focus), (0, Focus::Composer));
    press(&mut app, KeyCode::F(1));
    press(&mut app, KeyCode::Esc);
    assert_eq!((app.menus.len(), app.focus), (0, Focus::Composer));
}

#[test]
fn a_name_tags_with_or_without_tab() {
    let mut app = app();
    app.newest_page(page(vec![message(1, "2", "hi")], false));
    app.paste("@user2 and @use");
    press(&mut app, KeyCode::Tab);
    app.paste("!");
    assert_eq!(app.input.text, "@user2 and @user2 !");
    let sent = press(&mut app, KeyCode::Enter);
    let text = "<@2> and <@2> !".to_owned();
    assert_eq!(sent, Some(Action::Send { text, reply: None }));
    app.paste("@USER2 and @nobody");
    let sent = press(&mut app, KeyCode::Enter);
    let text = "<@2> and @nobody".to_owned();
    assert_eq!(sent, Some(Action::Send { text, reply: None }));
}

#[test]
fn dropped_files_wait_for_enter_in_their_channel() {
    let folder = tempfile::tempdir().unwrap();
    let paths = ["a.html", "b.html"].map(|name| folder.path().join(name));
    for path in &paths {
        std::fs::write(path, "<p>").unwrap();
    }
    let mut app = app();
    let names = |app: &App| {
        let files = app.files.iter().map(|file| file.name.clone());
        files.collect::<Vec<_>>()
    };
    app.focus = Focus::Sidebar;
    for path in &paths {
        app.paste(&format!("\"{}\"", path.display()));
    }
    assert!(app.focus == Focus::Composer && app.input.text.is_empty());
    assert_eq!(names(&app), ["a.html", "b.html"]);
    press(&mut app, KeyCode::Backspace);
    let general = app.open.clone().unwrap();
    let random = crate::app::Place {
        id: "11".into(),
        ..general.clone()
    };
    app.show(random);
    assert!(app.files.is_empty());
    app.show(general);
    assert_eq!(names(&app), ["a.html"]);
    let sent = press(&mut app, KeyCode::Enter);
    let text = String::new();
    assert_eq!(sent, Some(Action::Send { text, reply: None }));
}

#[test]
fn ctrl_c_copies_and_never_quits() {
    let mut app = app();
    let copy = |app: &mut App| app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(copy(&mut app), None);
    app.paste("half a thought");
    assert_eq!(copy(&mut app), Some(Action::Copy("half a thought".into())));
    assert_eq!(app.input.text, "half a thought");
    app.input.take();
    app.newest_page(page(vec![message(1, "2", "copy\nme")], false));
    press(&mut app, KeyCode::Up);
    assert_eq!(copy(&mut app), Some(Action::Copy("copy\nme".into())));
    let copied = press(&mut app, KeyCode::Char('c'));
    assert_eq!(copied, Some(Action::Copy("copy\nme".into())));
}

#[test]
fn f5_joins_the_call_going_on_here_first() {
    let mut app = app();
    let snapshot = |calls: [bool; 3]| {
        let dms = ["20", "21", "22"].into_iter().zip(calls).map(|(id, call)| {
            Arc::new(yapfast_discord::service::Conversation {
                id: id.into(),
                name: format!("dm{id}"),
                call,
                muted: id == "20",
                ..Default::default()
            })
        });
        let conversations = dms.collect();
        Arc::new(Snapshot {
            status: Status::Online,
            user_id: Some(ME.into()),
            conversations,
            ..Snapshot::default()
        })
    };
    let joins = |app: &mut App| match press(app, KeyCode::F(5)) {
        Some(Action::Join(place)) => place.id,
        other => format!("{other:?}"),
    };
    app.take(snapshot([true, false, false]));
    assert_eq!(joins(&mut app), "None", "that one is muted");
    app.take(snapshot([true, true, true]));
    assert_eq!(joins(&mut app), "21");
    assert!(drawn(&mut app, 100, 30).contains("Call going on in dm21   F5 join"));
    let open = app.direct_with("20").unwrap();
    app.show(open);
    assert_eq!(joins(&mut app), "20");
    // With none going on, it starts one here, once that's meant.
    app.take(snapshot([false, false, false]));
    assert_eq!(joins(&mut app), "None");
    assert!(drawn(&mut app, 100, 30).contains("Call dm20?"));
    let Some(Action::Join(place)) = press(&mut app, KeyCode::Char('y')) else {
        panic!("not called");
    };
    assert_eq!(place.id, "20");
}

#[test]
fn a_command_is_never_sent_as_a_message() {
    let mut app = app();
    app.paste("/login hunter2");
    let sent = press(&mut app, KeyCode::Enter);
    assert_eq!(sent, Some(Action::Command("/login hunter2".into())));
}

#[test]
fn own_commands_run_and_leave_the_apps_theirs() {
    let mut app = app();
    let mut enter = |typed: &str| {
        app.input.take();
        app.paste(typed);
        let action = press(&mut app, KeyCode::Enter);
        let menu = app.menus.last().map(|menu| menu.page.clone());
        app.close_menus();
        (action, menu, app.input.text.clone())
    };
    assert_eq!(enter("/settings").1, Some(MenuPage::Settings));
    assert_eq!(enter("/Mute").0, Some(Action::Mute));
    // One Accord's doesn't take, and one with two slashes, are an app's.
    let theirs = |typed: &str| Some(Action::Command(typed.into()));
    assert_eq!(enter("/mute @user2").0, theirs("/mute @user2"));
    assert_eq!(enter("//help").0, theirs("/help"));
    assert_eq!(enter("/status idle").0, Some(Action::Status("idle")));
    let saying = Some(Action::StatusText("Out for lunch".into()));
    assert_eq!(enter("/status Out for lunch").0, saying);
    assert_eq!(enter("/go random").0, Some(Action::Open));
    assert_eq!(enter("/search").1, Some(MenuPage::Ask(Ask::Search)));
    let sent = Action::Send {
        text: "_waves_".into(),
        reply: None,
    };
    assert_eq!(enter("/me waves").0, Some(sent));
    // Without what it needs it stays to be finished, and sends nothing.
    assert_eq!(enter("/me"), (None, None, "/me".into()));
    assert_eq!(enter("/dm Nobody Here").0, None);
    assert!(app.notice.as_ref().unwrap().contains("Nobody Here"));
    app.input.take();
    app.paste("/s");
    let shown = drawn(&mut app, 100, 24);
    assert!(
        shown.contains("/settings") && !shown.contains("/quit"),
        "{shown}"
    );
}

#[test]
fn a_list_moves_only_at_its_edges() {
    let mut app = app();
    let mut items = vec![Item::heading("The top")];
    items.extend((1..=40).map(|n| Item::new(format!("row {n:02}"), "", Pick::Do(Action::Nothing))));
    app.push_menu(Menu::new(MenuPage::Answer("Long".into()), items));
    let mut steps = |code, times| {
        for _ in 0..times {
            press(&mut app, code);
            drawn(&mut app, 100, 20);
        }
        (app.menus[0].top.get(), drawn(&mut app, 100, 20))
    };
    let (bottom, _) = steps(KeyCode::Down, 30);
    assert!(bottom > 0);
    // Turning round moves what's picked, and not the list, both ways.
    assert_eq!(steps(KeyCode::Up, 5).0, bottom);
    assert_eq!(steps(KeyCode::Down, 5).0, bottom);
    let (top, shown) = steps(KeyCode::Up, 30);
    assert_eq!(top, 0);
    assert!(shown.contains("The top"), "{shown}");
    assert_eq!(steps(KeyCode::Down, 5).0, 0);
}

#[test]
fn settings_last_and_a_broken_file_is_no_trouble() {
    let folder = tempfile::tempdir().unwrap();
    let mut settings = Settings::read(folder.path());
    assert_eq!(settings, Settings::default());
    settings.change(Set::Clock);
    settings.change(Set::Colour("green"));
    settings.write(folder.path()).unwrap();
    assert_eq!(Settings::read(folder.path()), settings);
    std::fs::write(folder.path().join("terminal.json"), "{").unwrap();
    assert_eq!(Settings::read(folder.path()), Settings::default());
}

#[test]
fn draws_messages_safely_at_any_size() {
    let mut app = app();
    let long = "word ".repeat(300);
    app.newest_page(page(
        vec![
            message(1, "2", &long),
            message(2, "9", "from someone blocked"),
            message(3, "2", "\x1b[31mred\x1b]0;title\x07 日本語"),
        ],
        true,
    ));
    let shown = drawn(&mut app, 100, 24);
    assert!(shown.contains("[31mred]0;title"), "{shown}");
    assert!(!shown.contains('\x1b') && !shown.contains("from someone blocked"));
    assert!(shown.contains("someone you blocked"));
    // Reading back, a new message doesn't move what's on screen.
    press(&mut app, KeyCode::PageUp);
    let before = drawn(&mut app, 100, 24);
    assert!(before.contains("↓ Esc to the newest"));
    app.live(Live::Created(message(4, "2", "newer")));
    let after = drawn(&mut app, 100, 24);
    assert!(after.contains("↓ 1 new, Esc to them"));
    let messages = |screen: &str| screen.split("Message #general").next().map(str::to_owned);
    assert_eq!(messages(&after), messages(&before));
    app.paste(&long);
    for (width, height) in [(1, 1), (2, 3), (12, 5), (69, 8), (71, 40), (300, 90)] {
        for focus in [Focus::Sidebar, Focus::Composer, Focus::Switcher] {
            app.focus = focus;
            drawn(&mut app, width, height);
        }
        press(&mut app, KeyCode::F(1));
        drawn(&mut app, width, height);
        press(&mut app, KeyCode::Esc);
    }
}

#[test]
fn accounts_are_picked_and_an_egg_sits_under_the_channels() {
    let account = |id: &str, name: &str, needs_login| token::Linked {
        id: id.into(),
        username: name.to_lowercase(),
        name: name.into(),
        needs_login,
        ..Default::default()
    };
    let mut app = app();
    app.accounts = token::Listing {
        active: Some("1".into()),
        accounts: vec![
            account("1", "Alice", false),
            account("2", "Bea", false),
            account("3", "Cy", true),
        ],
    };
    let does: Vec<_> = app
        .account_items()
        .into_iter()
        .map(|item| item.pick)
        .collect();
    let account = |id: &str| Pick::Do(Action::Account(id.into()));
    let link = Pick::Do(Action::LinkAccount);
    assert_eq!(
        does[..4],
        [Pick::Do(Action::Nothing), account("2"), link.clone(), link]
    );
    assert_eq!(app.account_called("BEA").unwrap().id, "2");
    assert!(app.account_called("nobody").is_none());

    // The code is over everything, and keys only stop it.
    let address = "https://discord.com/ra/".to_owned() + &"x".repeat(43);
    app.linking = Some(crate::accounts::Linking::Code(address));
    let shown = drawn(&mut app, 100, 30);
    assert!(
        shown.contains("Scan QR Code") && shown.contains('▀'),
        "{shown}"
    );
    assert!(drawn(&mut app, 100, 12).contains("taller"));
    app.paste("not typed");
    assert_eq!(press(&mut app, KeyCode::Enter), None);
    assert_eq!(press(&mut app, KeyCode::Esc), Some(Action::StopLinking));
    app.linking = None;
    assert!(app.input.text.is_empty());

    app.show_menu(MenuPage::Ask(Ask::Token));
    app.paste("sEcret");
    let shown = drawn(&mut app, 100, 30);
    assert!(
        shown.contains("••••••") && !shown.contains("sEcret"),
        "{shown}"
    );
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        Some(Action::LinkToken("sEcret".into()))
    );

    assert!(!drawn(&mut app, 100, 30).contains("An egg"));
    app.run("buddy", "");
    press(&mut app, KeyCode::Esc);
    assert!(drawn(&mut app, 100, 30).contains("An egg"));
    // Too little room for both.
    assert!(!drawn(&mut app, 100, 12).contains("An egg"));
}

#[test]
fn a_form_is_sent_only_once_its_filled_in() {
    let mut app = app();
    let sends = |app: &App| {
        let menu = app.menus.last().unwrap();
        menu.shown().any(|item| item.label == "Send")
    };
    app.open_form(serde_json::json!({
        "id": "7", "channel_id": "10", "custom_id": "f", "title": "Notes",
        "application": {"id": "8"},
        "components": [
            {"type": 18, "label": "What", "component": {"type": 4, "custom_id": "what", "max_length": 5}},
            {"type": 18, "label": "Who", "component": {"type": 5, "custom_id": "who", "max_values": 2}},
            {"type": 18, "label": "Sure", "component": {"type": 23, "custom_id": "sure"}},
        ],
    }));
    app.newest_page(page(vec![message(1, "2", "hi")], false));
    app.paste("what");
    press(&mut app, KeyCode::Enter);
    app.paste("too long");
    press(&mut app, KeyCode::Enter);
    app.paste("who");
    press(&mut app, KeyCode::Enter);
    app.paste("user2");
    press(&mut app, KeyCode::Enter);
    press(&mut app, KeyCode::Esc);
    assert!(!sends(&app), "one answer is too long");
    app.paste("what");
    press(&mut app, KeyCode::Enter);
    app.key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    app.paste("fine");
    press(&mut app, KeyCode::Enter);
    app.paste("sure");
    press(&mut app, KeyCode::Enter);
    assert!(sends(&app), "{:?}", app.form);
    app.paste("send");
    assert_eq!(press(&mut app, KeyCode::Enter), Some(Action::SubmitForm));
    let (form, files) = crate::form::submission(app.form.as_ref().unwrap());
    let yapfast_discord::interactions::Interaction::Modal {
        guild, components, ..
    } = form
    else {
        panic!("not a form");
    };
    assert_eq!(guild.as_deref(), Some("5"));
    assert_eq!(components[0]["component"]["value"], "fine");
    assert_eq!(components[1]["component"]["values"][0], "2");
    assert_eq!(components[2]["component"]["value"], true);
    assert!(files.is_empty());
}

#[test]
fn nothing_is_deleted_without_a_yes() {
    let mut app = app();
    press(&mut app, KeyCode::F(1));
    for what in ["server settings", "channels", "random", "delete"] {
        app.paste(what);
        assert_eq!(press(&mut app, KeyCode::Enter), None);
    }
    assert!(drawn(&mut app, 100, 30).contains("Delete #random"));
    let mut said_no = press(&mut app, KeyCode::Enter);
    assert_eq!(said_no.take(), Some(Action::Nothing));
}

struct Fake(std::process::Child);

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The client as `run` drives it, on a screen the test reads.
struct Session {
    client: Client,
    terminal: Terminal<TestBackend>,
    keys: mpsc::UnboundedSender<Event>,
}

impl Session {
    async fn until(&mut self, what: &str) -> String {
        self.until_all(&[what]).await
    }

    async fn until_all(&mut self, wanted: &[&str]) -> String {
        let shown = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let app = &mut self.client.app;
                self.terminal.draw(|frame| ui::draw(app, frame)).unwrap();
                let shown = screen(&self.terminal);
                // Only once the keys pressed are taken in.
                let ready = self.client.input.is_empty();
                if ready && wanted.iter().all(|what| shown.contains(what)) {
                    return shown;
                }
                assert!(self.client.step().await.unwrap());
            }
        });
        match shown.await {
            Ok(shown) => shown,
            Err(_) => {
                let plugins = self.client.app.plugins.iter();
                let plugins = plugins.flat_map(|plugins| plugins.page().installed);
                let plugins: Vec<_> = plugins.map(|plugin| plugin.report()).collect();
                let shown = screen(&self.terminal);
                panic!("never saw {wanted:?} in\n{shown}{}", plugins.join("\n"))
            }
        }
    }

    fn press(&self, code: KeyCode) {
        self.keys.send(Event::Key(KeyEvent::from(code))).unwrap();
    }

    async fn until_app(&mut self, done: impl Fn(&App) -> bool) {
        let waited = tokio::time::timeout(Duration::from_secs(20), async {
            while !self.client.input.is_empty() || !done(&self.client.app) {
                assert!(self.client.step().await.unwrap());
            }
        });
        if waited.await.is_err() {
            let app = &mut self.client.app;
            self.terminal.draw(|frame| ui::draw(app, frame)).unwrap();
            panic!("never got there from\n{}", screen(&self.terminal));
        }
    }

    /// Picks the first item of the open menu with `what` in it.
    async fn pick(&mut self, what: &str) {
        self.until_app(|app| !app.menus.is_empty()).await;
        self.paste(what);
        self.until(&format!(": {what}▏")).await;
        self.press(KeyCode::Enter);
        assert!(self.client.step().await.unwrap());
    }

    fn paste(&self, text: &str) {
        self.keys.send(Event::Paste(text.into())).unwrap();
    }
}

/// Reads, sends, answers, edits and deletes against testing/fake_discord.ts.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs bun, for the fake Discord"]
async fn talks_on_the_fake_discord() {
    use std::io::BufRead;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut fake = Fake(
        std::process::Command::new("bun")
            .args(["testing/fake_discord.ts", "--port", "0"])
            .args(["--folders", "--servers", "4"])
            .current_dir(&root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("could not start bun"),
    );
    let mut said = std::io::BufReader::new(fake.0.stderr.take().unwrap()).lines();
    let address = said
        .by_ref()
        .map_while(Result::ok)
        .find_map(|line| {
            let rest = line.strip_prefix("fake Discord on ")?;
            Some(rest.split_whitespace().next()?.to_owned())
        })
        .expect("the fake Discord exited");
    // What else it says is read, so it never waits on a full pipe.
    std::thread::spawn(move || said.for_each(drop));
    let files = std::env::temp_dir().join(format!("accord-tui-test-{}", std::process::id()));
    // SAFETY: nothing reads them before this, and this process runs no other
    // test that reads the environment.
    unsafe {
        std::env::set_var("YAPFAST_DISCORD_TEST_SERVER", &address);
        std::env::set_var("YAPFAST_STREAM_WORKER", built("accord-tui"));
        std::env::set_var("YAPFAST_PLUGINS", built("yapfast-plugins"));
        // Moving bars, rather than this computer's screen and camera.
        std::env::set_var("YAPFAST_STREAM_TEST_PATTERN", "1");
        std::env::set_var("YAPFAST_CAMERA_TEST_PATTERN", "1");
    }
    yapfast_core::init_tls().unwrap();
    token::store(TEST_TOKEN).unwrap();

    let (keys, input) = mpsc::unbounded_channel();
    let mut session = Session {
        client: Client::new(
            Discord::start(token::load().unwrap()).unwrap(),
            input,
            files.clone(),
        ),
        terminal: Terminal::new(TestBackend::new(110, 40)).unwrap(),
        keys,
    };
    // Servers wait in their folder until it's opened.
    session.until_all(&["▸ Server", "▸ ▣ Games"]).await;
    session.press(KeyCode::Down);
    let folder = |app: &App| matches!(app.rows.get(app.row), Some(Row::Folder { .. }));
    while !folder(&session.client.app) {
        session.press(KeyCode::Down);
        assert!(session.client.step().await.unwrap());
    }
    session.press(KeyCode::Enter);
    session.until_all(&["▾ ▣ Games", "  ▸ "]).await;
    session
        .keys
        .send(Event::Key(KeyEvent::new(
            KeyCode::Char('k'),
            KeyModifiers::CONTROL,
        )))
        .unwrap();
    session.paste("server general");
    session.press(KeyCode::Enter);
    session.until("Message #general").await;
    // Older history comes as it's scrolled to.
    while session.client.app.loading {
        assert!(session.client.step().await.unwrap());
    }
    let loaded = session.client.app.messages.len();
    assert!(loaded > 0 && session.client.app.older.is_some());
    while session.client.app.messages.len() == loaded {
        session.press(KeyCode::PageUp);
        assert!(session.client.step().await.unwrap());
    }
    session.press(KeyCode::Esc);
    session.paste("from the terminal\nin two lines");
    session.press(KeyCode::Enter);
    session
        .until_all(&["  from the terminal", "  in two lines"])
        .await;
    session.press(KeyCode::Up);
    session.press(KeyCode::Char('r'));
    session.until("Reply to").await;
    session.paste("an answer");
    session.press(KeyCode::Enter);
    session.until_all(&["╭ ", "  an answer"]).await;
    session.press(KeyCode::Up);
    session.press(KeyCode::Char('e'));
    session.until("Editing a message").await;
    session.paste(" with an edit");
    session.press(KeyCode::Enter);
    session.until("an answer with an edit (edited)").await;
    let count = session.client.app.messages.len();
    session.press(KeyCode::Up);
    session.press(KeyCode::Char('d'));
    session.press(KeyCode::Char('y'));
    while session.client.app.messages.len() == count {
        assert!(session.client.step().await.unwrap());
    }
    let shown = session.until("from the terminal").await;
    assert!(!shown.contains("an answer with an edit"), "{shown}");
    assert!(
        shown.contains("▾ Server") && shown.contains("♪ Lounge"),
        "{shown}"
    );

    // What bots and others post: embeds, pictures, polls, buttons and menus.
    control(&address, "embeds");
    session.until("▎ ").await;
    control(&address, "gallery");
    session.until("▀▀▀▀▀▀▀▀").await;
    control(&address, "poll");
    session.until("votes, Enter to vote").await;
    session.press(KeyCode::Up);
    session.press(KeyCode::Enter);
    session.pick("Vote for").await;
    session.until("✓ ").await;
    control(&address, "components");
    // The poll is still picked: back to the newest message first.
    session.press(KeyCode::Esc);
    session.until("release-notes.txt").await;
    session.press(KeyCode::Up);
    session.press(KeyCode::Up);
    session.until_all(&["[ Approve ]", "▾ ]"]).await;
    session.press(KeyCode::Enter);
    session.pick("Approve").await;
    session.until("Approved by Alice").await;

    // Friends and message requests, from anywhere.
    session.press(KeyCode::Esc);
    session.press(KeyCode::F(1));
    session.pick("Message requests").await;
    session.until("Erin").await;
    session.pick("Erin").await;
    session.pick("Accept").await;
    let taken = |app: &App| app.waiting_requests() == 0;
    session.until_app(taken).await;
    session.press(KeyCode::F(1));
    session.pick("Friends").await;
    session.until("wants to be your friend").await;
    session.pick("Erin").await;
    session.pick("Accept").await;
    let friends = session.client.app.snapshot.friends.len();
    session
        .until_app(|app| app.snapshot.friends.len() > friends)
        .await;

    tags_and_carries_files(&mut session, &files).await;
    posts_in_a_forum(&mut session).await;
    fills_a_bots_form(&mut session, &address).await;
    sends_gifs_and_stickers(&mut session).await;
    sets_up_the_server(&mut session).await;
    changes_roles_and_emoji(&mut session, &root).await;
    runs_plugins(&mut session, &root.join("plugins")).await;
    shows_what_plugins_draw(&mut session, &root.join("testing/plugins/panel")).await;
    watches_and_shares(&mut session, &address).await;
    switches_accounts(&mut session, &address).await;
    joins_a_call_already_going(&mut session, &address, &files).await;
    starts_a_call(&mut session, &address).await;
    types_commands(&mut session).await;
    drop(session);
    let _ = std::fs::remove_dir_all(files);
}

/// A program of this build, which `cargo build` makes.
fn built(name: &str) -> PathBuf {
    let test = std::env::current_exe().unwrap();
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let mut folders = test.ancestors().skip(1).map(|folder| folder.join(&name));
    let found = folders.find(|path| path.is_file());
    found.unwrap_or_else(|| panic!("run cargo build first: there's no {name}"))
}

async fn joins_a_call_already_going(session: &mut Session, address: &str, files: &Path) {
    let going = "Call going on in Bob   F5 join";
    session.until_app(|app| !app.call.active()).await;
    control(address, "call");
    session.until("Bob is calling").await;
    session.press(KeyCode::F(6));
    session.until(going).await;
    // Opened again, with nobody ringing any more.
    let (keys, input) = mpsc::unbounded_channel();
    let discord = Discord::start(token::load().unwrap()).unwrap();
    session.client = Client::new(discord, input, files.to_path_buf());
    session.keys = keys;
    session.until(going).await;
    session.press(KeyCode::F(5));
    session
        .until_app(|app| app.call.phase == yapfast_core::voice::Phase::Connected)
        .await;
    session.press(KeyCode::F(4));
    session.until(going).await;
    control(address, "hang-up");
    session.until_app(|app| app.joinable().is_none()).await;
}

async fn starts_a_call(session: &mut Session, address: &str) {
    go_to(session, "bob").await;
    session.until("Message Bob").await;
    session.until("F5 call").await;
    session.press(KeyCode::F(5));
    session.until("Call Bob?").await;
    session.press(KeyCode::Char('y'));
    session.until("calling Bob").await;
    // The fake's Bob answers what rings him.
    session
        .until_app(|app| {
            let mut people = app.call.participants.iter();
            app.calling().is_empty()
                && people.any(|person| person.user == "Bob" && person.connected)
        })
        .await;
    session.press(KeyCode::F(4));
    session.until_app(|app| !app.call.active()).await;
    control(address, "hang-up");
}

async fn types_commands(session: &mut Session) {
    let enter = |session: &Session, typed: &str| {
        session.paste(typed);
        session.press(KeyCode::Enter);
    };
    enter(session, "/dm Bob");
    session.until("Message Bob").await;
    enter(session, "/call bob");
    session.until("Call Bob?").await;
    session.press(KeyCode::Esc);
    enter(session, "/status Out for lunch");
    session
        .until_app(|app| {
            let status = app.snapshot.custom_status.as_ref();
            status.is_some_and(|status| status.text == "Out for lunch")
        })
        .await;
    enter(session, "/status -");
    session
        .until_app(|app| app.snapshot.custom_status.is_none())
        .await;
    enter(session, "/settings");
    session.pick("12-hour").await;
    // The page stays open and shows the change.
    session.until("● 12-hour clock").await;
    let kept = Settings::read(&session.client.root);
    assert!(kept.twelve_hour);
    session.press(KeyCode::Esc);
    enter(session, "/shrug");
    session
        .until_app(|app| app.messages.last().unwrap().content == r"¯\\\_(ツ)\_/¯")
        .await;
    session.paste("/pi");
    session.until("Pinned messages").await;
    session.press(KeyCode::Tab);
    session.pick("/pins").await;
    session.until_app(|app| app.input.text.is_empty()).await;
}

async fn go_to(session: &Session, place: &str) {
    session.press(KeyCode::Esc);
    let find = KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL);
    session.keys.send(Event::Key(find)).unwrap();
    session.paste(place);
    session.press(KeyCode::Enter);
}

async fn tags_and_carries_files(session: &mut Session, folder: &Path) {
    go_to(session, "server general").await;
    session.until("Message #general").await;
    let newest = |app: &App| {
        app.messages
            .last()
            .map_or(String::new(), |one| one.content.clone())
    };
    session.paste("@BOB and @nobody_at_all");
    session.press(KeyCode::Enter);
    let sent = "<@1400000000000000002> and @nobody_at_all";
    session.until_app(|app| newest(app) == sent).await;
    // Someone this app wasn't told of, as most of a big server's members.
    let guild = session.client.app.open.clone().unwrap().guild;
    let names = session.client.app.snapshot.names.clone();
    let text = "@CAROL and @frank_deals".to_owned();
    let tagged = super::tag_others(&session.client.discord, &names, &guild, text).await;
    assert_eq!(tagged, "<@1400000000000000003> and @frank_deals");

    std::fs::create_dir_all(folder).unwrap();
    let page = folder.join("my page.html");
    std::fs::write(&page, "<h1>hello</h1>").unwrap();
    session.paste(&format!("\"{}\"", page.display()));
    session.until("With my page.html").await;
    session.paste("a page");
    session.press(KeyCode::Enter);
    session
        .until_app(|app| {
            app.messages
                .last()
                .is_some_and(|one| !one.attachments.is_empty())
        })
        .await;
    assert_eq!(newest(&session.client.app), "a page");
    assert!(session.client.app.files.is_empty());
    let saved = folder.join("saved");
    session.client.downloads = Some(saved.clone());
    for name in ["my page.html", "my page (1).html"] {
        session.press(KeyCode::Up);
        session.press(KeyCode::Char('s'));
        session.until("Saved ").await;
        let sent = session.client.app.messages.last().unwrap();
        // Discord, and the fake, may change a file's name on the way.
        let name = name.replace(
            "my page",
            sent.attachments[0].name.trim_end_matches(".html"),
        );
        let got = std::fs::read_to_string(saved.join(name)).unwrap();
        assert_eq!(got, "<h1>hello</h1>");
        session.press(KeyCode::Esc);
        session.until_app(|app| app.notice.is_none()).await;
    }
}

async fn posts_in_a_forum(session: &mut Session) {
    go_to(session, "ideas").await;
    session.pick("New post").await;
    session.pick("Title").await;
    session.paste("Post from here");
    session.press(KeyCode::Enter);
    session.until("Title *: Post from here").await;
    session.pick("Message").await;
    session.paste("Its first words");
    session.press(KeyCode::Enter);
    session.until("Message *: Its first words").await;
    session.pick("Send").await;
    session.until("Message ↳ Post from here").await;
    session.until("Its first words").await;
    go_to(session, "server general").await;
    session.until("Message #general").await;
}

async fn changes_roles_and_emoji(session: &mut Session, root: &Path) {
    let settings = async |session: &mut Session, page: &str| {
        session.press(KeyCode::F(1));
        session.pick("Server settings").await;
        session.pick(page).await;
    };
    let role = |app: &App| {
        let (_, roles) = app.roles.as_ref()?;
        let mut roles = roles.roles.iter();
        roles.find(|role| role.name == "Role made here").cloned()
    };
    settings(session, "Roles").await;
    session.pick("Role made here").await;
    let before = role(&session.client.app).unwrap();
    session.pick("Ban Members").await;
    session.until_app(|app| !app.saving_role).await;
    session.pick("Colour").await;
    session.pick("#3498db").await;
    session.until_app(|app| !app.saving_role).await;
    // As Discord has it now, not as it was shown.
    session.client.app.roles = None;
    settings(session, "Roles").await;
    session.until_app(|app| role(app).is_some()).await;
    let now = role(&session.client.app).unwrap();
    assert_eq!(now.permissions ^ before.permissions, 1 << 2);
    assert_eq!(now.color, 0x3498db);
    session.press(KeyCode::Esc);

    settings(session, "Emoji").await;
    session.pick("Upload an emoji").await;
    let picture = root.join("testing/plugins/showcase/logo.png");
    session.paste(&picture.display().to_string());
    session.press(KeyCode::Enter);
    let guild = session.client.app.open.clone().unwrap().guild;
    session
        .until_app(|app| {
            let mut emojis = app.server(&guild).unwrap().emojis.iter();
            emojis.any(|emoji| emoji.name == "logo")
        })
        .await;
    settings(session, "Audit log").await;
    session.until("created the emoji").await;
    session.press(KeyCode::Esc);
}

async fn shows_what_plugins_draw(session: &mut Session, plugin: &Path) {
    session.press(KeyCode::F(1));
    session.pick("Plugins").await;
    session.pick("Install one").await;
    session.paste(&plugin.display().to_string());
    session.press(KeyCode::Enter);
    session.pick("Install it").await;
    session.until("is on, and loads again").await;
    session.until("✦ 13 letters").await;
    session.paste("/panel");
    session.press(KeyCode::Enter);
    session.until("[ Done ]").await;
    session.press(KeyCode::Down);
    session.pick("Name: nobody").await;
    session
        .keys
        .send(Event::Key(KeyEvent::new(
            KeyCode::Char('u'),
            KeyModifiers::CONTROL,
        )))
        .unwrap();
    session.paste("Ann");
    session.press(KeyCode::Enter);
    session.until("for Ann").await;
    session.pick("Done").await;
    session.until_app(|app| app.menus.is_empty()).await;
    session.press(KeyCode::F(1));
    session.pick("Plugins").await;
    session.pick("Panel").await;
    session.pick("Speak up").await;
    session.until("☑ Speak up").await;
    session.press(KeyCode::Esc);
    session.press(KeyCode::Esc);
    session.press(KeyCode::Up);
    session.press(KeyCode::Enter);
    session.pick("Measure it").await;
    session.until("MEASURED").await;
    session.press(KeyCode::Esc);
}

async fn fills_a_bots_form(session: &mut Session, address: &str) {
    session.press(KeyCode::Esc);
    session.until_app(|app| app.menus.is_empty()).await;
    let has_menus = |message: &Message| format!("{:?}", message.components).contains("Write notes");
    let count = |app: &App| app.messages.iter().filter(|one| has_menus(one)).count();
    let before = count(&session.client.app);
    control(address, "components");
    session.until_app(|app| count(app) > before).await;
    let app = &mut session.client.app;
    let message = app.messages.iter().rfind(|one| has_menus(one)).unwrap();
    let id = message.id.clone();
    app.show_menu(crate::menu::Page::Message(id.clone()));
    session.pick("Write notes").await;
    session.until("Tell the team what changed.").await;
    session.pick("Summary").await;
    session.paste("it works");
    session.press(KeyCode::Enter);
    session.until("Summary *: it works").await;
    session.pick("Environment").await;
    session.pick("Staging").await;
    session.until("Environment *: Staging").await;
    session.pick("Send").await;
    session.until("Noted: ").await;
    session.until_app(|app| app.form.is_none()).await;

    session.client.app.show_menu(crate::menu::Page::Message(id));
    session.pick("Unit tests").await;
    session.pick("Screenshots").await;
    session.pick("Send").await;
    let answered = |message: &Message| message.content.contains("for unit, screenshots");
    session
        .until_app(|app| app.messages.iter().any(answered))
        .await;
}

async fn sends_gifs_and_stickers(session: &mut Session) {
    let newest = |app: &App| app.messages.last().unwrap().clone();
    session.press(KeyCode::F(1));
    session.pick("Trending GIFs").await;
    session.until_app(|app| !app.menus.is_empty()).await;
    session.press(KeyCode::Enter);
    session
        .until_app(|app| newest(app).content.contains("https://klipy.com/gifs/"))
        .await;
    session.press(KeyCode::F(1));
    session.pick("Send a sticker").await;
    session.pick("Wave").await;
    session
        .until_app(|app| {
            let files = &newest(app).attachments;
            files
                .iter()
                .any(|file| matches!(file.shown, Shown::Sticker))
        })
        .await;
}

async fn sets_up_the_server(session: &mut Session) {
    let settings = async |session: &mut Session, page: &str| {
        session.press(KeyCode::F(1));
        session.pick("Server settings").await;
        session.pick(page).await;
    };
    settings(session, "Channels").await;
    session.pick("New text channel").await;
    session.paste("made-here");
    session.press(KeyCode::Enter);
    session.until("#made-here").await;
    settings(session, "Channels").await;
    session.pick("made-here").await;
    session.pick("Delete").await;
    session.until("Delete #made-here").await;
    session.press(KeyCode::Char('y'));
    let guild = session.client.app.open.clone().unwrap().guild;
    let channels = |app: &App| format!("{:?}", app.rows);
    session
        .until_app(|app| !channels(app).contains("made-here"))
        .await;
    settings(session, "Roles").await;
    session.pick("New role").await;
    session.paste("Role made here");
    session.press(KeyCode::Enter);
    let has_role = |app: &App| {
        let mut roles = app.server(&guild).unwrap().role_names.values();
        roles.any(|name| name == "Role made here")
    };
    session.until_app(has_role).await;
    for listing in [Listing::Invites, Listing::Bans, Listing::Emoji] {
        let discord = session.client.discord.clone();
        listing.fetch(discord, guild.clone()).await.unwrap();
    }
}

async fn runs_plugins(session: &mut Session, plugins: &Path) {
    for (plugin, asks) in [
        ("ping", "no permissions"),
        ("signature", "Can change what you send"),
    ] {
        session.press(KeyCode::F(1));
        session.pick("Plugins").await;
        session.pick("Install one").await;
        session.paste(&plugins.join(plugin).display().to_string());
        session.press(KeyCode::Enter);
        session.until(asks).await;
        session.pick("Install it").await;
        session.until("is on, and loads again").await;
    }
    session.paste("/ping");
    session.press(KeyCode::Enter);
    session.until("pong").await;
    session.paste("this gets signed");
    session.press(KeyCode::Enter);
    session.until("a chronic discord user").await;
    session.press(KeyCode::F(1));
    session.pick("Plugins").await;
    session.pick("Signature").await;
    session.pick("Turn off").await;
    session.paste("this does not");
    session.press(KeyCode::Enter);
    session
        .until_app(|app| app.messages.last().unwrap().content == "this does not")
        .await;
}

async fn switches_accounts(session: &mut Session, address: &str) {
    let online = |app: &App| app.snapshot.status == Status::Online;
    let alice = session.client.app.snapshot.user_id.clone();
    session.client.app.den.open();
    session.client.act(Action::Buddy(crate::buddy::Do::Pet));
    session.client.keep_buddies();

    session.client.act(Action::LinkAccount);
    session.until("Scan QR Code").await;
    session.press(KeyCode::Esc);
    session.until_app(|app| app.linking.is_none()).await;

    // Alice's own code, scanned from here, links her again and changes nothing.
    session.client.act(Action::LinkAccount);
    session.until("Scan QR Code").await;
    control(address, "qr-scan");
    session.until("Confirm on your phone").await;
    control(address, "qr-confirm");
    session
        .until_app(|app| app.linking.is_none() && online(app))
        .await;
    assert_eq!(session.client.app.snapshot.user_id, alice);

    // Bea is linked without being used.
    token::store(TEST_SECOND_TOKEN).unwrap();
    session.client.act(Action::Account(
        session.client.app.accounts.active.clone().unwrap(),
    ));
    assert_eq!(session.client.app.snapshot.user_id, alice);
    let bea = token::listing().unwrap().active.unwrap();
    session.client.act(Action::Account(bea.clone()));
    session
        .until_app(|app| online(app) && app.snapshot.user_id != alice)
        .await;
    assert_eq!(session.client.app.accounts.active.as_ref(), Some(&bea));
    assert!(session.client.app.den.shows(), "the egg was kept");

    // Logging out goes on as the account that's left.
    session.client.act(Action::LogOut);
    session
        .until_app(|app| online(app) && app.snapshot.user_id == alice)
        .await;
    assert_eq!(token::listing().unwrap().accounts.len(), 1);

    session.client.act(Action::LinkToken("not-a-login".into()));
    session.until("Not linked").await;
    assert_eq!(token::listing().unwrap().accounts.len(), 1);
    session
        .client
        .act(Action::LinkToken(TEST_SECOND_TOKEN.into()));
    session
        .until_app(|app| online(app) && app.snapshot.user_id != alice)
        .await;
    let pasted = token::listing().unwrap().active.unwrap();
    assert_eq!(token::origin_of(&pasted), token::Origin::Pasted);
    // What's tested next is Alice's.
    session.client.act(Action::LogOut);
    session
        .until_app(|app| online(app) && app.snapshot.user_id == alice)
        .await;
    session.until("▣ Games").await;
}

async fn watches_and_shares(session: &mut Session, address: &str) {
    session
        .keys
        .send(Event::Key(KeyEvent::new(
            KeyCode::Char('k'),
            KeyModifiers::CONTROL,
        )))
        .unwrap();
    session.paste("Lounge");
    session.press(KeyCode::Enter);
    session.until_app(|app| !app.stages().is_empty()).await;
    assert!(session.client.app.focus == Focus::Composer);
    session.press(KeyCode::F(7));
    session.until_app(|app| app.frame.is_some()).await;
    session.until_all(&["Bob's screen", "▀▀▀▀▀▀▀▀"]).await;
    session.press(KeyCode::Esc);
    session.until_app(|app| app.call.watching.is_empty()).await;

    control(address, "camera");
    session.until_app(|app| app.stages().len() == 2).await;
    session.press(KeyCode::F(7));
    session.pick("Bob's camera").await;
    session.until_app(|app| app.frame.is_some()).await;
    session.press(KeyCode::Esc);

    let bars = yapfast_core::stream_worker::Source::TestPattern;
    session.client.act(Action::ShareThis(bars));
    session.until("▣ sharing").await;
    session.press(KeyCode::F(8));
    session.until_app(|app| app.call.sharing.is_none()).await;
    session.client.act(Action::UseCamera("test-pattern".into()));
    session
        .until_app(|app| app.call.camera.as_deref() == Some("test-pattern"))
        .await;
    session.press(KeyCode::F(9));
    session.until("◉ camera on").await;
    session.press(KeyCode::F(9));
    let off = yapfast_core::voice::CameraPhase::Off;
    session.until_app(|app| app.call.camera_phase == off).await;
    session.press(KeyCode::F(4));
    session.until_app(|app| !app.call.active()).await;
}

fn control(address: &str, what: &str) {
    use std::io::{Read, Write};
    let host = address.trim_start_matches("http://").trim_end_matches('/');
    let mut stream = std::net::TcpStream::connect(host).unwrap();
    let ask = format!(
        "POST /_control/{what} HTTP/1.1\r\nHost: {host}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(ask.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 2"), "{answer}");
}
