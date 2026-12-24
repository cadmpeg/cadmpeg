// SPDX-License-Identifier: Apache-2.0
//! The members of the feature scope base block before the state bytes of its
//! item tail (`f3d.md` §3.1, "Feature scope base block").

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::report::loss::LossNote;

use crate::bytes::{lp_utf16_bounded, take_reference, Reference};
use crate::loss::F3dLossCode;
use crate::records::entity_header::{
    DesignTimelineItemHistory, SegmentTypeData, DESIGN_MODULE_FUSION,
};
use crate::records::feature::scope_layout::sole;

const SCOPE_BASE_TYPE_GUID: &str = "A2052F46-21B4-4AAA-9AF1-C371F0AB6CAB";
const KEY_UNITS: usize = 36;
const TEXT_UNITS: usize = 256;

/// The blocks of one Design stream.
pub(super) struct ScopeBlocks {
    /// The version of the scope base type, and the zero bytes between the
    /// occurrence key and the reference count that it selects. `None` where
    /// the type table gives no one version with a specified layout.
    layout: Option<(u32, usize)>,
    /// The records whose types have the scope base type in their chain of
    /// base types.
    records: HashSet<u64>,
}

impl ScopeBlocks {
    pub(super) fn new(types: &[SegmentTypeData]) -> Self {
        let version = sole(types.iter().filter(|row| {
            row.module == DESIGN_MODULE_FUSION
                && row
                    .type_guid
                    .as_str()
                    .eq_ignore_ascii_case(SCOPE_BASE_TYPE_GUID)
        }))
        .map(|row| row.version);
        Self {
            layout: version.and_then(|version| match version {
                1 => Some((version, 1)),
                3 | 4 => Some((version, 3)),
                _ => None,
            }),
            records: scope_records(types),
        }
    }

    /// The history states of the timeline item `item`, whose record holds the
    /// bytes `head` before the state bytes of its tail and `previous_state`
    /// in the tail.
    pub(super) fn history(
        &self,
        item: u64,
        head: &[u8],
        previous_state: Option<u32>,
        assumed: &mut AssumedBlocks,
    ) -> Option<DesignTimelineItemHistory> {
        let (scope_base_version, key_zeros) =
            self.layout.filter(|_| self.records.contains(&item))?;
        let block = read(head, key_zeros)?;
        if scope_base_version != 4 {
            let items = assumed.versions.entry(scope_base_version).or_default();
            items.push(item);
        }
        if block.other_references {
            assumed.references.push(item);
        }
        let mut named = HashSet::from([item]);
        Some(DesignTimelineItemHistory {
            scope_base_version,
            state: block.state,
            associated_scopes: block
                .associated
                .into_iter()
                .filter(|record| self.records.contains(record) && named.insert(*record))
                .collect(),
            previous_state,
        })
    }
}

/// The items of one timeline whose blocks the decoder reads on an assumption
/// (DR-4533).
#[derive(Default)]
pub(super) struct AssumedBlocks {
    /// By a version of the scope base type other than 4.
    versions: BTreeMap<u32, Vec<u64>>,
    /// The items whose reference lists hold a null reference or a reference
    /// with a type GUID.
    references: Vec<u64>,
}

impl AssumedBlocks {
    pub(super) fn losses(self, stream: &str) -> Vec<LossNote> {
        let blocks = |items: &[u64]| {
            let items = items.iter().map(u64::to_string).collect::<Vec<_>>();
            format!(
                "the feature scope base blocks of timeline items {} of {stream}",
                items.join(", ")
            )
        };
        let layouts = self.versions.iter().map(|(version, items)| {
            let layout = if *version == 1 {
                "the layout of version 4 with one zero byte after the occurrence key"
            } else {
                "the layout of version 4"
            };
            format!(
                "{}, of version {version} of the base type, are assumed to have {layout}",
                blocks(items)
            )
        });
        let references = (!self.references.is_empty()).then(|| {
            format!(
                "the null references and the references with a type GUID in {} are assumed to have the forms that they have in the other reference lists of the Design segment",
                blocks(&self.references)
            )
        });
        layouts
            .chain(references)
            .map(|text| {
                F3dLossCode::HistoryStateInferred.note(format!("{text} (open item DR-4533)."))
            })
            .collect()
    }
}

/// The entities of the types of `types` whose chain of base types holds the
/// scope base type.
fn scope_records(types: &[SegmentTypeData]) -> HashSet<u64> {
    let mut derived = HashMap::<String, Vec<&SegmentTypeData>>::new();
    for row in types {
        if let Some(base) = row.base_type_guid.value() {
            derived
                .entry(base.as_str().to_ascii_uppercase())
                .or_default()
                .push(row);
        }
    }
    let mut records = HashSet::new();
    let mut bases = vec![SCOPE_BASE_TYPE_GUID.to_owned()];
    while let Some(base) = bases.pop() {
        for row in derived.remove(&base).unwrap_or_default() {
            records.extend(row.entities.values().copied());
            bases.push(row.type_guid.as_str().to_ascii_uppercase());
        }
    }
    records
}

/// The members of one block that the decoder keeps.
#[derive(Debug, PartialEq, Eq)]
struct Block {
    /// The current history state.
    state: Option<u32>,
    /// The targets of the associated references.
    associated: Vec<u64>,
    /// A reference list holds a null reference or one with a type GUID.
    other_references: bool,
}

/// The one block whose members before the state bytes end `head`.
fn read(head: &[u8], key_zeros: usize) -> Option<Block> {
    let length = u32::try_from(KEY_UNITS).ok()?.to_le_bytes();
    sole(memchr::memmem::find_iter(head, &length).filter_map(|at| read_at(head, at, key_zeros)))
}

/// The block whose occurrence key is at `at`.
fn read_at(bytes: &[u8], at: usize, key_zeros: usize) -> Option<Block> {
    let mut cursor = Cursor {
        bytes,
        at,
        other_references: false,
    };
    if !cadmpeg_core::text::is_guid_hyphenated(&cursor.text(KEY_UNITS..=KEY_UNITS)?) {
        return None;
    }
    cursor.zeros(key_zeros)?;
    cursor.references()?;
    let state = cursor.word()?;
    cursor.text(0..=TEXT_UNITS)?;
    if cursor.word()? == 0 {
        return None;
    }
    cursor.zeros(4)?;
    cursor.text(0..=TEXT_UNITS)?;
    let associated = cursor.references()?;
    (cursor.at == bytes.len()).then_some(Block {
        state: (state != u32::MAX).then_some(state),
        associated,
        other_references: cursor.other_references,
    })
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
    other_references: bool,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(count)?;
        let taken = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(taken)
    }

    fn zeros(&mut self, count: usize) -> Option<()> {
        self.take(count)?
            .iter()
            .all(|byte| *byte == 0)
            .then_some(())
    }

    fn word(&mut self) -> Option<u32> {
        View::u32_le_at(self.take(4)?, 0)
    }

    fn text(&mut self, units: std::ops::RangeInclusive<usize>) -> Option<String> {
        let (text, end) = lp_utf16_bounded(self.bytes, self.at, units)?;
        self.at = end;
        (!text.chars().any(char::is_control)).then_some(text)
    }

    /// A counted list of nullable references to records of the segment: the
    /// targets of those that are not null.
    fn references(&mut self) -> Option<Vec<u64>> {
        let mut targets = Vec::new();
        for _ in 0..self.word()? {
            match take_reference(self.bytes, &mut self.at)? {
                Reference::Null => self.other_references = true,
                Reference::Local {
                    target,
                    inline_type_guid,
                } if target != 0 => {
                    self.other_references |= inline_type_guid.is_some();
                    targets.push(target);
                }
                _ => return None,
            }
        }
        Some(targets)
    }
}

#[cfg(test)]
mod tests;
