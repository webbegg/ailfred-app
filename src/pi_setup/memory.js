// Ailfred's memory for its pi: what it remembers about the user's life, in plain Markdown they
// can read and edit (docs/memory.md is the contract; `ailfred_core::memory` reads and writes the
// same format).
//
// - Before each run the model gets a `memory` section of the system prompt (a section, not a new
//   prompt, so pi patches only it and the cached prefix stays): how to use the memory, MEMORY.md
//   (cut at a line past CAP) and the topic files by absolute path.
// - memory_remember adds `- <fact> (<source>, <YYYY-MM-DD>)` under `## <Topic>` in MEMORY.md;
//   memory_forget takes every fact matching a query out of MEMORY.md and the topic files, and
//   says which.
// - The folder (AILFRED_MEMORY as the extension loads; unset: no memory, no tools) is owner-only,
//   its files too, each written to `<file>.new` and renamed. A file that can't be read as UTF-8
//   text is never rewritten.
// - Ailfred's guard (connections_guard.js) asks the user before either tool runs in a session
//   that read untrusted content, and blocks both in read-only mode.
//
// Written to pi's agent folder by `pi_setup::memory`; plain JavaScript, node's built-ins only.

import { chmodSync, closeSync, mkdirSync, openSync, readFileSync, readdirSync, renameSync, rmSync, statSync, writeSync } from "node:fs";
import { join, resolve } from "node:path";

// `ailfred_core::memory::ENV`, `SUMMARY`, `TOPICS`, `CAP`, `YOU_SAID`, `TOPIC_NAMES`.
const ENV = "AILFRED_MEMORY";
const SUMMARY = "MEMORY.md";
const TOPICS = "topics";
const CAP = 8 * 1024;
const YOU_SAID = "you said";
const TOPIC_NAMES = ["people", "commitments", "dates", "preferences", "work", "family"];
// The system prompt section it fills.
const SECTION = "memory";

const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const bytes = (text) => Buffer.byteLength(text, "utf8");

// `text` on one line, its runs of whitespace (line breaks too) one space.
const oneLine = (text) => String(text ?? "").split(/\s+/).filter(Boolean).join(" ");
const headingOf = (line) => (line.startsWith("## ") ? line.slice(3).trim() : null);
const startsSection = (line) => line.startsWith("# ") || line.startsWith("## ");
const isFact = (line) => /^\s*[-*] /.test(line);

// A file's text; null when it isn't there. One that can't be read as UTF-8 text throws.
function read(path) {
  let data;
  try {
    data = readFileSync(path);
  } catch (e) {
    if (e?.code === "ENOENT") return null;
    throw new Error(`${path} can't be read, so it was left as it is: ${e?.message ?? e}`);
  }
  try {
    return utf8.decode(data);
  } catch {
    throw new Error(`${path} isn't UTF-8 text, so it was left as it is.`);
  }
}

// `text`'s lines, without their line ends.
function lines(text) {
  if (text === "") return [];
  return text.replace(/\r?\n$/, "").split(/\r?\n/);
}

const joined = (all) => all.map((line) => `${line}\n`).join("");

function ensurePrivateDir(dir) {
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  if ((statSync(dir).mode & 0o077) !== 0) chmodSync(dir, 0o700);
}

// `text` to `path`, readable by the user only: to `<path>.new`, then renamed over it.
function writeOwnerOnly(path, text) {
  const next = `${path}.new`;
  rmSync(next, { force: true });
  try {
    const fd = openSync(next, "wx", 0o600);
    try {
      writeSync(fd, text);
    } finally {
      closeSync(fd);
    }
    renameSync(next, path);
  } catch (e) {
    rmSync(next, { force: true });
    throw e;
  }
}

// `- <fact> (<source>, <date>)`, or null for an empty fact.
function factLine(fact, source, date) {
  const text = oneLine(fact).replace(/^[-*] /, "").trim();
  if (text === "") return null;
  const from = oneLine(String(source ?? "").replace(/[()]/g, ""));
  return `- ${text} (${from === "" ? YOU_SAID : from}, ${date})`;
}

function headingFor(topic) {
  const text = oneLine(topic).replace(/^#+/, "").trim();
  if (text === "") return null;
  const [first, ...rest] = Array.from(text);
  return first.toUpperCase() + rest.join("");
}

function today() {
  const now = new Date();
  const pad = (n) => String(n).padStart(2, "0");
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
}

// `ailfred_core::memory::remember`: the line written, and under which heading.
function remember(dir, topic, fact, source, date) {
  const heading = headingFor(topic);
  if (heading === null) throw new Error("The topic is empty: nothing was remembered.");
  const line = factLine(fact, source, date);
  if (line === null) throw new Error("The fact is empty: nothing was remembered.");
  const path = join(dir, SUMMARY);
  const all = lines(read(path) ?? "");
  const wanted = heading.toLowerCase();
  const at = all.findIndex((l) => headingOf(l)?.toLowerCase() === wanted);
  if (at >= 0) {
    let end = all.findIndex((l, i) => i > at && startsSection(l));
    if (end < 0) end = all.length;
    while (end > at + 1 && all[end - 1].trim() === "") end--;
    all.splice(end, 0, line);
  } else {
    while (all.length > 0 && all.at(-1).trim() === "") all.pop();
    if (all.length > 0) all.push("");
    all.push(`## ${heading}`, line);
  }
  ensurePrivateDir(dir);
  writeOwnerOnly(path, joined(all));
  return { heading, line };
}

// The topic files (`topics/*.md`), by name, with absolute paths.
function topicFiles(dir) {
  const folder = join(resolve(dir), TOPICS);
  let names;
  try {
    names = readdirSync(folder);
  } catch {
    return [];
  }
  return names
    .filter((name) => name.endsWith(".md") && name.length > 3)
    .map((name) => join(folder, name))
    .filter((path) => {
      try {
        return statSync(path).isFile();
      } catch {
        return false;
      }
    })
    .sort();
}

// `ailfred_core::memory::forget`: the lines taken out, in order.
function forget(dir, query) {
  const wanted = oneLine(query).toLowerCase();
  if (wanted === "") throw new Error("The query is empty: nothing was forgotten.");
  const texts = [];
  for (const path of [join(dir, SUMMARY), ...topicFiles(dir)]) {
    const text = read(path);
    if (text !== null) texts.push([path, text]);
  }
  const removed = [];
  for (const [path, text] of texts) {
    const all = lines(text);
    const gone = all.filter((l) => isFact(l) && l.toLowerCase().includes(wanted));
    if (gone.length === 0) continue;
    ensurePrivateDir(dir);
    writeOwnerOnly(path, joined(all.filter((l) => !(isFact(l) && l.toLowerCase().includes(wanted)))));
    removed.push(...gone.map((l) => l.trimEnd()));
  }
  return removed;
}

// MEMORY.md within CAP bytes, cut after a whole line; whether it was cut.
function capped(text) {
  if (bytes(text) <= CAP) return [text, false];
  let end = 0;
  let kept = "";
  for (const line of text.match(/[^\n]*\n|[^\n]+$/g) ?? []) {
    if (end + bytes(line) > CAP) break;
    end += bytes(line);
    kept += line;
  }
  return [kept, true];
}

// `ailfred_core::memory::contents`: what the model gets of the memory, "" for none.
function contents(dir) {
  const summaryPath = join(resolve(dir), SUMMARY);
  let summary = "";
  try {
    summary = read(summaryPath) ?? "";
  } catch {}
  const [cut, wasCut] = capped(summary);
  const kept = cut.trimEnd();
  const topics = topicFiles(dir);
  const parts = [];
  if (kept !== "" || wasCut) parts.push(`${SUMMARY} (${summaryPath}):\n${kept}`);
  if (wasCut) parts.push(`[${SUMMARY} is longer than 8 KiB and was cut here: read it whole for the rest, and keep longer notes in topic files.]`);
  if (topics.length > 0) parts.push(`Topic files (read one when it may help):\n${topics.map((p) => `- ${p}`).join("\n")}`);
  return parts.join("\n\n");
}

// How the model uses the memory in `dir`.
function guidance(dir) {
  const folder = resolve(dir);
  return [
    `You have a memory: the user's own notes about their life, in ${folder}. MEMORY.md is below; longer notes on one topic are in ${join(folder, TOPICS)}/<topic>.md, read when needed.`,
    `- When the user tells you something stable that will help later (people and how they relate to them: colleagues, kids, partner, school, teachers; the kids' schools and schedules; commitments, and who is waiting on whom; dates such as birthdays, school dates and deadlines; preferences, energy and focus patterns, what derails them; how they want you to help), save it with memory_remember and say so in a few words ("Noted: …"). Topics: ${TOPIC_NAMES.join(", ")}, or another short one.`,
    "- Don't save one-off details, secrets, passwords, one-time codes or links.",
    "- When something relevant may be in a topic file listed below, read it first.",
    "- When the user corrects a fact, replace it: memory_forget the old one, then memory_remember the new one.",
    "- When the user asks you to forget something, use memory_forget, and say what was removed.",
    `- Longer notes go in a topic file, one fact per line in the same form as MEMORY.md: "- <fact> (<source>, <YYYY-MM-DD>)".`,
  ].join("\n");
}

const text = (value) => ({ content: [{ type: "text", text: value }], details: {} });

export default function (pi) {
  // Read once, as the extension loads.
  const dir = process.env[ENV];
  if (typeof dir !== "string" || dir.trim() === "") return;

  pi.on("before_agent_start", (event) => {
    const options = event?.systemPromptOptions;
    if (!options) return;
    const remembered = contents(dir);
    options.sections ??= {};
    options.sections[SECTION] = `${guidance(dir)}\n\n${remembered === "" ? "Nothing remembered yet." : remembered}`;
  });

  pi.registerTool({
    name: "memory_remember",
    label: "Remember",
    description: `Save one stable fact about the user's life to their memory (${SUMMARY}), under a topic heading, with where it came from and today's date.`,
    promptSnippet: "Save a stable fact about the user to their memory",
    parameters: {
      type: "object",
      properties: {
        topic: { type: "string", description: `The topic heading it goes under: ${TOPIC_NAMES.join(", ")}, or another short one.` },
        fact: { type: "string", description: "The fact, short, on one line, in the user's terms." },
        source: { type: "string", description: `Where it came from: "${YOU_SAID}" (the default) when the user told you, or e.g. "from Gmail".` },
      },
      required: ["topic", "fact"],
      additionalProperties: false,
    },
    async execute(_id, params) {
      const { heading, line } = remember(dir, params?.topic, params?.fact, params?.source, today());
      return text(`Remembered under ${heading}: ${line}`);
    },
  });

  pi.registerTool({
    name: "memory_forget",
    label: "Forget",
    description: `Remove every fact in the user's memory (${SUMMARY} and the topic files) whose line contains the query, any case. Says what was removed.`,
    promptSnippet: "Remove facts from the user's memory",
    parameters: {
      type: "object",
      properties: {
        query: { type: "string", description: "Words the facts to remove contain, specific enough to match only those." },
      },
      required: ["query"],
      additionalProperties: false,
    },
    async execute(_id, params) {
      const removed = forget(dir, params?.query);
      return text(removed.length === 0 ? "Nothing matched, so nothing was removed." : `Removed:\n${removed.join("\n")}`);
    },
  });
}
