# Security

## Reporting a vulnerability

Please don't open a public issue. Report it privately through
[GitHub's private vulnerability reporting](https://github.com/webbegg/ailfred-app/security/advisories/new),
with what you found, how to reproduce it, and what it lets an attacker do. You'll get a reply as
soon as possible, and credit in the fix if you want it.

## What matters most

Ailfred is pre-1.0 and only the latest `master` gets fixes. It reads your screen, holds your
Anthropic API key, and lets a model act on your accounts and your Mac, so these are the
boundaries we care about most:

- **Prompt injection through connected apps and the screen.** With pi, an email, issue, invite
  or screenshot can carry someone else's instructions. Ailfred's guard
  (`src/pi_setup/connections_guard.js`) lets Composio's curated reads run, and once the
  conversation has read anything from outside, every tool that acts asks first in a dialog that
  shows exactly what would run. The guard is written and checked byte for byte before each pi
  start, and pi takes no message if it didn't load. Routines run read-only with no one to
  answer a dialog. A way to act without that yes, to hide part of an action from the dialog, or
  to switch the guard off from inside a conversation is a vulnerability. The gaps that are
  known and accepted are listed under "What isn't protected" in
  [docs/connected-apps.md](docs/connected-apps.md) and [docs/memory.md](docs/memory.md).
- **Computer control.** Off until switched on in Settings. Its tools are served on
  `127.0.0.1` with a fresh random token held only in memory; a session lasts at most 30
  minutes and ends with Stop, the tray item or ⌥⇧Esc; risky actions (send, pay, delete, …)
  ask natively; some apps can never be targeted (Ailfred, System Settings, the login and
  authorization prompts, Keychain Access, password managers, Terminal and other script
  runners). A way past those guards is a vulnerability.
- **The local server.** Off until switched on in Settings. It listens on `127.0.0.1` only, with
  a fresh port and a 64-hex-digit token on every start, written owner-only to `server.json`
  and never logged. It refuses a wrong `Host` (DNS rebinding), any request with an `Origin`, and
  a wrong token (compared in constant time). Only Ailfred's own window may answer a question
  from the guard. A way in without the token, or from a web page, is a vulnerability.
- **The web view.** Its page is one inlined file with a Content-Security-Policy that allows
  only its own script and no network at all. It never navigates; links open in the default
  browser, `http:` and `https:` only; the app reads messages from the main frame only.
- **`ailfred://` links.** Any program that can run `open` can send one, so only
  `ailfred://toggle` does anything (it shows or hides the quick input).
- **Secrets and files.** The API key lives in the login Keychain (service `com.ailfred`).
  Conversations, the memory, routines and `server.json` are written owner-only. Claude Code
  gets its system prompt (which includes the memory) through an owner-only file, not its
  arguments. The chat never fetches a remote image a model writes.
- **Child processes.** pi and Claude Code are started with macOS's responsibility disclaimed,
  so they and the commands they run don't inherit Ailfred's Screen Recording permission, and no
  descriptor of Ailfred's besides their pipes reaches them.
