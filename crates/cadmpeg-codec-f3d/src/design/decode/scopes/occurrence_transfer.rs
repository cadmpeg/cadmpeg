// SPDX-License-Identifier: Apache-2.0
//! Read component paste relations without requiring a neutral occurrence join.

use super::component_context::{context_owner, paired_owner};
use super::derived_instance::{settled_steps, StepReference};
use super::shared_frames::{rigid_transform_at, zeros};
use crate::design::decode::meta::StreamTypes;
use crate::layout::{
    copy_paste_prefix as copy_prefix, cut_paste_prefix as cut_prefix,
    indexed_design_record_header as indexed_header,
};
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::{
    local_reference_target, lp_utf16_bounded, take_reference, TYPED_LOCAL_REFERENCE_LEN,
};
use cadmpeg_f3d_native::records::feature::assembly_features::OCCURRENCE_PLACEMENT_TYPE_GUID;
use cadmpeg_f3d_native::records::feature::derived_context::ZERO_GUID;
use cadmpeg_f3d_native::records::feature::occurrence_transfer::{
    DesignOccurrenceTransfer, DesignOccurrenceTransferSource, DesignPasteOwner, COMPONENT_TYPE,
    CONTEXT_TYPE, OWNER_TYPE,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

fn reference(view: &mut View<'_>) -> Option<u32> {
    let mut width = 0;
    let (target, _) = take_reference(view.unread(), &mut width)?.into_local()?;
    view.take(width)?;
    u32::try_from(target).ok().filter(|target| *target != 0)
}

/// The two scopes that a paste makes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PasteKind {
    Copy,
    Cut,
}

impl PasteKind {
    fn of(scope: &DesignParameterScope) -> Option<Self> {
        match scope.kind_name() {
            "CopyPaste" => Some(Self::Copy),
            "CutPaste" => Some(Self::Cut),
            _ => None,
        }
    }
}

#[derive(Clone, Default)]
struct PastePrefix {
    source_locator_record_index: Option<u32>,
    removal_record_index: Option<u32>,
    occurrence_key: Option<String>,
    relation_record_index: Option<u32>,
    table_relation_record_index: Option<u32>,
    source_transform: Option<SketchPlacementMatrix>,
    source_matrix_at: Option<usize>,
    target_transform: Option<SketchPlacementMatrix>,
    target_matrix_at: Option<usize>,
    table_at: Option<usize>,
    complete: bool,
    progress: u8,
}

pub(super) fn paste_prefix_table(kind: PasteKind, bytes: &[u8], start: usize) -> Option<usize> {
    let prefix = paste_prefix(kind, bytes, start, None);
    prefix.complete.then_some(prefix.table_at).flatten()
}

fn paste_prefix(
    kind: PasteKind,
    bytes: &[u8],
    start: usize,
    scope_table_at: Option<usize>,
) -> PastePrefix {
    select_prefix(
        [0, 4].map(|shift| {
            let mut reader = PrefixReader {
                view: View::over_retained(bytes),
                scope_table_at,
                typed: None,
                valid: true,
                prefix: PastePrefix::default(),
            };
            reader.prefix.complete = reader.read(kind, start, shift).is_some() && reader.valid;
            reader.prefix
        }),
        scope_table_at,
    )
}

fn select_prefix(mut candidates: [PastePrefix; 2], scope_table_at: Option<usize>) -> PastePrefix {
    for candidate in &mut candidates {
        if scope_table_at.is_some_and(|table_at| candidate.table_at != Some(table_at)) {
            candidate.complete = false;
            candidate.table_relation_record_index = None;
        }
    }
    let [first, second] = candidates;
    match (first.complete, first.progress).cmp(&(second.complete, second.progress)) {
        std::cmp::Ordering::Greater => first,
        std::cmp::Ordering::Less => second,
        std::cmp::Ordering::Equal => PastePrefix::default(),
    }
}

const MARKED_PROLOGUE: [u8; 15] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0];

/// Reads one paste prefix into `prefix`. A member that holds another value than
/// its constant makes the prefix invalid and does not end the reading; a member
/// without a known width ends it.
struct PrefixReader<'a> {
    view: View<'a>,
    scope_table_at: Option<usize>,
    /// Whether the references state their type. One prefix has one form.
    typed: Option<bool>,
    valid: bool,
    prefix: PastePrefix,
}

/// A reference of known width. It has no target when it names no record.
struct PrefixReference {
    target: Option<u32>,
}

impl PrefixReader<'_> {
    fn read(&mut self, kind: PasteKind, start: usize, shift: usize) -> Option<()> {
        self.view.seek(start.checked_add(indexed_header::LEN)?)?;
        let first_reference = match kind {
            PasteKind::Copy => copy_prefix::COMPANION_REFERENCE,
            PasteKind::Cut => cut_prefix::REMOVAL_REFERENCE,
        };
        let prologue = self
            .view
            .take(first_reference - indexed_header::LEN + shift)?;
        let admitted = if shift != 0 && MARKED_PROLOGUE.starts_with(prologue) {
            true
        } else {
            (kind == PasteKind::Copy || shift == 0) && prologue.iter().all(|byte| *byte == 0)
        };
        if !admitted {
            return None;
        }
        self.prefix.progress += 1;
        match kind {
            PasteKind::Copy => {
                self.reference()?;
                (self.prefix.source_transform, self.prefix.source_matrix_at) = self.placement()?;
            }
            PasteKind::Cut => {
                self.prefix.removal_record_index = self.reference()?.target;
                self.prefix.source_locator_record_index = self.reference()?.target;
                self.constant(&[1])?;
            }
        }
        self.reference()?;
        self.constant(&[0; 4])?;
        let relation = self.reference()?.target;
        self.prefix.relation_record_index = relation;
        self.constant(&[1])?;
        (self.prefix.target_transform, self.prefix.target_matrix_at) = self.placement()?;
        let (key, after_key) = lp_utf16_bounded(self.view.window(), self.view.position(), 36..=36)?;
        self.view.seek(after_key)?;
        self.valid &= kind == PasteKind::Cut || key == ZERO_GUID;
        self.prefix.occurrence_key = Some(key);
        self.prefix.progress += 1;
        self.constant(&[0; 3])?;
        self.prefix.table_at = Some(self.view.position());
        self.constant(&1_u32.to_le_bytes())?;
        self.prefix.table_relation_record_index = self.reference()?.target;
        self.valid &= self.prefix.table_relation_record_index == relation;
        Some(())
    }

    fn reference(&mut self) -> Option<PrefixReference> {
        let typed = View::u32_le_at(self.view.unread(), 9) == Some(36);
        if *self.typed.get_or_insert(typed) != typed {
            return None;
        }
        let width = if typed { TYPED_LOCAL_REFERENCE_LEN } else { 11 };
        let target =
            local_reference_target(self.view.take(width)?, 0, typed).filter(|index| *index != 0);
        self.valid &= target.is_some();
        self.prefix.progress += 1;
        Some(PrefixReference { target })
    }

    fn constant(&mut self, expected: &[u8]) -> Option<()> {
        self.valid &= self.view.take(expected.len())? == expected;
        self.prefix.progress += 1;
        Some(())
    }

    /// A placement and the position of its matrix. The matrix ends at or before
    /// the reference table of the scope. A matrix that is not rigid leaves its
    /// placement unread and the prefix valid.
    fn placement(&mut self) -> Option<(Option<SketchPlacementMatrix>, Option<usize>)> {
        let flag = self.view.u8()?;
        self.prefix.progress += 1;
        let placement = match flag {
            1 => (Some(SketchPlacementMatrix::IDENTITY), None),
            0 => {
                let at = self.view.position();
                let transform = rigid_transform_at(self.view.window(), at);
                self.view.take(128)?;
                if self
                    .scope_table_at
                    .is_some_and(|table_at| self.view.position() > table_at)
                {
                    return None;
                }
                (transform, Some(at))
            }
            _ => return None,
        };
        self.prefix.progress += 1;
        Some(placement)
    }
}

pub(super) fn exact_occurrence_transfer(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Option<DesignOccurrenceTransfer> {
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let table_at = usize::try_from(scope.reference_count_offset()).ok()?;
    let paired_at = usize::try_from(scope.paired_byte_offset()).ok()?;
    let kind = PasteKind::of(scope)?;
    let relation_index = *scope.reference_members().values().next()?;
    let relation = relation_targets(
        bytes,
        records,
        types,
        relation_index,
        Some(scope.record_index),
        start,
    )?;
    let occurrence_index = relation.occurrence_record_index;
    let component = placement_carrier(bytes, records, types, &relation)?.component?;
    let prefix = paste_prefix(kind, bytes.get(..paired_at)?, start, Some(table_at));
    if !prefix.complete || prefix.relation_record_index != Some(relation_index) {
        return None;
    }
    let source = match kind {
        PasteKind::Cut => {
            let source = cut_source(bytes, records, types, &prefix, &relation, start)?;
            DesignOccurrenceTransferSource::Cut {
                removal_record_index: prefix.removal_record_index?,
                source_relation_record_index: source.relation_record_index,
                source_owner: source.owner,
                occurrence_key: prefix.occurrence_key?.try_into().ok()?,
            }
        }
        PasteKind::Copy => DesignOccurrenceTransferSource::Copy {
            source_transform: prefix.source_transform?,
            source_transform_offset: prefix
                .source_matrix_at
                .and_then(|at| u64::try_from(at).ok()),
        },
    };
    let value = DesignOccurrenceTransfer {
        relation_record_index: relation_index,
        occurrence_record_index: occurrence_index,
        component_record_index: component,
        target_owner: component_owner(bytes, records, types, relation.owner_collection?, start)?,
        target_transform: prefix.target_transform?,
        target_transform_offset: prefix
            .target_matrix_at
            .and_then(|at| u64::try_from(at).ok()),
        source,
    };
    value
        .links_valid(
            scope,
            |index| u64::try_from(records.first_at_or_after(0, index)?).ok(),
            |index, guid| {
                types
                    .get(u64::from(index))
                    .is_some_and(|(kind, _)| kind.eq_ignore_ascii_case(guid))
            },
        )
        .then_some(value)
}

pub(crate) fn occurrence_transfer_intent(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    types: &StreamTypes<'_>,
) -> Option<cadmpeg_f3d_native::records::feature::occurrence_transfer::DesignOccurrenceTransferIntent>
{
    use cadmpeg_f3d_native::records::feature::occurrence_transfer::{
        DesignOccurrenceTransferIntent, DesignOccurrenceTransferMode,
    };
    let kind = PasteKind::of(scope)?;
    let mode = match kind {
        PasteKind::Copy => DesignOccurrenceTransferMode::Copy,
        PasteKind::Cut => DesignOccurrenceTransferMode::Reparent,
    };
    let start = usize::try_from(scope.byte_offset()).ok();
    let scope_table_at = usize::try_from(scope.reference_count_offset()).ok();
    let prefix_end = scope_table_at
        .and_then(|table_at| table_at.checked_add(4 + TYPED_LOCAL_REFERENCE_LEN))
        .map(|end| end.min(bytes.len()));
    let prefix_bytes = prefix_end.and_then(|end| bytes.get(..end));
    let prefix = start
        .zip(prefix_bytes)
        .map(|(start, prefix_bytes)| paste_prefix(kind, prefix_bytes, start, scope_table_at))
        .unwrap_or_default();
    let mut scope_references = scope.reference_members().values().copied();
    let scope_relation = match (scope_references.next(), scope_references.next()) {
        (Some(index), None) if index != 0 => Some(index),
        _ => None,
    };
    let relation_index = scope_relation.filter(|index| {
        [
            prefix.relation_record_index,
            prefix.table_relation_record_index,
        ]
        .into_iter()
        .flatten()
        .all(|stored| stored == *index)
    });
    let source_transform = prefix.source_transform.or_else(|| {
        prefix
            .source_locator_record_index
            .filter(|_| prefix.complete)
            .and_then(|index| cut_source_world_placement(bytes, records, types, scope, index))
    });
    let relation_links = relation_index.and_then(|relation| {
        start.and_then(|scope_at| {
            relation_targets(
                bytes,
                records,
                types,
                relation,
                Some(scope.record_index),
                scope_at,
            )
        })
    });
    let carrier = relation_links.as_ref().and_then(|links| {
        let carrier = placement_carrier(bytes, records, types, links)?;
        Some((links.occurrence_record_index, carrier.component))
    });
    let occurrence_record_index = carrier.as_ref().map(|(index, _)| *index);
    let component_record_index = carrier.and_then(|(_, component)| component);
    let target_owner_component_record_index = relation_links
        .as_ref()
        .and_then(|links| links.owner_collection)
        .and_then(|collection| {
            start.and_then(|scope_at| component_owner(bytes, records, types, collection, scope_at))
        })
        .map(|owner| owner.component);
    let source_owner_component_record_index = (kind == PasteKind::Cut)
        .then(|| {
            occurrence_record_index?;
            cut_source(
                bytes,
                records,
                types,
                &prefix,
                relation_links.as_ref()?,
                start?,
            )
        })
        .flatten()
        .map(|source| source.owner.component);
    Some(DesignOccurrenceTransferIntent {
        mode,
        relation_record_index: relation_index,
        occurrence_record_index,
        component_record_index,
        source_owner_component_record_index,
        target_owner_collection_record_index: (mode == DesignOccurrenceTransferMode::Reparent)
            .then(|| {
                relation_links
                    .as_ref()
                    .and_then(|links| links.owner_collection)
                    .and_then(|index| u32::try_from(index).ok())
            })
            .flatten(),
        target_owner_component_record_index,
        source_transform,
        target_transform: prefix.target_transform,
    })
}

struct RelationTargets {
    byte_offset: usize,
    occurrence_record_index: u32,
    owner_collection: Option<u64>,
}

/// The relation record `index` before `scope_at`, when one record alone reads
/// as an occurrence relation of the timeline item `expected_scope`.
fn relation_targets(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    index: u32,
    expected_scope: Option<u32>,
    scope_at: usize,
) -> Option<RelationTargets> {
    let nonzero =
        |(target, _): StepReference<'_>| u32::try_from(target).ok().filter(|target| *target != 0);
    let mut found = records
        .offsets(index)
        .iter()
        .copied()
        .filter(|at| *at < scope_at)
        .filter_map(|at| {
            let paired = paired_after(bytes, records, at, index)?;
            let step = settled_steps(bytes.get(at..paired)?).find(|step| {
                nonzero(step.middle).is_some()
                    && nonzero(step.scope).is_some_and(|scope| {
                        expected_scope.is_none_or(|expected| expected == scope)
                    })
            })?;
            Some(RelationTargets {
                byte_offset: at,
                occurrence_record_index: nonzero(step.carrier)?,
                owner_collection: paired_owner_collection(bytes, types, paired, index),
            })
        });
    let relation = found.next()?;
    found.next().is_none().then_some(relation)
}

/// The paired header that ends the record at `at`, when it is the next record
/// of the stream.
fn paired_after(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    at: usize,
    index: u32,
) -> Option<usize> {
    let after = at.checked_add(1)?;
    next_indexed_record_offset(bytes, after)
        .filter(|paired| records.first_at_or_after(after, index) == Some(*paired))
}

fn paired_owner_collection(
    bytes: &[u8],
    types: &StreamTypes<'_>,
    paired: usize,
    index: u32,
) -> Option<u64> {
    paired_owner(bytes, paired, index).filter(|collection| {
        *collection != 0
            && types
                .get(*collection)
                .is_some_and(|(type_guid, _)| type_guid.eq_ignore_ascii_case(OWNER_TYPE))
    })
}

struct PlacementCarrier {
    /// Absent when the carrier names no component record.
    component: Option<u64>,
}

/// The one placement carrier that `relation` names before itself.
fn placement_carrier(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    relation: &RelationTargets,
) -> Option<PlacementCarrier> {
    let is = |record: u32, guid: &str| {
        types
            .get(u64::from(record))
            .is_some_and(|(type_guid, _)| type_guid.eq_ignore_ascii_case(guid))
    };
    if !is(
        relation.occurrence_record_index,
        OCCURRENCE_PLACEMENT_TYPE_GUID,
    ) {
        return None;
    }
    let mut carriers = records
        .offsets(relation.occurrence_record_index)
        .iter()
        .take_while(|&&carrier_at| carrier_at < relation.byte_offset)
        .filter_map(|carrier_at| {
            let mut carrier = View::over_retained(bytes);
            carrier.seek(carrier_at.checked_add(indexed_header::LEN)?)?;
            zeros(&mut carrier, 8)?;
            if carrier.u8()? != 1 || carrier.u32_le()? != 1 {
                return None;
            }
            let component = reference(&mut carrier).filter(|&component| {
                is(component, COMPONENT_TYPE)
                    && records
                        .first_at_or_after(0, component)
                        .is_some_and(|component_at| component_at < relation.byte_offset)
            });
            Some(PlacementCarrier {
                component: component.map(u64::from),
            })
        });
    let carrier = carriers.next()?;
    carriers.next().is_none().then_some(carrier)
}

fn component_owner(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    collection: u64,
    scope_at: usize,
) -> Option<DesignPasteOwner> {
    if collection == 0 || !types.get(collection)?.0.eq_ignore_ascii_case(OWNER_TYPE) {
        return None;
    }
    let collection_record_index = u32::try_from(collection).ok()?;
    let collection_at = records.first_at_or_after(0, collection_record_index)?;
    if collection_at >= scope_at {
        return None;
    }
    let mut found = None;
    for (context, (context_type, _)) in types {
        if !context_type.eq_ignore_ascii_case(CONTEXT_TYPE) {
            continue;
        }
        let Ok(context_record_index) = u32::try_from(context) else {
            continue;
        };
        for frame in records.frames(context_record_index) {
            let Some(candidate) = context_owner(bytes, records, types, context_record_index, frame)
                .filter(|owner| owner.collection == collection_record_index)
            else {
                continue;
            };
            let Some(component_at) = records.first_at_or_after(0, candidate.component) else {
                continue;
            };
            if component_at >= frame.0 {
                continue;
            }
            if found.replace(candidate).is_some() {
                return None;
            }
        }
    }
    found
}

struct CutSource {
    relation_record_index: u32,
    owner: DesignPasteOwner,
}

/// The place that a cut occurrence leaves, as the one `RemoveInstance` record
/// between the relation of the new place and the scope states it.
fn cut_source(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    prefix: &PastePrefix,
    target: &RelationTargets,
    scope_at: usize,
) -> Option<CutSource> {
    let removal_record_index = prefix.removal_record_index?;
    let occurrence_key = prefix.occurrence_key.as_deref()?;
    let mut found = records
        .offsets(removal_record_index)
        .iter()
        .copied()
        .filter(|at| (target.byte_offset + 1..scope_at).contains(at))
        .filter_map(|removal_at| {
            let mut removed = View::over_retained(bytes);
            removed.seek(removal_at.checked_add(indexed_header::LEN)?)?;
            zeros(&mut removed, 22)?;
            let relation_record_index = reference(&mut removed)?;
            let (key, after_key) = lp_utf16_bounded(bytes, removed.position(), 36..=36)?;
            removed.seek(after_key)?;
            zeros(&mut removed, 7)?;
            removed.u32_le()?;
            let (kind, kind_end) = lp_utf16_bounded(bytes, removed.position(), 14..=14)?;
            let paired = paired_after(bytes, records, removal_at, removal_record_index)?;
            if key != occurrence_key
                || kind != "RemoveInstance"
                || !super::parameter_scope::is_item_tail(bytes, kind_end, paired)
            {
                return None;
            }
            let collection = paired_owner_collection(bytes, types, paired, removal_record_index)?;
            let source =
                relation_targets(bytes, records, types, relation_record_index, None, scope_at)?;
            if source.byte_offset >= target.byte_offset
                || source.occurrence_record_index != target.occurrence_record_index
                || source.owner_collection != Some(collection)
            {
                return None;
            }
            placement_carrier(bytes, records, types, &source)?;
            Some(CutSource {
                relation_record_index,
                owner: component_owner(bytes, records, types, collection, scope_at)?,
            })
        });
    let source = found.next()?;
    found.next().is_none().then_some(source)
}

fn cut_source_world_placement(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    types: &StreamTypes<'_>,
    scope: &DesignParameterScope,
    index: u32,
) -> Option<SketchPlacementMatrix> {
    use crate::layout::assembly_wide_operand_path_locator as wide;
    if !types
        .get(u64::from(index))?
        .0
        .eq_ignore_ascii_case("2E3AC990-483D-4A55-8662-C064B976A957")
    {
        return None;
    }
    let mut found = None;
    for at in records.offsets(index).iter().copied() {
        let end = records
            .next_offset(at.checked_add(indexed_header::LEN)?)
            .unwrap_or(bytes.len());
        if !matches!(end - at, 97 | 225) || u64::try_from(at).ok()? < scope.paired_byte_offset() {
            continue;
        }
        let mut view = View::over_retained(bytes.get(..end)?);
        view.seek(at + wide::ZERO_RUN_28)?;
        if zeros(&mut view, wide::PREFIX_WORD - wide::ZERO_RUN_28).is_none()
            || view.u32_le() != Some(3)
            || zeros(
                &mut view,
                wide::NONZERO_RECORD_REFERENCE - wide::ZERO_RUN_13,
            )
            .is_none()
            || reference(&mut view).is_none()
        {
            continue;
        }
        let matrix = match view.u8() {
            Some(1) => SketchPlacementMatrix::IDENTITY,
            Some(0) => {
                let Some(matrix) = rigid_transform_at(bytes, at + wide::TRANSFORM) else {
                    continue;
                };
                view.take(128)?;
                matrix
            }
            _ => continue,
        };
        if view.u8() != Some(0)
            || reference(&mut view) != Some(scope.record_index)
            || reference(&mut view).is_none()
            || view.u32_le() != Some(0)
            || zeros(&mut view, 2).is_none()
            || view.position() != end
        {
            continue;
        }
        if found.replace(matrix).is_some() {
            return None;
        }
    }
    found
}
