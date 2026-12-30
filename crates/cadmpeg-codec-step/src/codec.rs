// SPDX-License-Identifier: Apache-2.0
//! STEP codec backend and encoder.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::{compression, PackageEvidence};
use cadmpeg_core::container::{ContainerRole, EntryStorage, VerbatimLabel};

use std::collections::{btree_map::Entry, BTreeMap};
use std::fmt;

use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::ContainerSummary;

use crate::archive::{self, Package};
use crate::encodings::{
    has_ifc_file_schema, is_ap242_bo_model_xml, is_ap242_domain_model_xml, is_part26_hdf5,
    is_part28_xml, starts_with_step_magic,
};
use crate::options::StepWriteOptions;
use crate::parse;
use crate::reader;

/// STEP encoder with per-export header options.
#[derive(Debug, Clone, Default)]
pub struct StepCodec {
    /// Header metadata and deterministic writer options.
    pub options: StepWriteOptions,
}

impl StepCodec {
    /// Lists the root exchange(s) declared by a STEP source without decoding
    /// geometry, respecting the bounded archive limits in `options.limits`.
    ///
    /// # Errors
    ///
    /// Returns a [`CodecError`] when the archive structure is malformed or
    /// exceeds the configured resource limits.
    pub fn list_archive_roots(
        &self,
        reader: &mut dyn cadmpeg_core::ReadSeek,
        options: &cadmpeg_core::decode::InspectOptions,
    ) -> Result<archive::ArchiveRoots, CodecError> {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy {
            limits: options.limits,
        };
        let (ctx, root) = cadmpeg_core::decode::DecodeContext::read_root(
            reader,
            &arena,
            &policy,
            cadmpeg_core::decode::DecodeDepth::Design,
        )?;
        let result = archive::list_roots(&ctx, root);
        ctx.finish_session()?;
        result
    }

    /// Inspects the declared archive root member `root_name` of a STEP ZIP
    /// archive.
    ///
    /// Relative `REFERENCE` and `ANCHOR` paths resolve from `root_name`'s
    /// directory. Other declared roots are reported as
    /// `step/container.root-excluded`.
    ///
    /// # Errors
    ///
    /// Returns a [`CodecError`] when the source is not a STEP ZIP archive,
    /// `root_name` is unsafe, undeclared, missing, repeated in `stpa.ini`, uses
    /// an unsupported encoding, or exceeds resource limits.
    pub fn inspect_root(
        &self,
        reader: &mut dyn cadmpeg_core::ReadSeek,
        root_name: &str,
        options: &cadmpeg_core::decode::InspectOptions,
    ) -> Result<ContainerSummary, CodecError> {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy {
            limits: options.limits,
        };
        let (ctx, root) = cadmpeg_core::decode::DecodeContext::read_root(
            reader,
            &arena,
            &policy,
            cadmpeg_core::decode::DecodeDepth::Design,
        )?;
        let result = self.inspect_in(&ctx, root, Some(root_name));
        ctx.finish_session()?;
        result
    }

    /// Decodes the declared archive root member `root_name` of a STEP ZIP
    /// archive.
    ///
    /// Relative `REFERENCE` and `ANCHOR` paths resolve from `root_name`'s
    /// directory. Other declared roots stay out of the selected product tree
    /// and are recorded explicitly as `step/container.root-excluded`.
    ///
    /// # Errors
    ///
    /// Returns a [`cadmpeg_ir::codec::DecodeFailure`] when the source is not a
    /// STEP ZIP archive, `root_name` is unsafe, undeclared, missing, repeated
    /// in `stpa.ini`, uses an unsupported encoding, exceeds resource limits, or
    /// is rejected by `options.strictness`.
    pub fn decode_root(
        &self,
        reader: &mut dyn cadmpeg_core::ReadSeek,
        root_name: &str,
        options: &cadmpeg_ir::DecodeOptions,
    ) -> Result<cadmpeg_ir::codec::DecodeResult, cadmpeg_ir::codec::DecodeFailure> {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, root) = cadmpeg_core::decode::DecodeContext::read_root(
            reader,
            &arena,
            &options.policy,
            options.demand,
        )?;
        let result = self.decode_root_in(&ctx, root, root_name, &options.strictness);
        ctx.finish_session()?;
        result
    }

    fn inspect_in(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        root: cadmpeg_core::decode::View<'_>,
        selected_root: Option<&str>,
    ) -> Result<ContainerSummary, CodecError> {
        let archive::OpenedExchange { text, package } =
            match archive::open_selected(ctx, root, selected_root)? {
                archive::OpenedSource::Part21(opened) => opened,
                archive::OpenedSource::Stpx(opened) => {
                    return crate::stpx::inspect(ctx, root, &opened);
                }
            };
        let (mut exchange, diagnostics) = parse::parse(text.window(), ctx)?;
        let references = match &package {
            Package::Zip(zip) => archive::root_references(zip, &exchange),
            Package::Bare | Package::Gzip => archive::RootReferences::default(),
        };
        let inspected = inspect_parsed_exchange(
            text.window(),
            ctx,
            cadmpeg_ir::codec::Codec::native_token(self),
            &mut exchange,
            &diagnostics,
        )?;
        let kind = match package {
            Package::Bare => cadmpeg_ir::ContainerKind::Iso10303ClearText,
            Package::Gzip => cadmpeg_ir::ContainerKind::Iso10303Gzip,
            Package::Zip(zip) => return Ok(summarize_zip(&zip, inspected, references)),
        };
        Ok(ContainerSummary::new(
            DialectLayers::of(inspected.matched),
            kind,
            inspected.entries,
            inspected.losses,
            inspected.notes,
        ))
    }

    fn decode_in(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        token: NativeToken,
        root: cadmpeg_core::decode::View<'_>,
        selected_root: Option<&str>,
    ) -> Result<Decoded, CodecError> {
        let mut decoded = match archive::open_selected(ctx, root, selected_root)? {
            archive::OpenedSource::Part21(opened) => decode_packaged(ctx, token, root, opened)?,
            archive::OpenedSource::Stpx(opened) => crate::stpx::decode(ctx, token, root, &opened)?,
        };
        decoded.ir.state_root_definition(
            ctx,
            reader::product::document_definition_id(),
            cadmpeg_ir::ExternalDocument::default(),
        )?;
        Ok(decoded)
    }

    fn decode_root_in(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        root: cadmpeg_core::decode::View<'_>,
        root_name: &str,
        strictness: &cadmpeg_ir::report::strictness::Strictness,
    ) -> Result<cadmpeg_ir::codec::DecodeResult, cadmpeg_ir::codec::DecodeFailure> {
        let token = cadmpeg_ir::codec::Codec::native_token(self);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut decoded = ctx.with_arena(&arena, |ctx| {
            Self::decode_in(ctx, token, root, Some(root_name))
        })?;
        drop(arena);
        CodecBackend::record_codec_digests(self, ctx, token, &mut decoded)?;
        cadmpeg_ir::codec::DecodeResult::from_decoded(
            ctx,
            decoded,
            <Self as CodecBackend>::FORMAT,
            strictness,
            cadmpeg_ir::codec::ContentDigest::Record,
        )
    }
}

impl CodecBackend for StepCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(crate::dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        prefix: cadmpeg_core::decode::View<'_>,
    ) -> Result<Confidence, cadmpeg_core::CodecError> {
        let prefix = prefix.window();

        if starts_with_step_magic(prefix) {
            return Ok(if has_ifc_file_schema(prefix) {
                Confidence::No
            } else {
                Confidence::High
            });
        }
        let gzip_head = compression::gzip_start(prefix);
        if starts_with_step_magic(&gzip_head) {
            return Ok(if has_ifc_file_schema(&gzip_head) {
                Confidence::No
            } else {
                Confidence::Medium
            });
        }
        if is_ap242_bo_model_xml(&gzip_head) || is_ap242_domain_model_xml(&gzip_head) {
            return Ok(Confidence::Medium);
        }
        if is_part26_hdf5(prefix) {
            return Ok(Confidence::Medium);
        }
        if is_part28_xml(prefix) {
            return Ok(Confidence::Medium);
        }
        if is_ap242_bo_model_xml(prefix) || is_ap242_domain_model_xml(prefix) {
            return Ok(Confidence::Medium);
        }

        Ok(
            PackageEvidence::read(ctx, prefix, archive::names_root, starts_with_step_magic)?
                .confidence(),
        )
    }

    fn is_package(members: &[&str]) -> bool {
        members.iter().any(|name| archive::names_root(name))
    }

    fn is_package_member(name: &str, start: Option<&[u8]>) -> bool {
        archive::is_exchange_member(name, start)
    }

    fn inspect_impl(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        root: cadmpeg_core::decode::View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        self.inspect_in(ctx, root, None)
    }

    fn classify_impl(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        root: cadmpeg_core::decode::View<'_>,
    ) -> Result<Option<DialectLayers>, CodecError> {
        match archive::open_any(ctx, root)? {
            archive::OpenedSource::Part21(opened) => {
                let exchange = parse::parse_header(opened.text.window(), ctx)?;
                Ok(Some(DialectLayers::of(
                    crate::dialect::StepDialect::classify(&exchange),
                )))
            }
            archive::OpenedSource::Stpx(opened) => Ok(Some(DialectLayers::of(
                crate::stpx::classify_stpx(opened.text.window()),
            ))),
        }
    }

    fn decode_impl(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        token: NativeToken,
        root: cadmpeg_core::decode::View<'_>,
    ) -> Result<Decoded, CodecError> {
        Self::decode_in(ctx, token, root, None)
    }
}

fn decode_packaged(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    root: cadmpeg_core::decode::View<'_>,
    opened: archive::OpenedExchange<'_>,
) -> Result<Decoded, CodecError> {
    let archive::OpenedExchange { text, package } = opened;
    let (exchange, diagnostics) = parse::parse(text.window(), ctx)?;
    let references = match &package {
        Package::Zip(zip) => archive::root_references(zip, &exchange),
        Package::Bare | Package::Gzip => archive::RootReferences::default(),
    };
    let packaging = match &package {
        Package::Bare => reader::Packaging::Bare,
        Package::Gzip => reader::Packaging::Gzip,
        Package::Zip(zip) => reader::Packaging::Zip {
            root: &zip.root_name,
        },
    };
    let mut decoded = reader::decode_exchange(
        text.window(),
        exchange,
        &diagnostics,
        ctx,
        token,
        packaging,
        Sha256Digest::digest(root.window()),
    )?;
    if let Package::Zip(zip) = &package {
        decoded.body.notes.push(format!(
            "container root {}; archive entries={}",
            zip.root_name,
            zip.archive.entries().len()
        ));
        decoded.body.notes.extend(references.notes);
        decoded
            .body
            .losses
            .extend(archive::recovery::losses(&zip.archive));
        decoded
            .body
            .losses
            .extend(archive::excluded_root_losses(zip));
        decoded.body.losses.extend(references.losses);
        archive::recovery::retain(ctx, &zip.archive, root, &mut decoded)?;
    }
    Ok(decoded)
}

struct InspectedExchange {
    matched: DialectMatch,
    entries: Vec<ContainerEntry>,
    losses: Vec<LossNote>,
    notes: Vec<String>,
}

struct CountItem<'a> {
    name: &'a str,
    count: usize,
}

impl fmt::Display for CountItem<'_> {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(output, "{}:{}", self.name, self.count)
    }
}

/// Deep semantic analysis of a STEP exchange, exposed as container inspect.
///
/// Runs the semantic decode path to populate `unknown_entities` and related
/// attributes. Not a cheap syntactic census; see `docs/formats/step-inspect.md`.
fn inspect_parsed_exchange(
    bytes: &[u8],
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    exchange: &mut parse::Exchange,
    diagnostics: &[parse::ParseDiagnostic],
) -> Result<InspectedExchange, CodecError> {
    let reader::AnalyzedExchange {
        decoded,
        matched,
        opaque_offsets,
    } = reader::analyze_exchange(bytes, exchange, diagnostics, ctx, token)?;
    let mut entries = Vec::new();
    entries.push(ContainerEntry {
        name: "HEADER".to_owned(),
        role: ContainerRole::Metadata,
        storage: EntryStorage::unreported(VerbatimLabel::None),
        attributes: BTreeMap::default(),
    });
    if !exchange.anchors().is_empty() {
        let mut attributes = std::collections::BTreeMap::new();
        attributes.insert(
            "anchor_count".to_owned(),
            format!("{}", exchange.anchors().len()),
        );
        entries.push(ContainerEntry {
            name: "ANCHOR".to_owned(),
            role: ContainerRole::InFileAnchors,
            storage: EntryStorage::unreported(VerbatimLabel::None),
            attributes,
        });
    }
    if !exchange.references().is_empty() {
        let mut attributes = std::collections::BTreeMap::new();
        attributes.insert(
            "external_count".to_owned(),
            format!("{}", exchange.references().len()),
        );
        attributes.insert(
            "external_uris".to_owned(),
            exchange
                .references()
                .iter()
                .map(|entry| entry.uri.as_str())
                .collect::<Vec<_>>()
                .join(","),
        );
        entries.push(ContainerEntry {
            name: "REFERENCE".to_owned(),
            role: ContainerRole::ExternalReferences,
            storage: EntryStorage::unreported(VerbatimLabel::None),
            attributes,
        });
    }
    let mut section_counts = ctx.alloc_filled(
        exchange.data().len(),
        (0_usize, BTreeMap::<&str, usize>::new()),
        "step_inspect_data_counts",
    )?;
    for record in exchange.records().values() {
        let index = exchange
            .data()
            .partition_point(|section| section.span.end <= record.span.start);
        let (entity_count, counts) = section_counts
            .get_mut(index)
            .ok_or_else(|| CodecError::malformed("STEP instance has no DATA section"))?;
        *entity_count = entity_count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("STEP entity count overflow"))?;
        if !opaque_offsets.contains(&record.span.start) {
            continue;
        }
        for partial in &record.partials {
            let name = partial.name.as_str();

            match counts.entry(name) {
                Entry::Occupied(mut entry) => {
                    *entry.get_mut() = entry.get().checked_add(1).ok_or_else(|| {
                        CodecError::malformed("STEP opaque record count overflow")
                    })?;
                }
                Entry::Vacant(entry) => {
                    entry.insert(1);
                }
            }
        }
    }
    for (index, (entity_count, counts)) in section_counts.into_iter().enumerate() {
        let unknown = counts
            .iter()
            .map(|(&name, &count)| CountItem { name, count }.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let mut attributes = std::collections::BTreeMap::new();
        attributes.insert("entity_count".to_owned(), format!("{entity_count}"));
        attributes.insert("unknown_entities".to_owned(), unknown);
        entries.push(ContainerEntry {
            name: format!("DATA[{index}]"),
            role: ContainerRole::EntityRecords,
            storage: EntryStorage::unreported(VerbatimLabel::None),
            attributes,
        });
    }
    let external_dependencies = decoded.body.notes.iter().filter(|note| {
        note.starts_with(reader::dependencies::EXTERNAL_DOCUMENT_NOTE_PREFIX)
            || note.starts_with(reader::dependencies::EXTERNAL_SOURCE_NOTE_PREFIX)
    });
    let dependency_count = external_dependencies.clone().count();
    if dependency_count > 0 {
        let mut attributes = std::collections::BTreeMap::new();
        attributes.insert("dependency_count".to_owned(), format!("{dependency_count}"));
        attributes.insert(
            "dependencies".to_owned(),
            external_dependencies
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(","),
        );
        entries.push(ContainerEntry {
            name: "EXTERNAL_DEPENDENCIES".to_owned(),
            role: ContainerRole::ExternalReferences,
            storage: EntryStorage::unreported(VerbatimLabel::None),
            attributes,
        });
    }
    for (index, signature) in exchange.signatures().iter().enumerate() {
        entries.push(ContainerEntry {
            name: if index == 0 {
                "SIGNATURE".to_owned()
            } else {
                format!("SIGNATURE[{index}]")
            },
            role: ContainerRole::Signature,
            storage: EntryStorage::verbatim(
                VerbatimLabel::None,
                cadmpeg_core::decode::u64_from_index(signature.len()),
            ),
            attributes: BTreeMap::default(),
        });
    }
    let identifiers = exchange.joined_schema_identifiers();
    let schema = if identifiers.is_empty() {
        "unspecified".into()
    } else {
        identifiers
    };
    let dialect = matched.dialect();
    let mut notes = Vec::new();
    notes.push(format!("schema {schema}; dialect {dialect}"));
    for diagnostic in diagnostics {
        let note = diagnostic.message.clone();
        notes.push(note);
    }
    Ok(InspectedExchange {
        matched,
        entries,
        losses: decoded.body.losses,
        notes,
    })
}

fn summarize_zip(
    zip: &archive::ZipPackage<'_>,
    mut inspected: InspectedExchange,
    references: archive::RootReferences,
) -> ContainerSummary {
    let logical_entries = inspected
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect::<Vec<_>>()
        .join(",");
    let mut entries = zip
        .archive
        .container_entries(|name| archive::classify_entry(name, &zip.root_name));
    if let Some(root_entry) = entries.iter_mut().find(|entry| entry.name == zip.root_name) {
        root_entry
            .attributes
            .insert("logical_sections".to_owned(), logical_entries);
    }
    let mut notes = vec![
        format!("root {}", zip.root_name),
        format!(
            "archive entries={}; root data offset={}",
            zip.archive.entries().len(),
            zip.data_start
        ),
    ];
    notes.append(&mut inspected.notes);
    let mut losses = inspected.losses;
    losses.extend(archive::recovery::losses(&zip.archive));
    losses.extend(archive::excluded_root_losses(zip));
    losses.extend(references.losses);
    notes.extend(references.notes);
    ContainerSummary::new(
        DialectLayers::of(inspected.matched),
        cadmpeg_ir::ContainerKind::Iso10303Zip,
        entries,
        losses,
        notes,
    )
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_core::decode::InspectOptions;

    use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};

    use super::StepCodec;
    use crate::encodings::starts_with_step_magic;

    #[test]
    fn detects_magic_after_ignored_controls_and_inside_token() {
        let source = b"\0 /* leading comment */ \\N\\ ISO-10303-\n21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=ITEM();ENDSEC;END-ISO-10303-21;";
        let codec = StepCodec::default();

        assert!(starts_with_step_magic(source));
        assert_eq!(
            cadmpeg_test_support::detection::confidence(&codec, source),
            Confidence::High
        );
        codec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .expect("decode Part 21 with ignored framing octets");

        let with_bom = [b"\xEF\xBB\xBF".as_slice(), source].concat();
        assert_eq!(
            cadmpeg_test_support::detection::confidence(&codec, &with_bom),
            Confidence::No
        );
        assert!(!starts_with_step_magic(b"/* incomplete ISO-10303-21;"));
        assert!(starts_with_step_magic(
            b"/\n* split comment *\n/ISO-10303-21;"
        ));
    }
    #[test]
    fn inspection_counts_data_populations_by_source_extent() {
        let source = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;3');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA('first',('AP242'));#90=FIRST_ITEM();#3=SECOND_ITEM(#90);ENDSEC;DATA('second',('AP242'));#1=THIRD_ITEM();ENDSEC;END-ISO-10303-21;";
        let summary = StepCodec::default()
            .inspect(&mut Cursor::new(source), &InspectOptions::default())
            .expect("named DATA sections retain their own populations");
        let first = summary
            .entries
            .iter()
            .find(|entry| entry.name == "DATA[0]")
            .expect("first population");
        let second = summary
            .entries
            .iter()
            .find(|entry| entry.name == "DATA[1]")
            .expect("second population");
        assert_eq!(first.attributes["entity_count"], "2");
        assert_eq!(
            first.attributes["unknown_entities"],
            "FIRST_ITEM:1,SECOND_ITEM:1"
        );
        assert_eq!(second.attributes["entity_count"], "1");
        assert_eq!(second.attributes["unknown_entities"], "THIRD_ITEM:1");
    }

    #[test]
    fn classify_dialects_agrees_with_inspect_across_part21_and_zip() {
        let codec = StepCodec::default();
        let part21 = include_bytes!("../tests/fixtures/noncanonical_solid_angle.p21");
        let summary = codec
            .inspect(&mut Cursor::new(part21), &InspectOptions::default())
            .expect("inspect part21");
        let dialects = codec
            .classify_dialects(&mut Cursor::new(part21), &InspectOptions::default())
            .expect("classify part21");
        assert_eq!(dialects.as_ref(), summary.dialects());

        let mut zip_bytes = Vec::new();
        {
            let mut writer = zip::ZipWriter::new(Cursor::new(&mut zip_bytes));
            let options = zip::write::SimpleFileOptions::default();
            writer
                .start_file(crate::archive::ROOT_NAME, options)
                .unwrap();
            std::io::Write::write_all(&mut writer, part21).unwrap();
            writer.finish().unwrap();
        }
        let zip_summary = codec
            .inspect(&mut Cursor::new(&zip_bytes), &InspectOptions::default())
            .expect("inspect zip");
        let zip_dialects = codec
            .classify_dialects(&mut Cursor::new(&zip_bytes), &InspectOptions::default())
            .expect("classify zip");
        assert_eq!(zip_dialects.as_ref(), zip_summary.dialects());
    }

    #[test]
    fn yields_detection_for_ifc_schemas() {
        let codec = StepCodec::default();
        let comment = "/* ".to_owned() + &"c".repeat(1200) + " */\n";
        for schema in ["IFC2X3", "IFC4", "IFC4X3_ADD2"] {
            let source = format!(
                "ISO-10303-21;\nHEADER;\n{comment}FILE_DESCRIPTION(('View'),'2;1');\nFILE_NAME('','','','','','','');\nFILE_SCHEMA (('{schema}'));\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n"
            );
            assert_eq!(
                cadmpeg_test_support::detection::confidence(&codec, source.as_bytes()),
                Confidence::No,
                "{schema}"
            );
            assert!(!crate::archive::is_exchange_member(
                "model.ifc",
                Some(source.as_bytes())
            ));
        }
    }
}
