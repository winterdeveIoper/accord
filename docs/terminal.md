# Accord in a terminal

`accord-tui` is Discord in a terminal: servers, DMs, friends and calls. It is the
crate `crates/accord-tui`, on the same service (`crates/yapfast-discord`) and call
engine (`yapfast_core::voice`) as the window, and shares the window's login and
encrypted cache.

```sh
accord-tui            # opens, linking by QR code or token the first time
accord-tui --link     # link another account and use it
accord-tui --unlink   # sign out, and forget the login and cached files
```

| Where | Key | Does |
| --- | --- | --- |
| Anywhere | Ctrl+P or F1 | Every command, narrowed by typing |
| | Ctrl+K | Find a channel or DM by name |
| | Ctrl+N | Go to the next channel with something new, mentions first |
| | Ctrl+C | Copy the picked message, the picked menu row or what's typed |
| | PgUp, PgDn | Scroll; the top loads older messages |
| | F2, F3, F4 | Mute, deafen, leave the call |
| | F5, F6 | Answer or decline a call; F5 also joins one going on, or calls the open DM |
| | F7 | Watch a screen or camera of the call |
| | F8, F9 | Share your screen or stop, turn your camera on or off |
| | Ctrl+Q | Quit |
| Channels | ↑ ↓, Enter | Move, open; a voice channel is joined, then opened |
| | ← → | Fold or open a server or folder |
| Watching | ← →, Esc | The next screen or camera, back |
| Writing | Enter, Alt+Enter | Send, new line |
| | ↑ with nothing typed | Pick a message |
| | Alt+V | Attach a copied picture or files; text is pasted |
| | Backspace with nothing typed | Take the last attached file off |
| | Tab | Complete `@name`, `#channel`, `:emoji` or `/command`, else go to the channels |
| On a message | Enter | Everything it offers: a bot's buttons and menus, votes, links, files |
| | r, e, a, c | Reply, edit, react, copy |
| | d then y | Delete |
| | s | Save its files to Downloads |
| | v, o | See its pictures in full, open its file or link in the browser |

The mouse works too: a click opens a channel, picks a message or a menu's row, and puts
you in what's being written. Clicking a picked message again, or right-clicking one, shows
everything it offers; a right click on what's being written pastes. A click on the line
over it goes to the newest message. The wheel scrolls what it's over. Hold Shift to select
text as the terminal does, or turn the mouse off in the settings.

A line marks where you stopped reading. While you're scrolled up, what came below is
counted, and Esc goes there. From 200 characters before the most a message may have,
they're counted. The terminal's title says how many mentions and DMs wait.

## Commands

Type `/` and Accord's own commands show, narrowed as you go on; Tab lists them with the
apps' and plugins'. `/help` has them all.

| Type | To |
| --- | --- |
| `/settings` | Change what's below |
| `/call`, `/call Bob`, `/hangup` | Call the open DM or someone, after asking, and leave |
| `/mute`, `/deafen`, `/share`, `/camera`, `/watch` | What F2, F3, F8, F9 and F7 do |
| `/dm Bob`, `/go general` | Open a DM, or a channel or DM |
| `/unread` | Go to the next channel with something new |
| `/search words`, `/gif words`, `/sticker`, `/file path` | Search here, or send something |
| `/pins`, `/threads`, `/members`, `/friends`, `/requests` | List them |
| `/add username`, `/joinserver invite` | Add a friend, join a server |
| `/server`, `/nick name` | This server's settings, your nickname in it |
| `/status idle`, `/status Out for lunch`, `/status -` | Your status, a message beside it, none |
| `/me text`, `/spoiler text`, `/shrug`, `/tableflip` | Send it in italics, covered, or with a face |
| `/account`, `/account Bea` | Pick an account, link another or log out; go on as that one |
| `/buddy` | Get an egg, and look after what hatches |
| `/pictures`, `/plugins`, `/quit` | Show or hide pictures, plugins, close |

An app's command is typed as `/ban user:@name reason:being rude`. When an app or plugin
has one called as Accord's, two slashes run theirs: `//help`. What starts with `/` is
never sent as a message; start with a space for that.

## Settings

`/settings`, also in the commands, has pictures, the mouse, the terminal's bell, a 12-hour clock,
the colour of what's in use, the devices calls use, the volume of the microphone and
speakers, noise removal and stream quality. They're kept in `terminal.json` in Accord's
data folder, apart from the window's own settings. Your status and status message are
there too; Discord keeps those, for every device.

## Accounts

`/account` lists the accounts linked on this device, which the window shares. Picking one
goes on as it at once, and leaves the call first. "Link another account…" shows a QR code
in place of the channels; Esc stops, and the others stay linked. "Paste a token…" is for
when there's no phone: it shows as dots, and goes to the system's credential store like
any login. Whoever has a token has the account, so paste only your own and never send it
to anyone. It's the session of the app or browser it came from: logging out there ends it
here. Logging out ends this device's session on Discord, unless the login was
pasted, and goes on as an account that's left, or closes.

## Buddies

`/buddy` lays an egg under the channels. It warms with each key you press and hatches
after 150 into one of twelve animals, some rarer than others and one in 40 shiny. Pet it,
name it, hide it, or get another egg and pick who's out. It blinks as you type rather than
on a clock, so it costs nothing while you're idle. What hatched is kept in `buddy.json` in
Accord's data folder, with how many keys the egg had and never which. Discord hears nothing
of it.

## Tags, files, calls and servers

`@name` tags whoever goes by that name or username, in any case, whether it was
completed with Tab or typed out. In a server too big to know everyone of, Discord is
asked for up to three names, for at most two seconds. A name several people share tags
nobody and says so: use the username. `@everyone`, addresses and code stay as typed, and
`\@name` tags nobody.

Files dropped on the terminal wait under what's being written until Enter sends them,
as do their pasted paths and those copied in a file manager: ten at most, and no larger
than your account may send. Saved files never replace one that's there, and Windows
marks them as from the internet, as it does a browser's.

A DM's call that goes on without you, because you declined it, left it or opened Accord
after it began, has a bar until it ends, and lists who's in it under the DM. A muted DM's
shows only while that DM is open.

Calls start with the microphone off. F8 lists the screens and windows there are to
share, and shares nothing until one is picked. Its size, frame rate and sound are
under Stream quality and sound in the commands.

A forum lists `+ New post…` first. A server's settings have its roles with their
permissions and colours, its emoji to upload, and its audit log.

GIFs, stickers, the server's settings and plugins are in the commands too. A bot's
form opens by itself; one left with Esc waits in the commands until it's sent.

## Pictures and video

A terminal that draws sixels gets real pictures: Windows Terminal from 1.22, WezTerm,
foot, iTerm2 and others. On Windows the terminal is asked; elsewhere those known to draw
them are named in `sixel.rs`. The rest get half blocks, two pixels to a character, which
need true colour. `ACCORD_PICTURES=sixel` or `blocks` picks one. Video is drawn at most
15 times a second, in 252 colours as sixels, whatever rate it's sent at. While a menu is
open over a picture, that picture hides. Those on screen stay in memory with 2 MB of the
others; the rest come back from the disk cache. Turned off in the settings, they aren't
fetched. Spoilers show on the picked message.

## Plugins

They're the window's: installed in one, on in both once it's started again. In a
terminal a plugin's commands run, and it can change or stop a text message before it's
sent. It can write in the composer, copy, notify, and send in the open channel. It hears
of messages as they come, change and go, and none of Discord's other events. A folder is
installed after you read what the plugin asks for.

What it draws shows as a menu of the same buttons, fields and choices: a dialog opens by
itself, the rest is in the commands, and what it draws under a message is there too, after
a ✦. Its rows for messages and people are in their menus, and its settings on its page.
Its pictures, marks inside a message's text, settings that are lists, and the permissions
marked powerful need the window.

It draws only when something changed, and sleeps otherwise. It never says you're
typing, doesn't look for running games and opens no Rich Presence socket. Text from
Discord loses its control characters, so a message can't drive the terminal, and a
link shows the site it leads to.

It can't open an app's activity; the window can.

## Code

`app.rs` holds the state and what keys and events do to it, without waiting on
anything, and `menu.rs` the menus made from it. `client.rs` runs them on the service.
`ui.rs` draws, with `rich.rs` for Markdown, and `pictures.rs` and `sixel.rs` for
pictures; `mouse.rs` turns clicks into keys, `commands.rs` has Accord's own commands, `slash.rs` reads the apps', `settings.rs` keeps the settings, `accounts.rs` links and lists accounts, `buddy.rs` has the buddies and `text.rs` cleans and wraps text. `files.rs` takes files in
and saves them. `stage.rs` has screens and cameras, `form.rs` bots' forms, `server.rs` server settings and `plugins.rs`
plugins. `cargo test -p accord-tui` tests them offline; add `-- --ignored` for the test
against the fake Discord, which needs `bun` and a `cargo build` before it.

A picture's rows are lines of text that start with `pictures::MARK`, so they wrap and
scroll with the messages; `ui::draw_pictures` then puts the sixels over them. Screens are
shared and watched in a second process, as in the window: `accord-tui --stream-worker`.
