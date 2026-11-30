# Ailfred

A personal macOS menu-bar assistant in Rust on the Rune UI framework: area screenshots with
marks, a quick input that slides up from the bottom of the screen, and a chat (side panel or its
own window) with Claude. Words used here and in the UI: see `CONTEXT.md`.

## Build and check
- `scripts/check` before every commit: build (all targets), clippy with warnings as errors, then
  the tests with settings in a scratch folder. `scripts/check <filter>` runs some tests only.
- `cargo run` runs a dev build (settings under `com.ailfred.dev`). `scripts/install-mac` builds,
  signs and installs `~/Applications/Ailfred.app` (`com.ailfred`) and opens it. Quit one before
  starting the other: they share the global shortcuts. `scripts/bundle-mac` only builds and signs
  the bundle; `scripts/make-dmg` packs it; `scripts/make-signing-identity` makes the local
  signing identity once per Mac. Installing and removing: `docs/install.md`.
- Rune is a path dependency (`../_references/rune`, plus the vendored crates in `[patch]`; the
  commit it was last checked with is in `docs/install.md`). There is no CI: macOS runners are
  slow and costly, and the core is macOS-only too (its spawn disclaims TCC responsibility).
  `scripts/check` is the gate, and `scripts/hooks/pre-push` runs it before every push once
  `git config core.hooksPath scripts/hooks` is set (`git push --no-verify` skips it).

## Layout
- One module per component in `src/`. A big one is `foo.rs` with child files in `src/foo/`
  (`geometry.rs`, `view.rs`, `tests.rs`, …), never `mod.rs`; the root re-exports what others use.
- Logic lives in plain types and functions without `Tx`, `Cx` or a window in their signature, so
  tests can call them; views only draw state and send events back.
- A Cargo workspace: the app at the root, and `crates/ailfred-core` with what doesn't draw: the
  conversation model (`reply.rs`), the engines (`pi.rs`, `mock_model.rs`), `spawn.rs`,
  `turn.rs` and the memory's format (`memory.rs`: read, remember, forget, and the pane's overview, forget a line,
  forget everything; `docs/memory.md`). The core never depends on Rune or `objc2-*`; `main.rs` imports its modules, so
  `crate::reply` and the rest read as before. UI state (text fields) stays in the app.
  `crates/ailfred-protocol` is the wire protocol later clients speak: the core's reply as AG-UI
  1.0 events and back, the commands, JSON Schemas and JSONL fixtures every client replays
  (`UPDATE_FIXTURES=1` rewrites them), a saved reply's events (`saved.rs`) and the messages
  snapshot a joining client gets (`snapshot.rs`). It depends on the core only; the app uses it
  to save replies whole (`src/history/convert.rs`).
  `crates/rune-secrets` keeps secrets in the OS credential store (the login Keychain on macOS)
  behind a `SecretStore` trait, with a `MemoryStore` for tests; it knows nothing of Ailfred, so
  other Rune apps can use it (`src/keychain.rs` is Ailfred's API key on top of it).
  `crates/rune-product` is an app's identity per build channel (name, id, URL scheme, folder:
  `com.ailfred` for stable, `com.ailfred.dev` for dev); the channel comes from the build
  (`AILFRED_CHANNEL`, set by `scripts/bundle-mac`), see `settings::product`.
  `crates/rune-login` is launch at login (`SMAppService`, macOS 13+; unsupported elsewhere for
  now); `src/login.rs` adds Ailfred's log lines.
- `server.rs` (with `src/server/`) is the local server, off until Settings turns it on: other
  apps watch and drive the chat's conversation over AG-UI on `127.0.0.1` (`docs/local-server.md`);
  the chat feeds its hub, its commands reach the chat through the `Host`.
- `web_view.rs` (with `src/web_view/`) is the web view: a WKWebView window showing `web/`'s page, its
  bridge on the server's hub and command checks in-process, no HTTP (`docs/web-view.md`).
- `pi_setup.rs` sets up Ailfred's own pi; `src/pi_setup/` holds the extensions it writes into
  pi's agent folder (plain JavaScript, tested from cargo with `node`): the connected apps'
  guard (`connections_guard.js`, `docs/connected-apps.md`), the memory (`memory.js`,
  `docs/memory.md`) and the latest-screenshot one.
- `settings_ui.rs` (with `src/settings_ui/`) is the Settings window; its routines section and
  editor are `routines.rs`, its memory switch and memory page `memory.rs`.
- `routines.rs` (with `src/routines/`) keeps, times, runs and delivers the routines; what a routine
  is, its schedule, budget and run protocol are the core's `routine.rs` (`docs/routines.md`).
- `main.rs` holds the `Host`: the windowless app that owns the overlay, the quick input, the chat
  window, the tray and the shortcuts, and routes the chat between side panel and window.
- macOS-only calls (`objc2-*`) stay in small modules (`capture.rs`, `login.rs`, `screens.rs`,
  `app_env.rs`).

## Tests
- Names are sentences about behaviour (`a_run_from_the_terminal_keeps_its_settings_apart…`).
- Test-first: see the new test fail, then pass. No mocks of our own code; headless view tests
  use Rune's `Runtime` (`Runtime::new(state, view, size, Env::new(true, 2.0))`, `rt.frame`,
  `rt.elements()`).
- What can't run headless (native windows, the Dock, permissions) gets a log line and a manual
  check, and says so in the commit.
- Refactors change no behaviour and no test.

## Commits and PRs
- Branch `type/description`; commit subjects `type(scope): what the user gets`, in English.
- One PR per finished slice, merged in order.
