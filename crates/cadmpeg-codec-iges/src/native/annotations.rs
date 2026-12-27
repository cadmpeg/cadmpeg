// SPDX-License-Identifier: Apache-2.0

//! Native retention of annotation records: the arena types, the text-run
//! builder, and the pass that fills the `annotations` arena while recording
//! counted-tail verdicts.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::{collect_native_items, directory_entity, OverdeclaredCounts};

use crate::directory::{DirectoryEntry, UseFlag};
use crate::entities::annotation::{
    annotation_layout, classify, dimension_enclosure_type_allowed, is_leader, is_witness_line,
    parameterized_curve_type, section_boundary_type, AnnotationKind, Child,
};
use crate::global::GlobalTable;
use crate::graph::expectation::{ExpectationLabel, ReferenceExpectation};
use crate::graph::{ParameterResolver, Pointer};
use crate::parameter::{CountedList, ParameterRecord};
use crate::profile::general_note_form_admitted;
use cadmpeg_core::CodecError;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct NativeTextRun {
    declared_character_count: Option<i64>,
    text: Option<NativeBytes<Vec<u8>>>,
    box_size: [Option<f64>; 2],
    font_code: Option<i64>,
    font_definition: Option<String>,
    slant_angle: Option<f64>,
    rotation_angle: Option<f64>,
    mirror: Option<i64>,
    vertical: Option<i64>,
    start: [Option<f64>; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct NativeNewTextRun {
    fixed_or_variable: Option<i64>,
    character_size: [Option<f64>; 2],
    character_spacing: Option<f64>,
    line_spacing: Option<f64>,
    font_style: Option<i64>,
    character_angle: Option<f64>,
    control_codes: Option<NativeBytes<Vec<u8>>>,
    text: NativeTextRun,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum NativeAnnotation {
    GeneralNote {
        id: String,
        source_entity: String,
        form: i64,
        declared_string_count: Option<i64>,
        strings: Vec<NativeTextRun>,
        transformation: Option<String>,
    },
    NewGeneralNote {
        id: String,
        source_entity: String,
        containment_size: [Option<f64>; 2],
        justification: Option<i64>,
        containment_origin: [Option<f64>; 3],
        containment_angle: Option<f64>,
        baseline_origin: [Option<f64>; 3],
        normal_interline_spacing: Option<f64>,
        declared_string_count: Option<i64>,
        strings: Vec<NativeNewTextRun>,
        transformation: Option<String>,
    },
    Leader {
        id: String,
        source_entity: String,
        form: i64,
        declared_segment_count: Option<i64>,
        arrowhead_size: [Option<f64>; 2],
        arrowhead: [Option<f64>; 3],
        segment_tails: Vec<[Option<f64>; 3]>,
        transformation: Option<String>,
    },
    AngularDimension {
        id: String,
        source_entity: String,
        note: Option<String>,
        witnesses: [Option<String>; 2],
        vertex: [Option<f64>; 2],
        radius: Option<f64>,
        leaders: [Option<String>; 2],
        transformation: Option<String>,
    },
    CurveDimension {
        id: String,
        source_entity: String,
        note: Option<String>,
        curves: [Option<String>; 2],
        leaders: [Option<String>; 2],
        witnesses: [Option<String>; 2],
        transformation: Option<String>,
    },
    DiameterDimension {
        id: String,
        source_entity: String,
        note: Option<String>,
        leaders: [Option<String>; 2],
        center: [Option<f64>; 2],
        transformation: Option<String>,
    },
    FlagNote {
        id: String,
        source_entity: String,
        origin: [Option<f64>; 3],
        rotation: Option<f64>,
        note: Option<String>,
        declared_leader_count: Option<i64>,
        leaders: Vec<Option<String>>,
        transformation: Option<String>,
    },
    GeneralLabel {
        id: String,
        source_entity: String,
        note: Option<String>,
        declared_leader_count: Option<i64>,
        leaders: Vec<Option<String>>,
        transformation: Option<String>,
    },
    LinearDimension {
        id: String,
        source_entity: String,
        form: i64,
        note: Option<String>,
        leaders: [Option<String>; 2],
        witnesses: [Option<String>; 2],
        transformation: Option<String>,
    },
    OrdinateDimension {
        id: String,
        source_entity: String,
        form: i64,
        note: Option<String>,
        ordinate: Option<String>,
        supplemental_leader: Option<String>,
        transformation: Option<String>,
    },
    PointDimension {
        id: String,
        source_entity: String,
        note: Option<String>,
        leader: Option<String>,
        enclosure: Option<String>,
        transformation: Option<String>,
    },
    RadiusDimension {
        id: String,
        source_entity: String,
        form: i64,
        note: Option<String>,
        leaders: [Option<String>; 2],
        center: [Option<f64>; 2],
        transformation: Option<String>,
    },
    GeneralSymbol {
        id: String,
        source_entity: String,
        form: i64,
        note: Option<String>,
        declared_geometry_count: Option<i64>,
        geometry: Vec<Option<String>>,
        declared_leader_count: Option<i64>,
        leaders: Vec<Option<String>>,
        transformation: Option<String>,
    },
    SectionedArea {
        id: String,
        source_entity: String,
        form: i64,
        boundary: Option<String>,
        fill_pattern: Option<i64>,
        pattern_anchor: [Option<f64>; 3],
        pattern_spacing: Option<f64>,
        pattern_angle: Option<f64>,
        declared_island_count: Option<i64>,
        islands: Vec<Option<String>>,
        transformation: Option<String>,
    },
}

fn annotation_link_id(sequence: u32) -> String {
    format!("iges:presentation:annotation#D{sequence}")
}

/// Whether the entity is annotation geometry that depends on its owner.
pub(super) fn subordinate_annotation(target: &DirectoryEntry, global_table: GlobalTable) -> bool {
    target.status.is_physically_dependent()
        && target.status.use_flag(global_table) == Some(UseFlag::Annotation)
}

struct Subject<'a> {
    sequence: u32,
    form: i64,
    record: Option<&'a ParameterRecord>,
    primary_end: usize,
    entries: &'a BTreeMap<u32, &'a DirectoryEntry>,
    parameter_resolver: &'a ParameterResolver<'a>,
    v5_null_string_rule: bool,
}

impl Subject<'_> {
    fn id(&self) -> String {
        format!("iges:presentation:annotation#D{}", self.sequence)
    }

    fn source_entity(&self) -> String {
        directory_entity(self.sequence)
    }

    fn counted(&self, list: CountedList, overdeclared: &mut OverdeclaredCounts) -> usize {
        overdeclared.counted(self.sequence, self.record, self.primary_end, list)
    }

    fn text_run(&self, start: usize) -> NativeTextRun {
        let record = self.record;
        let font_code = record.and_then(|record| record.integer(start + 3));
        let text = record.and_then(|record| record.string(start + 11));
        let v5_null_string = self.v5_null_string_rule
            && record.and_then(|record| record.integer(1)) == Some(1)
            && record.and_then(|record| record.integer(start)) == Some(1)
            && text.is_some_and(|value| value == b" ");
        let font_definition = match font_code.filter(|value| *value < 0) {
            Some(value) => self
                .parameter_resolver
                .resolve_type(self.sequence, start + 3, Pointer::Negated(value), 310, &[0])
                .map(|sequence| format!("iges:presentation:text-font#D{sequence}")),
            None => None,
        };
        NativeTextRun {
            declared_character_count: record.and_then(|record| record.integer(start)),
            text: (!v5_null_string)
                .then_some(text)
                .flatten()
                .map(|bytes| NativeBytes::from(bytes.to_vec())),
            box_size: [
                record.and_then(|record| record.number(start + 1)),
                record.and_then(|record| record.number(start + 2)),
            ],
            font_code,
            font_definition,
            slant_angle: record.and_then(|record| record.number(start + 4)),
            rotation_angle: record.and_then(|record| record.number(start + 5)),
            mirror: record.and_then(|record| record.integer(start + 6)),
            vertical: record.and_then(|record| record.integer(start + 7)),
            start: [
                record.and_then(|record| record.number(start + 8)),
                record.and_then(|record| record.number(start + 9)),
                record.and_then(|record| record.number(start + 10)),
            ],
        }
    }

    fn note_link(&self, index: usize) -> Option<String> {
        self.named_target(index, ExpectationLabel::Type212GeneralNote, |target| {
            target.entity_type == 212 && general_note_form_admitted(target.form)
        })
        .map(annotation_link_id)
    }

    fn named_target(
        &self,
        index: usize,
        expected: ExpectationLabel,
        accepts: impl FnOnce(&DirectoryEntry) -> bool,
    ) -> Option<u32> {
        let sequence = self.record.and_then(|record| record.integer(index))?;
        self.parameter_resolver.resolve(
            self.sequence,
            index,
            sequence,
            ReferenceExpectation::Named(expected),
            accepts,
        )
    }

    fn leader_link(&self, index: usize) -> Option<String> {
        self.named_target(index, ExpectationLabel::Type214Form1Through12, is_leader)
            .map(annotation_link_id)
    }

    fn leader_list(
        &self,
        count_index: usize,
        leader_start: usize,
        overdeclared: &mut OverdeclaredCounts,
    ) -> Vec<Option<String>> {
        let count = self.counted(
            CountedList::after(count_index, 1).at(leader_start),
            overdeclared,
        );
        (0..count)
            .map(|offset| self.leader_link(leader_start + offset))
            .collect::<Vec<_>>()
    }

    fn witness_link(&self, index: usize) -> Option<String> {
        let sequence = self.record.and_then(|record| record.integer(index))?;
        self.parameter_resolver
            .resolve_type(self.sequence, index, sequence, 106, &[40])
            .map(directory_entity)
    }

    fn annotation_entity_link(
        &self,
        index: usize,
        global_table: GlobalTable,
        expected: ExpectationLabel,
        accepts: impl FnOnce(&DirectoryEntry) -> bool,
    ) -> Option<String> {
        self.named_target(index, expected, |target| {
            accepts(target) && subordinate_annotation(target, global_table)
        })
        .map(directory_entity)
    }

    fn curve_link(&self, index: usize, global_table: GlobalTable) -> Option<String> {
        let expected = ExpectationLabel::ParameterizedCurve;
        self.annotation_entity_link(index, global_table, expected, parameterized_curve_type)
    }

    fn ordinate_link(&self, index: usize) -> Option<String> {
        self.named_target(index, ExpectationLabel::Type106Form40OrLeader, |target| {
            is_witness_line(target) || is_leader(target)
        })
        .map(|sequence| {
            self.entries
                .get(&sequence)
                .filter(|target| target.entity_type == 214)
                .map_or_else(
                    || directory_entity(sequence),
                    |_| annotation_link_id(sequence),
                )
        })
    }

    fn section_boundary_link(&self, index: usize) -> Option<String> {
        self.named_target(
            index,
            ExpectationLabel::SectionBoundaryEntity,
            section_boundary_type,
        )
        .map(directory_entity)
    }
}

fn general_note(
    subject: &Subject<'_>,
    transformation: Option<String>,
    overdeclared: &mut OverdeclaredCounts,
) -> NativeAnnotation {
    let record = subject.record;
    let count = subject.counted(CountedList::after(1, 12), overdeclared);
    NativeAnnotation::GeneralNote {
        id: subject.id(),
        source_entity: subject.source_entity(),
        form: subject.form,
        declared_string_count: record.and_then(|record| record.integer(1)),
        strings: (0..count)
            .map(|index| subject.text_run(2 + index * 12))
            .collect::<Vec<_>>(),
        transformation,
    }
}

fn new_general_note(
    subject: &Subject<'_>,
    transformation: Option<String>,
    overdeclared: &mut OverdeclaredCounts,
) -> NativeAnnotation {
    let record = subject.record;
    let count = subject.counted(CountedList::after(12, 20), overdeclared);
    NativeAnnotation::NewGeneralNote {
        id: subject.id(),
        source_entity: subject.source_entity(),
        containment_size: [
            record.and_then(|record| record.number(1)),
            record.and_then(|record| record.number(2)),
        ],
        justification: record.and_then(|record| record.integer(3)),
        containment_origin: [
            record.and_then(|record| record.number(4)),
            record.and_then(|record| record.number(5)),
            record.and_then(|record| record.number(6)),
        ],
        containment_angle: record.and_then(|record| record.number(7)),
        baseline_origin: [
            record.and_then(|record| record.number(8)),
            record.and_then(|record| record.number(9)),
            record.and_then(|record| record.number(10)),
        ],
        normal_interline_spacing: record.and_then(|record| record.number(11)),
        declared_string_count: record.and_then(|record| record.integer(12)),
        strings: (0..count)
            .map(|index| {
                let start = 13 + index * 20;
                NativeNewTextRun {
                    fixed_or_variable: record.and_then(|record| record.integer(start)),
                    character_size: [
                        record.and_then(|record| record.number(start + 1)),
                        record.and_then(|record| record.number(start + 2)),
                    ],
                    character_spacing: record.and_then(|record| record.number(start + 3)),
                    line_spacing: record.and_then(|record| record.number(start + 4)),
                    font_style: record.and_then(|record| record.integer(start + 5)),
                    character_angle: record.and_then(|record| record.number(start + 6)),
                    control_codes: record
                        .and_then(|record| record.string(start + 7))
                        .map(|bytes| bytes.to_vec().into()),
                    // A 213 text block is the 212 layout shifted by its
                    // eight-token prefix.
                    text: subject.text_run(start + 8),
                }
            })
            .collect(),
        transformation,
    }
}

fn leader(
    subject: &Subject<'_>,
    transformation: Option<String>,
    overdeclared: &mut OverdeclaredCounts,
) -> NativeAnnotation {
    let record = subject.record;
    let count = subject.counted(CountedList::after(1, 2).at(7), overdeclared);
    let z = record.and_then(|record| record.number(4));
    NativeAnnotation::Leader {
        id: subject.id(),
        source_entity: subject.source_entity(),
        form: subject.form,
        declared_segment_count: record.and_then(|record| record.integer(1)),
        arrowhead_size: [
            record.and_then(|record| record.number(2)),
            record.and_then(|record| record.number(3)),
        ],
        arrowhead: [
            record.and_then(|record| record.number(5)),
            record.and_then(|record| record.number(6)),
            z,
        ],
        segment_tails: (0..count)
            .map(|index| {
                [
                    record.and_then(|record| record.number(7 + index * 2)),
                    record.and_then(|record| record.number(8 + index * 2)),
                    z,
                ]
            })
            .collect::<Vec<_>>(),
        transformation,
    }
}

fn flag_note(
    subject: &Subject<'_>,
    transformation: Option<String>,
    overdeclared: &mut OverdeclaredCounts,
) -> NativeAnnotation {
    let record = subject.record;
    let layout = annotation_layout(208, 0);
    let (count_index, leader_start) = layout.and_then(|layout| layout.leaders).unwrap_or((6, 7));
    let note_index = layout.map_or(5, |layout| layout.note);
    let leaders = subject.leader_list(count_index, leader_start, overdeclared);
    NativeAnnotation::FlagNote {
        id: subject.id(),
        source_entity: subject.source_entity(),
        origin: [
            record.and_then(|record| record.number(1)),
            record.and_then(|record| record.number(2)),
            record.and_then(|record| record.number(3)),
        ],
        rotation: record.and_then(|record| record.number(4)),
        note: subject.note_link(note_index),
        declared_leader_count: record.and_then(|record| record.integer(count_index)),
        leaders,
        transformation,
    }
}

fn general_label(
    subject: &Subject<'_>,
    transformation: Option<String>,
    overdeclared: &mut OverdeclaredCounts,
) -> NativeAnnotation {
    let record = subject.record;
    let layout = annotation_layout(210, 0);
    let (count_index, leader_start) = layout.and_then(|layout| layout.leaders).unwrap_or((2, 3));
    let note_index = layout.map_or(1, |layout| layout.note);
    let leaders = subject.leader_list(count_index, leader_start, overdeclared);
    NativeAnnotation::GeneralLabel {
        id: subject.id(),
        source_entity: subject.source_entity(),
        note: subject.note_link(note_index),
        declared_leader_count: record.and_then(|record| record.integer(count_index)),
        leaders,
        transformation,
    }
}

fn general_symbol(
    subject: &Subject<'_>,
    transformation: Option<String>,
    overdeclared: &mut OverdeclaredCounts,
    global_table: GlobalTable,
) -> NativeAnnotation {
    let record = subject.record;
    let declared_geometry_count = record.and_then(|record| record.integer(2));
    let declared_leader_count_index = declared_geometry_count
        .and_then(|count| usize::try_from(count).ok())
        .and_then(|count| 3_usize.checked_add(count));
    let declared_leader_count = declared_leader_count_index
        .and_then(|index| record.and_then(|record| record.integer(index)));
    let geometry_count = subject.counted(CountedList::after(2, 1), overdeclared);
    let leader_count_index = 3 + geometry_count;
    let leader_count = if declared_leader_count_index == Some(leader_count_index) {
        subject.counted(CountedList::after(leader_count_index, 1), overdeclared)
    } else {
        0
    };
    NativeAnnotation::GeneralSymbol {
        id: subject.id(),
        source_entity: subject.source_entity(),
        form: subject.form,
        note: subject.note_link(1),
        declared_geometry_count,
        geometry: (0..geometry_count)
            .map(|offset| {
                subject.annotation_entity_link(
                    3 + offset,
                    global_table,
                    ExpectationLabel::SubordinateAnnotationGeometry,
                    |_| true,
                )
            })
            .collect::<Vec<_>>(),
        declared_leader_count,
        leaders: (0..leader_count)
            .map(|offset| subject.leader_link(leader_count_index + 1 + offset))
            .collect::<Vec<_>>(),
        transformation,
    }
}

fn sectioned_area(
    subject: &Subject<'_>,
    transformation: Option<String>,
    overdeclared: &mut OverdeclaredCounts,
) -> NativeAnnotation {
    let record = subject.record;
    let island_count = subject.counted(CountedList::after(8, 1).at(9), overdeclared);
    NativeAnnotation::SectionedArea {
        id: subject.id(),
        source_entity: subject.source_entity(),
        form: subject.form,
        boundary: subject.section_boundary_link(1),
        fill_pattern: record.and_then(|record| record.integer(2)),
        pattern_anchor: [
            record.and_then(|record| record.number(3)),
            record.and_then(|record| record.number(4)),
            record.and_then(|record| record.number(5)),
        ],
        pattern_spacing: record.and_then(|record| record.number(6)),
        pattern_angle: record.and_then(|record| record.number(7)),
        declared_island_count: record.and_then(|record| record.integer(8)),
        islands: (0..island_count)
            .map(|offset| subject.section_boundary_link(9 + offset))
            .collect::<Vec<_>>(),
        transformation,
    }
}

pub(super) fn build(
    directory: &[DirectoryEntry],
    indexes: (
        &BTreeMap<u32, &ParameterRecord>,
        &BTreeMap<u32, &DirectoryEntry>,
    ),
    parameter_resolver: &ParameterResolver<'_>,
    clamped_primary_end: &impl Fn(u32, &ParameterRecord) -> usize,
    overdeclared_counts: &mut OverdeclaredCounts,
    global_table: GlobalTable,
) -> Result<Vec<NativeAnnotation>, CodecError> {
    let (by_directory, entries) = indexes;
    collect_native_items(
        directory
            .iter()
            .filter_map(|entry| classify(entry.entity_type, entry.form).map(|kind| (entry, kind))),
        |(entry, kind)| -> Result<NativeAnnotation, CodecError> {
            let record = by_directory.get(&entry.sequence).copied();
            let subject = Subject {
                sequence: entry.sequence,
                form: entry.form,
                record,
                primary_end: record.map_or(0, |record| clamped_primary_end(entry.sequence, record)),
                entries,
                parameter_resolver,
                v5_null_string_rule: global_table == GlobalTable::V5_0
                    && matches!(kind, AnnotationKind::GeneralNote),
            };
            let transformation = (entry.transform > 0)
                .then(|| format!("iges:native:transformation#D{}", entry.transform));
            Ok(match kind {
                AnnotationKind::GeneralNote => {
                    general_note(&subject, transformation, overdeclared_counts)
                }
                AnnotationKind::NewGeneralNote => {
                    new_general_note(&subject, transformation, overdeclared_counts)
                }
                AnnotationKind::Leader => leader(&subject, transformation, overdeclared_counts),
                AnnotationKind::FlagNote => {
                    flag_note(&subject, transformation, overdeclared_counts)
                }
                AnnotationKind::GeneralLabel => {
                    general_label(&subject, transformation, overdeclared_counts)
                }
                AnnotationKind::GeneralSymbol => {
                    general_symbol(&subject, transformation, overdeclared_counts, global_table)
                }
                AnnotationKind::SectionedArea => {
                    sectioned_area(&subject, transformation, overdeclared_counts)
                }
                AnnotationKind::AngularDimension => {
                    let layout = annotation_layout(entry.entity_type, subject.form);
                    let child = |kind: Child, nth: usize| {
                        layout.and_then(|layout| layout.child_at(kind, nth))
                    };
                    let note = layout.and_then(|layout| subject.note_link(layout.note));
                    NativeAnnotation::AngularDimension {
                        id: subject.id(),
                        source_entity: subject.source_entity(),
                        note,
                        witnesses: [
                            child(Child::Witness, 0).and_then(|i| subject.witness_link(i)),
                            child(Child::Witness, 1).and_then(|i| subject.witness_link(i)),
                        ],
                        vertex: [
                            record.and_then(|record| record.number(4)),
                            record.and_then(|record| record.number(5)),
                        ],
                        radius: record.and_then(|record| record.number(6)),
                        leaders: [
                            child(Child::Leader, 0).and_then(|i| subject.leader_link(i)),
                            child(Child::Leader, 1).and_then(|i| subject.leader_link(i)),
                        ],
                        transformation,
                    }
                }
                AnnotationKind::CurveDimension => {
                    let layout = annotation_layout(entry.entity_type, subject.form);
                    let child = |kind: Child, nth: usize| {
                        layout.and_then(|layout| layout.child_at(kind, nth))
                    };
                    let note = layout.and_then(|layout| subject.note_link(layout.note));
                    NativeAnnotation::CurveDimension {
                        id: subject.id(),
                        source_entity: subject.source_entity(),
                        note,
                        curves: [
                            child(Child::Curve, 0)
                                .and_then(|i| subject.curve_link(i, global_table)),
                            child(Child::Curve, 1)
                                .and_then(|i| subject.curve_link(i, global_table)),
                        ],
                        leaders: [
                            child(Child::Leader, 0).and_then(|i| subject.leader_link(i)),
                            child(Child::Leader, 1).and_then(|i| subject.leader_link(i)),
                        ],
                        witnesses: [
                            child(Child::Witness, 0).and_then(|i| subject.witness_link(i)),
                            child(Child::Witness, 1).and_then(|i| subject.witness_link(i)),
                        ],
                        transformation,
                    }
                }
                AnnotationKind::DiameterDimension => {
                    let layout = annotation_layout(entry.entity_type, subject.form);
                    let child = |kind: Child, nth: usize| {
                        layout.and_then(|layout| layout.child_at(kind, nth))
                    };
                    let note = layout.and_then(|layout| subject.note_link(layout.note));
                    NativeAnnotation::DiameterDimension {
                        id: subject.id(),
                        source_entity: subject.source_entity(),
                        note,
                        leaders: [
                            child(Child::Leader, 0).and_then(|i| subject.leader_link(i)),
                            child(Child::Leader, 1).and_then(|i| subject.leader_link(i)),
                        ],
                        center: [
                            record.and_then(|record| record.number(4)),
                            record.and_then(|record| record.number(5)),
                        ],
                        transformation,
                    }
                }
                AnnotationKind::LinearDimension => {
                    let layout = annotation_layout(entry.entity_type, subject.form);
                    let child = |kind: Child, nth: usize| {
                        layout.and_then(|layout| layout.child_at(kind, nth))
                    };
                    let note = layout.and_then(|layout| subject.note_link(layout.note));
                    NativeAnnotation::LinearDimension {
                        id: subject.id(),
                        source_entity: subject.source_entity(),
                        form: subject.form,
                        note,
                        leaders: [
                            child(Child::Leader, 0).and_then(|i| subject.leader_link(i)),
                            child(Child::Leader, 1).and_then(|i| subject.leader_link(i)),
                        ],
                        witnesses: [
                            child(Child::Witness, 0).and_then(|i| subject.witness_link(i)),
                            child(Child::Witness, 1).and_then(|i| subject.witness_link(i)),
                        ],
                        transformation,
                    }
                }
                AnnotationKind::OrdinateDimension => {
                    let layout = annotation_layout(entry.entity_type, subject.form);
                    let child = |kind: Child, nth: usize| {
                        layout.and_then(|layout| layout.child_at(kind, nth))
                    };
                    let note = layout.and_then(|layout| subject.note_link(layout.note));
                    NativeAnnotation::OrdinateDimension {
                        id: subject.id(),
                        source_entity: subject.source_entity(),
                        form: subject.form,
                        note,
                        ordinate: child(Child::Ordinate, 0)
                            .or_else(|| child(Child::Witness, 0))
                            .and_then(|i| subject.ordinate_link(i)),
                        supplemental_leader: child(Child::Leader, 0)
                            .and_then(|i| subject.leader_link(i)),
                        transformation,
                    }
                }
                AnnotationKind::PointDimension => {
                    let layout = annotation_layout(entry.entity_type, subject.form);
                    let child = |kind: Child, nth: usize| {
                        layout.and_then(|layout| layout.child_at(kind, nth))
                    };
                    let note = layout.and_then(|layout| subject.note_link(layout.note));
                    NativeAnnotation::PointDimension {
                        id: subject.id(),
                        source_entity: subject.source_entity(),
                        note,
                        leader: child(Child::Leader, 0).and_then(|i| subject.leader_link(i)),
                        enclosure: child(Child::Enclosure, 0).and_then(|i| {
                            subject.annotation_entity_link(
                                i,
                                global_table,
                                ExpectationLabel::PointDimensionEnclosure,
                                |target| {
                                    dimension_enclosure_type_allowed(
                                        target.entity_type,
                                        target.form,
                                        global_table,
                                    )
                                },
                            )
                        }),
                        transformation,
                    }
                }
                AnnotationKind::RadiusDimension => {
                    let layout = annotation_layout(entry.entity_type, subject.form);
                    let child = |kind: Child, nth: usize| {
                        layout.and_then(|layout| layout.child_at(kind, nth))
                    };
                    let note = layout.and_then(|layout| subject.note_link(layout.note));
                    NativeAnnotation::RadiusDimension {
                        id: subject.id(),
                        source_entity: subject.source_entity(),
                        form: subject.form,
                        note,
                        leaders: [
                            child(Child::Leader, 0).and_then(|i| subject.leader_link(i)),
                            child(Child::CenterLeader, 0).and_then(|i| subject.leader_link(i)),
                        ],
                        center: [
                            record.and_then(|record| record.number(3)),
                            record.and_then(|record| record.number(4)),
                        ],
                        transformation,
                    }
                }
            })
        },
    )
}
