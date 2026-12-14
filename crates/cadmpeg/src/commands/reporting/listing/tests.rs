// SPDX-License-Identifier: Apache-2.0

use std::path::Path;

use cadmpeg_ir::report::Severity;

use super::{
    bounded, collapse_repeats, write_entries, Entry, FullReport, ITEMS_KEPT, KINDS_LISTED,
    LIST_BYTES, MESSAGE_BYTES,
};

fn entry<'a>(severity: Severity, label: &str, message: &'a str) -> Entry<'a> {
    Entry {
        severity,
        label: format!("[{severity}/other] {label}"),
        message,
        entity: None,
    }
}

fn render<'a>(entries: impl IntoIterator<Item = Entry<'a>>) -> (String, bool) {
    let mut out = Vec::new();
    let shortened = write_entries(&mut out, entries, "note").unwrap();
    (String::from_utf8(out).unwrap(), shortened)
}

/// The number a line states before `suffix`, as in `"  label: 7 more note(s)"`.
fn stated(line: &str, suffix: &str) -> usize {
    let head = line.strip_suffix(suffix).unwrap();
    head.rsplit(' ').next().unwrap().parse().unwrap()
}

#[test]
fn a_short_report_prints_every_note_whole() {
    let (out, shortened) = render([
        entry(Severity::Warning, "a/one", "first"),
        entry(Severity::Warning, "a/one", "second"),
        entry(Severity::Info, "a/two", "third"),
    ]);
    assert!(!shortened);
    assert_eq!(
        out,
        "  [warning/other] a/one: first\n  [warning/other] a/one: second\n  [info/other] a/two: third\n"
    );
}

#[test]
fn a_long_list_keeps_its_count_and_a_few_items() {
    let ids = (0..2_000_000)
        .map(|id| format!("ns:record#{id:07}"))
        .collect::<Vec<_>>();
    let message = format!(
        "the write omits {} record(s): {}",
        ids.len(),
        ids.join(", ")
    );
    let (out, shortened) = render([entry(Severity::Warning, "a/omitted", &message)]);
    assert!(shortened);
    let expected = format!(
        "  [warning/other] a/omitted: the write omits 2000000 record(s): {} …\n",
        ids[..ITEMS_KEPT].join(", ")
    );
    assert_eq!(out, expected);
}

#[test]
fn a_message_without_a_list_is_whole_up_to_its_limit() {
    let message = format!("{}: no list here", "word ".repeat(MESSAGE_BYTES / 6));
    assert!(message.len() > LIST_BYTES && message.len() <= MESSAGE_BYTES);
    assert_eq!(bounded(&message), (message.as_str(), false));
}

#[test]
fn a_long_message_without_a_list_is_cut_at_a_space() {
    let message = "word ".repeat(200);
    let (cut, shortened) = bounded(&message);
    assert!(shortened);
    assert!(cut.len() <= MESSAGE_BYTES);
    assert!(message.starts_with(cut) && cut.ends_with("word"));
}

#[test]
fn a_cut_never_splits_a_character() {
    let message = "é".repeat(MESSAGE_BYTES);
    let (cut, shortened) = bounded(&message);
    assert!(shortened);
    assert!(cut.len() <= MESSAGE_BYTES && cut.chars().all(|c| c == 'é'));
}

#[test]
fn every_note_is_printed_or_counted_once() {
    let mut entries = Vec::new();
    let mut total = 0;
    for kind in 0..KINDS_LISTED + 5 {
        let severity = if kind % 3 == 0 {
            Severity::Error
        } else {
            Severity::Warning
        };
        for _ in 0..=kind {
            entries.push(entry(severity, &format!("a/kind-{kind}"), "message"));
            total += 1;
        }
    }
    let (out, shortened) = render(entries);
    assert!(shortened);
    let mut accounted = 0;
    let mut errors_done = false;
    for line in out.lines() {
        if line.ends_with(": message") {
            accounted += 1;
        } else if line.ends_with(" more note(s) of this kind") {
            accounted += stated(line, " more note(s) of this kind");
        } else {
            let counts = line.split_once(" more kind(s) of note: ").unwrap().1;
            for count in counts.split(", ") {
                accounted += count.split(' ').next().unwrap().parse::<usize>().unwrap();
            }
            continue;
        }
        let error = line.starts_with("  [error/");
        assert!(
            !(errors_done && error),
            "an error kind follows a warning kind"
        );
        errors_done |= !error;
    }
    assert_eq!(accounted, total, "{out}");
}

#[test]
fn the_full_report_line_names_where_every_note_is() {
    assert_eq!(
        FullReport(Some(Path::new("out.json"))).to_string(),
        "out.json holds every note whole"
    );
    assert_eq!(
        FullReport::default().to_string(),
        "`--report FILE` writes every note whole"
    );
}

#[test]
fn repeated_lines_print_once_with_their_count() {
    let lines = ["a", "b", "b", "a", "b", "c"].map(String::from).to_vec();
    assert_eq!(collapse_repeats(lines), ["a (×2)", "b (×3)", "c"]);
}
