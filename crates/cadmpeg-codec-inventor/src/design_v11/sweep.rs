// SPDX-License-Identifier: Apache-2.0
//! Partial Sweep definitions with source selections and parameter bindings.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{SpineLimits, Sweep, SweepControls, SweepGuide, SweepSection};
use cadmpeg_ir::design::options::{BodyForm, Boolean, SolidOutput};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::operations::boolean;
use super::operations::selections::{path_selection, profile_selection, SketchData};
use super::partial_operands::{Kind, Partial, Records};
use super::Reads;
use crate::design::PmDcParameter;
use crate::feature::loft_sweep::ResolvedSelection;
use crate::feature::operation::BodyBoolean;
use crate::feature::{
    FeatureInventory, PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeatureReferenceFamily,
};
use crate::loss::InventorLossCode;

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    inventory: &FeatureInventory,
    parameters: &[PmDcParameter],
    reads: Reads<'_>,
    selection_reads: &std::collections::BTreeMap<String, ResolvedSelection>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let sketches = SketchData {
        sketches: &reads.sketches.sketches,
        entities: &reads.sketches.entities,
        arrangements: None,
    };
    super::partial_operands::project(
        ctx,
        ir,
        Records {
            inventory,
            parameters,
            reads: reads.parameters,
        },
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
            let Some((profile, profile_resolved)) =
                profile_selection(partial.profile, selection_reads, sketches)
            else {
                return Ok(None);
            };
            let Some((path, path_resolved)) = path_selection(partial.path, selection_reads) else {
                return Ok(None);
            };
            let mut guides = Vec::new();
            let mut rail_read = false;
            if let Some(rail) = partial.rail {
                let Some((path, read)) = path_selection(rail, selection_reads) else {
                    return Ok(None);
                };
                rail_read = read;
                guides.push(SweepGuide { path, extent: None });
            }
            let operation = FeatureOperation::Sweep(Box::new(Sweep {
                section: SweepSection::Profile(profile),
                path,
                controls: SweepControls {
                    orientation: None,
                    twist: None,
                    scaling: None,
                },
                guides,
                extent: None,
                placement: None,
                limits: SpineLimits {
                    start: None,
                    end: None,
                },
                transition: None,
                output: SolidOutput {
                    body: Some(BodyForm::Solid),
                    boolean: Some(partial.boolean),
                },
                native_options: options,
                source_settings: settings,
            }));
            let unread = [profile_resolved, path_resolved]
                .iter()
                .filter(|read| !**read)
                .count();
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
            let further = match partial.further_sections {
                0 => String::new(),
                count => format!("; it leaves {count} further section selection(s) unread"),
            };
            losses.push(InventorLossCode::FeatureSweepDefinitionPartial.note(format!(
            "{retained}{further}; the path law, orientation, controls, and result topology remain unresolved."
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

/// The retained operands of a partial sweep.
pub(super) struct PartialSweep<'a> {
    /// The profile-selection record of the section.
    pub(super) profile: &'a PmDcFeatureProperty,
    /// The profile-selection record of the path.
    pub(super) path: &'a PmDcFeatureProperty,
    /// The guide-rail path selection (slot 11).
    pub(super) rail: Option<&'a PmDcFeatureProperty>,
    /// The part operation.
    pub(super) boolean: Boolean,
    /// Section selections after the first, which are not read.
    pub(super) further_sections: usize,
}

/// The retained operands of a sweep whose path form or controls differ from
/// the admitted zero-control form. The property vector keeps the sweep operand
/// slots, the part operation may create, cut, or join, the construction,
/// orientation, and scaling enumerations may hold any value, and slot 11 may
/// select a guide rail. A non-null slot outside the operand slots keeps the
/// sweep native.
pub(super) fn sweep_operands<'a>(
    source: &PmDcFeature,
    property: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
) -> Option<PartialSweep<'a>> {
    fn resolve<'a>(
        source: &PmDcFeature,
        property: &impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
        reference: crate::pmdc::PmDcReference,
    ) -> Option<&'a PmDcFeatureProperty> {
        if !reference.qualified() {
            return None;
        }
        let record = property(reference.record_ordinal()?)?;
        (record.identity.segment_token == source.identity.segment_token
            && record.save_version_major == source.save_version_major())
        .then_some(record)
    }

    fn selection_record<'a>(
        source: &PmDcFeature,
        property: &impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
        reference: crate::pmdc::PmDcReference,
    ) -> Option<&'a PmDcFeatureProperty> {
        let record = resolve(source, property, reference)?;
        match record.kind {
            PmDcFeaturePropertyKind::ProfileSelection { value: 0, .. } => Some(record),
            _ => None,
        }
    }

    let slots = source.properties.references();
    if source.properties.marker() != 2 || slots.len() < 16 {
        return None;
    }
    if slots.iter().enumerate().any(|(slot, reference)| {
        reference.index() != 0 && ![0, 1, 2, 3, 4, 7, 8, 9, 10, 11, 15].contains(&slot)
    }) {
        return None;
    }
    let result = resolve(source, &property, slots[15])?;
    result.sole_result()?;
    if result
        .listed(PmDcFeatureReferenceFamily::ObjectCollection)?
        .marker()
        != 2
    {
        return None;
    }
    let boolean = boolean(
        resolve(source, &property, slots[2])?
            .part_operation()
            .and_then(BodyBoolean::from_code)?,
    );
    let boundary = resolve(source, &property, slots[0])?;
    let items = boundary.listed(PmDcFeatureReferenceFamily::BoundaryPatch)?;
    let first = items.references().first()?;
    let profile = selection_record(source, &property, *first)?;
    let path = selection_record(source, &property, slots[1])?;
    let rail = if slots[11].index() != 0 {
        Some(selection_record(source, &property, slots[11])?)
    } else {
        None
    };
    Some(PartialSweep {
        further_sections: items.references().len() - 1,
        profile,
        path,
        rail,
        boolean,
    })
}

#[cfg(test)]
mod tests;
