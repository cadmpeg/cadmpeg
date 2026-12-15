// SPDX-License-Identifier: Apache-2.0
//! USD trim curves of bodies whose cylinder pcurves are placed pcurves.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::FcstdCodec;

/// The bodies that the USD export names as written with no trim curves.
fn untrimmed_bodies(bytes: &[u8]) -> String {
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let plan = cadmpeg_codec_usd::UsdCodec
        .plan(EncodeInput::new(decoded.ir(), None).with_target(TargetRequest::Explicit("usda-1.0")))
        .unwrap();
    plan.report()
        .losses
        .iter()
        .filter(|loss| loss.code.to_string().ends_with("export.brep-untrimmed"))
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn a_bore_body_whose_placed_trims_join_is_trimmed() {
    let bytes = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/cam/cam-1.1.4.FCStd");
    let untrimmed = untrimmed_bodies(bytes);
    assert!(!untrimmed.contains("Bores"), "{untrimmed}");
}

/// The Cut body has a face on a placed cylinder whose coedges have placed
/// pcurves. The tessellator traces that face, so the body written as if the
/// placed pcurves had no trim curve has trim curves from its traces, and the
/// codec writes it trimmed without reading the placed pcurves (spec usd.md
/// §17.2, placed pcurves). Read back, the written body keeps the area and the
/// volume of the source body.
#[test]
fn a_body_whose_placed_face_traces_is_written_trimmed_from_its_traces() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};
    const RATIO: f64 = 1.0e-6;
    let bytes =
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/core_design_product.FCStd");
    let untrimmed = untrimmed_bodies(bytes);
    assert!(!untrimmed.contains("body#Cut:"), "{untrimmed}");

    let source = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let plan = cadmpeg_codec_usd::UsdCodec
        .plan(EncodeInput::new(source.ir(), None).with_target(TargetRequest::Explicit("usda-1.0")))
        .unwrap();
    let mut written = Vec::new();
    plan.write_to(&mut written).unwrap();
    let read = cadmpeg_codec_usd::UsdCodec
        .decode(&mut Cursor::new(written), &DecodeOptions::default())
        .unwrap();

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    // The area and volume of the body whose id contains `name`.
    let measures = |decoded: &cadmpeg_ir::DecodeResult, name: &str| {
        let report = Measurer::new(
            MeasureInput {
                ir: decoded.ir(),
                fidelity: None,
                geometry_transferred: true,
            },
            MeasureOptions::default(),
        )
        .measure(&ctx, &Selection::default())
        .unwrap();
        let body = report
            .bodies()
            .iter()
            .find(|body| body.body().contains(name))
            .unwrap_or_else(|| panic!("no body {name}"));
        (
            body.area()
                .as_ref()
                .unwrap()
                .measured()
                .unwrap()
                .value()
                .value
                .get(),
            body.volume()
                .as_ref()
                .unwrap()
                .measured()
                .unwrap()
                .value()
                .value
                .get(),
        )
    };
    let (area, volume) = measures(&source, "body#Cut:");
    let (written_area, written_volume) = measures(&read, "fcstd_native_object_Cut");
    assert!(
        (written_area - area).abs() <= RATIO * area,
        "{written_area} {area}"
    );
    assert!(
        (written_volume - volume).abs() <= RATIO * volume,
        "{written_volume} {volume}"
    );
}
