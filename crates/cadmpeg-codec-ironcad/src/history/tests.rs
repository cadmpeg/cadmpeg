// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::report::loss::LossNote;
use std::io::Cursor;

use cadmpeg_core::decode::{
    ArenaClass, DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, View,
};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{Evaluation, StateBase};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily, StoredOrigin};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::{Boolean, BooleanOp, NativeOption};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;

use super::{
    confirm_whole_part, project, BodyFaces, Boundary, FeatureKernel, FeatureRecord, Held,
    PartResult, PartShapes, Swept, Tool, Verified,
};
use crate::feature_objects::{FeatureObject, RecordKey, Shape, SpecialSweep};
use crate::loss::IronCadLossCode;
use crate::sweep::{Curve, End, Extent, Loop, Profile, Segment};
use crate::test_support::{corpus, scene_with_shape_data};
use crate::IronCadCodec;

const BOX: &str = "Box_50x40x25.ics";
const SCENE: &str = "Ironcad_2025_simple_test_parts.ics";
/// The part of `SCENE` that joins a cylinder to a block and cuts a hole.
const COMPOUND: &str = "ironcad:model:product-definition#2";

fn decode(bytes: Vec<u8>, demand: DecodeDepth) -> DecodeResult {
    let options = DecodeOptions {
        demand: demand.into(),
        ..DecodeOptions::default()
    };
    IronCadCodec
        .decode(&mut Cursor::new(bytes), &options)
        .unwrap()
}

fn charged(result: &DecodeResult) -> usize {
    let code = IronCadLossCode::FeatureShapeRetained.note("").code;
    let losses = &result.report().losses;
    losses.iter().filter(|loss| loss.code == code).count()
}

/// The arena classes that the retained kernel record `ordinal` holds
/// undecoded.
fn untyped(result: &DecodeResult, ordinal: usize) -> Option<Vec<ArenaClass>> {
    let id = format!("ironcad:source:kernel-record#{ordinal}");
    result
        .source_fidelity()
        .retained_record(&id)
        .map(|record| record.untyped().iter().copied().collect())
}

fn feature<'a>(result: &'a DecodeResult, id: &str) -> &'a Feature {
    let mut features = result.ir().design.features.iter();
    features.find(|feature| feature.id.as_str() == id).unwrap()
}

fn extrude<'a>(result: &'a DecodeResult, id: &str) -> &'a Extrude {
    match &feature(result, id).definition.operation {
        FeatureOperation::Extrude(extrude) => extrude,
        other => panic!("{id} is no extrude: {other:?}"),
    }
}

/// The amount of the one limit that is off the profile plane.
fn depth(extrude: &Extrude) -> f64 {
    let Some(Span::Between { start, end }) = &extrude.span else {
        panic!("two limits: {:?}", extrude.span);
    };
    let (Limit::AtOrigin, Limit::Amount(Dimension::Literal(depth))) = (&**start, &**end) else {
        panic!("a depth ahead of the profile: {:?}", extrude.span);
    };
    depth.get()
}

/// Moves the stored matrix of the block, whose last row is
/// `(-0.025, -0.02, 0, 1)`, along x.
fn move_matrix(data: &mut [u8]) {
    let number = |at: usize| f64::from_le_bytes(data[at..at + 8].try_into().unwrap());
    let rows: Vec<usize> = (0..data.len() - 31)
        .filter(|&at| number(at) == -0.025 && number(at + 8) == -0.02 && number(at + 24) == 1.0)
        .collect();
    let [row] = rows[..] else {
        panic!("one matrix: {rows:?}");
    };
    data[row..][..8].copy_from_slice(&(-0.015_f64).to_le_bytes());
}

/// Sets the depth of the block ahead of its profile, slot 55 of its sweep
/// table.
fn set_depth(data: &mut [u8], depth: f64) {
    let stored = 0.025_f64.to_le_bytes();
    let slot = [55_u32.to_le_bytes(), 1_u32.to_le_bytes()].concat();
    let at = data
        .windows(slot.len())
        .position(|window| window == slot)
        .unwrap();
    let value = data[at..]
        .windows(stored.len())
        .position(|window| window == stored)
        .unwrap();
    data[at + value..][..8].copy_from_slice(&depth.to_le_bytes());
}

#[test]
fn a_block_that_its_record_and_its_part_confirm_is_an_extruded_rectangle() {
    let result = decode(scene_with_shape_data(BOX, |_| ()), DecodeDepth::Design);
    assert_eq!(charged(&result), 0);
    assert_eq!(untyped(&result, 0), Some(vec![ArenaClass::Model]));
    let block = extrude(&result, "ironcad:design:feature#0-1");
    assert_eq!(depth(block), 25.0);
    assert_eq!(block.output.boolean, Some(Boolean::NewBody));
    assert_eq!(
        result.source_fidelity().annotations.exactness()["ironcad:design:feature#0-1"]
            .fields()
            .get("definition.operation.value.output.boolean"),
        Some(&cadmpeg_ir::Exactness::Inferred)
    );
    let mut lengths: Vec<f64> = result
        .ir()
        .design
        .sketch_entities
        .iter()
        .filter(|entity| entity.construction == Some(false))
        .map(|entity| match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Line { start, end }) => {
                (end.get().u - start.get().u).hypot(end.get().v - start.get().v)
            }
            other => panic!("no line: {other:?}"),
        })
        .collect();
    lengths.sort_by(f64::total_cmp);
    for (length, expected) in lengths.iter().zip([40.0, 40.0, 50.0, 50.0]) {
        assert!((length - expected).abs() < 1.0e-9, "{lengths:?}");
    }
    assert_eq!(lengths.len(), 4);
    let [scope] = result.ir().design.scopes.as_slice() else {
        panic!("one part");
    };
    assert_eq!(scope.current[0].bodies.len(), 1);
    assert!(result.ir().design.evaluations.is_empty());
}

fn assert_charged_block(result: &DecodeResult) {
    assert_eq!(charged(result), 1);
    assert_eq!(untyped(result, 0), Some(vec![ArenaClass::Design]));
    assert!(result.ir().design.sketches.is_empty());
    let block = feature(result, "ironcad:design:feature#0-1");
    assert_eq!(block.name.as_deref(), Some("Block"));
    assert!(
        matches!(
            block.definition.operation,
            FeatureOperation::Unresolved {
                family: OperationFamily::Extrude,
                ..
            }
        ),
        "{:?}",
        block.definition.operation
    );
}

#[test]
fn a_depth_that_the_kernel_record_does_not_have_stays_charged() {
    let edited = scene_with_shape_data(BOX, |data| set_depth(data, 0.026));
    assert_charged_block(&decode(edited, DecodeDepth::Design));
}

#[test]
fn a_matrix_that_is_not_the_stored_placement_stays_charged() {
    let edited = scene_with_shape_data(BOX, |data| move_matrix(data));
    assert_charged_block(&decode(edited, DecodeDepth::Design));
}

#[test]
fn geometry_depth_states_no_history() {
    let result = decode(corpus(BOX), DecodeDepth::Geometry);
    assert_eq!(charged(&result), 0, "a loss of what was not asked for");
    assert_eq!(untyped(&result, 0), Some(vec![ArenaClass::Design]));
    assert!(result.ir().design.features.is_empty());
    assert!(result.ir().design.scopes.is_empty());
}

#[test]
fn a_part_of_several_shapes_joins_and_cuts_the_solids_of_its_records() {
    let result = decode(corpus(SCENE), DecodeDepth::Design);
    assert_eq!(charged(&result), 0);
    let expected = [
        ("2-1", Boolean::NewBody, Some(25.0), 6),
        ("2-2", boolean(BooleanOp::Join), Some(50.0), 3),
        ("2-3", boolean(BooleanOp::Cut), None, 3),
    ];
    for (key, boolean, length, faces) in expected {
        let id = format!("ironcad:design:feature#{key}");
        let shape = extrude(&result, &id);
        assert_eq!(shape.output.boolean, Some(boolean), "{id}");
        if let Some(length) = length {
            assert!((depth(shape) - length).abs() < 1.0e-9, "{id}");
        } else {
            let Some(Span::Between { end, .. }) = &shape.span else {
                panic!("two limits: {:?}", shape.span);
            };
            assert_eq!(**end, Limit::ThroughAll, "{id}");
        }
        let evaluation = result
            .ir()
            .design
            .evaluations
            .iter()
            .find(|evaluation| match &evaluation.of {
                Evaluated::State(Position::After(Member::Feature(feature)))
                | Evaluated::Tool(feature) => feature.as_str() == id,
                Evaluated::State(_) => false,
            })
            .unwrap();
        assert_eq!(
            matches!(evaluation.of, Evaluated::Tool(_)),
            key != "2-1",
            "the first solid is a state: {id}"
        );
        assert_eq!(evaluation.scope.as_str(), COMPOUND);
        let content = evaluation.content.as_ref().unwrap();
        assert_eq!(content.base, StateBase::Empty);
        assert_eq!(content.delta.records.bodies.len(), 1);
        assert_eq!(content.delta.records.faces.len(), faces, "{id}");
    }
    let blend = &feature(&result, "ironcad:design:feature#2-4").definition;
    let FeatureOperation::Native {
        kind,
        native_options,
        ..
    } = &blend.operation
    else {
        panic!("a native operation: {:?}", blend.operation);
    };
    assert_eq!(kind.as_str(), "ironcad:edge_treatment");
    let sizes: Vec<_> = native_options
        .iter()
        .map(|(name, size)| match size {
            NativeOption::Length(Dimension::Literal(size)) => (name.as_str(), size.get()),
            other => panic!("no length: {other:?}"),
        })
        .collect();
    assert_eq!(sizes, [("ironcad:size_1", 2.0), ("ironcad:size_2", 2.0)]);
}

fn boolean(op: BooleanOp) -> Boolean {
    Boolean::Apply { op, targets: None }
}

fn disk(id: u32, removes: bool) -> FeatureObject {
    FeatureObject {
        id,
        name: "Disk".to_owned(),
        source: None,
        record: None,
        shape: Shape::Sweep {
            revolved: false,
            swept: Some(Swept {
                profile: Profile {
                    frame: Transform::identity(),
                    curves: vec![Curve::Circle {
                        center: [0.0, 0.0],
                        radius: 2.0,
                        construction: false,
                    }],
                },
                extent: Extent::Length {
                    behind: End::At(0.0),
                    ahead: End::At(1.0),
                },
                draft: 0.0,
                removes,
            }),
            special: None,
        },
        placement: Some(Transform::identity()),
    }
}

fn part(shapes: Vec<FeatureObject>) -> PartShapes {
    PartShapes {
        definition: ProductDefinitionId::mint("ironcad:model:product-definition#0").unwrap(),
        result: 0,
        shapes,
    }
}

fn verified() -> Verified {
    Verified {
        records: vec![0],
        source: 0,
        placement: Transform::identity(),
        boundary: Boundary::default(),
        tool: Tool {
            geometry: Topology::default(),
            attributes: Vec::new(),
            leaves_native: false,
        },
    }
}

#[test]
fn a_first_shape_that_removes_material_is_not_confirmed() {
    let topology = Topology::default();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let result = PartResult {
        faces: &BodyFaces::new(&topology),
        bodies: &[],
    };
    for (removes, kept) in [(true, false), (false, true)] {
        let part = part(vec![disk(1, removes), disk(2, true)]);
        let mut shapes = [Some(verified()), Some(verified())];
        confirm_whole_part(&ctx, &part, &mut shapes, &result).unwrap();
        assert_eq!(shapes[0].is_some(), kept, "{removes}");
        assert!(shapes[1].is_some());
    }
}

#[test]
fn a_part_that_repeats_a_shape_identifier_states_no_history() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    for (ids, features) in [([1, 1], 0), ([1, 2], 2)] {
        let part = part(ids.map(|id| disk(id, false)).to_vec());
        let mut ir = CadIr::empty();
        ir.model.product_definitions.push(ProductDefinition::new(
            part.definition.clone(),
            Storage::Embedded,
        ));
        let mut losses = Vec::new();
        let settled = project(&ctx, &mut ir, &[part], &[], &mut losses).unwrap();
        assert!(settled.is_empty());
        assert_eq!(ir.design.features.len(), features, "{ids:?}");
        assert_eq!(ir.design.scopes.len(), features / 2);
        assert!(losses.is_empty());
    }
}

const BLOCK_RECORD: RecordKey = RecordKey::Start(4);

/// A shape of the part of [`BOX`]. The one placement of its block maps the
/// record of the block to the part.
fn boxed(id: u32, shape: Shape, x: f64) -> FeatureObject {
    let placement = Transform::affine([
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, -20.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    FeatureObject {
        id,
        name: "Shape".to_owned(),
        source: None,
        record: (!matches!(shape, Shape::Other | Shape::EdgeTreatment { .. }))
            .then_some(BLOCK_RECORD),
        shape,
        placement: Some(placement.unwrap()),
    }
}

fn block() -> Shape {
    let corners = [
        [0.0, 0.0],
        [50.0, 0.0],
        [50.0, 40.0],
        [0.0, 40.0],
        [0.0, 0.0],
    ];
    let segments = corners.windows(2).map(|ends| Segment {
        start: ends[0],
        end: ends[1],
        bulge: 0.0,
    });
    Shape::Sweep {
        revolved: false,
        swept: Some(Swept {
            profile: Profile {
                frame: Transform::identity(),
                curves: vec![Curve::Chain(Loop {
                    segments: segments.collect(),
                })],
            },
            extent: Extent::Length {
                behind: End::At(0.0),
                ahead: End::At(25.0),
            },
            draft: 0.0,
            removes: false,
        }),
        special: None,
    }
}

/// The history of the part of [`BOX`] with `shapes` in place of its own, and
/// what it holds of the record of the block.
fn history(shapes: Vec<FeatureObject>) -> (CadIr, Option<Held>) {
    history_with_losses(shapes, &mut Vec::new())
}

fn history_with_losses(
    shapes: Vec<FeatureObject>,
    losses: &mut Vec<LossNote>,
) -> (CadIr, Option<Held>) {
    let decoded = decode(corpus(BOX), DecodeDepth::Geometry);
    let record = decoded
        .source_fidelity()
        .retained_record("ironcad:source:kernel-record#0")
        .unwrap();
    let bytes = record.data().unwrap();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let mut ir = decoded.ir().clone();
    let part = PartShapes {
        definition: ir.model.product_definitions[0].id.clone(),
        result: 0,
        shapes,
    };
    let record = FeatureRecord {
        ordinal: 0,
        carrier: "record 0".to_owned(),
        bytes: View::over_retained(bytes),
        key: Some(BLOCK_RECORD),
        kernel: if bytes.starts_with(b"ACIS") {
            FeatureKernel::AcisBinary
        } else {
            FeatureKernel::Parasolid
        },
    };
    let held = project(&ctx, &mut ir, &[part], &[record], losses).unwrap();
    (ir, held.get(&0).copied())
}

fn operation(ir: &CadIr, at: usize) -> &FeatureOperation {
    let own = ir
        .design
        .features
        .iter()
        .filter(|feature| !feature.id.as_str().ends_with("sketch"));
    let features: Vec<_> = own.collect();
    &features[at].definition.operation
}

fn solid(evaluation: &Evaluation) -> &Topology {
    &evaluation.content.as_ref().unwrap().delta.records
}

#[test]
fn a_part_in_a_part_is_the_stored_body_that_the_later_shapes_change() {
    let blend = || {
        let shape = Shape::EdgeTreatment {
            kind: Some(3),
            sizes: [None; 2],
        };
        boxed(6, shape, 0.0)
    };
    let (ir, held) = history(vec![boxed(5, Shape::Part, -25.0), blend()]);
    assert!(held.is_some());
    let [evaluation] = &ir.design.evaluations[..] else {
        panic!("one state: {:?}", ir.design.evaluations);
    };
    let FeatureOperation::Stored { bodies, origin, .. } = operation(&ir, 0) else {
        panic!("a stored body: {:?}", operation(&ir, 0));
    };
    assert_eq!(*origin, StoredOrigin::Base {});
    let state: Vec<_> = solid(evaluation)
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    assert_eq!(bodies.as_deref(), Some(&state[..]));
    assert!(matches!(
        evaluation.of,
        Evaluated::State(Position::After(_))
    ));

    let (ir, held) = history(vec![blend(), boxed(5, Shape::Part, -25.0)]);
    assert!(held.is_some());
    assert!(matches!(ir.design.evaluations[0].of, Evaluated::Tool(_)));
    let FeatureOperation::Native { kind, .. } = operation(&ir, 1) else {
        panic!("no sense of the boolean is stored: {:?}", operation(&ir, 1));
    };
    assert_eq!(kind.as_str(), "ironcad:part");
}

#[test]
fn a_part_that_only_holds_a_part_is_its_current_body() {
    let (ir, held) = history(vec![boxed(5, Shape::Part, -25.0)]);
    assert_eq!(held, Some(Held::Solid));
    assert!(ir.design.evaluations.is_empty());
    let FeatureOperation::Stored { bodies, .. } = operation(&ir, 0) else {
        panic!("a stored body: {:?}", operation(&ir, 0));
    };
    assert_eq!(
        *bodies,
        Some(ir.model.product_definitions[0].bodies.clone())
    );

    let (ir, held) = history(vec![boxed(5, Shape::Part, -24.0)]);
    assert_eq!(held, None, "another place");
    assert!(matches!(operation(&ir, 0), FeatureOperation::Native { .. }));
}

#[test]
fn a_linked_shape_is_the_sweep_that_it_repeats_at_its_own_place() {
    let linked = |x, source| FeatureObject {
        source: Some(source),
        ..boxed(2, Shape::Other, x)
    };
    for link_first in [false, true] {
        let mut shapes = vec![boxed(1, block(), -25.0), linked(-25.0, 1)];
        if link_first {
            shapes.reverse();
        }
        let (ir, held) = history(shapes);
        assert!(held.is_some());
        for at in [0, 1] {
            let FeatureOperation::Extrude(extrude) = operation(&ir, at) else {
                panic!("an extrude: {:?}", operation(&ir, at));
            };
            assert_eq!(depth(extrude), 25.0);
        }
        let [first, second] = &ir.design.evaluations[..] else {
            panic!("two solids");
        };
        assert_eq!(solid(second).faces.len(), 6);
        assert_ne!(solid(first).bodies[0].id, solid(second).bodies[0].id);
    }
    let native = |shapes| {
        let (ir, _) = history(shapes);
        matches!(operation(&ir, 1), FeatureOperation::Native { .. })
    };
    let away = FeatureObject {
        placement: Some(
            Transform::affine([
                [1.0, 0.0, 0.0, 100.0],
                [0.0, 1.0, 0.0, 100.0],
                [0.0, 0.0, 1.0, 100.0],
            ])
            .unwrap(),
        ),
        ..linked(0.0, 1)
    };
    assert!(native(vec![boxed(1, block(), -25.0), away]));
    assert!(native(vec![boxed(1, block(), -25.0), linked(-25.0, 3)]));
    assert!(native(vec![boxed(5, Shape::Part, -25.0), linked(-25.0, 5)]));
}

#[test]
fn a_linked_cut_at_index_zero_is_dropped() {
    let mut cut = block();
    if let Shape::Sweep {
        swept: Some(swept), ..
    } = &mut cut
    {
        swept.removes = true;
    }
    let linked = FeatureObject {
        source: Some(1),
        ..boxed(2, Shape::Other, -25.0)
    };
    let (ir, held) = history(vec![linked, boxed(1, cut, -25.0)]);
    assert_eq!(held, None);
    assert!(matches!(operation(&ir, 0), FeatureOperation::Native { .. }));
}

#[test]
fn a_reflected_placement_keeps_the_sketch_frame_right_handed() {
    let reflect_x = Transform::affine([
        [-1.0, 0.0, 0.0, 25.0],
        [0.0, 1.0, 0.0, -20.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    let mirrored_shape = FeatureObject {
        placement: Some(reflect_x),
        ..boxed(1, block(), 0.0)
    };
    let blend = boxed(
        6,
        Shape::EdgeTreatment {
            kind: Some(3),
            sizes: [None; 2],
        },
        0.0,
    );
    let (ir, _) = history(vec![mirrored_shape, blend]);
    let FeatureOperation::Extrude(_) = operation(&ir, 0) else {
        panic!("a reflected sweep is still an extrude");
    };
    let [sketch] = &ir.design.sketches[..] else {
        panic!("one sketch");
    };
    let cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("placed sketch plane");
    };
    let frame = plane.resolved.as_ref().expect("resolved frame");
    assert!(
        frame.to_transform().is_proper_rigid(),
        "sketch frame must be right-handed"
    );
    let x_max = ir
        .design
        .sketch_entities
        .iter()
        .filter_map(|entity| match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Line { start, end }) => {
                Some(start.get().u.max(end.get().u))
            }
            _ => None,
        })
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        x_max <= 0.0,
        "mirrored sketch should live at negative u, got max u = {x_max}"
    );
}

#[test]
fn verified_loft_states_tool_solid_and_settles_record() {
    let blend = boxed(
        6,
        Shape::EdgeTreatment {
            kind: Some(3),
            sizes: [None; 2],
        },
        0.0,
    );
    let loft = boxed(
        8,
        Shape::Loft {
            removes: Some(false),
        },
        -25.0,
    );
    let (ir, held) = history(vec![blend, loft]);
    assert!(held.is_some());
    let FeatureOperation::Unresolved {
        family: OperationFamily::Loft,
        native_options,
        ..
    } = operation(&ir, 1)
    else {
        panic!("expected unresolved loft");
    };
    let removes: Vec<_> = native_options
        .iter()
        .map(|(key, value)| (key.as_str(), value))
        .collect();
    assert_eq!(
        removes,
        [(
            "ironcad:removes",
            &NativeOption::Bool(Dimension::Literal(false))
        )]
    );
    assert_eq!(ir.design.evaluations.len(), 1);
    assert!(matches!(
        ir.design.evaluations[0].of,
        Evaluated::Tool(ref id) if id.as_str() == "ironcad:design:feature#0-8"
    ));
}

#[test]
fn loft_without_sense_or_cut_loft_at_zero_stays_retained() {
    let blend = boxed(
        6,
        Shape::EdgeTreatment {
            kind: Some(3),
            sizes: [None; 2],
        },
        0.0,
    );
    let (_, held) = history(vec![
        blend.clone(),
        boxed(8, Shape::Loft { removes: None }, -25.0),
    ]);
    assert_eq!(held, None);

    let (_, held) = history(vec![
        boxed(
            8,
            Shape::Loft {
                removes: Some(true),
            },
            -25.0,
        ),
        blend,
    ]);
    assert_eq!(held, None);
}

#[test]
fn shell_emits_thickness_and_stays_retained_when_unverified() {
    let blend = boxed(
        6,
        Shape::EdgeTreatment {
            kind: Some(3),
            sizes: [None; 2],
        },
        0.0,
    );
    let (ir, held) = history(vec![
        boxed(
            3,
            Shape::Shell {
                thickness: Some(1.0),
            },
            -25.0,
        ),
        blend.clone(),
    ]);
    assert_eq!(held, None);
    let FeatureOperation::Unresolved {
        family: OperationFamily::Shell,
        native_options,
        ..
    } = operation(&ir, 0)
    else {
        panic!("expected unresolved shell");
    };
    assert!(native_options
        .iter()
        .any(|(key, _)| key.as_str() == "ironcad:thickness"));

    // At index != 0 without a thickness, a shell must not verify.
    let (_, held) = history(vec![
        blend,
        boxed(3, Shape::Shell { thickness: None }, -25.0),
    ]);
    assert_eq!(held, None);
}

#[test]
fn verified_up_to_face_sweep_states_tool_and_options() {
    let blend = boxed(
        6,
        Shape::EdgeTreatment {
            kind: Some(3),
            sizes: [None; 2],
        },
        0.0,
    );
    let up_to_face = boxed(
        9,
        Shape::Sweep {
            revolved: false,
            swept: None,
            special: Some(SpecialSweep::UpToFace { removes: false }),
        },
        -25.0,
    );
    let (ir, held) = history(vec![blend.clone(), up_to_face]);
    assert!(held.is_some());
    let FeatureOperation::Unresolved {
        family: OperationFamily::Extrude,
        native_options,
        ..
    } = operation(&ir, 1)
    else {
        panic!("expected unresolved extrude");
    };
    let options: Vec<_> = native_options
        .iter()
        .map(|(key, value)| (key.as_str(), value))
        .collect();
    assert_eq!(
        options,
        [
            (
                "ironcad:end_up_to_face",
                &NativeOption::Bool(Dimension::Literal(true))
            ),
            (
                "ironcad:removes",
                &NativeOption::Bool(Dimension::Literal(false))
            ),
        ]
    );
    assert!(matches!(
        ir.design.evaluations[0].of,
        Evaluated::Tool(ref id) if id.as_str() == "ironcad:design:feature#0-9"
    ));

    // A cut up-to-face sweep at index 0 must not verify.
    let cut_first = boxed(
        9,
        Shape::Sweep {
            revolved: false,
            swept: None,
            special: Some(SpecialSweep::UpToFace { removes: true }),
        },
        -25.0,
    );
    let (_, held) = history(vec![cut_first, blend]);
    assert_eq!(held, None);
}

#[test]
fn hollow_sweep_requires_two_records_with_opposing_senses() {
    let decoded = decode(corpus(BOX), DecodeDepth::Geometry);
    let record = decoded
        .source_fidelity()
        .retained_record("ironcad:source:kernel-record#0")
        .unwrap();
    let bytes = record.data().unwrap();
    let kernel = if bytes.starts_with(b"ACIS") {
        FeatureKernel::AcisBinary
    } else {
        FeatureKernel::Parasolid
    };
    let blend = boxed(
        6,
        Shape::EdgeTreatment {
            kind: Some(3),
            sizes: [None; 2],
        },
        0.0,
    );
    let hollow = boxed(
        10,
        Shape::Sweep {
            revolved: true,
            swept: None,
            special: Some(SpecialSweep::Hollow {
                removes: false,
                thickness: 4.0,
            }),
        },
        -25.0,
    );
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();

    // Only one record: stays retained.
    let mut ir = decoded.ir().clone();
    let part = PartShapes {
        definition: ir.model.product_definitions[0].id.clone(),
        result: 0,
        shapes: vec![blend.clone(), hollow.clone()],
    };
    let single = [FeatureRecord {
        ordinal: 0,
        carrier: "record 0".to_owned(),
        bytes: View::over_retained(bytes),
        key: Some(BLOCK_RECORD),
        kernel,
    }];
    let settled = project(&ctx, &mut ir, &[part], &single, &mut Vec::new()).unwrap();
    assert!(settled.is_empty());

    // Two identical records sharing the same RecordKey: inner has same normal
    // as outer, so opposing-sense check refuses both and leaves them retained.
    let mut ir = decoded.ir().clone();
    let part = PartShapes {
        definition: ir.model.product_definitions[0].id.clone(),
        result: 0,
        shapes: vec![hollow, blend],
    };
    let pair = [
        FeatureRecord {
            ordinal: 0,
            carrier: "record 0".to_owned(),
            bytes: View::over_retained(bytes),
            key: Some(BLOCK_RECORD),
            kernel,
        },
        FeatureRecord {
            ordinal: 1,
            carrier: "record 1".to_owned(),
            bytes: View::over_retained(bytes),
            key: Some(BLOCK_RECORD),
            kernel,
        },
    ];
    let settled = project(&ctx, &mut ir, &[part], &pair, &mut Vec::new()).unwrap();
    assert!(settled.is_empty());
}

#[test]
fn verified_hollow_sweep_settles_both_records_and_emits_tool_at_zero() {
    let decoded = decode(corpus(BOX), DecodeDepth::Geometry);
    let record = decoded
        .source_fidelity()
        .retained_record("ironcad:source:kernel-record#0")
        .unwrap();
    let bytes = record.data().unwrap();
    let kernel = if bytes.starts_with(b"ACIS") {
        FeatureKernel::AcisBinary
    } else {
        FeatureKernel::Parasolid
    };
    let blend = boxed(
        6,
        Shape::EdgeTreatment {
            kind: Some(3),
            sizes: [None; 2],
        },
        0.0,
    );
    let hollow = boxed(
        10,
        Shape::Sweep {
            revolved: true,
            swept: None,
            special: Some(SpecialSweep::Hollow {
                removes: false,
                thickness: 4.0,
            }),
        },
        -25.0,
    );
    // Reverse half the faces of the part result so outer matches the forward
    // faces in three directions and inner matches the reversed faces in three
    // directions, verifying both streams end-to-end.
    let mut ir = decoded.ir().clone();
    for face in ir.geometry.faces.iter_mut().take(3) {
        face.sense = match face.sense {
            cadmpeg_ir::topology::Sense::Forward => cadmpeg_ir::topology::Sense::Reversed,
            cadmpeg_ir::topology::Sense::Reversed => cadmpeg_ir::topology::Sense::Forward,
        };
    }
    let part = PartShapes {
        definition: ir.model.product_definitions[0].id.clone(),
        result: 0,
        shapes: vec![hollow.clone(), blend],
    };
    let pair = [
        FeatureRecord {
            ordinal: 0,
            carrier: "record 0".to_owned(),
            bytes: View::over_retained(bytes),
            key: Some(BLOCK_RECORD),
            kernel,
        },
        FeatureRecord {
            ordinal: 1,
            carrier: "record 1".to_owned(),
            bytes: View::over_retained(bytes),
            key: Some(BLOCK_RECORD),
            kernel,
        },
    ];
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let mut losses = Vec::new();
    let settled = project(&ctx, &mut ir, &[part], &pair, &mut losses).unwrap();
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    assert_eq!(settled.get(&0), Some(&Held::Solid));
    assert_eq!(settled.get(&1), Some(&Held::Solid));
    let FeatureOperation::Unresolved {
        family: OperationFamily::Revolve,
        native_options,
        ..
    } = operation(&ir, 0)
    else {
        panic!("expected unresolved revolve for hollow sweep at index 0");
    };
    assert!(native_options
        .iter()
        .any(|(key, _)| key.as_str() == "ironcad:thickness"));
    assert_eq!(ir.design.evaluations.len(), 1);
    assert!(matches!(
        ir.design.evaluations[0].of,
        Evaluated::Tool(ref id) if id.as_str() == "ironcad:design:feature#0-10"
    ));
    let content = ir.design.evaluations[0].content.as_ref().unwrap();
    assert_eq!(content.delta.records.bodies.len(), 2);

    // A single-shape adding hollow sweep stores its outer and inner tool solids
    // and settles both records; a single-shape cutting hollow sweep is dropped.
    let mut solo_ir = decoded.ir().clone();
    for face in solo_ir.geometry.faces.iter_mut().take(3) {
        face.sense = match face.sense {
            cadmpeg_ir::topology::Sense::Forward => cadmpeg_ir::topology::Sense::Reversed,
            cadmpeg_ir::topology::Sense::Reversed => cadmpeg_ir::topology::Sense::Forward,
        };
    }
    let solo = PartShapes {
        definition: solo_ir.model.product_definitions[0].id.clone(),
        result: 0,
        shapes: vec![hollow],
    };
    let settled = project(&ctx, &mut solo_ir, &[solo], &pair, &mut Vec::new()).unwrap();
    assert_eq!(settled.get(&0), Some(&Held::Solid));
    assert_eq!(settled.get(&1), Some(&Held::Solid));
    assert_eq!(solo_ir.design.evaluations.len(), 1);
    assert!(matches!(
        solo_ir.design.evaluations[0].of,
        Evaluated::Tool(ref id) if id.as_str() == "ironcad:design:feature#0-10"
    ));

    let mut cut_solo_ir = decoded.ir().clone();
    for face in cut_solo_ir.geometry.faces.iter_mut().take(3) {
        face.sense = match face.sense {
            cadmpeg_ir::topology::Sense::Forward => cadmpeg_ir::topology::Sense::Reversed,
            cadmpeg_ir::topology::Sense::Reversed => cadmpeg_ir::topology::Sense::Forward,
        };
    }
    let cut_hollow = boxed(
        10,
        Shape::Sweep {
            revolved: true,
            swept: None,
            special: Some(SpecialSweep::Hollow {
                removes: true,
                thickness: 4.0,
            }),
        },
        -25.0,
    );
    let cut_solo = PartShapes {
        definition: cut_solo_ir.model.product_definitions[0].id.clone(),
        result: 0,
        shapes: vec![cut_hollow],
    };
    let settled = project(&ctx, &mut cut_solo_ir, &[cut_solo], &pair, &mut Vec::new()).unwrap();
    assert!(settled.is_empty());
}

#[test]
fn linked_copy_of_verified_loft_reuses_source_record_and_emits_loft_tool() {
    let decoded = decode(corpus(BOX), DecodeDepth::Geometry);
    let record = decoded
        .source_fidelity()
        .retained_record("ironcad:source:kernel-record#0")
        .unwrap();
    let bytes = record.data().unwrap();
    let kernel = if bytes.starts_with(b"ACIS") {
        FeatureKernel::AcisBinary
    } else {
        FeatureKernel::Parasolid
    };
    let source = boxed(
        8,
        Shape::Loft {
            removes: Some(false),
        },
        -25.0,
    );
    let mut linked = boxed(10, Shape::Other, -25.0);
    linked.record = None;
    linked.source = Some(8);
    let trailing = boxed(
        11,
        Shape::EdgeTreatment {
            kind: Some(3),
            sizes: [None; 2],
        },
        0.0,
    );
    let mut ir = decoded.ir().clone();
    let part = PartShapes {
        definition: ir.model.product_definitions[0].id.clone(),
        result: 0,
        shapes: vec![source, linked, trailing],
    };
    let records = [FeatureRecord {
        ordinal: 0,
        carrier: "record 0".to_owned(),
        bytes: View::over_retained(bytes),
        key: Some(BLOCK_RECORD),
        kernel,
    }];
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let mut losses = Vec::new();
    let settled = project(&ctx, &mut ir, &[part], &records, &mut losses).unwrap();
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    assert_eq!(settled.get(&0), Some(&Held::Solid));
    assert_eq!(ir.design.evaluations.len(), 2);
    let FeatureOperation::Unresolved {
        family: OperationFamily::Loft,
        native_options,
        ..
    } = operation(&ir, 1)
    else {
        panic!("expected linked loft copy to emit unresolved loft");
    };
    assert!(native_options.iter().any(|(key, value)| {
        key.as_str() == "ironcad:removes"
            && matches!(value, NativeOption::Bool(Dimension::Literal(false)))
    }));
}

#[test]
fn linked_copy_of_loft_without_known_sense_stays_native() {
    let decoded = decode(corpus(BOX), DecodeDepth::Geometry);
    let record = decoded
        .source_fidelity()
        .retained_record("ironcad:source:kernel-record#0")
        .unwrap();
    let bytes = record.data().unwrap();
    let kernel = if bytes.starts_with(b"ACIS") {
        FeatureKernel::AcisBinary
    } else {
        FeatureKernel::Parasolid
    };
    let source = boxed(8, Shape::Loft { removes: None }, -25.0);
    let mut linked = boxed(10, Shape::Other, -25.0);
    linked.record = None;
    linked.source = Some(8);
    let mut ir = decoded.ir().clone();
    let part = PartShapes {
        definition: ir.model.product_definitions[0].id.clone(),
        result: 0,
        shapes: vec![source, linked],
    };
    let records = [FeatureRecord {
        ordinal: 0,
        carrier: "record 0".to_owned(),
        bytes: View::over_retained(bytes),
        key: Some(BLOCK_RECORD),
        kernel,
    }];
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    let settled = project(&ctx, &mut ir, &[part], &records, &mut Vec::new()).unwrap();
    assert!(settled.is_empty());
    assert!(ir.design.evaluations.is_empty());
    assert!(matches!(operation(&ir, 1), FeatureOperation::Native { .. }));
}

#[test]
fn a_construction_circle_of_no_radius_costs_only_that_curve() {
    let mut shape = block();
    let Shape::Sweep {
        swept: Some(swept), ..
    } = &mut shape
    else {
        panic!("a sweep");
    };
    swept.profile.curves.push(Curve::Circle {
        center: [1.0, 1.0],
        radius: 0.0,
        construction: true,
    });
    let mut losses = Vec::new();
    let (ir, held) = history_with_losses(vec![boxed(1, shape, -25.0)], &mut losses);
    assert!(held.is_some());
    assert!(matches!(operation(&ir, 0), FeatureOperation::Extrude(_)));
    assert_eq!(ir.design.sketch_entities.len(), 4);
    assert!(losses
        .iter()
        .any(|loss| loss.code.local_code() == "sketch.curve-degenerate"));
}
