// SPDX-License-Identifier: Apache-2.0
//! Typed operations from the admitted Inventor operands.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{Limit, PatternLayout, Spacing, Span};
use cadmpeg_ir::design::ops::swept::ExtrudeOrigin;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::CadIr;

use crate::feature::operation::Operation;
use crate::loss::InventorLossCode;

mod bend_controls;
mod body;
mod recorded;
pub(super) mod selections;
mod swept;
pub(super) use swept::boolean;

pub(super) use selections::{datum_feature, edge_witness, projected_source};

/// The feature records that operations project from.
#[derive(Clone, Copy)]
pub(super) struct Records<'a> {
    pub(super) features: &'a [crate::feature::PmDcFeature],
    pub(super) patterns: &'a [crate::feature::PmDcPatternFeature],
    pub(super) properties: &'a [crate::feature::PmDcFeatureProperty],
}

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    records: Records<'_>,
    parameters: &[crate::design::PmDcParameter],
    reads: super::Reads<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Records {
        features: records,
        patterns,
        properties,
    } = records;
    if ir.model.product_definitions.is_empty() {
        return Ok(());
    }
    // One arrangement per sketch serves every feature that cuts it.
    let arrangements = cadmpeg_ir::design::regions::Arrangements::default();
    let curves = reads.sketches.curve_entities();
    let records = cadmpeg_core::decode::unique_index(records.iter().map(|r| (r.id(), r)));
    let patterns = cadmpeg_core::decode::unique_index(patterns.iter().map(|r| (r.id(), r)));
    let property_records = properties;
    let properties = cadmpeg_core::decode::unique_index(properties.iter().map(|property| {
        (
            (
                property.identity.segment_token.as_str(),
                property.identity.record_ordinal,
            ),
            property,
        )
    }));
    let parameters = cadmpeg_core::decode::unique_index(parameters.iter().map(|p| {
        (
            (p.identity.segment_token.as_str(), p.identity.record_ordinal),
            p,
        )
    }));
    let values = cadmpeg_core::decode::unique_index(
        reads
            .parameters
            .iter()
            .map(|parameter| (parameter.native_ref.as_str(), &parameter.id)),
    );
    let tolerances = ir.tolerances;
    for (node, recorded) in reads.nodes.stated() {
        let index = ir
            .design
            .features
            .binary_search_by(|item| item.id.cmp(&node.id))
            .map_err(|_| {
                CodecError::malformed("Inventor v11 feature is absent from its history")
            })?;
        let target = &mut ir.design.features[index];
        ctx.charge_entities(1, "project Inventor v11 operation")?;
        let (mut operation, reason, partial) = recorded::stated_with_nodes(
            recorded,
            selections::SketchData {
                sketches: &reads.sketches.sketches,
                entities: curves.as_ref(),
                arrangements: Some(&arrangements),
            },
            reads.nodes,
        );
        if withhold_planes(&mut operation, &tolerances) {
            losses.push(InventorLossCode::FeatureDesignOperationNative.note(format!(
                "Feature {} has an incomplete operation: a plane it names {}.",
                node.id,
                super::AXES_REFUSED
            )));
        }
        if unstated_seam(recorded, &operation) {
            losses.push(InventorLossCode::FeatureCornerSeamNative.note(format!(
                "Feature {} retains its corner seam as a native sheet-metal operation: its two edges have no design selection.",
                node.id
            )));
        }
        let mut definition = FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        };
        if let Some(record) = records.get(&node.record).and_then(Option::as_ref) {
            let named = |reference: crate::pmdc::PmDcReference| {
                let ordinal = reference.record_ordinal()?;
                let parameter = parameters
                    .get(&(record.identity.segment_token.as_str(), ordinal))?
                    .as_ref()?;
                values
                    .get(parameter.id().as_str())?
                    .as_ref()
                    .copied()
                    .cloned()
            };
            let binding = |slot: usize| {
                if slot == 6
                    && matches!(recorded, Operation::OffsetFaces { .. })
                    && record.save_version_major() != 20
                {
                    return None;
                }
                let reference = if slot == 6
                    && matches!(
                        recorded,
                        Operation::Thicken {
                            controls: Some(_),
                            ..
                        } | Operation::OffsetFaces { .. }
                    )
                    && record.properties.references().get(slot)?.index() == 0
                {
                    let list = record.properties.references().first()?.record_ordinal()?;
                    let list = properties
                        .get(&(record.identity.segment_token.as_str(), list))?
                        .as_ref()?;
                    let crate::feature::PmDcFeaturePropertyKind::References { items, .. } =
                        &list.kind
                    else {
                        return None;
                    };
                    let [selected] = items.references() else {
                        return None;
                    };
                    let wrapper = properties
                        .get(&(
                            record.identity.segment_token.as_str(),
                            selected.record_ordinal()?,
                        ))?
                        .as_ref()?;
                    let crate::feature::PmDcFeaturePropertyKind::ThickenSelection {
                        parameter, ..
                    } = &wrapper.kind
                    else {
                        return None;
                    };
                    *parameter
                } else {
                    *record.properties.references().get(slot)?
                };
                named(reference)
            };
            if let FeatureOperation::Extrude(extrude) = &mut definition.operation {
                if matches!(
                    extrude.profile.picks,
                    cadmpeg_ir::design::selection::Picks::Unread
                ) && extrude.profile.native.is_none()
                {
                    let patch = record
                        .properties
                        .references()
                        .get(1)
                        .and_then(|reference| reference.record_ordinal())
                        .and_then(|ordinal| {
                            properties.get(&(record.identity.segment_token.as_str(), ordinal))
                        })
                        .and_then(Option::as_ref)
                        .filter(|property| {
                            matches!(
                                property.kind,
                                crate::feature::PmDcFeaturePropertyKind::References {
                                    family:
                                        crate::feature::PmDcFeatureReferenceFamily::BoundaryPatch,
                                    ..
                                }
                            )
                        });
                    if let Some(patch) = patch {
                        extrude.profile.native = vec![patch.id()].try_into().ok();
                    }
                }
                if let Some(span) = &mut extrude.span {
                    let bind = |limit: &mut Limit<_>, slot| {
                        if let (Limit::Amount(amount), Some(id)) = (limit, binding(slot)) {
                            *amount = Dimension::Parameter(id);
                        }
                    };
                    match span {
                        Span::Between { start, end } => {
                            bind(end, 4);
                            bind(start, 27);
                        }
                        Span::Symmetric { amount, .. } => {
                            if let Some(id) = binding(4) {
                                *amount = Some(Dimension::Parameter(id));
                            }
                        }
                    }
                }
            }
            if matches!(recorded, Operation::CornerSeam { .. }) {
                if let FeatureOperation::SheetMetal(sheet) = &mut definition.operation {
                    bind_corner_seam(&mut sheet.kind, &binding);
                    for (key, slot) in [
                        (cadmpeg_ir::codec_name!("inventor:gap"), 3),
                        (cadmpeg_ir::codec_name!("inventor:thickness"), 2),
                        (cadmpeg_ir::codec_name!("inventor:auxiliary_length"), 4),
                        (cadmpeg_ir::codec_name!("inventor:relief_size"), 12),
                    ] {
                        if let Some(id) = binding(slot) {
                            sheet.native_options.insert(
                                key,
                                cadmpeg_ir::design::options::NativeOption::Length(
                                    Dimension::Parameter(id),
                                ),
                            );
                        }
                    }
                    if let Some(id) = binding(18) {
                        sheet.native_options.insert(
                            cadmpeg_ir::codec_name!("inventor:overlap_ratio"),
                            cadmpeg_ir::design::options::NativeOption::Real(Dimension::Parameter(
                                id,
                            )),
                        );
                    }
                }
            }
            bind_operands(&mut definition.operation, recorded, &binding);
            if matches!(
                recorded,
                Operation::Bend(_) | Operation::BendWithUnreadLine { .. }
            ) {
                bend_controls::bind(
                    &mut definition.operation,
                    record,
                    |reference| {
                        properties
                            .get(&(
                                record.identity.segment_token.as_str(),
                                reference.record_ordinal()?,
                            ))
                            .copied()
                            .flatten()
                    },
                    named,
                );
            }
            if let (Operation::Shell { overrides, .. }, FeatureOperation::Shell(shell)) =
                (recorded, &mut definition.operation)
            {
                for (face, (_, _, native)) in shell.faces.iter_mut().zip(overrides) {
                    if let Some(Some(id)) = values.get(native.as_str()) {
                        face.thickness = Some(Dimension::Parameter((*id).clone()));
                    }
                }
            }
            let controls = crate::feature::source_options::controls(recorded, record, |ordinal| {
                properties
                    .get(&(record.identity.segment_token.as_str(), ordinal))
                    .copied()
                    .flatten()
            });
            let mut controls = controls;
            if matches!(
                recorded,
                Operation::Thicken { .. } | Operation::OffsetFaces { .. }
            ) {
                if let Some(id) = binding(12) {
                    controls.insert(
                        cadmpeg_ir::codec_name!("inventor:property_12_parameter"),
                        cadmpeg_ir::design::options::NativeOption::Real(Dimension::Parameter(id)),
                    );
                }
            }
            if !controls.is_empty() {
                if let Some(options) = definition.operation.native_options_mut() {
                    ctx.charge_entities(
                        cadmpeg_core::decode::u64_from_index(controls.len()),
                        "state Inventor operation controls",
                    )?;
                    options.extend(controls);
                } else {
                    losses.push(InventorLossCode::FeatureDesignOperationNative.note(format!(
                        "Feature {} has source controls that its design operation cannot state.",
                        node.id
                    )));
                }
            }
        }
        if let Some(pattern) = patterns.get(&node.record).and_then(Option::as_ref) {
            let binding = |slot: usize| {
                let ordinal = pattern.property_slots.get(slot)?.record_ordinal()?;
                let parameter = parameters
                    .get(&(pattern.identity.segment_token.as_str(), ordinal))?
                    .as_ref()?;
                values
                    .get(parameter.id().as_str())?
                    .as_ref()
                    .copied()
                    .cloned()
            };
            if bind_pattern_pitches(
                &mut definition.operation,
                crate::feature::pattern::spacing_slots(pattern),
                &binding,
            ) {
                losses.extend(crate::feature::pattern::computation_assumed_loss(
                    pattern,
                    property_records,
                ));
                losses.extend(crate::feature::pattern::whole_length_assumed_loss(
                    pattern,
                    property_records,
                ));
            } else {
                bind_circular_angle(
                    &mut definition.operation,
                    crate::feature::circpat::tail_slots(pattern),
                    &binding,
                );
            }
        }
        if let (Operation::Fillet { sets }, FeatureOperation::Fillet(fillet)) =
            (recorded, &mut definition.operation)
        {
            bind_stations(fillet, sets, |native| values.get(native).copied().flatten());
            losses.extend(station_losses(&node.id, sets));
        }
        target.definition = definition;
        if partial {
            target.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        }
        if let Some(reason) = reason {
            losses.push(InventorLossCode::FeatureDesignOperationNative.note(format!(
                "Feature {} has an incomplete operation: {reason}.",
                node.id
            )));
        }
    }
    Ok(())
}

/// Names the radius parameter of each station of a variable radius.
fn bind_stations<'a>(
    fillet: &mut cadmpeg_ir::design::ops::dressup::Fillet,
    sets: &[crate::feature::operation::operands::FilletSet],
    parameter: impl Fn(&str) -> Option<&'a cadmpeg_ir::design::ids::ParameterId>,
) {
    use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize};
    for (source, target) in sets.iter().zip(&mut fillet.sets) {
        if let FilletSet::Edges { section, .. } = target {
            if let Some(FilletSize::Variable(stations)) = &mut section.size {
                for (station, (_, _, native)) in stations.points.iter_mut().zip(&source.stations) {
                    if let Some(id) = parameter(native) {
                        station.value = Some(Dimension::Parameter(id.clone()));
                    }
                }
            }
        }
    }
}

/// The assumptions of a variable radius that the record does not settle.
fn station_losses(
    feature: &cadmpeg_ir::design::ids::FeatureId,
    sets: &[crate::feature::operation::operands::FilletSet],
) -> Vec<LossNote> {
    let variable = || sets.iter().filter(|set| !set.stations.is_empty());
    let mut losses = Vec::new();
    if variable().next().is_some() {
        losses.push(InventorLossCode::FeatureVariableFilletControlsAssumed.note(format!(
            "Feature {feature} is a variable-radius edge fillet with the constant edge-fillet Boolean reading; interpolation is unspecified and the set control is read as false continuity."
        )));
    }
    if variable().any(|set| !set.stations_on_edge_ends()) {
        losses.push(InventorLossCode::FeatureVariableFilletStationAssumed.note(format!(
            "Feature {feature} states a variable-radius station that is not compared with an end of its joined input edge; the work point of the station record is read as a point on that edge."
        )));
    }
    losses
}

/// Leaves the resolved value of each plane whose axes the design check
/// refuses out of `operation`, and returns whether there is one. The plane
/// keeps the record it names.
fn withhold_planes(operation: &mut FeatureOperation, tolerances: &Tolerances) -> bool {
    let mut planes = Vec::new();
    match operation {
        FeatureOperation::Extrude(extrude) => {
            if let Some(ExtrudeOrigin::Plane(plane)) = &mut extrude.origin {
                planes.push(plane);
            }
            if let Some(Span::Between { start, end }) = &mut extrude.span {
                for limit in [start, end] {
                    if let Limit::ToPlane(plane) = &mut **limit {
                        planes.push(plane);
                    }
                }
            }
        }
        FeatureOperation::Hole(hole) => {
            if let Some(Limit::ToPlane(plane)) = &mut hole.extent {
                planes.push(plane);
            }
        }
        FeatureOperation::Draft(draft) => planes.extend(&mut draft.neutral),
        _ => {}
    }
    let mut withheld = false;
    for plane in planes {
        withheld |= plane
            .resolved
            .take_if(|value| !value.is_orthonormal(tolerances))
            .is_some();
    }
    withheld
}

/// Whether a seam reading has a native design operation.
fn unstated_seam(recorded: &Operation, operation: &FeatureOperation) -> bool {
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
    matches!(recorded, Operation::CornerSeam { seam: Some(_), .. })
        && !matches!(operation, FeatureOperation::SheetMetal(sheet)
            if matches!(sheet.kind, SheetMetalKind::CornerSeam { .. }))
}

/// Replace the literal seam gap and relief size by their parameters.
fn bind_corner_seam(
    kind: &mut cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind,
    binding: &impl Fn(usize) -> Option<cadmpeg_ir::design::ids::ParameterId>,
) {
    use cadmpeg_ir::design::ops::sheet_metal::{CornerRelief, CornerSeamForm, SheetMetalKind};

    let SheetMetalKind::CornerSeam { seam, relief, .. } = kind else {
        return;
    };
    if let CornerSeamForm::Butt { gap: Some(gap) }
    | CornerSeamForm::Overlap { gap: Some(gap), .. } = seam
    {
        if let Some(id) = binding(3) {
            *gap = Dimension::Parameter(id);
        }
    }
    if let Some(
        CornerRelief::Round {
            diameter: Some(size),
        }
        | CornerRelief::Square { width: Some(size) },
    ) = relief
    {
        if let Some(id) = binding(12) {
            *size = Dimension::Parameter(id);
        }
    }
}

fn bind_operands(
    operation: &mut FeatureOperation,
    recorded: &Operation,
    binding: &impl Fn(usize) -> Option<cadmpeg_ir::design::ids::ParameterId>,
) {
    use cadmpeg_ir::design::ops::dressup::{HoleBottom, HoleHead, HoleShape};
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
    use cadmpeg_ir::design::options::Thickness;

    fn set<T>(
        dimension: &mut Option<Dimension<T>>,
        id: Option<cadmpeg_ir::design::ids::ParameterId>,
    ) {
        if let (Some(dimension), Some(id)) = (dimension, id) {
            *dimension = Dimension::Parameter(id);
        }
    }

    match (recorded, operation) {
        (Operation::Coil { .. }, FeatureOperation::HelicalSweep(coil)) => {
            use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape, HelixTaper, SpiralLaw};
            match &mut coil.helix.shape {
                HelixShape::Helix { law, taper } => {
                    match law {
                        Some(HelixLaw::PitchTurns { pitch, turns }) => {
                            set(pitch, binding(6));
                            set(turns, binding(8));
                        }
                        Some(HelixLaw::HeightTurns { height, turns }) => {
                            set(height, binding(7));
                            set(turns, binding(8));
                        }
                        Some(HelixLaw::PitchHeight { pitch, height }) => {
                            set(pitch, binding(6));
                            set(height, binding(7));
                        }
                        Some(HelixLaw::Native(_)) | None => {}
                    }
                    if let Some(HelixTaper::Angle(angle)) = taper {
                        if let Some(id) = binding(9) {
                            *angle = Dimension::Parameter(id);
                        }
                    }
                }
                HelixShape::Spiral {
                    law: Some(SpiralLaw::PitchTurns { pitch, turns }),
                } => {
                    set(pitch, binding(6));
                    set(turns, binding(8));
                }
                _ => {}
            }
            for (key, slot) in [
                (
                    cadmpeg_ir::codec_name!("inventor:start_transition_angle"),
                    11,
                ),
                (cadmpeg_ir::codec_name!("inventor:start_flat_angle"), 12),
                (cadmpeg_ir::codec_name!("inventor:end_transition_angle"), 14),
                (cadmpeg_ir::codec_name!("inventor:end_flat_angle"), 15),
            ] {
                if let (Some(cadmpeg_ir::design::options::NativeOption::Angle(angle)), Some(id)) =
                    (coil.native_options.get_mut(&key), binding(slot))
                {
                    *angle = Dimension::Parameter(id);
                }
            }
        }
        (Operation::Hole(_), FeatureOperation::Hole(hole)) => {
            if let Some(Limit::Amount(amount)) = &mut hole.extent {
                if let Some(id) = binding(2) {
                    *amount = Dimension::Parameter(id);
                }
            }
            if let HoleShape::Bore(bore) = &mut hole.shape {
                set(&mut bore.diameter, binding(1));
                match &mut bore.head {
                    Some(HoleHead::Counterbore { diameter, depth }) => {
                        set(diameter, binding(3));
                        set(depth, binding(4));
                    }
                    Some(HoleHead::Countersink(cone)) => {
                        set(&mut cone.diameter, binding(3));
                        set(&mut cone.angle, binding(5));
                    }
                    _ => {}
                }
                if let Some(HoleBottom::DrillPoint { angle, .. }) = &mut bore.bottom {
                    set(angle, binding(6));
                }
            }
        }
        (Operation::Shell { .. }, FeatureOperation::Shell(shell)) => {
            match (&mut shell.thickness, binding(3)) {
                (Some(Thickness::OneSide { value, .. }), Some(id)) => {
                    *value = Some(Dimension::Parameter(id));
                }
                (Some(Thickness::Symmetric(value)), Some(id)) => *value = Dimension::Parameter(id),
                _ => {}
            }
        }
        (Operation::Draft { .. }, FeatureOperation::Draft(draft)) => {
            use cadmpeg_ir::design::ops::dressup::DraftAngle;
            if let ([set], Some(id)) = (
                draft.sets.as_mut_slice(),
                binding(crate::feature::face_draft::ANGLE_SLOT),
            ) {
                set.angle = Some(DraftAngle::One(Dimension::Parameter(id)));
            }
        }
        (Operation::OffsetFaces { .. }, FeatureOperation::Offset(offset)) => {
            if let ([set], Some(id)) = (offset.sets.as_mut_slice(), binding(6)) {
                let negative = set
                    .distance
                    .as_ref()
                    .is_some_and(|d| matches!(d, Dimension::Literal(v) if v.get() < 0.0));
                set.distance = Some(if negative {
                    Dimension::Negated(id)
                } else {
                    Dimension::Parameter(id)
                });
            }
        }
        (Operation::Thicken { .. }, FeatureOperation::Thicken(thicken)) => {
            match (&mut thicken.thickness, binding(6)) {
                (Some(Thickness::OneSide { value, .. }), Some(id)) => {
                    *value = Some(Dimension::Parameter(id));
                }
                (Some(Thickness::Symmetric(value)), Some(id)) => {
                    *value = Dimension::Parameter(id);
                }
                _ => {}
            }
        }
        (
            Operation::Wall { .. }
            | Operation::AttachedPlate { .. }
            | Operation::WallWithUnreadAttachment { .. },
            FeatureOperation::SheetMetal(sheet),
        ) => match &mut sheet.kind {
            SheetMetalKind::Wall { thickness, .. } => set(thickness, binding(3)),
            SheetMetalKind::AttachedPlate { thickness, .. } => {
                if let Some(id) = binding(3) {
                    *thickness = Dimension::Parameter(id);
                }
            }
            _ => {}
        },
        (
            Operation::Bend(_) | Operation::BendWithUnreadLine { .. },
            FeatureOperation::SheetMetal(sheet),
        ) => match &mut sheet.kind {
            SheetMetalKind::Bend { radius, .. } => set(radius, binding(1)),
            SheetMetalKind::AttachedBend { inside_radius, .. } => {
                if let Some(id) = binding(1) {
                    *inside_radius = Dimension::Parameter(id);
                }
            }
            _ => {}
        },
        _ => {}
    }
}

/// Binds the pitch of each linear pattern run to the spacing parameter of its
/// direction slot. Returns whether `operation` states a linear pattern.
fn bind_pattern_pitches(
    operation: &mut FeatureOperation,
    slots: [usize; 2],
    binding: &impl Fn(usize) -> Option<cadmpeg_ir::design::ids::ParameterId>,
) -> bool {
    let FeatureOperation::Pattern(pattern) = operation else {
        return false;
    };
    let PatternLayout::Linear(layout) = &mut pattern.layout else {
        return false;
    };
    for (run, slot) in [Some(&mut layout.first), layout.second.as_mut()]
        .into_iter()
        .zip(slots)
    {
        if let (Some(run), Some(id)) = (run, binding(slot)) {
            match &mut run.run.spacing {
                Spacing::Pitch {
                    pitch: Some(pitch), ..
                }
                | Spacing::Span {
                    span: Some(pitch), ..
                } => *pitch = Dimension::Parameter(id),
                _ => {}
            }
        }
    }
    true
}

/// Binds the angular run of a circular pattern to the first parameter its tail
/// names.
fn bind_circular_angle(
    operation: &mut FeatureOperation,
    mut slots: impl Iterator<Item = usize>,
    binding: &impl Fn(usize) -> Option<cadmpeg_ir::design::ids::ParameterId>,
) {
    let FeatureOperation::Pattern(pattern) = operation else {
        return;
    };
    let PatternLayout::Circular(layout) = &mut pattern.layout else {
        return;
    };
    let Some(id) = slots.find_map(binding) else {
        return;
    };
    match &mut layout.angular.spacing {
        Spacing::Span {
            span: Some(span), ..
        } => *span = Dimension::Parameter(id),
        Spacing::Pitch {
            pitch: Some(pitch), ..
        } => *pitch = Dimension::Parameter(id),
        _ => {}
    }
}

type Projected<T> = Result<T, &'static str>;

#[cfg(test)]
mod tests;
