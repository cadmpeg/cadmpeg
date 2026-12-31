// SPDX-License-Identifier: Apache-2.0
//! Preserve passthrough PSB sections and emit legacy persistence arenas.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::container::SectionRole;

use crate::decode::native::CreoArena;
use cadmpeg_core::decode::ArenaClass;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_ir::Exactness;
use serde::Serialize;

use crate::container::{self, ContainerScan};

use super::super::native::annotate;
use super::super::native::emit_arena;
use super::super::native::emit_canonical_arena;
use cadmpeg_ir::native::unknown::UnknownRecord;

pub(super) fn preserve_passthrough_sections(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    annotations: &mut AnnotationBuilder,
) -> Result<Vec<UnknownRecord>, CodecError> {
    let mut unknowns = Vec::new();
    for section in scan.framing.sections.iter().filter(|section| {
        section.role() == SectionRole::PsbGeometry
            || section.role() == SectionRole::Thumbnail
            || section.name() == "NeuPrtSld"
            || scan.references.unread_sections.contains(&section.offset())
            || (section.name() == "DEPDB_DATA"
                && scan
                    .framing
                    .unowned_physical_geometry
                    .contains(&section.offset()))
            || scan
                .framing
                .expansion_losses
                .iter()
                .any(|loss| loss.section_offset == section.offset())
    }) {
        let Some(section_bytes) = container::section_region(&scan.framing.data, section) else {
            return Err(CodecError::malformed(format!(
                "creo section `{}` declares the region {}..{}, past the scanned file length {}",
                section.name(),
                section.offset(),
                section.end(),
                scan.framing.data.len(),
            )));
        };
        let payload_start = section
            .raw_name
            .len()
            .checked_add(2)
            .ok_or_else(|| CodecError::malformed("section payload start exceeds usize"))?;
        let raw_is_compressed = section_bytes
            .get(payload_start..)
            .is_some_and(|payload| payload.starts_with(crate::compress::UNIX_COMPRESS_MAGIC));
        let expansion_failed = scan
            .framing
            .expansion_losses
            .iter()
            .any(|loss| loss.section_offset == section.offset());
        let (bytes, offset, tag, exactness) = if expansion_failed {
            (
                section_bytes,
                section.offset(),
                "unexpanded_compressed_section",
                Exactness::Unknown,
            )
        } else if section.name() == "DEPDB_DATA"
            && scan
                .framing
                .unowned_physical_geometry
                .contains(&section.offset())
        {
            (
                section_bytes,
                section.offset(),
                "unowned_physical_geometry_section",
                Exactness::ByteExact,
            )
        } else if section.name() == "NeuPrtSld"
            || scan.references.unread_sections.contains(&section.offset())
        {
            (
                section_bytes,
                section.offset(),
                "opaque_metadata_section",
                Exactness::ByteExact,
            )
        } else if section.role() == SectionRole::Thumbnail {
            if raw_is_compressed {
                if let Some(expanded) = container::expanded_section_for(scan, section) {
                    if let Some(marker_offset) =
                        cadmpeg_core::bytes::find(&expanded.data, &cadmpeg_ir::assets::JPEG_MAGIC)
                    {
                        (
                            &expanded.data[marker_offset..],
                            expanded.source_offset,
                            "jpeg_thumbnail",
                            Exactness::Derived,
                        )
                    } else {
                        (
                            expanded.data.as_slice(),
                            expanded.source_offset,
                            "opaque_thumbnail_section",
                            Exactness::Unknown,
                        )
                    }
                } else {
                    (
                        section_bytes,
                        section.offset(),
                        "opaque_thumbnail_section",
                        Exactness::Unknown,
                    )
                }
            } else if let Some(marker_offset) =
                cadmpeg_core::bytes::find(section_bytes, &cadmpeg_ir::assets::JPEG_MAGIC)
            {
                (
                    &section_bytes[marker_offset..],
                    section.offset().checked_add(marker_offset).ok_or_else(|| {
                        CodecError::malformed("thumbnail marker offset exceeds usize")
                    })?,
                    "jpeg_thumbnail",
                    Exactness::ByteExact,
                )
            } else {
                (
                    section_bytes,
                    section.offset(),
                    "opaque_thumbnail_section",
                    Exactness::Unknown,
                )
            }
        } else {
            (
                section_bytes,
                section.offset(),
                "psb_geometry_section",
                Exactness::Unknown,
            )
        };
        let namespace = if expansion_failed {
            cadmpeg_ir::identity_namespace!("creo", "compressed", "section")
        } else {
            crate::identity::section_namespace(section.name()).ok_or_else(|| {
                CodecError::malformed("invalid Creo passthrough section namespace")
            })?
        };
        let id = crate::identity::compose_checked::<UnknownId>(&namespace, offset)?;
        annotate(
            annotations,
            &id,
            section.name(),
            cadmpeg_core::decode::u64_from_index(offset),
            tag,
            exactness,
        )?;
        let classes: &[ArenaClass] = if expansion_failed {
            &[ArenaClass::Model, ArenaClass::Design]
        } else {
            &[ArenaClass::Model]
        };
        unknowns.push(
            UnknownRecord::retained(
                id,
                cadmpeg_core::decode::u64_from_index(offset),
                ctx.retained_copy(bytes, "retain Creo passthrough section")?,
                Vec::new(),
            )
            .with_untyped(classes.iter().copied()),
        );
    }
    Ok(unknowns)
}

fn legacy_source_stream<'a>(scan: &'a ContainerScan<'_>, offset: usize) -> &'a str {
    scan.framing
        .sections
        .iter()
        .find(|section| section.contains(offset))
        .map_or("legacy_ascii", |section| section.name())
}

fn emit_legacy_value_arena<K: crate::legacy::LegacyCode>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    (key, tag): (CreoArena, &str),
    records: &[crate::legacy::ValueRecord<K>],
) -> Result<(), CodecError>
where
    K::Payload: Serialize + crate::legacy::canonical::CanonicalValue,
{
    emit_canonical_arena(
        ctx,
        token,
        ir,
        annotations,
        (key, records),
        crate::legacy::ValueRecord::canonical,
        |annotations, record| {
            annotate(
                annotations,
                super::super::native::native_key(record.id())?,
                legacy_source_stream(scan, record.offset),
                cadmpeg_core::decode::u64_from_index(record.offset),
                tag,
                Exactness::ByteExact,
            )?;
            Ok(())
        },
    )
}

pub(super) fn emit_legacy_arenas(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    let Some(legacy) = scan.framing.layout.legacy_ascii() else {
        return Ok(());
    };
    emit_canonical_arena(
        ctx,
        token,
        ir,
        annotations,
        (CreoArena::LegacyObjects, &legacy.persistence.objects),
        crate::legacy::ObjectRecord::canonical,
        |annotations, record| {
            annotate(
                annotations,
                super::super::native::native_key(record.id())?,
                legacy_source_stream(scan, record.offset),
                cadmpeg_core::decode::u64_from_index(record.offset),
                "legacy_type_0_object",
                Exactness::ByteExact,
            )?;
            Ok(())
        },
    )?;
    emit_legacy_value_arena(
        ctx,
        token,
        scan,
        ir,
        annotations,
        (CreoArena::LegacyIntegerValues, "legacy_type_1_integer"),
        &legacy.persistence.integer_values.rows,
    )?;
    emit_legacy_value_arena(
        ctx,
        token,
        scan,
        ir,
        annotations,
        (CreoArena::LegacyRealValues, "legacy_type_2_real"),
        &legacy.persistence.real_values.rows,
    )?;
    emit_legacy_value_arena(
        ctx,
        token,
        scan,
        ir,
        annotations,
        (CreoArena::LegacyType3Values, "legacy_type_3_value"),
        &legacy.persistence.type_3_values.rows,
    )?;
    emit_legacy_value_arena(
        ctx,
        token,
        scan,
        ir,
        annotations,
        (CreoArena::LegacyType4Values, "legacy_type_4_value"),
        &legacy.persistence.type_4_values.rows,
    )?;
    emit_legacy_value_arena(
        ctx,
        token,
        scan,
        ir,
        annotations,
        (CreoArena::LegacyStringValues, "legacy_type_10_string"),
        &legacy.persistence.string_values,
    )?;
    emit_legacy_value_arena(
        ctx,
        token,
        scan,
        ir,
        annotations,
        (CreoArena::LegacyType5Values, "legacy_type_5_value"),
        &legacy.persistence.type_5_values.rows,
    )?;
    emit_legacy_value_arena(
        ctx,
        token,
        scan,
        ir,
        annotations,
        (CreoArena::LegacyType6Values, "legacy_type_6_value"),
        &legacy.persistence.type_6_values.rows,
    )?;
    emit_legacy_value_arena(
        ctx,
        token,
        scan,
        ir,
        annotations,
        (CreoArena::LegacyType7Values, "legacy_type_7_value"),
        &legacy.persistence.type_7_values.rows,
    )?;
    emit_legacy_value_arena(
        ctx,
        token,
        scan,
        ir,
        annotations,
        (CreoArena::LegacyType9Values, "legacy_type_9_value"),
        &legacy.persistence.type_9_values.rows,
    )?;
    emit_legacy_value_arena(
        ctx,
        token,
        scan,
        ir,
        annotations,
        (CreoArena::LegacyType11Values, "legacy_type_11_value"),
        &legacy.persistence.type_11_values.rows,
    )?;
    if let Some(table) = &scan.framing.legacy_family_table {
        emit_arena(
            ctx,
            token,
            ir,
            annotations,
            CreoArena::ConfigurationDriverTables,
            std::slice::from_ref(table),
            |annotations, record| {
                annotate(
                    annotations,
                    super::super::native::native_key(record.id())?,
                    legacy_source_stream(scan, record.offset),
                    cadmpeg_core::decode::u64_from_index(record.offset),
                    "legacy_configuration_driver_table",
                    Exactness::ByteExact,
                )?;
                Ok(())
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{preserve_passthrough_sections, ArenaClass, ContainerScan, UnknownRecord};

    fn scan_with_visibgeom_section() -> ContainerScan<'static> {
        let mut scan = crate::test_support::empty_container_scan();
        scan.framing.data = vec![0u8; 48].into();
        scan.framing.sections.push(
            crate::container::Section::scan("ND:0:VisibGeom:0".to_owned(), 0, 48, None, &[0u8; 48])
                .expect("section extent")
                .section,
        );
        scan
    }

    fn preserved(scan: &ContainerScan<'_>) -> Vec<UnknownRecord> {
        crate::decode::with_service_context(|ctx| {
            preserve_passthrough_sections(ctx, scan, &mut cadmpeg_ir::AnnotationBuilder::new())
        })
        .expect("preserve the passthrough sections")
    }

    #[test]
    fn a_section_that_would_not_expand_can_hold_model_or_design_content() {
        let mut scan = scan_with_visibgeom_section();
        scan.framing
            .expansion_losses
            .push(crate::compress::SectionExpansionLoss {
                section_offset: 0,
                message: "truncated compressed payload".to_owned(),
                cause: cadmpeg_ir::unknown::part::Cause::Unreadable,
            });
        let records = preserved(&scan);
        assert_eq!(records.len(), 1);
        assert_eq!(
            *records[0].untyped(),
            std::collections::BTreeSet::from([ArenaClass::Model, ArenaClass::Design])
        );
    }

    #[test]
    fn a_thumbnail_section_without_jpeg_magic_is_retained() {
        let mut scan = crate::test_support::empty_container_scan();
        let data = b"THMB_IMG_MAIN\0\0not-a-jpeg-payload".to_vec();
        scan.framing.sections.push(
            crate::container::Section::scan("THMB_IMG_MAIN".to_owned(), 0, data.len(), None, &data)
                .expect("section extent")
                .section,
        );
        scan.framing.data = data.into();
        let records = preserved(&scan);
        assert_eq!(records.len(), 1);
        assert!(records[0].id().as_str().contains("THMB_IMG_MAIN"));
    }
}
