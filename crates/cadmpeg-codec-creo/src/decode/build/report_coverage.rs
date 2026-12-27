// SPDX-License-Identifier: Apache-2.0
//! Coverage-drop and incomplete-feature loss notes.

use std::collections::BTreeSet;

use crate::container::ContainerScan;
use crate::feature::definitions::{FeatureDefinition, ScalarLane, SolverSubtable};
use crate::loss::CreoLossCode;

use super::super::feature_history::dimensions::feature_relation_table_expected_rows;
use super::super::sketch_ids::{feature_definition_has_sketch_design, model_sketch_id};
use super::super::sketch_transfer::transfer::expected_segment_rows;
use super::report_losses::{coverage_count, push_report_loss};
use cadmpeg_core::decode::{ArenaClass, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::at_offset::PartsAtOffset;
use cadmpeg_ir::unknown::part::{Cause, GivenUpPart, Part};

struct UnreadRows {
    code: CreoLossCode,
    offset: usize,
    rows_end: Option<usize>,
    expected: usize,
    decoded: usize,
}

impl UnreadRows {
    fn cause(&self) -> String {
        format!(
            "{}: {} of the {} row(s) the table declares did not decode",
            self.code.kind(),
            self.expected - self.decoded,
            self.expected
        )
    }
}

pub(in crate::decode) fn give_up_unread_section_rows(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<Vec<GivenUpPart>, CodecError> {
    let mut parts = PartsAtOffset::default();
    for definition in &scan.features.definitions {
        let tables = unread_tables(scan, definition)?;
        if tables.is_empty() {
            continue;
        }
        let kept = decoded_offsets(definition);
        let body_end = definition
            .offset
            .checked_add(definition.body.len())
            .ok_or_else(|| {
                CodecError::malformed("feature definition ends past the address range")
            })?;
        for rows in tables {
            let start = rows.rows_end.unwrap_or(rows.offset);
            let after = start.checked_add(1).ok_or_else(|| {
                CodecError::malformed("feature table row ends past the address range")
            })?;
            let end = kept
                .range(after..)
                .next()
                .copied()
                .unwrap_or(body_end)
                .max(start);
            let bytes = start
                .checked_sub(definition.offset)
                .zip(end.checked_sub(definition.offset))
                .and_then(|(from, to)| definition.body.get(from..to))
                .unwrap_or_default();
            let part = Part::at(
                "creo",
                "feature-table-rows",
                cadmpeg_core::decode::u64_from_index(start),
                bytes,
                [ArenaClass::Design],
            );
            parts.push(part, Cause::Undecoded, rows.cause())?;
        }
    }
    let mut parts = parts.give_up(ctx)?;
    parts.sort_by_key(|part| part.retained().offset());
    Ok(parts)
}

fn unread_tables(
    scan: &ContainerScan,
    definition: &FeatureDefinition,
) -> Result<Vec<UnreadRows>, CodecError> {
    let mut tables = Vec::new();
    if let Some(table) = &definition.segments {
        if feature_definition_has_sketch_design(definition)
            && model_sketch_id(scan, definition).is_some()
        {
            tables.push(UnreadRows {
                code: CreoLossCode::SectionSegmentMissing,
                offset: table.offset,
                rows_end: Some(table.rows.rows_end()),
                expected: expected_segment_rows(definition.identity.id(), table)?,
                decoded: table.rows.len(),
            });
        }
    }
    if let Some(relations) = &definition.relations {
        if let Some(expected) = feature_relation_table_expected_rows(relations) {
            tables.push(UnreadRows {
                code: CreoLossCode::SectionRelationMissing,
                offset: relations.offset,
                rows_end: relations.rows_end,
                expected,
                decoded: relations.rows.len(),
            });
        }
        if let Some(rows) = relations
            .skamps
            .as_ref()
            .and_then(|table| solver_rows(CreoLossCode::SectionIncidenceMissing, table))
        {
            tables.push(rows);
        }
        if let Some(rows) = relations
            .triples
            .as_ref()
            .and_then(|table| solver_rows(CreoLossCode::SectionRelationJoinMissing, table))
        {
            tables.push(rows);
        }
    }
    if let Some(variables) = &definition.variables {
        tables.push(UnreadRows {
            code: CreoLossCode::SectionSolverVariableMissing,
            offset: variables.offset,
            rows_end: Some(variables.rows_end),
            expected: cadmpeg_core::decode::index_from_u32(variables.declared_count),
            decoded: variables.rows.len(),
        });
    }
    tables.retain(|rows| rows.decoded < rows.expected);
    Ok(tables)
}

fn solver_rows<T>(code: CreoLossCode, table: &SolverSubtable<T>) -> Option<UnreadRows> {
    let SolverSubtable::Declared {
        header, rows_end, ..
    } = table
    else {
        return None;
    };
    let expected = cadmpeg_core::decode::index_from_u32(header.declared_count);
    Some(UnreadRows {
        code,
        offset: header.offset,
        rows_end: *rows_end,
        expected,
        decoded: expected - table.missing_rows(),
    })
}

fn decoded_offsets(definition: &FeatureDefinition) -> BTreeSet<usize> {
    let mut kept = BTreeSet::new();
    kept.extend(definition.parameter_frames.iter().map(|frame| frame.offset));
    kept.extend(definition.outlines.iter().map(|outline| outline.offset));
    if let Some(table) = &definition.variables {
        kept.insert(table.offset);
        kept.extend(table.rows.iter().map(|row| row.offset));
    }
    if let Some(table) = &definition.segments {
        kept.insert(table.offset);
        kept.extend(table.rows.offsets());
    }
    if let Some(table) = &definition.trim_entities {
        kept.insert(table.offset);
        kept.extend(table.rows.iter().map(|row| row.offset));
    }
    if let Some(table) = &definition.trim_vertices {
        kept.insert(table.offset);
        kept.extend(table.rows.iter().map(|row| row.offset));
    }
    if let Some(table) = &definition.order_table {
        kept.insert(table.offset);
        kept.extend(table.rows.iter().map(|row| row.offset));
    }
    if let Some(table) = &definition.section_3d {
        kept.insert(table.offset);
    }
    if let Some(table) = &definition.dimensions {
        kept.insert(table.offset);
        kept.extend(table.rows.iter().map(|row| row.offset));
    }
    if let Some(table) = &definition.relations {
        kept.insert(table.offset);
        kept.extend(table.rows.iter().map(|row| row.offset));
        let skamps = table.skamps.as_ref().and_then(SolverSubtable::header);
        let triples = table.triples.as_ref().and_then(SolverSubtable::header);
        kept.extend(
            skamps
                .into_iter()
                .chain(triples)
                .map(|header| header.offset),
        );
    }
    if let Some(table) = &definition.saved_section {
        kept.insert(table.offset);
    }
    kept
}

/// Charges the section and cross-section rows of `scan` that have no decoded
/// value, by the byte offset of their table.
pub(super) fn push_undecoded_row_losses(
    losses: &mut Vec<LossNote>,
    scan: &ContainerScan,
) -> Result<(), CodecError> {
    let mut unread = Vec::new();
    let [mut malformed, mut opaque, mut dimensions] = [const { Vec::new() }; 3];
    let name = |names: &mut Vec<String>, offset: usize, count: usize| {
        if count != 0 {
            names.push(format!("byte {offset} ({count})"));
        }
    };
    for definition in &scan.features.definitions {
        unread.extend(unread_tables(scan, definition)?);
        if let Some(table) = &definition.relations {
            let bad = feature_relation_table_expected_rows(table).is_none();
            name(&mut malformed, table.offset, usize::from(bad));
        }
        if let Some(table) = &definition.variables {
            let lanes = table.rows.iter().flat_map(|row| [&row.value, &row.guess]);
            let lanes = lanes.filter(|lane| **lane == ScalarLane::OpaqueFullWidth);
            name(&mut opaque, table.offset, lanes.count());
        }
        if let Some(table) = &definition.dimensions {
            let rows = table.rows.iter();
            let rows = rows.filter(|row| row.value.resolved().is_none());
            name(&mut dimensions, table.offset, rows.count());
        }
    }
    let missing = |code: CreoLossCode| {
        let tables = unread.iter().filter(|rows| rows.code == code);
        tables
            .map(|rows| {
                let missing = rows.expected - rows.decoded;
                format!("byte {} ({missing} of {})", rows.offset, rows.expected)
            })
            .collect::<Vec<_>>()
    };
    let cross_sections = scan.curves.cross_section_rows.iter();
    for (code, text, names) in [
        (
            CreoLossCode::CrossSectionCurveBodyOpaque,
            "Cross-section curve rows retain complete parameter-body bytes without independently \
             established internal numeric roles",
            cross_sections.map(|row| row.id.to_string()).collect(),
        ),
        (
            CreoLossCode::SectionSegmentMissing,
            "Declared rows of these section segment tables did not decode and remain unavailable \
             to the defining sketch",
            missing(CreoLossCode::SectionSegmentMissing),
        ),
        (
            CreoLossCode::SectionRelationMissing,
            "Declared rows of these section relation tables did not decode; the affected \
             complete-table solver identities remain unavailable",
            missing(CreoLossCode::SectionRelationMissing),
        ),
        (
            CreoLossCode::SectionRelationTableMalformed,
            "Section relation tables use the invalid zero allocation count",
            malformed,
        ),
        (
            CreoLossCode::SectionIncidenceMissing,
            "Declared rows of these section incidence tables did not decode; the affected \
             complete-table solver identities remain unavailable",
            missing(CreoLossCode::SectionIncidenceMissing),
        ),
        (
            CreoLossCode::SectionRelationJoinMissing,
            "Declared rows of these section relation-incidence join tables did not decode; the \
             affected complete-table solver identities remain unavailable",
            missing(CreoLossCode::SectionRelationJoinMissing),
        ),
        (
            CreoLossCode::SectionVariableScalarOpaque,
            "Full-width lanes of these section variable tables retain exact bytes without \
             independently established numeric roles",
            opaque,
        ),
        (
            CreoLossCode::SectionSolverVariableMissing,
            "Declared rows of these section solver variable tables did not decode; stored and \
             equation-derived coordinates are withheld for the incomplete tables",
            missing(CreoLossCode::SectionSolverVariableMissing),
        ),
        (
            CreoLossCode::SectionDimensionValueUnresolved,
            "Dimensions of these section dimension tables retain source-native value tokens \
             because their exact scalar encodings remain unresolved",
            dimensions,
        ),
    ] {
        losses.extend(code.notes_naming(text, &names));
    }
    Ok(())
}

pub(super) fn push_configuration_driver_loss(
    losses: &mut Vec<LossNote>,
    coverage: &cadmpeg_ir::report::decode::Coverage,
) -> Result<(), CodecError> {
    let unresolved_configuration_driver_tables = coverage_count(
        coverage,
        "decoded_configuration_driver_table_reference_count",
    )
    .checked_sub(coverage_count(
        coverage,
        "transferred_configuration_driver_table_count",
    ))
    .ok_or_else(|| CodecError::malformed("transferred driver count exceeds decoded count"))?;
    if unresolved_configuration_driver_tables != 0 {
        push_report_loss(
            losses,
            CreoLossCode::ConfigurationDriverUnresolved,
            format_args!(
                "{unresolved_configuration_driver_tables} referenced configuration driver \
             table(s) retain unresolved traversal and row semantics."
            ),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        give_up_unread_section_rows, push_configuration_driver_loss, push_undecoded_row_losses,
    };
    use crate::feature::definitions::{
        DefinitionIdentity, FeatureDefinition, FeatureRelationTable, FeatureSolverTableHeader,
        FeatureVariableTable, SolverSubtable,
    };
    use cadmpeg_core::CodecError;

    fn solver_table<T>(declared_count: u32, offset: usize) -> SolverSubtable<T> {
        SolverSubtable::Declared {
            rows_end: Some(offset + 10),
            header: FeatureSolverTableHeader {
                declared_count,
                entity_ref: 0,
                offset,
            },
            rows: Vec::new(),
        }
    }

    fn definition_with_short_tables() -> FeatureDefinition {
        FeatureDefinition {
            identity: DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(42),
                owner_feature_id: Some(42),
            },
            body: (0..400_u16)
                .map(|at| u8::try_from(at % 251).expect("byte"))
                .collect(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: Some(FeatureVariableTable {
                rows_end: 320,
                declared_count: 3,
                entity_ref: None,
                rows: Vec::new(),
                offset: 300,
            }),
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: None,
            relations: Some(FeatureRelationTable {
                rows_end: Some(110),
                declared_count: 5,
                entity_ref: None,
                rows: Vec::new(),
                skamps: Some(solver_table(2, 200)),
                triples: Some(solver_table(0, 250)),
                offset: 100,
            }),
            saved_section: None,
            offset: 0,
        }
    }

    #[test]
    fn each_short_feature_table_gives_up_its_unread_rows_as_one_part() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.features.definitions = vec![
            definition_with_short_tables(),
            definition_with_short_tables(),
        ];
        let body = definition_with_short_tables().body;
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, root) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
                .expect("test root is admitted");
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let mut fidelity = cadmpeg_ir::SourceFidelity::for_root(root);
        let mut losses = Vec::new();
        for part in give_up_unread_section_rows(&ctx, &scan).expect("parts") {
            losses.push(part.commit(&ctx, &mut ir, &mut fidelity).expect("commit"));
        }
        assert!(losses
            .iter()
            .all(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()));
        let expected = [
            (
                110,
                200,
                "creo/section.relation-missing: 3 of the 3 row(s) the table declares did not decode",
            ),
            (
                210,
                250,
                "creo/section.incidence-missing: 2 of the 2 row(s) the table declares did not \
                 decode",
            ),
            (
                320,
                400,
                "creo/section.solver-variable-missing: 3 of the 3 row(s) the table declares did \
                 not decode",
            ),
        ];
        assert_eq!(losses.len(), expected.len());
        for (loss, (start, end, cause)) in losses.iter().zip(expected) {
            let message = loss.message.as_str();
            let head = format!(
                "part feature-table-rows stream=\"\" offset={start} length={} record=",
                end - start
            );
            assert!(message.starts_with(&head), "{message}");
            assert!(
                message.contains(&format!(": {cause}; dropped=[]")),
                "{message}"
            );
            assert!(!message.contains("featdefs:"), "{message}");
            let stub = message[head.len()..]
                .split(':')
                .take(3)
                .collect::<Vec<_>>()
                .join(":");
            assert!(stub.starts_with("creo:source:part#"), "{message}");
            let retained = fidelity.retained_record(&stub).expect("retained part");
            assert_eq!(retained.data(), Some(&body[start..end]));
        }
        assert_eq!(fidelity.retained_records().len(), expected.len());
    }

    #[track_caller]
    fn assert_count_above_decoded_refused(key: cadmpeg_ir::report::decode::CoverageKey) {
        let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
        coverage.record(key, 1);
        assert!(matches!(
            push_configuration_driver_loss(&mut Vec::new(), &coverage),
            Err(CodecError::Malformed(_))
        ));
    }

    #[test]
    fn driver_coverage_refuses_transferred_count_above_decoded() {
        assert_count_above_decoded_refused(
            crate::coverage::TRANSFERRED_CONFIGURATION_DRIVER_TABLE_COUNT,
        );
    }

    #[test]
    fn each_table_with_undecoded_rows_is_named_under_its_code() {
        use crate::loss::CreoLossCode;
        let mut scan = crate::test_support::empty_container_scan();
        let mut second = definition_with_short_tables();
        if let Some(relations) = &mut second.relations {
            relations.offset = 1100;
            relations.declared_count = 0;
        }
        if let Some(variables) = &mut second.variables {
            variables.offset = 1300;
        }
        scan.features.definitions = vec![definition_with_short_tables(), second];
        let mut losses = Vec::new();
        push_undecoded_row_losses(&mut losses, &scan).expect("losses");
        let named = |code: CreoLossCode| {
            let notes = losses.iter().filter(|loss| loss.code == code.kind());
            notes
                .map(|loss| loss.message.rsplit(": ").next().unwrap_or_default())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            named(CreoLossCode::SectionRelationMissing),
            ["byte 100 (3 of 3)"]
        );
        assert_eq!(
            named(CreoLossCode::SectionRelationTableMalformed),
            ["byte 1100 (1)"]
        );
        assert_eq!(
            named(CreoLossCode::SectionIncidenceMissing),
            ["byte 200 (2 of 2), byte 200 (2 of 2)"]
        );
        assert_eq!(
            named(CreoLossCode::SectionSolverVariableMissing),
            ["byte 300 (3 of 3), byte 1300 (3 of 3)"]
        );
        assert_eq!(losses.len(), 4);
    }
}
