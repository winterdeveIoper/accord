# Accord in a terminal

`accord-tui` is Discord in a terminal: servers, DMs, friends and calls. It is the
crate `crates/accord-tui`, on the same service (`crates/yapfast-discord`) and call
engine (`yapfast_core::voice`) as the window, and shares the window's login and
encrypted cache.

```sh
accord-tui            # opens, linking by QR code the first time
accord-tui --link     # link another account and use it
accord-tui --unlink   # sign out, and forget the login and cached files
```

| Where | Key | Does |
| --- | --- | --- |
| Anywhere | Ctrl+P or F1 | Every command, narrowed by typing |
| | Ctrl+K | Find a channel or DM by name |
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

An app's command is typed as `/ban user:@name reason:being rude`. What starts with
`/` is never sent as a message; start with a space for that.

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
open over a picture, that picture hides. Hide pictures in the commands stops fetching
them. Spoilers show on the picked message.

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
pictures; `slash.rs` reads commands and `text.rs` cleans and wraps text. `files.rs` takes files in
and saves them. `stage.rs` has screens and cameras, `form.rs` bots' forms, `server.rs` server settings and `plugins.rs`
plugins. `cargo test -p accord-tui` tests them offline; add `-- --ignored` for the test
against the fake Discord, which needs `bun` and a `cargo build` before it.

A picture's rows are lines of text that start with `pictures::MARK`, so they wrap and
scroll with the messages; `ui::draw_pictures` then puts the sixels over them. Screens are
shared and watched in a second process, as in the window: `accord-tui --stream-worker`.
