// SPDX-License-Identifier: Apache-2.0

use super::{read_frame, FrameRow};

fn row(text: &str) -> FrameRow {
    let codec = cadmpeg_core::codec_id!("dxf");
    read_frame(text, &codec, &str::to_owned)
        .rows
        .remove(0)
        .expect("a row")
}

/// The datum identifiers of each datum box.
fn boxes(row: &FrameRow) -> Vec<Vec<&str>> {
    row.datums
        .iter()
        .map(|cell| cell.iter().map(|datum| datum.identifier.as_str()).collect())
        .collect()
}

#[test]
fn an_empty_or_valued_box_before_the_first_datum_is_a_tolerance_box() {
    for text in [
        r"{\Fgdt;j}%%v0.1%%vA%%vB",
        r"{\Fgdt;j}%%v0.1%%v%%vA%%vB",
        r"{\Fgdt;j}%%v0.1%%v0.2%%vA%%vB",
    ] {
        let row = row(text);
        assert_eq!(row.magnitude, Some(0.1), "{text}");
        assert_eq!(boxes(&row), [vec!["A"], vec!["B"]], "{text}");
    }
    assert_eq!(
        row(r"{\Fgdt;j}%%v0.1%%v0.2%%vA").unread,
        ["second tolerance:0.2"]
    );
}

#[test]
fn an_empty_datum_box_keeps_its_place() {
    let row = row(r"{\Fgdt;j}%%v0.1%%v%%vA%%v%%vB-C");
    assert_eq!(boxes(&row), [vec!["A"], Vec::new(), vec!["B", "C"]]);
    let third = self::row(r"{\Fgdt;j}%%v0.1%%v%%v%%vB");
    assert_eq!(boxes(&third), [Vec::new(), vec!["B"]]);
}
