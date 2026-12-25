<p align="center"><img src="assets/icons/app/icon.svg" width="96" height="96" alt=""></p>
<h1 align="center">Accord</h1>
<p align="center">A fast, private Discord client in Rust, with plugins, and a second one for your terminal.</p>

Accord is a modified version of [Yapfast](https://github.com/yapfast/yapfast), whose
authors wrote nearly all of it. It has no browser engine: it speaks Discord's API itself
and draws its own window. Forked and first changed on 23 December 2026.

> [!WARNING]
> Third-party clients are against Discord's Terms of Service, and could cost you your
> account. Accord isn't made or endorsed by Discord. Don't use it with an account you
> can't lose.

![Accord in a terminal: a call with Bob, and a message with a picture](assets/images/terminal.png)

<p align="center">
  <img src="assets/images/features/voice.webp" width="49%" alt="A call in the window">
  <img src="assets/images/features/themes.webp" width="49%" alt="Themes in the window">
</p>
<p align="center"><sub>Above, the terminal with sample people. Below, the window, in Yapfast's own pictures.</sub></p>

## What's in it

- **The window**, `accord`: servers, DMs, threads, forums, voice, video, screen sharing,
  themes and the rest of [what Yapfast does](docs/discord/README.md).
- **The terminal**, `accord-tui`: channels, DMs, calls, screen sharing and cameras from the
  keyboard, with real pictures where the terminal draws them, and files dropped in and
  saved. It shares the window's login. See [the keys](docs/terminal.md).
- **Plugins**, in **Settings → Plugins**: browse the catalog, install from a Git address,
  or load a folder of your own. They are JavaScript, each in its own sandboxed runtime
  with the permissions you agreed to. See [writing a plugin](docs/plugins/sdk.md) and
  the examples in [`plugins/`](plugins).

## The terminal in a minute

| Press | To |
| --- | --- |
| `/` | See the commands: `/settings`, `/dm Bob`, `/call`, `/help` |
| Ctrl+K | Go to a channel or DM by name |
| Ctrl+N | Go to the next channel with something new |
| Click, scroll | Open channels, pick messages; Shift and drag selects text |
| `@name`, Enter | Tag someone |
| Drop a file, or Alt+V | Send a file or a copied picture |
| ↑, then Enter | Do anything with a message: reply, react, vote, save its files |
| F5 | Call the open DM, answer a call, or join one going on |
| F2, F4 | Turn the microphone on or off, leave the call |
| F7, F8, F9 | Watch a screen, share yours, turn the camera on |
| `/account` | Switch accounts, or link another |
| `/buddy` | Hatch an egg |
| F1 | Every command, server settings and plugins |
| Ctrl+Q | Quit |

[All the keys](docs/terminal.md), and [what has changed](CHANGELOG.md).

## What Accord changes

- A terminal client.
- Nobody sees you typing, unless you turn that on in **Settings → Messages**.
- It never asks for updates: Yapfast's would replace it, and it has none of its own yet.
- A name, icon, data folder, login entry and link scheme of its own, so it can sit beside
  Yapfast without sharing anything.

## Privacy

- No analytics and no crash reports. Your messages go between your PC and Discord.
- You link by QR code or with your account's token, so Accord never sees your password.
  The login stays in your system's credential store. Messages, profiles and previews kept on disk are encrypted
  with a key there; public pictures and Discord's cookies are not.
- Discord itself still sees what any Discord client shows it, including your messages.
- Pictures load from Discord or wherever they're hosted. A plugin can reach only the
  sites it asked for when you installed it.

## Make an installer

On Windows, with Python and the three programs built, in `target\release` here:

```powershell
$env:LK_CUSTOM_WEBRTC = "C:\path\to\webrtc"
python scripts\package-windows.py --installer-from-folder target\release
```

It makes `target\dist\Accord-VERSION-windows-x64-setup.exe`, which installs for you alone,
without administrator rights, and is uninstalled from Windows' settings. It isn't signed,
so Windows warns about it. The [packaging guide](docs/packaging.md) says more.

## Build it

On Windows, with [Rust](https://rustup.rs) and Visual Studio's C++ build tools:

```powershell
scoop install llvm nasm
$env:LIBCLANG_PATH = "$env:USERPROFILE\scoop\apps\llvm\current\bin"
cargo build --release
```

That makes `accord.exe`, `accord-tui.exe` and `yapfast-plugins.exe`, the plugins' helper,
in `target\release`. Keep the three together. Put the source somewhere with a short path,
such as `C:\src\accord`: Microsoft's compiler can't open files past 260 characters, and
the build nests deep. For Linux see [building](docs/building.md).

`accord --preview` opens the window with sample conversations and no account.

The docs in [`docs/`](docs) and the crates' names are still Yapfast's, which keeps its
updates easy to merge: `git fetch upstream`, then merge `upstream/main`.

## License

[GPL-3.0-or-later](LICENSE), as Yapfast is: if you give Accord to others, give them its
source under the same terms. Bundled libraries, fonts and artwork keep
[their own licenses](assets/licenses).
