// SPDX-License-Identifier: Apache-2.0
//! Decode-owner unit tests.

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::CadIr;

fn options_at(depth: DecodeDepth) -> DecodeOptions {
    DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    }
}

#[track_caller]
fn support_sides(ir: &CadIr) -> &[IntcurveSupportSide; 2] {
    let ProceduralCurveDefinition::Intersection { context, .. } =
        &ir.geometry.procedural_curves[0].definition()
    else {
        panic!("typed intersection");
    };
    context.sides()
}

mod attribute_lists;
mod emission;
mod metadata;
mod parameterization;
mod pcurves;
mod selection;
mod support_uv;
