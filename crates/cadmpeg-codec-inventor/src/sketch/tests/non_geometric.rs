// SPDX-License-Identifier: Apache-2.0

use super::super::{
    curve, BLOCK_GROUP_TYPE, BLOCK_MEMBER_TYPE, POINT_TYPE, POLYGON_CONTROL_TYPE,
    POLYGON_RELATION_TYPE, POLYGON_TYPE,
};
use super::circle_parameter::list_members;
use super::projection;
use crate::test_support::located;

use super::*;
fn square_polygon_inventory(corners: [[f64; 2]; 4], center: [f64; 2]) -> SketchInventory {
    let (mut inventory, _) = closed_square_inventory();
    for (index, entity) in inventory.entities.iter_mut().enumerate() {
        entity.edit(|payload| match &mut payload.kind {
            PmDcSketchEntityKind::Point { position, .. } => {
                *position = corners[index].map(real);
            }
            PmDcSketchEntityKind::Line {
                origin, direction, ..
            } => {
                let start = corners[index - 4];
                let end = corners[(index - 3) % 4];
                *origin = start.map(real);
                *direction = [real(end[0] - start[0]), real(end[1] - start[1])];
            }
            _ => panic!("square point or line"),
        });
    }
    let center = parse(&point_bytes(11, 3, center), |_, source| {
        parse_entity(SketchEntityTag::Point, source, 22).expect("center")
    });
    inventory.entities.push(located(center, POINT_TYPE, 11));
    let mut polygon = entity_prefix(12, 3, 0);
    polygon.extend_from_slice(&12_u32.to_le_bytes());
    polygon.extend_from_slice(&0_u32.to_le_bytes());
    let polygon = parse(&polygon, |_, source| {
        parse_entity(SketchEntityTag::Polygon, source, 22).expect("polygon")
    });
    inventory.entities.push(located(polygon, POLYGON_TYPE, 12));
    for (offset, pair) in [
        [8_u32, 9],
        [9, 10],
        [10, 11],
        [11, 8],
        [4, 5],
        [5, 6],
        [6, 7],
        [7, 4],
    ]
    .into_iter()
    .enumerate()
    {
        let ordinal = 13 + u32::try_from(offset).expect("relation ordinal");
        let mut bytes = constraint_header(ordinal, 0);
        for value in [pair[0], pair[1], 12, 13, 13, 1, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let relation = parse(&bytes, |_, source| {
            parse_constraint(SketchConstraintTag::PolygonRelation, source, 22).expect("relation")
        });
        inventory
            .constraints
            .push(located(relation, POLYGON_RELATION_TYPE, ordinal));
    }
    list_members(&mut inventory, &[12, 13, 14, 15, 16, 17, 18, 19, 20, 21]);
    inventory
}

#[test]
fn a_regular_polygon_projects_equal_edge_lengths_and_keeps_the_sketch_closed() {
    let inventory =
        square_polygon_inventory([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], [0.5, 0.5]);
    let projected = projection(&inventory);
    assert_eq!(projected.reads.sketches.len(), 1);
    assert_eq!(projected.reads.entities.len(), 9);
    assert_eq!(projected.reads.sketches[0].profiles[0].len(), 4);
    assert_eq!(projected.reads.constraints.len(), 4);
    assert!(projected.reads.constraints.iter().all(|constraint| {
        matches!(
            constraint.design.relation,
            cadmpeg_ir::design::ops::sketch::SketchRelation::Equal { .. }
        )
    }));
    assert_eq!(projected.unresolved_sketches, 0);
    assert_eq!(projected.unresolved_entities, 0);
    assert_eq!(projected.unresolved_constraints, 0);
    assert!(super::super::graph_loss(0, 0, 0).is_none());
    assert!(curve::native_losses_of(&inventory, Some(&projected.stated_records)).is_empty());
    let native = curve::native_losses(&inventory.entities);
    assert_eq!(native.len(), 1);
    assert!(native[0].message.contains("polygon control value"));
}

#[test]
fn a_small_regular_polygon_compares_its_vertex_angles_as_arc_length() {
    let inventory = square_polygon_inventory(
        [[0.0, 0.0], [0.01, 0.0], [0.01, 0.01 + 3e-7], [0.0, 0.01]],
        [0.005, 0.005],
    );
    let projected = projection(&inventory);
    assert_eq!(projected.reads.constraints.len(), 4);
    assert!(projected.reads.constraints.iter().all(|constraint| {
        matches!(
            constraint.design.relation,
            cadmpeg_ir::design::ops::sketch::SketchRelation::Equal { .. }
        )
    }));
}

fn polygon_control_bytes(ordinal: u32, references: [u32; 3], flags: [u8; 3]) -> Vec<u8> {
    let mut bytes = constraint_header(ordinal, 0);
    bytes.extend_from_slice(&7_u32.to_le_bytes());
    for reference in references {
        bytes.extend_from_slice(&(0x8000_0000 | reference).to_le_bytes());
    }
    bytes.extend_from_slice(&2.0_f64.to_le_bytes());
    bytes.extend_from_slice(&0.0_f64.to_le_bytes());
    bytes.extend_from_slice(&flags);
    bytes
}

fn add_polygon_control(inventory: &mut SketchInventory, references: [u32; 3]) {
    let control = parse(
        &polygon_control_bytes(11, references, [0, 0, 1]),
        |_, source| {
            parse_constraint(SketchConstraintTag::PolygonControl, source, 22)
                .expect("polygon control")
        },
    );
    inventory
        .constraints
        .push(located(control, POLYGON_CONTROL_TYPE, 11));
}

fn block_inventory() -> SketchInventory {
    let (mut inventory, _) = closed_square_inventory();
    inventory
        .entities
        .push(block_instance(11, [0x0111, 0x00ca], &[0.0, 0.0]));
    inventory
        .entities
        .last_mut()
        .expect("instance")
        .edit(|payload| {
            let PmDcSketchEntityKind::BlockInstance { group, .. } = &mut payload.kind else {
                panic!("block instance");
            };
            *group = PmDcReference::from_packed(14);
        });
    let mut member = entity_prefix(12, 3, 0);
    member.extend(list(2, &[12]));
    member.extend_from_slice(&4_u32.to_le_bytes());
    let member = parse(&member, |_, source| {
        parse_entity(SketchEntityTag::BlockMember, source, 22).expect("block member")
    });
    inventory
        .entities
        .push(located(member, BLOCK_MEMBER_TYPE, 12));
    let mut group = constraint_header(13, 0);
    group.truncate(group.len() - 4);
    group.extend(list(2, &[12, 13]));
    let group = parse(&group, |_, source| {
        parse_constraint(SketchConstraintTag::BlockGroup, source, 22).expect("block group")
    });
    inventory
        .constraints
        .push(located(group, BLOCK_GROUP_TYPE, 13));
    inventory.entities.extend(block_definition());
    list_members(&mut inventory, &[12, 13, 14]);
    inventory
}

#[test]
fn block_members_and_groups_keep_placed_curves_without_native_entities() {
    let inventory = block_inventory();
    let projected = projection(&inventory);
    assert_eq!(projected.reads.sketches.len(), 1);
    assert_eq!(projected.reads.entities.len(), 10);
    assert!(projected
        .reads
        .entities
        .iter()
        .all(|entity| entity.curve.planar.is_some()));
    assert!(projected
        .reads
        .entities
        .iter()
        .any(|entity| entity.id.as_str() == "inventor:design:sketch-entity#segment-11-21"));
    assert_eq!(projected.unresolved_constraints, 1);
    assert!(projected.reads.constraints.is_empty());
    assert_eq!(projected.unresolved_entities, 7);
    let losses = curve::native_losses(&inventory.entities);
    assert_eq!(losses.len(), 2);
    assert!(losses
        .iter()
        .all(|loss| loss.code.local_code() == "sketch.curve-native"
            && loss.message.contains("Retained 1")));
}

#[test]
fn decoded_relations_to_block_members_stay_native_without_removing_the_sketch() {
    use super::super::{DISTANCE_TYPE, PARALLEL_TYPE, PERPENDICULAR_TYPE, TANGENT_TYPE};
    for (tag, record_type) in [
        (SketchConstraintTag::Coincident, COINCIDENT_TYPE),
        (SketchConstraintTag::Parallel, PARALLEL_TYPE),
        (SketchConstraintTag::Perpendicular, PERPENDICULAR_TYPE),
        (SketchConstraintTag::Tangent, TANGENT_TYPE),
        (SketchConstraintTag::Horizontal, HORIZONTAL_TYPE),
        (SketchConstraintTag::Distance, DISTANCE_TYPE),
        (SketchConstraintTag::Midpoint, MIDPOINT_TYPE),
    ] {
        let mut inventory = block_inventory();
        let mut bytes = constraint_header(14, 0);
        if matches!(tag, SketchConstraintTag::Distance) {
            bytes.extend_from_slice(&0_u32.to_le_bytes());
        }
        bytes.extend_from_slice(&13_u32.to_le_bytes());
        if matches!(tag, SketchConstraintTag::Horizontal) {
            bytes.push(1);
        } else {
            bytes.extend_from_slice(&4_u32.to_le_bytes());
        }
        match tag {
            SketchConstraintTag::Parallel | SketchConstraintTag::Perpendicular => {
                bytes.extend_from_slice(&0_u16.to_le_bytes());
            }
            SketchConstraintTag::Distance => bytes.extend_from_slice(&[0; 48]),
            SketchConstraintTag::Midpoint => bytes.extend_from_slice(&0_u32.to_le_bytes()),
            _ => {}
        }
        let source = parse(&bytes, |_, source| {
            parse_constraint(tag, source, 22).expect("relation to block member")
        });
        inventory.constraints.push(located(source, record_type, 14));
        list_members(&mut inventory, &[15]);
        let projected = projection(&inventory);
        assert_eq!(projected.reads.sketches.len(), 1);
        assert_eq!(projected.reads.entities.len(), 10);
        assert!(projected.reads.constraints.is_empty());
        assert_eq!(projected.unresolved_constraints, 2);
        assert_eq!(projected.unresolved_sketches, 0);
        assert!(super::super::graph_loss(
            projected.unresolved_sketches,
            projected.unresolved_entities,
            projected.unresolved_constraints,
        )
        .is_none());
    }
}

#[test]
fn a_polygon_control_relation_with_two_different_vertices_keeps_the_sketch_closed() {
    let (mut inventory, _) = closed_square_inventory();
    add_polygon_control(&mut inventory, [4, 5, 6]);
    list_members(&mut inventory, &[12]);
    let projected = projection(&inventory);
    assert_eq!(projected.reads.sketches.len(), 1);
    assert_eq!(projected.unresolved_sketches, 0);
    assert_eq!(projected.unresolved_constraints, 1);
}

#[test]
fn coincident_polygon_side_lines_choose_deterministically() {
    let mut inventory =
        square_polygon_inventory([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], [0.5, 0.5]);
    // Clone the first side line (ordinal 7, ref 8) as ordinal 22 (ref 23).
    let mut duplicate = inventory
        .entities
        .iter()
        .find(|entity| entity.identity.record_ordinal == 7)
        .expect("first side line")
        .clone();
    duplicate.identity.record_ordinal = 22;
    inventory.entities.push(duplicate);
    list_members(&mut inventory, &[23]);
    // Point the polygon relations that named ref 8 to ref 23 instead.
    for constraint in &mut inventory.constraints {
        constraint.edit(|payload| {
            let super::super::PmDcSketchConstraintKind::PolygonRelation { first, second, .. } =
                &mut payload.kind
            else {
                return;
            };
            if first.index() == 8 {
                *first = PmDcReference::from_packed(23);
            }
            if second.index() == 8 {
                *second = PmDcReference::from_packed(23);
            }
        });
    }
    let established = super::super::polygon::classify(&inventory);
    assert!(
        !established.entities.is_empty(),
        "expected polygon to classify using referenced side line"
    );
    assert!(
        established.line_relations.len() == 4,
        "expected all 4 polygon line relations to resolve via referenced side ordinal 22, got {:?}",
        established.line_relations
    );
    for _ in 0..63 {
        let again = super::super::polygon::classify(&inventory);
        assert_eq!(
            again.entities, established.entities,
            "polygon classification varied across runs due to HashMap order"
        );
        assert_eq!(
            again.line_relations, established.line_relations,
            "polygon line relations varied across runs due to HashMap order"
        );
    }
}
