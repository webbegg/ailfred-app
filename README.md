# Ailfred

A personal macOS menu-bar assistant, written in Rust on the [Rune](https://github.com/anomalyco/rune) GPU UI framework.

Take a shot of any area of the screen, mark it up, and ask about it from a quick input that slides up from the bottom of the screen. The chat with Claude lives in a side panel or its own window, remembers what matters, and can run routines on a schedule.

## Features

- **Shots with marks**: pick an area over the frozen screen, draw arrows, boxes, text or pixelation, then copy it, save it, or attach it to a message.
- **Quick input**: a global shortcut (⌃⌥Space) or `ailfred://toggle` opens a text field that starts or continues the conversation.
- **Chat**: streamed replies with thinking, markdown, agent steps, diffs and questions with options, docked as a side panel or popped out to a window. Conversations are saved and come back from the tray's **Recent** menu.
- **Models**: Claude through the Anthropic API (key kept in the login Keychain) or the installed Claude Code, or [pi](https://github.com/badlogic/pi-mono) with its own tools.
- **Memory**: plain Markdown facts about you, given to the model as it answers ([docs/memory.md](docs/memory.md)).
- **Routines**: read-only instructions pi runs on a schedule, such as a morning brief ([docs/routines.md](docs/routines.md)).
- **Local server**: other apps on the Mac can watch and drive the conversation over [AG-UI](https://docs.ag-ui.com) on `127.0.0.1` ([docs/local-server.md](docs/local-server.md)), and a web view shows it with a React client ([docs/web-view.md](docs/web-view.md)).

## Layout

| Path | What |
| --- | --- |
| `src/` | The app: the windowless host, overlay, quick input, chat, tray and settings |
| `crates/ailfred-core` | What doesn't draw: the conversation model, the engines, turns, memory and routines |
| `crates/ailfred-protocol` | The wire protocol (AG-UI 1.0 events, commands, JSON Schemas, replayable fixtures) |
| `crates/rune-secrets` | Secrets in the OS credential store, for any Rune app |
| `crates/rune-product` | An app's identity per build channel (stable, dev) |
| `crates/rune-login` | Launch at login (`SMAppService`) |
| `web/` | The React client shown in the web view |

## Building

Requires macOS 14+, the Rust toolchain in `rust-toolchain.toml`, and a Rune checkout at `../_references/rune`. Full steps, including signing and a disk image: [docs/install.md](docs/install.md).

```sh
cargo run              # development build (settings under com.ailfred.dev)
scripts/install-mac    # build, sign and install ~/Applications/Ailfred.app
scripts/check          # build, clippy -D warnings, tests: run before every commit
```

## License

[MIT](LICENSE)
