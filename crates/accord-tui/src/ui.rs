//! Draws [`App`]. Colours are the terminal's own sixteen, so its theme holds.

use std::{cell::Cell, num::NonZeroU16};

use chrono::{DateTime, Local};
use ratatui::{
    Frame,
    buffer::CellDiffOption,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, List, ListState, Paragraph},
};
use yapfast_core::voice::Phase;
use yapfast_discord::{
    api::message_limit,
    components::{self, Beside, Card},
    embed::Embed,
    message::{Message, Poll, Reply, Shown},
    service::Status,
};

use crate::{
    accounts,
    app::{App, Focus, Mode, Row},
    buddy, commands,
    menu::{Ask, Menu, Page, Pick},
    pictures::{self, Pictures, Placed, pictured},
    rich,
    text::{clean, cut, width, wrap},
};

const SIDEBAR: u16 = 30;
/// Narrower than this, the sidebar shows only while it's used.
const NARROW: u16 = 70;
/// Messages by one author this close together share a header, in seconds.
const TOGETHER: u64 = 7 * 60;
const COMPOSER: usize = 8;
/// How many characters before the most a message may have they're counted.
const NEAR: usize = 200;
/// The most commands shown while one is typed.
const HINTS: usize = 8;
const AUTHORS: [Color; 6] = [
    Color::Cyan,
    Color::Green,
    Color::Yellow,
    Color::Magenta,
    Color::Blue,
    Color::Red,
];

pub fn draw(app: &mut App, frame: &mut Frame<'_>) {
    app.areas = Default::default();
    if let Some(linking) = &app.linking {
        accounts::draw(linking, frame);
        return;
    }
    if app.focus == Focus::Viewer {
        draw_viewer(app, frame);
        return;
    }
    if app.stage.is_some() {
        draw_stage(app, frame);
        return;
    }
    let call = call_line(app);
    let [body, calling, status] = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(call.is_some().into()),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    frame.render_widget(call.unwrap_or_default(), calling);
    let beside = body.width >= NARROW;
    let sidebar = beside || app.focus == Focus::Sidebar;
    let side = match (sidebar, beside) {
        (false, _) => 0,
        (true, true) => SIDEBAR,
        (true, false) => body.width,
    };
    let [left, main] =
        Layout::horizontal([Constraint::Length(side), Constraint::Min(0)]).areas(body);
    if sidebar {
        // A buddy leaves the channels at least twice its room.
        let tall = match app.den.shows() && left.height >= buddy::TALL * 3 {
            true => buddy::TALL,
            false => 0,
        };
        let [left, under] =
            Layout::vertical([Constraint::Min(1), Constraint::Length(tall)]).areas(left);
        draw_sidebar(app, frame, left);
        app.areas.sidebar = left;
        if tall > 0 {
            app.den.draw(frame, under);
        }
    }
    let over = match app.focus {
        Focus::Menu => Some(menu_area(body)),
        Focus::Switcher => Some(switcher_area(body)),
        _ => None,
    };
    if main.width > 0 {
        draw_channel(app, frame, main, over);
    }
    draw_status(app, frame, status);
    if app.focus == Focus::Switcher {
        draw_switcher(app, frame, body);
        app.areas.list = switcher_area(body);
    }
    if let Some(menu) = app.menus.last() {
        let colour = app.settings.colour();
        app.areas.list = draw_menu(menu, &mut app.pictures, colour, frame, body);
    }
}

/// Puts the pictures marked in `lines` over where they're drawn in `area`,
/// but for those under `over`, which would show through it.
fn draw_pictures(
    pictures: &Pictures,
    frame: &mut Frame<'_>,
    area: Rect,
    placed: Vec<Placed>,
    over: Option<Rect>,
) {
    for at in placed {
        let Some(picture) = pictures.by_id(at.id) else {
            continue;
        };
        let place = Rect {
            x: area.x + at.x,
            y: area.y + at.y,
            width: picture.columns,
            height: at.rows,
        };
        if area.intersection(place) == place && !over.is_some_and(|over| over.intersects(place)) {
            put(picture.sixels(at.top, at.rows), frame, place);
        }
    }
}

/// Puts sixels over `area`: the whole sequence goes out with its first
/// character, and the others are left alone.
fn put(sixels: Option<std::sync::Arc<str>>, frame: &mut Frame<'_>, area: Rect) {
    // The next character after a single one would be drawn without moving there.
    let Some(sixels) = sixels.filter(|_| area.width > 1 && area.height > 0) else {
        return;
    };
    let buffer = frame.buffer_mut();
    for at in area.positions() {
        if let Some(cell) = buffer.cell_mut(at) {
            cell.reset();
            cell.set_diff_option(CellDiffOption::Skip);
        }
    }
    // What was there goes first, or it would show through the clear parts.
    let blank = format!("\x1b[{}X", area.width);
    let down = area.height - 1;
    let mut symbol = vec![blank; area.height.into()].join("\x1b[B");
    if down > 0 {
        symbol += format!("\x1b[{down}A").as_str();
    }
    symbol.push_str(&sixels);
    if let Some(cell) = buffer.cell_mut(area.as_position()) {
        cell.set_symbol(&symbol);
        cell.set_diff_option(CellDiffOption::ForcedWidth(NonZeroU16::MIN));
    }
}

/// Draws a picture in the middle of `area`.
fn draw_centered(picture: &pictures::Picture, frame: &mut Frame<'_>, area: Rect) {
    let shown = area.centered(
        Constraint::Length(picture.columns),
        Constraint::Length(picture.rows),
    );
    match picture.sixels(0, shown.height) {
        Some(sixels) => put(Some(sixels), frame, shown),
        None => frame.render_widget(Paragraph::new(picture.lines()), shown),
    }
}

/// Someone's screen or camera, over everything.
fn draw_stage(app: &mut App, frame: &mut Frame<'_>) {
    let [area, status] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(frame.area());
    app.stage_size = pictures::bounds(area.width.into(), area.height.into());
    let stages = app.stages();
    let at = stages
        .iter()
        .position(|(stage, _)| Some(stage) == app.stage.as_ref());
    let name = at.map_or("", |at| &stages[at].1);
    // Under a menu there's only the menu: a frame would draw over it.
    if let Some(menu) = app.menus.last() {
        let colour = app.settings.colour();
        app.areas.list = draw_menu(menu, &mut app.pictures, colour, frame, area);
    } else if let Some(picture) = &app.frame {
        draw_centered(picture, frame, area);
    } else {
        let waiting = Line::from(format!("Waiting for {name}…")).dim();
        frame.render_widget(waiting.centered(), area);
    }
    let line = match &app.notice {
        Some(notice) => clean(notice).replace('\n', " "),
        None => {
            let count = format!("{}/{}", at.map_or(0, |at| at + 1), stages.len());
            let mute = if app.call.muted {
                "muted"
            } else {
                "microphone on"
            };
            format!("{name}  {count}  ←→ others  F2 {mute}  F4 leave the call  Esc back")
        }
    };
    frame.render_widget(Line::from(cut(&line, status.width.into())).dim(), status);
}

/// The call this account is in, that rings it, or that it can join.
fn call_line(app: &App) -> Option<Line<'static>> {
    let call = &app.call;
    if let Some(place) = app.ringing().filter(|place| !app.in_call(place)) {
        let text = format!(" ☎ {} is calling   F5 answer  F6 decline ", place.name);
        return Some(Line::from(text).black().on_green());
    }
    if !call.active() {
        let place = app.joinable()?;
        let people = match app.names_in(&place.id) {
            names if names.is_empty() || names == place.name => String::new(),
            names => format!(" with {names}"),
        };
        let text = format!(" ☎ Call going on in {}{people}   F5 join ", place.name);
        return Some(Line::from(text).black().on_cyan());
    }
    let phase = match call.phase {
        Phase::Joining => "joining…",
        Phase::Reconnecting => "reconnecting…",
        Phase::Leaving => "leaving…",
        _ if call.deafened => "deafened",
        _ if call.muted => "muted",
        _ => "microphone on",
    };
    let calling = match app.calling() {
        names if names.is_empty() => names,
        names => format!("  calling {names}…"),
    };
    let speaking = call.participants.iter().filter(|person| person.speaking);
    let speaking: Vec<_> = speaking.map(|person| clean(&person.user)).collect();
    let said = match speaking.is_empty() {
        true => String::new(),
        false => format!("  ◂ {}", speaking.join(", ")),
    };
    let name = clean(&call.name);
    let shown = app.shown_to_call();
    let watch = if app.stages().is_empty() {
        ""
    } else {
        "  F7 watch"
    };
    let mute = if call.muted { "unmute" } else { "mute" };
    let deafen = if call.deafened { "undeafen" } else { "deafen" };
    let line = format!(
        " ♪ {name}: {phase}{calling}{shown}{said}   F2 {mute}  F3 {deafen}  F4 leave{watch}  F8 share  F9 camera "
    );
    Some(match call.muted {
        true => Line::from(line).black().on_yellow(),
        false => Line::from(line).black().on_green(),
    })
}

fn draw_viewer(app: &mut App, frame: &mut Frame<'_>) {
    let [area, status] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(frame.area());
    let (viewed, at) = &app.viewer;
    let Some((address, name)) = viewed.get(*at) else {
        return;
    };
    let bounds = pictures::bounds(area.width.into(), area.height.into());
    let key = (address.clone(), bounds);
    let count = format!("{}/{}", at + 1, viewed.len());
    let line = format!(
        "{}  {count}  ←→ others  o open in browser  Esc back",
        clean(name)
    );
    match app.pictures.get(&key) {
        Some(picture) => draw_centered(picture, frame, area),
        None => frame.render_widget(Line::from("Loading…").dim().centered(), area),
    }
    frame.render_widget(Line::from(cut(&line, status.width.into())).dim(), status);
    app.pictures.want(key);
}

fn menu_area(area: Rect) -> Rect {
    area.centered(Constraint::Max(76), Constraint::Max(24))
}

/// Says where its list is.
fn draw_menu(
    menu: &Menu,
    pictures: &mut Pictures,
    colour: Color,
    frame: &mut Frame<'_>,
    area: Rect,
) -> Rect {
    /// A picture beside the list, in characters.
    const PICTURE: (u16, u16) = (32, 16);
    let whole = menu_area(area);
    frame.render_widget(Clear, whole);
    let beside = whole.width > PICTURE.0 * 2
        && whole.height > PICTURE.1 / 2
        && menu.shown().any(|item| item.picture.is_some());
    let [area, side] = Layout::horizontal([
        Constraint::Min(0),
        Constraint::Length(if beside { PICTURE.0 + 2 } else { 0 }),
    ])
    .areas(whole);
    if beside {
        let outline = block(None);
        let inner = outline.inner(side);
        frame.render_widget(outline, side);
        let picked = menu.shown().nth(menu.row);
        if let Some(address) = picked.and_then(|item| item.picture.clone()) {
            let rows = PICTURE.1.min(inner.height);
            let key = (address, pictures::bounds(PICTURE.0.into(), rows.into()));
            pictures.want(key.clone());
            match pictures.get(&key) {
                Some(picture) => draw_centered(picture, frame, inner),
                None => frame.render_widget(Line::from("Loading…").dim(), inner),
            }
        }
    }
    let limit = usize::from(area.width.saturating_sub(2));
    let rows = menu.shown().map(|item| {
        if item.pick == Pick::Nothing {
            return Line::from(cut(&item.label, limit)).dim();
        }
        let label = cut(&item.label, limit);
        let left = limit.saturating_sub(width(&label) + 2);
        let note = match item.note.is_empty() || left < 4 {
            true => String::new(),
            false => format!("  {}", cut(&item.note, left)),
        };
        let mut label = Span::from(label);
        if let Some(colour) = item.colour {
            label = label.fg(Color::from_u32(colour));
        }
        Line::from(vec![label, note.dim()])
    });
    let typed = match menu.page {
        Page::Ask(Ask::Token) => "•".repeat(menu.filter.text.chars().count()),
        _ => menu.filter.text.clone(),
    };
    let title = format!(" {}: {typed}▏", menu.title());
    let help = match menu.page {
        Page::Ask(_) => " Enter to go on, Esc to stop ",
        _ => " Type to narrow, Enter to pick, Esc back ",
    };
    let list = List::new(rows)
        .block(
            block(Some(colour))
                .title(cut(&title, limit))
                .title_bottom(help),
        )
        .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
    // The headings over what's picked show too, as nothing else reaches them.
    let above: Vec<_> = menu.shown().take(menu.row + 1).collect();
    if above.last().is_some_and(|item| item.pick != Pick::Nothing) {
        let headings = above.iter().rev().skip(1);
        let headings = headings.take_while(|item| item.pick == Pick::Nothing);
        let first = menu.row - headings.count();
        menu.top.set(menu.top.get().min(first));
    }
    draw_list(list, Some(menu.row), &menu.top, frame, area);
    area
}

fn marked(name: String, unread: bool, mentions: u64, limit: usize) -> Line<'static> {
    let count = match mentions {
        0 => String::new(),
        count => format!(" {count}"),
    };
    let name = cut(&name, limit.saturating_sub(width(&count)));
    let name = match unread || mentions > 0 {
        true => name.bold(),
        false => name.dim(),
    };
    Line::from(vec![name, count.red().bold()])
}

fn draw_sidebar(app: &App, frame: &mut Frame<'_>, area: Rect) {
    let limit = usize::from(area.width.saturating_sub(2));
    let arrow = |open: bool| if open { "▾" } else { "▸" };
    let rows = app.rows.iter().map(|row| match row {
        Row::Heading(name) => Line::from(cut(name, limit)).dim(),
        Row::Person(name) => Line::from(cut(&format!("      {name}"), limit)),
        Row::Friends(waiting) => marked("☺ Friends".into(), *waiting > 0, *waiting as u64, limit),
        Row::Folder {
            name,
            color,
            open,
            unread,
            mentions,
            ..
        } => {
            let mut line = marked(
                format!("{} ▣ {name}", arrow(*open)),
                *unread,
                *mentions,
                limit,
            );
            if let Some(color) = color {
                line = line.fg(Color::from_u32(*color));
            }
            line
        }
        Row::Server {
            name,
            foldered,
            open,
            unread,
            mentions,
            ..
        } => {
            let inside = if *foldered { "  " } else { "" };
            let name = format!("{inside}{} {name}", arrow(*open));
            marked(name, *unread, *mentions, limit)
        }
        Row::Place(place) => {
            let line = marked(
                format!("  {}", place.name),
                place.unread,
                place.mentions,
                limit,
            );
            match app.is_open(&place.id) {
                true => line.cyan(),
                false => line,
            }
        }
    });
    let list = List::new(rows)
        .block(block(app.focus_colour(app.focus == Focus::Sidebar)).title(" Accord "))
        .highlight_style(match app.focus {
            Focus::Sidebar => Style::new().add_modifier(Modifier::REVERSED),
            _ => Style::new(),
        });
    let row = (!app.wheeled).then_some(app.row);
    draw_list(list, row, &app.tops[0], frame, area);
}

/// Draws a list where it was scrolled to, moving it only when the picked row
/// would leave the screen.
fn draw_list(
    list: List<'_>,
    row: Option<usize>,
    top: &Cell<usize>,
    frame: &mut Frame<'_>,
    area: Rect,
) {
    let mut state = ListState::default()
        .with_selected(row)
        .with_offset(top.get());
    frame.render_stateful_widget(list, area, &mut state);
    top.set(state.offset());
}

fn block(focus: Option<Color>) -> Block<'static> {
    let border = match focus {
        Some(colour) => Style::new().fg(colour),
        None => Style::new().add_modifier(Modifier::DIM),
    };
    Block::bordered().border_style(border)
}

fn draw_channel(app: &mut App, frame: &mut Frame<'_>, area: Rect, over: Option<Rect>) {
    let Some(open) = app.open.clone() else {
        let welcome = "\nPick a channel with ↑ ↓ and Enter, or press Ctrl+K to find one.";
        frame.render_widget(Paragraph::new(welcome).centered().dim(), area);
        return;
    };
    let inner = usize::from(area.width.saturating_sub(2)).max(2);
    // Broken anywhere rather than at words, so what's before the cursor
    // breaks as the whole does.
    let typed = wrap(&app.input.text, inner, false);
    let before = wrap(&app.input.text[..app.input.cursor], inner, false);
    let (mut line, mut column) = (before.len() - 1, width(&before[before.len() - 1]));
    if column == inner {
        (line, column) = (line + 1, 0);
    }
    let shown = typed.len().max(line + 1).min(COMPOSER);
    let first = (line + 1).saturating_sub(shown);
    let [history, composer] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(shown as u16 + 2)]).areas(area);

    let hints = match app.focus == Focus::Composer && !matches!(app.mode, Mode::Edit(_)) {
        true => commands::hints(&app.input.text),
        false => Vec::new(),
    };
    let tall = (hints.len() + 2).min(HINTS + 2) as u16;
    // Over the messages, just above what's typed.
    let hinted = (!hints.is_empty() && history.height > tall).then(|| Rect {
        y: composer.y - tall,
        height: tall,
        ..history
    });
    let over = over.or(hinted);

    let height = usize::from(history.height.saturating_sub(1));
    let columns = usize::from(history.width.saturating_sub(1));
    app.view = (columns, height);
    let title = match open.server.as_str() {
        "" => open.name.clone(),
        server => format!("{server} {}", open.name),
    };
    let mut title = Line::from(cut(&title, columns).bold());
    if !app.call.active() && app.joinable().is_none() && app.callable().is_some() {
        title.push_span("   F5 call".dim());
    }
    if app.loading && !app.messages.is_empty() {
        title.push_span("   Loading older messages…".dim());
    }
    frame.render_widget(
        title,
        Rect {
            height: 1,
            ..history
        },
    );
    // From the newest up, only as far as the view reaches.
    let mut lines: Vec<Line<'_>> = Vec::new();
    let mut of: Vec<usize> = Vec::new();
    for at in (0..app.messages.len()).rev() {
        if lines.len() >= app.scroll + height {
            break;
        }
        let mut own = app.message_lines(at, columns);
        if app.selected.as_ref() == Some(&app.messages[at].id) {
            // Not the pictures, whose colours it would swap.
            let texts = own.iter_mut().filter(|line| !pictured(line));
            for line in texts {
                line.style = line.style.add_modifier(Modifier::REVERSED);
            }
        }
        let below = lines.len() + own.len() <= app.scroll;
        for file in &app.messages[at].attachments {
            if !below
                && !file.spoiler
                && let Some((key, _)) = pictures::place(file, columns.saturating_sub(4))
            {
                app.pictures.want(key);
            }
        }
        of.extend(own.iter().map(|_| at));
        lines.extend(own.into_iter().rev());
    }
    // A resize or a deletion can leave less than what was scrolled past.
    app.scroll = app.scroll.min(lines.len().saturating_sub(height));
    if app.scroll == 0 {
        app.below = 0;
    }
    if app.messages.is_empty() {
        let state = match app.loading {
            true => "Loading…",
            false => "No messages here yet.",
        };
        lines.push(Line::from(state).dim());
    }
    let visible: Vec<_> = lines.into_iter().skip(app.scroll).take(height).collect();
    let place = Rect {
        y: history.y + 1 + (height - visible.len()) as u16,
        height: visible.len() as u16,
        width: columns as u16,
        ..history
    };
    let mut visible: Vec<_> = visible.into_iter().rev().collect();
    let of = of.into_iter().skip(app.scroll).take(height);
    app.areas.lines = of.collect();
    app.areas.lines.reverse();
    app.areas.messages = place;
    app.areas.composer = composer;
    let placed = pictures::placed(&mut visible);
    frame.render_widget(Paragraph::new(visible), place);
    draw_pictures(&app.pictures, frame, place, placed, over);

    if let Some(area) = hinted {
        let limit = usize::from(area.width.saturating_sub(2));
        let rows = hints.into_iter().take(HINTS).map(|(name, does)| {
            let does = cut(does, limit.saturating_sub(width(&name) + 2));
            Line::from(vec![name.bold(), "  ".into(), does.dim()])
        });
        let help = block(None).title_bottom(" Tab lists all, with apps' ");
        frame.render_widget(Clear, area);
        frame.render_widget(Paragraph::new(rows.collect::<Vec<_>>()).block(help), area);
    }

    let label = match &app.mode {
        Mode::Edit(_) => "Editing a message, Esc to stop".to_owned(),
        Mode::Reply { author, .. } => format!("Reply to {author}, Esc to stop"),
        Mode::New if open.read_only => "Read only".to_owned(),
        Mode::New => format!("Message {}", open.name),
    };
    let focused = app.focus == Focus::Composer;
    let typed = typed.into_iter().skip(first).take(shown).map(Line::from);
    let down = match (app.scroll, app.below) {
        (0, _) => String::new(),
        (_, 0) => " ↓ Esc to the newest ".into(),
        (_, below) => format!(" ↓ {below} new, Esc to them "),
    };
    let room = inner.saturating_sub(width(&down) + 2);
    let mut border = block(app.focus_colour(focused)).title(format!(" {} ", cut(&label, room)));
    if room > 0 {
        border = border.title(Line::from(down).cyan().right_aligned());
    }
    let account = app.snapshot.account.as_ref();
    let most = message_limit(account.map_or(0, |account| account.premium_type));
    let long = app.input.text.chars().count();
    if long + NEAR > most {
        let count = Line::from(format!(" {long}/{most} ")).right_aligned();
        border = border.title_bottom(match long > most {
            true => count.red().bold(),
            false => count.yellow(),
        });
    }
    if !app.files.is_empty() {
        let names: Vec<_> = app.files.iter().map(|file| &*file.name).collect();
        let names = format!("With {}, Backspace takes one off", names.join(", "));
        border = border.title_bottom(format!(" {} ", cut(&names, inner.saturating_sub(16))));
    }
    let widget = Paragraph::new(typed.collect::<Vec<_>>()).block(border);
    frame.render_widget(widget, composer);
    if focused {
        let x = composer.x + 1 + column as u16;
        frame.set_cursor_position((x, composer.y + 1 + (line - first) as u16));
    }
}

fn draw_status(app: &App, frame: &mut Frame<'_>, area: Rect) {
    let limit = usize::from(area.width);
    let notice = |text: &str| Line::from(cut(text, limit)).yellow();
    let line = match &app.snapshot.status {
        Status::Stopped { reason, relink } => {
            let help = if *relink { " Quit and run accord-tui --link." } else { "" };
            notice(&format!("{reason}{help}")).red()
        }
        _ if app.waiting => notice("Asking Discord…"),
        _ if app.notice.is_some() => notice(app.notice.as_deref().unwrap_or_default()),
        _ if app.captcha.is_some() => notice(&format!(
            "Discord wants a captcha solved in your browser: {}",
            app.captcha.as_deref().unwrap_or_default()
        )),
        Status::Offline(reason) => notice(&format!("Offline, trying again: {reason}")),
        Status::Connecting => notice("Connecting…"),
        Status::Online if !app.typing.is_empty() && app.focus != Focus::Messages => {
            let names: Vec<_> = app.typing.iter().map(|(name, _)| name.as_str()).collect();
            Line::from(cut(&format!("{} typing…", names.join(", ")), limit)).dim()
        }
        Status::Online => Line::from(cut(
            match app.focus {
                Focus::Sidebar => "↑↓ move  Enter open  ←→ fold  Ctrl+K find  Ctrl+N unread  Ctrl+P commands  Tab write",
                Focus::Composer => {
                    "Enter send  Alt+Enter new line  ↑ messages  / commands  Ctrl+K find  F1 menu  Tab complete, or channels"
                }
                Focus::Messages => "↑↓ pick  Enter everything  r reply  c copy  a react  v pictures  s save  o open  e edit  d delete  Esc back",
                Focus::Switcher | Focus::Menu | Focus::Viewer | Focus::Stage => {
                    "Type to narrow  ↑↓ pick  Enter open  Esc back"
                }
            },
            limit,
        ))
        .dim(),
    };
    frame.render_widget(line, area);
}

fn switcher_area(area: Rect) -> Rect {
    area.centered(Constraint::Max(60), Constraint::Max(16))
}

fn draw_switcher(app: &App, frame: &mut Frame<'_>, area: Rect) {
    let area = switcher_area(area);
    let limit = usize::from(area.width.saturating_sub(2));
    let rows = app.found().into_iter().map(|place| {
        let name = match place.server.as_str() {
            "" => place.name,
            server => format!("{}  {server}", place.name),
        };
        marked(name, place.unread, place.mentions, limit)
    });
    let title = format!(
        " Find: {}▏",
        cut(&app.switcher.text, limit.saturating_sub(9))
    );
    let list = List::new(rows)
        .block(block(app.focus_colour(true)).title(title))
        .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
    frame.render_widget(Clear, area);
    draw_list(list, Some(app.switcher_row), &app.tops[1], frame, area);
}

fn local(message: &Message) -> DateTime<Local> {
    DateTime::from_timestamp(message.timestamp() as i64, 0)
        .unwrap_or_default()
        .with_timezone(&Local)
}

impl App {
    fn focus_colour(&self, focused: bool) -> Option<Color> {
        focused.then(|| self.settings.colour())
    }

    fn blocked(&self, author: &str) -> bool {
        let blocked = self.snapshot.blocked.iter().chain(&*self.snapshot.ignored);
        blocked.into_iter().any(|id| id == author)
    }

    /// The message at `at` as it's drawn, under the one before it.
    pub fn message_lines(&self, at: usize, columns: usize) -> Vec<Line<'static>> {
        let message = &self.messages[at];
        let earlier = at.checked_sub(1).map(|at| &self.messages[at]);
        let mut lines = Vec::new();
        let time = local(message);
        let new_day =
            earlier.is_none_or(|earlier| local(earlier).date_naive() != time.date_naive());
        if new_day {
            let day = format!("── {} ", time.format("%A %-d %B %Y"));
            let rest = columns.saturating_sub(width(&day));
            lines.push(Line::from(cut(&format!("{day}{}", "─".repeat(rest)), columns)).dim());
        }
        let new = self.first_new(at);
        if new {
            let rest = "─".repeat(columns.saturating_sub(7));
            lines.push(Line::from(cut(&format!("── New {rest}"), columns)).red());
        }
        if self.blocked(&message.author_id) {
            lines.push(Line::from("  Message from someone you blocked or ignore").dim());
            return lines;
        }
        let reveal = self.selected.as_ref() == Some(&message.id);
        let noted = self.noted.get(&crate::plugins::message_id(&message.id));
        let noted = noted.map_or(&[][..], Vec::as_slice);
        if let Some(by) = noted.iter().find(|noted| noted.hide.row && !reveal) {
            let by = self.plugin_name(&by.plugin);
            lines.push(Line::from(format!("  Hidden by {by}")).dim());
            return lines;
        }
        let author = self.author(message);
        let server = self.open.as_ref().and_then(|open| self.server(&open.guild));
        let names = self.snapshot.names.read();
        let render = |content: &str| clean(&names.render(server.map(|server| &**server), content));
        let marks = server.map(|server| &*server.marks);
        let me = self.snapshot.user_id.as_deref().unwrap_or_default();
        // What names this account has a bar beside it.
        let gutter = match message.names_me(me, marks) {
            true => "▌ ".yellow(),
            false => Span::raw("  "),
        };
        let clock = time.format(self.settings.clock()).to_string();
        if let Some(system) = &message.system {
            let text = format!("→ {author} {} {clock}", render(system));
            lines.extend(
                wrap(&text, columns, true)
                    .into_iter()
                    .map(|line| Line::from(line).dim()),
            );
            return lines;
        }
        let together = !new_day
            && !new
            && message.reply.is_none()
            && earlier.is_some_and(|earlier| {
                earlier.author_id == message.author_id
                    && earlier.author == message.author
                    && earlier.system.is_none()
                    && message.timestamp().saturating_sub(earlier.timestamp()) < TOGETHER
            });
        if let Some(reply) = &message.reply {
            let quote = match reply {
                Reply::Message { author_id, .. } if self.blocked(author_id) => {
                    "someone you blocked or ignore".to_owned()
                }
                Reply::Message {
                    author,
                    content,
                    has_image,
                    ..
                } => {
                    let image = if *has_image { " [image]" } else { "" };
                    format!("{author}: {}{image}", render(content))
                }
                Reply::Deleted => "a deleted message".to_owned(),
                Reply::Unknown { .. } => "a message".to_owned(),
            };
            lines.push(Line::from(cut(&format!("╭ {quote}"), columns)).dim());
        }
        if !together {
            let id = message.author_id.parse::<u64>().unwrap_or_default();
            // The first 22 bits aren't the time, and vary little.
            let color = AUTHORS[(id >> 22) as usize % AUTHORS.len()];
            let mut header = vec![Span::from(cut(&author, columns)).fg(color).bold()];
            if message.bot {
                header.push(" bot".dim());
            }
            header.push(format!(" {clock}").dim());
            lines.push(Line::from(header));
        }
        let inner = columns.saturating_sub(2).max(2);
        let mut body = Vec::new();
        let (plain, faint) = (Style::new(), Style::new().add_modifier(Modifier::DIM));
        let one = |text: String, style: Style| Line::styled(cut(&text, inner), style);
        if let Some(used) = &message.interaction {
            let what = used.name.as_deref().map(|name| format!(" used /{name}"));
            let text = format!("{}{}", used.user, what.unwrap_or_default());
            body.push(one(text, faint));
        }
        if message.forwarded {
            body.push(one("↱ Forwarded".into(), faint));
        }
        if message.loading {
            body.push(one("Thinking…".into(), faint));
        }
        let content = message.left_out.as_ref().unwrap_or(&message.content);
        if !content.is_empty() {
            body.extend(rich::markdown(&render(content), plain, inner, reveal));
            if message.edited
                && let Some(last) = body.last_mut()
            {
                match last.width() + 9 <= inner {
                    true => last.push_span(" (edited)".dim()),
                    false => body.push(Line::from("(edited)").dim()),
                }
            }
        }
        if let Some(poll) = &message.poll {
            body.extend(poll_lines(poll, inner));
        }
        let shown = |wanted: &dyn Fn(Shown) -> bool, limit: usize| {
            let files = message.attachments.iter().filter(|file| wanted(file.shown));
            let lines = files.flat_map(|file| self.file_lines(file, limit, reveal));
            lines.collect::<Vec<_>>()
        };
        for (at, embed) in message.embeds.iter().enumerate() {
            body.extend(embed_lines(embed, inner, reveal, &render, |limit| {
                shown(
                    &|place| {
                        matches!(place, Shown::Embed(of) | Shown::Thumbnail(of) | Shown::Poster(of) if of == at)
                    },
                    limit,
                )
            }));
        }
        body.extend(shown(
            &|place| matches!(place, Shown::Message | Shown::Sticker),
            inner,
        ));
        for card in &message.components {
            body.extend(card_lines(card, inner, reveal, &render, |slot, limit| {
                shown(&|place| place == Shown::Component(slot), limit)
            }));
        }
        if let Some(voice) = &message.voice {
            body.push(one(voice_line(voice, inner), Style::new().fg(Color::Blue)));
        }
        if let Some(thread) = message.thread.as_ref().filter(|_| message.system.is_none()) {
            let text = format!("↳ {} ({} messages)", thread.name, thread.messages);
            body.push(one(text, Style::new().fg(Color::Cyan)));
        }
        if !message.reactions.is_empty() {
            let pieces: Vec<_> = message
                .reactions
                .iter()
                .map(|reaction| {
                    let text = format!("{} {}   ", clean(&reaction.key), reaction.count);
                    (text, if reaction.me { plain.cyan() } else { faint })
                })
                .collect();
            body.extend(rich::wrap(&pieces, inner));
        }
        for noted in noted {
            let texts = noted.tree.iter();
            let texts = texts.flat_map(|tree| crate::plugins::texts(&tree.rows));
            body.extend(texts.map(|text| one(format!("✦ {}", clean(&text)), faint)));
        }
        if message.ephemeral {
            body.push(one("Only you can see this.".into(), faint));
        }
        lines.extend(body.into_iter().map(|mut line| {
            line.spans.insert(0, gutter.clone());
            line
        }));
        lines
    }

    /// A file's picture, or its name while there is none.
    fn file_lines(
        &self,
        file: &yapfast_discord::message::Attachment,
        limit: usize,
        reveal: bool,
    ) -> Vec<Line<'static>> {
        let kind = match file {
            file if file.video_url.is_some() => "video",
            file if file.image => "image",
            file if file.audio => "audio",
            _ => "file",
        };
        let covered = file.spoiler && !reveal;
        let spoiler = if file.spoiler { ", spoiler" } else { "" };
        let size = file.size.map(|size| format!(" {} KB", size.div_ceil(1024)));
        let label = format!(
            "[{kind}{spoiler}] {}{}",
            file.name,
            size.unwrap_or_default()
        );
        let label = Line::from(cut(&label, limit)).blue();
        // Those of an embed go without a name, as they have none of their own.
        let named = !matches!(file.shown, Shown::Sticker) && !file.from_embed;
        let Some((key, height)) = pictures::place(file, limit.saturating_sub(2)) else {
            return vec![label];
        };
        if covered || self.pictures.hidden {
            return vec![label];
        }
        let Some(picture) = self.pictures.get(&key) else {
            let mut lines = vec![label];
            lines.resize(
                height.max(1) + usize::from(named && height > 1),
                Line::default(),
            );
            return lines;
        };
        let mut lines = picture.lines();
        if height > 1 {
            lines.resize(height, Line::default());
        }
        let moves = file.video_url.is_some() || file.animated;
        if named || moves {
            let more = if moves {
                " ▶ o plays it in your browser"
            } else {
                ""
            };
            lines.push(Line::from(cut(&format!("{}{more}", clean(&file.name)), limit)).dim());
        }
        lines
    }
}

fn poll_lines(poll: &Poll, limit: usize) -> Vec<Line<'static>> {
    let mut lines = rich::wrap(&[(clean(&poll.question), Style::new().bold())], limit);
    let votes: usize = poll.answers.iter().map(|answer| answer.votes).sum();
    let bar = 20.min(limit / 3);
    for answer in &poll.answers {
        let filled = (answer.votes * bar).checked_div(votes).unwrap_or(0);
        let share = (answer.votes * 100).checked_div(votes).unwrap_or(0);
        let mark = if answer.me { "✓" } else { " " };
        let emoji = answer.emoji.as_ref().map(|(key, _)| format!("{key} "));
        let text = format!("{}{}", emoji.unwrap_or_default(), answer.text);
        lines.push(Line::from(vec![
            format!("{mark} {}", "█".repeat(filled)).cyan(),
            "░".repeat(bar - filled).dim(),
            format!(" {share:>3}% ").dim(),
            cut(&text, limit.saturating_sub(bar + 8)).into(),
        ]));
    }
    let state = if poll.finalized {
        "closed"
    } else {
        "Enter to vote"
    };
    lines.push(Line::from(cut(&format!("{votes} votes, {state}"), limit)).dim());
    lines
}

fn voice_line(voice: &yapfast_discord::message::VoiceMessage, limit: usize) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let points = 32.min(limit / 2).max(1);
    let wave = voice
        .waveform
        .chunks(voice.waveform.len().div_ceil(points).max(1));
    let wave = wave.map(|part| BARS[usize::from(part.iter().copied().max().unwrap_or(0)) / 32]);
    let seconds = voice.duration_ms / 1000;
    let wave: String = wave.collect();
    format!("▶ {wave} {}:{:02}  o plays it", seconds / 60, seconds % 60)
}

/// Puts a bar of `color` before `lines`, as Discord frames embeds.
fn framed(lines: Vec<Line<'static>>, color: Option<u32>) -> impl Iterator<Item = Line<'static>> {
    let color = color.map_or(Color::DarkGray, Color::from_u32);
    lines.into_iter().map(move |mut line| {
        line.spans
            .insert(0, Span::styled("▎ ", Style::new().fg(color)));
        line
    })
}

fn embed_lines(
    embed: &Embed,
    limit: usize,
    reveal: bool,
    render: &dyn Fn(&str) -> String,
    pictures: impl Fn(usize) -> Vec<Line<'static>>,
) -> impl Iterator<Item = Line<'static>> {
    let inner = limit.saturating_sub(2).max(2);
    let plain = Style::new();
    let mut lines = Vec::new();
    let mut part = |text: &Option<String>, style: Style| {
        if let Some(text) = text {
            lines.extend(rich::markdown(&render(text), style, inner, reveal));
        }
    };
    part(&embed.provider, plain.dim());
    part(&embed.author, plain.bold());
    let title = match embed.url {
        Some(_) => plain.bold().blue(),
        None => plain.bold(),
    };
    part(&embed.title, title);
    part(&embed.description, plain);
    // Those that may stand side by side do, three to a row.
    for fields in embed
        .fields
        .chunk_by(|one, other| one.inline && other.inline)
    {
        let across = if inner >= 45 { 3 } else { 1 };
        for row in fields.chunks(across) {
            let column = inner / row.len();
            let cells: Vec<Vec<Line<'_>>> = row
                .iter()
                .map(|field| {
                    let within = column.saturating_sub(usize::from(row.len() > 1) * 2);
                    let mut cell =
                        rich::markdown(&render(&field.name), plain.bold(), within, reveal);
                    cell.extend(rich::markdown(&render(&field.value), plain, within, reveal));
                    cell
                })
                .collect();
            for at in 0..cells.iter().map(Vec::len).max().unwrap_or(0) {
                let mut line = Line::default();
                for (index, cell) in cells.iter().enumerate() {
                    let gap = (index * column).saturating_sub(line.width());
                    line.push_span(" ".repeat(gap));
                    line.spans
                        .extend(cell.get(at).cloned().unwrap_or_default().spans);
                }
                lines.push(line);
            }
        }
    }
    lines.extend(pictures(inner));
    if let Some(footer) = &embed.footer {
        lines.extend(rich::wrap(&[(render(footer), plain.dim())], inner));
    }
    framed(lines, embed.color)
}

fn button(button: &components::Button) -> Span<'static> {
    let label = format!("[ {} ]", crate::text::button(button));
    match button.style {
        _ if button.disabled => label.dim(),
        components::Style::Primary => label.blue().bold(),
        components::Style::Success => label.green().bold(),
        components::Style::Danger => label.red().bold(),
        components::Style::Link => label.blue().underlined(),
        components::Style::Premium => label.magenta().bold(),
        components::Style::Secondary => label.bold(),
    }
}

fn card_lines(
    card: &Card,
    limit: usize,
    reveal: bool,
    render: &dyn Fn(&str) -> String,
    media: impl Fn(usize, usize) -> Vec<Line<'static>>,
) -> Vec<Line<'static>> {
    let inner = limit.saturating_sub(if card.framed { 2 } else { 0 }).max(2);
    let reveal = reveal || !card.spoiler;
    if !reveal {
        return vec![Line::from(cut("[spoiler] ↑ to pick it and see", limit)).dim()];
    }
    let mut lines = Vec::new();
    for row in &card.rows {
        match row {
            components::Row::Text { text, beside } => {
                lines.extend(rich::markdown(&render(text), Style::new(), inner, reveal));
                match beside {
                    Some(Beside::Thumbnail(slot)) => lines.extend(media(*slot, inner)),
                    Some(Beside::Button(beside)) => lines.push(button(beside).into()),
                    None => {}
                }
            }
            components::Row::Media(slot) => lines.extend(media(*slot, inner)),
            components::Row::Separator { divider, .. } => {
                let line = if *divider {
                    "─".repeat(inner)
                } else {
                    String::new()
                };
                lines.push(Line::from(line).dim());
            }
            components::Row::Buttons(buttons) => {
                let mut line = Line::default();
                for one in buttons {
                    let label = button(one);
                    if line.width() > 0 && line.width() + label.width() > inner {
                        lines.push(std::mem::take(&mut line));
                    }
                    line.push_span(label);
                    line.push_span(" ");
                }
                lines.push(line);
            }
            components::Row::Select { text, .. } => {
                let text = cut(text, inner.saturating_sub(6));
                lines.push(Line::from(format!("[ {text} ▾ ]")).bold());
            }
            components::Row::Unknown => {
                lines.push(Line::from(cut("[something Accord can't show]", inner)).dim());
            }
        }
    }
    match card.framed {
        true => framed(lines, card.color).collect(),
        false => lines,
    }
}
