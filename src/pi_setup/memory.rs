//! The user's memory in Ailfred's pi: an extension (`memory.js`) that gives pi's model the memory
//! before each run and the tools to change it (`memory_remember`, `memory_forget`), writing the
//! format `ailfred_core::memory` reads (`docs/memory.md`). Always on for now.

use std::io;
use std::path::Path;
use std::process::Command;

use super::Layout;

/// The extension, written to pi's extensions folder as it is.
pub(super) const EXTENSION: &str = include_str!("memory.js");
const FILE: &str = "ailfred-memory.js";

/// Names the memory folder (`folder`) to pi (`ailfred_core::memory::ENV`) and puts the extension
/// in its extensions folder. Read when pi starts.
pub fn memory_tools(command: &mut Command, layout: &Layout, folder: &Path) -> io::Result<()> {
    command.env(ailfred_core::memory::ENV, folder);
    let dir = layout.agent.join("extensions");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(FILE), EXTENSION)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use ailfred_core::memory;
    use serde_json::{Value, json};

    use super::*;

    /// What the extension does with `steps`, run in `node` as pi runs it, with `folder` as the
    /// memory folder (None: unset). Each step calls a tool (`tool`, `input`) or starts a run
    /// (`run`). Back: the tools it registered (`tools`, with their `parameters`), each call's
    /// result (`results`: its `text`, or its `error`) and each run's memory section (`sections`;
    /// null: none).
    fn memory_with_node(folder: Option<&Path>, steps: &Value) -> Value {
        let dir = crate::pi_setup::tests::scratch("memory-extension");
        std::fs::write(dir.join("memory.mjs"), EXTENSION).unwrap();
        std::fs::write(dir.join("steps.json"), steps.to_string()).unwrap();
        let harness = r#"
import { readFileSync } from "node:fs";
import extension from "./memory.mjs";
const steps = JSON.parse(readFileSync(new URL("./steps.json", import.meta.url), "utf8"));
const tools = {};
const handlers = {};
extension({
  on(name, handler) { (handlers[name] ??= []).push(handler); },
  registerTool(tool) { tools[tool.name] = tool; },
});
const out = { tools: Object.values(tools).map((t) => ({ name: t.name, parameters: t.parameters })), results: [], sections: [] };
for (const step of steps) {
  if (step.tool !== undefined) {
    try {
      const result = await tools[step.tool].execute("t1", step.input, undefined, undefined, {});
      out.results.push({ text: result.content.map((c) => c.text).join("") });
    } catch (e) {
      out.results.push({ error: String(e?.message ?? e) });
    }
  } else {
    // pi's own sections stay; the extension adds its own.
    const systemPromptOptions = { sections: { other: "kept" }, selectedTools: ["read"], cwd: "/data/workspace" };
    for (const handler of handlers.before_agent_start ?? []) {
      await handler({ type: "before_agent_start", messageType: "user", prompt: "hi", images: [], systemPromptOptions }, {});
    }
    if (systemPromptOptions.sections.other !== "kept") throw new Error("another section changed");
    out.sections.push(systemPromptOptions.sections.memory ?? null);
  }
}
process.stdout.write(JSON.stringify(out));
"#;
        std::fs::write(dir.join("harness.mjs"), harness).unwrap();
        let mut node = Command::new("node");
        node.arg(dir.join("harness.mjs")).env_remove(memory::ENV);
        if let Some(folder) = folder {
            node.env(memory::ENV, folder);
        }
        let out = node.output().unwrap_or_else(|e| panic!("this test needs node on PATH (pi runs on it): {e}"));
        assert!(out.status.success(), "node failed: {}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn remember(topic: &str, fact: &str, source: Option<&str>) -> Value {
        let mut input = json!({"topic": topic, "fact": fact});
        if let Some(source) = source {
            input["source"] = json!(source);
        }
        json!({"tool": "memory_remember", "input": input})
    }

    fn forget(query: &str) -> Value {
        json!({"tool": "memory_forget", "input": {"query": query}})
    }

    fn folder(name: &str) -> PathBuf {
        crate::pi_setup::tests::scratch(name).join("memory")
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_memory_extension_is_in_pis_agent_folder_byte_for_byte_and_pi_is_told_the_memory_folder() {
        let root = crate::pi_setup::tests::scratch("memory-install");
        let layout = Layout::under(&root.join("data"));
        let mut pi = crate::pi_setup::command(Path::new("pi"), &layout, &root, &std::ffi::OsString::new(), []);
        memory_tools(&mut pi, &layout, &root.join("memory")).unwrap();
        assert_eq!(std::fs::read(layout.agent.join("extensions/ailfred-memory.js")).unwrap(), EXTENSION.as_bytes());
        let env: Vec<_> = pi.get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned()))).collect();
        assert!(env.contains(&(memory::ENV.to_owned(), Some(root.join("memory").display().to_string()))), "{env:?}");
    }

    #[test]
    fn what_pis_memory_tools_write_is_the_format_the_core_reads_and_writes() {
        let js = folder("memory-contract-js");
        let rust = folder("memory-contract-rust");
        let got = memory_with_node(
            Some(&js),
            &json!([
                remember("people", "Lina is in Year 3 at Riverside Primary", None),
                remember("dates", "Parents' evening is on 4 December", Some("from Gmail")),
                remember("  People ", "- Sam is Lina's\n teacher", Some("you said")),
                remember("work", "Stand-up is at 9:30", Some("from (Slack)")),
                forget("stand-up"),
            ]),
        );
        let today = memory::today();
        memory::remember(&rust, "people", "Lina is in Year 3 at Riverside Primary", None, &today).unwrap();
        memory::remember(&rust, "dates", "Parents' evening is on 4 December", Some("from Gmail"), &today).unwrap();
        memory::remember(&rust, "  People ", "- Sam is Lina's\n teacher", Some("you said"), &today).unwrap();
        memory::remember(&rust, "work", "Stand-up is at 9:30", Some("from (Slack)"), &today).unwrap();
        assert_eq!(memory::forget(&rust, "stand-up").unwrap(), [format!("- Stand-up is at 9:30 (from Slack, {today})")]);

        let written = std::fs::read_to_string(js.join(memory::SUMMARY)).unwrap();
        assert_eq!(written, std::fs::read_to_string(rust.join(memory::SUMMARY)).unwrap(), "the same bytes either side");
        assert_eq!(
            written,
            format!("## People\n- Lina is in Year 3 at Riverside Primary (you said, {today})\n- Sam is Lina's teacher (you said, {today})\n\n## Dates\n- Parents' evening is on 4 December (from Gmail, {today})\n\n## Work\n")
        );
        assert!(got["results"][4]["text"].as_str().unwrap().contains(&format!("- Stand-up is at 9:30 (from Slack, {today})")), "forget says what it removed: {got}");
        // And the core reads what pi wrote.
        assert_eq!(memory::forget(&js, "riverside").unwrap(), [format!("- Lina is in Year 3 at Riverside Primary (you said, {today})")]);
    }

    #[test]
    fn before_each_run_pi_gets_the_memory_as_the_core_reads_it_and_how_to_use_it() {
        let js = folder("memory-section");
        let got = memory_with_node(Some(&js), &json!([{"run": true}, remember("family", "Partner Alex does Tuesday pick-ups", None), {"run": true}]));
        let names: Vec<&str> = got["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["memory_remember", "memory_forget"]);
        let remember_schema = &got["tools"][0]["parameters"];
        assert_eq!(remember_schema["required"], json!(["topic", "fact"]));

        let empty = got["sections"][0].as_str().expect("a section even with nothing remembered");
        let full = got["sections"][1].as_str().unwrap();
        for section in [empty, full] {
            for words in ["memory_remember", "memory_forget", "Noted:", "secrets", "one-time codes", "links", "topic file"] {
                assert!(section.contains(words), "{words}: {section}");
            }
            assert!(section.contains(&js.display().to_string()), "{section}");
        }
        assert!(empty.contains("Nothing remembered yet."), "{empty}");
        assert!(full.ends_with(&memory::contents(&js)), "what the core reads, as it reads it: {full}");
        assert!(full.contains("- Partner Alex does Tuesday pick-ups (you said, "), "{full}");
    }

    #[test]
    fn pis_memory_tools_write_owner_only_and_leave_a_file_they_cant_read_untouched() {
        let js = folder("memory-modes");
        memory_with_node(Some(&js), &json!([remember("work", "Retro is on Fridays", None)]));
        assert_eq!(mode(&js), 0o700);
        assert_eq!(mode(&js.join(memory::SUMMARY)), 0o600);
        assert!(!js.join("MEMORY.md.new").exists());

        let broken = b"## Work\n- caf\xe9\n".to_vec();
        std::fs::write(js.join(memory::SUMMARY), &broken).unwrap();
        let got = memory_with_node(Some(&js), &json!([remember("work", "Demo on Monday", None), forget("caf"), remember("work", " ", None), forget(" ")]));
        for result in got["results"].as_array().unwrap() {
            assert!(result["error"].is_string(), "refused: {got}");
        }
        assert_eq!(std::fs::read(js.join(memory::SUMMARY)).unwrap(), broken);
    }

    #[test]
    fn without_a_memory_folder_named_pi_gets_no_memory_and_no_tools() {
        let got = memory_with_node(None, &json!([{"run": true}]));
        assert_eq!(got["tools"], json!([]));
        assert_eq!(got["sections"], json!([null]));
    }
}
