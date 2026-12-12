<div align="center">

# Ailfred

**A personal assistant in the macOS menu bar: shoot part of the screen, mark it, and ask.**

Ailfred is a native macOS app written in Rust on [Rune](https://github.com/anomalyco/rune), a
GPU UI framework. A global shortcut freezes the screen so you can pick an area and mark it up;
another slides a quick input up from the bottom of the screen. The chat answers with Claude or
[pi](https://github.com/badlogic/pi-mono), in a side panel or its own window, and remembers what
matters about you.

![Rust 1.99.1](https://img.shields.io/badge/rust-1.99.1-orange)
![macOS 14+](https://img.shields.io/badge/platform-macOS%2014%2B-lightgrey)
![status: pre-1.0](https://img.shields.io/badge/status-pre--1.0-yellow)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

</div>

> [!NOTE]
> Ailfred is a personal project at version 0.1.0 and changes often. It is macOS only, and it
> builds against a local checkout of Rune, which is itself pre-release. There are no signed or
> notarized releases: you build it from source.

## Why use Ailfred

- **Ask about what's on the screen.** ⇧⌘Space freezes the display; pick an area, draw arrows,
  boxes, text or pixelation, then copy the shot, save it as a PNG, or attach it to a message.
- **A question is one shortcut away.** ⌃⌥Space (or `open ailfred://toggle`) slides up a text
  field that starts or continues the conversation. Both shortcuts can be changed in Settings.
- **One conversation, wherever you look at it.** Streamed replies with thinking, Markdown,
  agent steps, diffs and questions with options, in a side panel or popped out to a window.
  Conversations are saved on disk and come back from the tray's **Recent** menu.
- **Your choice of model.** Claude through the Anthropic API (the key kept in the login
  Keychain, or `ANTHROPIC_API_KEY`) or through the installed Claude Code, or pi, which runs its own tools.
- **Memory in plain Markdown.** Short facts about you in `MEMORY.md`, given to the model as it
  answers. pi saves and forgets them with its tools; you can edit the file in any editor
  ([docs/memory.md](docs/memory.md)).
- **Your accounts, behind a guard.** With pi and [Composio](https://composio.dev), the model can
  read Gmail, Calendar, GitHub, Jira or Slack. Once it has read something from outside, nothing
  that acts runs without your yes, and the dialog shows exactly what would run
  ([docs/connected-apps.md](docs/connected-apps.md)).
- **Routines.** Read-only instructions pi runs on a schedule, such as the built-in morning
  brief (off until you turn it on), each saved as a conversation of its own
  ([docs/routines.md](docs/routines.md)).
- **Computer control, off by default.** When switched on in Settings (it needs the
  Accessibility permission), pi or Claude Code can see the screen and click and type in your
  apps, for a session you allow of up to 30 minutes. Risky actions ask
  first, some apps (System Settings, Terminal, password managers, Ailfred itself) can never be
  targeted, and ⌥⇧Esc stops it at once.
- **Other apps can join in.** A local server, off until you turn it on, lets apps on the same
  Mac watch and drive the conversation over [AG-UI](https://docs.ag-ui.com) on `127.0.0.1`
  ([docs/local-server.md](docs/local-server.md)). A web view window shows the same
  conversation with a React client ([docs/web-view.md](docs/web-view.md)).

## Quick start

You need macOS 14 or later, [rustup](https://rustup.rs) (the pinned toolchain, Rust 1.99.1,
installs itself from `rust-toolchain.toml`), Node.js with npm (for the web view's page and the
tests of pi's extensions), and Python 3 (used by `scripts/bundle-mac`).

For replies you need one of: an Anthropic API key (in Settings, or `ANTHROPIC_API_KEY`),
[Claude Code](https://github.com/anthropics/claude-code) installed (`claude` in `~/.local/bin`,
Homebrew's folder or your `PATH`), or [pi](https://github.com/badlogic/pi-mono) at
`~/.pi/agent/bin/pi` (`AILFRED_PI` points elsewhere). Ailfred installs neither.

Rune is a path dependency, so it has to sit beside this repository as `../_references/rune`:

```sh
mkdir ailfred && cd ailfred
git clone https://github.com/anomalyco/rune _references/rune
git clone https://github.com/webbegg/ailfred-app
cd ailfred-app

cargo run                      # a development build, settings under com.ailfred.dev
AILFRED_MOCK_MODEL=1 cargo run # the same, with a mock model: no key or sign-in needed
```

Under `cargo run` the web view window reads the page from `web/dist/`, so run
`npm --prefix web run build` once first; until then it says the page isn't built.

The commit of Rune that Ailfred was last checked with is in [docs/install.md](docs/install.md),
with what to do when Rune moves on. The first build compiles Rune, so give it a few minutes.

To install it as an app in `~/Applications`, signed so that macOS keeps its Screen Recording
permission across reinstalls:

```sh
scripts/make-signing-identity  # once per Mac: a local "Ailfred Local Signing" certificate
scripts/install-mac            # build, sign, install and open ~/Applications/Ailfred.app
```

The installed app (`com.ailfred`) and a `cargo run` build share the global shortcuts, so quit
one before starting the other. Turn on Screen Recording for Ailfred when macOS asks, then quit
and reopen it; **Settings › Permissions** shows whether it is on. `scripts/make-dmg` packs the app into a disk
image for another Mac. Removing Ailfred and all its data is described in
[docs/install.md](docs/install.md). The installed app logs to `~/Library/Logs/Ailfred.log`.

## How it works

The **Host** in `src/main.rs` is a windowless app that owns the overlay, the quick input, the
chat window, the tray and the shortcuts, and moves the chat between side panel and window.
Logic lives in plain types and functions that tests can call; views only draw state and send
events back. What doesn't draw lives in its own crates, so it can be tested without a window.
The words used in the code and the UI (shot, mark, reply, routine, …) are defined in
[CONTEXT.md](CONTEXT.md).

| Path | What |
| --- | --- |
| `src/main.rs` | The Host: every window, the tray and the shortcuts |
| `src/capture.rs`, `src/marks.rs`, `src/shot.rs` | The overlay: capture, marks, and the finished shot |
| `src/quick_input.rs`, `src/chat.rs`, `src/chat_window.rs`, `src/reply_view.rs` | The quick input, the chat and how replies are drawn |
| `src/model.rs` | Claude through the Anthropic API (`src/model/api.rs`) or Claude Code (`src/model/claude_code.rs`) |
| `src/pi_setup.rs` | Ailfred's own pi, and the extensions it writes into it (`src/pi_setup/*.js`): the connected apps' guard, the memory, and one that sends the model only the latest screenshot while computer control is on |
| `src/computer.rs` | Computer control: the guards, the session and the tools it serves to the model |
| `src/server.rs` | The local server (AG-UI over HTTP on `127.0.0.1`) |
| `src/web_view.rs` | The web view window and its bridge to the page |
| `src/routines.rs` | Keeping, timing, running and delivering routines |
| `src/history.rs`, `src/settings.rs`, `src/settings_ui.rs`, `src/tray.rs` | Saved conversations, settings and their window, the menu-bar menu |
| [`crates/ailfred-core`](crates/ailfred-core) | What doesn't draw: the conversation model, the engines (pi, the mock model), turns, memory and routines |
| [`crates/ailfred-protocol`](crates/ailfred-protocol) | The wire protocol: AG-UI 1.0 events, commands, JSON Schemas and replayable JSONL fixtures |
| [`crates/rune-secrets`](crates/rune-secrets) | Secrets in the OS credential store, for any Rune app |
| [`crates/rune-product`](crates/rune-product) | An app's identity per build channel (stable, dev) |
| [`crates/rune-login`](crates/rune-login) | Launch at login (`SMAppService`) |
| [`web/`](web) | The React client (Vite, TypeScript) shown in the web view |
| [`scripts/`](scripts) | `check`, `install-mac`, `bundle-mac`, `make-dmg`, `make-signing-identity`, and the `pre-push` hook |

## Testing

```sh
scripts/check            # build, clippy with -D warnings, the tests, then the web page's checks
scripts/check <filter>   # only the tests whose names match
```

`scripts/check` builds every target in the workspace, runs clippy with warnings as errors, runs
`cargo test --workspace` with settings in a scratch folder (so tests never touch real ones),
then type checks, tests and builds `web/`. There is no CI: macOS runners are slow and costly,
so `scripts/check` is the gate. `git config core.hooksPath scripts/hooks` makes it run before
every push.

- **Views run headless.** View tests use Rune's `Runtime` to draw a frame and read its
  elements; there are no golden images.
- **The protocol has fixtures.** The JSONL fixtures in `crates/ailfred-protocol/fixtures` are
  checked against the official AG-UI 1.0 schema and replayed by the web page's tests. After a
  deliberate change, `UPDATE_FIXTURES=1 cargo test -p ailfred-protocol` rewrites them.
- **pi's extensions are tested from cargo** by running them with `node`.
- **Rune's patches are checked.** `tests/rune_patches.rs` fails when this workspace's
  `[patch.crates-io]` list drifts from Rune's.
- **Some things need a person.** Native windows, the Dock and macOS permissions can't run
  headless; changes there get a log line and a manual check.

## Status and platforms

- **Pre-1.0.** Version 0.1.0, built for its author's own use. Behaviour, settings files and
  the local server's protocol can change between commits. Several docs list what isn't done
  yet (a memory pane in Settings, tools a local client offers).
- **macOS only.** It needs macOS 14 or later. Capture, computer control, the Keychain and the
  way it starts child processes are macOS APIs, and nothing is built or tested elsewhere.
- **Rune is a local checkout**, not a published crate. Moving to a newer Rune commit is done
  by hand; the commit Ailfred was last checked with is in [docs/install.md](docs/install.md).
- **Not notarized.** A disk image made with `scripts/make-dmg` is signed with the local
  identity only, so another Mac warns about an unidentified developer the first time.

## Documentation

- [docs/install.md](docs/install.md): installing from source, a disk image, shortcuts and links,
  and removing Ailfred with all its data
- [docs/memory.md](docs/memory.md): the memory's format, who writes it, and its guard
- [docs/connected-apps.md](docs/connected-apps.md): Composio, the guard, and what isn't protected
- [docs/routines.md](docs/routines.md): routines, their schedule, budget and read-only runs
- [docs/local-server.md](docs/local-server.md): the local server's HTTP, guards, events and commands
- [docs/web-view.md](docs/web-view.md): the web view, its page and its bridge
- [CONTEXT.md](CONTEXT.md): the words used in the code and the UI, one meaning each
- [CLAUDE.md](CLAUDE.md): the repo's conventions, written for coding agents and useful to humans

## Contributing

Ailfred is a personal project. Issues are welcome: bug reports, feature requests and
questions. Pull requests from outside are not accepted (only collaborators can open them), so
if you have a fix in mind, describe it in an issue. [CONTRIBUTING.md](CONTRIBUTING.md) says how
to file a good one. Security reports go through [SECURITY.md](SECURITY.md), not public issues.

## License

[MIT](LICENSE).

## Acknowledgements

Ailfred is drawn by [Rune](https://github.com/anomalyco/rune) and rune-kit. Its agent engine is
[pi](https://github.com/badlogic/pi-mono), its models are Anthropic's Claude (through the API or
Claude Code), and connected apps go through [Composio](https://composio.dev). Clients speak
[AG-UI](https://github.com/ag-ui-protocol/ag-ui); `crates/ailfred-protocol/spec` holds an
unchanged copy of its MIT-licensed 1.0 JSON Schema. macOS is reached through the
[objc2](https://github.com/madsmtm/objc2) crates, the menu-bar icon through
[tray-icon](https://github.com/tauri-apps/tray-icon), and the web view's page is built with
React and Vite.
