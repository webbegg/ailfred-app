use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

/// A fresh memory folder (not made yet) for one test.
fn scratch(name: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let root = std::env::temp_dir().join(format!("ailfred-memory-{}-{name}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root.join("memory")
}

fn summary(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(SUMMARY)).unwrap()
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn remembering_a_fact_writes_it_under_its_topics_heading_with_its_source_and_date() {
    let dir = scratch("remember");
    let line = remember(&dir, "people", "Lina is in Year 3 at Riverside Primary", None, "2026-11-28").unwrap();
    assert_eq!(line, "- Lina is in Year 3 at Riverside Primary (you said, 2026-11-28)");
    assert_eq!(summary(&dir), "## People\n- Lina is in Year 3 at Riverside Primary (you said, 2026-11-28)\n");
}

#[test]
fn a_second_fact_on_a_topic_goes_under_the_same_heading_and_a_new_topic_gets_its_own() {
    let dir = scratch("same-heading");
    remember(&dir, "people", "Lina is in Year 3", None, "2026-11-01").unwrap();
    remember(&dir, "dates", "Parents' evening is on 4 December", Some("from Gmail"), "2026-11-02").unwrap();
    remember(&dir, "People", "Sam is Lina's teacher", None, "2026-11-03").unwrap();
    assert_eq!(
        summary(&dir),
        "## People\n- Lina is in Year 3 (you said, 2026-11-01)\n- Sam is Lina's teacher (you said, 2026-11-03)\n\n## Dates\n- Parents' evening is on 4 December (from Gmail, 2026-11-02)\n"
    );
}

#[test]
fn a_fact_is_kept_to_one_line_and_an_empty_one_is_refused() {
    let dir = scratch("one-line");
    let line = remember(&dir, "  ## work ", "- Stand-up is at 9:30\n  every weekday ", Some(" from (Slack)\n"), "2026-11-28").unwrap();
    assert_eq!(line, "- Stand-up is at 9:30 every weekday (from Slack, 2026-11-28)");
    assert_eq!(summary(&dir), format!("## Work\n{line}\n"));
    assert!(remember(&dir, "work", "  \n ", None, "2026-11-28").is_err());
    assert!(remember(&dir, " # ", "a fact", None, "2026-11-28").is_err());
    assert_eq!(summary(&dir), format!("## Work\n{line}\n"), "nothing written for a refused one");
}

#[test]
fn forgetting_removes_the_matching_lines_from_memory_and_topic_files_and_returns_them() {
    let dir = scratch("forget");
    remember(&dir, "people", "Lina is in Year 3", None, "2026-11-01").unwrap();
    remember(&dir, "people", "Sam is Lina's teacher", None, "2026-11-01").unwrap();
    remember(&dir, "work", "Stand-up is at 9:30", None, "2026-11-01").unwrap();
    std::fs::create_dir_all(dir.join(TOPICS)).unwrap();
    std::fs::write(dir.join("topics/people.md"), "# People\n- Lina loves drawing (you said, 2026-11-01)\n- Max is Lina's friend (you said, 2026-11-01)\n").unwrap();

    let removed = forget(&dir, "LINA").unwrap();
    assert_eq!(
        removed,
        [
            "- Lina is in Year 3 (you said, 2026-11-01)",
            "- Sam is Lina's teacher (you said, 2026-11-01)",
            "- Lina loves drawing (you said, 2026-11-01)",
            "- Max is Lina's friend (you said, 2026-11-01)",
        ]
    );
    assert_eq!(summary(&dir), "## People\n\n## Work\n- Stand-up is at 9:30 (you said, 2026-11-01)\n", "headings stay, only facts go");
    assert_eq!(std::fs::read_to_string(dir.join("topics/people.md")).unwrap(), "# People\n");
    assert_eq!(forget(&dir, "nobody").unwrap(), Vec::<String>::new());
    assert!(forget(&dir, "  ").is_err(), "an empty query would forget everything");
    assert_eq!(forget(&dir, "people").unwrap(), Vec::<String>::new(), "a heading is never a fact");
}

#[test]
fn what_is_injected_is_memory_md_and_the_topic_files_by_absolute_path() {
    let dir = scratch("contents");
    assert_eq!(contents(&dir), "", "nothing remembered: nothing at all");
    remember(&dir, "people", "Lina is in Year 3", None, "2026-11-01").unwrap();
    std::fs::create_dir_all(dir.join(TOPICS)).unwrap();
    std::fs::write(dir.join("topics/work.md"), "- x\n").unwrap();
    std::fs::write(dir.join("topics/family.md"), "- y\n").unwrap();
    std::fs::write(dir.join("topics/notes.txt"), "not a topic").unwrap();
    let text = contents(&dir);
    let summary_path = dir.join(SUMMARY);
    assert_eq!(
        text,
        format!(
            "MEMORY.md ({}):\n## People\n- Lina is in Year 3 (you said, 2026-11-01)\n\nTopic files (read one when it may help):\n- {}\n- {}",
            summary_path.display(),
            dir.join("topics/family.md").display(),
            dir.join("topics/work.md").display()
        )
    );
    assert!(topic_files(&dir).iter().all(|p| p.is_absolute()));
}

#[test]
fn a_memory_md_over_the_cap_is_cut_at_a_line_and_says_where_the_rest_is() {
    let dir = scratch("cap");
    std::fs::create_dir_all(&dir).unwrap();
    let line = format!("- {}\n", "x".repeat(97)); // 100 bytes
    let text = format!("## Long\n{}", line.repeat(100));
    std::fs::write(dir.join(SUMMARY), &text).unwrap();
    let got = contents(&dir);
    let kept = got.split_once(":\n").unwrap().1.split("\n\n[").next().unwrap();
    assert!(kept.len() <= CAP, "{}", kept.len());
    assert!(text.starts_with(&format!("{kept}\n")), "cut at a line boundary");
    assert_eq!(kept.lines().count(), 1 + (CAP - 8) / 100);
    assert!(got.contains("longer than 8 KiB") && got.contains("topic files"), "{got}");

    // Under the cap: whole, no note.
    std::fs::write(dir.join(SUMMARY), "## Short\n- a\n").unwrap();
    assert!(!contents(&dir).contains("KiB"));
}

#[test]
fn the_memory_folder_is_owner_only_and_its_files_too() {
    let dir = scratch("modes");
    remember(&dir, "work", "Stand-up is at 9:30", None, "2026-11-01").unwrap();
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join(SUMMARY)), 0o600);
    std::fs::set_permissions(dir.join(SUMMARY), std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    forget(&dir, "stand-up").unwrap();
    assert_eq!(mode(&dir.join(SUMMARY)), 0o600, "replaced, not rewritten in place");
    remember(&dir, "work", "Retro is on Fridays", None, "2026-11-01").unwrap();
    assert_eq!(mode(&dir), 0o700, "an open one is closed up");
    assert!(!dir.join("MEMORY.md.new").exists());
}

#[test]
fn a_memory_file_that_cant_be_read_is_left_untouched() {
    let dir = scratch("unreadable");
    std::fs::create_dir_all(dir.join(TOPICS)).unwrap();
    // Not UTF-8: it can't be read as text, so it's never rewritten.
    let broken = b"## People\n- caf\xe9\n".to_vec();
    std::fs::write(dir.join(SUMMARY), &broken).unwrap();
    assert!(remember(&dir, "people", "Lina is in Year 3", None, "2026-11-01").is_err());
    assert!(forget(&dir, "caf").is_err());
    assert_eq!(std::fs::read(dir.join(SUMMARY)).unwrap(), broken);

    // An unreadable topic file stops a forget before anything is written.
    std::fs::write(dir.join(SUMMARY), "## People\n- Lina (you said, 2026-11-01)\n").unwrap();
    std::fs::write(dir.join("topics/people.md"), &broken).unwrap();
    assert!(forget(&dir, "lina").is_err());
    assert_eq!(summary(&dir), "## People\n- Lina (you said, 2026-11-01)\n");
    assert_eq!(std::fs::read(dir.join("topics/people.md")).unwrap(), broken);
}

#[test]
fn today_is_a_plain_date() {
    let today = today();
    assert_eq!(today.len(), 10, "{today}");
    assert!(today.chars().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() }), "{today}");
}
