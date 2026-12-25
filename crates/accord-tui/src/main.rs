//! Accord in a terminal: Discord's text channels and DMs on the same service,
//! login and encrypted cache as the window. See docs/terminal.md.

mod accounts;
mod app;
mod buddy;
mod client;
mod commands;
mod files;
mod form;
mod menu;
mod mouse;
mod pictures;
mod plugins;
mod rich;
mod server;
mod settings;
mod sixel;
mod slash;
mod stage;
mod text;
mod ui;

use std::time::Duration;

use anyhow::{Context, Result, bail};
use ratatui::crossterm::{
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, Event, KeyCode,
        KeyModifiers,
    },
    execute,
    terminal::{disable_raw_mode, enable_raw_mode},
};
use tokio::sync::mpsc;
use yapfast_discord::{
    api::Api,
    remote_auth::{self, Step, Stopped},
    service::{Discord, LinkedSession},
    token,
};

const HELP: &str = "Accord in a terminal.

Usage: accord-tui [--data-dir PATH] [--link | --unlink | --help]

  --link           link a Discord account by QR code or token, and use it
  --unlink         sign this device out and forget its login and cached files
  --data-dir PATH  keep files somewhere else

It shares its login with the Accord app.";

fn main() -> Result<()> {
    // Screens are shared and watched in a process of their own, which is this
    // program again; it starts nothing else.
    if std::env::args().nth(1).as_deref() == Some(yapfast_core::stream_worker::ARGUMENT) {
        return yapfast_core::stream_worker::run();
    }
    // SAFETY: nothing else runs yet. Neither the scan of running programs for
    // games nor the Rich Presence socket has a place in a terminal.
    unsafe {
        std::env::set_var("YAPFAST_DISCORD_GAME_DETECTION", "0");
        std::env::set_var("YAPFAST_DISCORD_RPC", "0");
    }
    let mut root = yapfast_core::default_directory().ok();
    let (mut link, mut unlink) = (false, false);
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--link") => link = true,
            Some("--unlink") => unlink = true,
            Some("--data-dir") => {
                root = Some(
                    arguments
                        .next()
                        .context("--data-dir needs a folder")?
                        .into(),
                );
            }
            Some("--help" | "-h") => {
                println!("{HELP}");
                return Ok(());
            }
            _ => bail!("unknown argument; run accord-tui --help"),
        }
    }
    // The classic console, which Windows 10 opens, prints colours as text until
    // it's asked not to.
    #[cfg(windows)]
    ratatui::crossterm::ansi_support::supports_ansi();
    let root = root.context("could not find an application data folder; pass --data-dir")?;
    yapfast_core::keep_discord_files(&root);
    yapfast_core::init_tls()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let result = runtime.block_on(async {
        if unlink {
            return unlink_account().await;
        }
        let discord = match token::load() {
            Ok(token) if !link => Discord::start(token)?,
            Err(error) if !error.is::<token::NotLinked>() => return Err(error),
            _ => link_account().await?,
        };
        in_terminal(discord, root).await?;
        if token::load().is_err_and(|error| error.is::<token::NotLinked>()) {
            println!("You're logged out. accord-tui links an account again.");
        }
        Ok(())
    });
    // Files being written get a moment; a stuck name lookup doesn't hold the exit.
    runtime.shutdown_timeout(Duration::from_secs(1));
    result
}

async fn in_terminal(discord: Discord, root: std::path::PathBuf) -> Result<()> {
    // With NO_COLOR set, crossterm writes each colour as a full reset, which
    // takes the picked row's highlight with it.
    ratatui::crossterm::style::force_color_output(true);
    let mut terminal = ratatui::try_init()?;
    sixel::detect();
    let _ = execute!(std::io::stdout(), EnableBracketedPaste);
    let (sender, input) = mpsc::unbounded_channel();
    std::thread::spawn(move || read_input(&sender));
    let result = client::run(&mut terminal, discord, input, root).await;
    // Apart, as Windows has no code for the first.
    let _ = execute!(std::io::stdout(), DisableBracketedPaste);
    let _ = execute!(std::io::stdout(), DisableMouseCapture);
    ratatui::restore();
    result
}

/// Reads the terminal until it or the client goes.
fn read_input(sender: &mpsc::UnboundedSender<Event>) {
    /// Longer than the keys of a paste are apart, and shorter than those of
    /// anyone typing.
    const APART: Duration = Duration::from_millis(5);
    while let Ok(first) = event::read() {
        let next = || match event::poll(APART) {
            Ok(true) => event::read().ok(),
            _ => None,
        };
        for input in gather(first, next) {
            if sender.send(input).is_err() {
                return;
            }
        }
    }
}

/// `first` and the keys right behind it. Windows' consoles report a paste, or
/// a file dropped on them, as typed keys, which become one paste again here.
fn gather(first: Event, mut next: impl FnMut() -> Option<Event>) -> Vec<Event> {
    /// Fewer keys than this could be a person's, pressed together.
    const PASTE: usize = 8;
    /// What terminals put around a paste, which those consoles report too.
    const MARKS: [&str; 2] = ["\x1b[200~", "\x1b[201~"];
    let mut text = String::new();
    let mut keys = Vec::new();
    let mut coming = Some(first);
    let mut after = None;
    while let Some(event) = coming {
        let released =
            matches!(&event, Event::Key(key) if key.kind == event::KeyEventKind::Release);
        match typed(&event) {
            Some(c) => {
                text.push(c);
                keys.push(event);
            }
            None if released => {}
            None if matches!(&event, Event::Mouse(mouse) if mouse::idle(mouse.kind)) => {
                // Between the keys of a paste it splits nothing, but a hand
                // on the mouse holds up no key.
                if keys.len() < 2 {
                    break;
                }
            }
            None => {
                after = Some(event);
                break;
            }
        }
        coming = next();
    }
    let marked = MARKS.iter().any(|mark| text.contains(mark));
    for mark in MARKS {
        text = text.replace(mark, "");
    }
    let mut events = if marked || (keys.len() >= PASTE && !text.contains('\x1b')) {
        vec![Event::Paste(text)]
    } else {
        // An Enter with more behind it is a line break in a short paste, which
        // must not send half of it.
        let last = keys.len().saturating_sub(1);
        let enter = |event: &Event| matches!(event, Event::Key(key) if key.code == KeyCode::Enter);
        let keys = keys.into_iter().enumerate();
        keys.map(|(at, event)| match at < last && enter(&event) {
            true => Event::Paste("\n".into()),
            false => event,
        })
        .collect()
    };
    events.extend(after);
    events
}

/// The character a pressed key types.
fn typed(event: &Event) -> Option<char> {
    let Event::Key(key) = event else {
        return None;
    };
    // AltGr comes as Ctrl and Alt together, and types.
    let held = |modifier| key.modifiers.contains(modifier);
    if key.kind == event::KeyEventKind::Release
        || held(KeyModifiers::CONTROL) != held(KeyModifiers::ALT)
    {
        return None;
    }
    match key.code {
        KeyCode::Char(c) => Some(c),
        KeyCode::Enter => Some('\n'),
        KeyCode::Tab => Some('\t'),
        KeyCode::Esc => Some('\x1b'),
        _ => None,
    }
}

async fn link_account() -> Result<Discord> {
    token::check()?;
    println!(
        "Accord isn't made or endorsed by Discord, whose terms forbid third-party clients.\n\
         It could cost you your account. Press Ctrl+C now if that worries you.\n"
    );
    loop {
        println!(
            "Press Enter for a QR code to scan with Discord on your phone, which is safer.\n\
             No phone? Type t and press Enter to paste your account's token instead."
        );
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        match answer.trim() {
            "" => return link_by_code().await,
            "t" | "T" => {}
            _ => continue,
        }
        println!(
            "\nAnyone with your token can use your account: paste only your own, only here, and\n\
             never send it to anyone. Logging out of the app it's from ends it here too.\n\
             Paste it and press Enter. It shows as dots, and Esc goes back."
        );
        let Some(pasted) = read_token()? else {
            continue;
        };
        println!("Connecting to Discord…");
        match LinkedSession::confirm_pasted(&pasted).await {
            Ok(session) => return Ok(session.start()),
            Err(error) => println!("Not linked: {error}\n"),
        }
    }
}

/// Reads a token without showing it, or nothing if it's given up.
fn read_token() -> Result<Option<String>> {
    use std::io::Write;
    enable_raw_mode()?;
    let _ = execute!(std::io::stdout(), EnableBracketedPaste);
    let mut token = String::new();
    let read = loop {
        let typed = match event::read() {
            Ok(Event::Paste(text)) => text,
            Ok(Event::Key(key)) if key.kind != event::KeyEventKind::Release => match key.code {
                KeyCode::Enter if !token.is_empty() => break Ok(Some(token)),
                KeyCode::Esc => break Ok(None),
                KeyCode::Char('c') if key.modifiers == KeyModifiers::CONTROL => {
                    break Err(anyhow::anyhow!("stopped"));
                }
                // The classic console doesn't always paste by itself.
                KeyCode::Char('v') if key.modifiers == KeyModifiers::CONTROL => {
                    let copied = arboard::Clipboard::new().and_then(|mut copied| copied.get_text());
                    copied.unwrap_or_default()
                }
                KeyCode::Char(c) => c.into(),
                KeyCode::Backspace => {
                    if token.pop().is_some() {
                        print!("\x08 \x08");
                    }
                    String::new()
                }
                _ => String::new(),
            },
            Ok(_) => String::new(),
            Err(error) => break Err(error.into()),
        };
        for c in typed.chars().filter(|c| c.is_ascii_graphic()) {
            token.push(c);
            print!("•");
        }
        let _ = std::io::stdout().flush();
    };
    let _ = execute!(std::io::stdout(), DisableBracketedPaste);
    disable_raw_mode()?;
    println!();
    read
}

async fn link_by_code() -> Result<Discord> {
    loop {
        let linked = remote_auth::link(|step| match step {
            Step::Code(address) => match qr(&address) {
                Ok(rows) => {
                    for row in rows {
                        println!("\x1b[30;107m{row}\x1b[0m");
                    }
                    println!(
                        "\nOn your phone: Discord > Settings > Scan QR Code. \
                         Accord never sees your password."
                    );
                }
                Err(error) => eprintln!("Could not draw the QR code: {error}"),
            },
            Step::Scanned { name, .. } => {
                println!("Hi {}! Confirm on your phone.", text::clean(&name));
            }
            Step::Captcha(page) => println!("Discord wants a captcha solved first: {page}"),
        })
        .await;
        match linked {
            Ok(token) => return Ok(LinkedSession::confirm_qr(token).await?.start()),
            Err(error) if error.downcast_ref() == Some(&Stopped::Expired) => {
                println!("The code expired. Here's a new one.");
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            Err(error) => return Err(error),
        }
    }
}

/// `address` as the rows of a QR code of half blocks, to draw dark on light
/// whatever the terminal's colours, as phones read those best.
fn qr(address: &str) -> Result<Vec<String>> {
    let code = qrcode::QrCode::new(address).map_err(anyhow::Error::msg)?;
    let width = code.width() as isize;
    let dark = |x: isize, y: isize| {
        (0..width).contains(&x)
            && (0..width).contains(&y)
            && code[(x as usize, y as usize)] == qrcode::Color::Dark
    };
    let row = |y| {
        let blocks = (-2..width + 2).map(|x| match (dark(x, y), dark(x, y + 1)) {
            (true, true) => '█',
            (true, false) => '▀',
            (false, true) => '▄',
            (false, false) => ' ',
        });
        blocks.collect()
    };
    Ok((-2..width + 2).step_by(2).map(row).collect())
}

async fn unlink_account() -> Result<()> {
    let saved = match token::load() {
        Err(error) if error.is::<token::NotLinked>() => {
            println!("No account is linked.");
            return Ok(());
        }
        saved => saved?,
    };
    let listing = token::listing()?;
    // A pasted login is another app's session, which this must not end.
    if token::origin().ends_session()
        && let Err(error) = Api::new(saved)?.logout().await
    {
        eprintln!(
            "Could not end the session on Discord ({error}). \
             End it in Discord under Settings > Devices."
        );
    }
    let active = listing.active.context("no active account")?;
    token::forget_account(&active)?;
    println!("Unlinked. This device forgot the login and its cached files.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gathered(typed: &str) -> Vec<Event> {
        let mut keys = typed.chars().flat_map(|c| {
            let code = match c {
                '\n' => KeyCode::Enter,
                '\x1b' => KeyCode::Esc,
                c => KeyCode::Char(c),
            };
            let press = event::KeyEvent::from(code);
            let release = event::KeyEvent {
                kind: event::KeyEventKind::Release,
                ..press
            };
            [press, release].map(Event::Key)
        });
        gather(keys.next().unwrap(), || keys.next())
    }

    #[test]
    fn keys_all_at_once_are_a_paste() {
        let key = |code| Event::Key(code);
        let paste = |text: &str| Event::Paste(text.into());
        assert_eq!(gathered("C:\\a b.png\n"), [paste("C:\\a b.png\n")]);
        assert_eq!(gathered("\x1b[200~hi\x1b[201~"), [paste("hi")]);
        let (a, b) = (KeyCode::Char('a').into(), KeyCode::Char('b').into());
        assert_eq!(gathered("a"), [key(a)]);
        assert_eq!(gathered("a\nb"), [key(a), paste("\n"), key(b)]);
        let enter = KeyCode::Enter.into();
        assert_eq!(gathered("ab\n"), [key(a), key(b), key(enter)]);
    }
}
