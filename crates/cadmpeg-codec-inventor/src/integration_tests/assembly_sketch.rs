// SPDX-License-Identifier: Apache-2.0
//! The assembly's own sketch on a face of a component.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use super::sketch_graph::arc_records;
use crate::loss::InventorLossCode;
use crate::sketch::FACE_PLACEMENT_TYPE;
use crate::test_support::test_fixtures::{
    acis_sphere_kernel_stream, content_at, primary_envelope_fixture_with_amdc_design_version,
    push_u32,
};
use crate::InventorCodec;

const TRANSFORM: u32 = 0x8000_0001;
const DIRECTION: u32 = 0x8000_0002;
const MISSING: u32 = 0x8000_0064;

/// The messages of the two losses that a face-placement record can charge. The
/// sketch is stated and validates whatever the record names.
fn face_losses(version: u8, stamps: usize, first: u32, named: u32) -> [Vec<String>; 2] {
    let case = format!("version {version}, references {first:#x} {named:#x}");
    let mut placement = content_at(7, version, &[]);
    for value in [2, first, named] {
        push_u32(&mut placement, value);
    }
    let mut records = arc_records(true, 1.0, version, stamps);
    records.push((FACE_PLACEMENT_TYPE, placement));
    let bytes = primary_envelope_fixture_with_amdc_design_version(
        &acis_sphere_kernel_stream(21_800),
        &records,
        version,
    );
    let (ir, report, _) = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("assembly decode")
        .into_parts();
    assert_eq!(ir.design.sketches.len(), 1, "{case}");
    assert_eq!(ir.design.sketch_entities.len(), 4, "{case}");

    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).expect("context");
    let findings = InventorCodec
        .validate_native(&ctx, &ir, None)
        .expect("native validation");
    assert!(findings.is_empty(), "{case}: {findings:?}");

    [
        InventorLossCode::AssemblySketchFaceNative,
        InventorLossCode::AssemblySketchFaceUnresolved,
    ]
    .map(|code| {
        let losses = report.losses.iter().filter(|loss| loss.code == code.kind());
        losses.map(|loss| loss.message.clone()).collect()
    })
}

#[test]
fn a_sketch_on_a_face_is_stated_and_its_face_is_charged_in_every_header_form() {
    for (version, stamps) in [(18, 0), (24, 1), (25, 2), (27, 2), (28, 2), (31, 2)] {
        for first in [0, DIRECTION] {
            let [native, unresolved] = face_losses(version, stamps, first, TRANSFORM);
            assert_eq!(native.len(), 1, "version {version}");
            assert!(native[0].starts_with("1 Inventor assembly sketch(es)"));
            assert!(unresolved.is_empty(), "version {version}");
        }
    }
}

#[test]
fn a_face_placement_that_names_no_sketch_transform_is_charged() {
    for named in [0, DIRECTION, MISSING] {
        let [native, unresolved] = face_losses(25, 2, 0, named);
        assert!(native.is_empty(), "reference {named:#x}");
        assert_eq!(unresolved.len(), 1, "reference {named:#x}");
        assert!(unresolved[0].starts_with("1 Inventor face-placement record(s)"));
    }
}
