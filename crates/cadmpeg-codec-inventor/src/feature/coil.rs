// SPDX-License-Identifier: Apache-2.0
//! Coil construction controls and native retention.

use std::collections::{BTreeMap, HashSet};

use cadmpeg_ir::report::loss::LossNote;

use super::{
    FeatureInventory, PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty,
    PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
};
use crate::label::ClassId;
use crate::loss::InventorLossCode;
use crate::units::point_mm;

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
    Extent,
    Operands,
}

impl NativeReason {
    pub(crate) const fn detail(self) -> &'static str {
        match self {
            Self::Marker => "property vector requires the type-2 form",
            Self::Slots => "property vector requires its operand layout",
            Self::Operation => "slot 0 requires its Coil operation and input/result body joins",
            Self::Profile => "slot 1 requires its Coil profile selection",
            Self::Axis => "slot 2 requires its Coil axis controls and orientation",
            Self::Extent => "slot 5 requires a supported Coil extent enumeration",
            Self::Operands => {
                "shape parameters, end options, profile join, or result body are unresolved"
            }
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
    if slot(0, super::PART_OPERATION_TYPE)
        .and_then(PmDcFeatureProperty::part_operation)
        .and_then(super::operation::BodyBoolean::from_code)
        .is_none()
    {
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
    if !slot(2, crate::sketch::spatial::WORK_AXIS_TYPE).is_some_and(|record| {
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
    if !slot(5, EXTENT_TYPE).is_some_and(|record| {
        matches!(
            record.kind,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Auxiliary,
                type_value: 3,
                value: 0..=3,
            }
        )
    }) {
        return Err(NativeReason::Extent);
    }
    Err(NativeReason::Operands)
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
    let properties = crate::record_identity::record_index(&inventory.properties);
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

pub(super) const EXTENT_TYPE: [u8; 16] = [
    0xb8, 0x0c, 0xb1, 0x4f, 0xd2, 0x11, 0x58, 0xd6, 0x60, 0x00, 0x13, 0xa9, 0x9d, 0xcc, 0xef, 0xb0,
];

pub(super) fn parse_extent(
    _: &cadmpeg_core::decode::DecodeContext<'_>,
    source: cadmpeg_core::decode::View<'_>,
    version: u8,
) -> Result<super::PmDcFeaturePropertyPayload, cadmpeg_core::CodecError> {
    super::parse_terminated_enumeration(
        source,
        version,
        "coil extent",
        PmDcFeatureEnumFamily::Auxiliary,
    )
}

pub(super) fn project(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    source: &PmDcFeature,
    label: &crate::label::PmDcFeatureLabel,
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
    let op = super::operation::BodyBoolean::from_code(property(0)?.part_operation()?)?;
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
            match index.parameter_value(source.identity.segment_token.as_str(), ordinal)? {
                super::ParameterValue::Real(value) => Some(value.get()),
                _ => None,
            }
        });
    let shape = shape(
        extent,
        super::length_parameter(source, 6, index).map(cadmpeg_ir::scalar::Length::get),
        super::length_parameter(source, 7, index).map(cadmpeg_ir::scalar::Length::get),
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
                hand: Some(Dimension::Literal(hand(boolean(4)?))),
                ..Helix::new(placement, shape)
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
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::reference::ReferenceRule;
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
    let origin = origin.map(cadmpeg_ir::scalar::FiniteReal::get);
    let span = span.map(cadmpeg_ir::scalar::FiniteReal::get);
    let sign = if reversed { -1.0 } else { 1.0 };
    let z = UnitVector3::normalized(Vector3::new(span[0] * sign, span[1] * sign, span[2] * sign))?;
    let origin = FinitePoint3::new(point_mm(&origin))?;
    let x = ReferenceRule::INVENTOR_COIL.direction(z);
    Some(Construction {
        resolved: Some(cadmpeg_ir::design::construction::FrameValue::from_axes(
            origin, z, x,
        )?),
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved_in: BTreeMap::new(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feature::tests::{reference, test_feature, test_property};
    use crate::feature::{PmDcFeatureEnumFamily, BOUNDARY_PATCH_TYPE, PART_OPERATION_TYPE};
    use crate::pmdc::PmDcReferenceList;
    use crate::record_identity::RecordTypeId;
    use crate::sketch::spatial::WORK_AXIS_TYPE;
    use cadmpeg_ir::scalar::FiniteReal;

    fn typed_property(
        ordinal: u32,
        type_id: [u8; 16],
        kind: PmDcFeaturePropertyKind,
    ) -> PmDcFeatureProperty {
        let mut property = test_property(ordinal, kind);
        property.identity.type_id = RecordTypeId::from_bytes(type_id);
        property
    }

    fn coil_with_op(op: u16) -> (PmDcFeature, Vec<PmDcFeatureProperty>) {
        let mut slots = [(0, 0); 20];
        for (i, slot) in slots.iter_mut().enumerate() {
            *slot = (i, u32::try_from(i + 1).expect("slot"));
        }
        let feature = test_feature(0, 20, &slots);
        let properties = vec![
            typed_property(
                1,
                PART_OPERATION_TYPE,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::PartOperation,
                    type_value: 5,
                    value: op,
                },
            ),
            typed_property(
                2,
                BOUNDARY_PATCH_TYPE,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::BoundaryPatch,
                    items: PmDcReferenceList::new(2, None, vec![reference(0x8000_0020)])
                        .expect("reference list"),
                },
            ),
            typed_property(
                3,
                WORK_AXIS_TYPE,
                PmDcFeaturePropertyKind::WorkAxis {
                    entity_flags: 0,
                    values: vec![0, 0],
                    origin: [FiniteReal::new(0.0).unwrap(); 3],
                    span: [
                        FiniteReal::new(0.0).unwrap(),
                        FiniteReal::new(0.0).unwrap(),
                        FiniteReal::new(1.0).unwrap(),
                    ],
                    references: PmDcReferenceList::new(2, None, vec![]).expect("reference list"),
                    marker: false,
                    state: 0,
                },
            ),
        ];
        (feature, properties)
    }

    #[test]
    fn admission_accepts_all_body_boolean_operations_and_does_not_report_polarity() {
        for op in [1_u16, 2, 3, 4] {
            let (feature, properties) = coil_with_op(op);
            let reason = admission(&feature, |ordinal| {
                properties
                    .iter()
                    .find(|p| p.identity.record_ordinal == ordinal)
            })
            .err()
            .expect("missing extent refuses coil");
            assert!(
                !matches!(reason, NativeReason::Operands | NativeReason::Operation),
                "op {op} misreported as {reason:?}"
            );
        }
    }
}
