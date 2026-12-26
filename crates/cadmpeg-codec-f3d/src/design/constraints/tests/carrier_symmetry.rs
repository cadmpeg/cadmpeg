// SPDX-License-Identifier: Apache-2.0

use crate::design::constraints::project_sketch_constraints;
use crate::design::sketches::{SketchConstraintDefinition, SketchEntity, SketchGeometry};
use crate::record_ids::neutral_sketch_id;
use crate::test_support::region_selection::{line, sketch_placement};
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::sketch_relations::{
    SketchRelation, SketchRelationDefinition, SketchRelationDraft, SketchRelationMember,
    SketchRelationOperand, SketchRelationReturnMember,
};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length};

fn entity_id(index: u32) -> SketchEntityId {
    SketchEntityId::mint(format!("generated:test:sketch-entity#{index}")).unwrap()
}

fn project(
    state: u64,
    geometry: [SketchGeometry; 3],
    members: [u32; 3],
    returned: [u32; 3],
) -> SketchConstraintDefinition {
    let placement = sketch_placement();
    let (scope, owner) = placement.owner_key().unwrap();
    let sketch = neutral_sketch_id(&placement);
    let mut curves = Vec::new();
    let mut entities = Vec::new();
    for (index, geometry) in (1_u32..).zip(geometry) {
        let curve = crate::test_support::sketch_curve_identity(
            format!("{scope}:sketch-curve-identity#{index}"),
            index,
            owner,
            "300",
            u64::from(index),
            0,
        );
        entities.push(
            SketchEntity::new(entity_id(index), sketch.clone(), geometry)
                .with_native_ref(Some(curve.id.clone())),
        );
        curves.push(curve);
    }
    let mut relation = SketchRelation::try_new(SketchRelationDraft {
        id: format!("{scope}:sketch-relation#carrier"),
        record_index: 4,
        class_tag: "300".to_owned().try_into().unwrap(),
        byte_offset: 0,
        state_offset: 0,
        owner_reference: owner,
        owner_entity_id: None,
        auxiliary_references: ReferenceRun::located(Vec::new()),
        rectangular_counted_reference_count: None,
        members: members
            .into_iter()
            .map(SketchRelationMember::from_index)
            .collect::<Vec<_>>()
            .try_into()
            .unwrap(),
        owner_reference_offset: 0,
        definition: SketchRelationDefinition::new(state, None).unwrap(),
        entity_genesis: None,
        return_members: returned
            .into_iter()
            .map(SketchRelationReturnMember::from_index)
            .collect::<Vec<_>>()
            .try_into()
            .unwrap(),
        raw_bytes: vec![0; 24],
    })
    .unwrap();
    relation.resolve_members(|record_index| SketchRelationOperand::Curve {
        record_index,
        primary_id: u64::from(record_index),
        secondary_id: 0,
    });
    let constraints = crate::test_support::with_decode_context(|ctx| {
        project_sketch_constraints(
            ctx,
            &[placement],
            &[],
            (&[], &curves, &[]),
            &[relation],
            &entities,
            0.0,
        )
    })
    .unwrap();
    let [constraint] = constraints.as_slice() else {
        panic!("one projected relation: {constraints:#?}");
    };
    constraint.definition.clone()
}

fn axis() -> SketchGeometry {
    line((0.0, -2.0), (0.0, 5.0))
}

fn unequal_lines() -> [SketchGeometry; 3] {
    [
        line((-3.0, 1.0), (-3.0, 2.0)),
        line((3.0, -4.0), (3.0, 7.0)),
        axis(),
    ]
}

fn arc(center: (f64, f64), radius: f64, sweep: f64) -> SketchGeometry {
    SketchGeometry::arc(
        Point2::new(center.0, center.1),
        Length::new(radius).unwrap(),
        Angle::new(0.0).unwrap(),
        Angle::new(sweep).unwrap(),
    )
    .unwrap()
}

#[track_caller]
fn assert_symmetric(definition: &SketchConstraintDefinition, first: u32, second: u32, axis: u32) {
    assert_eq!(
        definition,
        &SketchConstraintDefinition::Symmetric {
            first: SketchLocus::Entity(entity_id(first)),
            second: SketchLocus::Entity(entity_id(second)),
            axis: entity_id(axis),
        }
    );
}

#[track_caller]
fn assert_native(
    definition: SketchConstraintDefinition,
    state: u64,
    members: [u32; 3],
    returned: [u32; 3],
) {
    let SketchConstraintDefinition::Native {
        native_state,
        entities,
        operands,
        ..
    } = definition
    else {
        panic!("native relation: {definition:#?}");
    };
    assert_eq!(native_state, Some(state));
    let indices = members.into_iter().chain(returned).collect::<Vec<_>>();
    assert_eq!(
        entities,
        indices.iter().copied().map(entity_id).collect::<Vec<_>>()
    );
    assert_eq!(
        operands
            .iter()
            .map(|operand| operand.object_index)
            .collect::<Vec<_>>(),
        indices.into_iter().map(Some).collect::<Vec<_>>()
    );
}

#[test]
fn unequal_line_ends_keep_carrier_symmetry_after_trimming() {
    for (start, end) in [(-4.0, 7.0), (9.0, 4.0), (-8.0, -6.0)] {
        let geometry = [
            line((-3.0, 1.0), (-3.0, 2.0)),
            line((3.0, start), (3.0, end)),
            axis(),
        ];
        assert_symmetric(&project(0x400, geometry, [3, 2, 1], [1, 2, 3]), 1, 2, 3);
    }
}

#[test]
fn circular_carriers_keep_symmetry_with_different_sweeps() {
    let circle = |center| SketchGeometry::circle(center, Length::new(2.0).unwrap()).unwrap();
    for geometry in [
        [
            arc((-3.0, 1.0), 2.0, 0.5),
            arc((3.0, 1.0), 2.0, 1.5),
            axis(),
        ],
        [
            circle(Point2::new(-3.0, 1.0)),
            arc((3.0, 1.0), 2.0, 1.5),
            axis(),
        ],
        [
            arc((-3.0, 1.0), 2.0, 0.5),
            circle(Point2::new(3.0, 1.0)),
            axis(),
        ],
    ] {
        assert_symmetric(&project(0x400, geometry, [3, 2, 1], [1, 2, 3]), 1, 2, 3);
    }
}

#[test]
fn a_unique_carrier_axis_before_the_last_member_stays_native() {
    for returned in [[3, 1, 2], [1, 3, 2]] {
        assert_native(
            project(0x400, unequal_lines(), [3, 2, 1], returned),
            0x400,
            [3, 2, 1],
            returned,
        );
    }
}

#[test]
fn bounded_symmetry_keeps_its_operands_in_every_member_order() {
    for state in [0x4, 0x400] {
        for (returned, first, second) in [
            ([1, 2, 3], 1, 2),
            ([1, 3, 2], 1, 2),
            ([3, 1, 2], 1, 2),
            ([2, 1, 3], 2, 1),
            ([2, 3, 1], 2, 1),
            ([3, 2, 1], 2, 1),
        ] {
            let geometry = [
                line((-3.0, 1.0), (-3.0, 2.0)),
                line((3.0, 2.0), (3.0, 1.0)),
                axis(),
            ];
            assert_symmetric(
                &project(state, geometry, [3, 2, 1], returned),
                first,
                second,
                3,
            );
        }
    }
}

#[test]
fn two_carrier_axis_matches_stay_native() {
    let height = 3.0_f64.sqrt();
    let geometry = [
        line((0.0, 0.0), (-0.25e-9, height * 0.25e-9)),
        line((0.0, 0.0), (7.0, 0.0)),
        line((0.0, 0.0), (5.0, 5.0 * height)),
    ];
    assert_native(
        project(0x400, geometry, [3, 2, 1], [1, 2, 3]),
        0x400,
        [3, 2, 1],
        [1, 2, 3],
    );
}

#[test]
fn carrier_contradictions_stay_native() {
    for geometry in [
        [
            line((-3.0, 1.0), (-3.0, 2.0)),
            line((3.1, -4.0), (3.1, 7.0)),
            axis(),
        ],
        [
            line((-3.0, 1.0), (-3.0, 2.0)),
            line((3.0, -4.0), (3.01, 7.0)),
            axis(),
        ],
        [
            arc((-3.0, 1.0), 2.0, 0.5),
            arc((3.1, 1.0), 2.0, 1.5),
            axis(),
        ],
        [
            arc((-3.0, 1.0), 2.0, 0.5),
            arc((3.0, 1.0), 2.0 + 1.0e-8, 1.5),
            axis(),
        ],
        [
            line((-3.0, 1.0), (-3.0, 2.0)),
            line((3.0, -4.0), (3.0, 7.0)),
            line((0.0, 0.0), (0.0, 0.0)),
        ],
    ] {
        assert_native(
            project(0x400, geometry, [3, 2, 1], [1, 2, 3]),
            0x400,
            [3, 2, 1],
            [1, 2, 3],
        );
    }
}

#[test]
fn concentric_state_keeps_unequal_ends_native() {
    for geometry in [
        unequal_lines(),
        [
            arc((-3.0, 1.0), 2.0, 0.5),
            arc((3.0, 1.0), 2.0, 1.5),
            axis(),
        ],
    ] {
        assert_native(
            project(0x4, geometry, [3, 2, 1], [1, 2, 3]),
            0x4,
            [3, 2, 1],
            [1, 2, 3],
        );
    }
}

#[test]
fn repeated_members_keep_all_native_operands() {
    assert_native(
        project(0x400, unequal_lines(), [3, 1, 1], [1, 1, 3]),
        0x400,
        [3, 1, 1],
        [1, 1, 3],
    );
}

#[test]
fn a_symmetry_bit_with_another_relation_bit_stays_native() {
    assert_native(
        project(0x401, unequal_lines(), [3, 2, 1], [1, 2, 3]),
        0x401,
        [3, 2, 1],
        [1, 2, 3],
    );
}
