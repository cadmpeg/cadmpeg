// SPDX-License-Identifier: Apache-2.0

use crate::decode::section::Section;
use crate::feature::definitions::{
    FeatureCircleSegment, FeatureDefinition, FeatureSegmentKind, FeatureTrimBucket,
    FeatureTrimEntity, FeatureTrimEntityTable, FeatureVariableTable, TrimEntityKind,
};
use crate::feature::segment_rows::SegmentRow;
use crate::loss::CreoLossCode;
use crate::test_support::{feature_segment, segment_table, variable_row};
use cadmpeg_ir::report::loss::LossNote;

fn segtab() -> FeatureDefinition {
    let mut definition = crate::test_support::blank_definition(7, None);
    let sides = [(11, [0, 1]), (12, [1, 2]), (13, [2, 3]), (14, [3, 0])];
    definition.segments = Some(segment_table(
        sides
            .into_iter()
            .map(|(id, ends)| {
                feature_segment(
                    FeatureSegmentKind::Line(ends),
                    id,
                    usize::try_from(id).expect("offset"),
                )
            })
            .collect(),
    ));
    let rows = [
        (0, [0.0, 0.0]),
        (1, [4.0, 0.0]),
        (2, [4.0, 3.0]),
        (3, [0.0, 3.0]),
    ]
    .into_iter()
    .flat_map(|(id, [u, v])| [variable_row(1, id, Some(u)), variable_row(2, id, Some(v))])
    .collect();
    definition.variables = Some(FeatureVariableTable {
        declared_count: 8,
        entity_ref: None,
        rows,
        rows_end: 0,
        offset: 0,
    });
    definition
}

fn ent_tab(definition: &mut FeatureDefinition, complete: bool) {
    definition.trim_entities = Some(FeatureTrimEntityTable {
        declared_count: Some(1),
        entity_ref: Some(66),
        entry_ref: Some(68),
        buckets: if complete {
            vec![FeatureTrimBucket {
                index: 0,
                declared_entry_count: 4,
                decoded_entry_count: Some(4),
                offset: 0,
            }]
        } else {
            Vec::new()
        },
        rows: [(11, [0, 1]), (12, [1, 2]), (13, [2, 3]), (14, [3, 0])]
            .into_iter()
            .map(|(external_id, vertices)| FeatureTrimEntity {
                external_id,
                vertices,
                mode: Some(0),
                kind: TrimEntityKind::Line,
                offset: 0,
            })
            .collect(),
        solved_external_ids: vec![11, 12, 13, 14],
        offset: 0,
    });
}

fn transfer(definition: FeatureDefinition) -> (Section, Vec<LossNote>) {
    let mut scan = super::empty_section_scan();
    scan.features.definitions = vec![definition];
    let mut carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        super::super::transfer_sketches(
            ctx,
            &scan,
            &mut cadmpeg_ir::document::CadIr::empty(),
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut losses,
            &mut carriers,
        )
    })
    .expect("transfer section");
    let [section] = carriers.sections() else {
        panic!("one section")
    };
    (section.clone(), losses)
}

fn inferred(losses: &[LossNote]) -> usize {
    losses
        .iter()
        .filter(|note| note.code == CreoLossCode::FeatureSectionConstructionInferred.kind())
        .count()
}

#[test]
fn a_copied_section_without_bucket_labels_keeps_its_plain_ring() {
    let mut definition = segtab();
    ent_tab(&mut definition, false);
    let (section, losses) = transfer(definition.clone());
    assert_eq!(section.profiles.len(), 1);
    assert_eq!(section.profiles.first().expect("ring").len(), 4);
    assert!(section
        .curves
        .iter()
        .all(|curve| curve.stored.construction == Some(false)));
    assert_eq!(inferred(&losses), 0);
    definition
        .segments
        .as_mut()
        .expect("segtab_ptr")
        .rows
        .edit_ordinary(|rows| {
            rows.first_mut().expect("side").construction = true;
        });
    let (section, _) = transfer(definition);
    assert!(section.profiles.is_empty());
}

#[test]
fn a_wrapped_diagonal_joins_no_ring_with_or_without_ent_tab() {
    for complete in [None, Some(false), Some(true)] {
        for construction in [false, true] {
            let mut definition = segtab();
            if let Some(complete) = complete {
                ent_tab(&mut definition, complete);
            }
            let mut diagonal = feature_segment(FeatureSegmentKind::Line([0, 2]), 19, 19);
            diagonal.construction = construction;
            let table = definition.segments.as_mut().expect("segtab_ptr");
            table.rows.insert(SegmentRow::Ordinary(diagonal));
            table.declared_count += 1;
            let (section, _) = transfer(definition);
            let diagonal = section
                .curves
                .iter()
                .find(|curve| curve.stored.id.as_str().ends_with(":19"))
                .expect("diagonal");
            assert_eq!(diagonal.stored.construction, Some(construction));
            assert!(section
                .profiles
                .iter()
                .flatten()
                .all(|used| used.entity != diagonal.stored.id));
            assert_eq!(
                !section.profiles.is_empty(),
                construction || complete == Some(true)
            );
        }
    }
}

#[test]
fn an_ent_tab_entry_does_not_override_a_wrapped_side() {
    for construction in [false, true] {
        let mut definition = segtab();
        ent_tab(&mut definition, true);
        definition
            .segments
            .as_mut()
            .expect("segtab_ptr")
            .rows
            .edit_ordinary(|rows| {
                rows.first_mut().expect("side").construction = construction;
            });
        let (section, _) = transfer(definition);
        let side = section
            .curves
            .iter()
            .find(|curve| curve.stored.id.as_str().ends_with(":11"))
            .expect("side");
        assert_eq!(side.stored.construction, Some(construction));
        assert_eq!(
            section
                .profiles
                .iter()
                .flatten()
                .any(|used| used.entity == side.stored.id),
            !construction
        );
    }
}

#[test]
fn a_wrapped_circle_keeps_its_class_even_without_a_solved_radius() {
    for construction in [false, true] {
        let mut definition = segtab();
        let table = definition.segments.as_mut().expect("segtab_ptr");
        table.rows.insert(SegmentRow::Circle(FeatureCircleSegment {
            construction,
            center_id: 0,
            radius_ref: 90,
            external_id: 30,
            offset: 30,
        }));
        table.declared_count += 1;
        let (section, losses) = transfer(definition);
        let circle = section
            .curves
            .iter()
            .find(|curve| curve.stored.id.as_str().ends_with(":30"))
            .expect("circle");
        assert_eq!(circle.stored.construction, Some(construction));
        assert!(section
            .profiles
            .iter()
            .flatten()
            .all(|used| used.entity != circle.stored.id));
        assert_eq!(inferred(&losses), 0);
    }
}

#[test]
fn shared_external_ids_keep_their_stored_class() {
    for duplicate in [false, true] {
        let mut definition = segtab();
        if duplicate {
            let table = definition.segments.as_mut().expect("segtab_ptr");
            table.rows.insert(SegmentRow::Ordinary(feature_segment(
                FeatureSegmentKind::Line([0, 1]),
                11,
                80,
            )));
            table.declared_count += 1;
        }
        let (section, losses) = transfer(definition);
        assert_eq!(inferred(&losses), 0);
        assert_eq!(
            section
                .curves
                .iter()
                .filter(|curve| curve.stored.construction == Some(true))
                .count(),
            0
        );
    }
}

#[test]
fn a_plain_open_axis_stays_real_but_joins_no_profile() {
    let mut definition = segtab();
    let table = definition.segments.as_mut().expect("segtab_ptr");
    table.rows.insert(SegmentRow::Ordinary(feature_segment(
        FeatureSegmentKind::Line([4, 5]),
        20,
        20,
    )));
    table.declared_count += 1;
    let (section, losses) = transfer(definition);
    let axis = section
        .curves
        .iter()
        .find(|curve| curve.stored.id.as_str().ends_with(":20"))
        .expect("axis");
    assert_eq!(axis.stored.construction, Some(false));
    assert_eq!(section.profiles.len(), 1);
    assert!(section
        .profiles
        .iter()
        .flatten()
        .all(|used| used.entity != axis.stored.id));
    assert_eq!(inferred(&losses), 0);
}

#[test]
fn a_side_with_an_unread_end_keeps_its_stored_class_and_joins_no_profile() {
    for construction in [false, true] {
        let mut definition = segtab();
        let variables = definition.variables.as_mut().expect("var_arr");
        variables
            .rows
            .retain(|row| *row != variable_row(2, 2, Some(3.0)));
        variables.declared_count = 7;
        definition
            .segments
            .as_mut()
            .expect("segtab_ptr")
            .rows
            .edit_ordinary(|rows| {
                let side = rows.get_mut(1).expect("side");
                side.directions = [Some(0), None, None];
                side.construction = construction;
            });
        let (section, losses) = transfer(definition);
        let side = section
            .curves
            .iter()
            .find(|curve| curve.stored.id.as_str().ends_with(":12"))
            .expect("side");
        assert!(matches!(
            side.stored.geometry,
            crate::decode::section::SectionGeometry::ReferenceLine { .. }
        ));
        assert_eq!(side.stored.construction, Some(construction));
        assert!(section.profiles.is_empty());
        assert_eq!(inferred(&losses), 0);
    }
}

#[test]
fn a_reference_row_keeps_its_stored_class() {
    for stored in [false, true] {
        let mut definition = segtab();
        let table = definition.segments.as_mut().expect("segtab_ptr");
        table.rows.insert(SegmentRow::ReferenceLine(
            crate::feature::definitions::FeatureReferenceLineSegment {
                construction: stored,
                directions: [None; 3],
                point_ids: [Some(0), Some(1)],
                vertical_horizontal: None,
                external_id: 80,
                offset: 80,
            },
        ));
        table.declared_count += 1;
        let (section, losses) = transfer(definition);
        let reference = section
            .curves
            .iter()
            .find(|curve| curve.stored.id.as_str().ends_with(":80"))
            .expect("reference");
        assert_eq!(reference.stored.construction, Some(stored));
        assert!(section
            .profiles
            .iter()
            .flatten()
            .all(|used| used.entity != reference.stored.id));
        assert_eq!(inferred(&losses), 0);
    }
}

#[test]
fn a_saved_entity_without_a_segment_row_leaves_its_class_unread() {
    let mut scan = super::empty_section_scan();
    let definition = scan.features.definitions.first_mut().expect("definition");
    definition
        .saved_section
        .as_mut()
        .expect("p_saved_result")
        .entities
        .push(crate::feature::definitions::FeatureSavedEntity::Line(
            crate::feature::definitions::FeatureSavedLine {
                entity_id: 20,
                references: Vec::new(),
                attributes: Vec::new(),
                endpoints: [[Some(0.0), Some(0.0), None], [Some(4.0), Some(0.0), None]],
                body: Vec::new(),
                offset: 20,
            },
        ));
    let (section, losses) = transfer(definition.clone());
    let [line] = section.curves.as_slice() else {
        panic!("one saved line")
    };
    assert_eq!(line.stored.construction, None);
    assert!(section.profiles.is_empty());
    assert_eq!(inferred(&losses), 0);
}

#[test]
fn a_generated_cylinder_does_not_override_a_wrapped_circle() {
    let mut scan = super::retained_circle_scan();
    scan.features
        .definitions
        .first_mut()
        .expect("definition")
        .segments
        .as_mut()
        .expect("segtab_ptr")
        .rows
        .edit_circles(|rows| {
            rows.first_mut().expect("circle").construction = true;
        });
    let mut carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        super::super::transfer_sketches(
            ctx,
            &scan,
            &mut cadmpeg_ir::document::CadIr::empty(),
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut losses,
            &mut carriers,
        )
    })
    .expect("transfer section");
    let [section] = carriers.sections() else {
        panic!("one section")
    };
    let circle = section
        .curves
        .iter()
        .find(|curve| curve.stored.id.as_str().ends_with(":11"))
        .expect("circle");
    assert_eq!(circle.stored.construction, Some(true));
    assert!(section
        .profiles
        .iter()
        .flatten()
        .all(|used| used.entity != circle.stored.id));
    assert_eq!(inferred(&losses), 0);
}

#[test]
fn an_incomplete_segment_table_cannot_supply_an_endpoint_profile() {
    let mut definition = segtab();
    ent_tab(&mut definition, false);
    definition
        .segments
        .as_mut()
        .expect("segtab_ptr")
        .declared_count += 1;
    let (section, losses) = transfer(definition);
    assert!(section.profiles.is_empty());
    assert!(section
        .curves
        .iter()
        .all(|curve| curve.stored.construction == Some(false)));
    assert_eq!(inferred(&losses), 0);
}

#[test]
fn shared_wrapped_rows_need_no_additional_class_assumption() {
    let mut definition = segtab();
    let table = definition.segments.as_mut().expect("segtab_ptr");
    table.rows.edit_ordinary(|rows| {
        rows.first_mut().expect("side").construction = true;
    });
    let mut duplicate = feature_segment(FeatureSegmentKind::Line([0, 1]), 11, 80);
    duplicate.construction = true;
    table.rows.insert(SegmentRow::Ordinary(duplicate));
    table.declared_count += 1;
    let (section, losses) = transfer(definition);
    assert_eq!(
        section
            .curves
            .iter()
            .filter(|curve| curve.stored.construction == Some(true))
            .count(),
        2
    );
    assert_eq!(inferred(&losses), 0);
}
