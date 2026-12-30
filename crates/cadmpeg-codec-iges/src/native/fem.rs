// SPDX-License-Identifier: Apache-2.0
//! Typed native records for the IGES finite-element entity family.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::native::bytes::NativeBytes;

use super::{directory_entity, field_at, stride_at, OverdeclaredCounts};

use crate::directory::DirectoryEntry;
use crate::graph::expectation::{ExpectationLabel, ReferenceExpectation};
use crate::graph::ParameterResolver;
use crate::parameter::{CountedList, OverdeclaredCount, ParameterRecord};
use crate::profile::general_note_form_admitted;
use cadmpeg_core::CodecError;
use serde::Serialize;
use std::collections::BTreeMap;

const FEM_RESULT_FORM_MAX: i64 = 34;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(in crate::native) struct NativeFemNodeSample {
    identifier: Option<i64>,
    node: Option<String>,
    translations: Vec<[Option<f64>; 3]>,
    rotations: Vec<[Option<f64>; 3]>,
    values: Vec<Option<f64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(in crate::native) struct NativeFemElementSample {
    identifier: Option<i64>,
    element: Option<String>,
    topology_type: Option<i64>,
    layers: Option<i64>,
    data_layer_flag: Option<i64>,
    report_locations: Vec<Option<i64>>,
    declared_value_count: Option<i64>,
    values: Vec<Option<f64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(in crate::native) enum NativeFemEntity {
    Node {
        id: String,
        source_entity: String,
        form: i64,
        node_number: Option<i64>,
        coordinates: [Option<f64>; 3],
        definition_transformation: Option<String>,
        displacement_transformation: Option<String>,
    },
    FiniteElement {
        id: String,
        source_entity: String,
        form: i64,
        element_number: Option<i64>,
        topology_type: Option<i64>,
        declared_node_count: Option<i64>,
        nodes: Vec<Option<String>>,
        element_type: Option<NativeBytes<Vec<u8>>>,
    },
    NodalDisplacementRotation {
        id: String,
        source_entity: String,
        form: i64,
        declared_case_count: Option<i64>,
        case_descriptions: Vec<Option<String>>,
        declared_node_count: Option<i64>,
        nodes: Vec<NativeFemNodeSample>,
    },
    NodalResults {
        id: String,
        source_entity: String,
        form: i64,
        analysis_case_number: Option<i64>,
        analysis_note: Option<String>,
        subcase_number: Option<i64>,
        time: Option<f64>,
        declared_value_count: Option<i64>,
        expected_value_count: Option<i64>,
        declared_node_count: Option<i64>,
        nodes: Vec<NativeFemNodeSample>,
    },
    ElementResults {
        id: String,
        source_entity: String,
        form: i64,
        analysis_case_number: Option<i64>,
        analysis_note: Option<String>,
        subcase_number: Option<i64>,
        time: Option<f64>,
        declared_value_count: Option<i64>,
        expected_value_count: Option<i64>,
        result_report_flag: Option<i64>,
        declared_element_count: Option<i64>,
        elements: Vec<NativeFemElementSample>,
    },
    NodalLoadConstraint {
        id: String,
        source_entity: String,
        form: i64,
        declared_case_count: Option<i64>,
        load_constraint_type: Option<i64>,
        node: Option<String>,
        case_references: Vec<Option<String>>,
    },
}

pub(super) fn build(
    directory: &[DirectoryEntry],
    records: &BTreeMap<u32, &ParameterRecord>,
    resolver: &ParameterResolver<'_>,
    overdeclared: &mut OverdeclaredCounts,
) -> Result<Vec<NativeFemEntity>, CodecError> {
    let mut result = Vec::new();
    for entry in directory.iter().filter(|entry| is_fem(entry)) {
        let record = records.get(&entry.sequence).copied();
        let native = match entry.entity_type {
            134 => node(entry, record, resolver),
            136 => finite_element(entry, record, resolver, overdeclared),
            138 => nodal_displacement_rotation(entry, record, resolver, overdeclared)?,
            146 => nodal_results(entry, record, resolver, overdeclared)?,
            148 => element_results(entry, record, resolver, overdeclared)?,
            418 => nodal_load_constraint(entry, record, resolver, overdeclared)?,
            _ => continue,
        };
        result.push(native);
    }
    Ok(result)
}

fn is_fem(entry: &DirectoryEntry) -> bool {
    matches!((entry.entity_type, entry.form), (134 | 136 | 138 | 418, 0))
        || (matches!(entry.entity_type, 146 | 148)
            && (0..=FEM_RESULT_FORM_MAX).contains(&entry.form))
}

fn record_integer(record: Option<&ParameterRecord>, index: usize) -> Option<i64> {
    record.and_then(|record| record.integer(index))
}

fn record_number(record: Option<&ParameterRecord>, index: usize) -> Option<f64> {
    record.and_then(|record| record.number(index))
}

fn record_string(record: Option<&ParameterRecord>, index: usize) -> Option<NativeBytes<Vec<u8>>> {
    record
        .and_then(|record| record.string(index))
        .map(|bytes| NativeBytes::from(bytes.to_vec()))
}

fn record_has_token(record: Option<&ParameterRecord>, index: usize) -> bool {
    record.is_some_and(|record| record.token(index).is_some())
}

fn entity_id(kind: &str, sequence: u32) -> String {
    format!("iges:fem:{kind}#D{sequence}")
}

fn resolved_id(resolved: Option<u32>) -> Option<String> {
    resolved.map(directory_entity)
}

fn resolve_type(
    resolver: &ParameterResolver<'_>,
    source: u32,
    index: usize,
    raw_pointer: Option<i64>,
    entity_type: i64,
    forms: &[i64],
) -> Option<String> {
    let raw_pointer = raw_pointer?;
    resolved_id(resolver.resolve_type(source, index, raw_pointer, entity_type, forms))
}

fn resolve_named(
    resolver: &ParameterResolver<'_>,
    source: u32,
    index: usize,
    raw_pointer: Option<i64>,
    label: ExpectationLabel,
    accepts: impl FnOnce(&DirectoryEntry) -> bool,
) -> Option<String> {
    let raw_pointer = raw_pointer?;
    resolved_id(resolver.resolve(
        source,
        index,
        raw_pointer,
        ReferenceExpectation::Named(label),
        accepts,
    ))
}

fn resolve_note(
    resolver: &ParameterResolver<'_>,
    source: u32,
    index: usize,
    raw_pointer: Option<i64>,
) -> Option<String> {
    resolve_named(
        resolver,
        source,
        index,
        raw_pointer,
        ExpectationLabel::Type212GeneralNote,
        |target| target.entity_type == 212 && general_note_form_admitted(target.form),
    )
}

fn resolve_transformation(
    resolver: &ParameterResolver<'_>,
    source: u32,
    index: usize,
    raw_pointer: i64,
) -> Option<String> {
    resolve_named(
        resolver,
        source,
        index,
        Some(raw_pointer),
        ExpectationLabel::Type124Transformation,
        |target| target.entity_type == 124,
    )
}

fn node(
    entry: &DirectoryEntry,
    record: Option<&ParameterRecord>,
    resolver: &ParameterResolver<'_>,
) -> NativeFemEntity {
    let sequence = entry.sequence;
    NativeFemEntity::Node {
        id: entity_id("node", sequence),
        source_entity: directory_entity(sequence),
        form: entry.form,
        node_number: entry.subscript,
        coordinates: [
            record_number(record, 1),
            record_number(record, 2),
            record_number(record, 3),
        ],
        definition_transformation: resolve_transformation(resolver, sequence, 7, entry.transform),
        displacement_transformation: resolve_type(
            resolver,
            sequence,
            4,
            record_integer(record, 4),
            124,
            &[10, 11, 12],
        ),
    }
}

fn finite_element(
    entry: &DirectoryEntry,
    record: Option<&ParameterRecord>,
    resolver: &ParameterResolver<'_>,
    overdeclared: &mut OverdeclaredCounts,
) -> NativeFemEntity {
    let sequence = entry.sequence;
    let declared_node_count = record_integer(record, 2);
    let count = record
        .and_then(|record| {
            let parameter_end = record.parameter_end();
            let available = parameter_end.checked_sub(3)?;
            let has_element_type = available > 0
                && parameter_end
                    .checked_sub(1)
                    .is_some_and(|index| record.string(index).is_some());
            let present = available.checked_sub(usize::from(has_element_type))?;
            let declared = usize::try_from(record.integer(2)?).ok();
            overdeclared.within(sequence, declared, present)
        })
        .filter(|count| {
            count
                .checked_add(3)
                .is_some_and(|index| record_has_token(record, index))
        });
    let nodes = if let Some(count) = count {
        (0..count)
            .map(|offset| {
                field_at(3_usize, offset).and_then(|index| {
                    resolve_type(
                        resolver,
                        sequence,
                        index,
                        record_integer(record, index),
                        134,
                        &[0],
                    )
                })
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let element_type = count
        .and_then(|count| field_at(3_usize, count))
        .and_then(|index| record_string(record, index));
    NativeFemEntity::FiniteElement {
        id: entity_id("element", sequence),
        source_entity: directory_entity(sequence),
        form: entry.form,
        element_number: entry.subscript,
        topology_type: record_integer(record, 1),
        declared_node_count,
        nodes,
        element_type,
    }
}

fn nodal_displacement_layout(
    sequence: u32,
    record: Option<&ParameterRecord>,
    overdeclared: &mut OverdeclaredCounts,
) -> Option<(usize, usize, usize, usize)> {
    let record = record?;
    let end = record.parameter_end();
    let case_count = overdeclared.held(
        sequence,
        Some(record),
        end,
        CountedList::after(1, 1).whole(),
    )?;
    let mut cursor = record.cursor_within(2, end);
    cursor.skip(case_count)?;
    let node_count_index = cursor.pos();
    let stride = case_count.checked_mul(6)?.checked_add(2)?;
    let node_count = overdeclared.held(
        sequence,
        Some(record),
        end,
        CountedList::after(node_count_index, stride).whole(),
    )?;
    let start = node_count_index.checked_add(1)?;
    Some((case_count, node_count, start, stride))
}

fn nodal_displacement_rotation(
    entry: &DirectoryEntry,
    record: Option<&ParameterRecord>,
    resolver: &ParameterResolver<'_>,
    overdeclared: &mut OverdeclaredCounts,
) -> Result<NativeFemEntity, CodecError> {
    let sequence = entry.sequence;
    let declared_case_count = record_integer(record, 1);
    let declared_node_count = record.and_then(|record| {
        let case_count = usize::try_from(record.integer(1)?).ok()?;
        let index = field_at(2_usize, case_count)?;
        record.integer(index)
    });
    let layout = nodal_displacement_layout(sequence, record, overdeclared);
    let case_descriptions = if let Some((case_count, _, _, _)) = layout {
        (0..case_count)
            .map(|offset| {
                field_at(2_usize, offset).and_then(|index| {
                    resolve_note(resolver, sequence, index, record_integer(record, index))
                })
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let nodes = if let Some((case_count, node_count, start, stride)) = layout {
        (0..node_count)
            .map(|node_offset| -> Result<NativeFemNodeSample, CodecError> {
                let base = stride_at(start, node_offset, stride).ok_or_else(|| {
                    CodecError::malformed("IGES nodal displacement node index overflow")
                })?;
                let node_index = field_at(base, 1).ok_or_else(|| {
                    CodecError::malformed("IGES nodal displacement node index overflow")
                })?;
                let values_base = field_at(base, 2).ok_or_else(|| {
                    CodecError::malformed("IGES nodal displacement values index overflow")
                })?;
                let identifier = record_integer(record, base);
                let node = resolve_type(
                    resolver,
                    sequence,
                    node_index,
                    record_integer(record, node_index),
                    134,
                    &[0],
                );
                let mut translations = Vec::new();
                let mut rotations = Vec::new();
                for case in 0..case_count {
                    let values = stride_at(values_base, case, 6_usize).ok_or_else(|| {
                        CodecError::malformed("IGES nodal displacement case index overflow")
                    })?;
                    let number =
                        |offset| field_at(values, offset).and_then(|i| record_number(record, i));
                    translations.push([record_number(record, values), number(1), number(2)]);
                    rotations.push([number(3), number(4), number(5)]);
                }
                Ok(NativeFemNodeSample {
                    identifier,
                    node,
                    translations,
                    rotations,
                    values: Vec::new(),
                })
            })
            .collect::<Result<Vec<_>, CodecError>>()?
    } else {
        Vec::new()
    };
    Ok(NativeFemEntity::NodalDisplacementRotation {
        id: entity_id("nodal-displacement-rotation", sequence),
        source_entity: directory_entity(sequence),
        form: entry.form,
        declared_case_count,
        case_descriptions,
        declared_node_count,
        nodes,
    })
}

fn result_value_count(form: i64) -> Option<i64> {
    match form {
        0 => None,
        1 | 2 | 10 | 11 | 13 | 14 | 16 => Some(1),
        3 | 5 | 6 | 7 | 8 | 9 | 12 | 15 | 17..=22 => Some(3),
        4 | 23..=28 => Some(6),
        29..=34 => Some(9),
        _ => None,
    }
}

fn nodal_results(
    entry: &DirectoryEntry,
    record: Option<&ParameterRecord>,
    resolver: &ParameterResolver<'_>,
    overdeclared: &mut OverdeclaredCounts,
) -> Result<NativeFemEntity, CodecError> {
    let sequence = entry.sequence;
    let declared_value_count = record_integer(record, 4);
    let declared_node_count = record_integer(record, 5);
    let layout = declared_value_count
        .and_then(|value| usize::try_from(value).ok())
        .and_then(|value_count| {
            let stride = value_count.checked_add(2)?;
            let end = record?.parameter_end();
            let node_count =
                overdeclared.held(sequence, record, end, CountedList::after(5, stride).whole())?;
            Some((value_count, node_count, 6usize, stride))
        });
    let nodes = if let Some((value_count, node_count, start, stride)) = layout {
        (0..node_count)
            .map(|offset| -> Result<NativeFemNodeSample, CodecError> {
                let base = stride_at(start, offset, stride)
                    .ok_or_else(|| CodecError::malformed("IGES nodal results index overflow"))?;
                let node_index = field_at(base, 1)
                    .ok_or_else(|| CodecError::malformed("IGES nodal results index overflow"))?;
                let values_base = field_at(base, 2)
                    .ok_or_else(|| CodecError::malformed("IGES nodal results index overflow"))?;
                Ok(NativeFemNodeSample {
                    identifier: record_integer(record, base),
                    node: resolve_type(
                        resolver,
                        sequence,
                        node_index,
                        record_integer(record, node_index),
                        134,
                        &[0],
                    ),
                    translations: Vec::new(),
                    rotations: Vec::new(),
                    values: (0..value_count)
                        .map(|value| {
                            field_at(values_base, value)
                                .and_then(|index| record_number(record, index))
                        })
                        .collect(),
                })
            })
            .collect::<Result<Vec<_>, CodecError>>()?
    } else {
        Vec::new()
    };
    Ok(NativeFemEntity::NodalResults {
        id: entity_id("nodal-results", sequence),
        source_entity: directory_entity(sequence),
        form: entry.form,
        analysis_case_number: entry.subscript,
        analysis_note: resolve_note(resolver, sequence, 1, record_integer(record, 1)),
        subcase_number: record_integer(record, 2),
        time: record_number(record, 3),
        declared_value_count,
        expected_value_count: result_value_count(entry.form),
        declared_node_count,
        nodes,
    })
}

enum ElementItemStop {
    Truncated,
    Unreadable,
}

fn item_count(
    record: &ParameterRecord,
    cursor: &mut crate::parameter::TokenCursor<'_>,
) -> Result<usize, ElementItemStop> {
    if cursor.pos() >= record.parameter_end() {
        return Err(ElementItemStop::Truncated);
    }
    cursor.count().ok_or(ElementItemStop::Unreadable)
}

fn element_results_layout(
    sequence: u32,
    record: Option<&ParameterRecord>,
    overdeclared: &mut OverdeclaredCounts,
) -> Option<(usize, usize, usize)> {
    let record = record?;
    let end = record.parameter_end();
    let value_count = usize::try_from(record.integer(4)?).ok()?;
    let element_count = usize::try_from(record.integer(6)?).ok()?;
    let mut cursor = 7usize;
    for completed in 0..element_count {
        match element_result_item_layout(record, cursor) {
            Ok((_, _, _, _, next)) => cursor = next,
            Err(ElementItemStop::Truncated) => {
                overdeclared.charge(
                    sequence,
                    OverdeclaredCount {
                        declared: element_count,
                        present: completed,
                    },
                );
                return None;
            }
            Err(ElementItemStop::Unreadable) => return None,
        }
    }
    (cursor <= end).then_some((value_count, element_count, 7))
}

fn element_result_item_layout(
    record: &ParameterRecord,
    start: usize,
) -> Result<(usize, usize, usize, usize, usize), ElementItemStop> {
    let mut cursor = record.cursor_within(start, record.parameter_end());
    cursor.skip(5).ok_or(ElementItemStop::Truncated)?;
    let report_location_count = item_count(record, &mut cursor)?;
    let report = cursor
        .take(report_location_count)
        .ok_or(ElementItemStop::Truncated)?;
    let value_count_index = cursor.pos();
    let result_count = item_count(record, &mut cursor)?;
    cursor
        .skip(result_count)
        .ok_or(ElementItemStop::Truncated)?;
    Ok((
        report_location_count,
        report.start,
        value_count_index,
        result_count,
        cursor.pos(),
    ))
}

fn element_results(
    entry: &DirectoryEntry,
    record: Option<&ParameterRecord>,
    resolver: &ParameterResolver<'_>,
    overdeclared: &mut OverdeclaredCounts,
) -> Result<NativeFemEntity, CodecError> {
    let sequence = entry.sequence;
    let declared_value_count = record_integer(record, 4);
    let declared_element_count = record_integer(record, 6);
    let layout = element_results_layout(sequence, record, overdeclared);
    let elements = if let Some((_, element_count, mut cursor)) = layout {
        let mut elements = Vec::new();
        for _ in 0..element_count {
            let Some((report_location_count, report_start, value_count_index, result_count, next)) =
                record.and_then(|record| element_result_item_layout(record, cursor).ok())
            else {
                break;
            };
            let values_start = field_at(value_count_index, 1)
                .ok_or_else(|| CodecError::malformed("IGES element results index overflow"))?;
            let element_index = field_at(cursor, 1)
                .ok_or_else(|| CodecError::malformed("IGES element results index overflow"))?;
            let report_locations = (0..report_location_count)
                .map(|offset| {
                    field_at(report_start, offset).and_then(|index| record_integer(record, index))
                })
                .collect();
            let values = (0..result_count)
                .map(|offset| {
                    field_at(values_start, offset).and_then(|index| record_number(record, index))
                })
                .collect();
            let integer =
                |offset| field_at(cursor, offset).and_then(|index| record_integer(record, index));
            elements.push(NativeFemElementSample {
                identifier: record_integer(record, cursor),
                element: resolve_type(
                    resolver,
                    sequence,
                    element_index,
                    record_integer(record, element_index),
                    136,
                    &[0],
                ),
                topology_type: integer(2),
                layers: integer(3),
                data_layer_flag: integer(4),
                report_locations,
                declared_value_count: record_integer(record, value_count_index),
                values,
            });
            cursor = next;
        }
        elements
    } else {
        Vec::new()
    };
    Ok(NativeFemEntity::ElementResults {
        id: entity_id("element-results", sequence),
        source_entity: directory_entity(sequence),
        form: entry.form,
        analysis_case_number: entry.subscript,
        analysis_note: resolve_note(resolver, sequence, 1, record_integer(record, 1)),
        subcase_number: record_integer(record, 2),
        time: record_number(record, 3),
        declared_value_count,
        expected_value_count: result_value_count(entry.form),
        result_report_flag: record_integer(record, 5),
        declared_element_count,
        elements,
    })
}

fn nodal_load_constraint(
    entry: &DirectoryEntry,
    record: Option<&ParameterRecord>,
    resolver: &ParameterResolver<'_>,
    overdeclared: &mut OverdeclaredCounts,
) -> Result<NativeFemEntity, CodecError> {
    let sequence = entry.sequence;
    let declared_case_count = record_integer(record, 1);
    let end = record.map_or(0, ParameterRecord::parameter_end);
    let case_references = if let Some(count) = overdeclared.held(
        sequence,
        record,
        end,
        CountedList::after(1, 1).at(4).whole(),
    ) {
        (0..count)
            .map(|offset| -> Result<Option<String>, CodecError> {
                let index = field_at(4_usize, offset).ok_or_else(|| {
                    CodecError::malformed("IGES nodal load constraint index overflow")
                })?;
                Ok(resolve_named(
                    resolver,
                    sequence,
                    index,
                    record_integer(record, index),
                    ExpectationLabel::Type406Form11OrType212GeneralNote,
                    |target| {
                        (target.entity_type == 406 && target.form == 11)
                            || (target.entity_type == 212
                                && general_note_form_admitted(target.form))
                    },
                ))
            })
            .collect::<Result<Vec<_>, CodecError>>()?
    } else {
        Vec::new()
    };
    Ok(NativeFemEntity::NodalLoadConstraint {
        id: entity_id("nodal-load-constraint", sequence),
        source_entity: directory_entity(sequence),
        form: entry.form,
        declared_case_count,
        load_constraint_type: record_integer(record, 2),
        node: resolve_type(resolver, sequence, 3, record_integer(record, 3), 134, &[0]),
        case_references,
    })
}

#[cfg(test)]
mod tests {
    use super::result_value_count;

    #[test]
    fn result_forms_use_the_standard_value_arities() {
        assert_eq!(result_value_count(0), None);
        for form in [1, 2, 10, 11, 13, 14, 16] {
            assert_eq!(result_value_count(form), Some(1), "Form {form}");
        }
        for form in [3, 5, 6, 7, 8, 9, 12, 15, 17, 18, 19, 20, 21, 22] {
            assert_eq!(result_value_count(form), Some(3), "Form {form}");
        }
        for form in [4, 23, 24, 25, 26, 27, 28] {
            assert_eq!(result_value_count(form), Some(6), "Form {form}");
        }
        for form in [29, 30, 31, 32, 33, 34] {
            assert_eq!(result_value_count(form), Some(9), "Form {form}");
        }
        assert_eq!(result_value_count(35), None);
    }
}
