// SPDX-License-Identifier: Apache-2.0
//! The Directory display state of curves, surfaces, and points: the color and
//! blank status of a carrier no topology uses, the entity label of every
//! carrier, and the level of every projected record.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceBinding;
use cadmpeg_ir::ids::{AppearanceId, CurveId, IdentityKey, LayerId};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::queries::carrier_display::{
    CarrierBindings, CarrierRef, UsedCarriers, WireCarriers,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use super::super::geometry::SourceSequences;
use crate::directory::DirectoryEntry;
use crate::loss::IgesLossCode;
use crate::parameter::ParameterRecord;

pub(super) struct Sources<'a> {
    pub(super) entries: &'a crate::directory::SeqIndex<&'a DirectoryEntry>,
    pub(super) records: &'a BTreeMap<u32, &'a ParameterRecord>,
    pub(super) decoded: &'a BTreeSet<u32>,
    pub(super) admitted: &'a BTreeSet<u32>,
    pub(super) sequences: &'a SourceSequences,
}

pub(super) fn state(
    ir: &mut CadIr,
    sources: &Sources<'_>,
    resolve: &dyn Fn(i64) -> Result<Option<(AppearanceId, Color)>, CodecError>,
    colors: &mut super::Colors,
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let used = UsedCarriers::of(&ir.geometry, WireCarriers::Free);
    let carriers = CarrierRef::all(&ir.geometry).filter_map(|(carrier, source)| {
        let shown = !used.contains(carrier);
        let sequence = sources
            .sequences
            .carrier(carrier)
            .filter(|_| shown || is_iges_source(source))?;
        Some((carrier, sequence, shown))
    });
    let mut levels: BTreeMap<i64, Vec<PresentationItem>> = BTreeMap::new();
    for body in &ir.geometry.bodies {
        if let Some(entry) = sources
            .sequences
            .body(&body.id)
            .and_then(|sequence| sources.entries.get(sequence))
        {
            for level in entry_levels(entry, sources.entries, sources.records, sources.decoded) {
                levels
                    .entry(level)
                    .or_default()
                    .push(PresentationItem::Body {
                        body: body.id.clone(),
                    });
            }
        }
    }
    for face in &ir.geometry.faces {
        if let Some(entry) = sources
            .sequences
            .face(&face.id)
            .and_then(|sequence| sources.entries.get(sequence))
        {
            for level in entry_levels(entry, sources.entries, sources.records, sources.decoded) {
                levels
                    .entry(level)
                    .or_default()
                    .push(PresentationItem::Face {
                        face: face.id.clone(),
                    });
            }
        }
    }

    // A level that only a Level Function property names is a layer without items.
    for (entry, _) in described_levels(sources) {
        for level in entry_levels(entry, sources.entries, sources.records, sources.decoded) {
            levels.entry(level).or_default();
        }
    }

    let mut display = CarrierBindings::default();
    for (carrier, sequence, shown) in carriers {
        let Some(entry) = sources.entries.get(sequence) else {
            continue;
        };
        for level in entry_levels(entry, sources.entries, sources.records, sources.decoded) {
            levels
                .entry(level)
                .or_default()
                .push(carrier.presentation_item());
        }
        if let Some(label) = entity_label(entry) {
            ctx.charge_entities(1, "iges_geometry_presentation")?;
            ir.model.attributes.push(carrier.name_attribute(
                &cadmpeg_ir::identity_namespace!("iges", "model", "attribute"),
                label,
            ));
        }
        if !shown || entry.status.is_physically_dependent() {
            continue;
        }
        let color = entry.color.map(resolve).transpose()?.flatten();
        let appearance = match color {
            Some((appearance, color)) => {
                colors.state(&mut ir.model, &appearance, None, color, ctx)?;
                ctx.charge_entities(1, "iges_geometry_presentation")?;
                Some(appearance)
            }
            None => None,
        };
        display.state(
            &cadmpeg_ir::identity_namespace!("iges", "model", "appearance-binding"),
            carrier,
            appearance,
            (!entry.status.is_visible()).then_some(false),
        );
    }
    ir.model.appearance_bindings.extend(display.bindings);
    if display.hidden_without_color > 0 {
        losses.push(IgesLossCode::FreeGeometryBlankStatusNotStated.note(format!(
            "{} blanked curve, surface, or point carrier(s) state no Directory color, so no appearance binding states their blank status",
            display.hidden_without_color
        )));
    }

    for entry in sources.entries.values().filter(|entry| {
        entry.entity_type == 106
            && super::super::copious::presentation_form(entry.form)
            && sources.admitted.contains(&entry.sequence)
    }) {
        for level in entry_levels(entry, sources.entries, sources.records, sources.decoded) {
            levels.entry(level).or_default();
        }
    }

    let mut descriptions = level_functions(sources, losses);
    for (level, items) in levels {
        ctx.charge_entities(1, "iges_geometry_presentation")?;
        ir.model.presentation_layers.push(layer(
            level,
            descriptions.remove(&level),
            items.into_iter().map(Into::into).collect(),
        ));
    }
    Ok(())
}

/// The binding of `appearance` to the curve `curve`, which is stated after
/// [`state`] and which no topology uses.
pub(in crate::entities) fn curve_binding(
    curve: &CurveId,
    appearance: AppearanceId,
) -> AppearanceBinding {
    CarrierRef::Curve(curve).binding(
        &cadmpeg_ir::identity_namespace!("iges", "model", "appearance-binding"),
        appearance,
        None,
    )
}

fn layer_id(level: i64) -> LayerId {
    LayerId::from(cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("iges", "model", "layer"),
        IdentityKey::encode_key_text(&level.to_string()),
    ))
}

/// The layer of `level`, with its Level Function description where it has one.
fn layer(
    level: i64,
    function: Option<String>,
    items: BTreeSet<InstanceTarget<PresentationItem>>,
) -> PresentationLayer {
    PresentationLayer {
        description: function,
        items,
        ..PresentationLayer::new(layer_id(level), level.to_string())
    }
}

/// The layers of a model, for curves that are stated after [`state`].
pub(in crate::entities) struct Layers {
    positions: BTreeMap<LayerId, usize>,
}

impl Layers {
    pub(in crate::entities) fn of(ir: &CadIr) -> Self {
        Self {
            positions: ir
                .model
                .presentation_layers
                .iter()
                .enumerate()
                .map(|(position, layer)| (layer.id.clone(), position))
                .collect(),
        }
    }

    pub(in crate::entities) fn states(&self, level: i64) -> bool {
        self.positions.contains_key(&layer_id(level))
    }

    /// Adds `curves` to the layer of `level`, which is new where the model
    /// states none.
    pub(in crate::entities) fn add(&mut self, ir: &mut CadIr, level: i64, curves: Vec<CurveId>) {
        let items = curves
            .into_iter()
            .map(|curve| InstanceTarget::new(PresentationItem::Curve { curve }))
            .collect::<BTreeSet<_>>();
        let layers = &mut ir.model.presentation_layers;
        let position = self
            .positions
            .entry(layer_id(level))
            .or_insert(layers.len());
        match layers.get_mut(*position) {
            Some(stated) => stated.items.extend(items),
            None => layers.push(layer(level, None, items)),
        }
    }
}

struct LevelGroup {
    members: Vec<usize>,
    levels: Vec<i64>,
    differing: Option<usize>,
}

struct LevelCandidates {
    first: usize,
    differing: Option<usize>,
}

/// The admitted Level Function properties (Type 406 Form 3) that state a
/// description, with its text.
fn described_levels<'a>(
    sources: &'a Sources<'_>,
) -> impl Iterator<Item = (&'a DirectoryEntry, &'a [u8])> {
    sources
        .entries
        .values()
        .copied()
        .filter(|entry| {
            entry.entity_type == 406
                && entry.form == 3
                && sources.admitted.contains(&entry.sequence)
        })
        .filter_map(|entry| {
            let record = sources.records.get(&entry.sequence)?;
            match crate::entities::properties::property_value(3, record)? {
                crate::entities::properties::PropertyValue::LevelFunction(text) => {
                    Some((entry, text))
                }
                _ => None,
            }
        })
}

/// The description that the Level Function properties state for each level
/// they name. A level whose properties state different descriptions states
/// none.
pub(super) fn level_functions(
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<i64, String> {
    let mut properties: Vec<(&DirectoryEntry, String)> = Vec::new();
    let mut groups: BTreeMap<i64, LevelGroup> = BTreeMap::new();
    for (entry, text) in described_levels(sources) {
        let Some(level) = entry.level else {
            level_function_loss(losses, entry, "its Directory level is unreadable");
            continue;
        };
        let index = properties.len();
        properties.push((entry, String::from_utf8_lossy(text).into_owned()));
        let group = groups.entry(level).or_insert_with(|| {
            let mut levels = entry_levels(entry, sources.entries, sources.records, sources.decoded);
            levels.sort_unstable();
            LevelGroup {
                members: Vec::new(),
                levels,
                differing: None,
            }
        });
        group.members.push(index);
        if group.levels.is_empty() {
            level_function_loss(
                losses,
                entry,
                "its Directory level names no decoded Definition Levels property",
            );
        }
    }
    descriptions(&properties, groups, losses)
}

fn descriptions(
    properties: &[(&DirectoryEntry, String)],
    mut groups: BTreeMap<i64, LevelGroup>,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<i64, String> {
    let text = |index: usize| properties.get(index).map_or("", |(_, text)| text.as_str());
    let mut covering: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for (&value, group) in &mut groups {
        let first = group.members.first().copied();
        group.differing = first.and_then(|first| {
            group
                .members
                .iter()
                .copied()
                .find(|&member| text(member) != text(first))
        });
        for &level in &group.levels {
            covering.entry(level).or_default().push(value);
        }
    }
    let mut candidates: BTreeMap<i64, LevelCandidates> = BTreeMap::new();
    let mut descriptions = BTreeMap::new();
    for (level, values) in covering {
        let covered = values.iter().filter_map(|value| groups.get(value));
        let Some(first) = covered
            .clone()
            .filter_map(|group| group.members.first())
            .min()
            .copied()
        else {
            continue;
        };
        let differing = covered
            .filter_map(|group| {
                let own = group.members.first().copied()?;
                if text(own) == text(first) {
                    group.differing
                } else {
                    Some(own)
                }
            })
            .min();
        if differing.is_none() {
            descriptions.insert(level, text(first).to_owned());
        }
        candidates.insert(level, LevelCandidates { first, differing });
    }
    let mut conflicts = BTreeMap::new();
    for group in groups.values() {
        let conflicting = group
            .levels
            .iter()
            .filter(|level| {
                candidates
                    .get(level)
                    .is_some_and(|level| level.differing.is_some())
            })
            .collect::<Vec<_>>();
        let Some((&&level, further)) = conflicting.split_first() else {
            continue;
        };
        let Some(at) = candidates.get(&level) else {
            continue;
        };
        for &member in &group.members {
            let other = if text(at.first) == text(member) {
                at.differing
            } else {
                Some(at.first)
            };
            let (Some(other), Some((entry, _))) = (other, properties.get(member)) else {
                continue;
            };
            let other = properties.get(other).map_or(0, |(entry, _)| entry.sequence);
            let further = match further.len() {
                0 => String::new(),
                count => format!(", and so on {count} further level(s)"),
            };
            conflicts.insert(
                member,
                (
                    *entry,
                    format!(
                        "on level {level} its description differs from that of D{other}, so the layer \
                     of that level states no description{further}"
                ),
                ),
            );
        }
    }
    for (entry, reason) in conflicts.into_values() {
        level_function_loss(losses, entry, &reason);
    }
    descriptions
}

fn level_function_loss(losses: &mut Vec<LossNote>, entry: &DirectoryEntry, reason: &str) {
    losses.push(
        IgesLossCode::LevelFunctionNotProjected
            .note(format!("level function D{}: {reason}", entry.sequence))
            .with_provenance(entry.loss_provenance()),
    );
}

fn is_iges_source(source: Option<&cadmpeg_ir::SourceObjectAssociation>) -> bool {
    source.is_some_and(|source| source.format == cadmpeg_ir::codec_id!("iges"))
}

/// The levels an entry is on: its Directory level, or the levels of the
/// Definition Levels property among `decoded` its negative level points to.
pub(in crate::entities) fn entry_levels(
    entry: &DirectoryEntry,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    decoded: &BTreeSet<u32>,
) -> Vec<i64> {
    match entry.level {
        Some(level) if level >= 0 => vec![level],
        Some(level) => {
            let Some(property) = super::definition_levels(level, entries, decoded)
                .and_then(|property| records.get(&property.sequence))
            else {
                return Vec::new();
            };
            let count = property.count(1).unwrap_or(0);
            (0..count)
                .filter_map(|index| {
                    2_usize
                        .checked_add(index)
                        .and_then(|field| property.integer(field))
                })
                .collect()
        }
        None => Vec::new(),
    }
}

fn entity_label(entry: &DirectoryEntry) -> Option<&str> {
    std::str::from_utf8(&entry.label)
        .ok()
        .map(str::trim)
        .filter(|label| !label.is_empty())
}
