// SPDX-License-Identifier: Apache-2.0

//! Native retention of annotation records: the arena types, the text-run
//! builder, and the pass that fills the `annotations` arena while recording
//! counted-tail verdicts.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::native::bytes::NativeBytes;

use super::{
    collect_native_items, directory_entity, field_at, resolve_named, stride_at, OverdeclaredCounts,
};

use crate::directory::{DirectoryEntry, UseFlag};
use crate::entities::annotation::{
    annotation_layout, classify, dimension_enclosure_type_allowed, is_leader,
    is_v5_general_note_null_string, is_witness_line, parameterized_curve_type,
    section_boundary_type, AnnotationKind, Child,
};
use crate::global::GlobalTable;
use crate::graph::expectation::ExpectationLabel;
use crate::graph::{ParameterResolver, Pointer};
use crate::parameter::{two_list_counts, CountedList, ParameterRecord};
use crate::profile::general_note_type;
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
    entries: &'a crate::directory::SeqIndex<&'a DirectoryEntry>,
    parameter_resolver: &'a ParameterResolver<'a>,
    general_note_global: Option<GlobalTable>,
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
        let font_index = field_at(start, 3);
        let font_code = font_index
            .zip(record)
            .and_then(|(index, record)| record.integer(index));
        let text = field_at(start, 11)
            .zip(record)
            .and_then(|(index, record)| record.string(index));
        let v5_null_string = self.general_note_global.zip(record).zip(text).is_some_and(
            |((global_table, record), value)| {
                is_v5_general_note_null_string(record, start, value, global_table)
            },
        );
        let font_definition = match font_index.zip(font_code.filter(|value| *value < 0)) {
            Some((index, value)) => self
                .parameter_resolver
                .resolve_type(self.sequence, index, Pointer::Negated(value), 310, &[0])
                .map(|sequence| format!("iges:presentation:text-font#D{sequence}")),
            None => None,
        };
        let integer = |offset| {
            field_at(start, offset)
                .zip(record)
                .and_then(|(index, record)| record.integer(index))
        };
        let number = |offset| {
            field_at(start, offset)
                .zip(record)
                .and_then(|(index, record)| record.number(index))
        };
        NativeTextRun {
            declared_character_count: record.and_then(|record| record.integer(start)),
            text: (!v5_null_string)
                .then_some(text)
                .flatten()
                .map(|bytes| NativeBytes::from(bytes.to_vec())),
            box_size: [number(1), number(2)],
            font_code,
            font_definition,
            slant_angle: number(4),
            rotation_angle: number(5),
            mirror: integer(6),
            vertical: integer(7),
            start: [number(8), number(9), number(10)],
        }
    }

    fn note_link(&self, index: usize) -> Option<String> {
        self.named_target(index, ExpectationLabel::Type212GeneralNote, |target| {
            general_note_type(target.entity_type, target.form)
        })
        .map(annotation_link_id)
    }

    fn named_target(
        &self,
        index: usize,
        expected: ExpectationLabel,
        accepts: impl FnOnce(&DirectoryEntry) -> bool,
    ) -> Option<u32> {
        resolve_named(
            self.parameter_resolver,
            self.sequence,
            index,
            self.record.and_then(|record| record.integer(index)),
            expected,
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
            .map(|offset| field_at(leader_start, offset).and_then(|index| self.leader_link(index)))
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
                .get(sequence)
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
) -> Result<NativeAnnotation, CodecError> {
    let record = subject.record;
    let count = subject.counted(CountedList::after(1, 12), overdeclared);
    Ok(NativeAnnotation::GeneralNote {
        id: subject.id(),
        source_entity: subject.source_entity(),
        form: subject.form,
        declared_string_count: record.and_then(|record| record.integer(1)),
        strings: (0..count)
            .map(|index| {
                let start = stride_at(2_usize, index, 12_usize)
                    .ok_or_else(|| CodecError::malformed("IGES general note index overflow"))?;
                Ok(subject.text_run(start))
            })
            .collect::<Result<Vec<_>, CodecError>>()?,
        transformation,
    })
}

fn new_general_note(
    subject: &Subject<'_>,
    transformation: Option<String>,
    overdeclared: &mut OverdeclaredCounts,
) -> Result<NativeAnnotation, CodecError> {
    let record = subject.record;
    let count = subject.counted(CountedList::after(12, 20), overdeclared);
    Ok(NativeAnnotation::NewGeneralNote {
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
                let start = stride_at(13_usize, index, 20_usize)
                    .ok_or_else(|| CodecError::malformed("IGES new general note index overflow"))?;
                let integer = |offset| {
                    field_at(start, offset)
                        .zip(record)
                        .and_then(|(index, record)| record.integer(index))
                };
                let number = |offset| {
                    field_at(start, offset)
                        .zip(record)
                        .and_then(|(index, record)| record.number(index))
                };
                let text_start = field_at(start, 8).ok_or_else(|| {
                    CodecError::malformed("IGES new general note text index overflow")
                })?;
                Ok(NativeNewTextRun {
                    fixed_or_variable: record.and_then(|record| record.integer(start)),
                    character_size: [number(1), number(2)],
                    character_spacing: number(3),
                    line_spacing: number(4),
                    font_style: integer(5),
                    character_angle: number(6),
                    control_codes: field_at(start, 7)
                        .zip(record)
                        .and_then(|(index, record)| record.string(index))
                        .map(|bytes| bytes.to_vec().into()),
                    // A 213 text block is the 212 layout shifted by its
                    // eight-token prefix.
                    text: subject.text_run(text_start),
                })
            })
            .collect::<Result<Vec<_>, CodecError>>()?,
        transformation,
    })
}

fn leader(
    subject: &Subject<'_>,
    transformation: Option<String>,
    overdeclared: &mut OverdeclaredCounts,
) -> Result<NativeAnnotation, CodecError> {
    let record = subject.record;
    let count = subject.counted(CountedList::after(1, 2).at(7), overdeclared);
    let z = record.and_then(|record| record.number(4));
    Ok(NativeAnnotation::Leader {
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
                let x_index = stride_at(7_usize, index, 2_usize)
                    .ok_or_else(|| CodecError::malformed("IGES leader segment index overflow"))?;
                let y_index = field_at(x_index, 1)
                    .ok_or_else(|| CodecError::malformed("IGES leader segment index overflow"))?;
                Ok([
                    record.and_then(|record| record.number(x_index)),
                    record.and_then(|record| record.number(y_index)),
                    z,
                ])
            })
            .collect::<Result<Vec<_>, CodecError>>()?,
        transformation,
    })
}

fn flag_note(
    subject: &Subject<'_>,
    transformation: Option<String>,
    overdeclared: &mut OverdeclaredCounts,
) -> Result<NativeAnnotation, CodecError> {
    let record = subject.record;
    let layout = annotation_layout(208, 0)
        .ok_or_else(|| CodecError::Malformed("Type 208 Form 0 has no annotation layout".into()))?;
    let (count_index, leader_start) = layout
        .leaders
        .ok_or_else(|| CodecError::Malformed("Type 208 Form 0 has no leader list".into()))?;
    let note_index = layout.note;
    let leaders = subject.leader_list(count_index, leader_start, overdeclared);
    Ok(NativeAnnotation::FlagNote {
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
    })
}

fn general_label(
    subject: &Subject<'_>,
    transformation: Option<String>,
    overdeclared: &mut OverdeclaredCounts,
) -> Result<NativeAnnotation, CodecError> {
    let record = subject.record;
    let layout = annotation_layout(210, 0)
        .ok_or_else(|| CodecError::Malformed("Type 210 Form 0 has no annotation layout".into()))?;
    let (count_index, leader_start) = layout
        .leaders
        .ok_or_else(|| CodecError::Malformed("Type 210 Form 0 has no leader list".into()))?;
    let note_index = layout.note;
    let leaders = subject.leader_list(count_index, leader_start, overdeclared);
    Ok(NativeAnnotation::GeneralLabel {
        id: subject.id(),
        source_entity: subject.source_entity(),
        note: subject.note_link(note_index),
        declared_leader_count: record.and_then(|record| record.integer(count_index)),
        leaders,
        transformation,
    })
}

fn general_symbol(
    subject: &Subject<'_>,
    transformation: Option<String>,
    overdeclared: &mut OverdeclaredCounts,
    global_table: GlobalTable,
) -> Result<NativeAnnotation, CodecError> {
    let record = subject.record;
    let declared_geometry_count = record.and_then(|record| record.integer(2));
    let declared_leader_count_index = declared_geometry_count
        .and_then(|count| usize::try_from(count).ok())
        .and_then(|count| 3_usize.checked_add(count));
    let declared_leader_count = declared_leader_count_index
        .and_then(|index| record.and_then(|record| record.integer(index)));
    let counts = record.and_then(|record| {
        let mut on_short = overdeclared.charge_short(subject.sequence);
        two_list_counts(
            record,
            2,
            false,
            0,
            false,
            subject.primary_end,
            &mut on_short,
        )
    });
    let geometry_count = counts.map_or(0, |(first, _, _, _)| first);
    let (leader_count_index, leader_count) = match counts {
        Some((_, index, Some(second), _)) => (Some(index), second),
        _ => (None, 0),
    };
    let note_index = annotation_layout(228, subject.form)
        .ok_or_else(|| CodecError::Malformed("Type 228 has no annotation layout".into()))?
        .note;
    Ok(NativeAnnotation::GeneralSymbol {
        id: subject.id(),
        source_entity: subject.source_entity(),
        form: subject.form,
        note: subject.note_link(note_index),
        declared_geometry_count,
        geometry: (0..geometry_count)
            .map(|offset| {
                field_at(3_usize, offset).and_then(|index| {
                    subject.annotation_entity_link(
                        index,
                        global_table,
                        ExpectationLabel::SubordinateAnnotationGeometry,
                        |_| true,
                    )
                })
            })
            .collect::<Vec<_>>(),
        declared_leader_count,
        leaders: if let Some(index) = leader_count_index {
            (0..leader_count)
                .map(|offset| {
                    field_at(index, 1)
                        .and_then(|start| field_at(start, offset))
                        .and_then(|leader_index| subject.leader_link(leader_index))
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        },
        transformation,
    })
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
            .map(|offset| {
                field_at(9_usize, offset).and_then(|index| subject.section_boundary_link(index))
            })
            .collect::<Vec<_>>(),
        transformation,
    }
}

pub(super) fn build(
    directory: &[DirectoryEntry],
    indexes: (
        &BTreeMap<u32, &ParameterRecord>,
        &crate::directory::SeqIndex<&DirectoryEntry>,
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
                general_note_global: matches!(kind, AnnotationKind::GeneralNote)
                    .then_some(global_table),
            };
            let transformation = (entry.transform > 0)
                .then(|| format!("iges:native:transformation#D{}", entry.transform));
            Ok(match kind {
                AnnotationKind::GeneralNote => {
                    general_note(&subject, transformation, overdeclared_counts)?
                }
                AnnotationKind::NewGeneralNote => {
                    new_general_note(&subject, transformation, overdeclared_counts)?
                }
                AnnotationKind::Leader => leader(&subject, transformation, overdeclared_counts)?,
                AnnotationKind::FlagNote => {
                    flag_note(&subject, transformation, overdeclared_counts)?
                }
                AnnotationKind::GeneralLabel => {
                    general_label(&subject, transformation, overdeclared_counts)?
                }
                AnnotationKind::GeneralSymbol => {
                    general_symbol(&subject, transformation, overdeclared_counts, global_table)?
                }
                AnnotationKind::SectionedArea => {
                    sectioned_area(&subject, transformation, overdeclared_counts)
                }
                AnnotationKind::AngularDimension
                | AnnotationKind::CurveDimension
                | AnnotationKind::DiameterDimension
                | AnnotationKind::LinearDimension
                | AnnotationKind::OrdinateDimension
                | AnnotationKind::PointDimension
                | AnnotationKind::RadiusDimension => {
                    let layout = annotation_layout(entry.entity_type, subject.form);
                    let child = |kind: Child, nth: usize| {
                        layout.and_then(|layout| layout.child_at(kind, nth))
                    };
                    let note = layout.and_then(|layout| subject.note_link(layout.note));
                    let id = subject.id();
                    let source_entity = subject.source_entity();
                    let leader =
                        |nth| child(Child::Leader, nth).and_then(|i| subject.leader_link(i));
                    let witness =
                        |nth| child(Child::Witness, nth).and_then(|i| subject.witness_link(i));
                    match kind {
                        AnnotationKind::AngularDimension => NativeAnnotation::AngularDimension {
                            id,
                            source_entity,
                            note,
                            witnesses: [witness(0), witness(1)],
                            vertex: [
                                record.and_then(|record| record.number(4)),
                                record.and_then(|record| record.number(5)),
                            ],
                            radius: record.and_then(|record| record.number(6)),
                            leaders: [leader(0), leader(1)],
                            transformation,
                        },
                        AnnotationKind::CurveDimension => NativeAnnotation::CurveDimension {
                            id,
                            source_entity,
                            note,
                            curves: [
                                child(Child::Curve, 0)
                                    .and_then(|i| subject.curve_link(i, global_table)),
                                child(Child::Curve, 1)
                                    .and_then(|i| subject.curve_link(i, global_table)),
                            ],
                            leaders: [leader(0), leader(1)],
                            witnesses: [witness(0), witness(1)],
                            transformation,
                        },
                        AnnotationKind::DiameterDimension => NativeAnnotation::DiameterDimension {
                            id,
                            source_entity,
                            note,
                            leaders: [leader(0), leader(1)],
                            center: [
                                record.and_then(|record| record.number(4)),
                                record.and_then(|record| record.number(5)),
                            ],
                            transformation,
                        },
                        AnnotationKind::LinearDimension => NativeAnnotation::LinearDimension {
                            id,
                            source_entity,
                            form: subject.form,
                            note,
                            leaders: [leader(0), leader(1)],
                            witnesses: [witness(0), witness(1)],
                            transformation,
                        },
                        AnnotationKind::OrdinateDimension => NativeAnnotation::OrdinateDimension {
                            id,
                            source_entity,
                            form: subject.form,
                            note,
                            ordinate: child(Child::Ordinate, 0)
                                .or_else(|| child(Child::Witness, 0))
                                .and_then(|i| subject.ordinate_link(i)),
                            supplemental_leader: leader(0),
                            transformation,
                        },
                        AnnotationKind::PointDimension => NativeAnnotation::PointDimension {
                            id,
                            source_entity,
                            note,
                            leader: leader(0),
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
                        },
                        AnnotationKind::RadiusDimension => NativeAnnotation::RadiusDimension {
                            id,
                            source_entity,
                            form: subject.form,
                            note,
                            leaders: [
                                leader(0),
                                child(Child::CenterLeader, 0).and_then(|i| {
                                    if matches!(global_table, GlobalTable::V4_0) {
                                        subject.leader_link(i)
                                    } else {
                                        let sequence =
                                            subject.record.and_then(|record| record.integer(i))?;
                                        subject
                                            .parameter_resolver
                                            .resolve_type(subject.sequence, i, sequence, 214, &[4])
                                            .map(annotation_link_id)
                                    }
                                }),
                            ],
                            center: [
                                record.and_then(|record| record.number(3)),
                                record.and_then(|record| record.number(4)),
                            ],
                            transformation,
                        },
                        other => {
                            return Err(CodecError::Malformed(format!(
                                "unexpected annotation kind: {other:?}"
                            )))
                        }
                    }
                }
            })
        },
    )
}
