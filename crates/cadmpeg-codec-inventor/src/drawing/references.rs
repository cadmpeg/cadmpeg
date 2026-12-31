// SPDX-License-Identifier: Apache-2.0
//! Drawing references through the segment, revision, and external-entry tables.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::native::bytes::NativeBytes;
use serde::{Deserialize, Serialize};

use crate::layout::{
    meta_external_reference as external, meta_external_revision as revision,
    meta_segment_pair as pair,
};
use crate::pmdc::PmDcReference;
use crate::reader;
use crate::records::{reference_section_count, ReferenceTable};
use crate::rse::SegmentMeta;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Pair {
    pub(crate) segment_id: NativeBytes<[u8; 16]>,
    revision_id: NativeBytes<[u8; 16]>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Revision {
    #[serde(rename = "revision_id")]
    identifier: NativeBytes<[u8; 16]>,
    segment_pair_index: u16,
    reference_count: u16,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct External {
    revision_word: u32,
    pub(crate) key_extension: u16,
    pub(crate) header_id: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Tables {
    pub(crate) id: String,
    #[serde(with = "super::token_wire")]
    pub(crate) segment_token: IdentityKey,
    pub(crate) segment_id: NativeBytes<[u8; 16]>,
    pub(crate) counts: [u32; 3],
    pub(crate) payloads: [Option<NativeBytes>; 3],
    pub(crate) pairs: Vec<Pair>,
    pub(crate) revisions: Vec<Revision>,
    pub(crate) external: Vec<External>,
}

impl Tables {
    pub(super) fn read(
        ctx: &DecodeContext<'_>,
        token: &IdentityKey,
        meta: &SegmentMeta<'_>,
    ) -> Result<Self, CodecError> {
        let [pairs, revisions, external] = &meta.tables.references;
        let (pair_rows, pair_payload) = retained(ctx, pairs, read_pairs)?;
        let (revision_rows, revision_payload) = retained(ctx, revisions, read_revisions)?;
        let (external_rows, external_payload) = retained(ctx, external, read_external)?;
        Ok(Self {
            id: format!("inventor:drawing:reference-tables#{token}"),
            segment_token: token.clone(),
            segment_id: meta.segment_id.into(),
            counts: [
                pairs.declared_count,
                revisions.declared_count,
                external.declared_count,
            ],
            payloads: [pair_payload, revision_payload, external_payload],
            pairs: pair_rows,
            revisions: revision_rows,
            external: external_rows,
        })
    }

    pub(crate) fn valid(&self, ctx: &DecodeContext<'_>) -> Result<bool, CodecError> {
        if self.id != format!("inventor:drawing:reference-tables#{}", self.segment_token) {
            return Ok(false);
        }
        let [pairs, revisions, external] = self.payloads.each_ref();
        Ok(table_matches(
            ctx,
            self.counts[0],
            pairs.as_ref(),
            &self.pairs,
            pair::LEN,
            read_pairs,
        )? && table_matches(
            ctx,
            self.counts[1],
            revisions.as_ref(),
            &self.revisions,
            revision::LEN,
            read_revisions,
        )? && table_matches(
            ctx,
            self.counts[2],
            external.as_ref(),
            &self.external,
            external::LEN,
            read_external,
        )?)
    }

    fn resolve(&self, reference: PmDcReference) -> Result<(&Pair, &External), LinkFailure> {
        if reference.qualified() {
            return Err(LinkFailure::Invalid);
        }
        let index = reference
            .index()
            .checked_sub(1)
            .ok_or(LinkFailure::Invalid)?;
        let external = self.entry(2, &self.external, index)?;
        if external.revision_word > u32::from(u16::MAX) || external.key_extension != 0 {
            return Err(LinkFailure::Invalid);
        }
        let revision = self.entry(1, &self.revisions, external.revision_word)?;
        let pair = self.entry(0, &self.pairs, u32::from(revision.segment_pair_index))?;
        Ok((pair, external))
    }

    pub(super) fn revision_counts_valid(&self) -> bool {
        if self.payloads[1].is_none() || self.payloads[2].is_none() {
            return true;
        }
        let mut counts = std::collections::HashMap::<u32, u32>::new();
        for entry in &self.external {
            let Ok(index) = usize::try_from(entry.revision_word) else {
                return false;
            };
            if index >= self.revisions.len() {
                return false;
            }
            let count = counts.entry(entry.revision_word).or_insert(0);
            let Some(next) = count.checked_add(1) else {
                return false;
            };
            *count = next;
        }
        self.revisions.iter().enumerate().all(|(index, revision)| {
            let count = u32::try_from(index)
                .ok()
                .and_then(|key| counts.get(&key).copied())
                .unwrap_or(0);
            u32::from(revision.reference_count) == count
        })
    }

    fn entry<'r, T>(
        &self,
        section: usize,
        rows: &'r [T],
        index: u32,
    ) -> Result<&'r T, LinkFailure> {
        if index >= self.counts[section] {
            return Err(LinkFailure::Invalid);
        }
        if self.payloads[section].is_none() {
            return Err(LinkFailure::Unread([7, 8, 10][section]));
        }
        usize::try_from(index)
            .ok()
            .and_then(|at| rows.get(at))
            .ok_or(LinkFailure::Invalid)
    }
}

#[derive(Debug)]
enum LinkFailure {
    Unread(u8),
    Invalid,
}

fn retained<T>(
    ctx: &DecodeContext<'_>,
    table: &ReferenceTable<'_>,
    read: impl FnOnce(&DecodeContext<'_>, usize, View<'_>) -> Result<Vec<T>, CodecError>,
) -> Result<(Vec<T>, Option<NativeBytes>), CodecError> {
    let Some(count) = table.count else {
        return Ok((Vec::new(), None));
    };
    let rows = read(ctx, count, table.payload)?;
    let mut bytes = ctx.alloc_filled(
        table.payload.remaining(),
        0_u8,
        "retain drawing reference table",
    )?;
    bytes.copy_from_slice(table.payload.unread());
    Ok((rows, Some(bytes.into())))
}

fn table_matches<T: PartialEq>(
    ctx: &DecodeContext<'_>,
    count: u32,
    payload: Option<&NativeBytes>,
    rows: &[T],
    width: usize,
    read: impl FnOnce(&DecodeContext<'_>, usize, View<'_>) -> Result<Vec<T>, CodecError>,
) -> Result<bool, CodecError> {
    let Some(payload) = payload else {
        return Ok(rows.is_empty());
    };
    let view = View::over_retained(payload);
    let Ok(count) = reference_section_count(count, view, width) else {
        return Ok(false);
    };
    Ok(readable(read(ctx, count, view))?.is_some_and(|parsed| parsed == rows))
}

fn read_entries<T: Clone>(
    ctx: &DecodeContext<'_>,
    count: usize,
    mut payload: View<'_>,
    initial: T,
    mut read: impl FnMut(&mut View<'_>) -> Result<T, CodecError>,
) -> Result<Vec<T>, CodecError> {
    let mut entries = ctx.alloc_filled(count, initial, "retain drawing reference entries")?;
    for target in &mut entries {
        *target = read(&mut payload)?;
    }
    Ok(entries)
}

fn read_pairs(
    ctx: &DecodeContext<'_>,
    count: usize,
    payload: View<'_>,
) -> Result<Vec<Pair>, CodecError> {
    read_entries(ctx, count, payload, Pair::default(), |view| {
        Ok(Pair {
            segment_id: reader::array(view, "drawing reference segment")?.into(),
            revision_id: reader::array(view, "drawing reference revision")?.into(),
        })
    })
}

fn read_revisions(
    ctx: &DecodeContext<'_>,
    count: usize,
    payload: View<'_>,
) -> Result<Vec<Revision>, CodecError> {
    read_entries(ctx, count, payload, Revision::default(), |view| {
        Ok(Revision {
            identifier: reader::array(view, "drawing revision identifier")?.into(),
            segment_pair_index: reader::u16(view, "drawing revision segment index")?,
            reference_count: reader::u16(view, "drawing revision reference count")?,
        })
    })
}

fn read_external(
    ctx: &DecodeContext<'_>,
    count: usize,
    payload: View<'_>,
) -> Result<Vec<External>, CodecError> {
    read_entries(ctx, count, payload, External::default(), |view| {
        Ok(External {
            revision_word: reader::u32(view, "drawing external revision index")?,
            key_extension: reader::u16(view, "drawing external key extension")?,
            header_id: reader::u16(view, "drawing external header identifier")?,
        })
    })
}

pub(super) fn refused_link<'r>(
    record: &super::Record,
    refused: &'r std::collections::BTreeMap<(String, u32), String>,
    tables: &[Tables],
    failed_sections: &'r std::collections::BTreeMap<(String, u8), String>,
) -> Option<&'r str> {
    let token = record.segment_token.as_str();
    match &record.fields {
        super::records::Fields::Sheet {
            views,
            auxiliary_lists,
            ..
        } => views
            .references()
            .iter()
            .chain(auxiliary_lists[2].references())
            .filter(|reference| reference.qualified())
            .filter_map(|reference| reference.record_ordinal())
            .find_map(|ordinal| refused.get(&(token.to_owned(), ordinal)))
            .map(String::as_str),
        super::records::Fields::CachedView { view, .. } => {
            let table = tables
                .iter()
                .find(|table| table.segment_token.as_str() == token)?;
            let Err(LinkFailure::Unread(section)) = table.resolve(*view) else {
                return None;
            };
            failed_sections
                .get(&(token.to_owned(), section))
                .map(String::as_str)
        }
        super::records::Fields::View { .. } | super::records::Fields::ModelReference { .. } => None,
    }
}

#[cfg(test)]
fn record_links_are_valid(
    record: &super::Record,
    tables: &[Tables],
    records: &[super::Record],
) -> bool {
    link_validator(tables, records)(record)
}

pub(super) fn link_validator<'a>(
    tables: &'a [Tables],
    records: &'a [super::Record],
) -> impl Fn(&super::Record) -> bool + 'a {
    let views_by_key = cadmpeg_core::decode::unique_keys(records.iter().map(|record| {
        (
            record.segment_token.as_str(),
            record.ordinal,
            record.type_id.as_str(),
        )
    }));
    let headers = cadmpeg_core::decode::unique_keys(records.iter().filter_map(|record| {
        let (0, id) = record.definition_header()? else {
            return None;
        };
        Some((record.segment_token.as_str(), id))
    }));
    let view_type = crate::pmdc::type_id_string(super::records::VIEW);
    let alternate_view_type = crate::pmdc::type_id_string(super::records::ALTERNATE_VIEW);
    let valid_revisions: std::collections::HashSet<&str> = tables
        .iter()
        .filter(|table| table.revision_counts_valid())
        .map(|table| table.segment_token.as_str())
        .collect();
    move |record| {
        if let super::records::Fields::Sheet {
            views,
            auxiliary_lists,
            ..
        } = &record.fields
        {
            let local_view = |reference: &PmDcReference, type_id: &str| {
                reference.qualified()
                    && reference.record_ordinal().is_some_and(|ordinal| {
                        views_by_key.contains(&(record.segment_token.as_str(), ordinal, type_id))
                    })
            };
            return views
                .references()
                .iter()
                .all(|reference| local_view(reference, &view_type))
                && auxiliary_lists[2]
                    .references()
                    .iter()
                    .all(|reference| local_view(reference, &alternate_view_type));
        }
        let super::records::Fields::CachedView { view, .. } = record.fields else {
            return true;
        };
        let mut sources = tables
            .iter()
            .filter(|table| table.segment_token == record.segment_token);
        let Some(source) = sources.next() else {
            return false;
        };
        if sources.next().is_some() {
            return false;
        }
        if !valid_revisions.contains(source.segment_token.as_str()) {
            return false;
        }
        let Ok((pair, external)) = source.resolve(view) else {
            return false;
        };
        let mut targets = tables
            .iter()
            .filter(|table| table.segment_id == pair.segment_id);
        let Some(target) = targets.next() else {
            return false;
        };
        if targets.next().is_some() {
            return false;
        }
        headers.contains(&(target.segment_token.as_str(), external.header_id))
    }
}

#[cfg(test)]
mod tests;
