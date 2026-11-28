# Memory

Ailfred remembers what the user tells it about their life (people, the kids' schools,
commitments, dates, preferences, how they want it to help) and gets better as they use it. The
memory is plain Markdown in a folder of the user's: they can read it, edit it, or delete it.

## Where

`<data>/memory/`, where `<data>` is the app's data folder: `~/Library/Application
Support/com.ailfred` (`com.ailfred.dev` for a dev run, `history::app_dir_now()`). Not under pi's
own folder (`com.ailfred/pi`): the memory is the user's, whichever model answers.

The folder is owner-only (0700; an open one is closed up when written to), its files too (0600).
Each write goes to `<file>.new` and is renamed over the file: a crash leaves the old file or the
new one, never half. A file that can't be read as UTF-8 text is never rewritten: remembering or
forgetting fails, saying so, and the file stays as it is.

## Format

- `MEMORY.md`: the summary every run gets. Short facts, one per line, under `## <Topic>`
  headings.
- `topics/<topic>.md`: longer notes on one topic, read on demand. None is written until it has
  something in it.

Each fact is one bullet line:

```
- <fact> (<source>, <YYYY-MM-DD>)
```

`<source>` is `you said` when the user told it, else where it came from (`from Gmail`). The date
is the local day it was saved. For example:

```markdown
## People
- Lina is in Year 3 at Riverside Primary (you said, 2026-11-28)
- Sam is Lina's teacher (you said, 2026-11-28)

## Dates
- Parents' evening is on 4 December (from Gmail, 2026-11-28)
```

Topics to start with: `people` (colleagues, kids, partner, school, teachers), `commitments`
(promised to someone, or waiting on someone), `dates` (birthdays, school dates, deadlines),
`preferences` (how they like things, focus and energy patterns, what derails them), `work`,
`family`. Any other short topic works.

Rules both writers keep:

- **Remember** puts the line under the topic's heading (any case: `people` finds `## People`),
  after its last fact; a new topic gets its heading, first letter upper case, at the end. The
  fact goes on one line (whitespace runs, line breaks too, become one space; a leading `- ` is
  dropped); parentheses are taken out of the source. An empty topic or fact is refused.
- **Forget** takes every fact line (`- ` or `* `) containing the query, any case, out of
  `MEMORY.md` and every topic file, and returns the lines it took. Headings stay. An empty
  query is refused. If any file can't be read, nothing is written.
- Never stored: secrets, passwords, one-time codes, reset links. The models are told so; nothing
  checks the text itself.

## What a model gets

`ailfred_core::memory::contents` (and the extension's copy of it) reads the folder when a run
starts:

- `MEMORY.md (<absolute path>):` and the file, up to 8 KiB, cut after a whole line. Past that, a
  note says it was cut and to read it whole and keep longer notes in topic files.
- `Topic files (read one when it may help):` and each `topics/*.md` by absolute path, by name.
- Nothing at all when both are empty.

## Who writes, and where it goes

- **pi** (the chat's pi): the extension `src/pi_setup/memory.js`, written byte for byte into pi's
  extensions folder (`ailfred-memory.js`) each time pi starts. Always on for now. The folder
  reaches it as `AILFRED_MEMORY` in pi's environment (`pi_setup::memory_tools`); without it the
  extension does nothing. Before each run it fills the `memory` section of pi's system prompt (a
  section, so pi patches only it and the cached prefix stays) with how to use the memory and
  the contents above. It registers `memory_remember {topic, fact, source?}` and
  `memory_forget {query}`. The model is told to save what's stable and useful later and say so
  ("Noted: …"), not one-off details, secrets, codes or links; to read a topic file when it may
  help; to replace a corrected fact (forget, then remember); and to forget when asked. Longer
  notes it writes into a topic file with pi's own `write` and `edit`, in the same line format
  (those files get pi's default mode, inside the owner-only folder).
- **Claude** (the API, Claude Code): `model::system_prompt` adds the contents to the system
  prompt, read as each message is sent (Claude Code gets it again with each run, a resumed
  session too). No tools there: the prompt says it can't change the memory, and to ask the user
  to switch to pi, or edit `MEMORY.md` themselves.
- **The user**: any editor. The format is plain enough to keep.
- `ailfred_core::memory` has `remember`, `forget`, `contents` and `topic_files` in Rust, for the
  memory pane to come and for the tests the two writers share (the extension's writes must be
  the bytes the core writes).

## The guard

The memory changes what every later run is told, so content from outside mustn't write it in
the user's name (`docs/connected-apps.md`):

- Untainted (nothing from the connected apps or the screen came in): `memory_remember` and
  `memory_forget` run without asking.
- Tainted: each asks first, in a dialog titled "allow this change to your memory?", showing the
  topic, the fact and its source, or the query. Declined, or no one to ask: blocked.
- Read-only mode (`AILFRED_CONNECTIONS=readonly`, background runs): both blocked. The memory is
  still given to the model.
- `bash`, `write` and `edit` into the memory folder ask while tainted, as any write does.

## Not done yet

- A memory pane in Settings to read and edit it, and a switch to turn the memory off (it is
  always on in pi for now).
- A reflection routine that goes over recent conversations and tidies the memory (merges,
  moves longer notes to topic files, drops what's stale).
- Saving from the Claude paths (they have no tools).
