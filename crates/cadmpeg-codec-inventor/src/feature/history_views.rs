// SPDX-License-Identifier: Apache-2.0
//! Evidence-only views of history states
//! ([spec §13.10](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#1310-feature-history-states)).
//!
//! A solid loft names its caps and side faces in the history state that its
//! naming tag first appears in. Later features can remove or copy those faces
//! in the active body. The view decodes that state into a scratch model that
//! the loft result check reads. The evidence stays in the view cache, and the
//! nest cap and nest work budget of [`super::history_bodies`] do not apply to
//! it. The decode of one state into a scratch model is shared with the nests.
//! A stored-body Base result that the final model no longer holds reads the
//! same view.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_asm::brep::transfer::{transfer_inspection, InspectionGeometry};
use cadmpeg_asm::brep::{inspect, DecodeOptions, SubtypeSource};
use cadmpeg_asm::history::materialize_record_refs;
use cadmpeg_asm::kernel_header::BinaryHeader;
use cadmpeg_asm::sab::Record;
use cadmpeg_core::decode::{
    u64_from_index, work_units, DecodeContext, ResourceLimit, ScratchContext, WorkBudget,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::brep::Topology;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::rc::Rc;

use super::history_states::{Closed, Cut, Stream, Walked};
use crate::kernel::ActiveCarrier;

// resource-cap: MAX_STATE_VIEW_WORK = 4
pub(crate) const MAX_STATE_VIEW_WORK: usize = 1 << 21;

// resource-cap: MAX_STATE_VIEW_MODELS = 4
pub(crate) const MAX_STATE_VIEW_MODELS: usize = 4;

pub(crate) enum StateModel {
    Model(Box<InspectionGeometry>),
    Unavailable,
    Failed,
    Bounded(StateLimit),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StateLimit {
    Work,
    Resource(ResourceLimit),
}

impl fmt::Display for StateLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Work => f.write_str("the local work cap of state views"),
            Self::Resource(limit) => write!(
                f,
                "{} during {}",
                CodecError::ResourceLimit(*limit),
                limit.operation
            ),
        }
    }
}

pub(crate) trait ResultStates {
    /// The model of the oldest state whose live naming tags list
    /// `source_index`. Requests that map to one state share one decode.
    fn after(
        &self,
        ctx: &DecodeContext<'_>,
        source_index: u32,
    ) -> Result<Rc<StateModel>, CodecError>;

    /// Whether the oldest state whose live naming tags list `source_index`
    /// holds a body record with `key` and the next older state holds none.
    fn introduces(&self, source_index: u32, key: i64) -> bool;

    /// The closed chain behind the views, when the source is a history chain.
    fn chain(&self) -> Option<&Closed<'_>> {
        None
    }

    /// The model of the state before the one `after` selects, which is the
    /// next older state. `Unavailable` when no state lists `source_index` or
    /// the listing state is the oldest.
    fn before(
        &self,
        _ctx: &DecodeContext<'_>,
        _source_index: u32,
    ) -> Result<Rc<StateModel>, CodecError> {
        Ok(Rc::new(StateModel::Unavailable))
    }
}

pub(crate) struct StateViews<'c, 'a> {
    carrier: &'c ActiveCarrier<'a>,
    closed: &'c Closed<'a>,
    work: WorkBudget,
    decoded: RefCell<Vec<(u32, Rc<StateModel>)>>,
}

impl<'c, 'a> StateViews<'c, 'a> {
    pub(crate) fn new(
        carrier: &'c ActiveCarrier<'a>,
        closed: &'c Closed<'a>,
        limit: usize,
    ) -> Self {
        Self {
            carrier,
            closed,
            work: WorkBudget::new(limit),
            decoded: RefCell::default(),
        }
    }

    fn decode(
        &self,
        ctx: &DecodeContext<'_>,
        header: &BinaryHeader,
        ordinal: u32,
    ) -> Result<StateModel, CodecError> {
        let mut versions = None;
        let walked = self.closed.walk_back_to(ordinal, |state| {
            let found = state.ordinal == ordinal;
            let records = if found {
                state.versions.len()
            } else {
                state.view.changes.len()
            };
            if !self.work.charge_by(work_units(records)) {
                return Err(Cut::Bounded);
            }
            if found {
                versions = Some(state.versions.clone());
            }
            Ok(())
        })?;
        if walked == Walked::Bounded {
            return Ok(StateModel::Bounded(StateLimit::Work));
        }
        let Some(records) = self.closed.stream() else {
            return Ok(StateModel::Unavailable);
        };
        let Some(versions) = versions else {
            return Ok(StateModel::Failed);
        };
        let state = decode_scratch(ctx, header, records, &versions, ordinal, |_, mut state| {
            keep_view_geometry(&mut state);
            Ok(Box::new(state))
        })?;
        Ok(match state {
            Decoded::Scratch(state) => match admit_view(ctx, &state)? {
                Ok(()) => StateModel::Model(state),
                Err(limit) => StateModel::Bounded(StateLimit::Resource(limit)),
            },
            Decoded::Failed => StateModel::Failed,
            Decoded::Bounded(limit) => StateModel::Bounded(StateLimit::Resource(limit)),
        })
    }
}

pub(crate) const LEGACY_CAP_CLASS: &str =
    "NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib";
pub(crate) const LEGACY_SIDE_CLASS: &str =
    "NMx_Loft_Surface_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib";

fn keep_view_geometry(state: &mut InspectionGeometry) {
    let Topology {
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        curves,
        surfaces,
        procedural_surfaces,
        ..
    } = std::mem::take(&mut state.geometry);
    state.geometry = Topology {
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        curves,
        surfaces,
        procedural_surfaces,
        ..Topology::default()
    };
    state.attributes.retain_mut(|attribute| {
        if !matches!(attribute.target.entity, AttributeTarget::Face(_))
            || !matches!(
                attribute.name.as_str(),
                "ATTRIB_CUSTOM-attrib" | LEGACY_CAP_CLASS | LEGACY_SIDE_CLASS
            )
        {
            return false;
        }
        for value in attribute.values.iter_mut().take(5) {
            *value = None;
        }
        true
    });
    for key in &mut state.body_keys {
        key.source_brep = None;
    }
}

fn admit_view(
    ctx: &DecodeContext<'_>,
    evidence: &InspectionGeometry,
) -> Result<Result<(), ResourceLimit>, CodecError> {
    let geometry = &evidence.geometry;
    let mut names = geometry
        .bodies
        .iter()
        .filter_map(|body| body.name.as_deref())
        .chain(
            geometry
                .faces
                .iter()
                .filter_map(|face| face.name.as_deref()),
        );
    let mut bytes = names
        .try_fold(0_u64, |total, name| {
            total.checked_add(u64_from_index(name.len()))
        })
        .ok_or_else(|| CodecError::malformed("Inventor history state evidence bytes overflow"))?;
    for attribute in &evidence.attributes {
        bytes = bytes
            .checked_add(u64_from_index(attribute.name.len()))
            .and_then(|total| {
                total.checked_add(u64_from_index(std::mem::size_of_val(
                    attribute.values.as_slice(),
                )))
            })
            .ok_or_else(|| {
                CodecError::malformed("Inventor history state evidence bytes overflow")
            })?;
        for value in attribute.values.iter().flatten() {
            let add: u64 = match value {
                AttributeValue::String(text) | AttributeValue::Reference(text) => {
                    u64_from_index(text.len())
                }
                AttributeValue::Vector(values) => {
                    u64_from_index(std::mem::size_of_val(values.as_slice()))
                }
                _ => 0,
            };
            bytes = bytes.checked_add(add).ok_or_else(|| {
                CodecError::malformed("Inventor history state evidence bytes overflow")
            })?;
        }
    }
    let entities = u64_from_index(geometry.entity_count())
        .checked_add(u64_from_index(evidence.attributes.len()))
        .and_then(|total| total.checked_add(u64_from_index(evidence.body_keys.len())))
        .ok_or_else(|| {
            CodecError::malformed("Inventor history state evidence entity count overflows")
        })?;
    Ok(ctx.admit_optional(bytes, entities, "keep Inventor history state evidence"))
}

pub(crate) enum Decoded<T> {
    Scratch(T),
    Failed,
    Bounded(ResourceLimit),
}

fn decode_scratch<T>(
    ctx: &DecodeContext<'_>,
    header: &BinaryHeader,
    records: Stream<'_>,
    versions: &BTreeMap<i64, i64>,
    ordinal: u32,
    use_state: impl for<'s> FnOnce(&ScratchContext<'s>, InspectionGeometry) -> Result<T, CodecError>,
) -> Result<Decoded<T>, CodecError> {
    let stream = format!("inventor:history:{ordinal}");
    with_state_table(ctx, records.archive, versions, |scratch, table| {
        let brep = inspect(
            scratch,
            table,
            DecodeOptions {
                header: Some(&header.metadata),
                source_bytes: None,
                subtypes: SubtypeSource::Table(records.subtypes),
                stream: &stream,
                format: cadmpeg_asm::asm_format!("inventor"),
            },
        )?;
        use_state(scratch, transfer_inspection(scratch, brep)?)
    })
}

pub(super) fn with_state_table<T>(
    ctx: &DecodeContext<'_>,
    archive: &HashMap<i64, Record>,
    versions: &BTreeMap<i64, i64>,
    read: impl for<'s> FnOnce(&ScratchContext<'s>, &[&Record]) -> Result<T, CodecError>,
) -> Result<Decoded<T>, CodecError> {
    let Some(table) = materialize_record_refs(
        versions,
        |slot| versions.contains_key(&slot),
        |revision| archive.get(&revision),
    ) else {
        return Ok(Decoded::Failed);
    };
    let input_bytes = table
        .iter()
        .try_fold(0_usize, |total, record| total.checked_add(record.len))
        .ok_or_else(|| CodecError::malformed("Inventor history source extents exceed usize"))?;
    let decoded = ctx.scratch(input_bytes, |scratch| read(scratch, &table));
    match decoded {
        Ok(Ok(state)) => Ok(Decoded::Scratch(state)),
        Ok(Err(limit)) => Ok(Decoded::Bounded(limit)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(_) => Ok(Decoded::Failed),
    }
}

impl StateViews<'_, '_> {
    fn model_at(
        &self,
        ctx: &DecodeContext<'_>,
        header: &BinaryHeader,
        ordinal: u32,
    ) -> Result<Rc<StateModel>, CodecError> {
        {
            let mut cache = self.decoded.borrow_mut();
            if let Some(pos) = cache.iter().position(|(key, _)| *key == ordinal) {
                cache[pos..].rotate_left(1);
                if let Some((_, model)) = cache.last() {
                    return Ok(Rc::clone(model));
                }
            }
        }
        let model = Rc::new(self.decode(ctx, header, ordinal)?);
        keep(
            &mut self.decoded.borrow_mut(),
            MAX_STATE_VIEW_MODELS,
            ordinal,
            &model,
        );
        Ok(model)
    }

    fn at(
        &self,
        ctx: &DecodeContext<'_>,
        ordinal: Option<u32>,
    ) -> Result<Rc<StateModel>, CodecError> {
        let (Some(ordinal), Ok(header)) = (ordinal, self.carrier.header.as_ref()) else {
            return Ok(Rc::new(StateModel::Unavailable));
        };
        self.model_at(ctx, header, ordinal)
    }
}

impl ResultStates for StateViews<'_, '_> {
    fn after(
        &self,
        ctx: &DecodeContext<'_>,
        source_index: u32,
    ) -> Result<Rc<StateModel>, CodecError> {
        self.at(ctx, self.closed.index.first.get(&source_index).copied())
    }

    fn before(
        &self,
        ctx: &DecodeContext<'_>,
        source_index: u32,
    ) -> Result<Rc<StateModel>, CodecError> {
        let first = self.closed.index.first.get(&source_index);
        self.at(ctx, first.and_then(|ordinal| ordinal.checked_sub(1)))
    }

    fn chain(&self) -> Option<&Closed<'_>> {
        Some(self.closed)
    }

    fn introduces(&self, source_index: u32, key: i64) -> bool {
        let index = &self.closed.index;
        let Some(&ordinal) = index.first.get(&source_index) else {
            return false;
        };
        let holds = |ordinal: u32| {
            usize::try_from(ordinal)
                .ok()
                .and_then(|ordinal| index.states.get(ordinal))
                .is_some_and(|state| state.body_keys.binary_search(&key).is_ok())
        };
        ordinal
            .checked_sub(1)
            .is_some_and(|before| holds(ordinal) && !holds(before))
    }
}

fn keep(
    cache: &mut Vec<(u32, Rc<StateModel>)>,
    limit: usize,
    ordinal: u32,
    model: &Rc<StateModel>,
) {
    if limit == 0 {
        return;
    }
    if let Some(pos) = cache.iter().position(|(key, _)| *key == ordinal) {
        cache.remove(pos);
    } else if cache.len() >= limit {
        cache.remove(0);
    }
    cache.push((ordinal, Rc::clone(model)));
}

#[cfg(test)]
mod tests;
