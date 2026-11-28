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
                .find(|o| o.native_ref.as_deref() == Some(reference.id.as_str()))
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

/// The plate's carrier is superseded by its Component Insert: the occurrence
/// holds the construction's transform, the decoder charges the override, and
/// native validation accepts the carrier with that transform.
#[test]
fn the_plate_carrier_holds_its_component_insert_transform() {
    use cadmpeg_ir::codec::CodecBackend;
    let result = decode(
        include_bytes!("../../../../corpus/f3d/occurrence_carriers_gating_attributes.f3z").to_vec(),
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::XrefPlacementSuperseded.kind()));
    let ir = result.ir();
    let native = f3d_native(ir);
    let plate = native
        .xref_references
        .iter()
        .find(|reference| reference.id == "f3d:xref:reference#1-occurrence-0")
        .expect("the plate's occurrence carrier");
    let source = plate.placement_source.as_ref().expect("a placement source");
    let construction = native
        .design_parameter_scopes
        .iter()
        .filter_map(|scope| scope.component_insert_construction())
        .find(|construction| {
            u64::from(construction.carrier_record_index) == source.carrier_record_index
                && construction.neutron_role == plate.neutron_role.as_str()
        })
        .expect("the Component Insert construction superseding the carrier");
    assert_eq!(
        plate
            .transform
            .map(crate::records::xref::XrefPlacementTransform::rows),
        Some(construction.transform().rows())
    );
    let findings = <crate::F3dCodec as CodecBackend>::validate_native(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        ir,
        None,
    )
    .unwrap();
    assert!(
        findings
            .iter()
            .all(|finding| finding.entity.as_deref() != Some(plate.id.as_str())),
        "{findings:#?}"
    );
}
