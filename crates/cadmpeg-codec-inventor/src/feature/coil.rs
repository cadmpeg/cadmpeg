// SPDX-License-Identifier: Apache-2.0
//! Coil construction controls and native retention.

use std::collections::HashSet;

use cadmpeg_core::decode::unique_index;
use cadmpeg_ir::report::loss::LossNote;

use super::{
    ClassId, FeatureInventory, PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty,
    PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
};
use crate::loss::InventorLossCode;

pub(crate) const CLASS_BYTES: [u8; 16] = [
    0xda, 0x14, 0x19, 0xb4, 0xd2, 0x11, 0xda, 0xd0, 0x60, 0x00, 0x12, 0xa9, 0x9d, 0xcc, 0xef, 0xb0,
];
pub(crate) const CLASS_ID: ClassId =
    ClassId(cadmpeg_ir::native::bytes::NativeBytes::new(CLASS_BYTES));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeReason {
    Marker,
    Slots,
    Operation,
    Profile,
    Axis,
    Polarity,
}

impl NativeReason {
    pub(crate) const fn detail(self) -> &'static str {
        match self {
            Self::Marker => "property vector requires the type-2 form",
            Self::Slots => "property vector requires its operand layout",
            Self::Operation => "slot 0 requires its Coil operation and input/result body joins",
            Self::Profile => "slot 1 requires its Coil profile selection",
            Self::Axis => "slot 2 requires its Coil axis controls and orientation",
            Self::Polarity => "slot 3 Boolean construction role and polarity are unresolved",
        }
    }

    fn note(self) -> LossNote {
        InventorLossCode::FeatureCoilOperandsNative.note(format!(
            "Retained Inventor Coil natively: {}.",
            self.detail()
        ))
    }
}

pub(crate) fn admission<'a>(
    source: &PmDcFeature,
    mut property: impl FnMut(u32) -> Option<&'a PmDcFeatureProperty>,
) -> Result<(), NativeReason> {
    if source.properties.marker() != 2 {
        return Err(NativeReason::Marker);
    }
    if source.properties.references().len() != 20 {
        return Err(NativeReason::Slots);
    }
    let mut slot = |index: usize, expected| {
        let reference = source.properties.references()[index];
        let ordinal = reference.record_ordinal()?;
        let record = property(ordinal)?;
        (reference.qualified()
            && record.identity.segment_token == source.identity.segment_token
            && record.identity.record_ordinal == ordinal
            && record.save_version_major == source.save_version_major
            && record.identity.type_id.as_str() == crate::pmdc::type_id_string(expected))
        .then_some(record)
    };
    if !slot(0, super::PART_OPERATION_TYPE).is_some_and(|record| {
        matches!(
            record.kind,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::PartOperation,
                type_value: 5,
                value: 1,
            }
        )
    }) {
        return Err(NativeReason::Operation);
    }
    if !slot(1, super::BOUNDARY_PATCH_TYPE).is_some_and(|record| {
        matches!(
            &record.kind,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::BoundaryPatch, items,
            } if items.marker() == 2 && items.references().len() == 1
                && items.references()[0].qualified() && items.references()[0].index() != 0
        )
    }) {
        return Err(NativeReason::Profile);
    }
    if !slot(2, super::WORK_AXIS_TYPE).is_some_and(|record| {
        matches!(
            &record.kind,
            PmDcFeaturePropertyKind::WorkAxis {
                entity_flags: 0, values, references, marker: false, state: 0 | 1, span, ..
            } if values.len() == if source.save_version_major > 21 { 3 } else { 2 }
                && values.iter().all(|value| *value == 0) && references.marker() == 2
                && references.references().is_empty()
                && span.iter().any(|component| component.get() != 0.0)
        )
    }) {
        return Err(NativeReason::Axis);
    }
    Err(NativeReason::Polarity)
}

pub(crate) fn native_losses(
    inventory: &FeatureInventory,
    nodes: super::node::Nodes<'_>,
) -> Vec<LossNote> {
    if !inventory
        .labels
        .iter()
        .any(|label| label.class_id() == CLASS_ID)
    {
        return Vec::new();
    }
    let properties = unique_index(inventory.properties.iter().map(|record| {
        (
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            ),
            record,
        )
    }));
    let placed = nodes
        .native()
        .map(|(node, _)| node.record.as_str())
        .collect::<HashSet<_>>();
    let owners = inventory
        .labels
        .iter()
        .filter(|label| label.class_id() == CLASS_ID)
        .filter_map(|label| {
            Some((
                label.identity.segment_token.as_str(),
                label.header.owner.record_ordinal()?,
            ))
        })
        .collect::<HashSet<_>>();
    inventory
        .features
        .iter()
        .filter(|source| {
            owners.contains(&(
                source.identity.segment_token.as_str(),
                source.identity.record_ordinal,
            ))
        })
        .filter(|source| placed.contains(source.id().as_str()))
        .filter_map(|source| {
            admission(source, |ordinal| {
                properties
                    .get(&(source.identity.segment_token.as_str(), ordinal))?
                    .as_ref()
                    .copied()
            })
            .err()
        })
        .map(NativeReason::note)
        .collect()
}

#[cfg(test)]
pub(crate) mod tests;

pub(super) const SENSE_TYPE: [u8; 16] = [
    0x9f, 0x8f, 0x2a, 0x40, 0xd2, 0x11, 0x20, 0xe6, 0x60, 0x00, 0xaa, 0xab, 0xc8, 0x43, 0x3c, 0xb0,
];
pub(super) const EXTENT_TYPE: [u8; 16] = [
    0xb8, 0x0c, 0xb1, 0x4f, 0xd2, 0x11, 0x58, 0xd6, 0x60, 0x00, 0x13, 0xa9, 0x9d, 0xcc, 0xef, 0xb0,
];

pub(super) fn parse_extent(
    _: &cadmpeg_core::decode::DecodeContext<'_>,
    source: cadmpeg_core::decode::View<'_>,
    version: u8,
) -> Result<super::PmDcFeaturePropertyPayload, cadmpeg_core::CodecError> {
    let mut cursor = crate::pmdc::Cursor::new(source);
    let header = super::content_header(&mut cursor, version)?;
    let type_value = cursor.i16("coil extent type")?;
    let value = cursor.u16("coil extent value")?;
    if cursor.u32("coil extent terminal")? != 0 {
        return Err(cadmpeg_core::CodecError::malformed(
            "Inventor Coil extent terminal is invalid",
        ));
    }
    cursor.finish("coil extent")?;
    Ok(super::property(
        version,
        header,
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::Auxiliary,
            type_value,
            value,
        },
    ))
}

pub(super) fn project(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    source: &PmDcFeature,
    label: &super::PmDcFeatureLabel,
    index: &super::ProjectionIndex<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<Result<super::FeatureResult, cadmpeg_core::CodecError>> {
    use super::operation::Operation;
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::swept::Helix;
    if source.properties.marker() != 2 || source.properties.references().len() != 20 {
        return None;
    }
    let property = |slot| super::slot_property(source, slot, index);
    let boolean = |slot| match property(slot)?.kind {
        PmDcFeaturePropertyKind::Boolean { value, .. } => Some(value),
        _ => None,
    };
    let PmDcFeaturePropertyKind::Enumeration {
        family: PmDcFeatureEnumFamily::PartOperation,
        type_value: 5,
        value,
    } = property(0)?.kind
    else {
        return None;
    };
    let op = output_operation(value)?;
    let PmDcFeaturePropertyKind::Enumeration {
        family: PmDcFeatureEnumFamily::Auxiliary,
        type_value: 3,
        value: extent,
    } = property(5)?.kind
    else {
        return None;
    };
    let turns = source.properties.references()[8]
        .record_ordinal()
        .and_then(|ordinal| {
            index
                .parameters
                .get(&(source.identity.segment_token.as_str(), ordinal))?
                .as_ref()
                .and_then(|p| match index.parameter_values.get(p.id().as_str())? {
                    super::ParameterValue::Real(value) => Some(value.get()),
                    _ => None,
                })
        });
    let shape = shape(
        extent,
        super::length_parameter(source, 6, index).map(|v| v.get()),
        super::length_parameter(source, 7, index).map(|v| v.get()),
        turns,
        super::angle_parameter(source, 9, index)?,
    )?;
    let PmDcFeaturePropertyKind::WorkAxis { origin, span, .. } = &property(2)?.kind else {
        return None;
    };
    let placement = axis_frame(*origin, *span, boolean(3)?)?;
    let options = end_options(boolean, |slot| super::angle_parameter(source, slot, index))?;
    let boundary = super::BoundaryProfile::new(source, label, 1, index)?;
    let result = match super::feature_result(ctx, source, 19, index)? {
        Ok(result) => result,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor Coil") {
        return Some(Err(error));
    }
    index.note_operation(
        &source.id(),
        Operation::Coil {
            profile: boundary.resolve(index),
            helix: Box::new(Helix {
                placement,
                start: None,
                shape,
                hand: Some(Dimension::Literal(hand(boolean(4)?))),
            }),
            op,
            options,
        },
    );
    losses.push(InventorLossCode::FeatureCoilAxisAssumed.note(
        "Read the Coil slot-3 Boolean as axis reversal; false preserves the work-axis span.",
    ));
    if boolean(10)? || boolean(13)? {
        losses.push(
            InventorLossCode::FeatureCoilEndSpansAssumed.note(
                "Read each Coil end angular pair as transition angle followed by flat angle.",
            ),
        );
        losses.push(InventorLossCode::FeatureCoilEndsDropped.note("Typed the Coil helix without flat start or end conditions; retained the conditions and angular spans in native options."));
    }
    Some(Ok(result))
}

fn shape(
    extent: u16,
    pitch_value: Option<f64>,
    height_value: Option<f64>,
    turns_value: Option<f64>,
    taper: cadmpeg_ir::scalar::Angle,
) -> Option<cadmpeg_ir::design::ops::swept::HelixShape> {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape, HelixTaper, SpiralLaw};
    use cadmpeg_ir::scalar::{NonZeroLength, PositiveLength, PositiveReal};
    let pitch = pitch_value
        .and_then(PositiveLength::new)
        .map(Dimension::Literal);
    let height = height_value
        .and_then(PositiveLength::new)
        .map(Dimension::Literal);
    let turns = turns_value
        .and_then(PositiveReal::new)
        .map(Dimension::Literal);
    Some(match extent {
        0 => HelixShape::Helix {
            law: Some(HelixLaw::PitchTurns {
                pitch: Some(pitch?),
                turns: Some(turns?),
            }),
            taper: Some(HelixTaper::Angle(Dimension::Literal(taper))),
        },
        1 => HelixShape::Helix {
            law: Some(HelixLaw::HeightTurns {
                height: Some(height?),
                turns: Some(turns?),
            }),
            taper: Some(HelixTaper::Angle(Dimension::Literal(taper))),
        },
        2 => HelixShape::Helix {
            law: Some(HelixLaw::PitchHeight {
                pitch: Some(pitch?),
                height: Some(height?),
            }),
            taper: Some(HelixTaper::Angle(Dimension::Literal(taper))),
        },
        3 => HelixShape::Spiral {
            law: Some(SpiralLaw::PitchTurns {
                pitch: Some(Dimension::Literal(NonZeroLength::new(pitch_value?)?)),
                turns: Some(turns?),
            }),
        },
        _ => return None,
    })
}

fn output_operation(value: u16) -> Option<super::operation::BodyBoolean> {
    use super::operation::BodyBoolean;
    Some(match value {
        1 => BodyBoolean::NewBody,
        2 => BodyBoolean::Cut,
        3 => BodyBoolean::Join,
        4 => BodyBoolean::Intersect,
        _ => return None,
    })
}

fn hand(counterclockwise: bool) -> cadmpeg_ir::design::options::Hand {
    use cadmpeg_ir::design::options::Hand;
    if counterclockwise {
        Hand::Right
    } else {
        Hand::Left
    }
}

fn axis_frame(
    origin: [cadmpeg_ir::scalar::FiniteReal; 3],
    span: [cadmpeg_ir::scalar::FiniteReal; 3],
    reversed: bool,
) -> Option<
    cadmpeg_ir::design::construction::Construction<cadmpeg_ir::design::construction::kinds::Frame>,
> {
    use cadmpeg_ir::design::construction::Construction;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
    let origin = origin.map(cadmpeg_ir::scalar::FiniteReal::get);
    let span = span.map(cadmpeg_ir::scalar::FiniteReal::get);
    let sign = if reversed { -1.0 } else { 1.0 };
    let z = UnitVector3::normalized(Vector3::new(span[0] * sign, span[1] * sign, span[2] * sign))?;
    let seed = if z.as_raw().x.abs() < 0.9 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    let x = UnitVector3::normalized(seed - z.as_raw().scale(seed.dot(*z.as_raw())))?;
    let y = UnitVector3::normalized(z.as_raw().cross(*x.as_raw()))?;
    Some(Construction {
        resolved: Some(cadmpeg_ir::design::construction::FrameValue {
            origin: FinitePoint3::new(Point3::new(
                origin[0] * 10.0,
                origin[1] * 10.0,
                origin[2] * 10.0,
            ))?,
            x_axis: x,
            y_axis: y,
            z_axis: z,
        }),
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved_in: Default::default(),
    })
}

fn end_options(
    boolean: impl Fn(usize) -> Option<bool>,
    angle: impl Fn(usize) -> Option<cadmpeg_ir::scalar::Angle>,
) -> Option<cadmpeg_ir::design::options::NativeOptions> {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::options::NativeOption;
    let mut options = cadmpeg_ir::design::options::NativeOptions::new();
    for (slot, key) in [
        (10, cadmpeg_ir::codec_name!("inventor:flat_start")),
        (13, cadmpeg_ir::codec_name!("inventor:flat_end")),
    ] {
        options.insert(key, NativeOption::Bool(Dimension::Literal(boolean(slot)?)));
    }
    for (slot, key) in [
        (
            11,
            cadmpeg_ir::codec_name!("inventor:start_transition_angle"),
        ),
        (12, cadmpeg_ir::codec_name!("inventor:start_flat_angle")),
        (14, cadmpeg_ir::codec_name!("inventor:end_transition_angle")),
        (15, cadmpeg_ir::codec_name!("inventor:end_flat_angle")),
    ] {
        options.insert(key, NativeOption::Angle(Dimension::Literal(angle(slot)?)));
    }
    Some(options)
}
