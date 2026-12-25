// SPDX-License-Identifier: Apache-2.0
//! The tools and the kept cells of a Boundary Fill.

use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{
    feature, operation, pick_records, picks, resolved_bodies, rows, wire,
};
use crate::test_support::native_fixture::decode_full_valid;

/// The Boundary Fill of a corpus file, after checking that its cells are
/// charged as native and that no tool is assumed.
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

/// The records of the cells, none of which resolves to an entity.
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
    // Fusion: boxes T and B overlap; the fill keeps the part of B above T.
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
    // Fusion: an open box surface and three offset planes bound two cells that
    // touch; the fill keeps both and makes one body.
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
