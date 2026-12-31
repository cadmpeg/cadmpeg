// SPDX-License-Identifier: Apache-2.0
//! Inventor Protein package framing and inventory.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::num::NonZeroU32;

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::{CompoundSnapshot, CompoundStreamId};
use cadmpeg_container::{ArchiveSnapshot, EntryRecord, MemberPath};
use cadmpeg_core::decode::{u64_from_index, ArenaClass, ByteRange, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::unknown::part::outcome::PartOutcome;
use cadmpeg_ir::unknown::part::{Cause, GivenUpPart, Part};

use crate::layout::protein_header;
use crate::streams::stream_part;

#[derive(Debug)]
pub(crate) enum ProteinState<'a> {
    Absent,
    Empty {
        stream: CompoundStreamId,
    },
    Package(ProteinEnvelope<'a>),
    Malformed {
        stream: CompoundStreamId,
        detail: String,
    },
}

#[derive(Debug)]
pub(crate) struct ProteinEnvelope<'a> {
    pub(crate) stream: CompoundStreamId,
    pub(crate) declared_len: NonZeroU32,
    pub(crate) archive: ArchiveSnapshot<'a>,
    payload: View<'a>,
}

pub(crate) struct ProteinInstanceRecords {
    pub(crate) entry_name: String,
    pub(crate) records: Vec<cadmpeg_protein::DecodedRecord>,
    pub(crate) rejected: Vec<cadmpeg_protein::RejectedRecord>,
}

pub(crate) fn parse<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    streams: &mut StreamLedger<'a>,
) -> Result<ProteinState<'a>, CodecError> {
    let Some(stream) = snapshot.stream("Protein") else {
        return Ok(ProteinState::Absent);
    };
    Ok(
        match streams.read(
            ctx,
            snapshot,
            stream,
            stream_part(stream, "protein-stream"),
            |source| parse_stream(ctx, source),
        )? {
            Ok(ParsedProtein::Empty) => ProteinState::Empty {
                stream: stream.id(),
            },
            Ok(ParsedProtein::Package {
                declared_len,
                archive,
                payload,
            }) => ProteinState::Package(ProteinEnvelope {
                stream: stream.id(),
                declared_len,
                archive,
                payload,
            }),
            Err(error) => ProteinState::Malformed {
                stream: stream.id(),
                detail: crate::issue_detail(error)?,
            },
        },
    )
}

enum ParsedProtein<'a> {
    Empty,
    Package {
        declared_len: NonZeroU32,
        archive: ArchiveSnapshot<'a>,
        payload: View<'a>,
    },
}

fn parse_stream<'a>(
    ctx: &DecodeContext<'a>,
    source: cadmpeg_core::decode::View<'a>,
) -> Result<ParsedProtein<'a>, CodecError> {
    let mut header = source;
    let declared_len = header.req_u32_le()?;
    let Some(declared_len) = NonZeroU32::new(declared_len) else {
        if source.window().len() != protein_header::LEN {
            return Err(CodecError::Malformed(
                "empty Inventor Protein stream has trailing bytes".into(),
            ));
        }
        return Ok(ParsedProtein::Empty);
    };
    let payload_len = source
        .window()
        .len()
        .checked_sub(protein_header::LEN)
        .ok_or_else(|| CodecError::truncated(source.location_at(source.end()), "Protein header"))?;
    if usize::try_from(declared_len.get())
        .map_err(|_| CodecError::Malformed("Inventor numeric value exceeds target range".into()))?
        != payload_len
    {
        return Err(CodecError::malformed(format_args!(
            "Inventor Protein declares {declared_len} bytes but stores {payload_len}"
        )));
    }
    let payload_start = source
        .start()
        .checked_add(protein_header::LEN)
        .ok_or_else(|| CodecError::Malformed("Inventor Protein payload offset overflows".into()))?;
    let payload = source
        .child(payload_start, source.end())
        .ok_or_else(|| CodecError::Malformed("Inventor Protein payload range is invalid".into()))?;
    let archive = ArchiveSnapshot::new(ctx, payload)?;
    Ok(ParsedProtein::Package {
        declared_len,
        archive,
        payload,
    })
}

pub(crate) fn fuzz_parse_stream(ctx: &DecodeContext<'_>, source: View<'_>) {
    let _probe = parse_stream(ctx, source);
}

#[derive(Default)]
pub(crate) struct ProteinInstances<'a> {
    pub(crate) members: Vec<ProteinInstanceRecords>,
    pub(crate) definitions: cadmpeg_protein::catalog::DefinitionCatalog,
    outcomes: Vec<PartOutcome<'a>>,
}

impl ProteinInstances<'_> {
    pub(crate) fn give_ups(&self, ctx: &DecodeContext<'_>) -> Result<Vec<GivenUpPart>, CodecError> {
        let mut parts = Vec::new();
        for outcome in &self.outcomes {
            parts.extend(outcome.give_up(ctx, true)?);
        }
        Ok(parts)
    }
}

impl<'a> ProteinState<'a> {
    pub(crate) fn read_instances(
        &self,
        ctx: &DecodeContext<'a>,
    ) -> Result<ProteinInstances<'a>, CodecError> {
        match self {
            Self::Package(package) => decode_instances_from(ctx, &package.archive, package.payload),
            Self::Absent | Self::Empty { .. } | Self::Malformed { .. } => {
                Ok(ProteinInstances::default())
            }
        }
    }
}

pub(crate) fn entry_id(ordinal: usize) -> String {
    format!("inventor:protein:entry#{ordinal}")
}

fn decode_instances_from<'a>(
    ctx: &DecodeContext<'a>,
    archive: &ArchiveSnapshot<'a>,
    payload: View<'a>,
) -> Result<ProteinInstances<'a>, CodecError> {
    enum NonSchemaMember {
        Instances(cadmpeg_protein::DecodeOutcome),
        Definitions(cadmpeg_protein::catalog::DefinitionCatalog),
    }

    let mut output = ProteinInstances::default();
    if let Some(reason) = archive.recovery_reason() {
        let (offset, bytes) = archive
            .recovery_tail()
            .and_then(|range| member_bytes(payload, range))
            .unwrap_or((u64_from_index(payload.window().len()), &[]));
        let part = Part::at(
            "inventor",
            "protein-directory",
            offset,
            bytes,
            [ArenaClass::Model],
        )
        .in_stream(cadmpeg_ir::stream_name!("inventor:Protein:zip"));
        output
            .outcomes
            .push(PartOutcome::damaged(part, &CodecError::malformed(reason)));
    }
    let mut catalog = cadmpeg_protein::SchemaCatalog::default();
    let members = archive.entries().iter().enumerate();
    for (ordinal, entry) in members
        .clone()
        .filter(|(_, entry)| cadmpeg_protein::is_schema_entry(&entry.name))
    {
        let (outcome, _) = read_member(ctx, archive, payload, ordinal, entry, || {
            catalog.read_member(ctx, archive, entry).map(Some)
        })?;
        output.outcomes.push(outcome);
    }
    for (ordinal, entry) in
        members.filter(|(_, entry)| !cadmpeg_protein::is_schema_entry(&entry.name))
    {
        let (outcome, decoded) = read_member(ctx, archive, payload, ordinal, entry, || {
            if entry.name.ends_with("DefinitionIteratorProperties.bin") {
                let bytes = archive.open(ctx, &entry.name)?;
                let frames = cadmpeg_protein::framing::record_frames(bytes.window())?;
                return cadmpeg_protein::catalog::decode_definition_catalog(&frames)
                    .map(|catalog| Some(NonSchemaMember::Definitions(catalog)));
            }
            if !entry.name.ends_with("InstanceProperties.bin") {
                return Ok(None);
            }
            let instance = archive.open(ctx, &entry.name)?;
            let frames = cadmpeg_protein::framing::record_frames(instance.window())?;
            if catalog.is_empty() {
                return Ok(None);
            }
            cadmpeg_protein::decode_frames(ctx, &mut catalog, &frames)
                .map(|decoded| Some(NonSchemaMember::Instances(decoded)))
        })?;
        output.outcomes.push(outcome);
        match decoded {
            Some(NonSchemaMember::Instances(decoded)) => {
                output.members.push(ProteinInstanceRecords {
                    entry_name: entry.name.clone(),
                    records: decoded.records,
                    rejected: decoded.rejected,
                });
            }
            Some(NonSchemaMember::Definitions(definitions)) => {
                output.definitions.merge(definitions);
            }
            None => {}
        }
    }
    Ok(output)
}

fn read_member<'a, T>(
    ctx: &DecodeContext<'a>,
    archive: &ArchiveSnapshot<'a>,
    payload: View<'a>,
    ordinal: usize,
    entry: &EntryRecord,
    read: impl FnOnce() -> Result<Option<T>, CodecError>,
) -> Result<(PartOutcome<'a>, Option<T>), CodecError> {
    let part = member_part(payload, ordinal, entry)?;
    if let Err(error) = archive.validate_member(&entry.name) {
        return Ok((PartOutcome::damaged(part, &error), None));
    }
    let (outcome, value) = match ctx.run_part(|| {
        if MemberPath::of(&entry.name) == MemberPath::Unsafe {
            return Err(CodecError::malformed(format_args!(
                "Inventor Protein package has unsafe entry name {:?}",
                entry.name
            )));
        }
        read()
    })? {
        Ok(Some(value)) => (PartOutcome::admitted(part), Some(value)),
        Ok(None) => (PartOutcome::inventory(part), None),
        Err(error) => (PartOutcome::refused(part, Cause::Unreadable, &error), None),
    };
    Ok((outcome, value))
}

fn member_part<'a>(
    payload: View<'a>,
    ordinal: usize,
    entry: &EntryRecord,
) -> Result<Part<'a>, CodecError> {
    let (offset, bytes) = match entry.evidence(payload) {
        Some(stored) => {
            let offset =
                u64_from_index(stored.start().checked_sub(payload.start()).ok_or_else(|| {
                    CodecError::malformed("Inventor Protein member precedes payload start")
                })?);
            (offset, stored.window())
        }
        None => (entry.declaration_range().start, &[][..]),
    };
    Ok(Part::at(
        "inventor",
        "protein-member",
        offset,
        bytes,
        [ArenaClass::Model],
    )
    .named(&entry.name)
    .in_stream(cadmpeg_ir::stream_name!("inventor:Protein:zip"))
    .contained_in(Identity::new(entry_id(ordinal))?)
    .digest_only())
}

fn member_bytes(payload: View<'_>, span: ByteRange) -> Option<(u64, &[u8])> {
    let start = usize::try_from(span.start).ok()?;
    let end = usize::try_from(span.end).ok()?;
    Some((span.start, payload.window().get(start..end)?))
}

#[cfg(test)]
mod tests {
    use crate::test_support::test_fixtures::paged_instance;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use cadmpeg_test_support::bytes::push_lp;
    use cadmpeg_test_support::zip_fixture;

    use super::{decode_instances_from, parse_stream, ParsedProtein, ProteinInstances};
    use cadmpeg_core::decode::DecodeContext;
    use cadmpeg_core::decode::View;

    #[test]
    fn protein_rejects_length_mismatch_before_indexing() {
        let mut mismatch = 5_u32.to_le_bytes().to_vec();
        mismatch.extend_from_slice(b"four");
        with_stream(&mismatch, |ctx, root| {
            assert!(parse_stream(ctx, root).is_err());
        });
    }

    const SIMPLE_SCHEMA: &[u8] =
        br#"<Schema><UID val="SimpleSchema"/><String id="comment"/></Schema>"#;

    fn simple_instance() -> Vec<u8> {
        let mut record = Vec::new();
        for value in ["SimpleSchema", "asset-guid", "Simple", ""] {
            push_lp(&mut record, value);
        }
        push_lp(&mut record, "x".repeat(160));
        paged_instance(&record)
    }

    fn package_stream(entries: &[(&str, &[u8])]) -> Vec<u8> {
        length_prefixed(&zip_fixture::stored_archive(entries))
    }

    fn length_prefixed(zip: &[u8]) -> Vec<u8> {
        let mut bytes = (u32::try_from(zip.len()).expect("fixture value fits u32"))
            .to_le_bytes()
            .to_vec();
        bytes.extend_from_slice(zip);
        bytes
    }

    fn package_instances<'a>(ctx: &DecodeContext<'a>, root: View<'a>) -> ProteinInstances<'a> {
        let ParsedProtein::Package {
            archive, payload, ..
        } = parse_stream(ctx, root).expect("synthetic Protein package parses")
        else {
            panic!("package state")
        };
        decode_instances_from(ctx, &archive, payload).expect("instances decode")
    }

    #[test]
    fn protein_semantic_issue_is_retained() {
        let schema = br#"<Schema><UID val="SimpleSchema"/><String id="comment"/></Schema>"#;
        let bytes = package_stream(&[
            ("Schemas/SimpleSchema.xml", schema),
            ("AssetData/InstanceProperties.bin", b"bad"),
        ]);
        let arena = DecodeArena::new();
        let (setup, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("package context");
        let result = package_instances(&setup, root);
        assert!(result.members.is_empty());
        let parts = result.give_ups(&setup).expect("member reports");
        let [issue] = parts.as_slice() else {
            panic!("one unreadable ZIP member");
        };
        assert_eq!(
            issue.loss().code,
            cadmpeg_ir::unknown::part::Cause::Unreadable.kind()
        );
    }

    #[test]
    fn protein_instance_past_the_zstd_window_allowance_is_an_issue_without_a_refusal() {
        let schema = br#"<Schema><UID val="SimpleSchema"/><String id="comment"/></Schema>"#;
        let zip = zip_fixture::archive(&[
            zip_fixture::RawEntry::stored("Schemas/SimpleSchema.xml", schema),
            zip_fixture::RawEntry::compressed(
                "AssetData/InstanceProperties.bin",
                zip_fixture::ZSTD,
                &zip_fixture::zstd_streamed_frame(27, b"instance"),
                b"instance",
            ),
        ]);
        let bytes = length_prefixed(&zip);
        let arena = DecodeArena::new();
        let (setup, root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("package context");
        let result = package_instances(&setup, root);
        assert!(result.members.is_empty());
        let parts = result.give_ups(&setup).expect("member reports");
        let [issue] = parts.as_slice() else {
            panic!("one undecoded ZIP member");
        };
        let issue = issue.loss();
        assert_eq!(
            issue.code,
            cadmpeg_ir::unknown::part::Cause::Undecoded.kind()
        );
        assert!(
            issue.message.contains("per-expansion allowance"),
            "{issue:?}"
        );
        assert_eq!(setup.resource_refusal(), None);
        assert!(setup.finish_session().is_ok());
    }

    #[test]
    fn inventor_package_retains_rejected_instance_positions() {
        let mut instance = simple_instance();
        let malformed = paged_instance(&[0xff; 160]);
        instance.extend_from_slice(&malformed[16..]);
        let bytes = package_stream(&[
            ("Schemas/SimpleSchema.xml", SIMPLE_SCHEMA),
            ("AssetData/InstanceProperties.bin", &instance),
        ]);
        with_stream(&bytes, |ctx, root| {
            let instances = package_instances(ctx, root).members;
            assert_eq!(instances[0].records.len(), 1);
            assert_eq!(instances[0].rejected.len(), 1);
            assert_eq!(instances[0].rejected[0].ordinal, 1);
        });
    }

    fn with_stream(
        bytes: &[u8],
        test: impl for<'a> FnOnce(&DecodeContext<'a>, cadmpeg_core::decode::View<'a>),
    ) {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())
            .expect("synthetic Protein stream fits policy");
        test(&ctx, root);
    }
}
