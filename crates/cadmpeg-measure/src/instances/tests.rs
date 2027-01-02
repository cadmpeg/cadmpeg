// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{InstanceBodies, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::queries::placed::Place;
use cadmpeg_ir::queries::Standing;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_test_support::assembly::push_placing_timeline;

use super::{enumerate_instances, PlacedInstance};
use crate::reason::UnavailableReason;

fn prod(key: &str) -> ProductDefinitionId {
    ProductDefinitionId::mint(format!("test:model:product#{key}")).unwrap()
}

fn occ(key: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("test:model:occurrence#{key}")).unwrap()
}

fn shift(x: f64, y: f64, z: f64) -> Transform {
    Transform::affine([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]]).unwrap()
}

fn two_level_assembly() -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let body = ir.geometry.bodies[0].id.clone();

    let mut root = ProductDefinition::root(prod("root"), ExternalDocument::default());
    root.occurrences = vec![occ("owner_a"), occ("owner_b")];

    let mut owner = ProductDefinition::new(prod("owner"), Storage::Embedded);
    owner.occurrences = vec![occ("insert")];

    let mut part = ProductDefinition::new(prod("part"), Storage::Embedded);
    part.bodies = vec![body];

    ir.model.product_definitions = vec![root, owner, part];
    ir.model.occurrences = vec![
        Occurrence::new(occ("owner_a"), prod("owner"), Some(shift(10.0, 0.0, 0.0))),
        Occurrence::new(occ("owner_b"), prod("owner"), Some(shift(100.0, 0.0, 0.0))),
        Occurrence::new(occ("insert"), prod("part"), Some(shift(5.0, 0.0, 0.0))),
    ];
    ir.finalize();
    ir
}

fn placed(ir: &CadIr) -> Vec<PlacedInstance<'_>> {
    let instances = enumerate_instances(ir).unwrap();
    assert!(instances.open_by.is_empty());
    let placed = instances.placed.into_iter();
    placed.map(Standing::or_as_held).collect()
}

#[test]
fn enumerates_nested_instances_in_source_order_with_overrides_and_suppression() {
    let mut ir = two_level_assembly();
    ir.model
        .occurrences
        .iter_mut()
        .find(|entry| entry.id == occ("owner_b"))
        .unwrap()
        .overrides
        .push(NestedOverride {
            transform: Some(shift(25.0, 0.0, 0.0)),
            ..NestedOverride::new(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
                occ("insert"),
            ))]))
        });

    let instances = placed(&ir);
    assert_eq!(instances.len(), 2);
    assert_eq!(instances[0].chain, vec![&occ("owner_a"), &occ("insert")]);
    assert_eq!(instances[0].placement, Place::At(shift(15.0, 0.0, 0.0)));
    assert_eq!(instances[1].chain, vec![&occ("owner_b"), &occ("insert")]);
    assert_eq!(instances[1].placement, Place::At(shift(125.0, 0.0, 0.0)));

    ir.model
        .occurrences
        .iter_mut()
        .find(|entry| entry.id == occ("owner_a"))
        .unwrap()
        .suppressed = Some(true);
    let instances = placed(&ir);
    assert_eq!(instances.len(), 1);
    assert_eq!(instances[0].chain, vec![&occ("owner_b"), &occ("insert")]);
}

#[test]
fn skips_an_occurrence_placed_after_the_rollback() {
    for (built, count) in [(false, 1), (true, 2)] {
        let mut ir = two_level_assembly();
        push_placing_timeline(&mut ir, &occ("owner_b"), built);
        let instances = placed(&ir);
        assert_eq!(instances.len(), count);
        assert_eq!(instances[0].chain[0], &occ("owner_a"));
    }
}

#[test]
fn skips_external_and_inactive_and_uses_instance_bodies() {
    let mut ir = two_level_assembly();
    let body = ir.geometry.bodies[0].id.clone();

    let ext_def =
        ProductDefinition::new(prod("ext"), Storage::External(ExternalDocument::default()));
    ir.model.product_definitions.push(ext_def);
    ir.model
        .occurrences
        .push(Occurrence::new(occ("ext_occ"), prod("ext"), None));
    let root = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|def| def.id == prod("root"))
        .unwrap();
    root.occurrences.push(occ("ext_occ"));

    root.instance_bodies
        .push(InstanceBodies::new(OccurrencePath(vec![
            PathStep::new(StepRef::Occurrence(occ("owner_b"))),
            PathStep::new(StepRef::Occurrence(occ("insert"))),
        ])));

    let instances = placed(&ir);
    assert_eq!(instances.len(), 1);
    assert_eq!(instances[0].body, &body);
    assert_eq!(instances[0].chain, vec![&occ("owner_a"), &occ("insert")]);

    ir.model
        .product_definitions
        .iter_mut()
        .find(|def| def.id == prod("part"))
        .unwrap()
        .active = Some(false);
    assert!(placed(&ir).is_empty());
}

#[test]
fn a_ladder_of_doubled_definitions_stops_at_the_limit() {
    let mut ir = two_level_assembly();
    for level in 0..40 {
        let mut step = ProductDefinition::new(prod(&format!("step{level}")), Storage::Embedded);
        for side in ["left", "right"] {
            let id = occ(&format!("{side}{level}"));
            step.occurrences.push(id.clone());
            let next = prod(&format!("step{}", level + 1));
            ir.model.occurrences.push(Occurrence::new(id, next, None));
        }
        ir.model.product_definitions.push(step);
    }
    ir.model
        .product_definitions
        .push(ProductDefinition::new(prod("step40"), Storage::Embedded));
    ir.model
        .occurrences
        .push(Occurrence::new(occ("ladder"), prod("step0"), None));
    ir.model.product_definitions[0]
        .occurrences
        .push(occ("ladder"));
    let err = enumerate_instances(&ir).err().expect("too many paths");
    assert_eq!(err.reason, UnavailableReason::EvaluationWorkExhausted);
}

#[test]
fn cycle_reports_occurrence_chain_broken() {
    let mut ir = two_level_assembly();
    ir.model
        .product_definitions
        .iter_mut()
        .find(|def| def.id == prod("owner"))
        .unwrap()
        .occurrences
        .push(occ("owner_a"));
    let err = enumerate_instances(&ir).err().expect("cycle");
    assert_eq!(
        err.reason,
        UnavailableReason::PlacementOccurrenceChainBroken
    );
    assert_eq!(err.entity.as_deref(), Some(occ("owner_a").as_str()));
}

#[test]
fn non_finite_composition_reports_placement_non_finite() {
    let mut ir = two_level_assembly();
    let huge = Transform::affine([
        [1.0e200, 0.0, 0.0, 1.0e308],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    ir.model
        .occurrences
        .iter_mut()
        .find(|entry| entry.id == occ("owner_a"))
        .unwrap()
        .transform = Some(huge);
    ir.model
        .occurrences
        .iter_mut()
        .find(|entry| entry.id == occ("insert"))
        .unwrap()
        .transform = Some(huge);
    let err = enumerate_instances(&ir).err().expect("non-finite");
    assert_eq!(err.reason, UnavailableReason::PlacementNonFinite);
    assert_eq!(err.entity.as_deref(), Some(occ("insert").as_str()));
}

#[test]
fn exceeding_max_instances_reports_work_exhausted() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let body = ir.geometry.bodies[0].id.clone();
    let levels = 21_usize; // 2^21 > 2^20 instances
    let mut definitions = Vec::new();
    let mut occurrences = Vec::new();
    for level in 0..levels {
        let def_id = prod(&format!("level_{level}"));
        let mut def = if level == 0 {
            ProductDefinition::root(def_id, ExternalDocument::default())
        } else {
            ProductDefinition::new(def_id, Storage::Embedded)
        };
        let next = prod(&format!("level_{}", level + 1));
        for branch in 0..2 {
            let occ_id = occ(&format!("l{level}_b{branch}"));
            def.occurrences.push(occ_id.clone());
            occurrences.push(Occurrence::new(occ_id, next.clone(), None));
        }
        definitions.push(def);
    }
    let mut leaf = ProductDefinition::new(prod(&format!("level_{levels}")), Storage::Embedded);
    leaf.bodies.push(body);
    definitions.push(leaf);
    ir.model.product_definitions = definitions;
    ir.model.occurrences = occurrences;
    ir.finalize();

    let err = enumerate_instances(&ir).err().expect("instance limit");
    assert_eq!(err.reason, UnavailableReason::EvaluationWorkExhausted);
}
