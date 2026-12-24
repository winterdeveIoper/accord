//! The accounts linked on this device: switching between them, linking one
//! more by QR code, and logging out.

use std::time::Duration;

use anyhow::Result;
use ratatui::{
    Frame,
    style::{Color, Stylize},
    text::Line,
    widgets::Paragraph,
};
use tokio::sync::mpsc::UnboundedSender;
use yapfast_discord::{
    remote_auth::{self, Step, Stopped},
    service::LinkedSession,
    token::{self, Linked},
};

use crate::{
    app::{Action, App},
    client::Done,
    menu::{Ask, Item, Page, Pick},
    text::clean,
};

/// How far linking another account is, shown over everything.
#[derive(Debug, PartialEq, Eq)]
pub enum Linking {
    Starting,
    /// A pasted token is being tried.
    Checking,
    /// The address the code is of.
    Code(String),
    /// By whom.
    Scanned(String),
    Captcha(String),
}

/// What an account goes by, which is empty until it has connected once.
pub fn name(account: &Linked) -> String {
    let names = [&account.name, &account.username, &account.id];
    let name = names.into_iter().find(|name| !name.is_empty());
    clean(name.map_or("", |name| name))
}

impl App {
    /// Reads which accounts are linked, still on the same one.
    pub fn list_accounts(&mut self) {
        if let Ok(listing) = token::listing() {
            self.accounts.accounts = listing.accounts;
        }
    }

    pub fn account_items(&self) -> Vec<Item> {
        let active = self.accounts.active.as_ref();
        let mut items = Vec::new();
        for account in &self.accounts.accounts {
            let here = active == Some(&account.id);
            let (action, note) = match (here, account.needs_login) {
                (true, _) => (Action::Nothing, "you're on this one"),
                (_, true) => (Action::LinkAccount, "its login ended: link it again"),
                _ => (Action::Account(account.id.clone()), &*account.username),
            };
            let mark = if here { "●" } else { "○" };
            let label = format!("{mark} {}", name(account));
            items.push(Item::new(label, note, Pick::Do(action)));
        }
        let link = Pick::Do(Action::LinkAccount);
        items.push(Item::new("+ Link another account…", "by QR code", link));
        let token = Pick::Show(Page::Ask(Ask::Token));
        items.push(Item::new("+ Paste a token…", "without a phone", token));
        let mut accounts = self.accounts.accounts.iter();
        if let Some(account) = accounts.find(|account| active == Some(&account.id)) {
            let what = format!("Log out of {}", name(account));
            let page = Page::Sure(what.clone(), Box::new(Action::LogOut));
            items.push(Item::new(format!("{what}…"), "", Pick::Show(page)));
        }
        items
    }

    /// The linked account that's asked for, by id, name or username.
    pub fn account_called(&self, wanted: &str) -> Option<&Linked> {
        let mut accounts = self.accounts.accounts.iter();
        accounts.find(|account| {
            let names = [&account.id, &account.username, &account.name];
            names.iter().any(|name| name.eq_ignore_ascii_case(wanted))
        })
    }
}

/// Links the account the token `pasted` is of, or one by QR code, telling
/// `done` how far it is, until it ends or is aborted.
pub async fn link(done: UnboundedSender<Done>, pasted: Option<String>) {
    let result = async {
        token::check()?;
        if let Some(pasted) = pasted {
            return LinkedSession::confirm_pasted(&pasted).await;
        }
        loop {
            let step = |step| {
                let step = match step {
                    Step::Code(address) => Linking::Code(address),
                    Step::Scanned { name, .. } => Linking::Scanned(name),
                    Step::Captcha(page) => Linking::Captcha(page),
                };
                let _ = done.send(Done::Linking(step));
            };
            match remote_auth::link(step).await {
                Err(error) if error.downcast_ref() == Some(&Stopped::Expired) => {
                    // A new code shows in place of the old one.
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                login => return LinkedSession::confirm_qr(login?).await,
            }
        }
    };
    let result: Result<LinkedSession> = result.await;
    let _ = done.send(Done::Linked(result.map(Box::new)));
}

pub fn draw(linking: &Linking, frame: &mut Frame<'_>) {
    let mut lines = Vec::new();
    let mut say = |text: String| lines.push(Line::from(text));
    let area = frame.area();
    match linking {
        Linking::Starting => say("Getting a code…".into()),
        Linking::Checking => say("Connecting to Discord…".into()),
        Linking::Code(address) => match crate::qr(address) {
            Ok(rows) if rows.len() + 2 > area.height.into() => {
                say("Make this window taller to show the QR code.".into());
            }
            Ok(rows) => {
                say("On your phone: Discord > Settings > Scan QR Code".into());
                // Dark on light whatever the terminal's colours, as phones
                // read those best.
                let rows = rows.into_iter().map(|row| {
                    let row = row.fg(Color::Rgb(0, 0, 0)).bg(Color::Rgb(255, 255, 255));
                    Line::from(row)
                });
                lines.extend(rows);
            }
            Err(error) => say(format!("Could not draw the QR code: {error}")),
        },
        Linking::Scanned(name) => say(format!("Hi {}! Confirm on your phone.", clean(name))),
        Linking::Captcha(page) => say(format!("Discord wants a captcha solved first: {page}")),
    }
    lines.push("Esc stops. Your other accounts stay linked.".dim().into());
    let tall = lines.len() as u16;
    let area = ratatui::layout::Rect {
        y: area.y + area.height.saturating_sub(tall) / 2,
        height: tall.min(area.height),
        ..area
    };
    frame.render_widget(Paragraph::new(lines).centered(), area);
}
