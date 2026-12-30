// SPDX-License-Identifier: Apache-2.0
//! Partial Sweep definitions with source selections and parameter bindings.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{
    Guide, Loft, LoftShape, Section, Spine, SpineLimits, Sweep, SweepControls, SweepGuide,
    SweepSection,
};
use cadmpeg_ir::design::options::{BodyForm, Boolean, SolidOutput};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::operations::selections::{resolved_selection, SelectionKind};
use super::partial_operands::{Kind, Operands, Partial};
use super::FinishIndex;
use crate::feature::loft_sweep::ResolvedSelection;
use crate::feature::{
    PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
};
use crate::loss::InventorLossCode;

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    index: &FinishIndex<'_>,
    selection_reads: &std::collections::BTreeMap<String, ResolvedSelection>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let sketches = index.sketches;
    super::partial_operands::project(
        ctx,
        ir,
        index,
        &Kind {
            native: "inventor:Sweep",
            word: "sweep",
            charge: "project partial Inventor Sweep",
        },
        |source, property| sweep_operands(source, property),
        |Partial {
             source,
             operands: partial,
             options,
             source_settings: settings,
             ..
         }| {
            let Some((profile, profile_resolved)) = resolved_selection(
                partial.profile,
                selection_reads,
                SelectionKind::Profile(sketches),
            ) else {
                return Ok(None);
            };
            let mut extra_profiles = Vec::with_capacity(partial.extra_profiles.len());
            let mut extra_unread = 0_usize;
            for extra in &partial.extra_profiles {
                let Some((selection, resolved)) =
                    resolved_selection(extra, selection_reads, SelectionKind::Profile(sketches))
                else {
                    return Ok(None);
                };
                if !resolved {
                    extra_unread = extra_unread.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("Inventor sweep section count overflow")
                    })?;
                }
                extra_profiles.push(selection);
            }
            let Some((path, path_resolved)) =
                resolved_selection(partial.path, selection_reads, SelectionKind::Path)
            else {
                return Ok(None);
            };
            let mut guides = Vec::new();
            let mut rail_read = false;
            if let Some(rail) = partial.rail {
                let Some((path, read)) =
                    resolved_selection(rail, selection_reads, SelectionKind::Path)
                else {
                    return Ok(None);
                };
                rail_read = read;
                guides.push(path);
            }
            let output = SolidOutput {
                body: Some(BodyForm::Solid),
                boolean: Some(partial.boolean),
                ..SolidOutput::new()
            };
            let operation = if extra_profiles.is_empty() {
                FeatureOperation::Sweep(Box::new(Sweep {
                    guides: guides.into_iter().map(SweepGuide::new).collect(),
                    native_options: options,
                    source_settings: settings,
                    ..Sweep::new(
                        SweepSection::Profile(profile),
                        path,
                        SweepControls::new(),
                        SpineLimits::new(),
                        output,
                    )
                }))
            } else {
                let mut sections =
                    Vec::with_capacity(extra_profiles.len().checked_add(1).ok_or_else(|| {
                        CodecError::malformed("Inventor sweep section count overflow")
                    })?);
                sections.push(Section::of(profile));
                sections.extend(extra_profiles.into_iter().map(Section::of));
                FeatureOperation::Loft(Box::new(Loft {
                    sections,
                    spine: Some(Spine::Path {
                        path,
                        controls: Box::new(SweepControls::new()),
                    }),
                    guides: guides.into_iter().map(Guide::new).collect(),
                    native_options: options,
                    source_settings: settings,
                    ..Loft::new(LoftShape::new(), output)
                }))
            };
            let unread = [profile_resolved, path_resolved]
                .iter()
                .filter(|read| !**read)
                .count()
                .checked_add(extra_unread)
                .ok_or_else(|| CodecError::malformed("Inventor sweep unread count overflow"))?;
            let wire_path = path_resolved
                && matches!(
                    selection_reads.get(partial.path.id().as_str()),
                    Some(ResolvedSelection::Path(
                        crate::feature::operation::PathRead::Wire { .. }
                    ))
                );
            let retained = if unread == 0 {
                format!(
                    "Sweep {} reads its section and path selections",
                    source.id()
                )
            } else {
                format!(
                    "Sweep {} retains {} of its section and path selections as unread",
                    source.id(),
                    unread
                )
            };
            losses.push(InventorLossCode::FeatureSweepDefinitionPartial.note(format!(
                "{retained}; the path law, orientation, controls, and result topology remain unresolved."
            )));
            if wire_path {
                losses.push(InventorLossCode::FeatureSweepPathWireAssumed.note(format!(
                "Sweep {} keeps its path as stored straight wire edges with their end points and midpoints: the chain order and travel direction run from the stored first edge, and the tangents are the chord directions (DE-06).",
                source.id()
            )));
            }
            if partial.rail.is_some() {
                if rail_read {
                    losses.push(InventorLossCode::FeatureSweepGuideRailEffectUnresolved.note(format!(
                    "Sweep {} reads its guide-rail path as sketch curves; the rail effect on the section is unresolved (DE-06).",
                    source.id()
                )));
                } else {
                    losses.push(InventorLossCode::FeatureSweepGuideRailNative.note(format!(
                    "Sweep {} retains its guide-rail path as an unread guide; the rail effect on the section is unresolved.",
                    source.id()
                )));
                }
            }
            Ok(Some(operation))
        },
    )
}

pub(super) struct PartialSweep<'a> {
    pub(super) profile: &'a PmDcFeatureProperty,
    pub(super) extra_profiles: Vec<&'a PmDcFeatureProperty>,
    pub(super) path: &'a PmDcFeatureProperty,
    pub(super) rail: Option<&'a PmDcFeatureProperty>,
    pub(super) boolean: Boolean,
}

pub(super) fn sweep_operands<'a>(
    source: &'a PmDcFeature,
    property: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
) -> Option<PartialSweep<'a>> {
    let slots = source.properties.references();
    if source.properties.marker() != 2 || slots.len() < 16 {
        return None;
    }
    if slots.iter().enumerate().any(|(slot, reference)| {
        reference.index() != 0 && ![0, 1, 2, 3, 4, 7, 8, 9, 10, 11, 15].contains(&slot)
    }) {
        return None;
    }
    let operands = Operands { source, property };
    let selection = |reference| {
        operands.record(reference).filter(|record| {
            matches!(
                record.kind,
                PmDcFeaturePropertyKind::ProfileSelection { entity_link, value: 0 }
                    if entity_link.index() != 0
            )
        })
    };
    let boolean = operands.boolean(slots[2], slots[15])?;
    let items = operands
        .record(slots[0])?
        .listed(PmDcFeatureReferenceFamily::BoundaryPatch)?;
    let (first, rest) = items.references().split_first()?;
    let profile = selection(*first)?;
    let extra_profiles = rest
        .iter()
        .map(|reference| selection(*reference))
        .collect::<Option<Vec<_>>>()?;
    let path = selection(slots[1])?;
    let rail = if slots[11].index() != 0 {
        Some(selection(slots[11])?)
    } else {
        None
    };
    Some(PartialSweep {
        profile,
        extra_profiles,
        path,
        rail,
        boolean,
    })
}

#[cfg(test)]
mod tests;
