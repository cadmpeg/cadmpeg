// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg measure` over documents whose current product is not the one that
//! their stored occurrences show.

use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::product_state::{
    self, configuration, documents, occurrence, Extent, State,
};
use serde_json::Value;

fn measured(path: &str, args: &[&str]) -> (String, String) {
    let output = super::cadmpeg()
        .args(["measure", path, "--instances"])
        .args(args)
        .output()
        .expect("run measure");
    let text = |bytes| String::from_utf8(bytes).expect("text");
    let (stdout, stderr) = (text(output.stdout), text(output.stderr));
    assert!(output.status.success(), "{stderr}");
    (stdout, stderr)
}

fn extents(report: &str) -> Vec<Extent> {
    let report: Value = json::from_slice(report.as_bytes()).expect("json");
    let rows = report["measure"]["bodies"].as_array().expect("bodies");
    let rows = rows.iter().map(|row| {
        let corners = ["min", "max"].map(|end| {
            let corner = &row["bbox"][end];
            ["x", "y", "z"].map(|axis| corner[axis].as_f64().expect("a coordinate"))
        });
        Extent::of(corners, row["visible"] == true)
    });
    let mut extents: Vec<_> = rows.collect();
    extents.sort_unstable();
    extents
}

#[test]
fn a_named_state_shows_the_product_it_states() {
    let dir = tempfile::tempdir().expect("a folder");
    for stated in documents() {
        if stated.named.is_empty() || stated.name == "a current pose" {
            continue;
        }
        let path = dir.path().join("stated.cadir.json");
        std::fs::write(&path, stated.ir.to_canonical_json().expect("cadir")).expect("write");
        let path = path.to_str().expect("a path");
        for (state, instances) in &stated.named {
            let named = match state {
                State::Configuration(id) => ["--config", id.as_str()],
                State::Evaluation(id) => ["--evaluation", id.as_str()],
            };
            let (report, warnings) = measured(path, &[named[0], named[1], "--json"]);
            let expected = product_state::extents(instances);
            assert_eq!(extents(&report), expected, "{} {state:?}", stated.name);
            assert!(!warnings.contains("as the records hold"), "{warnings}");
        }
    }
}

/// The document holds no state of `closed`, so the current state stays, with its
/// poses, and is stale (`cadir-v11.md` §4, `set_active_configuration`).
#[test]
fn a_configuration_without_a_stored_state_keeps_the_poses_of_the_current_state() {
    let mut documents = documents().into_iter();
    let stated = documents
        .find(|stated| stated.name == "a current pose")
        .expect("the document");
    let dir = tempfile::tempdir().expect("a folder");
    let path = dir.path().join("posed.cadir.json");
    std::fs::write(&path, stated.ir.to_canonical_json().expect("cadir")).expect("write");
    let path = path.to_str().expect("a path");
    let closed = configuration("closed");
    let (report, _) = measured(path, &["--config", closed.as_str(), "--json"]);
    assert_eq!(extents(&report), product_state::extents(&stated.current));
    let report: Value = json::from_slice(report.as_bytes()).expect("json");
    assert_eq!(report["measure"]["state"]["status"], "stale");
}

#[test]
fn the_text_and_the_table_name_an_occurrence_without_a_placement() {
    let mut documents = documents().into_iter();
    let stated = documents
        .find(|stated| stated.name == "an unstated placement")
        .expect("the document");
    let dir = tempfile::tempdir().expect("a folder");
    let path = dir.path().join("unstated.cadir.json");
    std::fs::write(&path, stated.ir.to_canonical_json().expect("cadir")).expect("write");
    let path = path.to_str().expect("a path");
    let arm = occurrence("arm-1");

    let (table, _) = measured(path, &["--tsv"]);
    let mut lines = table
        .lines()
        .map(|line| line.split('\t').collect::<Vec<_>>());
    let header = lines
        .find(|cells| cells.first() == Some(&"body"))
        .expect("the header of the bodies");
    let column = header.iter().position(|name| *name == "unstated_placement");
    let column = column.expect("the column");
    let cells: Vec<_> = lines
        .take(3)
        .map(|cells| cells[column].to_owned())
        .collect();
    assert_eq!(cells, [arm.as_str(), arm.as_str(), ""]);

    let (text, _) = measured(path, &[]);
    let note = format!("not stated for {arm}; measured at the origin of the owner");
    assert_eq!(text.matches(&note).count(), 2, "{text}");
}

/// The active configuration, which suppresses `tall-1`, is marked, so what it
/// states of `tall-1` is not known (`cadir-v11.md` §5.11), nor whether a body
/// is seen (`measurement.md`, Body visibility). Each row names the
/// configuration (`measurement.md`, Placement space).
#[test]
fn a_state_that_the_document_states_in_part_is_named_in_each_row_and_in_a_warning() {
    let mut documents = documents().into_iter();
    let mut stated = documents
        .find(|stated| stated.name == "suppressed by the active configuration")
        .expect("the document");
    let active = configuration("open");
    product_state::mark(&mut stated.ir, "open");
    let dir = tempfile::tempdir().expect("a folder");
    let path = dir.path().join("marked.cadir.json");
    std::fs::write(&path, stated.ir.to_canonical_json().expect("cadir")).expect("write");
    let (report, warnings) = measured(path.to_str().expect("a path"), &["--json"]);
    let [(_, base)] = stated.named.as_slice() else {
        panic!("the state without overrides")
    };
    let mut boxes = product_state::extents(base);
    for extent in &mut boxes {
        extent.visible = false;
    }
    assert_eq!(extents(&report), boxes);
    let report: Value = json::from_slice(report.as_bytes()).expect("json");
    let rows = report["measure"]["bodies"].as_array().expect("bodies");
    assert!(rows.iter().all(|row| row["visible"].is_null()), "{report}");
    for row in rows {
        assert_eq!(row["placement"]["unsettled_by"], active.as_str(), "{row}");
    }
    let caveats = report["measure"]["caveats"].as_array().expect("caveats");
    let open: Vec<_> = caveats
        .iter()
        .filter(|caveat| caveat["code"] == "instance.unsettled")
        .map(|caveat| &caveat["entity"])
        .collect();
    assert_eq!(open, [active.as_str()]);
    assert_eq!(warnings.matches(active.as_str()).count(), 1, "{warnings}");

    let path = path.to_str().expect("a path");
    let (table, _) = measured(path, &["--tsv"]);
    let mut lines = table.lines().map(|line| line.split('\t'));
    let column = lines
        .find_map(|mut cells| cells.position(|cell| cell == "unsettled_by"))
        .expect("the column");
    let cells: Vec<_> = lines
        .take(rows.len())
        .map(|mut cells| cells.nth(column))
        .collect();
    assert_eq!(cells, vec![Some(active.as_str()); rows.len()]);
}
