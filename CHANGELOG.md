# Changelog

What Accord changes from [Yapfast](https://github.com/yapfast/yapfast) 0.5.1, newest first.

## 24 December 2026

### From Yapfast

Its 146 commits up to `99ef0a2e8`. Those you'd notice most:

- Calls: a dropped call tries again and keeps you muted or deafened, expired voice
  sessions are renewed, and the microphone stays closed in a stage's audience.
- Screen sharing lists every monitor on Windows.
- Private nicknames for people, mention badges coloured by the kind of ping, embeds in
  pins and search results, and app icons that match the theme.
- Spoilers cover the embeds and invites of links inside them.
- Less in the logs: no paths, server replies or addresses.
- `portable.txt` beside the program keeps its data there too.
- Saving games and Spotify to Discord's Recent Activity, off until you turn it on.

### Fixed

- The terminal's QR code shows in the classic Windows console, which Windows 10 opens,
  rather than its colours as text.

### Changed

- The terminal keeps fewer pictures in memory once they're off screen: 17 MB rather than
  24 after going through seven channels full of them, on an account with 120 servers.

### Added

- The mouse in the terminal: click channels, messages and menus, and scroll with the wheel.
  Shift and drag still selects text, and `/settings` turns it off.
- The terminal shows where you stopped reading, counts what comes in while you're scrolled
  up, and counts characters near a message's limit. Ctrl+N or `/unread` goes to the next
  channel with something new, and the terminal's title says how much waits.
- The terminal links an account by its token too, for when there's no phone at hand.
- `/account` in the terminal: switch between linked accounts without closing it, link
  another by QR code, or log out of one.
- `/buddy` in the terminal: an egg that hatches from typing into one of twelve animals.
- A Windows installer with both programs, in Accord's own colours. It no longer starts
  Accord with Windows unless you tick that.
- `/settings` in the terminal: pictures, bell, clock, colour, volumes, noise removal,
  devices and status, kept for next time. 33 more commands, such as `/dm`, `/call`, `/go`
  and `/status`, show as you type `/`.
- The terminal starts calls: F5 in a DM, or Call in a person's menu. It asks first, and
  shows whom it's ringing until they answer.
- F5 joins a DM's call that's going on already: one you declined, left, or that began
  before Accord opened.
- `@name` tags someone without Tab, also those in big servers whom only Discord knows of.
- Files dropped on the terminal, and pictures and files pasted with Alt+V. `s` saves a
  message's files.
- Forum posts, roles with their permissions and colours, emoji uploads and the audit log.
- Plugins' own dialogs, settings, menu rows and lines under messages, in the terminal.

### Fixed

- The call's bar says F2 unmutes while you're muted.
- Lists in the terminal keep their place when you turn round, and scroll only once what's
  picked reaches an edge.

## 23 December 2026

- The fork: a name, icon, data folder, login entry and link scheme of its own. No typing
  notice unless it's turned on, and no checks for updates.
- `accord-tui`, Discord in a terminal: servers, DMs, friends, calls, screens, cameras,
  GIFs, stickers, bots' buttons and forms, and plugins.
