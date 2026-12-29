// SPDX-License-Identifier: Apache-2.0
//! The assembly's own sketch on a face of a component.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use super::sketch_graph::arc_records;
use crate::loss::InventorLossCode;
use crate::sketch::FACE_PLACEMENT_TYPE;
use crate::test_support::test_fixtures::{
    acis_sphere_kernel_stream, content, primary_envelope_fixture_with_amdc_design_version, push_u32,
};
use crate::InventorCodec;

const TRANSFORM: u32 = 0x8000_0001;
const DIRECTION: u32 = 0x8000_0002;

#[test]
fn a_sketch_on_a_face_is_stated_and_its_face_is_charged_in_every_version() {
    for (version, stamps) in [(18, 0), (24, 1), (25, 2), (27, 2)] {
        for first in [0, DIRECTION] {
            for (named, charged) in [(TRANSFORM, true), (DIRECTION, false)] {
                let mut placement = content(7);
                for value in [2, first, named] {
                    push_u32(&mut placement, value);
                }
                let mut records = arc_records(true, 1.0, stamps);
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
                let case = format!("version {version}, references {first:#x} {named:#x}");
                assert_eq!(ir.design.sketches.len(), 1, "{case}");
                assert_eq!(ir.design.sketch_entities.len(), 4, "{case}");
                let code = InventorLossCode::AssemblySketchFaceNative.kind();
                let notes = report.losses.iter().filter(|loss| loss.code == code);
                let notes = notes.map(|loss| loss.message.as_str()).collect::<Vec<_>>();
                assert_eq!(notes.len(), usize::from(charged), "{case}");
                assert!(notes.iter().all(|note| note.starts_with("1 ")), "{case}");

                let arena = DecodeArena::new();
                let (ctx, _) =
                    DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                        .expect("context");
                let findings = InventorCodec
                    .validate_native(&ctx, &ir, None)
                    .expect("native validation");
                assert!(findings.is_empty(), "{case}: {findings:?}");
            }
        }
    }
}
