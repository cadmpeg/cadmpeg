// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves with the marker before the item that cuts the occurrence
//! `A:1` from the root and pastes it into the component `X`.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::OccurrenceId;

/// The one occurrence whose carrier stores the occurrence GUID `guid`.
fn occurrence<'a>(ir: &'a CadIr, guid: &str) -> &'a OccurrenceId {
    let mut named = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| &occurrence.id)
        .filter(|id| id.as_str().ends_with(guid));
    let id = named.next().expect("a placed occurrence");
    assert!(named.next().is_none());
    id
}

/// Checks that the root holds each occurrence at the x offset in millimetres
/// that Fusion shows, that it exists at the marker, that `rolled_back` other
/// occurrences do not, and that the box of `A` is the one current body.
fn check(bytes: &'static [u8], expected: &[(&str, f64)], rolled_back: usize) {
    let result = super::corpus_decode(bytes);
    let ir = result.ir();
    let absent = ir.rolled_back_occurrences();
    assert_eq!(absent.len(), rolled_back);
    for (guid, x) in expected {
        let id = occurrence(ir, guid);
        let chain = cadmpeg_test_support::assembly::chain(ir, id).expect("an owner");
        assert_eq!(chain, [id], "{guid}");
        assert!(!absent.contains(id), "{guid}");
        let rows = cadmpeg_test_support::assembly::resolved_transform(ir, id)
            .expect("a resolved pose")
            .affine_rows();
        for (row, want) in rows.iter().zip([*x, 0.0, 0.0]) {
            assert!((row[3] - want).abs() < 1.0e-9, "{guid}: {rows:?}");
        }
    }
    assert_eq!(ir.geometry.bodies.len(), 1);
}

#[test]
fn a_rolled_back_cut_and_paste_leaves_its_occurrence_in_the_root() {
    check(
        include_bytes!("../../../../corpus/f3d/component_cut_paste_rolled_back.f3d"),
        &[
            ("86c1b5c0-e6c5-4824-9f08-e57fc4ed5ccb", 0.0),
            ("d9ceb707-abe5-4b91-8b3e-43cd9d19e499", 100.0),
        ],
        0,
    );
}

/// The item that creates `X:1` is also after the marker.
#[test]
fn an_occurrence_stays_in_the_root_where_its_target_component_is_rolled_back() {
    check(
        include_bytes!("../../../../corpus/f3d/component_and_cut_paste_rolled_back.f3d"),
        &[("c30f00c0-1ec9-4a9d-b4e8-da1bb25e54c8", 0.0)],
        1,
    );
}
