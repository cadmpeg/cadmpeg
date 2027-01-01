// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::report::loss::LossNote;

use super::super::axis::SectionAxis;
use super::super::coordinates::resolved_section_coordinates_with_losses;
use super::super::equations_coordinate::{
    solve_section_coordinate_equations, SectionCoordinateEquation,
};
use super::super::radii::resolved_section_radii;
use super::super::skamp::section_segment_rows;
use super::{
    append_consistent_equations, line_evidence, section_line_direction, stated_differences,
    LineDirection,
};
use crate::feature::definitions::test_support::{replace_points, with_points};
use crate::feature::definitions::{
    FeatureCircleSegment, FeatureDefinition, FeatureRelation, FeatureRelationTable,
    FeatureRelationTriple, FeatureSection3d, FeatureSectionOrientation, FeatureSectionPoint,
    FeatureSectionReferenceLine, FeatureSectionReferencePlane, FeatureSegment, FeatureSegmentKind,
    FeatureSegmentTable, FeatureSkamp, FeatureSolverTableHeader, FeatureVariableTable,
    ReferencePlanes, SectionReferenceSegment, SolverSubtable,
};
use crate::feature::segment_rows::SegmentRow;
use crate::loss::CreoLossCode;
use crate::test_support::{blank_definition, dimension_table, feature_segment};

const U: [Option<u32>; 4] = [Some(0); 4];
const V: [Option<u32>; 4] = [Some(1), Some(1), Some(0), Some(1)];
const DISTANCE: [Option<u32>; 4] = [Some(15), Some(16), Some(15), Some(1)];
const EQUALITY: [Option<u32>; 4] = [Some(15), Some(16), Some(15), Some(24)];

fn relation(
    selectors: [Option<u32>; 4],
    coefficients: [Option<u32>; 4],
    sign: i64,
    dimension_id: Option<u32>,
) -> FeatureRelation {
    FeatureRelation {
        relation_id: 1,
        used: 1,
        operands: Vec::new(),
        operand_vectors: Some([[Some(1), Some(2), None, Some(1)], selectors, coefficients]),
        sign,
        dimension_id,
        relation_type: 0,
        body: Vec::new(),
        offset: 0,
    }
}

fn relation_table(rows: Vec<FeatureRelation>) -> FeatureRelationTable {
    FeatureRelationTable {
        declared_count: u32::try_from(rows.len()).expect("fixture row count fits u32"),
        entity_ref: None,
        rows,
        skamps: None,
        triples: None,
        rows_end: None,
        offset: 0,
    }
}

/// Point 1 at (0, 0), point 2 at `second`, and a line between them.
fn line_definition(second: [Option<f64>; 2]) -> FeatureDefinition {
    let [u, v] = second;
    FeatureDefinition {
        variables: Some(with_points(
            FeatureVariableTable {
                rows_end: 0,
                declared_count: 0,
                entity_ref: None,
                rows: Vec::new(),
                offset: 0,
            },
            vec![
                FeatureSectionPoint {
                    point_id: 1,
                    u: Some(0.0),
                    v: Some(0.0),
                },
                FeatureSectionPoint { point_id: 2, u, v },
            ],
        )),
        segments: Some(segment_table(vec![SegmentRow::Ordinary(line())])),
        dimensions: Some(dimension_table(&[(2, 5.0, 40)])),
        ..blank_definition(1, None)
    }
}

fn line() -> FeatureSegment {
    feature_segment(FeatureSegmentKind::Line([1, 2]), 7, 0)
}

fn segment_table(rows: Vec<SegmentRow>) -> FeatureSegmentTable {
    FeatureSegmentTable {
        declared_count: u32::try_from(rows.len()).expect("fixture row count fits u32"),
        entity_ref: None,
        rows: rows.into_iter().collect(),
        offset: 0,
    }
}

/// Join relation 1 to one incidence with `status`.
fn join_incidence(definition: &mut FeatureDefinition, status: u32) {
    let header = || FeatureSolverTableHeader {
        declared_count: 1,
        entity_ref: 0,
        offset: 0,
    };
    let table = definition.relations.as_mut().expect("relations");
    table.skamps = Some(SolverSubtable::Declared {
        header: header(),
        rows: vec![FeatureSkamp {
            id: 3,
            kind: 0,
            flags: 0,
            status,
            items: Vec::new(),
            offset: 0,
        }],
        rows_end: None,
    });
    table.triples = Some(SolverSubtable::Declared {
        header: header(),
        rows: vec![FeatureRelationTriple {
            relation_id: Some(1),
            equation_id: None,
            skamp_id: Some(3),
            offset: 0,
        }],
        rows_end: None,
    });
}

fn second_point(definition: &FeatureDefinition) -> ([Option<f64>; 2], Vec<LossNote>) {
    let mut losses = Vec::new();
    let solved = crate::decode::with_service_context(|ctx| {
        resolved_section_coordinates_with_losses(ctx, definition, &mut losses)
    })
    .expect("section solve");
    (solved.get(&2).copied().unwrap_or([None; 2]), losses)
}

#[test]
fn a_distance_relation_states_its_axis_and_its_direction() {
    for (row, expected) in [
        (
            relation(U, DISTANCE, 1, Some(0)),
            Some((SectionAxis::U, 5.0)),
        ),
        (
            relation(V, DISTANCE, 1, Some(0)),
            Some((SectionAxis::V, 5.0)),
        ),
        (
            relation(V, DISTANCE, -1, Some(0)),
            Some((SectionAxis::V, -5.0)),
        ),
        (
            relation(U, DISTANCE, 0, Some(0)),
            Some((SectionAxis::U, 0.0)),
        ),
        (relation(V, EQUALITY, 0, None), Some((SectionAxis::V, 0.0))),
        (relation(V, EQUALITY, 1, Some(0)), None),
        (relation(V, DISTANCE, 1, Some(9)), None),
        (
            relation([Some(2), Some(1), Some(0), Some(1)], DISTANCE, 1, Some(0)),
            None,
        ),
    ] {
        let mut definition = line_definition([None; 2]);
        definition.relations = Some(relation_table(vec![row]));
        let stated = stated_differences(&definition, &BTreeSet::new());
        assert!(stated.inactive.is_empty());
        assert_eq!(
            stated
                .active
                .first()
                .map(|difference| (difference.axis, difference.delta)),
            expected
        );
    }
}

#[test]
fn a_distance_relation_places_a_point_only_on_its_axis() {
    let mut definition = line_definition([None; 2]);
    definition.relations = Some(relation_table(vec![relation(V, DISTANCE, -1, Some(0))]));
    let (point, losses) = second_point(&definition);
    assert_eq!(point, [None, Some(-5.0)]);
    assert!(losses.is_empty());

    definition
        .relations
        .as_mut()
        .expect("relations")
        .declared_count = 2;
    assert_eq!(second_point(&definition).0, [None; 2]);
}

#[test]
fn a_relation_of_an_inactive_incidence_fills_a_coordinate_with_a_loss() {
    let mut definition = line_definition([Some(0.0), None]);
    definition.relations = Some(relation_table(vec![relation(V, DISTANCE, 1, Some(0))]));
    join_incidence(&mut definition, 2);
    let (point, losses) = second_point(&definition);
    assert_eq!(point, [Some(0.0), Some(5.0)]);
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        [&CreoLossCode::SectionInactiveRelationAssumed.kind()]
    );

    join_incidence(&mut definition, 1);
    let (point, losses) = second_point(&definition);
    assert_eq!(point, [Some(0.0), Some(5.0)]);
    assert!(losses.is_empty());
}

#[test]
fn a_relation_of_an_inactive_incidence_moves_no_coordinate() {
    let mut definition = line_definition([Some(0.0), Some(8.0)]);
    definition.relations = Some(relation_table(vec![relation(V, DISTANCE, 1, Some(0))]));
    join_incidence(&mut definition, 2);
    let (point, losses) = second_point(&definition);
    assert_eq!(point, [Some(0.0), Some(8.0)]);
    assert!(losses.is_empty());
}

#[test]
fn inactive_relations_that_disagree_fill_no_coordinate() {
    let mut definition = line_definition([Some(0.0), None]);
    definition.dimensions = Some(dimension_table(&[(2, 5.0, 40), (2, 7.0, 41)]));
    let second = FeatureRelation {
        relation_id: 2,
        ..relation(V, DISTANCE, 1, Some(1))
    };
    definition.relations = Some(relation_table(vec![
        relation(V, DISTANCE, 1, Some(0)),
        second,
    ]));
    join_incidence(&mut definition, 2);
    let table = definition.relations.as_mut().expect("relations");
    if let Some(SolverSubtable::Declared { header, rows, .. }) = &mut table.triples {
        rows.push(FeatureRelationTriple {
            relation_id: Some(2),
            equation_id: None,
            skamp_id: Some(3),
            offset: 0,
        });
        header.declared_count = 2;
    }
    let stated = stated_differences(&definition, &BTreeSet::new());
    assert_eq!((stated.active.len(), stated.inactive.len()), (0, 2));
    let (point, losses) = second_point(&definition);
    assert_eq!(point, [Some(0.0), None]);
    assert!(losses.is_empty());
}

#[test]
fn a_zero_direction_component_fixes_one_coordinate_of_a_line() {
    let fixes = |axis| Some(LineDirection::Fixes(axis));
    for (directions, expected) in [
        ([Some(0), Some(1), None], fixes(SectionAxis::U)),
        ([Some(0), None, None], fixes(SectionAxis::U)),
        ([Some(1), Some(0), None], fixes(SectionAxis::V)),
        ([Some(1), Some(1), Some(0)], Some(LineDirection::Oblique)),
        ([None, Some(1), Some(0)], Some(LineDirection::Oblique)),
        ([Some(1), None, Some(0)], Some(LineDirection::Oblique)),
        ([Some(0), Some(0), None], None),
        ([None, None, None], None),
    ] {
        let segment = FeatureSegment {
            directions,
            ..line()
        };
        assert_eq!(section_line_direction(&segment), expected);
        let mut definition = line_definition([None; 2]);
        definition.segments = Some(segment_table(vec![SegmentRow::Ordinary(segment)]));
        let mut point = [None; 2];
        if let Some(LineDirection::Fixes(axis)) = expected {
            point[axis.index()] = Some(0.0);
        }
        let (solved, losses) = second_point(&definition);
        assert_eq!(solved, point);
        assert!(losses.is_empty());
    }
}

fn referenced_line(
    directions: [Option<u32>; 3],
    segment: SectionReferenceSegment,
    ends: [[f64; 2]; 2],
) -> FeatureDefinition {
    let mut definition = line_definition([None; 2]);
    replace_points(
        definition.variables.as_mut().expect("variables"),
        [1, 2]
            .map(|point_id| FeatureSectionPoint {
                point_id,
                u: None,
                v: None,
            })
            .to_vec(),
    );
    definition.segments = Some(segment_table(vec![SegmentRow::Ordinary(FeatureSegment {
        directions,
        ..line()
    })]));
    definition.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: None,
        sketch_plane_flip: None,
        reference_planes: ReferencePlanes::Positional(vec![FeatureSectionReferencePlane {
            plane_entity_id: 6,
            reference_type: None,
            external_reference_id: None,
            segment_id: None,
            sub_index: None,
            reference_flip: None,
            line: Some(FeatureSectionReferenceLine { segment, ends }),
        }]),
        reference_plane_datum_geometry_id: None,
        orientation: FeatureSectionOrientation::default(),
        dimension_ids: Vec::new(),
        offset: 0,
    });
    definition
}

#[test]
fn a_reference_line_gives_the_fixed_coordinate_of_its_segment() {
    let vertical = [Some(0), Some(1), None];
    let ends = [[2.0, -100.0], [2.0, 100.0]];
    for (directions, segment, ends, expected) in [
        (
            vertical,
            SectionReferenceSegment::ExternalId(7),
            ends,
            [Some(2.0), None],
        ),
        (
            vertical,
            SectionReferenceSegment::RowOrdinal(0),
            ends,
            [Some(2.0), None],
        ),
        (
            vertical,
            SectionReferenceSegment::ExternalId(0),
            ends,
            [None; 2],
        ),
        (
            vertical,
            SectionReferenceSegment::RowOrdinal(7),
            ends,
            [None; 2],
        ),
        (
            [None; 3],
            SectionReferenceSegment::ExternalId(7),
            ends,
            [None; 2],
        ),
        (
            vertical,
            SectionReferenceSegment::ExternalId(7),
            [[2.0, -100.0], [3.0, 100.0]],
            [None; 2],
        ),
    ] {
        let definition = referenced_line(directions, segment, ends);
        assert_eq!(second_point(&definition).0, expected);
    }
}

/// The external identifiers of the lines whose direction or reference line
/// contradicts their fixed coordinate.
fn contradicting_lines(definition: &FeatureDefinition) -> Vec<u32> {
    let segments = section_segment_rows(definition);
    line_evidence(definition, &segments, &BTreeMap::new()).contradicting
}

fn set_selector(definition: &mut FeatureDefinition, selector: u32) {
    definition
        .segments
        .as_mut()
        .expect("segments")
        .rows
        .edit_ordinary(|rows| rows[0].vertical_horizontal = Some(selector));
}

fn assert_line_losses(losses: &[LossNote], contradicted: bool) {
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        vec![&CreoLossCode::SectionLineEvidenceContradiction.kind(); usize::from(contradicted)]
    );
}

#[test]
fn a_direction_that_contradicts_the_line_selector_gives_no_coordinate() {
    for (selector, directions, contradicted) in [
        (0, [Some(0), Some(1), Some(0)], false),
        (0, [Some(0), None, Some(0)], false),
        (1, [Some(1), Some(0), Some(1)], false),
        (0, [Some(1), Some(0), Some(1)], true),
        (1, [Some(0), Some(1), Some(0)], true),
        (0, [Some(1), Some(1), Some(0)], true),
        (1, [None, Some(1), Some(0)], true),
        (0, [Some(0), Some(0), Some(0)], false),
        (0, [None; 3], false),
        (2, [Some(1), Some(1), Some(0)], false),
    ] {
        let mut definition = line_definition([None; 2]);
        definition.segments = Some(segment_table(vec![SegmentRow::Ordinary(FeatureSegment {
            directions,
            ..line()
        })]));
        set_selector(&mut definition, selector);
        let mut expected = [None; 2];
        if let Some(axis) = SectionAxis::from_selector(selector) {
            expected[axis.index()] = Some(0.0);
        }
        let (point, losses) = second_point(&definition);
        assert_eq!(point, expected);
        assert_line_losses(&losses, contradicted);
        assert_eq!(
            contradicting_lines(&definition),
            vec![7; usize::from(contradicted)]
        );
    }
}

#[test]
fn a_contradicting_direction_leaves_the_other_rows_in_use() {
    let mut definition = line_definition([None; 2]);
    definition.segments = Some(segment_table(vec![SegmentRow::Ordinary(FeatureSegment {
        directions: [Some(1), Some(0), Some(1)],
        ..line()
    })]));
    set_selector(&mut definition, 0);
    definition.relations = Some(relation_table(vec![relation(V, DISTANCE, 1, Some(0))]));
    let (point, losses) = second_point(&definition);
    assert_eq!(point, [Some(0.0), Some(5.0)]);
    assert_line_losses(&losses, true);
}

#[test]
fn a_reference_line_that_varies_on_the_fixed_axis_counts_once() {
    let agreeing = [Some(0), Some(1), Some(0)];
    let contradicting = [Some(1), Some(0), Some(1)];
    let shared = [[2.0, -100.0], [2.0, 100.0]];
    let varying = [[2.0, -100.0], [3.0, 100.0]];
    for (selector, directions, ends, expected, lines) in [
        (Some(0), agreeing, shared, [Some(2.0), None], vec![]),
        (Some(0), agreeing, varying, [None; 2], vec![7]),
        (Some(0), [None; 3], varying, [None; 2], vec![7]),
        (None, agreeing, varying, [None; 2], vec![7]),
        (Some(0), contradicting, shared, [Some(2.0), None], vec![7]),
        (Some(0), contradicting, varying, [None; 2], vec![7, 7]),
        (None, [None; 3], varying, [None; 2], vec![]),
    ] {
        let mut definition =
            referenced_line(directions, SectionReferenceSegment::ExternalId(7), ends);
        if let Some(selector) = selector {
            set_selector(&mut definition, selector);
        }
        let (point, losses) = second_point(&definition);
        assert_eq!(point, expected);
        assert_line_losses(&losses, !lines.is_empty());
        assert_eq!(contradicting_lines(&definition), lines);
    }
}

#[test]
fn a_reference_line_takes_no_axis_from_a_direction_that_stored_ends_refute() {
    let mut definition = referenced_line(
        [Some(0), Some(1), Some(0)],
        SectionReferenceSegment::ExternalId(7),
        [[3.0, -100.0], [3.0, 100.0]],
    );
    let stored = BTreeMap::from([((1, SectionAxis::U), 0.0), ((2, SectionAxis::U), 3.0)]);
    let segments = section_segment_rows(&definition);
    let evidence = line_evidence(&definition, &segments, &stored);
    assert!(evidence.equations.is_empty());
    assert_eq!(evidence.contradicting, [7]);

    set_selector(&mut definition, 0);
    let segments = section_segment_rows(&definition);
    let evidence = line_evidence(&definition, &segments, &stored);
    assert_eq!(evidence.equations.len(), 2);
    assert!(evidence.contradicting.is_empty());
}

#[test]
fn a_zero_direction_component_does_not_move_stored_ends() {
    let mut definition = line_definition([Some(3.0), Some(4.0)]);
    definition.segments = Some(segment_table(vec![SegmentRow::Ordinary(FeatureSegment {
        directions: [Some(0), Some(1), None],
        ..line()
    })]));
    let (point, losses) = second_point(&definition);
    assert_eq!(point, [Some(3.0), Some(4.0)]);
    assert_eq!(
        losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        [&CreoLossCode::SectionLineEvidenceContradiction.kind()]
    );
}

#[test]
fn a_reference_line_does_not_remove_a_coordinate_that_a_relation_gives() {
    for (end, contradicted) in [(5.0, false), (6.0, true)] {
        let mut definition = referenced_line(
            [Some(1), Some(0), None],
            SectionReferenceSegment::ExternalId(8),
            [[-100.0, end], [100.0, end]],
        );
        let line_to_third = FeatureSegment {
            directions: [Some(1), Some(0), None],
            ..feature_segment(FeatureSegmentKind::Line([2, 3]), 8, 0)
        };
        definition.segments = Some(segment_table(vec![
            SegmentRow::Ordinary(line()),
            SegmentRow::Ordinary(line_to_third),
        ]));
        replace_points(
            definition.variables.as_mut().expect("variables"),
            vec![
                FeatureSectionPoint {
                    point_id: 1,
                    u: Some(0.0),
                    v: Some(0.0),
                },
                FeatureSectionPoint {
                    point_id: 2,
                    u: None,
                    v: None,
                },
                FeatureSectionPoint {
                    point_id: 3,
                    u: None,
                    v: None,
                },
            ],
        );
        definition.relations = Some(relation_table(vec![relation(V, DISTANCE, 1, Some(0))]));
        let (point, losses) = second_point(&definition);
        assert_eq!(point, [None, Some(5.0)]);
        assert_eq!(
            losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
            vec![&CreoLossCode::SectionLineEvidenceContradiction.kind(); usize::from(contradicted)]
        );
    }
}

#[test]
fn reference_lines_that_disagree_with_each_other_give_no_coordinate() {
    for (second, expected) in [(2.0, [Some(2.0), None]), (3.0, [None; 2])] {
        let mut definition = referenced_line(
            [Some(0), Some(1), Some(0)],
            SectionReferenceSegment::ExternalId(7),
            [[2.0, -100.0], [2.0, 100.0]],
        );
        let section = definition.section_3d.as_mut().expect("placement");
        let ReferencePlanes::Positional(rows) = &mut section.reference_planes else {
            panic!("positional reference rows");
        };
        let row = FeatureSectionReferencePlane {
            line: Some(FeatureSectionReferenceLine {
                segment: SectionReferenceSegment::ExternalId(7),
                ends: [[second, -100.0], [second, 100.0]],
            }),
            ..rows[0].clone()
        };
        rows.push(row);
        let (point, losses) = second_point(&definition);
        assert_eq!(point, expected);
        assert_line_losses(&losses, expected == [None; 2]);
    }
}

#[test]
fn withdrawn_line_evidence_leaves_its_group_open_for_other_constraints() {
    let value = |point, value| SectionCoordinateEquation::point_value(point, SectionAxis::U, value);
    let equal = |first, second| {
        SectionCoordinateEquation::point_difference(first, second, SectionAxis::U, 0.0)
    };
    let stored = BTreeMap::new();
    crate::decode::with_service_context(|ctx| {
        let mut equations = vec![equal(1, 2)];
        let evidence = vec![value(1, 2.0), value(2, 3.0), value(3, 4.0)];
        let withdrawn = append_consistent_equations(ctx, evidence, &stored, &mut equations)
            .expect("section solve");
        assert_eq!((withdrawn.len(), equations.len()), (2, 2));
        equations.push(value(1, 5.0));
        let solved =
            solve_section_coordinate_equations(ctx, &equations, &stored).expect("section solve");
        assert_eq!(
            solved,
            BTreeMap::from([
                (1, [Some(5.0), None]),
                (2, [Some(5.0), None]),
                (3, [Some(4.0), None]),
            ])
        );

        let mut equations = vec![value(1, 1.0), value(1, 2.0)];
        let withdrawn =
            append_consistent_equations(ctx, vec![equal(1, 3)], &stored, &mut equations)
                .expect("section solve");
        assert_eq!((withdrawn.len(), equations.len()), (1, 2));
    });
}

#[test]
fn a_relation_of_one_point_with_itself_states_no_difference() {
    let mut definition = line_definition([None; 2]);
    let mut row = relation(V, DISTANCE, 1, Some(0));
    row.operand_vectors = Some([[Some(2), Some(2), None, Some(1)], V, DISTANCE]);
    definition.relations = Some(relation_table(vec![row]));
    let stated = stated_differences(&definition, &BTreeSet::new());
    assert!(stated.active.is_empty());
    assert!(stated.inactive.is_empty());
}

#[test]
fn a_radius_relation_replaces_the_dimension_at_the_radius_reference() {
    let mut definition = line_definition([Some(0.0), Some(0.0)]);
    definition.segments = Some(segment_table(vec![SegmentRow::Circle(
        FeatureCircleSegment {
            construction: false,
            center_id: 1,
            radius_ref: 0,
            external_id: 10,
            offset: 0,
        },
    )]));
    definition.dimensions = Some(dimension_table(&[(4, 6.25, 40), (4, 20.0, 41)]));
    let radius = |definition: &FeatureDefinition| {
        crate::decode::with_service_context(|ctx| resolved_section_radii(ctx, definition))
            .expect("section solve")
            .get(&0)
            .copied()
    };
    assert_eq!(radius(&definition), Some(6.25));

    definition.relations = Some(relation_table(vec![FeatureRelation {
        operand_vectors: Some([
            [Some(0); 4],
            [Some(0); 4],
            [Some(15), Some(0), Some(0), Some(0)],
        ]),
        relation_type: 14,
        ..relation(U, DISTANCE, 1, Some(1))
    }]));
    assert_eq!(radius(&definition), Some(20.0));
}
