// SPDX-License-Identifier: Apache-2.0
//! `SolidWorks` synthesis from a Fusion design and its CADIR JSON form.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::construction::{
    ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchPlane};
use cadmpeg_ir::design::options::Boolean;
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::design;

fn write(ir: &CadIr) -> (Vec<u8>, Vec<LossNote>) {
    let plan = cadmpeg_codec_sldprt::SldprtCodec
        .plan(EncodeInput::new(ir, None))
        .expect("plan SolidWorks synthesis");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("write SolidWorks part");
    (bytes, report.losses)
}

/// The cube as a Fusion design of one rectangle and its extrusion, which the
/// Fusion decoder leaves unresolved.
fn fusion_cube() -> CadIr {
    let mut ir = design::cube();
    design::push_sketch(
        &mut ir,
        "Base",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]),
    );
    design::push_extrusion(&mut ir, "Boss", "Base", Boolean::NewBody, 10.0);
    let SketchPlane::Placed(plane) = &mut ir.design.sketches[0].plane else {
        unreachable!("the sketch is placed");
    };
    plane.inputs = vec![ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(design::picked(
            PickTarget::Principal {
                entity: PrincipalEntity::XyPlane,
                container: None,
            },
        ))),
        value: None,
        reversed: None,
    }];
    let plan = cadmpeg_codec_f3d::F3dCodec
        .plan(EncodeInput::new(&ir, None))
        .expect("plan Fusion design");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("write Fusion design");
    let decoded = cadmpeg_codec_f3d::F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode Fusion design");
    let mut ir = decoded.into_parts().0;
    let design = &mut ir.design;
    let [sketch] = design.sketches.as_slice() else {
        panic!("one sketch: {:#?}", report.losses);
    };
    let extrusion = design::extrusion(sketch.id.clone(), Boolean::NewBody, 10.0);
    let [_, boss] = design.features.as_mut_slice() else {
        panic!("a sketch and an extrusion: {:#?}", report.losses);
    };
    boss.definition.operation = FeatureOperation::Extrude(Box::new(extrusion));
    ir
}

/// The part and the losses of `ir`, which its CADIR JSON form gives too.
fn written_alike(name: &str, ir: &CadIr) -> (Vec<u8>, Vec<LossNote>) {
    let json = ir.to_canonical_json().expect("serialize CADIR");
    let saved = CadIr::from_json(&json).expect("read CADIR JSON");
    let (direct, direct_losses) = write(ir);
    let (via_json, json_losses) = write(&saved);
    assert_eq!(direct_losses, json_losses, "{name}");
    assert_eq!(
        direct.iter().zip(&via_json).position(|(a, b)| a != b),
        None,
        "{name}"
    );
    assert_eq!(direct.len(), via_json.len(), "{name}");
    (direct, direct_losses)
}

#[test]
fn a_fusion_sketch_and_extrusion_are_native_solidworks_features() {
    let (bytes, losses) = written_alike("cube", &fusion_cube());
    assert!(
        losses
            .iter()
            .all(|loss| loss.code.local_code() != "writer.features-omitted"),
        "{losses:#?}"
    );
    let decoded = cadmpeg_codec_sldprt::SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode SolidWorks part");
    let ir = decoded.ir();
    let [sketch] = ir.design.sketches.as_slice() else {
        panic!("one sketch: {:#?}", ir.design.sketches);
    };
    let extrusion = ir
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Extrude(extrude) => Some(extrude),
            _ => None,
        })
        .expect("the extrusion decodes");
    assert!(
        matches!(
            &extrusion.profile.picks,
            Picks::Named(picks)
                if matches!(picks.as_slice(), [picked] if picked.target == PickTarget::Sketch(sketch.id.clone()))
        ),
        "{extrusion:#?}"
    );
    let Some(Span::Between { end, .. }) = &extrusion.span else {
        panic!("a blind extrusion: {extrusion:#?}");
    };
    let Limit::Amount(depth) = end.as_ref() else {
        panic!("a blind extrusion: {extrusion:#?}");
    };
    let depth = ir.dimension_value(depth).expect("the depth resolves");
    assert!(
        depth.is_some_and(|depth| (depth.get() - 10.0).abs() < 1.0e-9),
        "{depth:?}"
    );
}

/// The lines, arcs and circles of the sketches of `ir`.
fn curves(ir: &CadIr) -> [usize; 3] {
    let mut counts = [0; 3];
    for entity in &ir.design.sketch_entities {
        let (EntityDefinition::Free(curve)
        | EntityDefinition::Defined {
            solved: Some(curve),
            ..
        }) = &entity.definition
        else {
            continue;
        };
        match curve {
            PlanarCurve::Line { .. } => counts[0] += 1,
            PlanarCurve::Arc { .. } => counts[1] += 1,
            PlanarCurve::Circle { .. } => counts[2] += 1,
            _ => {}
        }
    }
    counts
}

#[test]
fn fusion_design_synthesis_matches_its_cadir_json() {
    let fixtures: [(&str, &[u8]); 4] = [
        (
            "region A",
            include_bytes!("../../../../corpus/f3d/region_A.f3d"),
        ),
        (
            "region B",
            include_bytes!("../../../../corpus/f3d/region_B.f3d"),
        ),
        (
            "region C",
            include_bytes!("../../../../corpus/f3d/region_C.f3d"),
        ),
        (
            "region D",
            include_bytes!("../../../../corpus/f3d/region_D.f3d"),
        ),
    ];
    for (name, source) in fixtures {
        let decoded = cadmpeg_codec_f3d::F3dCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap_or_else(|error| panic!("{name}: decode Fusion: {error}"));
        let source = decoded.ir();
        let (bytes, losses) = written_alike(name, source);
        let written = cadmpeg_codec_sldprt::SldprtCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap_or_else(|error| panic!("{name}: decode SolidWorks: {error}"));
        let written = written.ir();
        assert_eq!(curves(written), curves(source), "{name}");
        for feature in &source.design.features {
            let named = losses
                .iter()
                .filter(|loss| loss.code.local_code() == "writer.features-omitted")
                .filter(|loss| loss.message.contains(feature.id.as_str()))
                .count();
            let native = written
                .design
                .features
                .iter()
                .filter(|native| native.name == feature.name)
                .count();
            assert_eq!(named + native, 1, "{name}: {}", feature.id);
        }
    }
}
