// SPDX-License-Identifier: Apache-2.0
//! Sketch block definitions, block instances, and resolved planar placements
//! (§6.1).

use super::*;
use cadmpeg_ir::design::ops::sketch::{BlockInstance, EntityForm, SketchLoop};
use cadmpeg_ir::transform::Transform2;

fn add_sketch(ir: &mut CadIr, key: &str, owner: &str, plane: SketchPlane) -> SketchId {
    let sketch = sketch_id(key);
    let mut feat = cadmpeg_ir::test_support::design::unresolved(owner, OperationFamily::Sketch);
    feat.definition.operation = FeatureOperation::Sketch(sketch.clone());
    ir.design.features.push(feat);
    if let Container::Ordered { members, .. } = &mut ir.design.containers[0] {
        members.insert(0, Member::Feature(feature(owner)));
    }
    ir.design.sketches.push(Sketch {
        id: sketch.clone(),
        owner: feature(owner),
        name: None,
        plane,
        origin: None,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        loops: Vec::<SketchLoop>::new(),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    sketch
}

fn entity_in(
    sketch: &SketchId,
    key: &str,
    definition: EntityDefinition<Planar>,
    roles: Vec<EntityRole<Planar>>,
) -> SketchEntity<Planar> {
    SketchEntity {
        id: id("sketch-entity", key),
        sketch: sketch.clone(),
        definition,
        roles,
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }
}

fn placed_point(
    sketch: &SketchId,
    key: &str,
    u: f64,
    v: f64,
    roles: Vec<EntityRole<Planar>>,
) -> SketchEntity<Planar> {
    entity_in(
        sketch,
        key,
        EntityDefinition::Free(PlanarCurve::Point(point(u, v))),
        roles,
    )
}

fn instanced(
    sketch: &SketchId,
    key: &str,
    instance_key: &str,
    of_key: &str,
    solved: PlanarCurve,
) -> SketchEntity<Planar> {
    entity_in(
        sketch,
        key,
        EntityDefinition::Defined {
            form: Box::new(EntityForm::Instanced {
                instance: id("sketch-entity", instance_key),
                of: id("sketch-entity", of_key),
            }),
            solved: Some(solved),
        },
        Vec::new(),
    )
}

fn block_instance_entity(
    sketch: &SketchId,
    key: &str,
    block: SketchId,
    angle: Option<Dimension<Angle>>,
    scale: Option<Dimension<cadmpeg_ir::scalar::FiniteReal>>,
    placement: Option<Transform2>,
) -> SketchEntity<Planar> {
    entity_in(
        sketch,
        key,
        EntityDefinition::Defined {
            form: Box::new(EntityForm::BlockInstance(BlockInstance {
                block,
                angle,
                scale,
                placement,
            })),
            solved: None,
        },
        Vec::new(),
    )
}

fn add_block_with_lines_circle_and_constraint(
    ir: &mut CadIr,
    sketch_key: &str,
    owner_key: &str,
) -> SketchId {
    let block = add_sketch(ir, sketch_key, owner_key, SketchPlane::Block);
    ir.design.sketch_entities.extend([
        entity_in(
            &block,
            "blk-line-1",
            EntityDefinition::Free(PlanarCurve::Line {
                start: point(0.0, 0.0),
                end: point(4.0, 0.0),
            }),
            Vec::new(),
        ),
        entity_in(
            &block,
            "blk-line-2",
            EntityDefinition::Free(PlanarCurve::Line {
                start: point(4.0, 0.0),
                end: point(4.0, 3.0),
            }),
            Vec::new(),
        ),
        entity_in(
            &block,
            "blk-circle",
            EntityDefinition::Free(PlanarCurve::Circle {
                center: point(2.0, 1.5),
                radius: positive(0.5),
            }),
            Vec::new(),
        ),
        placed_point(
            &block,
            "blk-center",
            2.0,
            1.5,
            vec![role("blk-circle", DefiningRole::Center)],
        ),
    ]);
    ir.design.sketch_constraints.push(SketchConstraint {
        id: id("sketch-constraint", "blk-perp"),
        sketch: block.clone(),
        relation: SketchRelation::Perpendicular {
            a: operand("blk-line-1"),
            b: operand("blk-line-2"),
        },
        name: None,
        active: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    block
}

fn block_fixture_with_two_instances() -> CadIr {
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[0].definition.operation = FeatureOperation::Extrude(Box::new(Extrude {
        profile: named(vec![sketch_pick()]),
        ..extrude()
    }));
    let host = add_sketch(&mut ir, "profile", "host-sketch", SketchPlane::Block);
    let block = add_block_with_lines_circle_and_constraint(&mut ir, "block-def", "block-sketch");

    let first_placement = Transform2::identity();
    let second_placement =
        Transform2::affine([[2.0, 0.5, 10.0], [0.0, -3.0, 20.0]]).expect("finite placement");

    ir.design.sketch_entities.extend([
        block_instance_entity(
            &host,
            "inst-1",
            block.clone(),
            None,
            None,
            Some(first_placement),
        ),
        placed_point(
            &host,
            "inst-1-pt",
            0.0,
            0.0,
            vec![role("inst-1", DefiningRole::Insertion)],
        ),
        instanced(
            &host,
            "inst-1-line-1",
            "inst-1",
            "blk-line-1",
            PlanarCurve::Line {
                start: point(0.0, 0.0),
                end: point(4.0, 0.0),
            },
        ),
        instanced(
            &host,
            "inst-1-circle",
            "inst-1",
            "blk-circle",
            PlanarCurve::Circle {
                center: point(2.0, 1.5),
                radius: positive(0.5),
            },
        ),
        block_instance_entity(&host, "inst-2", block, None, None, Some(second_placement)),
        placed_point(
            &host,
            "inst-2-pt",
            10.0,
            20.0,
            vec![role("inst-2", DefiningRole::Insertion)],
        ),
        instanced(
            &host,
            "inst-2-line-1",
            "inst-2",
            "blk-line-1",
            PlanarCurve::Line {
                start: point(10.0, 20.0),
                end: point(18.0, 20.0),
            },
        ),
        instanced(
            &host,
            "inst-2-line-2",
            "inst-2",
            "blk-line-2",
            PlanarCurve::Line {
                start: point(18.0, 20.0),
                end: point(19.5, 11.0),
            },
        ),
    ]);
    ir
}

#[test]
fn two_placed_block_instances_with_absent_scalar_operands_validate_and_round_trip() {
    let ir = block_fixture_with_two_instances();
    assert_no_design_finding(&ir);

    let json = ir.to_canonical_json().expect("canonical json");
    let read_back = CadIr::from_json(&json).expect("round-trips");
    assert_eq!(read_back.design.sketches.len(), ir.design.sketches.len());
    assert_eq!(
        read_back.design.sketch_entities.len(),
        ir.design.sketch_entities.len()
    );
    assert_eq!(
        read_back.design.sketch_constraints.len(),
        ir.design.sketch_constraints.len()
    );
    assert_no_design_finding(&read_back);
}

#[test]
fn nested_non_uniform_block_placements_validate_and_compose() {
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[0].definition.operation = FeatureOperation::Extrude(Box::new(Extrude {
        profile: named(vec![sketch_pick()]),
        ..extrude()
    }));
    let host = add_sketch(&mut ir, "profile", "host-sketch", SketchPlane::Block);
    let mid = add_sketch(&mut ir, "mid-block", "mid-sketch", SketchPlane::Block);
    let inner = add_block_with_lines_circle_and_constraint(&mut ir, "inner-block", "inner-sketch");

    let outer_map = Transform2::affine([[2.0, 0.0, 1.0], [0.0, 0.5, 3.0]]).expect("finite");
    let inner_map = Transform2::affine([[1.0, 0.5, 4.0], [0.0, -1.0, 2.0]]).expect("finite");
    let composed = outer_map.compose(inner_map).expect("composed");
    assert_eq!(composed.affine_rows(), [[2.0, 1.0, 9.0], [0.0, -0.5, 4.0]]);

    ir.design.sketch_entities.extend([
        block_instance_entity(&mid, "mid-inst", inner, None, None, Some(inner_map)),
        placed_point(
            &mid,
            "mid-inst-pt",
            4.0,
            2.0,
            vec![role("mid-inst", DefiningRole::Insertion)],
        ),
        block_instance_entity(&host, "outer-inst", mid, None, None, Some(outer_map)),
        placed_point(
            &host,
            "outer-inst-pt",
            1.0,
            3.0,
            vec![role("outer-inst", DefiningRole::Insertion)],
        ),
    ]);

    assert_no_design_finding(&ir);
    let json = ir.to_canonical_json().expect("canonical json");
    let read_back = CadIr::from_json(&json).expect("round-trips");
    assert_no_design_finding(&read_back);
}

#[test]
fn unresolved_block_placement_is_distinct_from_identity_and_singular_is_refused() {
    let mut unresolved_ir = block_fixture_with_two_instances();
    for entity in &mut unresolved_ir.design.sketch_entities {
        if let EntityDefinition::Defined { form, .. } = &mut entity.definition {
            if let EntityForm::BlockInstance(block) = &mut **form {
                block.placement = None;
            }
        }
    }
    assert_no_design_finding(&unresolved_ir);

    let mut singular_ir = block_fixture_with_two_instances();
    if let EntityDefinition::Defined { form, .. } =
        &mut singular_ir.design.sketch_entities[4].definition
    {
        if let EntityForm::BlockInstance(block) = &mut **form {
            block.placement =
                Some(Transform2::affine([[1.0, 2.0, 3.0], [2.0, 4.0, 5.0]]).expect("finite"));
        }
    }
    assert_finding(
        &singular_ir,
        "design.blockinstance-placement-linear-part-singular",
    );
}
