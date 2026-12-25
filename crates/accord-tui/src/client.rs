//! Runs [`App`] on Discord's service. It sleeps until a key, an event or an
//! answer comes, and draws only when that changed something.

use std::{
    collections::HashSet,
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use ratatui::{
    Terminal,
    backend::Backend,
    crossterm::{
        event::{DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind},
        execute,
        style::Print,
        terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate, SetTitle},
    },
};
use tokio::sync::{
    Semaphore,
    broadcast::{self, error::RecvError},
    mpsc,
};
use tokio::task::AbortHandle;
use yapfast_core::{
    application::{AuditLogPage, AuditSpan, AuditWords},
    discord_text,
    plugins::{
        PluginState,
        bridge::messages::{AppCall, Notice, PreSend},
    },
    stream_worker,
    voice::{self, CameraPhase, Command, Controller, StreamAudio},
};
use yapfast_discord::{
    api::{Sending, Span},
    commands::{self, CommandIndex},
    interactions::{CommandUse, Interaction},
    invite::{JoinFrom, link_code},
    marked::MarkedServer,
    message::{Message, Page, nonce},
    ready::PRIVATE,
    search,
    server_settings::Roles,
    service::{Discord, LinkedSession, Live, Searched, SharedNames},
    settings::CustomStatus,
    token,
};
use yapfast_plugin_api::{call::HostReturn, event::EventKind, hook::Draft};

use crate::{
    accounts::{self, Linking},
    app::{Action, App, Mode, Place},
    buddy::Den,
    commands as own_commands,
    files::{self, Attached, Copied},
    form,
    menu::{self, Item, Menu, Pick},
    pictures::{self, Picture},
    plugins,
    settings::Settings,
    slash,
    stage::{self, FRAMES, Stage},
    text::{self, clean, tag},
    ui,
};

/// Events taken in before drawing again, so a flood draws once.
const TOGETHER: usize = 256;
/// What's said while files are on their way.
const SENDING: &str = "Sending…";
/// Pictures fetched and decoded at once.
static FETCHING: Semaphore = Semaphore::const_new(4);

/// The least time between two frames of a video: more than a terminal takes
/// in at once would only pile up in it.
const FRAME_EVERY: Duration = Duration::from_millis(66);

/// What a request to Discord came to, with its channel.
pub enum Done {
    Newest(String, Result<Page>),
    Older(String, Result<Page>),
    Sent(Box<Message>),
    Unsent {
        channel: String,
        text: String,
        files: Vec<Attached>,
        edit: Option<String>,
        reason: String,
    },
    /// What was copied, for a channel's composer.
    Copied(String, Result<Copied>),
    Linking(Linking),
    /// An account was linked, and is connected.
    Linked(Result<Box<LinkedSession>>),
    /// Discord ended the session, or couldn't be asked to.
    LoggedOut,
    /// Something to tell.
    Said(String),
    Menu(Menu),
    /// The bot took its form.
    FormSent,
    /// An invite to share.
    Invited(String),
    /// A server's roles, by its id.
    Roles(String, Result<Roles>),
    RoleSaved(String, Result<()>),
    /// A new post, to go to.
    Posted(Place),
    Plugin(Box<Notice>),
    Picture(pictures::Key, Picture),
    /// The DM with someone is open.
    Direct(String),
    /// The commands here, for the one typed or, with false, to list.
    Commands {
        place: Place,
        typed: String,
        run: bool,
        index: Result<std::sync::Arc<CommandIndex>>,
    },
}

pub async fn run<B>(
    terminal: &mut Terminal<B>,
    discord: Discord,
    input: mpsc::UnboundedReceiver<Event>,
    root: PathBuf,
) -> Result<()>
where
    B: Backend<Error: Send + Sync + 'static>,
{
    let mut client = Client::new(discord, input, root);
    let mut shown = None;
    let mut mouse = false;
    let mut waiting = None;
    loop {
        if client.app.settings.mouse != mouse {
            mouse ^= true;
            let _ = match mouse {
                true => execute!(std::io::stdout(), EnableMouseCapture),
                false => execute!(std::io::stdout(), DisableMouseCapture),
            };
        }
        let count = client.app.waiting_count();
        if waiting.replace(count) != Some(count) {
            let title = match count {
                0 => "Accord".to_owned(),
                count => format!("({count}) Accord"),
            };
            execute!(std::io::stdout(), SetTitle(title))?;
        }
        // Shown all at once, where the terminal can.
        execute!(std::io::stdout(), BeginSynchronizedUpdate)?;
        let open = client.app.open.as_ref().map(|place| place.id.clone());
        let now = Some((client.app.accounts.active.clone(), open));
        if shown != now {
            // Terminals disagree on how wide some emoji are, which leaves bits of
            // them behind. `Terminal::clear` would wait on the input we read.
            terminal.backend_mut().clear()?;
            terminal.swap_buffers();
            shown = now;
        }
        let drawn = terminal
            .draw(|frame| ui::draw(&mut client.app, frame))
            .err();
        execute!(std::io::stdout(), EndSynchronizedUpdate)?;
        if let Some(error) = drawn {
            return Err(error.into());
        }
        if std::mem::take(&mut client.app.bell) && client.app.settings.bell {
            execute!(std::io::stdout(), Print('\x07'))?;
        }
        if !client.step().await? {
            return Ok(());
        }
    }
}

pub struct Client {
    pub app: App,
    discord: Discord,
    snapshots: tokio::sync::watch::Receiver<std::sync::Arc<yapfast_discord::service::Snapshot>>,
    live: broadcast::Receiver<Live>,
    input: mpsc::UnboundedReceiver<Event>,
    done: mpsc::UnboundedSender<Done>,
    results: mpsc::UnboundedReceiver<Done>,
    /// Calls, from the first on: their audio starts only then.
    voice: Option<Controller>,
    /// Kept, as what's copied goes with it on Linux.
    clipboard: Option<arboard::Clipboard>,
    /// Where Accord keeps its files.
    root: PathBuf,
    /// Messages plugins are looking at before they're sent.
    held: Vec<(u64, Outgoing)>,
    /// Where files from messages are saved.
    downloads: Option<PathBuf>,
    /// The account being linked, until it's aborted.
    linking: Option<AbortHandle>,
    /// A frame of the video on show waits, to be drawn no sooner than this.
    fresh: bool,
    next_frame: Instant,
}

/// A message to send, as it's tried or held.
struct Outgoing {
    place: Place,
    text: String,
    reply: Option<String>,
    files: Vec<Attached>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stop_linking();
        self.stop_plugins();
    }
}

impl Client {
    fn stop_plugins(&mut self) {
        if let Some(mut plugins) = self.app.plugins.take() {
            // They have a runtime of their own, which can't end within this one.
            tokio::task::block_in_place(|| {
                plugins.shutdown();
                drop(plugins);
            });
        }
    }

    fn link(&mut self, shown: Linking, pasted: Option<String>) {
        self.app.linking = Some(shown);
        let linking = tokio::spawn(accounts::link(self.done.clone(), pasted));
        self.linking = Some(linking.abort_handle());
    }

    fn stop_linking(&mut self) {
        self.app.linking = None;
        if let Some(linking) = self.linking.take() {
            linking.abort();
        }
    }

    /// Goes on as the account `discord` is of, in place of the one shown.
    fn become_account(&mut self, discord: Discord) {
        // Only one set of plugins can run, and a call is left before another
        // account could join one.
        self.stop_plugins();
        tokio::task::block_in_place(|| drop(self.voice.take()));
        let input = std::mem::replace(&mut self.input, mpsc::unbounded_channel().1);
        *self = Self::new(discord, input, self.root.clone());
        let active = self.app.accounts.active.as_deref();
        let active = active.and_then(|id| self.app.account_called(id));
        // One linked just now has no name until it has connected.
        let named = active.filter(|account| !account.username.is_empty());
        self.app.notice = Some(match named {
            Some(account) => format!("You're {} now.", accounts::name(account)),
            None => "Linked. You're on that account now.".into(),
        });
    }

    fn switch(&mut self, id: &str) -> Result<()> {
        token::switch(id)?;
        self.become_account(Discord::start(token::token_of(id)?)?);
        Ok(())
    }

    /// Forgets the account shown, and goes on as another, if there's one.
    /// Says whether there is.
    fn forget_account(&mut self) -> Result<bool> {
        let id = self.app.accounts.active.clone();
        let next = token::forget_account(&id.context("no account is active")?)?;
        if let Some(next) = &next {
            self.switch(next)?;
        }
        Ok(next.is_some())
    }

    pub fn new(discord: Discord, input: mpsc::UnboundedReceiver<Event>, root: PathBuf) -> Self {
        let live = discord.live();
        let mut snapshots = discord.snapshots();
        let mut app = App::new(snapshots.borrow_and_update().clone());
        app.settings = Settings::read(&root);
        app.den = Den::read(&root);
        app.accounts = token::listing().unwrap_or_default();
        app.apply_settings();
        let (done, results) = mpsc::unbounded_channel();
        stage::start();
        let mut client = Self {
            app,
            discord,
            snapshots,
            live,
            input,
            done,
            results,
            voice: None,
            clipboard: None,
            root,
            held: Vec::new(),
            downloads: files::downloads(),
            linking: None,
            fresh: false,
            next_frame: Instant::now(),
        };
        // With none installed there's nothing to start.
        if client.root.join("plugins").is_dir() {
            client.open_plugins();
        }
        client
    }

    fn open_plugins(&mut self) {
        if self.app.plugins.is_some() {
            return;
        }
        let done = self.done.clone();
        let wake = move |notice| {
            let _ = done.send(Done::Plugin(Box::new(notice)));
        };
        let version = env!("CARGO_PKG_VERSION");
        match PluginState::open(&self.root, version, std::sync::Arc::new(wake)) {
            Ok(mut plugins) => {
                plugins.start();
                self.app.plugins = Some(plugins);
            }
            Err(error) => self.app.notice = Some(format!("Plugins couldn't start: {error}")),
        }
    }

    /// Hears from the plugins.
    fn take_plugin(&mut self, notice: Notice) {
        match notice {
            Notice::Command { text, .. } => self.app.notice = Some(clean(&text)),
            Notice::SendReady { id, draft } => {
                if let Some(held) = self.let_go(id) {
                    self.send(Outgoing {
                        text: draft.body,
                        ..held
                    });
                }
            }
            Notice::SendBlocked { id, reason } => {
                if let Some(held) = self.let_go(id) {
                    let Outgoing {
                        place, text, files, ..
                    } = held;
                    self.app
                        .give_back(&place.id, text, files, None, clean(&reason));
                }
            }
            Notice::Consent { plugin, host } => {
                let answer = |allow| {
                    let change = plugins::Change::Host(plugin.to_string(), host.clone(), allow);
                    Pick::Do(Action::Plugin(change))
                };
                let items = vec![
                    Item::new("Don't let it", "", answer(false)),
                    Item::new("Let it until Accord closes", "", answer(true)),
                ];
                let title = format!("{plugin} wants to connect to {host}");
                let menu = Menu::new(menu::Page::Answer(title), items);
                self.app.push_menu(menu);
            }
            Notice::Powerful { plugin, capability } => {
                self.app.notice = Some(format!(
                    "{plugin} wants to use {capability}, which only the Accord window can allow."
                ));
                if let Some(plugins) = &mut self.app.plugins {
                    let _ = plugins.answer_powerful(&plugin, capability, false, None);
                }
            }
            Notice::Call {
                plugin,
                call,
                request,
            } => {
                let answer = self.plugin_call(request);
                if let Some(plugins) = &mut self.app.plugins {
                    plugins.answer_call(&plugin, call, answer);
                }
            }
            Notice::Slot(output) => self.app.take_drawing(output),
            Notice::SlotsGone(plugin) => self.app.forget_drawings(Some(&plugin)),
            Notice::SlotsReset => {
                self.app.forget_drawings(None);
                // Every message is asked about again.
                self.app.noted.clear();
            }
            _ => {}
        }
        self.app.refresh_menu();
    }

    /// Tells plugins of a message, if one listens.
    fn tell_plugins(&mut self, live: &Live) {
        let Some(plugins) = &mut self.app.plugins else {
            return;
        };
        let (kind, message) = match live {
            Live::Created(message) => (EventKind::MessageCreate, message),
            Live::Updated(message) => {
                // What they drew under it is of what it said before.
                self.app.noted.remove(&plugins::message_id(&message.id));
                (EventKind::MessageUpdate, message)
            }
            // One that wasn't on screen is gone without a word of it known.
            Live::Deleted { id, .. } => {
                let mut known = self.app.messages.iter();
                match known.find(|message| message.id == *id) {
                    Some(message) => (EventKind::MessageDelete, message),
                    None => return,
                }
            }
            _ => return,
        };
        if plugins.subscribes(kind) {
            plugins.observe(discord_text::plugin_event(&self.discord, kind, message));
        }
    }

    /// Asks the plugins that draw under messages about those they weren't
    /// asked about yet.
    fn decorate(&mut self) {
        let Some(plugins) = &mut self.app.plugins else {
            return;
        };
        if !plugins.decorates() {
            return;
        }
        let (noted, messages) = (&mut self.app.noted, &self.app.messages);
        if noted.len() > messages.len() * 2 {
            let ids = messages.iter();
            let ids: HashSet<_> = ids.map(|known| plugins::message_id(&known.id)).collect();
            noted.retain(|id, _| ids.contains(id));
        }
        let mut rows = Vec::new();
        for message in &self.app.messages {
            let id = plugins::message_id(&message.id);
            if let std::collections::hash_map::Entry::Vacant(new) = self.app.noted.entry(id) {
                new.insert(Vec::new());
                rows.push(discord_text::plugin_row(&self.discord, message));
            }
        }
        if !rows.is_empty() {
            plugins.decorate(&rows);
        }
    }

    fn let_go(&mut self, id: u64) -> Option<Outgoing> {
        let at = self.held.iter().position(|(held, _)| *held == id)?;
        Some(self.held.remove(at).1)
    }

    /// Does what a plugin asked of Accord, where a terminal can.
    fn plugin_call(&mut self, request: AppCall) -> HostReturn {
        let done = HostReturn::Ok(true.into());
        let failed = |message: &str| HostReturn::Error {
            message: message.into(),
        };
        let open = self.app.open.clone();
        let here = |room: &str| {
            open.clone()
                .filter(|open| yapfast_core::discord::room_id(&open.guild, &open.id) == room)
                .ok_or_else(|| failed("the terminal only does this in the open channel"))
        };
        let answer = match request {
            AppCall::Send {
                room,
                body,
                files,
                made,
                agent: false,
            } if files.is_empty() && made.is_empty() => here(&room).and_then(|place| {
                if place.read_only {
                    return Err(failed("this account can't write here"));
                }
                self.send(Outgoing {
                    place,
                    text: body,
                    reply: None,
                    files: Vec::new(),
                });
                Ok(done)
            }),
            AppCall::GetDraft {
                room,
                detail: false,
            } => here(&room).map(|_| HostReturn::Ok(self.app.input.text.clone().into())),
            AppCall::SetDraft { room, body } => here(&room).map(|_| {
                self.app.input.set(clean(&body));
                done
            }),
            AppCall::Insert { room, text } => here(&room).map(|_| {
                self.app.input.insert(&clean(&text));
                done
            }),
            AppCall::Notify { text, .. } => {
                self.app.notice = Some(clean(&text));
                Ok(done)
            }
            AppCall::Copy { text } => match self.copy(text) {
                Ok(()) => Ok(done),
                Err(error) => Err(failed(&error.to_string())),
            },
            AppCall::Open { url } => {
                // The person is asked, as anywhere a plugin's link opens.
                let page = menu::Page::Sure(format!("Open {url}"), Box::new(Action::Browse(url)));
                self.app.show_menu(page);
                Ok(done)
            }
            _ => Ok(HostReturn::Unsupported),
        };
        answer.unwrap_or_else(|error| error)
    }

    /// Sends a message once the plugins have had their say.
    fn offer(&mut self, mut message: Outgoing) {
        let Some(plugins) = &mut self.app.plugins else {
            self.send(message);
            return;
        };
        let draft = Draft {
            room: yapfast_core::discord::room_id(&message.place.guild, &message.place.id),
            body: message.text.clone(),
            reply_to: message.reply.clone(),
            ..Draft::default()
        };
        match plugins.pre_send(draft) {
            PreSend::Send(draft) => {
                message.text = draft.body;
                self.send(message);
            }
            PreSend::Held { id } => self.held.push((id, message)),
        }
    }

    fn send(&mut self, message: Outgoing) {
        let Outgoing {
            place,
            text,
            reply,
            files,
        } = message;
        if !files.is_empty() {
            self.app.notice = Some(SENDING.into());
        }
        let names = self.app.snapshot.names.clone();
        self.spawn(async move |discord| {
            let text = tag_others(&discord, &names, &place.guild, text).await;
            let nonce = nonce();
            let options = Sending {
                nonce: &nonce,
                reply: reply.as_deref(),
                ping_reply: true,
                silent: false,
            };
            let (guild, channel) = (&place.guild, &place.id);
            let sent = if files.is_empty() {
                discord
                    .send(guild, channel, &text, options, Vec::new())
                    .await
            } else {
                let each = files.iter();
                let each = each.map(|file| (file.name.clone(), file.path.clone(), file.size));
                let each = each.collect();
                discord
                    .send_files(guild, channel, &text, options, each, |_| {})
                    .await
            };
            Some(match sent {
                Ok(message) => Done::Sent(Box::new(message)),
                Err(error) => Done::Unsent {
                    channel: place.id,
                    text,
                    files,
                    edit: None,
                    reason: format!("Not sent: {error}"),
                },
            })
        });
    }

    /// Whether `event` changed what's on screen, or nothing once it's to quit.
    fn take_input(&mut self, event: Event) -> Option<bool> {
        let action = match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.app.key(key),
            Event::Mouse(mouse) => self.app.mouse(mouse),
            Event::Paste(text) => {
                self.app.paste(&text);
                None
            }
            Event::Resize(..) => None,
            _ => return Some(false),
        };
        match action {
            Some(Action::Quit) => return None,
            Some(action) => self.act(action),
            None => {}
        }
        self.keep_buddies();
        Some(true)
    }

    /// Waits until something on screen changed. False once it's time to quit.
    pub async fn step(&mut self) -> Result<bool> {
        self.fetch_pictures();
        self.decorate();
        // Whoever makes the frames has to know how large they show.
        self.fresh |= self.app.stage.is_some() && self.app.frame.is_none();
        loop {
            let typing = self.app.typing.iter().map(|(_, until)| *until).min();
            let typing = async {
                match typing {
                    Some(until) => tokio::time::sleep_until(until.into()).await,
                    None => std::future::pending().await,
                }
            };
            let changed = tokio::select! {
                input = self.input.recv() => {
                    let mut input = Some(input.context("the terminal closed")?);
                    let mut changed = false;
                    // A spin of the wheel draws once.
                    while let Some(event) = input {
                        let wheel = matches!(event, Event::Mouse(_));
                        match self.take_input(event) {
                            Some(shown) => changed |= shown,
                            None => return Ok(false),
                        }
                        input = wheel.then(|| self.input.try_recv().ok()).flatten();
                    }
                    changed
                }
                changed = self.snapshots.changed() => {
                    changed.context("Discord's service stopped")?;
                    let snapshot = self.snapshots.borrow_and_update().clone();
                    if self.app.take(snapshot) {
                        self.load();
                    }
                    self.open_awaited();
                    true
                }
                live = self.live.recv() => {
                    let mut changed = self.take_live(live);
                    for _ in 0..TOGETHER {
                        let Ok(live) = self.live.try_recv() else { break };
                        changed |= self.take_live(Ok(live));
                    }
                    changed
                }
                () = async {
                    if let Some(voice) = &mut self.voice
                        && voice.states.changed().await.is_ok()
                    {
                        return;
                    }
                    // No calls yet, or they stopped and have no more to say.
                    std::future::pending::<()>().await;
                } => {
                    self.take_call();
                    true
                }
                Some(done) = self.results.recv() => {
                    if matches!(done, Done::LoggedOut) {
                        match self.forget_account() {
                            Ok(true) => {}
                            Ok(false) => return Ok(false),
                            Err(error) => {
                                self.app.notice = Some(format!("Could not log out: {error}"));
                            }
                        }
                    } else {
                        self.take_done(done);
                    }
                    true
                }
                () = FRAMES.notified(), if !self.fresh => {
                    self.fresh = self.app.stage.is_some();
                    false
                }
                () = tokio::time::sleep_until(self.next_frame.into()), if self.fresh => {
                    self.fresh = false;
                    self.next_frame = Instant::now() + FRAME_EVERY;
                    self.take_frame()
                }
                () = typing => {
                    self.app.expire_typing();
                    true
                }
            };
            if changed {
                return Ok(true);
            }
        }
    }

    fn take_live(&mut self, live: Result<Live, RecvError>) -> bool {
        match live {
            Ok(live) => {
                let created = matches!(&live, Live::Created(message) if self.app.is_open(&message.channel_id));
                self.tell_plugins(&live);
                let changed = self.app.live(live);
                if created && self.app.scroll == 0 {
                    self.mark_read();
                }
                changed
            }
            // Events were missed: the open channel starts over.
            Err(RecvError::Lagged(_)) => {
                self.load();
                false
            }
            Err(RecvError::Closed) => false,
        }
    }

    fn take_call(&mut self) {
        let Some(voice) = &mut self.voice else {
            return;
        };
        let state = voice.states.borrow_and_update().clone();
        let told = [&self.app.call.error, &self.app.call.warning];
        for (now, before) in [&state.error, &state.warning].into_iter().zip(told) {
            if now.is_some() && now != before {
                self.app.notice = now.clone();
            }
        }
        if let Some(sharing) = &state.sharing {
            // The terminal doesn't show this account its own screen.
            sharing.frames.set_preview_paused(true);
        }
        self.app.call = state;
        let on = self.app.stage.clone();
        if on.is_some_and(|on| !self.app.stages().iter().any(|(stage, _)| *stage == on)) {
            self.watch(None);
            self.app.notice = Some("They stopped sharing.".into());
        }
        self.app.refresh_menu();
    }

    /// Takes the newest frame of the video on show. Says whether there was one.
    fn take_frame(&mut self) -> bool {
        let Some(stage) = &self.app.stage else {
            return false;
        };
        let frame = stage::take(&self.app.call, stage, self.app.stage_size);
        let came = frame.is_some();
        if came {
            self.app.frame = frame;
        }
        came
    }

    fn watch(&mut self, stage: Option<Stage>) {
        match self.app.stage.clone() {
            before if before == stage => {}
            Some(Stage::Screen(user)) => self.voice(Command::StopWatching(user)),
            Some(Stage::Camera(id)) => {
                if let Some(feed) = stage::camera(&self.app.call, &id) {
                    feed.show_large(false);
                    feed.show_at(None);
                }
            }
            None => {}
        }
        if let Some(Stage::Screen(user)) = &stage {
            self.voice(Command::Watch(user.clone()));
        }
        self.app.set_stage(stage);
    }

    /// Changes how the screen is shared: the one shared now, or the next.
    fn quality(&mut self, change: impl FnOnce(&mut voice::StreamQuality)) {
        let before = self.app.quality();
        let mut quality = before;
        change(&mut quality);
        self.app.chosen_quality = Some(quality);
        if self.app.call.sharing.is_some() {
            if quality.resolution != before.resolution {
                self.voice(Command::StreamResolution(quality.resolution));
            }
            if quality.fps != before.fps {
                self.voice(Command::StreamFps(quality.fps));
            }
        }
    }

    /// Sends `command` to the calls, starting them with the first.
    fn voice(&mut self, command: Command) {
        if self.voice.is_none() {
            match Controller::on_discord(self.discord.clone(), self.root.join(voice::DEVICES)) {
                Ok(voice) => self.voice = Some(voice),
                Err(error) => {
                    self.app.notice = Some(format!("Could not start voice: {error}"));
                    return;
                }
            }
        }
        if let Some(voice) = &self.voice {
            voice.command(command);
        }
    }

    fn copy(&mut self, text: String) -> Result<()> {
        if self.clipboard.is_none() {
            self.clipboard = Some(arboard::Clipboard::new()?);
        }
        if let Some(clipboard) = &mut self.clipboard {
            clipboard.set_text(text)?;
        }
        Ok(())
    }

    fn fetch_pictures(&mut self) {
        for key in self.app.pictures.wanted() {
            self.spawn(async move |discord| {
                let _turn = FETCHING.acquire().await.ok()?;
                let data = discord.download(&key.0, pictures::LIMIT).await.ok()?;
                let (address, bounds) = key.clone();
                let decode = move || Picture::decode(&address, &data, bounds);
                let picture = tokio::task::spawn_blocking(decode).await.ok()??;
                Some(Done::Picture(key, picture))
            });
        }
    }

    fn mark_read(&self) {
        if let Some(open) = self.app.open.as_ref().filter(|open| !open.request) {
            self.discord.mark_read(&open.guild, &open.id, true);
        }
    }

    /// Fetches the open channel's newest messages.
    fn load(&self) {
        let Some(open) = self.app.open.clone() else {
            return;
        };
        self.spawn(async move |discord| {
            let page = discord.history(&open.guild, &open.id, Span::Latest).await;
            Some(Done::Newest(open.id, page))
        });
    }

    /// Runs a request beside the terminal, and hands over what it came to.
    fn spawn<F>(&self, request: impl FnOnce(Discord) -> F)
    where
        F: Future<Output = Option<Done>> + Send + 'static,
    {
        let done = self.done.clone();
        let request = request(self.discord.clone());
        tokio::spawn(async move {
            if let Some(came) = request.await {
                let _ = done.send(came);
            }
        });
    }

    /// Asks Discord to do something, and tells how it went: `done`, unless
    /// that shows anyway, or why not.
    fn ask<F>(&self, done: &'static str, request: impl FnOnce(Discord) -> F)
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        let request = request(self.discord.clone());
        self.spawn(async move |_| match request.await {
            Ok(()) if done.is_empty() => None,
            Ok(()) => Some(Done::Said(done.into())),
            Err(error) => Some(Done::Said(format!("That didn't work: {error}"))),
        });
    }

    /// Asks Discord for something to list.
    fn list<F>(&mut self, title: String, request: impl FnOnce(Discord) -> F)
    where
        F: Future<Output = Result<Vec<Item>>> + Send + 'static,
    {
        self.app.waiting = true;
        let request = request(self.discord.clone());
        self.spawn(async move |_| {
            Some(match request.await {
                Ok(mut items) => {
                    if items.is_empty() {
                        items.push(Item::heading("Nothing here."));
                    }
                    Done::Menu(Menu::new(menu::Page::Answer(title), items))
                }
                Err(error) => Done::Said(format!("That didn't work: {error}")),
            })
        });
    }

    fn keep_buddies(&mut self) {
        if std::mem::take(&mut self.app.den.changed)
            && let Err(error) = self.app.den.write(&self.root)
        {
            self.app.notice = Some(format!("Your buddies last until you quit: {error}"));
        }
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Account(id) if self.app.accounts.active.as_ref() == Some(&id) => {
                self.app.notice = Some("You're on that account already.".into());
            }
            Action::Account(id) => {
                if let Err(error) = self.switch(&id) {
                    self.app.notice = Some(error.to_string());
                }
            }
            Action::NextUnread => {
                if let Some(action) = self.app.next_unread() {
                    self.act(action);
                }
            }
            Action::LinkAccount => self.link(Linking::Starting, None),
            Action::LinkToken(token) => self.link(Linking::Checking, Some(token)),
            Action::StopLinking => self.stop_linking(),
            Action::LogOut => {
                self.app.notice = Some("Logging out…".into());
                let id = self.app.accounts.active.as_deref().unwrap_or_default();
                // A pasted login is another app's session, which this must not end.
                let origin = token::origin_of(id);
                self.spawn(async move |discord| {
                    // Discord out of reach mustn't keep the login on this device.
                    let ended = discord.sign_out(origin);
                    let _ = tokio::time::timeout(Duration::from_secs(10), ended).await;
                    Some(Done::LoggedOut)
                });
            }
            Action::Buddy(what) => {
                self.app.den.act(what);
                self.app.refresh_menu();
            }
            Action::Befriend(user) => {
                self.ask("Done.", async move |discord| discord.befriend(&user).await);
            }
            Action::AddFriend(name) => self.ask("Friend request sent.", async move |discord| {
                let name = name.trim().trim_start_matches('@');
                discord.add_friend_by_username(name).await
            }),
            Action::Unrequest(user) => self.ask("Done.", async move |discord| {
                discord.remove_friend_request(&user).await
            }),
            Action::Unfriend(user) => self.ask("Done.", async move |discord| {
                discord.unfriend(&user, "Friends").await
            }),
            Action::Block(user, block) => self.ask("Done.", async move |discord| {
                discord.block(&user, block, "Friends").await
            }),
            Action::Answer(channel, accept) => self.ask("Done.", async move |discord| {
                discord.answer_request(&channel, accept).await
            }),
            Action::Decline(channel) => {
                self.ask("", async move |discord| discord.decline(&channel).await);
            }
            Action::Status(status) => {
                self.ask("", async move |discord| discord.set_status(status).await);
            }
            Action::StatusText(text) => {
                let text = Some(text.trim()).filter(|text| *text != "-");
                let status = text.map(|text| CustomStatus {
                    text: text.to_owned(),
                    ..CustomStatus::default()
                });
                self.ask("Done.", async move |discord| {
                    discord.set_custom_status(status).await
                });
            }
            Action::Message(user) => self.spawn(async move |discord| {
                Some(match discord.open_dm(&user).await {
                    Ok(channel) => Done::Direct(channel),
                    Err(error) => Done::Said(format!("Could not open the DM: {error}")),
                })
            }),
            Action::Profile(user) => {
                let open = self.app.open.as_ref();
                let guild = open.map_or(PRIVATE.to_owned(), |open| open.guild.clone());
                self.list("Profile".into(), async move |discord| {
                    let profile = discord.profile(&guild, &user, drop).await?;
                    Ok(profile_items(&profile))
                });
            }
            Action::Join(place) => {
                let room = yapfast_core::discord::room_id(&place.guild, &place.id);
                self.voice(Command::Join(room));
                self.app.notice = Some("You join muted. F2 turns your microphone on.".into());
            }
            Action::Leave
            | Action::Mute
            | Action::Deafen
            | Action::Share
            | Action::ShareThis(_)
            | Action::Camera
                if !self.app.call.active() =>
            {
                self.app.notice = Some("You aren't in a call.".into());
            }
            Action::Leave => self.voice(Command::Leave),
            Action::Mute => self.voice(Command::Mute(!self.app.call.muted)),
            Action::Deafen => self.voice(Command::Deafen(!self.app.call.deafened)),
            Action::Devices(speakers) => {
                self.voice(Command::Devices);
                self.app.show_menu(match speakers {
                    true => menu::Page::Speakers,
                    false => menu::Page::Microphones,
                });
            }
            Action::Cameras => {
                self.voice(Command::Devices);
                self.app.show_menu(menu::Page::Cameras);
            }
            Action::UseCamera(id) => self.voice(Command::Camera(id)),
            Action::Camera if !self.app.call.can_film => {
                self.app.notice = Some("This call takes no cameras yet.".into());
            }
            Action::Camera => {
                let on = self.app.call.camera_phase == CameraPhase::Off;
                self.voice(Command::Video(on));
            }
            Action::Watch(stage) => self.watch(stage),
            Action::Share if stream_worker::portal_picks() => {
                self.act(Action::ShareThis(stream_worker::Source::Screen));
            }
            Action::Share => self.list("Share".into(), async move |_| {
                let sources = tokio::task::spawn_blocking(stream_worker::shareable);
                Ok(stage::share_items(sources.await?))
            }),
            Action::ShareThis(source) => {
                stream_worker::pick(source);
                let quality = self.app.quality();
                self.voice(match self.app.call.sharing {
                    Some(_) => Command::SwitchLive,
                    None => Command::GoLive {
                        quality,
                        effective_resolution: quality.resolution,
                    },
                });
            }
            Action::StopShare => self.voice(Command::StopLive),
            Action::ShareSize(size) => self.quality(|quality| quality.resolution = size),
            Action::ShareRate(rate) => self.quality(|quality| quality.fps = rate),
            Action::ShareSound(on) => self.voice(Command::StreamAudio(match on {
                true => StreamAudio::All,
                false => StreamAudio::Off,
            })),
            Action::Gifs(words) => {
                // Discord's client also reports which one is picked; that's
                // left out, as nothing needs it.
                let words = words.trim().to_owned();
                let title = match &*words {
                    "" => "Trending GIFs".to_owned(),
                    words => format!("GIFs for “{words}”"),
                };
                self.list(title, async move |discord| {
                    let gifs = match &*words {
                        "" => discord.gifs_trending_gifs().await?,
                        words => discord.gifs_search(words).await?,
                    };
                    let items = gifs.into_iter().map(|gif| {
                        // Its address ends in what it's called.
                        let name = gif.url.trim_end_matches('/').rsplit('/').next();
                        let name = name.unwrap_or_default().replace('-', " ");
                        let send = Action::Gif(gif.url);
                        Item::new(name, "", Pick::Do(send)).picturing(gif.src)
                    });
                    Ok(items.collect())
                });
            }
            Action::Microphone(id) => self.voice(Command::Microphone(id)),
            Action::Speaker(id) => self.voice(Command::Speaker(id)),
            Action::Set(set) => {
                self.app.settings.change(set);
                self.app.apply_settings();
                if let Err(error) = self.app.settings.write(&self.root) {
                    self.app.notice = Some(format!("This lasts until you quit: {error}"));
                }
                self.app.refresh_menu();
            }
            Action::Invite(link) => self.list("Join this server?".into(), async move |discord| {
                let link = link.trim();
                let code = link_code(link).unwrap_or(link);
                let preview = discord.invite(code, Some(link)).await?;
                let members = preview.members.unwrap_or_default();
                Ok(vec![
                    Item::heading(format!("{} ({members} members)", preview.name)),
                    Item::new("No, go back", "", Pick::Do(Action::Nothing)),
                    Item::new(
                        "Yes, join it",
                        "",
                        Pick::Do(Action::JoinServer(preview.code)),
                    ),
                ])
            }),
            Action::JoinServer(code) => {
                let done = self.done.clone();
                self.ask("Joined.", async move |discord| {
                    let preview = discord.invite(&code, None).await?;
                    let captcha = |page: &str| {
                        let _ = done.send(Done::Said(format!("Solve this captcha first: {page}")));
                    };
                    discord
                        .join_invite(&preview, JoinFrom::Dialog, captcha)
                        .await?;
                    Ok(())
                });
            }
            Action::NewPost(forum) => self.app.new_post(forum),
            Action::SubmitForm if self.app.posting.is_some() => self.post(),
            Action::SubmitForm => {
                let Some(form) = &self.app.form else {
                    return;
                };
                let (form, files) = form::submission(form);
                self.spawn(async move |discord| {
                    Some(match discord.submit_form(&form, files).await {
                        Ok(true) => Done::FormSent,
                        // It's kept, to be sent again.
                        Ok(false) => Done::Said("The bot didn't answer.".into()),
                        Err(error) => Done::Said(format!("The form wasn't sent: {error}")),
                    })
                });
            }
            Action::Change(change, text) => {
                self.ask("Done.", async move |discord| {
                    change.make(discord, text).await
                });
            }
            Action::Moderate(action) => {
                self.ask("Done.", async move |discord| action.act(discord).await);
            }
            Action::List(guild, listing) => {
                self.list(listing.title().into(), async move |discord| {
                    listing.fetch(discord, guild).await
                });
            }
            Action::Roles(guild) => {
                self.app.waiting = true;
                self.fetch_roles(guild);
            }
            Action::Role(..) if self.app.saving_role => {
                // Each change carries all of a role's permissions, so one at a time.
                self.app.notice = Some("Still saving the last change.".into());
            }
            Action::Role(guild, role, edit) => {
                let Some(body) = self.app.edit_role(&role, &edit) else {
                    return;
                };
                self.app.saving_role = true;
                self.spawn(async move |discord| {
                    let change = Some((&*role, &body));
                    let saved = discord.save_roles(&guild, &[], change).await;
                    Some(Done::RoleSaved(guild, saved))
                });
            }
            Action::Audit(guild, before) => {
                let Some(server) = self.app.server(&guild).cloned() else {
                    return;
                };
                self.list("Audit log".into(), async move |discord| {
                    let log = discord.audit_log(&guild, before.as_deref(), None, None);
                    Ok(audit_items(&log.await?, &server))
                });
            }
            Action::NewInvite(channel) => self.spawn(async move |discord| {
                const WEEK: u32 = 7 * 24 * 60 * 60;
                Some(match discord.create_invite(&channel, WEEK, 0).await {
                    Ok(code) => Done::Invited(format!("https://discord.gg/{code}")),
                    Err(error) => Done::Said(format!("No invite was made: {error}")),
                })
            }),
            Action::Plugins => {
                self.open_plugins();
                self.app.show_menu(menu::Page::Plugins);
            }
            Action::ReviewPlugin(folder) => {
                self.list("Install this plugin?".into(), async move |_| {
                    let folder = crate::text::path(&folder).context("that isn't a path")?;
                    tokio::task::spawn_blocking(move || plugins::review(&folder)).await?
                });
            }
            Action::Plugin(change) => {
                let Some(plugins) = &mut self.app.plugins else {
                    return;
                };
                self.app.notice = Some(match change.make(plugins) {
                    Ok(said) => said,
                    Err(error) => format!("That didn't work: {error}"),
                })
                .filter(|said| !said.is_empty());
                self.app.refresh_menu();
            }
            Action::Threads(place) => self.threads(place),
            Action::Save(files) => self.save(files),
            Action::Copy(text) => {
                self.app.notice = Some(match self.copy(text) {
                    Ok(()) => "Copied.".into(),
                    Err(error) => format!("Could not copy: {error}"),
                });
            }
            Action::Browse(link) => {
                // Only the web: another scheme could start a program.
                if !link.starts_with("https://") && !link.starts_with("http://") {
                    self.app.notice = Some("That isn't a web address.".into());
                } else if let Err(error) = webbrowser::open(&link) {
                    self.app.notice = Some(format!("Could not open your browser: {error}"));
                }
            }
            action => self.act_here(action),
        }
    }

    /// A forum's posts or a channel's threads: the active ones, then those
    /// Discord archived.
    fn threads(&mut self, place: Place) {
        let mut items = Vec::new();
        let item = {
            let place = place.clone();
            move |thread: &yapfast_discord::ready::Channel, note: &str| {
                let place = Place {
                    id: thread.id.clone(),
                    name: format!("↳ {}", clean(&thread.name)),
                    kind: crate::app::Kind::Text,
                    ..place.clone()
                };
                Item::new(&thread.name, note, Pick::Go(place))
            }
        };
        if let Some(server) = self.app.server(&place.guild) {
            let threads = server.threads();
            let threads = threads.filter(|thread| thread.parent.as_ref() == Some(&place.id));
            items.extend(threads.map(|thread| {
                let count = thread.thread.as_ref().map_or(0, |thread| thread.messages);
                item(&thread, &format!("{count} messages"))
            }));
        }
        if place.kind == crate::app::Kind::Forum {
            let new = Pick::Do(Action::NewPost(place.clone()));
            items.insert(0, Item::new("+ New post…", "", new));
        }
        self.list(place.name.clone(), async move |discord| {
            let page = discord
                .threads(&place.guild, &place.id, None, &[], false, 0)
                .await?;
            items.extend(page.threads.iter().map(|thread| item(thread, "archived")));
            Ok(items)
        });
    }

    /// Posts the open form in its forum.
    fn post(&mut self) {
        let (Some(form), Some(forum)) = (&self.app.form, self.app.posting.clone()) else {
            return;
        };
        let field = |id: &str| form.fields.iter().find(|field| field.custom_id == id);
        let value = |id| field(id).map_or(String::new(), |field| field.value.clone());
        let (title, message) = (value("title"), value("message"));
        let message = self.app.outgoing(message).text;
        let tags = field("tags").map_or(Vec::new(), |field| field.values.clone());
        let files = field("files").map_or(Vec::new(), |field| field.files.clone());
        let files = files.into_iter().filter_map(Attached::new);
        let files: Vec<_> = files.map(|file| (file.name, file.path)).collect();
        let names = self.app.snapshot.names.clone();
        self.app.notice = Some(SENDING.into());
        self.spawn(async move |discord| {
            let message = tag_others(&discord, &names, &forum.guild, message).await;
            let posted = discord
                .post_in_forum(&forum.guild, &forum.id, &title, &tags, &message, files)
                .await;
            Some(match posted {
                Ok(id) => Done::Posted(Place {
                    id,
                    name: format!("↳ {}", clean(&title)),
                    kind: crate::app::Kind::Text,
                    ..forum
                }),
                // The form is kept, to be sent again.
                Err(error) => Done::Said(format!("Not posted: {error}. It's still in F1.")),
            })
        });
    }

    fn fetch_roles(&self, guild: String) {
        self.spawn(async move |discord| {
            let roles = discord.roles_without_member_counts(&guild).await;
            Some(Done::Roles(guild, roles))
        });
    }

    /// Does what needs the open channel.
    fn act_here(&mut self, action: Action) {
        let Some(open) = self.app.open.clone() else {
            return;
        };
        let guild = (open.guild != PRIVATE).then(|| open.guild.clone());
        match action {
            Action::Open => {
                // A thread the server's list doesn't have, as an archived one.
                let listed = self.app.server(&open.guild);
                if guild.is_some()
                    && listed.is_some_and(|server| server.channel(&open.id).is_none())
                {
                    let opened = open.clone();
                    self.ask("", async move |discord| {
                        let thread = discord.listed_thread(&opened.id);
                        discord
                            .open_thread(&opened.guild, &opened.id, thread, false)
                            .await
                    });
                } else {
                    self.discord.view(&open.guild, Some(&open.id));
                }
                self.load();
            }
            Action::Older => {
                let Some(before) = self.app.older else {
                    return;
                };
                self.spawn(async move |discord| {
                    let before = before.to_string();
                    let page = discord
                        .history(&open.guild, &open.id, Span::Before(&before))
                        .await;
                    Some(Done::Older(open.id, page))
                });
            }
            Action::Send { text, reply } => {
                let files = std::mem::take(&mut self.app.files);
                self.offer(Outgoing {
                    place: open,
                    text,
                    reply,
                    files,
                });
            }
            Action::Gif(address) => self.offer(Outgoing {
                place: open,
                text: address,
                reply: None,
                files: Vec::new(),
            }),
            Action::Edit { id, text } => {
                let names = self.app.snapshot.names.clone();
                self.spawn(async move |discord| {
                    let text = tag_others(&discord, &names, &open.guild, text).await;
                    let error = discord.edit(&open.id, &id, &text).await.err()?;
                    Some(Done::Unsent {
                        channel: open.id,
                        text,
                        files: Vec::new(),
                        edit: Some(id),
                        reason: format!("Not edited: {error}"),
                    })
                });
            }
            Action::Delete(id) => self.spawn(async move |discord| {
                let error = discord.delete(&open.id, &id).await.err()?;
                Some(Done::Said(format!("Not deleted: {error}")))
            }),
            Action::React { id, emoji, add } => self.ask("", async move |discord| {
                discord.react(&open.id, &id, &emoji, add).await
            }),
            Action::Vote(id, answers) => self.ask("", async move |discord| {
                discord.vote(&open.id, &id, &answers).await
            }),
            Action::Pin(id, pinned) => {
                self.ask("Done.", async move |discord| {
                    discord.pin(&open.id, &id, pinned).await
                });
            }
            Action::Press {
                message,
                custom_id,
                kind,
                values,
            } => {
                let mut messages = self.app.messages.iter();
                let Some(of) = messages.find(|known| known.id == message) else {
                    return;
                };
                let press = Interaction::Component {
                    nonce: nonce(),
                    guild,
                    channel: open.id,
                    message,
                    message_flags: of.flags,
                    application: of.application_id.as_ref().unwrap_or(&of.author_id).clone(),
                    component_type: kind,
                    custom_id,
                    values,
                };
                self.ask("", async move |discord| {
                    match discord.interact(&press).await? {
                        true => Ok(()),
                        false => bail!("the bot didn't answer"),
                    }
                });
            }
            Action::Attach(path) => match text::path(&path).and_then(Attached::new) {
                Some(file) => self.app.attach(vec![file]),
                None => self.app.notice = Some(format!("There's no file at {}", clean(&path))),
            },
            Action::Paste => self.spawn(async move |_| {
                let copied = tokio::task::spawn_blocking(files::copied).await.ok()?;
                Some(Done::Copied(open.id, copied))
            }),
            Action::Stickers => {
                // Other servers' stickers take Nitro, as Discord has it.
                let nitro = |account: &yapfast_discord::service::Account| account.premium_type > 0;
                let nitro = self.app.snapshot.account.as_ref().is_some_and(nitro);
                let servers = self.app.snapshot.servers.iter();
                let mut servers: Vec<_> = servers
                    .filter(|server| nitro || server.id == open.guild)
                    .map(|server| (server.name.clone(), server.stickers.clone()))
                    .collect();
                servers.sort_by_key(|(name, _)| *name != open.server);
                self.list("Stickers".into(), async move |discord| {
                    let packs = discord.sticker_packs().await?;
                    let mut items = Vec::new();
                    for (name, stickers) in &servers {
                        items.extend(sticker_items(name, stickers));
                    }
                    for pack in &packs {
                        items.extend(sticker_items(&pack.name, &pack.stickers));
                    }
                    Ok(items)
                });
            }
            Action::Sticker(id) => {
                let reply = match std::mem::take(&mut self.app.mode) {
                    Mode::Reply { id, .. } => Some(id),
                    _ => None,
                };
                self.ask("", async move |discord| {
                    let reply = reply.as_deref();
                    discord
                        .send_sticker(&open.guild, &open.id, &id, reply, true)
                        .await
                });
            }
            Action::PickFrom(message, custom_id) => self.app.pick_from(&message, &custom_id),
            Action::SendPicks => {
                if let Some((message, field)) = self.app.picking.take() {
                    self.act_here(Action::Press {
                        message,
                        custom_id: field.custom_id,
                        kind: field.kind,
                        values: Some(field.values),
                    });
                }
            }
            Action::Command(typed) => match self.app.plugin_command(&typed) {
                Some((plugin, invocation)) => {
                    if let Some(plugins) = &mut self.app.plugins {
                        plugins.run_command(&plugin, invocation);
                    }
                }
                None => self.commands(open, typed, true),
            },
            Action::Commands(typed) => self.commands(open, typed, false),
            Action::Pins => self.list("Pinned messages".into(), async move |discord| {
                let pins = discord.pins(&open.guild, &open.id).await?;
                Ok(pins.iter().map(found_item).collect())
            }),
            Action::Search(text) => {
                self.list(format!("Found for “{text}”"), async move |discord| {
                    let channel = guild.is_none().then_some(&*open.id);
                    let found = discord
                        .search(&open.guild, channel, &text, search::Sort::Newest, 0, &|| {})
                        .await?;
                    match found {
                        Searched::Found(found) => {
                            Ok(found.messages.iter().map(found_item).collect())
                        }
                        Searched::Indexing => {
                            bail!("Discord is still reading this. Try again soon.")
                        }
                    }
                });
            }
            _ => {}
        }
    }

    /// Saves files among the downloads.
    fn save(&mut self, files: Vec<(String, String)>) {
        /// More than Discord takes from anyone.
        const LIMIT: u64 = 1 << 30;
        let Some(folder) = self.downloads.clone() else {
            self.app.notice = Some("This computer has no folder for downloads.".into());
            return;
        };
        self.app.notice = Some("Downloading…".into());
        self.spawn(async move |discord| {
            let mut saved = Vec::new();
            for (name, address) in files {
                let done = async {
                    let path = files::claim(&folder, &name)?;
                    let got = discord.save_attachment(&address, &path, LIMIT).await;
                    if let Err(error) = got {
                        let _ = std::fs::remove_file(&path);
                        return Err(error);
                    }
                    files::mark(&path);
                    Ok(path)
                };
                match done.await {
                    Ok(path) => saved.push(path.display().to_string()),
                    Err(error) => {
                        return Some(Done::Said(format!("Could not save {name}: {error}")));
                    }
                }
            }
            Some(Done::Said(format!("Saved {}", clean(&saved.join(", ")))))
        });
    }

    fn commands(&mut self, place: Place, typed: String, run: bool) {
        self.app.waiting = !run;
        self.spawn(async move |discord| {
            let guild = (place.guild != PRIVATE).then_some(&*place.guild);
            let index = discord.command_index(guild, &place.id).await;
            Some(Done::Commands {
                place,
                typed,
                run,
                index,
            })
        });
    }

    /// Runs the command `typed`, or says why it can't be: it's never sent as
    /// a message, which others would read.
    fn run_command(&self, index: &CommandIndex, place: &Place, typed: &str) -> Result<()> {
        // shortcut: Discord says which commands this account may not use, as
        // it refuses them; CommandIndex::usable could hide them from the list.
        let slash = index
            .commands
            .iter()
            .filter(|known| known.kind == commands::CHAT_INPUT);
        let variants = slash.flat_map(|command| command.variants());
        let (variant, rest) = slash::find(variants, typed)
            .context("No app has this command here. Start with a space to send it as text.")?;
        let (options, files) =
            slash::options(&variant, rest, |kind, name| self.app.named(kind, name))
                .map_err(|error| anyhow!(error))?;
        let names = files.iter().filter_map(|path| path.file_name());
        let command = CommandUse {
            nonce: nonce(),
            guild: (place.guild != PRIVATE).then(|| place.guild.clone()),
            channel: place.id.clone(),
            application: variant.command.application_id.clone(),
            command: variant.command.to_json().into(),
            options,
            target: None,
            files: names
                .map(|name| name.to_string_lossy().into_owned())
                .collect(),
        };
        self.ask("", async move |discord| {
            match discord.run_command(command, files).await? {
                true => Ok(()),
                false => bail!("the app didn't answer"),
            }
        });
        Ok(())
    }

    fn take_done(&mut self, done: Done) {
        if matches!(done, Done::Sent(_)) && self.app.notice.as_deref() == Some(SENDING) {
            self.app.notice = None;
        }
        match done {
            // One stopped may still have had something to say.
            Done::Linking(step) if self.app.linking.is_some() => self.app.linking = Some(step),
            Done::Linking(_) | Done::LoggedOut => {}
            Done::Linked(Ok(session)) => self.become_account(session.start()),
            Done::Linked(Err(error)) => {
                self.stop_linking();
                self.app.notice = Some(format!("Not linked: {error}"));
            }
            Done::Newest(channel, page) if self.app.is_open(&channel) => match page {
                Ok(page) => {
                    self.app.newest_page(page);
                    self.mark_read();
                }
                Err(error) => {
                    self.app.loading = false;
                    self.app.notice = Some(format!("Could not load messages: {error}"));
                }
            },
            Done::Older(channel, page) if self.app.is_open(&channel) => match page {
                Ok(page) => self.app.older_page(page),
                Err(error) => {
                    self.app.loading = false;
                    self.app.notice = Some(format!("Could not load older messages: {error}"));
                }
            },
            // The gateway tells of it too, sooner or later than this.
            Done::Sent(message) => {
                self.app.den.cheer();
                if self.app.is_open(&message.channel_id) {
                    self.app.add(*message);
                }
            }
            Done::Unsent {
                channel,
                text,
                files,
                edit,
                reason,
            } => self.app.give_back(&channel, text, files, edit, reason),
            Done::Copied(channel, copied) => match copied {
                // Not in a channel gone to meanwhile, whose people differ.
                _ if !self.app.is_open(&channel) => {}
                Ok(Copied::Files(files)) => self.app.attach(files),
                Ok(Copied::Text(text)) => self.app.paste(&text),
                Err(error) => self.app.notice = Some(format!("Nothing was pasted: {error}")),
            },
            Done::Said(text) => {
                self.app.waiting = false;
                self.app.notice = Some(text);
            }
            // A key pressed meanwhile says it's no longer waited for.
            Done::Menu(menu) => {
                if std::mem::take(&mut self.app.waiting) {
                    self.app.push_menu(menu);
                }
            }
            Done::FormSent => {
                self.app.form = None;
                self.app.notice = Some("Sent.".into());
            }
            Done::Posted(place) => {
                self.app.form = None;
                self.app.posting = None;
                self.app.notice = None;
                self.app.show(place);
                self.act(Action::Open);
            }
            Done::Roles(guild, Ok(roles)) => {
                self.app.roles = Some((guild.clone(), roles));
                match std::mem::take(&mut self.app.waiting) {
                    true => self.app.show_menu(menu::Page::Roles(guild)),
                    false => self.app.refresh_menu(),
                }
            }
            Done::Roles(_, Err(error)) => {
                self.app.waiting = false;
                self.app.notice = Some(format!("Could not load the roles: {error}"));
            }
            Done::RoleSaved(guild, saved) => {
                self.app.saving_role = false;
                if let Err(error) = saved {
                    self.app.notice = Some(format!("Not saved: {error}"));
                    // It shows as changed already.
                    self.fetch_roles(guild);
                }
            }
            Done::Invited(link) => {
                self.app.notice = Some(match self.copy(link.clone()) {
                    Ok(()) => format!("Copied {link}"),
                    Err(_) => link,
                });
            }
            Done::Plugin(notice) => self.take_plugin(*notice),
            Done::Picture(key, picture) => self.app.pictures.take(&key, picture),
            Done::Direct(channel) => {
                self.app.awaited = Some(channel);
                self.open_awaited();
            }
            Done::Commands {
                place,
                typed,
                run: true,
                index,
            } => {
                let run = index.and_then(|index| self.run_command(&index, &place, &typed));
                if let Err(error) = run {
                    self.app
                        .give_back(&place.id, typed, Vec::new(), None, error.to_string());
                }
            }
            Done::Commands { typed, index, .. } => match index {
                Ok(index) if std::mem::take(&mut self.app.waiting) => {
                    let mut items = own_commands::items(&typed);
                    items.extend(self.app.plugin_command_items(&typed));
                    items.extend(command_items(&index, &typed));
                    let page = menu::Page::Answer("Commands".into());
                    self.app.push_menu(Menu::new(page, items));
                }
                Ok(_) => {}
                Err(error) => {
                    self.app.waiting = false;
                    self.app.notice = Some(format!("Could not list the commands: {error}"));
                }
            },
            // An answer for a channel left since.
            Done::Newest(..) | Done::Older(..) => {}
        }
    }
}

impl Client {
    /// Shows the DM waited for, once it's listed.
    fn open_awaited(&mut self) {
        let Some(channel) = &self.app.awaited else {
            return;
        };
        if let Some(place) = self.app.direct_with(channel) {
            self.app.show(place);
            self.act(Action::Open);
        }
    }
}

/// Tags people `text` names whom only Discord knows of here, as a big server's
/// members mostly are.
async fn tag_others(discord: &Discord, names: &SharedNames, guild: &str, text: String) -> String {
    /// Discord answers in well under this, and the message waits for it.
    const WAIT: Duration = Duration::from_secs(2);
    if guild == PRIVATE || !text.contains('@') {
        return text;
    }
    let mut found = Vec::new();
    for word in tag(&text, &[]).unknown.iter().take(3) {
        let asked = tokio::time::timeout(WAIT, discord.search_members(guild, word)).await;
        let Ok(Ok(ids)) = asked else { continue };
        let names = names.read();
        found.extend(ids.into_iter().map(|id| {
            let username = names.username(&id).unwrap_or_default().to_owned();
            let name = names.name(guild, &id).unwrap_or_default().to_owned();
            (id, name, username)
        }));
    }
    tag(&text, &found).text
}

/// A page of the audit log: each entry to copy, over what it changed.
fn audit_items(log: &serde_json::Value, server: &MarkedServer) -> Vec<Item> {
    let page = AuditLogPage::read(log, server);
    let words = |words: &AuditWords| -> String {
        let words = words.spans().map(|span| match span {
            AuditSpan::Text(text) | AuditSpan::Bold(text) => text.to_owned(),
            AuditSpan::Time(seconds) => time(seconds as i64),
        });
        words.collect()
    };
    let mut items = Vec::new();
    for row in &page.rows {
        let title = words(&row.title);
        let copy = Pick::Do(Action::Copy(title.clone()));
        items.push(Item::new(title, time(row.end as i64), copy));
        for line in &row.lines {
            let mut text = format!("    {}", words(&line.words));
            if !line.items.is_empty() {
                text = format!("{text} {}", line.items.join(", "));
            }
            items.extend(
                text::wrap(&clean(&text), 72, true)
                    .iter()
                    .map(Item::heading),
            );
        }
    }
    if let Some(last) = page.rows.last().filter(|_| page.older) {
        let older = Action::Audit(server.id.clone(), Some(last.id.to_string()));
        items.push(Item::new("Older…", "", Pick::Do(older)));
    }
    items
}

fn time(seconds: i64) -> String {
    let time = chrono::DateTime::from_timestamp(seconds, 0).unwrap_or_default();
    let time = time.with_timezone(&chrono::Local);
    time.format("%Y-%m-%d %H:%M").to_string()
}

fn sticker_items(of: &str, stickers: &[yapfast_discord::stickers::Sticker]) -> Vec<Item> {
    let known = stickers.iter().filter(|sticker| !sticker.unavailable);
    let mut items: Vec<_> = known
        .map(|sticker| {
            let pick = Pick::Do(Action::Sticker(sticker.id.clone()));
            Item::new(&sticker.name, &sticker.tags, pick).picturing(sticker.picture())
        })
        .collect();
    if !items.is_empty() {
        items.insert(0, Item::heading(of));
    }
    items
}

fn found_item(message: &Message) -> Item {
    let place = message.attachments.len();
    let files = if place > 0 {
        format!(" [{place} files]")
    } else {
        String::new()
    };
    let time = time(message.timestamp() as i64);
    let label = format!("{}: {}{files}", message.author, message.content);
    // What was found is read here; the channel stays where it was.
    Item::new(label, time, Pick::Nothing)
}

fn command_items(index: &CommandIndex, typed: &str) -> Vec<Item> {
    let slash = index
        .commands
        .iter()
        .filter(|known| known.kind == commands::CHAT_INPUT);
    let items = slash
        .flat_map(|command| command.variants())
        .filter_map(|variant| {
            let name = format!("/{}", variant.name());
            if !name.starts_with(typed) {
                return None;
            }
            let app = index.app(&variant.command.application_id);
            let app = app.map_or("", |app| &app.name);
            let label = format!("{name} {}", slash::usage(&variant));
            let note = format!("{} ({app})", variant.description);
            Some(Item::new(label, note, Pick::Fill(slash::typed(&name))))
        });
    let mut items: Vec<_> = items.collect();
    if items.is_empty() {
        items.push(Item::heading("No app has a command like this here."));
    }
    items
}

fn profile_items(profile: &yapfast_discord::profile::Profile) -> Vec<Item> {
    let mut items = vec![Item::heading(format!(
        "{} ({})",
        profile.name, profile.username
    ))];
    let mut lines = |title: &str, text: &str| {
        if !text.is_empty() {
            items.push(Item::heading(title));
            let text = clean(text);
            let wrapped = crate::text::wrap(&text, 72, true);
            items.extend(wrapped.into_iter().map(Item::heading));
        }
    };
    lines("Pronouns", profile.pronouns.as_deref().unwrap_or_default());
    lines("About", profile.bio.as_deref().unwrap_or_default());
    let servers = profile.mutual_servers.len();
    let friends = profile.mutual_friends.len();
    lines(
        "In common",
        &format!("{servers} servers, {friends} friends"),
    );
    items
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
