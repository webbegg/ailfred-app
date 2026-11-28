# Ailfred: words

One meaning per word, in code, UI copy and prompts alike.

**Shot**:
A capture of an area of the screen, with its marks burned in. Saved as a PNG (named like macOS
screenshots) and put on the clipboard, or attached to a message.
_Avoid_: screenshot (in code), image (for a capture)

**Mark**:
An annotation drawn on a shot: arrow, box, text, pixelation.
_Avoid_: annotation, drawing

**Overlay**:
The full-screen layer over the frozen display where a shot's area is picked and marked.
_Avoid_: capture window

**Quick input**:
The text field that slides up from the bottom of the screen (its shortcut, ⌃⌥Space until changed,
or `ailfred://toggle`). Sending from it starts or
continues the conversation.
_Avoid_: launcher, prompt bar

**Chip**:
A shot attached to the next message, shown small in the quick input or the composer.
_Avoid_: thumbnail, attachment (in UI copy)

**Side panel**:
The chat docked at the side of the screen, in the quick input's window. It slides in and out.
_Avoid_: sidebar, drawer

**Chat window**:
The chat popped out of the side panel into its own macOS window, with a Dock icon while open.
_Avoid_: detached panel

**Chat**:
The conversation's view and state wherever it lives (side panel or chat window): its messages,
replies, draft and chips. It moves between the two whole.

**Conversation**:
The messages and replies since the last Cmd+N. It has an id (`YYYYMMDD-HHMMSS-xxxx`), is kept in a
conversation file, and the last one updated comes back into the chat at launch. One longer than
40 messages opens at its latest 40; **Show earlier**, at the top, brings 40 more each time (the
model always gets the whole conversation).
_Avoid_: session, thread

**Conversation file**:
A conversation on disk: `<id>.json` in `conversations/` under the app's settings folder (owner-only,
written to a `.tmp` and renamed), its shots as `<id>/<n>.png` beside it. Each reply keeps its text
(what any version reads) and its run's AG-UI events with its answers, so steps, diffs and
questions come back; events that don't replay leave it to its text. A damaged field falls back
to its default; a file that won't parse is skipped and left alone. Written by one thread, never
the main one.
_Avoid_: history file, save file

**Recent**:
The tray menu's list of the 10 most recently updated conversations, by title (else the start of
their first message). Picking one stops what streams and loads it into the chat.
_Avoid_: history (in UI copy)

**Title**:
A conversation's short name: asked of a cheap model (Haiku) once the first reply is done, unless
the user wrote one (`title_by_user`), which always wins. No title (a failed or slow call) shows
the start of the first message instead.
_Avoid_: name, subject

**Message**:
What the user sent: text and its shots. One sent while a reply streams is **queued**: pi reads it
in the run going (steered), its reply starting there; Claude gets it once the reply ends (a reply
ending in a question waits for the answer first). Stop sends the first queued one at once, and
what pi hadn't read goes again on its own once pi has stopped; one pi had read just before
stops with the run. A queued message is saved; quitting leaves it interrupted.

**Reply**:
The model's answer to one message, streamed in parts: thinking, text (markdown), agent steps, a
diff, a question with options, an error. A reply is queued, streaming, done, stopped or failed.
One **interrupted** stopped without the user: Ailfred quit, or the model's process ended, as it
streamed; what came stays. The conversation's last one asks "I was interrupted. Continue?":
Continue sends "Continue where you left off." (or asks again when it had said nothing).
_Avoid_: response, completion

**Model**:
What writes the replies, picked in Settings or with the composer's model picker (beside Send;
not a chip): Claude, through the Anthropic API with the user's
key, else through the installed Claude Code; or **pi**, Ailfred's own pi (the core's `pi.rs`, the app's `pi_setup.rs`)
on the model and sign-ins of the user's pi setup, which runs tools and asks its own questions.
Each is a `model::Model`. The mock model (`mock_model.rs`) in tests and with
`AILFRED_MOCK_MODEL=1`.
_Avoid_: agent, backend

**Memory**:
What Ailfred remembers about the user's life, as plain Markdown in `memory/` under the app's
settings folder: `MEMORY.md` (short facts under `## <Topic>` headings, each
`- <fact> (<source>, <YYYY-MM-DD>)`), given to every model as it answers, and longer notes in
`topics/<topic>.md`, read when needed. pi saves and forgets facts with its tools (asking first
once the conversation read a connected app or the screen); Claude only reads it. Settings'
**Remember what I tell you** switch turns it off for every model (the files stay), and its
**memory page** lists the facts, forgets one or everything, and opens the folder
(`docs/memory.md`).
_Avoid_: profile, knowledge base, notes (for the whole)

**Status**:
What Ailfred is doing, app-wide (`status.rs`): idle, starting, thinking, working (on a tool),
needs you (a question), an error, or replied (while the chat was hidden). The menu-bar icon
shows it with a badge, its tooltip in words.
_Avoid_: agent state, activity

**Local server**:
The switch in Settings that lets apps on this Mac show and continue the conversation in the chat
(the same one, over AG-UI on `127.0.0.1`), with the key Ailfred writes for them in `server.json`.
A **client** is such an app (`docs/local-server.md`).
_Avoid_: API, daemon

**Web view**:
A window (menu: **Open Web View**) showing the conversation in the chat with the web page in `web/`, live, the server off or on (`docs/web-view.md`).
_Avoid_: browser window, web client (in UI copy)

**Routine**:
Instructions pi runs on its own on a schedule (a local time on some weekdays), read-only, in a pi
of its own, its result saved as a conversation of its own (`docs/routines.md`). The built-in one
is the **morning brief**, off until turned on.
_Avoid_: job, task, automation

**Host**:
The windowless app at the root (`main.rs`) that owns every window, the tray and the shortcuts.
