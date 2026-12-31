// SPDX-License-Identifier: Apache-2.0
//! An Extrude in one component that ends at a face of another component, which
//! stands 7 mm above the root component.

use std::io::Cursor;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickContext, Picks, StepRef};
use cadmpeg_ir::geometry::{InlineSurface, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, wire};
use crate::test_support::native_fixture::f3d_native;
use crate::F3dCodec;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

#[test]
fn an_extrude_ends_at_a_face_in_the_frame_of_the_component_that_holds_it() {
    let bytes = include_bytes!("../../../../corpus/f3d/extrude_to_moved_component.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let ir = result.ir();
    let validation = cadmpeg_check::validate::validate_neutral(ir).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");

    let targets = ir
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Extrude(extrude) => match &extrude.span {
                Some(Span::Between { end, .. }) => match &**end {
                    Limit::ToGeometry { target, .. } => Some(target),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>();
    let [target] = targets.as_slice() else {
        panic!("one Extrude to a face: {targets:?}");
    };
    let Picks::Named(members) = &target.picks else {
        panic!("named picks: {target:?}");
    };
    let [pick] = members.as_slice() else {
        panic!("one pick: {target:?}");
    };
    let Some(
        PickContext::Occurrence(path)
        | PickContext::InContext {
            target: Some(path), ..
        },
    ) = &pick.context
    else {
        panic!("an occurrence context: {pick:?}");
    };
    let [step] = path.0.as_slice() else {
        panic!("one step: {path:?}");
    };
    let StepRef::Occurrence(step) = &step.occurrence else {
        panic!("a known occurrence: {step:?}");
    };
    let occurrence = ir
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id == *step)
        .expect("the occurrence of the target");
    let height = occurrence
        .transform
        .expect("the placement of the occurrence")
        .rows()[2][3];
    assert!((height - 7.0).abs() < 1e-9, "{height}");

    let surface = pick.witness.as_ref().and_then(|held| held.surface.as_ref());
    let Some(InlineSurface::Plane(plane)) = surface else {
        panic!("a plane witness: {pick:?}");
    };
    let (origin, normal) = (plane.origin().get(), *plane.frame().axis().as_raw());
    assert!(origin.z.abs() < 1e-9, "{origin:?}");
    assert!((normal.z.abs() - 1.0).abs() < 1e-9, "{normal:?}");

    let charged = |code: F3dLossCode| {
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == code.kind())
    };
    assert!(!charged(F3dLossCode::FeatureExtrudeLimitFaceUnresolved));
    assert!(!charged(F3dLossCode::FeatureFaceRecipeOwnNameAssumed));

    let native = f3d_native(ir);
    let limits = native
        .design_parameter_scopes
        .iter()
        .flat_map(DesignParameterScope::extrude_limit_faces)
        .collect::<Vec<_>>();
    let [limit] = limits.as_slice() else {
        panic!("one limit face: {limits:?}");
    };
    assert_eq!((limit.own.keys.len(), limit.target.keys.len()), (1, 1));
    let Some([EntityRef::Face(face)]) = pick.resolved.as_deref() else {
        panic!("one resolved face: {pick:?}");
    };
    let face = ir
        .geometry
        .faces
        .iter()
        .find(|held| held.id == *face)
        .expect("the target face is in the model");
    let carrier = ir
        .geometry
        .surfaces
        .iter()
        .find(|held| held.id == face.surface)
        .expect("the surface of the target face");
    assert!(face.id.as_str().contains(&limit.brep_source), "{face:?}");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(held)) = &carrier.geometry else {
        panic!("a plane: {carrier:?}");
    };
    assert_eq!(held, plane);
    let placement = limit.target.placement.rows()[2][3];
    assert!((placement - 0.7).abs() < 1e-12, "{placement}");
}

#[test]
fn an_extrude_runs_toward_the_placed_face_of_another_component() {
    let bytes = include_bytes!("../../../../corpus/f3d/extrude_to_moved_component.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let ir = wire(result.ir());
    let extrude = operation(feature(&ir, "ExtTo"), "extrude");
    assert_eq!(extrude["direction"]["kind"], "profile_normal", "{extrude}");
    assert_eq!(
        extrude["direction"]["reversed"]["value"], false,
        "{extrude}"
    );
    let assumed = F3dLossCode::FeatureExtrudeTargetDirectionAssumed.kind();
    let losses = &result.report().losses;
    assert!(
        losses.iter().all(|loss| loss.code != assumed),
        "{losses:#?}"
    );
}
