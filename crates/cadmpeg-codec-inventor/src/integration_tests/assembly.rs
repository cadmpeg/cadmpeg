// SPDX-License-Identifier: Apache-2.0
//! The assembly's own design records, from the envelope to the checked model.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::Severity;

use crate::design::ASSEMBLY_ROOT_TYPE;
use crate::feature::{FEATURE_LABEL_TYPE, WORK_AXIS_TYPE, WORK_PLANE_TYPE, WORK_POINT_TYPE};
use crate::test_support::base_envelope::label;
use crate::test_support::reference_list::push_reference_list;
use crate::test_support::test_fixtures::{
    acis_sphere_kernel_stream, content, primary_envelope_fixture_with_amdc_design_version,
    push_u16, push_u32,
};
use crate::InventorCodec;

fn push_triples(bytes: &mut Vec<u8>, triples: &[[f64; 3]]) {
    for value in triples.iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

/// A version-18 work-geometry payload up to its own values: the content
/// header, the entity flags, and two value words.
fn work_geometry(ordinal: u32) -> Vec<u8> {
    let mut bytes = content(ordinal);
    for _ in 0..3 {
        push_u32(&mut bytes, 0);
    }
    bytes
}

#[test]
fn an_assembly_datum_names_a_retained_work_geometry_record() {
    // The browser root at ordinal 0 lists a plane, an axis, and a point.
    // A reference is the record ordinal plus one.
    let mut plane = work_geometry(2);
    push_u32(&mut plane, 0);
    push_triples(
        &mut plane,
        &[[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    );
    let mut axis = work_geometry(3);
    push_reference_list(&mut axis, &[]);
    push_triples(&mut axis, &[[0.0; 3], [0.0, 0.0, 2.0]]);
    axis.push(0);
    let mut point = work_geometry(4);
    push_triples(&mut point, &[[1.0, 2.0, 3.0]]);
    for _ in 0..2 {
        push_u16(&mut point, 2);
        push_u16(&mut point, 0x3000);
        push_u32(&mut point, 0);
    }
    let records = [
        (ASSEMBLY_ROOT_TYPE, content(0)),
        (FEATURE_LABEL_TYPE, label(1, &[3, 4, 5], false)),
        (WORK_PLANE_TYPE, plane),
        (WORK_AXIS_TYPE, axis),
        (WORK_POINT_TYPE, point),
    ];
    let bytes = primary_envelope_fixture_with_amdc_design_version(
        &acis_sphere_kernel_stream(21_800),
        &records,
        18,
    );
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("assembly decode");
    let (ir, _report, fidelity) = decoded.into_parts();
    assert_eq!(ir.design.features.len(), 3);
    assert!(ir
        .design
        .features
        .iter()
        .all(|feature| feature.native_ref.is_some()));

    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).expect("context");
    let mut check = cadmpeg_ir::validate::validate_neutral_with_source_fidelity(&ir, &fidelity)
        .expect("neutral and source-fidelity validation");
    check.findings.extend(
        InventorCodec
            .validate_native(&ctx, &ir, None)
            .expect("native validation"),
    );
    let errors: Vec<_> = check
        .findings
        .iter()
        .filter(|finding| finding.severity >= Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}
