//! Pure decisions behind the `.md` editor, free of the DOM so they test natively.

/// `.md` notes get the WYSIWYG editor; every other text file stays a textarea.
pub fn is_markdown(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("md"))
}

/// Milkdown re-serializes the markdown it loads (list markers, escaping),
/// so its output right after mount is the baseline: only text that differs
/// from it is a user edit worth saving. Without this, just opening a note
/// would autosave a rewritten file.
pub fn is_edit(baseline: Option<&str>, markdown: &str) -> bool {
    baseline.is_some_and(|b| b != markdown)
}

/// A note's leading YAML frontmatter, split into the exact bytes around it
/// so it goes back unchanged: `open` is the first `---` line with its line
/// ending, `yaml` what's between the fences (its last line ending included),
/// `close` the closing `---` line with its line ending (none at end of file).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frontmatter<'a> {
    pub open: &'a str,
    pub yaml: &'a str,
    pub close: &'a str,
}

/// Milkdown can't edit frontmatter (it reads the fences as a rule and a
/// setext heading), so the block is split off first. Only a block that opens
/// with a `---` line on line 1 and closes with a `---` line counts; an
/// unclosed fence is no frontmatter. `\r\n` endings are kept as they are.
pub fn split_frontmatter(text: &str) -> (Option<Frontmatter<'_>>, &str) {
    let open_len = if text.starts_with("---\n") {
        4
    } else if text.starts_with("---\r\n") {
        5
    } else {
        return (None, text);
    };
    let mut at = open_len;
    while at < text.len() {
        let rest = &text[at..];
        let line = rest.split_inclusive('\n').next().unwrap_or(rest);
        if line.trim_end_matches(['\r', '\n']) == "---" {
            let end = at + line.len();
            let fm = Frontmatter {
                open: &text[..open_len],
                yaml: &text[open_len..at],
                close: &text[at..end],
            };
            return (Some(fm), &text[end..]);
        }
        at += line.len();
    }
    (None, text)
}

/// Puts a split note back together; with the parts `split_frontmatter`
/// returned this is the input, byte for byte.
pub fn join_frontmatter(frontmatter: Option<Frontmatter<'_>>, body: &str) -> String {
    match frontmatter {
        Some(fm) => [fm.open, fm.yaml, fm.close, body].concat(),
        None => body.to_owned(),
    }
}

/// The YAML as typed into the frontmatter textarea, ready to sit between the
/// fences: non-empty YAML always ends in a line ending, so the closing `---`
/// stays on its own line even when the last newline was deleted (or typed
/// into empty frontmatter); endings match the fences (`with_fence_eol`).
pub fn typed_frontmatter(open: &str, typed: &str) -> String {
    if typed.is_empty() || typed.ends_with('\n') {
        with_fence_eol(open, typed)
    } else {
        with_fence_eol(open, &format!("{typed}\n"))
    }
}

/// A textarea hands back `\n` line endings whatever it was given: restore
/// `\r\n` when the note's fences use it, so an edit doesn't mix endings.
pub fn with_fence_eol(open: &str, typed: &str) -> String {
    if open.ends_with("\r\n") {
        typed.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        typed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bob_notes_are_markdown_but_his_scripts_and_extensionless_files_are_not() {
        assert!(is_markdown("notes/todo.md"));
        assert!(is_markdown("README.MD"));
        assert!(!is_markdown("run.sh"));
        assert!(!is_markdown("LICENSE"));
        assert!(!is_markdown("docs.md/plain"));
    }

    #[test]
    fn alice_opens_a_note_milkdown_rewrites_and_nothing_is_saved() {
        // Milkdown turns `* a` into `- a` on load: that's the baseline.
        let baseline = Some("- a\n");
        assert!(!is_edit(baseline, "- a\n"));
    }

    #[test]
    fn alice_types_a_line_and_the_edit_is_emitted() {
        assert!(is_edit(Some("- a\n"), "- a\n- b\n"));
    }

    #[test]
    fn alice_undoes_her_typing_back_to_the_baseline_and_nothing_is_emitted() {
        assert!(!is_edit(Some("hello\n"), "hello\n"));
    }

    #[test]
    fn updates_during_mount_before_a_baseline_exists_are_not_edits() {
        assert!(!is_edit(None, "anything\n"));
    }

    #[test]
    fn carol_s_note_with_frontmatter_splits_into_yaml_and_body() {
        let text = "---\ntitle: Plan\ntags: [a]\n---\n# Plan\n";
        let (fm, body) = split_frontmatter(text);
        let fm = fm.expect("frontmatter");
        assert_eq!(fm.yaml, "title: Plan\ntags: [a]\n");
        assert_eq!(body, "# Plan\n");
        assert_eq!(join_frontmatter(Some(fm), body), text);
    }

    #[test]
    fn a_note_without_frontmatter_is_all_body() {
        for text in ["# Plan\n", "", "text\n---\nmore\n---\n", " ---\na\n---\n"] {
            assert_eq!(split_frontmatter(text), (None, text));
        }
    }

    #[test]
    fn an_unclosed_fence_is_not_frontmatter() {
        let text = "---\ntitle: Plan\n# Plan\n";
        assert_eq!(split_frontmatter(text), (None, text));
        assert_eq!(split_frontmatter("---\n"), (None, "---\n"));
    }

    #[test]
    fn dave_s_windows_note_keeps_its_crlf_endings() {
        let text = "---\r\ntitle: Plan\r\n---\r\nbody\r\n";
        let (fm, body) = split_frontmatter(text);
        let fm = fm.expect("frontmatter");
        assert_eq!(fm.yaml, "title: Plan\r\n");
        assert_eq!(body, "body\r\n");
        assert_eq!(join_frontmatter(Some(fm), body), text);
        // His textarea edit comes back with `\n`: it's saved as `\r\n`.
        assert_eq!(with_fence_eol(fm.open, "title: Done\n"), "title: Done\r\n");
        assert_eq!(with_fence_eol("---\n", "title: Done\n"), "title: Done\n");
    }

    #[test]
    fn empty_frontmatter_and_a_closing_fence_at_end_of_file_round_trip() {
        let (fm, body) = split_frontmatter("---\n---\nbody\n");
        assert_eq!(fm.map(|f| f.yaml), Some(""));
        assert_eq!(body, "body\n");
        let (fm, body) = split_frontmatter("---\na: 1\n---");
        assert_eq!(fm.map(|f| (f.yaml, f.close)), Some(("a: 1\n", "---")));
        assert_eq!(body, "");
    }

    #[test]
    fn every_note_round_trips_through_split_and_join_unchanged() {
        for text in [
            "---\na: 1\n---\nbody",
            "---\n---\n",
            "---\r\n---\r\n",
            "---\na: 1\n---",
            "---\na: 1\n--- \nb\n---\n\n# x\n",
            "no frontmatter\n",
            "---\nunclosed\n",
            "",
        ] {
            let (fm, body) = split_frontmatter(text);
            assert_eq!(join_frontmatter(fm, body), text, "{text:?}");
        }
    }

    #[test]
    fn alice_edits_her_yaml_and_the_body_is_kept_as_is() {
        let (fm, body) = split_frontmatter("---\ntitle: Plan\n---\n* a\n");
        let fm = Frontmatter {
            yaml: "title: Done\n",
            ..fm.expect("frontmatter")
        };
        assert_eq!(
            join_frontmatter(Some(fm), body),
            "---\ntitle: Done\n---\n* a\n"
        );
    }

    #[test]
    fn erin_deletes_the_last_newline_and_the_closing_fence_stays_on_its_own_line() {
        let (fm, body) = split_frontmatter("---\ntitle: Plan\n---\nbody\n");
        let fm = fm.expect("frontmatter");
        let yaml = typed_frontmatter(fm.open, "title: Plan");
        let fm = Frontmatter { yaml: &yaml, ..fm };
        assert_eq!(
            join_frontmatter(Some(fm), body),
            "---\ntitle: Plan\n---\nbody\n"
        );
        // On a CRLF note the added ending is `\r\n`.
        assert_eq!(
            typed_frontmatter("---\r\n", "a: 1\nb: 2"),
            "a: 1\r\nb: 2\r\n"
        );
    }

    #[test]
    fn erin_types_into_empty_frontmatter_and_the_fence_survives() {
        let (fm, body) = split_frontmatter("---\n---\nbody\n");
        let fm = fm.expect("frontmatter");
        let yaml = typed_frontmatter(fm.open, "tags: [x]");
        let fm = Frontmatter { yaml: &yaml, ..fm };
        assert_eq!(
            join_frontmatter(Some(fm), body),
            "---\ntags: [x]\n---\nbody\n"
        );
    }

    #[test]
    fn erin_clears_her_yaml_and_gets_empty_frontmatter() {
        let (fm, body) = split_frontmatter("---\ntitle: Plan\n---\nbody\n");
        let fm = fm.expect("frontmatter");
        let yaml = typed_frontmatter(fm.open, "");
        let fm = Frontmatter { yaml: &yaml, ..fm };
        assert_eq!(join_frontmatter(Some(fm), body), "---\n---\nbody\n");
    }
}
