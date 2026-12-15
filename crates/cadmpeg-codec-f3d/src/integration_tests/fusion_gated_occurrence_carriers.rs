// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion assembly whose external occurrence carriers store the source
//! placement after the three gating attributes.

use super::{decode, f3d_native};
use crate::loss::F3dLossCode;

#[test]
fn source_placement_carriers_with_gating_attributes_place_each_screw() {
    let result = decode(
        include_bytes!("../../../../corpus/f3d/occurrence_carriers_gating_attributes.f3z").to_vec(),
    );
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::XrefPlacementUndecoded.kind()),
        "{:#?}",
        result.report().losses
    );
    let ir = result.ir();
    let native = f3d_native(ir);
    // Three Fastener (Screw) features each insert one occurrence of the linked
    // screw design, seated on the plate's holes.
    let mut screws = native
        .xref_references
        .iter()
        .filter(|reference| reference.relative_path.starts_with("50d4777d"))
        .map(|reference| {
            let occurrence = ir
                .model
                .occurrences
                .iter()
                .find(|o| {
                    o.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str)
                        == Some(reference.id.as_str())
                })
                .expect("an occurrence per screw carrier");
            let t = cadmpeg_test_support::assembly::resolved_transform(ir, &occurrence.id)
                .expect("a resolved pose");
            let m = t.affine_rows();
            [m[0][3], m[1][3], m[2][3]]
        })
        .collect::<Vec<_>>();
    screws.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let expected = [[10.0, 10.0, 10.0], [30.0, 30.0, 10.0], [50.0, 10.0, 10.0]];
    assert_eq!(screws.len(), 3, "{screws:?}");
    for (got, want) in screws.iter().zip(expected) {
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 1.0e-9, "{screws:?}");
        }
    }
}

/// The plate insert stores its insert frame as the carrier's source placement,
/// and the rigid joint moves the occurrence, so only the carrier's local
/// placement poses it.
#[test]
fn the_plate_insert_takes_the_carrier_local_placement() {
    let result = decode(
        include_bytes!("../../../../corpus/f3d/occurrence_carriers_gating_attributes.f3z").to_vec(),
    );
    let ir = result.ir();
    let native = f3d_native(ir);
    let reference = native
        .xref_references
        .iter()
        .find(|reference| reference.relative_path.starts_with("3018af06"))
        .expect("the plate reference");
    let construction = native
        .design_parameter_scopes
        .iter()
        .filter_map(|scope| scope.component_insert_construction())
        .find(|construction| {
            reference.placement_source.as_ref().is_some_and(|source| {
                source.carrier_record_index == u64::from(construction.carrier_record_index)
            })
        })
        .expect("the plate insert construction");
    let source = <[[f64; 4]; 4]>::from(*construction.transform());
    let local = reference
        .transform
        .expect("the carrier local placement")
        .rows();
    assert_ne!(source, local, "the two placements are independent");
    let occurrence = ir
        .model
        .occurrences
        .iter()
        .find(|occurrence| {
            occurrence
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(reference.id.as_str())
        })
        .expect("the plate insert binds its carrier");
    let placed = cadmpeg_test_support::assembly::resolved_transform(ir, &occurrence.id)
        .expect("a resolved pose")
        .affine_rows();
    for (got, want) in [placed[0][3], placed[1][3], placed[2][3]]
        .iter()
        .zip([local[0][3], local[1][3], local[2][3]].map(|value| value * 10.0))
    {
        assert!((got - want).abs() < 1.0e-9, "{placed:?}");
    }
}
