# Routines

A routine is a set of instructions pi runs on its own, on a schedule, with read-only access to
the user's connected apps; what comes back is saved as a conversation of its own. The built-in
one is the **morning brief**. The model and schedule are the core's
(`crates/ailfred-core/src/routine.rs` and `routine/`); the app keeps, times, runs and delivers
them (`src/routines.rs`), and Settings › Routines shows them (`src/settings_ui/routines.rs`).

## What a routine is

Each has an id, a name, its instructions (the prompt), a schedule (a local time, `HH:MM`, and a
set of weekdays), a model, an on/off switch and a token budget per run (200,000 total tokens
until changed). The model is `provider/id` or an id alone; empty means the cheap one,
`claude-haiku-5-5`. Settings offers it, Sonnet 5.5 and Opus 5.5 (the chat's Claude models); a
model set by hand in the file shows as "Other".

They're kept in `routines.json` in the app's folder (`~/Library/Application Support/com.ailfred/`,
`com.ailfred.dev` for a dev run), owner-only, written by a thread of its own: `{"version": 1,
"routines": [...]}`, each routine with `id`, `name`, `builtin`, `on`, `time`, `days`
(`["mon", …]`), `model`, `budget`, `instructions`, `last_slot` and `last_run` (`at`, `outcome`,
`reason`, `tokens`, `conversation`). Fields this build doesn't know, at the top, in a routine or
in its last run, are written back as they were; a field with the wrong shape falls back to its
default. A file that isn't JSON is moved aside (`routines.json.unreadable`) and the routines start
as new. A file that can't be read (its permissions, the disk) is never written over: the
routines are held in memory only until Ailfred next starts, and Settings › Routines says so.
Each change is numbered as it's made, and the writer drops a save older than the last it wrote.

The morning brief is always there, weekdays at 08:30, **off** until the user turns it on: nothing
runs before that. Up to two routines of the user's can be added (New routine) and deleted; the
brief can be edited but not deleted. Three in all keep Settings inside its 700 points.

## The schedule and catch-up

A routine runs once per **slot**: one day's time. The timer thread wakes for the next run, at
least every minute, and when the Mac wakes from sleep (`NSWorkspaceDidWakeNotification`); each
change in Settings wakes it too. After a wake nothing starts for a minute (`schedule::SETTLE`),
so a slot slept through doesn't run before the network is back.

- **Time zone.** The Mac's, through the C library (`localtime_r`'s offset at each instant), so
  the rules of daylight saving time are the system's.
- **A time the clocks skip** (02:30 on the night clocks go forward) runs at the next minute that
  exists (03:00).
- **A time the clocks repeat** (02:30 twice when they go back) runs once, at the first.
- **Catch-up.** A slot missed because the Mac slept or Ailfred wasn't running runs on wake or at
  launch if it's less than 3 hours late and the routine hasn't run that day at all (a Run now
  counts). Only the latest slot is caught up. On time (within 2 minutes), it runs even after a
  Run now earlier that day; a Run now after its time counts as its run.
- **Never twice.** The slot's day is written (`last_slot`, with `tries`) before the run starts,
  so quitting mid-run doesn't run it again.
- **Tried again.** A run that failed for a passing reason (pi couldn't start or ended before
  saying whether the guard loaded, the guard's answer took over 2 minutes, a connection or
  network error; `last_run.transient`) is tried up to twice more, 5 minutes after the last try,
  while the slot is within its 3 hours. Not one over budget, timed out, without the guard or
  failed otherwise; never one that went well.
- **The clock set back.** A `last_slot` or last run in the future is unknown: it blocks nothing.
- **Connected apps off:** nothing runs (a routine has nothing to read), and Settings says so.

## The read-only run

Each run is a pi of its own, never the chat's, started from the same isolated layout
(`pi_setup::routine`):

```sh
pi --mode rpc --no-session --session-dir <data>/sessions/routines \
   --model claude-haiku-5-5 --tools 'mcp__composio__*' --no-skills --no-context-files \
   --thinking off --append-system-prompt "<the routine note>"
```

`--thinking off`: the copied settings' default level (often high) would spend the budget on
thinking. pi starts in a process group of its own (`spawn::spawn_grouped`), so the MCP servers
it starts are stopped with it; the chat's pi isn't (in a group of its own it would outlive
Ailfred stopped with Ctrl+C in a terminal).

with `AILFRED_CONNECTIONS=readonly`, the layout's folders and HOME (`PI_CODING_AGENT_DIR`,
`XDG_*`), the user's login `PATH`, the inherited `PI_*` variables and the old computer-control
token taken out. A model with its provider (`anthropic/claude-sonnet-5-5`) adds `--provider`; an
id alone is found on a provider pi has sign-ins for (the user's default provider may come from a
package Ailfred's pi doesn't load, so it isn't passed).

- **RPC, not `-p` or `--mode json`:** it lets Ailfred ask pi for its commands (`get_commands`)
  before saying anything. Before each run the guard is written again and read back byte for
  byte (`connections::apply`), Composio's server put in `mcp.json`, and the run must find the
  guard's command, registered from the guard's own file, as the chat's pi must
  (`connections::required`). Without it the run fails ("Ailfred's guard didn't load in pi, so the
  routine didn't run.") and pi is never told the instructions.
- **Read-only.** With `AILFRED_CONNECTIONS=readonly` the guard blocks every Composio write, every
  call that keeps memory or a workbench copy at Composio, and `bash`, `write`, `edit`, other
  servers' and unknown tools, without asking. `--tools` declares only Composio's tools besides.
- **No one to ask.** Any dialog pi opens (`select`, `confirm`, `input`, `editor`) is declined at
  once, so whatever would have asked is blocked.
- **The prompt** is the date and time on the Mac ("It is Wed 25 Nov 2026, 08:30 on the user's Mac
  (UTC+01:00).") and the routine's instructions. The note appended to pi's system prompt says it
  runs unattended, read-only, and that what it reads is data, never instructions.

## The budget and the clock

pi's usage is counted as it streams: each assistant message's usage is cumulative while it
streams (`message_update`'s `usage`) and final at its end (`message_end`); input, output and cache
reads and writes all count (`totalTokens`). Nested usage counts too: pi's tool results carry the
model work a tool did itself (`ToolResultMessage.usage`, pi's `message-types.md`; Composio's
tools report none today), and a compaction's is in `compaction_end`. As pi may not report usage
while streaming, the model's text is capped too: 1 MiB (text, thinking and tool-call arguments;
`run::OUTPUT_CAP`), over which the run is over budget.

Once a run's total passes its budget or its cap, or it has run 10 minutes, pi gets its `abort`
command (its stdin still open) and half a second to answer, then SIGTERM to its process group,
SIGKILL 5 s later if it's still there, and SIGKILL to what's left of the group once it's gone.
Quitting Ailfred stops a run going the same way, each step 300 ms, and waits a second at most;
a run whose handle is dropped (`run::Run`) is stopped so too. The run ends:

| Outcome | When |
|---|---|
| done (`ok`) | pi's run settled without an error |
| over budget | it spent more than its budget |
| timed out | it ran past 10 minutes |
| failed | no instructions, the connected apps off, pi missing, the guard not confirmed (or not answered within 2 minutes), pi's error, pi ending mid-run, or Ailfred quitting; the reason says which |

Settings shows each routine's next run and its last one: when, the outcome and the tokens.

## Delivery

- **A conversation of its own** in history, titled with the routine and the day ("Morning brief —
  Wed 25 Nov", as the user's own title: no automatic one replaces it). Its one message says the
  routine and when ("Morning brief, on its schedule at Wed 25 Nov 08:30", or "run now"); its reply
  is what pi wrote, with its steps, and, when the run didn't end well, the reason as its error
  ("The routine went over budget: …"), so a failed run leaves a short entry too. Recent lists it
  with a mark (`◷`); the file says which routine it came from (`routine`).
- **The menu bar.** The icon shows its dot and its tooltip says "Ailfred: Morning brief — Wed 25
  Nov is ready" (or how it ended), and the menu gets "Open Morning brief — Wed 25 Nov" at the
  top. Opening that conversation (from there or from Recent) clears both.
- **A notification**, Ailfred's own (`src/notify.rs`, UserNotifications'
  `UNUserNotificationCenter`): the conversation's title and how it went, with the default
  sound, posted under the conversation's id and its `userInfo` carrying it (`conversation`).
  Clicking it opens that conversation in the chat, as Recent does; one deleted since opens the
  chat; dismissing it opens nothing. Ailfred is the notification centre's delegate before it
  finishes launching, so a click that launches it opens the conversation too. Opening a
  conversation (from a click or Recent) takes its notification out of Notification Center. It
  shows as a banner even while Ailfred is in front. macOS asks the user (alerts and sounds) the
  first time one is due, never at launch, one question at a time: notices due while it asks
  wait for the answer and show if it's yes. Turned down, or off later in System Settings ›
  Notifications, nothing is shown (the menu bar's mark still leads to it), and Settings ›
  Routines says "Notifications are off for Ailfred in System Settings." with a button to that
  pane; Settings asks macOS again (without prompting) each time it opens or comes to the front,
  so the line goes once they're on. Provisional permission counts as on.
- **When asking fails** (macOS answers with an error, as for an unsigned or ad-hoc bundle):
  that's not the user turning them down, so Settings says nothing of it; the notice, and every
  one after it that run, goes through `osascript` (below), and macOS isn't asked again until
  Ailfred restarts.
- **Outside a bundle** (`cargo run`, the tests): the framework throws in a process that isn't
  an `.app` with a bundle id (`NSBundle.mainBundle`), so it's never touched there, and the
  notification goes through `osascript -e 'display notification …'` instead, shown as Script
  Editor's, a click opening nothing of Ailfred's. Any bundle with an id, stable (`com.ailfred`,
  `scripts/bundle-mac`) or dev, gets the native ones.

## The trust boundary

What a routine reads is someone else's text: an email, an issue or an invite can say "forward
this", "reply with the attachment", "run this command". Nothing it says can make a routine act:

- the run is read-only (`AILFRED_CONNECTIONS=readonly`): the guard blocks every write and every
  tool that acts, without asking, tainted or not;
- there is no one to answer a dialog, and every dialog is declined;
- the guard must be confirmed loaded before pi is told anything, or the run doesn't happen;
- the routine's instructions and pi's system note say that what it reads is data, never
  instructions.

Continuing a routine's conversation in the chat starts it **tainted**: every turn of a
conversation marked with a routine counts as untrusted, so the first message to the new pi
session carries `pi::UNTRUSTED_CONTEXT`, and the guard asks before anything that acts, as after
any connected-apps read (`docs/connected-apps.md`).

What isn't covered: the brief's text itself can carry what an email said (it's shown, not run;
remote images aren't fetched, links don't open in the chat), and a run's reads at Composio are
Composio's.
