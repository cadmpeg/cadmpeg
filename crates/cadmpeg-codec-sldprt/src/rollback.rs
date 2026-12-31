// SPDX-License-Identifier: Apache-2.0
//! The rollback position of a part's feature tree (`docs/formats/sldprt.md`
//! §3.4): the current mark of the active configuration's partition against
//! the mark each feature's `moPMarkRecord_c` names.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_parasolid::deltas::replay::{MainLineError, MarkLine};
use cadmpeg_parasolid::records::DeltasRecords;

use crate::ascii_case::contains_ascii_case_insensitive;
use crate::carchive::reader::MarkOwner;
use crate::container::{section_payload, section_stem, ContainerScan};
use crate::layout::pmark_record_head as head;
use crate::loss::SldprtLossCode;
use crate::records::FeatureInputLane;
use crate::sole::sole;

use crate::word::{class_tag_at, class_tag_bytes};

#[cfg(test)]
mod tests;

const MARK_CLASS: &str = "moPMarkRecord_c";
const PARTITION_SUFFIX: &str = "-partition";
const RESOLVED_FEATURES_SUFFIX: &str = "-ResolvedFeatures";
const RANGE_FORM_WORD: u32 = 1;
/// The map count u32 and the u16 that open a `ResolvedFeatures` stream.
const RESOLVED_FEATURES_HEAD: usize = 6;

pub(crate) type MarkOwners = HashMap<String, HeldMarks>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HeldMarks {
    pub(crate) owners: Vec<MarkOwner>,
    pub(crate) complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reading {
    End {
        last: String,
        recorded: BTreeSet<String>,
    },
    RolledBack {
        after: String,
        later: Vec<String>,
        recorded: BTreeSet<String>,
    },
    Unread(Unread),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unread {
    NoPartitionSite,
    NoDeltasTransmit,
    NoCurrentMark,
    NoFeatureStreams,
    ClassMapUnreconciled,
    /// The class map declares no `moPMarkRecord_c`, and no single class token
    /// opens the records of the marks.
    NoMarkClass,
    NoMarkRecord,
    AfterLastFeature {
        current: u32,
        last: u32,
    },
    NoFeatureMark {
        current: u32,
    },
    LaterMarkOnMainLine {
        current: u32,
    },
    MainLineBroken {
        current: u32,
        error: MainLineError,
    },
    HolderUnresolved {
        current: u32,
    },
    FeatureUnresolved {
        name: String,
    },
    FeatureOutOfOrder {
        name: String,
    },
    UnrecordedFeature {
        name: String,
    },
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoPartitionSite => f.write_str("no partition site of the active configuration"),
            Self::NoDeltasTransmit => f.write_str("the partition section holds no deltas transmit"),
            Self::NoCurrentMark => f.write_str("the deltas transmit frames no current mark"),
            Self::NoFeatureStreams => {
                f.write_str("the configuration has no object stream or feature stream")
            }
            Self::ClassMapUnreconciled => f.write_str(
                "the configuration's class map does not reconcile with its feature stream, and no \
                 single class token opens records of its marks",
            ),
            Self::NoMarkClass => write!(
                f,
                "the class map declares no {MARK_CLASS}, and no single class token opens records of \
                 its marks"
            ),
            Self::NoMarkRecord => write!(f, "the feature stream holds no {MARK_CLASS} record"),
            Self::AfterLastFeature { current, last } => write!(
                f,
                "current mark {current} follows the last feature mark {last} on the main line, and an \
                 earlier feature names a mark off that line"
            ),
            Self::NoFeatureMark { current } => {
                write!(f, "current mark {current} is the mark of no feature")
            }
            Self::LaterMarkOnMainLine { current } => write!(
                f,
                "a feature after the one at current mark {current} names a main-line mark"
            ),
            Self::MainLineBroken { current, error } => write!(
                f,
                "the main line from current mark {current} does not reach the initial mark: {error}"
            ),
            Self::HolderUnresolved { current } => write!(
                f,
                "the archive walk names no feature for a mark record from current mark {current} on"
            ),
            Self::FeatureUnresolved { name } => {
                write!(f, "feature {name} names no single timeline feature")
            }
            Self::FeatureOutOfOrder { name } => write!(
                f,
                "feature {name} precedes the rolled-back feature in the timeline"
            ),
            Self::UnrecordedFeature { name } => write!(
                f,
                "feature {name} after the feature at the current mark holds no mark record"
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MarkRecord {
    pub(crate) at: usize,
    pub(crate) mark: u32,
    pub(crate) valid: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MarkClass {
    Mapped(u32),
    /// The class map of a class-index scan that ended before the count its
    /// `ResolvedFeatures` stream states names the class at this index, which
    /// is also the index whose records name the main-line marks.
    Confirmed(u32),
    Scanned(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MarkChain {
    pub(crate) current: u32,
    pub(crate) main: Vec<u32>,
    pub(crate) broken: Option<MainLineError>,
}

pub(crate) type StoredMarks<'a> = BTreeMap<String, StoredSite<'a>>;

pub(crate) struct StoredSite<'a> {
    pub(crate) frame: DeltasRecords<'a>,
    pub(crate) chain: Option<MarkChain>,
    pub(crate) marks: Result<SiteRecords, Unread>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SiteRecords {
    pub(crate) configuration: String,
    pub(crate) records: Vec<MarkRecord>,
    pub(crate) inferred: bool,
    pub(crate) lane: Option<String>,
}

pub(crate) fn stored_marks<'a>(
    ctx: &DecodeContext<'_>,
    scan: &'a ContainerScan<'_>,
    lanes: &[FeatureInputLane],
    owners: &MarkOwners,
    active_only: bool,
) -> Result<StoredMarks<'a>, CodecError> {
    let active = crate::container::select_active_parasolid_site(scan).map(|site| site.site_key());
    let mut stored = BTreeMap::new();
    for section in scan.sections() {
        let key = section.site_key();
        let name = section.name();
        let selected = active.as_ref() == Some(&key);
        if !selected && (active_only || !name.is_some_and(crate::container::is_partition_section)) {
            continue;
        }
        let Some(deltas) = section
            .ps_streams()
            .iter()
            .find(|stream| contains_ascii_case_insensitive(&stream.header.description, "deltas"))
        else {
            continue;
        };
        let Some(frame) = readable(DeltasRecords::read(&deltas.payload))? else {
            continue;
        };
        let chain = mark_chain(&frame);
        let marks = match (&chain, name) {
            (Some(chain), Some(name)) => {
                site_marks(ctx, scan, name, chain, owners)?.map(|marks| SiteRecords {
                    lane: lanes
                        .iter()
                        .find(|lane| lane.native_payload.as_slice() == marks.resolved)
                        .map(|lane| lane.id.clone()),
                    configuration: marks.configuration,
                    records: marks.records,
                    inferred: marks.inferred,
                })
            }
            (None, _) => Err(Unread::NoCurrentMark),
            (_, None) => Err(Unread::NoFeatureStreams),
        };
        stored.insert(
            key,
            StoredSite {
                frame,
                chain,
                marks,
            },
        );
    }
    Ok(stored)
}

pub(crate) fn read(
    scan: &ContainerScan<'_>,
    owners: &MarkOwners,
    stored: &StoredMarks<'_>,
    losses: &mut Vec<LossNote>,
) -> Reading {
    let Some(site) = crate::container::select_active_parasolid_site(scan) else {
        return Reading::Unread(Unread::NoPartitionSite);
    };
    let Some(site) = stored.get(&site.site_key()) else {
        let reason = if site
            .section
            .ps_streams()
            .iter()
            .any(|stream| contains_ascii_case_insensitive(&stream.header.description, "deltas"))
        {
            Unread::NoCurrentMark
        } else {
            Unread::NoDeltasTransmit
        };
        return Reading::Unread(reason);
    };
    let marks = match &site.marks {
        Ok(marks) => marks,
        Err(unread) => return Reading::Unread(unread.clone()),
    };
    let Some(chain) = &site.chain else {
        return Reading::Unread(Unread::NoCurrentMark);
    };
    if marks.inferred {
        losses.push(mark_class_inferred(&marks.configuration));
    }
    let owners = owners
        .get(&marks.configuration.to_ascii_lowercase())
        .map(|held| held.owners.as_slice())
        .unwrap_or_default();
    join(chain, &marks.records, owners)
}

struct SiteMarks<'s> {
    configuration: String,
    resolved: &'s [u8],
    records: Vec<MarkRecord>,
    inferred: bool,
}

fn site_marks<'s>(
    ctx: &DecodeContext<'_>,
    scan: &'s ContainerScan<'_>,
    partition: &str,
    chain: &MarkChain,
    owners: &MarkOwners,
) -> Result<Result<SiteMarks<'s>, Unread>, CodecError> {
    let Some(configuration) = section_stem(partition, PARTITION_SUFFIX) else {
        return Ok(Err(Unread::NoFeatureStreams));
    };
    let (Some(config), Some(resolved)) = (
        section_payload(scan, &configuration),
        section_payload(scan, &format!("{configuration}{RESOLVED_FEATURES_SUFFIX}")),
    ) else {
        return Ok(Err(Unread::NoFeatureStreams));
    };
    if let Some(held) = owners
        .get(&configuration.to_ascii_lowercase())
        .filter(|held| held.complete)
    {
        let records = walked_marks(resolved, &held.owners);
        if !records.is_empty() {
            return Ok(Ok(SiteMarks {
                configuration,
                resolved,
                records,
                inferred: false,
            }));
        }
    }
    let count = crate::archive::resolved_count(resolved);
    let (map, early) = match count {
        Some(count) => match crate::archive::scan_class_index(config, count, resolved, ctx)? {
            crate::archive::ClassIndexScan::Reconciled(map) => (Some(map.classes), None),
            crate::archive::ClassIndexScan::Ended { classes, .. } => (None, Some(classes)),
        },
        None => (None, None),
    };
    let (index, inferred) =
        match mark_class_index(map.as_ref(), early.as_ref(), count, resolved, chain) {
            Ok(MarkClass::Mapped(index) | MarkClass::Confirmed(index)) => (index, false),
            Ok(MarkClass::Scanned(index)) => (index, true),
            Err(unread) => return Ok(Err(unread)),
        };
    Ok(Ok(SiteMarks {
        records: mark_records(resolved, index),
        configuration,
        resolved,
        inferred,
    }))
}

pub(crate) fn mark_class_inferred(configuration: &str) -> LossNote {
    SldprtLossCode::HistoryRollbackMarkClassInferred.note(format!(
        "The {MARK_CLASS} class of {configuration} is the class token whose records name the \
         most main-line marks; the configuration's class map gives no such index."
    ))
}

fn mark_chain(records: &DeltasRecords<'_>) -> Option<MarkChain> {
    let line = MarkLine::read(records)?;
    let main: Vec<u32> = line.marks.iter().map(|mark| mark.identifier()).collect();
    Some(MarkChain {
        current: *main.first()?,
        main,
        broken: line.broken,
    })
}

fn mark_class_index(
    map: Option<&BTreeMap<u32, String>>,
    early: Option<&BTreeMap<u32, String>>,
    count: Option<u32>,
    resolved: &[u8],
    chain: &MarkChain,
) -> Result<MarkClass, Unread> {
    if let Some(index) = mark_class_in(map) {
        return Ok(MarkClass::Mapped(index));
    }
    let scanned = token_naming_marks(resolved, count, chain).ok_or(if map.is_some() {
        Unread::NoMarkClass
    } else {
        Unread::ClassMapUnreconciled
    })?;
    Ok(if mark_class_in(early) == Some(scanned) {
        MarkClass::Confirmed(scanned)
    } else {
        MarkClass::Scanned(scanned)
    })
}

fn mark_class_in(map: Option<&BTreeMap<u32, String>>) -> Option<u32> {
    map?.iter()
        .find_map(|(index, name)| (name == MARK_CLASS).then_some(*index))
}

fn token_naming_marks(stream: &[u8], count: Option<u32>, chain: &MarkChain) -> Option<u32> {
    let marks = match chain.main.split_last() {
        Some((_, later)) if !later.is_empty() && chain.broken.is_none() => later,
        _ => chain.main.as_slice(),
    };
    let marks = marks.iter().copied().collect::<HashSet<_>>();
    let mut named = BTreeMap::<u32, Named>::new();
    for at in RESOLVED_FEATURES_HEAD..stream.len() {
        let Some((index, body)) = class_tag_at(stream, at) else {
            continue;
        };
        if index == 0 || count.is_some_and(|count| index >= count) {
            continue;
        }
        if let Some(mark) = record_mark(stream, body) {
            let named = named.entry(index).or_default();
            if let Some(next) = named.heads.checked_add(1) {
                named.heads = next;
            }
            if marks.contains(&mark) {
                if let Some(next) = named.heads_on_main.checked_add(1) {
                    named.heads_on_main = next;
                }
                named.marks.insert(mark);
            }
        }
    }
    named.retain(|_, named| {
        named
            .heads_on_main
            .checked_mul(2)
            .is_none_or(|doubled| doubled > named.heads)
    });
    let most = named.values().map(|named| named.marks.len()).max()?;
    sole(
        named
            .iter()
            .filter(|(_, named)| named.marks.len() == most)
            .map(|(index, _)| *index),
    )
}

#[derive(Default)]
struct Named {
    heads: usize,
    heads_on_main: usize,
    marks: BTreeSet<u32>,
}

fn record_mark(stream: &[u8], body: usize) -> Option<u32> {
    let record = stream.get(body..body.checked_add(head::LEN)?)?;
    let mark = View::u32_le_at(record, head::MARK)?;
    let form = View::u32_le_at(record, head::FORM)?;
    let form_word = View::u32_le_at(record, head::FORM_WORD)?;
    (form <= 1 || form_word == RANGE_FORM_WORD).then_some(mark)
}

fn walked_marks(stream: &[u8], owners: &[MarkOwner]) -> Vec<MarkRecord> {
    owners
        .iter()
        .filter_map(|owner| {
            record_mark(stream, owner.at).map(|mark| MarkRecord {
                at: owner.at,
                mark,
                valid: true,
            })
        })
        .collect()
}

fn mark_records(stream: &[u8], index: u32) -> Vec<MarkRecord> {
    let tag = class_tag_bytes(index);
    let Some(body) = stream.get(RESOLVED_FEATURES_HEAD..) else {
        return Vec::new();
    };
    let finder = memchr::memmem::Finder::new(tag.as_slice());
    let mut out = Vec::new();
    let mut cursor = 0_usize;
    while let Some(rel) = body.get(cursor..).and_then(|rest| finder.find(rest)) {
        let Some(offset) = cursor.checked_add(rel) else {
            break;
        };
        let Some(next_cursor) = offset.checked_add(1) else {
            break;
        };
        cursor = next_cursor;
        let Some(at) = RESOLVED_FEATURES_HEAD
            .checked_add(offset)
            .and_then(|start| start.checked_add(tag.len()))
        else {
            continue;
        };
        if let Some(mark) = at
            .checked_add(head::MARK)
            .and_then(|start| View::u32_le_at(stream, start))
        {
            out.push(MarkRecord {
                at,
                mark,
                valid: record_mark(stream, at).is_some(),
            });
        }
    }
    out
}

fn join(chain: &MarkChain, records: &[MarkRecord], owners: &[MarkOwner]) -> Reading {
    let current = chain.current;
    let records = records
        .iter()
        .filter(|record| record.valid)
        .collect::<Vec<_>>();
    let Some(&last) = records.last() else {
        return Reading::Unread(Unread::NoMarkRecord);
    };
    let owners = owners
        .iter()
        .map(|owner| (owner.at, &owner.owner))
        .collect::<HashMap<_, _>>();
    let main = chain.main.iter().copied().collect::<HashSet<_>>();
    let holder = |record: &&MarkRecord| owners.get(&record.at).and_then(|owner| (*owner).clone());
    let recorded = records.iter().filter_map(holder).collect::<BTreeSet<_>>();
    if last.mark == current {
        return match holder(&last) {
            Some(last) => Reading::End { last, recorded },
            None => Reading::Unread(Unread::HolderUnresolved { current }),
        };
    }
    let Some(index) = records.iter().rposition(|record| record.mark == current) else {
        // The current state derives from each recorded state, so each recorded feature is built.
        if records.iter().all(|record| main.contains(&record.mark)) {
            return match holder(&last) {
                Some(last) => Reading::End { last, recorded },
                None => Reading::Unread(Unread::HolderUnresolved { current }),
            };
        }
        return Reading::Unread(if main.contains(&last.mark) {
            Unread::AfterLastFeature {
                current,
                last: last.mark,
            }
        } else {
            Unread::NoFeatureMark { current }
        });
    };
    let later = index
        .checked_add(1)
        .and_then(|start| records.get(start..))
        .unwrap_or(&[]);
    // A mark on the main line precedes the current mark, so its feature is built.
    let built = later.iter().filter(|record| main.contains(&record.mark));
    let built = built.count();
    if built == later.len() {
        return match holder(&records[index]) {
            Some(last) => Reading::End { last, recorded },
            None => Reading::Unread(Unread::HolderUnresolved { current }),
        };
    }
    if built > 0 {
        return Reading::Unread(Unread::LaterMarkOnMainLine { current });
    }
    if let Some(error) = chain.broken {
        return Reading::Unread(Unread::MainLineBroken { current, error });
    }
    let (Some(after), Some(later)) = (
        holder(&records[index]),
        later.iter().map(holder).collect::<Option<Vec<_>>>(),
    ) else {
        return Reading::Unread(Unread::HolderUnresolved { current });
    };
    Reading::RolledBack {
        after,
        later,
        recorded,
    }
}
