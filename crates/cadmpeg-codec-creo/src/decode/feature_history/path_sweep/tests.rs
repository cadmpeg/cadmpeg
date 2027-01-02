// SPDX-License-Identifier: Apache-2.0

use super::{capped_solid, path};
use crate::decode::operation::SweepPath;
use crate::decode::section::test_support::{carriers, entity, section};
use crate::decode::section::SectionGeometry;
use crate::decode::sketch_ids::{
    definition_id_counts, model_sketch_id_with_counts, sketch_entity_id,
};
use crate::feature::definitions::{
    FeatureBoundedCurveSegment, FeatureCircleSegment, FeatureDefinition, FeatureSegmentKind,
    FeatureSegmentTable,
};
use crate::feature::entity::{EntryPayload, FeatureEntityTableEntry};
use crate::feature::operations::lists::Entry;
use crate::feature::segment_rows::SegmentRow;
use crate::test_support::{
    blank_definition, empty_container_scan, feature_entity_table, feature_segment, table_entry,
};
use cadmpeg_ir::design::options::BodyForm;

fn chain(kind: u32, feature: u32, keys: &[u32]) -> Entry<'static> {
    Entry {
        entity: 5,
        kind,
        feature,
        name: b"Path",
        attribute: 0,
        keys: keys.to_vec(),
    }
}

fn line(external_id: u32, points: [u32; 2]) -> SegmentRow {
    SegmentRow::Ordinary(feature_segment(
        FeatureSegmentKind::Line(points),
        external_id,
        0,
    ))
}

fn bounded(external_id: u32, point_ids: [u32; 2]) -> SegmentRow {
    SegmentRow::BoundedCurve(FeatureBoundedCurveSegment {
        construction: false,
        directions: [None; 3],
        point_ids,
        center_id: None,
        arc_orientation: None,
        vertical_horizontal: None,
        radius_ref: None,
        radius2_ref: None,
        external_id,
        offset: 0,
    })
}

fn circle(external_id: u32, construction: bool) -> SegmentRow {
    SegmentRow::Circle(FeatureCircleSegment {
        construction,
        center_id: 9,
        radius_ref: 8,
        external_id,
        offset: 0,
    })
}

#[derive(Debug, PartialEq)]
enum ReadPath {
    /// The numbers of the section entities in the order of the path.
    Curves(Vec<u32>),
    Sketch,
}

/// The path of feature 7, where the entities 5 and 6 draw the curves 11 and 12
/// of feature 3.
fn read(rows: Vec<SegmentRow>, references: &[Entry<'_>]) -> Option<ReadPath> {
    let curve = |entity_id, source| FeatureEntityTableEntry {
        payload: EntryPayload::SketchCurve { source },
        ..table_entry(entity_id, 0, None)
    };
    let mut scan = empty_container_scan();
    scan.features.entity_tables = vec![feature_entity_table(
        3,
        81,
        vec![curve(11, 5), curve(12, 6)],
    )];
    scan.features.definitions = vec![FeatureDefinition {
        segments: Some(FeatureSegmentTable {
            declared_count: u32::try_from(rows.len()).expect("fixture count fits u32"),
            entity_ref: None,
            rows: rows.into_iter().collect(),
            offset: 0,
        }),
        ..blank_definition(1, Some(3))
    }];
    let sketch = model_sketch_id_with_counts(
        &definition_id_counts(&scan),
        scan.features.definitions.first().expect("a definition"),
    )
    .expect("a sketch identity");
    let drawn = |number: u32| {
        entity(
            &sketch_entity_id(&sketch, number).expect("an entity identity"),
            SectionGeometry::Native {
                native_kind: cadmpeg_core::text::NonBlankString::new("test").expect("a kind"),
            },
        )
    };
    let carriers = carriers(section(&sketch, vec![drawn(5), drawn(6)], Vec::new()));
    let SweepPath {
        sketch: named,
        curves,
    } = path(&scan, &carriers, 7, references)?;
    assert_eq!(named, sketch);
    let Some(curves) = curves else {
        return Some(ReadPath::Sketch);
    };
    Some(ReadPath::Curves(
        curves
            .iter()
            .map(|curve| {
                [5, 6]
                    .into_iter()
                    .find(|number| sketch_entity_id(&sketch, number).as_ref() == Some(curve))
                    .expect("a curve of the sketch")
            })
            .collect(),
    ))
}

#[test]
fn a_path_is_its_curves_in_order_or_else_its_sketch() {
    let both = [chain(3, 3, &[12, 11])];
    assert_eq!(
        read(vec![line(5, [1, 2]), line(6, [2, 3])], &both),
        Some(ReadPath::Curves(vec![5, 6]))
    );
    assert_eq!(
        read(
            vec![line(5, [1, 2]), circle(6, false)],
            &[chain(3, 3, &[12])]
        ),
        Some(ReadPath::Curves(vec![6]))
    );
    assert_eq!(
        read(vec![line(5, [1, 2]), circle(6, false)], &both),
        Some(ReadPath::Sketch)
    );
}

#[test]
fn a_bounded_curve_joins_a_path_at_its_end_points() {
    assert_eq!(
        read(
            vec![bounded(5, [2, 3]), line(6, [1, 2])],
            &[chain(3, 3, &[11, 12])]
        ),
        Some(ReadPath::Curves(vec![6, 5]))
    );
}

#[test]
fn a_sketch_is_the_path_only_when_it_draws_no_other_curve() {
    let with = |other: SegmentRow| {
        read(
            vec![line(5, [1, 2]), circle(6, false), other],
            &[chain(3, 3, &[11, 12])],
        )
    };
    let point = SegmentRow::Ordinary(feature_segment(FeatureSegmentKind::Point(4), 8, 0));
    assert_eq!(with(circle(8, true)), Some(ReadPath::Sketch));
    assert_eq!(with(point), Some(ReadPath::Sketch));
    assert_eq!(with(line(8, [2, 3])), None);
    assert_eq!(with(circle(8, false)), None);
    assert_eq!(with(circle(6, false)), None);
}

#[test]
fn a_path_needs_one_reference_to_curves_that_join() {
    let joined = || vec![line(5, [1, 2]), line(6, [2, 3])];
    let both = || chain(3, 3, &[11, 12]);
    for (label, rows, references) in [
        ("no reference", joined(), vec![]),
        ("two references", joined(), vec![both(), both()]),
        ("other type", joined(), vec![chain(5, 3, &[11, 12])]),
        ("no curves", joined(), vec![chain(3, 3, &[])]),
        ("own curves", joined(), vec![chain(3, 7, &[11, 12])]),
        ("unlisted curve", joined(), vec![chain(3, 3, &[11, 13])]),
        ("missing entity", vec![line(5, [1, 2])], vec![both()]),
        ("gap", vec![line(5, [1, 2]), line(6, [3, 4])], vec![both()]),
        (
            "point",
            vec![
                line(5, [1, 2]),
                SegmentRow::Ordinary(feature_segment(FeatureSegmentKind::Point(4), 6, 0)),
            ],
            vec![both()],
        ),
    ] {
        assert_eq!(read(rows, &references), None, "{label}");
    }
}

#[test]
fn only_a_cap_at_both_ends_in_one_table_gives_a_solid() {
    let table = |classes: &[u32]| {
        let entries = classes.iter().zip(1..);
        feature_entity_table(
            7,
            29,
            entries
                .map(|(class, id)| table_entry(id, *class, None))
                .collect(),
        )
    };
    let both = || table(&[204, 200, 203]);
    assert_eq!(capped_solid(&[both()], 7), Some(BodyForm::Solid));
    assert_eq!(capped_solid(&[both()], 8), None);
    assert_eq!(capped_solid(&[both(), both()], 7), None);
    assert_eq!(capped_solid(&[table(&[204, 200])], 7), None);
    assert_eq!(capped_solid(&[table(&[203, 200])], 7), None);
}
