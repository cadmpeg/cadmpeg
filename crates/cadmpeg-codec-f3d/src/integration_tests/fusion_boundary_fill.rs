// SPDX-License-Identifier: Apache-2.0
//! The tools and the kept cells of a Boundary Fill.

use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{
    feature, operation, pick_records, picks, resolved_bodies, rows, wire,
};
use crate::test_support::native_fixture::{decode_full_valid, f3d_native};
use crate::test_support::zip_fixture::{with_member, with_scan};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;

fn fill(bytes: &[u8]) -> Value {
    let result = decode_full_valid(bytes);
    let charged = |code: F3dLossCode| {
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == code.kind())
    };
    assert!(charged(F3dLossCode::FeatureDesignOperandNative));
    assert!(!charged(F3dLossCode::FeatureBoundaryFillToolsAssumed));
    let wire = wire(result.ir());
    operation(feature(&wire, "BoundaryFill1"), "boundary_fill").clone()
}

fn cells(fill: &Value) -> Vec<Vec<Vec<u64>>> {
    let cells = rows(&fill["cells"]);
    for pick in cells.iter().flat_map(picks) {
        assert_eq!(pick["target"]["kind"], "native", "{pick}");
        assert!(pick.get("resolved").is_none(), "{pick}");
    }
    cells.iter().map(pick_records).collect()
}

#[test]
fn a_fill_between_solid_bodies_names_the_bodies_as_tools() {
    let fill = fill(include_bytes!(
        "../../../../corpus/f3d/boundary_fill_solids.f3d"
    ));
    assert_eq!(pick_records(&fill["tools"]), [[401], [408]]);
    let bodies = resolved_bodies(&fill["tools"]);
    assert_eq!(bodies.len(), 2);
    assert_ne!(bodies[0], bodies[1]);
    assert_eq!(cells(&fill), [[[418]]]);
}

#[test]
fn a_fill_between_planes_names_the_planes_and_each_cell() {
    let fill = fill(include_bytes!(
        "../../../../corpus/f3d/boundary_fill_two_cells.f3d"
    ));
    let planes = picks(&fill["tools"])
        .iter()
        .filter(|pick| pick["target"]["kind"] == "datum")
        .count();
    assert_eq!((planes, picks(&fill["tools"]).len()), (3, 4));
    assert_eq!(cells(&fill), [[[418]], [[425]]]);
    assert_eq!(fill["merge"]["value"], true);
}

const SEGMENT: &str = "FusionAssetName[Active]/FusionDesignSegmentType1";
/// The list of body groups of a scope with property flag one and two empty
/// removal lists.
const BODY_GROUPS: usize = 38;
const OTHER_GUID: &str = "00000000-0000-0000-0000-000000000001";

/// Writes each reference of the operand lists in the inline-typed form, with
/// the type that `inline` gives for the registered type of its target.
fn with_inline_types(archive: &[u8], inline: impl Fn(&str) -> String) -> Vec<u8> {
    let [bulk, meta] = ["BulkStream.dat", "MetaStream.dat"].map(|name| format!("{SEGMENT}/{name}"));
    let decoded = decode_full_valid(archive);
    let native = f3d_native(decoded.ir());
    let mut scopes = native.design_parameter_scopes.iter();
    let scope = scopes.find(|scope| scope.kind() == DesignFeatureKind::BoundaryFill);
    let start = usize::try_from(scope.expect("a fill").byte_offset()).unwrap();
    let (inserts, length) = with_scan(archive, |scan| {
        let payload = scan.entry_bytes(&bulk).unwrap();
        let index = scan.parsed_metastream(&meta).unwrap();
        let types = crate::metastream::sole_types(&index.types);
        let mut inserts = Vec::new();
        let mut at = start + BODY_GROUPS;
        for counted in [true, true, false, true] {
            let mut count = 1;
            if counted {
                count = u32::from_le_bytes(payload[at..at + 4].try_into().unwrap());
                at += 4;
            }
            for _ in 0..count {
                assert_eq!(payload[at], 1);
                let target = u64::from_le_bytes(payload[at + 1..at + 9].try_into().unwrap());
                let inline = inline(types[&target].type_guid.as_str());
                inserts.push((at + 9, [&36_u32.to_le_bytes(), inline.as_bytes()].concat()));
                at += 11;
            }
        }
        (inserts, payload.len())
    });
    let edited = with_member(archive, &bulk, |payload| {
        let mut edited = payload.to_vec();
        for (at, text) in inserts.iter().rev() {
            edited.splice(at..at, text.iter().copied());
        }
        edited
    });
    with_member(&edited, &meta, |payload| {
        crate::metastream::relocate_records(payload, &meta, length, |offset| {
            let before = inserts
                .iter()
                .filter(|(at, _)| u64_from_index(*at) < offset);
            Some(
                offset
                    + before
                        .map(|(_, text)| u64_from_index(text.len()))
                        .sum::<u64>(),
            )
        })
        .unwrap()
    })
}

#[test]
fn operand_lists_with_inline_types_read_as_the_plain_lists() {
    for archive in [
        &include_bytes!("../../../../corpus/f3d/boundary_fill_solids.f3d")[..],
        &include_bytes!("../../../../corpus/f3d/boundary_fill_two_cells.f3d")[..],
    ] {
        let plain = fill(archive);
        let typed = fill(&with_inline_types(archive, str::to_owned));
        assert_eq!(pick_records(&typed["tools"]), pick_records(&plain["tools"]));
        assert_eq!(cells(&typed), cells(&plain));
        assert_eq!(typed["merge"], plain["merge"]);
        assert_eq!(typed["boolean"], plain["boolean"]);
    }
}

#[test]
fn operand_lists_with_an_inline_type_that_the_index_contradicts_are_unread() {
    let archive = include_bytes!("../../../../corpus/f3d/boundary_fill_solids.f3d");
    let result = decode_full_valid(&with_inline_types(archive, |_| OTHER_GUID.to_owned()));
    let wire = wire(result.ir());
    let fill = operation(feature(&wire, "BoundaryFill1"), "boundary_fill");
    assert!(fill.get("merge").is_none(), "{fill}");
    let code = F3dLossCode::FeatureBoundaryFillToolsAssumed.kind();
    assert!(result.report().losses.iter().any(|loss| loss.code == code));
}
