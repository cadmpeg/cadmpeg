// SPDX-License-Identifier: Apache-2.0
//! Valid container seeds must reach decode and produce geometry or history.

use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

fn seed_bytes(target: &str, name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("seeds")
        .join(target)
        .join(name);
    fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn decode(codec: &dyn Codec, bytes: &[u8]) -> cadmpeg_ir::DecodeResult {
    codec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap_or_else(|error| panic!("seed decode failed: {error}"))
}

fn assert_geometry(codec: &dyn Codec, target: &str, name: &str) {
    let decoded = decode(codec, &seed_bytes(target, name));
    let geometry = &decoded.ir().geometry;
    assert!(
        !geometry.bodies.is_empty() || !geometry.faces.is_empty() || !geometry.surfaces.is_empty(),
        "{target}/{name} decoded without geometry"
    );
}

fn assert_history(codec: &dyn Codec, target: &str, name: &str) {
    let decoded = decode(codec, &seed_bytes(target, name));
    assert!(
        !decoded.ir().design.features.is_empty() || !decoded.ir().geometry.bodies.is_empty(),
        "{target}/{name} decoded without history or bodies"
    );
}

#[test]
fn valid_container_seeds_reach_geometry_or_history() {
    assert_history(
        &cadmpeg_codec_solidedge::SolidEdgeCodec,
        "solidedge_codec",
        "predecessor-chain",
    );
    assert_history(
        &cadmpeg_codec_solidedge::SolidEdgeCodec,
        "solidedge_codec",
        "reverse-objects",
    );
    assert_geometry(
        &cadmpeg_codec_f3d::F3dCodec,
        "f3d_container",
        "synthetic_geometry",
    );
    assert_geometry(
        &cadmpeg_codec_sldprt::SldprtCodec,
        "sldprt_container",
        "triangle_body",
    );
    assert_geometry(&cadmpeg_codec_nx::NxCodec, "nx_container", "topology_part");
    assert_geometry(
        &cadmpeg_codec_iges::IgesCodec,
        "iges_container",
        "trimmed_plane_5_3",
    );
    assert_geometry(&cadmpeg_codec_sat::SatCodec, "sat_container", "text_sphere");
    assert_geometry(&cadmpeg_codec_pvz::PvzCodec, "pvz_container", "exact_cubes");
    assert_geometry(&cadmpeg_codec_usd::UsdCodec, "usd_container", "composition");
    assert_geometry(
        &cadmpeg_codec_alibre::AlibreCodec,
        "alibre_codec",
        "cylinder",
    );
    assert_geometry(
        &cadmpeg_codec_freecad::FcstdCodec,
        "fcstd_container",
        "core_design_product.FCStd",
    );
    assert_geometry(&cadmpeg_codec_xt::XtCodec, "xt_codec", "cube");
    assert_geometry(
        &cadmpeg_codec_step::StepCodec::default(),
        "step_decode",
        "cube",
    );
    assert_history(
        &cadmpeg_codec_solidcraft::SolidcraftCodec,
        "solidcraft_source",
        "box",
    );
    assert_history(
        &cadmpeg_codec_onshape::OnshapeCodec::new(|ctx, view| {
            let step = cadmpeg_codec_step::StepCodec::default();
            let token = Codec::native_token(&step);
            cadmpeg_ir::codec::CodecBackend::decode_impl(&step, ctx, token, view)
        }),
        "onshape_codec",
        "plate",
    );
}
