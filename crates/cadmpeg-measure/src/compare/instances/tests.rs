// SPDX-License-Identifier: Apache-2.0

#[test]
fn an_instance_of_an_inactive_definition_places_nothing() {
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
    use cadmpeg_ir::ExternalDocument;

    let id = |key: &str| ProductDefinitionId::mint(format!("test:model:product#{key}")).unwrap();
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let body = ir.geometry.bodies[0].id.clone();
    let placed = OccurrenceId::mint("test:model:occurrence#part").unwrap();
    let mut assembly = ProductDefinition::root(id("assembly"), ExternalDocument::default());
    assembly.occurrences.push(placed.clone());
    let mut part = ProductDefinition::new(id("part"), Storage::Embedded);
    part.bodies.push(body.clone());
    ir.model.product_definitions = vec![assembly, part];
    ir.model.occurrences = vec![Occurrence::new(placed, id("part"), None)];
    let world = super::world_instances(&ir).unwrap().placed;
    assert_eq!(world[body.as_str()].len(), 1);
    ir.model.product_definitions[1].active = Some(false);
    let world = super::world_instances(&ir).unwrap().placed;
    assert!(!world.contains_key(body.as_str()), "{world:?}");
}

#[test]
fn instance_matching_finds_the_order_independent_bottleneck() {
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::FiniteVector3;
    use cadmpeg_ir::transform::Transform;
    use std::collections::BTreeMap;

    let shifted = |tx: f64| {
        Transform::identity()
            .with_translation(FiniteVector3::new(Vector3::new(tx, 0.0, 0.0)).unwrap())
    };
    let a = BTreeMap::from([("b", vec![shifted(1.0), shifted(0.0)])]);
    let b = BTreeMap::from([("b", vec![shifted(0.4), shifted(1.6)])]);
    let rows = super::instance_rows(&a, &b, &[("b", "b")], 1.0, 1.0);
    let placement = rows
        .iter()
        .find(|row| row.quantity == "instance_placement")
        .unwrap();
    assert_eq!(placement.agrees, Some(true));
    assert!((placement.difference.unwrap() - 0.6).abs() < 1.0e-12);
}

#[test]
fn instance_matching_past_cap_reports_not_compared() {
    use super::{CompareCause, Rule, MAX_EXACT_MATCHING_INSTANCES};
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::FiniteVector3;
    use cadmpeg_ir::transform::Transform;
    use std::collections::BTreeMap;

    let shifted = |tx: f64| {
        Transform::identity()
            .with_translation(FiniteVector3::new(Vector3::new(tx, 0.0, 0.0)).unwrap())
    };
    let n = MAX_EXACT_MATCHING_INSTANCES + 1;
    let mut first = Vec::with_capacity(n);
    let mut second = Vec::with_capacity(n);
    first.push(shifted(1.0));
    first.push(shifted(0.0));
    second.push(shifted(0.45));
    second.push(shifted(1.6));
    for i in 2..n {
        let x = f64::from(u32::try_from(i).unwrap()) * 10.0;
        first.push(shifted(x));
        second.push(shifted(x));
    }
    let a = BTreeMap::from([("b", first)]);
    let b = BTreeMap::from([("b", second)]);
    let rows = super::instance_rows(&a, &b, &[("b", "b")], 1.0, 1.0);
    let placement = rows
        .iter()
        .find(|row| row.quantity == "instance_placement")
        .unwrap();
    assert_eq!(placement.rule, Rule::NotCompared);
    assert_eq!(placement.agrees, None);
    assert_eq!(placement.difference, None);
    assert_eq!(placement.cause, Some(CompareCause::Unavailable));
}

#[test]
fn non_finite_deviation_reports_not_compared() {
    use super::{CompareCause, Rule};
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::FiniteVector3;
    use cadmpeg_ir::transform::Transform;
    use std::collections::BTreeMap;

    let shifted = |tx: f64| {
        Transform::identity()
            .with_translation(FiniteVector3::new(Vector3::new(tx, 0.0, 0.0)).unwrap())
    };
    let a = BTreeMap::from([("b", vec![shifted(0.0)])]);
    let b = BTreeMap::from([("b", vec![shifted(0.0)])]);
    for scale in [f64::NAN, f64::INFINITY] {
        let rows = super::instance_rows(&a, &b, &[("b", "b")], scale, 1.0);
        let placement = rows
            .iter()
            .find(|row| row.quantity == "instance_placement")
            .unwrap();
        assert_eq!(placement.rule, Rule::NotCompared);
        assert_eq!(placement.agrees, None);
        assert_eq!(placement.difference, None);
        assert_eq!(placement.cause, Some(CompareCause::Unavailable));
    }
}
