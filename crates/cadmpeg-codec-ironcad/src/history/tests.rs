// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_core::decode::{ArenaClass, DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::StateBase;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::{Boolean, BooleanOp, NativeOption};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;

use super::{confirm_whole_part, project, BodyFaces, PartShapes, Swept, Tool, Verified};
use crate::feature_objects::{FeatureObject, Shape};
use crate::loss::IronCadLossCode;
use crate::sweep::{Curve, Extent, Profile};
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
        ("2-1", Boolean::NewBody, 25.0, 6),
        ("2-2", boolean(BooleanOp::Join), 50.0, 3),
        ("2-3", boolean(BooleanOp::Cut), 40.0, 3),
    ];
    for (key, boolean, length, faces) in expected {
        let id = format!("ironcad:design:feature#{key}");
        let shape = extrude(&result, &id);
        assert_eq!(shape.output.boolean, Some(boolean), "{id}");
        assert!((depth(shape) - length).abs() < 1.0e-9, "{id}");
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
        record: None,
        shape: Shape::Sweep {
            revolved: false,
            swept: Some(Swept {
                profile: Profile {
                    frame: Transform::identity(),
                    curves: vec![Curve::Circle {
                        center: [0.0, 0.0],
                        radius: 2.0,
                    }],
                },
                extent: Extent::Length {
                    behind: 0.0,
                    ahead: 1.0,
                },
                removes,
            }),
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
        record: 0,
        placement: Transform::identity(),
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
    let faces = BodyFaces::new(&topology);
    for (removes, kept) in [(true, false), (false, true)] {
        let part = part(vec![disk(1, removes), disk(2, true)]);
        let mut shapes = [Some(verified()), Some(verified())];
        confirm_whole_part(&part, &mut shapes, &faces, &[]);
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
