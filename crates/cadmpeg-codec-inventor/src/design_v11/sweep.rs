// SPDX-License-Identifier: Apache-2.0
//! Partial Sweep definitions with source selections and parameter bindings.

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{SpineLimits, Sweep, SweepControls, SweepGuide, SweepSection};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOption, SolidOutput, Targets,
};
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, Picks, Selection};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::operations::selections::{path_read, state_profile, SketchData};
use super::Reads;
use crate::design::{PmDcParameter, PmDcUnitDimension, ReadParameter};
use crate::feature::loft_sweep::ResolvedSelection;
use crate::feature::{
    FeatureInventory, PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty,
    PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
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
    let reads = reads.parameters;
    let sources = unique_index(
        inventory
            .features
            .iter()
            .map(|source| (source.id(), source)),
    );
    let properties = unique_index(inventory.properties.iter().map(|property| {
        (
            (
                property.identity.segment_token.as_str(),
                property.identity.record_ordinal,
            ),
            property,
        )
    }));
    let parameters = unique_index(parameters.iter().map(|parameter| {
        (
            (
                parameter.identity.segment_token.as_str(),
                parameter.identity.record_ordinal,
            ),
            parameter,
        )
    }));
    let reads = unique_index(
        reads
            .iter()
            .map(|parameter| (parameter.native_ref.as_str(), parameter)),
    );
    for feature in &mut ir.design.features {
        let FeatureOperation::Native {
            kind,
            native_options,
            source_settings,
            ..
        } = &feature.definition.operation
        else {
            continue;
        };
        if kind.as_str() != "inventor:Sweep" {
            continue;
        }
        let Some(source) = feature
            .native_ref
            .as_ref()
            .and_then(|id| sources.get(id.as_str()))
            .and_then(Option::as_ref)
        else {
            continue;
        };
        let property = |ordinal| {
            properties
                .get(&(source.identity.segment_token.as_str(), ordinal))
                .and_then(Option::as_ref)
                .copied()
        };
        let Some(partial) = sweep_operands(source, property) else {
            continue;
        };
        ctx.charge_entities(1, "project partial Inventor Sweep")?;
        let mut options = native_options.clone();
        for (slot, reference) in source.properties.references().iter().enumerate() {
            let Some(ordinal) = reference.record_ordinal().filter(|_| reference.qualified()) else {
                continue;
            };
            let key = cadmpeg_ir::design::names::CodecName::new(
                &cadmpeg_ir::codec_id!("inventor"),
                &format!("sweep_slot_{slot}"),
            )
            .ok_or_else(|| CodecError::malformed("Inventor feature slot key is blank"))?;
            let value = parameters
                .get(&(source.identity.segment_token.as_str(), ordinal))
                .and_then(Option::as_ref)
                .and_then(|raw| reads.get(raw.id().as_str()))
                .and_then(Option::as_ref)
                .map(|read| parameter_option(read))
                .or_else(|| {
                    property(ordinal).and_then(|record| match record.kind {
                        PmDcFeaturePropertyKind::Boolean { value, .. } => {
                            Some(NativeOption::Bool(Dimension::Literal(value)))
                        }
                        PmDcFeaturePropertyKind::Enumeration { value, .. } => {
                            Some(NativeOption::Integer(Dimension::Literal(i64::from(value))))
                        }
                        _ => cadmpeg_core::text::NonBlankString::new(record.id())
                            .map(|id| NativeOption::Text(Dimension::Literal(id))),
                    })
                });
            if let Some(value) = value {
                ctx.charge_entities(1, "retain Inventor feature operand")?;
                options.insert(key, value);
            }
        }
        let settings = source_settings.clone();
        let Some((profile, profile_resolved)) =
            profile_selection(partial.profile, selection_reads, sketches)
        else {
            continue;
        };
        let Some((path, path_resolved)) = path_selection(partial.path, selection_reads) else {
            continue;
        };
        let mut guides = Vec::new();
        let mut rail_read = false;
        if let Some(rail) = partial.rail {
            let Some((path, read)) = path_selection(rail, selection_reads) else {
                continue;
            };
            rail_read = read;
            guides.push(SweepGuide { path, extent: None });
        }
        feature.definition.operation = FeatureOperation::Sweep(Box::new(Sweep {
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
    }
    Ok(())
}

fn parameter_option(read: &ReadParameter) -> NativeOption {
    match read.dimension {
        PmDcUnitDimension::Length => NativeOption::Length(Dimension::Parameter(read.id.clone())),
        PmDcUnitDimension::Angle => NativeOption::Angle(Dimension::Parameter(read.id.clone())),
        PmDcUnitDimension::Dimensionless => {
            NativeOption::Real(Dimension::Parameter(read.id.clone()))
        }
    }
}

/// The section selection of a partial sweep: the resolved sketch profile
/// where the profile joins hold, otherwise the unread selection that names
/// the record. The flag states whether the read resolved.
fn profile_selection(
    record: &PmDcFeatureProperty,
    selection_reads: &std::collections::BTreeMap<String, ResolvedSelection>,
    sketches: SketchData<'_>,
) -> Option<(OrderedSelection, bool)> {
    if let Some(ResolvedSelection::Profile(read)) = selection_reads.get(record.id().as_str()) {
        if let Ok(selection) = state_profile(Some(read), sketches) {
            return Some((selection, true));
        }
    }
    unread(record).map(|selection| (selection, false))
}

/// The path selection of a partial sweep: the resolved sketch curves or
/// stored wire edges where the path join holds, otherwise the unread
/// selection that names the record. The flag states whether the read
/// resolved.
fn path_selection(
    record: &PmDcFeatureProperty,
    selection_reads: &std::collections::BTreeMap<String, ResolvedSelection>,
) -> Option<(OrderedSelection, bool)> {
    if let Some(ResolvedSelection::Path(read)) = selection_reads.get(record.id().as_str()) {
        if let Ok(selection) = path_read(read) {
            return Some((selection, true));
        }
    }
    unread(record).map(|selection| (selection, false))
}

fn unread(record: &PmDcFeatureProperty) -> Option<OrderedSelection> {
    Some(Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: Some(vec![record.id()].try_into().ok()?),
    })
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
    if !matches!(&resolve(source, &property, slots[15])?.kind, PmDcFeaturePropertyKind::References { family: PmDcFeatureReferenceFamily::ObjectCollection, items } if items.marker() == 2 && items.references().len() == 1 && items.references()[0].index() != 0)
    {
        return None;
    }
    let boolean = match resolve(source, &property, slots[2])?.kind {
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PartOperation,
            type_value: 5,
            value: 1,
        } => Boolean::NewBody,
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PartOperation,
            type_value: 5,
            value: 2,
        } => Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::unread(Anchor::Input)),
        },
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PartOperation,
            type_value: 5,
            value: 3,
        } => Boolean::Apply {
            op: BooleanOp::Join,
            targets: Some(Targets::unread(Anchor::Input)),
        },
        _ => return None,
    };
    let boundary = resolve(source, &property, slots[0])?;
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::BoundaryPatch,
        items,
    } = &boundary.kind
    else {
        return None;
    };
    let first = items.references().first()?;
    let profile = selection_record(source, &property, *first)?;
    let path = selection_record(source, &property, slots[1])?;
    let rail = if slots[11].index() != 0 {
        Some(selection_record(source, &property, slots[11])?)
    } else {
        None
    };
    Some(PartialSweep {
        profile,
        path,
        rail,
        boolean,
    })
}

#[cfg(test)]
mod tests;
