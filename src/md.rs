//! Markdown helpers: editor edits (pure functions on text + selection),
//! export and changelog. Offsets are always UTF-8 byte offsets.

use crate::model::{ChangeKind, Task, Update};
use std::ops::Range;

/// Replace `range` with `text` and then set the selection to `sel`
/// (offsets refer to the new text).
#[derive(Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub sel: Range<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Bold,
    Italic,
    Heading,
    List,
    TaskList,
    Code,
    Link,
    Quote,
}

fn line_start(text: &str, pos: usize) -> usize {
    text[..pos].rfind('\n').map_or(0, |i| i + 1)
}

fn line_end(text: &str, pos: usize) -> usize {
    text[pos..].find('\n').map_or(text.len(), |i| pos + i)
}

struct ListPrefix {
    indent: String,
    marker: String,
    checkbox: bool,
    /// Length of the entire prefix including the space after it.
    len: usize,
}

fn parse_list_prefix(line: &str) -> Option<ListPrefix> {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let indent = &line[..line.len() - trimmed.len()];
    let bytes = trimmed.as_bytes();
    let marker_len = match bytes.first()? {
        b'-' | b'*' | b'+' => 1,
        b'0'..=b'9' => {
            let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
            if matches!(bytes.get(digits), Some(b'.') | Some(b')')) {
                digits + 1
            } else {
                return None;
            }
        }
        _ => return None,
    };
    if bytes.get(marker_len) != Some(&b' ') {
        return None;
    }
    let mut len = indent.len() + marker_len + 1;
    let rest = &trimmed[marker_len + 1..];
    let checkbox = rest.starts_with("[ ] ") || rest.starts_with("[x] ") || rest.starts_with("[X] ");
    if checkbox {
        len += 4;
    }
    Some(ListPrefix {
        indent: indent.to_owned(),
        marker: trimmed[..marker_len].to_owned(),
        checkbox,
        len,
    })
}

fn next_marker(marker: &str) -> String {
    let digits: String = marker.chars().take_while(char::is_ascii_digit).collect();
    match digits.parse::<u64>() {
        Ok(n) if !digits.is_empty() => format!("{}{}", n + 1, &marker[digits.len()..]),
        _ => marker.to_owned(),
    }
}

/// Enter in einer Liste: Liste fortsetzen; leerer Listenpunkt beendet sie.
pub fn list_enter(text: &str, sel: Range<usize>) -> Option<Edit> {
    if sel.start != sel.end || sel.end > text.len() {
        return None;
    }
    let cursor = sel.start;
    let start = line_start(text, cursor);
    let end = line_end(text, cursor);
    let line = &text[start..end];
    let prefix = parse_list_prefix(line)?;
    if cursor < start + prefix.len {
        return None;
    }
    if line[prefix.len..].trim().is_empty() {
        return Some(Edit {
            range: start..end,
            text: String::new(),
            sel: start..start,
        });
    }
    let mut insert = format!("\n{}{} ", prefix.indent, next_marker(&prefix.marker));
    if prefix.checkbox {
        insert.push_str("[ ] ");
    }
    let caret = cursor + insert.len();
    Some(Edit {
        range: cursor..cursor,
        text: insert,
        sel: caret..caret,
    })
}

/// Tab / Shift+Tab: indent or outdent list items (or selected lines).
pub fn indent_lines(text: &str, sel: Range<usize>, outdent: bool) -> Option<Edit> {
    if sel.end > text.len() {
        return None;
    }
    let collapsed = sel.start == sel.end;
    if collapsed
        && !outdent
        && parse_list_prefix(&text[line_start(text, sel.start)..line_end(text, sel.start)])
            .is_none()
    {
        let caret = sel.start + 2;
        return Some(Edit {
            range: sel.start..sel.start,
            text: "  ".into(),
            sel: caret..caret,
        });
    }
    let last = if !collapsed && sel.end > 0 && text.as_bytes()[sel.end - 1] == b'\n' {
        sel.end - 1
    } else {
        sel.end
    };
    let start = line_start(text, sel.start);
    let end = line_end(text, last);
    let mut out = String::new();
    let mut first_delta: isize = 0;
    let mut total_delta: isize = 0;
    for (index, line) in text[start..end].split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let delta: isize = if outdent {
            let remove = if line.starts_with('\t') {
                1
            } else {
                line.bytes().take(2).take_while(|b| *b == b' ').count()
            };
            out.push_str(&line[remove..]);
            -(remove as isize)
        } else {
            out.push_str("  ");
            out.push_str(line);
            2
        };
        if index == 0 {
            first_delta = delta;
        }
        total_delta += delta;
    }
    if out == text[start..end] {
        return None;
    }
    let sel = if collapsed {
        let caret = (sel.start as isize + first_delta).max(start as isize) as usize;
        caret..caret
    } else {
        start..(end as isize + total_delta) as usize
    };
    Some(Edit {
        range: start..end,
        text: out,
        sel,
    })
}

/// Automatic closing of brackets/backticks while typing.
pub fn auto_pair(text: &str, sel: Range<usize>, typed: char) -> Option<Edit> {
    if sel.end > text.len() {
        return None;
    }
    let closer = match typed {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '`' => '`',
        ')' | ']' | '}' => typed,
        _ => return None,
    };
    let collapsed = sel.start == sel.end;
    let next = text[sel.end..].chars().next();
    let prev_two = &text[..sel.start];
    if collapsed && matches!(typed, ')' | ']' | '}') {
        return (next == Some(typed)).then(|| Edit {
            range: sel.start..sel.start,
            text: String::new(),
            sel: sel.start + 1..sel.start + 1,
        });
    }
    if matches!(typed, ')' | ']' | '}') {
        return None;
    }
    if collapsed && typed == '`' {
        if next == Some('`') {
            return Some(Edit {
                range: sel.start..sel.start,
                text: String::new(),
                sel: sel.start + 1..sel.start + 1,
            });
        }
        if prev_two.ends_with("``") {
            return None;
        }
    }
    if collapsed && next.is_some_and(|c| !c.is_whitespace() && !")]}`".contains(c)) {
        return None;
    }
    let inner = &text[sel.clone()];
    let replacement = format!("{typed}{inner}{closer}");
    let new_sel = if collapsed {
        sel.start + 1..sel.start + 1
    } else {
        sel.start + 1..sel.start + 1 + inner.len()
    };
    Some(Edit {
        range: sel,
        text: replacement,
        sel: new_sel,
    })
}

/// Pasting a URL over selected text creates a link.
pub fn paste_link(text: &str, sel: Range<usize>, clipboard: &str) -> Option<Edit> {
    let url = clipboard.trim();
    let is_url = (url.starts_with("http://") || url.starts_with("https://"))
        && !url.chars().any(char::is_whitespace);
    if sel.start == sel.end || sel.end > text.len() || !is_url {
        return None;
    }
    let label = &text[sel.clone()];
    let replacement = format!("[{label}]({url})");
    let caret = sel.start + replacement.len();
    Some(Edit {
        range: sel,
        text: replacement,
        sel: caret..caret,
    })
}

fn inline_wrap(text: &str, sel: Range<usize>, marker: &str) -> Edit {
    let (start, end) = (sel.start, sel.end);
    let before = &text[..start];
    let after = &text[end..];
    if start != end && before.ends_with(marker) && after.starts_with(marker) {
        // Entfernen
        let inner = text[start..end].to_owned();
        let from = start - marker.len();
        return Edit {
            range: from..end + marker.len(),
            sel: from..from + inner.len(),
            text: inner,
        };
    }
    let inner = &text[start..end];
    let replacement = format!("{marker}{inner}{marker}");
    let new_sel = start + marker.len()..start + marker.len() + inner.len();
    Edit {
        range: start..end,
        text: replacement,
        sel: new_sel,
    }
}

fn line_prefix(text: &str, sel: Range<usize>, prefix: &str) -> Edit {
    let last = if sel.end > sel.start && text.as_bytes()[sel.end - 1] == b'\n' {
        sel.end - 1
    } else {
        sel.end
    };
    let start = line_start(text, sel.start);
    let end = line_end(text, last);
    let lines: Vec<&str> = text[start..end].split('\n').collect();
    let all_prefixed = lines.iter().all(|line| line.starts_with(prefix));
    let mut out = String::new();
    let mut first_delta: isize = 0;
    let mut total: isize = 0;
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let delta = if all_prefixed {
            out.push_str(&line[prefix.len()..]);
            -(prefix.len() as isize)
        } else if line.starts_with(prefix) {
            out.push_str(line);
            0
        } else {
            out.push_str(prefix);
            out.push_str(line);
            prefix.len() as isize
        };
        if index == 0 {
            first_delta = delta;
        }
        total += delta;
    }
    let new_sel = if sel.start == sel.end {
        let caret = (sel.start as isize + first_delta).max(start as isize) as usize;
        caret..caret
    } else {
        start..(end as isize + total) as usize
    };
    Edit {
        range: start..end,
        text: out,
        sel: new_sel,
    }
}

/// Toolbar: applies a format to the selection.
pub fn apply_format(text: &str, sel: Range<usize>, format: Format) -> Edit {
    let sel = sel.start.min(text.len())..sel.end.min(text.len());
    match format {
        Format::Bold => inline_wrap(text, sel, "**"),
        Format::Italic => inline_wrap(text, sel, "*"),
        Format::Code => inline_wrap(text, sel, "`"),
        Format::Heading => line_prefix(text, sel, "## "),
        Format::List => line_prefix(text, sel, "- "),
        Format::TaskList => line_prefix(text, sel, "- [ ] "),
        Format::Quote => line_prefix(text, sel, "> "),
        Format::Link => {
            let inner = if sel.start == sel.end {
                "Text"
            } else {
                &text[sel.clone()]
            };
            let replacement = format!("[{inner}](https://)");
            // With a selection: select the URL, otherwise the placeholder "Text".
            let new_sel = if sel.start == sel.end {
                sel.start + 1..sel.start + 1 + inner.len()
            } else {
                let url_start = sel.start + inner.len() + 3;
                url_start..url_start + "https://".len()
            };
            Edit {
                range: sel,
                text: replacement,
                sel: new_sel,
            }
        }
    }
}

/// Writes the new state of a task-list checkbox (`marker` = `[ ]` / `[x]`).
pub fn set_task_marker(text: &str, marker: Range<usize>, checked: bool) -> Option<String> {
    let slot = text.get(marker.clone())?;
    if slot.len() != 3 || !slot.starts_with('[') || !slot.ends_with(']') {
        return None;
    }
    let mut out = text.to_owned();
    out.replace_range(marker, if checked { "[x]" } else { "[ ]" });
    Some(out)
}

pub fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

fn yaml_quote(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', " ")
    )
}

/// Export of an update as Markdown with front matter and a checklist.
pub fn export_update(update: &Update) -> String {
    let mut out = String::from("---\n");
    out.push_str(&format!("title: {}\n", yaml_quote(&update.title)));
    out.push_str(&format!("status: {}\n", update.status.label()));
    if let Some(date) = update.planned_for {
        out.push_str(&format!("date: {}\n", date.format("%Y-%m-%d")));
    }
    out.push_str("---\n\n");
    let notes = update.notes.trim_end();
    if !notes.is_empty() {
        out.push_str(notes);
        out.push_str("\n\n");
    }
    if !update.tasks.is_empty() {
        out.push_str("## Aufgaben\n\n");
        for task in &update.tasks {
            out.push_str(if task.sub { "  - [" } else { "- [" });
            out.push(if task.done { 'x' } else { ' ' });
            out.push_str("] ");
            out.push_str(&task.title);
            if let Some(date) = task.planned_for {
                out.push_str(&format!(" ({})", date.format("%Y-%m-%d")));
            }
            out.push('\n');
            let description = task.description.trim();
            if !description.is_empty() {
                let pad = if task.sub { "      " } else { "    " };
                for line in description.lines() {
                    out.push_str(&format!("{pad}{line}\n"));
                }
            }
        }
    }
    out
}

/// The only place that produces the standard changelog format: sections Added/Changed/Removed,
/// entries `* HEADING: description` (just `* HEADING` without a description), empty sections are omitted.
/// Without dates, emojis or links. With `version`, the text starts with `## <version>`.
pub fn format_changelog(version: Option<&str>, tasks: &[Task], only_done: bool) -> String {
    let mut sections = Vec::new();
    for kind in ChangeKind::ALL {
        let mut lines = Vec::new();
        let mut index = 0;
        while index < tasks.len() {
            let task = &tasks[index];
            index += 1;
            let subs: Vec<&str> = tasks[index..]
                .iter()
                .take_while(|t| t.sub)
                .map(|t| t.title.trim())
                .collect();
            if task.sub || task.kind != kind || (only_done && !task.done) {
                continue;
            }
            let mut description = task.description.trim().replace('\n', " ");
            if description.is_empty() && !subs.is_empty() {
                description = subs.join("; ");
            }
            let title = task.title.trim().replace('\n', " ");
            lines.push(if description.is_empty() {
                format!("* {title}")
            } else {
                format!("* {title}: {description}")
            });
        }
        if !lines.is_empty() {
            sections.push(format!(
                "### {}
{}",
                kind.label(),
                lines.join(
                    "
"
                )
            ));
        }
    }
    let body = sections.join(
        "

",
    );
    match version {
        Some(version) => release_block(version, &body),
        None => body,
    }
}

/// A release in the standard format: `## <version>`, blank line, changelog text.
pub fn release_block(version: &str, body: &str) -> String {
    let body = body.trim();
    if body.is_empty() {
        format!("## {}", version.trim())
    } else {
        format!(
            "## {}

{body}",
            version.trim()
        )
    }
}

/// File with all versions, newest first, blocks separated by a blank line.
pub fn changelog_file(releases: &[(&str, &str)]) -> String {
    let blocks: Vec<String> = releases
        .iter()
        .map(|(version, body)| release_block(version, body))
        .collect();
    format!(
        "{}
",
        blocks.join(
            "

"
        )
    )
}

fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let version = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(version)
}

pub fn is_version(text: &str) -> bool {
    parse_version(text).is_some()
}

/// Is `candidate` a valid version and higher than `current`?
pub fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((parse_version(candidate), parse_version(current)), (Some(a), Some(b)) if a > b)
}

/// Next version after the highest valid `x.y.z` in the list (minor bump or patch).
pub fn suggest_version(existing: &[&str], minor: bool) -> Option<String> {
    let (major, mi, patch) = existing.iter().filter_map(|v| parse_version(v)).max()?;
    Some(if minor {
        format!("{major}.{}.0", mi + 1)
    } else {
        format!("{major}.{mi}.{}", patch + 1)
    })
}

/// Dateiname-tauglicher Titel.
pub fn file_stem(title: &str) -> String {
    let stem: String = title
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect();
    // Windows rejects trailing dots and very long names; keep the stem short enough
    // for typical export folders.
    let stem: String = stem
        .trim_matches('-')
        .chars()
        .take(MAX_STEM_CHARS)
        .collect();
    let stem = stem.trim_end_matches(['-', '.']);
    if stem.is_empty() {
        return "update".into();
    }
    // Device names such as `CON` or `com1.notes` cannot be used as file names on Windows;
    // only the part before the first dot counts, so the prefix goes in front.
    let base = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && base.as_bytes()[3].is_ascii_digit());
    if reserved {
        format!("update-{stem}")
    } else {
        stem.to_owned()
    }
}

const MAX_STEM_CHARS: usize = 80;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Status, Task};

    fn apply(text: &str, edit: &Edit) -> String {
        let mut out = text.to_owned();
        out.replace_range(edit.range.clone(), &edit.text);
        out
    }

    #[test]
    fn file_stem_produces_names_windows_accepts() {
        assert_eq!(file_stem("Release 1.2: Notizen?"), "Release-1.2--Notizen");
        assert_eq!(file_stem("  "), "update");
        assert_eq!(file_stem(".."), "update");
        assert_eq!(file_stem("Version 2."), "Version-2");
        assert_eq!(file_stem("CON"), "update-CON");
        assert_eq!(file_stem("nul"), "update-nul");
        assert_eq!(file_stem("com1.notes"), "update-com1.notes");
        assert_eq!(file_stem("Console"), "Console");
        assert_eq!(file_stem("COM"), "COM");
        let long = file_stem(&"ä".repeat(200));
        assert_eq!(long.chars().count(), MAX_STEM_CHARS);
    }

    #[test]
    fn enter_continues_and_ends_lists() {
        let text = "- eins";
        let edit = list_enter(text, 6..6).unwrap();
        assert_eq!(apply(text, &edit), "- eins\n- ");
        assert_eq!(edit.sel, 9..9);
        let text = "1. a\n2. ";
        let edit = list_enter(text, text.len()..text.len()).unwrap();
        assert_eq!(apply(text, &edit), "1. a\n");
        let text = "  3. x";
        assert_eq!(
            apply(text, &list_enter(text, 6..6).unwrap()),
            "  3. x\n  4. "
        );
        let text = "- [x] fertig";
        assert_eq!(
            apply(text, &list_enter(text, text.len()..text.len()).unwrap()),
            "- [x] fertig\n- [ ] "
        );
        assert!(list_enter("kein Listenpunkt", 3..3).is_none());
    }

    #[test]
    fn tab_indents_and_outdents() {
        let text = "- a\n- b";
        let edit = indent_lines(text, 7..7, false).unwrap();
        assert_eq!(apply(text, &edit), "- a\n  - b");
        assert_eq!(edit.sel, 9..9);
        let text = "- a\n  - b";
        assert_eq!(
            apply(text, &indent_lines(text, 9..9, true).unwrap()),
            "- a\n- b"
        );
        assert!(indent_lines("- a", 3..3, true).is_none());
        // Normal line: Tab inserts spaces.
        assert_eq!(
            apply("abc", &indent_lines("abc", 1..1, false).unwrap()),
            "a  bc"
        );
    }

    #[test]
    fn brackets_and_backticks_autoclose() {
        let edit = auto_pair("ab ", 3..3, '(').unwrap();
        assert_eq!(apply("ab ", &edit), "ab ()");
        assert_eq!(edit.sel, 4..4);
        // Skipping over the closing character
        let edit = auto_pair("ab ()", 4..4, ')').unwrap();
        assert_eq!(apply("ab ()", &edit), "ab ()");
        assert_eq!(edit.sel, 5..5);
        // Selected text is wrapped
        let edit = auto_pair("wort", 0..4, '`').unwrap();
        assert_eq!(apply("wort", &edit), "`wort`");
        assert_eq!(edit.sel, 1..5);
        // Kein Auto-Close vor Text
        assert!(auto_pair("abc", 0..0, '(').is_none());
        // Triple backticks remain possible
        assert!(auto_pair("``", 2..2, '`').is_none());
    }

    #[test]
    fn format_toggles() {
        let edit = apply_format("text", 0..4, Format::Bold);
        assert_eq!(apply("text", &edit), "**text**");
        let again = apply_format("**text**", edit.sel.clone(), Format::Bold);
        assert_eq!(apply("**text**", &again), "text");
        let edit = apply_format("a\nb", 0..3, Format::List);
        assert_eq!(apply("a\nb", &edit), "- a\n- b");
        let edit = apply_format("- a\n- b", 0..7, Format::List);
        assert_eq!(apply("- a\n- b", &edit), "a\nb");
        let edit = apply_format("", 0..0, Format::Link);
        assert_eq!(apply("", &edit), "[Text](https://)");
    }

    #[test]
    fn paste_url_over_selection_makes_link() {
        let edit = paste_link("siehe docs", 6..10, " https://example.org ").unwrap();
        assert_eq!(
            apply("siehe docs", &edit),
            "siehe [docs](https://example.org)"
        );
        assert!(paste_link("x", 0..0, "https://a.b").is_none());
        assert!(paste_link("x", 0..1, "kein link").is_none());
    }

    #[test]
    fn task_marker_roundtrip() {
        let text = "- [ ] a\n- [x] b";
        let out = set_task_marker(text, 2..5, true).unwrap();
        assert_eq!(out, "- [x] a\n- [x] b");
        assert!(set_task_marker(text, 0..2, true).is_none());
    }

    fn sample() -> Update {
        let task = |id, title: &str, kind, sub| Task {
            tags: Vec::new(),
            priority: 0,
            id,
            title: title.into(),
            done: id == 1,
            planned_for: None,
            sub,
            kind,
            description: String::new(),
            remind: Default::default(),
        };
        Update {
            manual_order: None,
            notes_height: 0,
            tags: Vec::new(),
            version: String::new(),
            created_at: 0,
            activity: Vec::new(),
            priority: 0,
            project_id: None,
            id: 1,
            title: "0.3.0".into(),
            notes: "# Das hier\n\n```\ncargo run --locked\n```".into(),
            status: Status::InArbeit,
            planned_for: chrono::NaiveDate::from_ymd_opt(2026, 11, 14),
            tasks: vec![
                task(1, "Markdown", ChangeKind::Added, false),
                task(2, "Vorschau", ChangeKind::Added, true),
                task(3, "Statusleiste", ChangeKind::Removed, false),
            ],
            archived: false,
            deleted_on: None,
            edited_at: 0,
            release: None,
            remind: Default::default(),
        }
    }

    #[test]
    fn export_contains_frontmatter_and_checklist() {
        let out = export_update(&sample());
        assert!(out.starts_with("---\ntitle: \"0.3.0\"\nstatus: In Arbeit\ndate: 2026-11-14\n---"));
        assert!(out.contains("- [x] Markdown\n  - [ ] Vorschau\n- [ ] Statusleiste"));
        assert!(out.contains("cargo run --locked"));
    }

    #[test]
    fn changelog_standard_format() {
        let mut update = sample();
        let mut plain = update.tasks[0].clone();
        plain.title = "Leer".into();
        plain.kind = ChangeKind::Changed;
        update.tasks.push(plain);
        let out = format_changelog(Some("1.2.0"), &update.tasks, false);
        assert!(out.starts_with(
            "## 1.2.0

### Added
* "
        ));
        assert!(out.contains(
            "

### Changed
* Leer
"
        ));
        assert!(
            !out.contains(
                "### Removed

"
            ) && !out.contains("202")
        );
        assert_eq!(format_changelog(None, &[], false), "");
        assert_eq!(
            changelog_file(&[
                (
                    "1.1.0",
                    "### Added
* A"
                ),
                (
                    "1.0.0",
                    "### Added
* B"
                )
            ]),
            "## 1.1.0

### Added
* A

## 1.0.0

### Added
* B
"
        );
    }

    #[test]
    fn version_suggestion() {
        assert_eq!(
            suggest_version(&["1.0.0", "1.2.3", "x", "1.2"], false).as_deref(),
            Some("1.2.4")
        );
        assert_eq!(suggest_version(&["0.9.2"], true).as_deref(), Some("0.10.0"));
        assert_eq!(suggest_version(&[], false), None);
        assert_eq!(suggest_version(&["abc", ""], true), None);
    }
}
