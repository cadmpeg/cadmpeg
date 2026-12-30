// SPDX-License-Identifier: Apache-2.0
//! The faces and edges that the topology signatures of each selection specimen
//! pick, by their geometry.
//!
//! A face is given by its outward normal and a point it holds, in millimetres.
//! Every specimen is a 20 x 30 x 10 box on the XY plane, centred on the Z
//! axis.

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{GenerationRole, Generator, NameKind, TopoName};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchPlane};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::topology::Sense;

use super::history::{face_of_name, has_loss, operation};
use super::{decode, T01A, T02A, T03A, T03B, T04A, T04B, T05A, T05B, T05C};
use crate::loss::AlibreLossCode;

const TOLERANCE_MM: f64 = 1.0e-6;

type Expected = ([f64; 3], [f64; 3]);

const PLUS_X: Expected = ([1.0, 0.0, 0.0], [10.0, 0.0, 5.0]);
const MINUS_X: Expected = ([-1.0, 0.0, 0.0], [-10.0, 0.0, 5.0]);
const PLUS_Y: Expected = ([0.0, 1.0, 0.0], [0.0, 15.0, 5.0]);
const MINUS_Y: Expected = ([0.0, -1.0, 0.0], [0.0, -15.0, 5.0]);
const TOP: Expected = ([0.0, 0.0, 1.0], [0.0, 0.0, 10.0]);

fn plane_of(ir: &CadIr, face: &FaceId) -> Option<Expected> {
    let face = ir.geometry.faces.iter().find(|f| &f.id == face)?;
    let surface = ir.geometry.surfaces.iter().find(|s| s.id == face.surface)?;
    let SolvedSurfaceGeometry::Plane(plane) = surface.geometry.solved()? else {
        return None;
    };
    let sign = match face.sense {
        Sense::Forward => 1.0,
        Sense::Reversed => -1.0,
    };
    let normal = plane.frame().axis().as_raw();
    let origin = plane.origin().get();
    Some((
        [sign * normal.x, sign * normal.y, sign * normal.z],
        [origin.x, origin.y, origin.z],
    ))
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn is_face(ir: &CadIr, face: &FaceId, expected: Expected) -> bool {
    let Some((normal, origin)) = plane_of(ir, face) else {
        return false;
    };
    let (want, through) = expected;
    let offset = [
        through[0] - origin[0],
        through[1] - origin[1],
        through[2] - origin[2],
    ];
    (dot(normal, want) - 1.0).abs() <= TOLERANCE_MM && dot(offset, want).abs() <= TOLERANCE_MM
}

fn faces_at(ir: &CadIr, expected: Expected) -> Vec<&FaceId> {
    ir.geometry
        .faces
        .iter()
        .map(|face| &face.id)
        .filter(|face| is_face(ir, face, expected))
        .collect()
}

fn name_of_face<'a>(ir: &'a CadIr, face: &FaceId) -> Option<&'a TopoName> {
    ir.design
        .names
        .entries()
        .get(&EntityRef::Face(face.clone()))?
        .name
        .as_ref()
}

fn role_at(ir: &CadIr, expected: Expected) -> Option<GenerationRole> {
    let faces = faces_at(ir, expected);
    let [face] = faces.as_slice() else {
        panic!("one face at {expected:?}");
    };
    match name_of_face(ir, face)? {
        TopoName::Generated { role, .. } => role.clone(),
        other => panic!("{other:?}"),
    }
}

fn sketch_face<'a>(ir: &'a CadIr, feature: &str) -> Option<&'a FaceId> {
    let FeatureOperation::Sketch(id) = operation(ir, feature) else {
        panic!("sketch feature");
    };
    let sketch = ir.design.sketches.iter().find(|s| &s.id == id).unwrap();
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("placed sketch");
    };
    let [input] = plane.inputs.as_slice() else {
        panic!("one input");
    };
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("picks");
    };
    let Picks::Named(members) = &selection.picks else {
        return None;
    };
    let [pick] = members.as_slice() else {
        panic!("one face");
    };
    let PickTarget::Entity(name) = &pick.target else {
        panic!("a named face");
    };
    Some(face_of_name(ir, name).expect("the name table names the face"))
}

fn assert_sketch_on(ir: &CadIr, feature: &str, expected: Expected) {
    let face = sketch_face(ir, feature).unwrap_or_else(|| panic!("{feature} resolves"));
    assert!(is_face(ir, face, expected), "{feature}: {expected:?}");
}

fn fillet_edges<'a>(ir: &'a CadIr, feature: &str) -> Vec<Vec<&'a FaceId>> {
    let FeatureOperation::Fillet(fillet) = operation(ir, feature) else {
        panic!("fillet");
    };
    let [cadmpeg_ir::design::ops::dressup::FilletSet::Edges { edges, .. }] = fillet.sets.as_slice()
    else {
        panic!("one edge set");
    };
    let Picks::Named(members) = &edges.picks else {
        panic!("named edges");
    };
    members
        .as_slice()
        .iter()
        .map(|member| {
            let PickTarget::Entity(TopoName::Bounded { faces, ends, .. }) = &member.target else {
                panic!("an edge named by its faces");
            };
            assert!(ends.is_empty());
            assert!(member.resolved.is_none());
            faces
                .iter()
                .map(|name| face_of_name(ir, name).expect("the name table names the face"))
                .collect()
        })
        .collect()
}

fn assert_fillet_edges(ir: &CadIr, feature: &str, expected: &[[Expected; 2]]) {
    let edges = fillet_edges(ir, feature);
    assert_eq!(edges.len(), expected.len(), "{feature}");
    for (edge, pair) in edges.iter().zip(expected) {
        let [first, second] = edge.as_slice() else {
            panic!("two faces beside an edge");
        };
        let straight = is_face(ir, first, pair[0]) && is_face(ir, second, pair[1]);
        let crossed = is_face(ir, first, pair[1]) && is_face(ir, second, pair[0]);
        assert!(straight || crossed, "{feature}: {pair:?}");
    }
}

fn no_unresolved_selection(result: &cadmpeg_ir::codec::DecodeResult) {
    for code in [
        AlibreLossCode::HistoryFaceSelectionUnresolved,
        AlibreLossCode::HistoryEdgeSelectionUnresolved,
    ] {
        assert!(!has_loss(result, code));
    }
}

#[test]
fn two_fillet_features_pick_their_own_edges() {
    let result = decode(T01A);
    let ir = result.ir();
    no_unresolved_selection(&result);
    assert_fillet_edges(ir, "Fillet3", &[[PLUS_X, PLUS_Y]]);
    assert_fillet_edges(ir, "Fillet4", &[[MINUS_X, MINUS_Y]]);
}

#[test]
fn one_fillet_over_three_edges_picks_each_edge() {
    let result = decode(T02A);
    let ir = result.ir();
    no_unresolved_selection(&result);
    assert_fillet_edges(
        ir,
        "Fillet3",
        &[[PLUS_X, PLUS_Y], [MINUS_X, PLUS_Y], [MINUS_X, MINUS_Y]],
    );
}

#[test]
fn a_sketch_on_the_end_face_and_one_on_a_lateral_face_pick_those_faces() {
    for (bytes, lateral) in [(T03A, PLUS_X), (T03B, MINUS_Y)] {
        let result = decode(bytes);
        let ir = result.ir();
        no_unresolved_selection(&result);
        assert_sketch_on(ir, "Sketch3", TOP);
        assert_sketch_on(ir, "Sketch5", lateral);
    }
}

#[test]
fn a_face_that_a_later_feature_trims_stays_one_face() {
    let result = decode(T04A);
    let ir = result.ir();
    no_unresolved_selection(&result);
    assert_fillet_edges(ir, "Fillet3", &[[PLUS_X, PLUS_Y]]);
    assert_eq!(faces_at(ir, TOP).len(), 1);
    assert_sketch_on(ir, "Sketch4", TOP);
    assert_sketch_on(ir, "Sketch6", TOP);
}

#[test]
fn a_face_split_by_a_later_feature_resolves_before_the_split_and_splits_in_the_final_body() {
    let result = decode(T04B);
    let ir = result.ir();
    no_unresolved_selection(&result);
    assert_fillet_edges(ir, "Fillet3", &[[PLUS_X, PLUS_Y]]);
    let pieces = faces_at(ir, TOP);
    assert_eq!(pieces.len(), 2);
    let base_extrude = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Extrude2"))
        .expect("Extrude2")
        .id
        .clone();
    let expected_unsplit = TopoName::Generated {
        kind: NameKind::Face,
        feature: base_extrude.clone(),
        role: Some(GenerationRole::End),
        generator: None,
        index: None,
    };
    for feature in ["Sketch4", "Sketch6"] {
        let FeatureOperation::Sketch(id) = operation(ir, feature) else {
            panic!("sketch feature");
        };
        let sketch = ir.design.sketches.iter().find(|s| &s.id == id).unwrap();
        let SketchPlane::Placed(plane) = &sketch.plane else {
            panic!("placed sketch");
        };
        let [input] = plane.inputs.as_slice() else {
            panic!("one input");
        };
        let Some(InputReference::Picks(selection)) = &input.reference else {
            panic!("picks");
        };
        let Picks::Named(members) = &selection.picks else {
            panic!("{feature} should resolve before the split");
        };
        let [pick] = members.as_slice() else {
            panic!("one face");
        };
        assert_eq!(
            pick.target,
            PickTarget::Entity(expected_unsplit.clone()),
            "{feature}"
        );
    }
    let mut names = Vec::new();
    for piece in pieces {
        let Some(TopoName::Split {
            feature: Some(cut),
            from,
            piece: Some(wall),
            side: None,
        }) = name_of_face(ir, piece)
        else {
            panic!("a piece of a split face");
        };
        assert_eq!(&**from, &expected_unsplit);
        assert_ne!(cut, &base_extrude);
        names.push(*wall);
    }
    names.sort_unstable();
    assert_eq!(names, [1, 3]);
}

#[test]
fn the_front_face_is_the_start_cap_and_the_back_face_the_end_cap() {
    let end_of_reversed = ([0.0, 0.0, -1.0], [0.0, 0.0, -10.0]);
    let start_of_reversed = ([0.0, 0.0, 1.0], [0.0, 0.0, 0.0]);
    let end_of_normal = ([0.0, 0.0, 1.0], [0.0, 0.0, 10.0]);
    let start_of_normal = ([0.0, 0.0, -1.0], [0.0, 0.0, 0.0]);

    let result = decode(T05A);
    let ir = result.ir();
    no_unresolved_selection(&result);
    assert_sketch_on(ir, "Sketch3", end_of_reversed);
    assert_eq!(role_at(ir, end_of_reversed), Some(GenerationRole::End));
    assert_eq!(role_at(ir, start_of_reversed), Some(GenerationRole::Start));

    let result = decode(T05B);
    let ir = result.ir();
    no_unresolved_selection(&result);
    assert_sketch_on(ir, "Sketch3", end_of_normal);
    assert_eq!(role_at(ir, end_of_normal), Some(GenerationRole::End));
    assert_eq!(role_at(ir, start_of_normal), Some(GenerationRole::Start));

    let result = decode(T05C);
    let ir = result.ir();
    no_unresolved_selection(&result);
    assert_sketch_on(ir, "Sketch3", start_of_reversed);
    assert_eq!(role_at(ir, start_of_reversed), Some(GenerationRole::Start));
    assert_eq!(role_at(ir, end_of_reversed), Some(GenerationRole::End));
}

#[test]
fn the_lateral_faces_of_an_extrusion_are_its_sides() {
    let result = decode(T01A);
    let ir = result.ir();
    for face in [PLUS_X, MINUS_X, PLUS_Y, MINUS_Y] {
        assert_eq!(role_at(ir, face), Some(GenerationRole::Side));
    }
}

fn generating_curve(ir: &CadIr, expected: Expected) -> &PlanarCurve {
    let faces = faces_at(ir, expected);
    let [face] = faces.as_slice() else {
        panic!("one face at {expected:?}");
    };
    let Some(TopoName::Generated {
        generator: Some(Generator::SketchEntity(id)),
        index: None,
        ..
    }) = name_of_face(ir, face)
    else {
        panic!("a face with a generating sketch entity at {expected:?}");
    };
    let entity = ir
        .design
        .sketch_entities
        .iter()
        .find(|entity| &entity.id == id)
        .expect("the generator is a sketch entity of the design");
    match &entity.definition {
        EntityDefinition::Free(curve) => curve,
        EntityDefinition::Defined { .. } => panic!("a free curve"),
    }
}

#[test]
fn each_side_of_an_extrusion_names_the_sketch_line_it_was_swept_from() {
    let result = decode(T01A);
    let ir = result.ir();
    for expected in [PLUS_X, MINUS_X, PLUS_Y, MINUS_Y] {
        let PlanarCurve::Line { start, end } = generating_curve(ir, expected) else {
            panic!("a line");
        };
        let (normal, through) = expected;
        for at in [start.get(), end.get()] {
            let offset = [at.u - through[0], at.v - through[1], 0.0];
            assert!(dot(offset, normal).abs() <= TOLERANCE_MM, "{expected:?}");
        }
    }
}

#[test]
fn loft_caps_follow_section_order() {
    let result = decode(super::LOFT);
    let ir = result.ir();
    assert_eq!(
        role_at(ir, ([0.0, 0.0, -1.0], [0.0, 0.0, 0.0])),
        Some(GenerationRole::Start)
    );
    assert_eq!(
        role_at(ir, ([0.0, 0.0, 1.0], [0.0, 0.0, super::LOFT_HEIGHT])),
        Some(GenerationRole::End)
    );
}

#[test]
fn a_full_revolution_keeps_its_profile_faces_without_angle_caps() {
    let result = decode(super::CONE);
    let roles: Vec<_> = result
        .ir()
        .design
        .names
        .entries()
        .values()
        .filter_map(|entry| match &entry.name {
            Some(TopoName::Generated {
                kind: NameKind::Face,
                role: Some(role),
                ..
            }) => Some(role.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        roles,
        vec![GenerationRole::Other(cadmpeg_ir::codec_name!("alibre:LF")); 3]
    );
}

#[test]
fn blind_extrusion_direction_agrees_with_its_caps() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;

    for (bytes, reversed, end_z) in [
        (T05A, true, -10.0),
        (T05B, false, 10.0),
        (T05C, true, -10.0),
    ] {
        let result = decode(bytes);
        let ir = result.ir();
        let extrusion = ir
            .design
            .features
            .iter()
            .find_map(|feature| match &feature.definition.operation {
                FeatureOperation::Extrude(extrusion) => Some(extrusion),
                _ => None,
            })
            .expect("base extrusion");
        assert_eq!(
            extrusion.direction,
            Some(ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(reversed)),
            })
        );
        let normal_z = if reversed { -1.0 } else { 1.0 };
        assert_eq!(
            role_at(ir, ([0.0, 0.0, normal_z], [0.0, 0.0, end_z])),
            Some(GenerationRole::End)
        );
        assert!(!has_loss(
            &result,
            AlibreLossCode::HistoryDirectionFlagAssumed
        ));
    }
}

#[test]
fn fillet_keeps_readable_edges_and_marks_unreadable_signature_native() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, root) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(T01A, &arena, &policy).unwrap();
    let container = crate::container::AlibreContainer::open(&ctx, root).unwrap();
    let step = container
        .stream(&ctx, crate::container::STEP_STREAM)
        .unwrap();
    let part = crate::part21::parse(&ctx, step.window()).unwrap();
    let mut history = crate::history::read(&part).unwrap().unwrap();
    let fillet = history
        .features
        .iter_mut()
        .find(|f| f.name == "Fillet3")
        .expect("Fillet3");
    let crate::history::Operation::Fillet {
        edge_signatures, ..
    } = &mut fillet.operation
    else {
        panic!("expected fillet");
    };
    edge_signatures.push("bad:signature".to_owned());

    let decoded = decode(T01A);
    let mut ir = CadIr::empty();
    ir.tolerances = decoded.ir().tolerances;
    ir.geometry = decoded.ir().geometry.clone();
    let definition = cadmpeg_ir::ids::ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("alibre", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    );
    let autograph = container
        .stream(&ctx, crate::container::AUTOGRAPH_STREAM)
        .ok()
        .and_then(|stream| crate::autograph::Autograph::parse(stream.window()));
    let mut losses = Vec::new();
    crate::design::project(
        &ctx,
        &mut ir,
        &history,
        autograph.as_ref(),
        &definition,
        &mut losses,
    )
    .unwrap();
    let FeatureOperation::Fillet(fillet) = operation(&ir, "Fillet3") else {
        panic!("expected fillet");
    };
    let cadmpeg_ir::design::ops::dressup::FilletSet::Edges { edges, .. } = &fillet.sets[0] else {
        panic!("expected edge set");
    };
    let Picks::Named(members) = &edges.picks else {
        panic!("expected named picks, got {:?}", edges.picks);
    };
    let picks = members.as_slice();
    assert_eq!(picks.len(), 2);
    assert!(matches!(picks[0].target, PickTarget::Entity(_)));
    assert!(matches!(
        picks[1].target,
        PickTarget::Native { within: None }
    ));
    assert!(losses
        .iter()
        .any(|loss| loss.code == AlibreLossCode::HistoryEdgeSelectionUnresolved.kind()));
}
