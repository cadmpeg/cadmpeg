// SPDX-License-Identifier: Apache-2.0
//! Body and face motion in a `PmDc` feature.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, NonzeroVector3, UnitVector3};
use cadmpeg_ir::transform::ProperRigidTransform;
use cadmpeg_ir::transform::Transform;

use super::maps::BodyOperand;
use super::operation::{operands::FaceRead, Operation, Turn};
use super::result::FeatureResult;
use super::{
    PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeatureReferenceFamily, ProjectionIndex,
};
use crate::label::PmDcFeatureLabel;
use crate::pmdc::PmDcReference;
use crate::sketch::PmDcTransform;
use crate::units::MM_PER_CM;

pub(super) const TRANSFORM_LIST_TYPE: [u8; 16] = [
    0x29, 0xfe, 0x00, 0x08, 0xd5, 0x11, 0xdd, 0x35, 0x10, 0x00, 0x36, 0x97, 0xab, 0x9f, 0x0a, 0xb5,
];
pub(crate) const BODY_SELECTION_TYPE: [u8; 16] = [
    0x83, 0xaa, 0xda, 0xd5, 0x4f, 0x43, 0x75, 0xda, 0xcd, 0x10, 0x03, 0xb2, 0x60, 0xa8, 0xa4, 0x22,
];
pub(super) const MOTION_MODE_TYPE: [u8; 16] = [
    0xfb, 0x79, 0x82, 0xef, 0x33, 0x47, 0xf2, 0x4f, 0x71, 0x81, 0x33, 0x96, 0x8e, 0xff, 0xfa, 0x3f,
];

pub(super) const MOVE_CLASS_ID: crate::label::ClassId =
    crate::label::ClassId(cadmpeg_ir::native::bytes::NativeBytes::new([
        0xde, 0xa6, 0xa6, 0x8f, 0x4c, 0x4b, 0x52, 0x91, 0x88, 0xca, 0x31, 0xb5, 0x63, 0x01, 0x98,
        0xc8,
    ]));
pub(super) const ROTATE_CLASS_ID: crate::label::ClassId =
    crate::label::ClassId(cadmpeg_ir::native::bytes::NativeBytes::new([
        0xe6, 0xda, 0x3f, 0x26, 0x92, 0x4b, 0x5d, 0xab, 0x8e, 0x1b, 0xc5, 0xa9, 0x3f, 0xea, 0xd7,
        0xde,
    ]));
pub(super) const MOVE_BODY_CLASS_ID: crate::label::ClassId =
    crate::label::ClassId(cadmpeg_ir::native::bytes::NativeBytes::new([
        0xe9, 0x9f, 0x83, 0x2b, 0x7a, 0x42, 0x95, 0xa1, 0xd9, 0x76, 0x33, 0x83, 0xbe, 0xa1, 0x7c,
        0xce,
    ]));

type PropertyIndex<'a> = HashMap<(&'a str, u32), Option<&'a PmDcFeatureProperty>>;
type TransformIndex<'a> = HashMap<(&'a str, u32), Option<&'a PmDcTransform>>;

struct Motion<'a> {
    operation: Operation,
    selection: &'a PmDcFeatureProperty,
    bodies: Vec<String>,
}

fn resolve<'a, T>(
    source: &PmDcFeature,
    reference: PmDcReference,
    records: &HashMap<(&str, u32), Option<&'a T>>,
) -> Option<&'a T> {
    records
        .get(&(
            source.identity.segment_token.as_str(),
            reference.record_ordinal()?,
        ))
        .copied()
        .flatten()
}

fn slot<'a>(
    source: &PmDcFeature,
    slot: usize,
    records: &PropertyIndex<'a>,
) -> Option<&'a PmDcFeatureProperty> {
    resolve(source, *source.properties.references().get(slot)?, records)
}

fn selection<'a>(
    source: &PmDcFeature,
    slot_index: usize,
    family: PmDcFeatureReferenceFamily,
    records: &PropertyIndex<'a>,
) -> Option<(&'a PmDcFeatureProperty, Vec<String>)> {
    let selection = slot(source, slot_index, records)?;
    let PmDcFeaturePropertyKind::References {
        family: actual,
        items,
    } = &selection.kind
    else {
        return None;
    };
    if *actual != family || items.references().is_empty() {
        return None;
    }
    let mut bodies = Vec::new();
    let mut distinct = HashSet::new();
    for reference in items.references() {
        let body = resolve(source, *reference, records)?;
        if !matches!(body.kind, PmDcFeaturePropertyKind::SurfaceBody { .. })
            || !distinct.insert(body.identity.record_ordinal)
        {
            return None;
        }
        bodies.push(body.id());
    }
    Some((selection, bodies))
}

fn transform(
    source: &PmDcFeature,
    reference: PmDcReference,
    transforms: &TransformIndex<'_>,
) -> Option<[[f64; 4]; 4]> {
    let transform = resolve(source, reference, transforms)?;
    crate::pmdc::type_id_eq(
        transform.identity.type_id.as_str(),
        crate::sketch::TRANSFORM_TYPE,
    )
    .then(|| transform.matrix.rows())
}

fn decode<'a>(
    source: &PmDcFeature,
    properties: &PropertyIndex<'a>,
    transforms: &TransformIndex<'_>,
) -> Option<Motion<'a>> {
    if source.properties.marker() != 2 {
        return None;
    }
    let dimensions = match source.properties.references().len() {
        3 => 2,
        13 => 9,
        _ => return None,
    };
    if !matches!(
        slot(source, dimensions, properties)?.kind,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::FeatureDimensions,
            ..
        }
    ) {
        return None;
    }
    match source.properties.references().len() {
        3 => {
            let (selection, bodies) = selection(
                source,
                0,
                PmDcFeatureReferenceFamily::ObjectCollection,
                properties,
            )?;
            let PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::TransformList,
                items,
            } = &slot(source, 1, properties)?.kind
            else {
                return None;
            };
            let [reference] = items.references() else {
                return None;
            };
            let matrix = transform(source, *reference, transforms)?;
            let (translation, rotation) = rigid_motion(matrix)?;
            Some(Motion {
                operation: Operation::MoveBody {
                    bodies: BodyOperand::local(selection.id(), bodies.clone()),
                    translation,
                    rotation,
                    copies: 0,
                },
                selection,
                bodies,
            })
        }
        13 => {
            let (selection, bodies) = selection(
                source,
                8,
                PmDcFeatureReferenceFamily::BodySelection,
                properties,
            )?;
            let faces = slot(source, 0, properties)?;
            let PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FaceCollection,
                items,
            } = &faces.kind
            else {
                return None;
            };
            if items.references().is_empty() {
                return None;
            }
            let mut distinct = HashSet::new();
            let mut has_face_indices = false;
            for reference in items.references() {
                let item = resolve(source, *reference, properties)?;
                let PmDcFeaturePropertyKind::FaceItem {
                    index_references, ..
                } = &item.kind
                else {
                    return None;
                };
                if !distinct.insert(item.identity.record_ordinal) {
                    return None;
                }
                has_face_indices |= !index_references.values().is_empty();
            }
            if !has_face_indices {
                return None;
            }
            if !matches!(
                slot(source, 1, properties)?.kind,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::Motion,
                    type_value: 2,
                    value: 2,
                }
            ) || [2, 3, 4, 5, 6, 7, 10]
                .into_iter()
                .any(|slot| source.properties.references()[slot].index() != 0)
                || !matches!(
                    slot(source, 11, properties)?.kind,
                    PmDcFeaturePropertyKind::Boolean { value: true, .. }
                )
            {
                return None;
            }
            let matrix = transform(source, source.properties.references()[12], transforms)?;
            if (0..3)
                .any(|row| (0..3).any(|col| matrix[row][col] != if row == col { 1.0 } else { 0.0 }))
            {
                return None;
            }
            let (translation, rotation) = rigid_motion(matrix)?;
            if rotation.is_some() {
                return None;
            }
            let vector = translation.get();
            let distance = vector.x.hypot(vector.y).hypot(vector.z);
            let direction = if distance == 0.0 {
                UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0))?
            } else {
                UnitVector3::normalized(vector)?
            };
            Some(Motion {
                operation: Operation::MoveFaces {
                    faces: FaceRead::Native(faces.id()),
                    direction,
                    distance: cadmpeg_ir::scalar::Length::new(distance)?,
                },
                selection,
                bodies,
            })
        }
        _ => None,
    }
}

fn rigid_motion(matrix: [[f64; 4]; 4]) -> Option<(FiniteVector3, Option<Turn>)> {
    let transform = ProperRigidTransform::new(Transform::from_matrix(matrix)?)?;
    let translation = transform
        .scaled_translation(PositiveReal::new(MM_PER_CM)?)?
        .translation();
    let turn = transform.axis_angle().map(|(direction, angle)| Turn {
        origin: FinitePoint3::ZERO,
        direction: NonzeroVector3::from(direction),
        angle,
    });
    Some((translation, turn))
}

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<Result<FeatureResult, CodecError>> {
    if !class_admits(label.class_id(), source.properties.references().len()) {
        losses.push(crate::loss::InventorLossCode::FeatureMotionOperandsNative.note(
            "Retained an Inventor Motion natively: class or slot count differs from the 3-slot body and 13-slot face forms.",
        ));
        return None;
    }
    let Some(motion) = decode(source, &index.properties, &index.transforms) else {
        losses.push(crate::loss::InventorLossCode::FeatureMotionOperandsNative.note(
            "Retained an Inventor Motion natively: operands or transform differ from the admitted rigid motion forms.",
        ));
        return None;
    };
    let Some(bodies) = motion
        .bodies
        .into_iter()
        .map(cadmpeg_core::text::NonBlankString::new)
        .collect::<Option<Vec<_>>>()
    else {
        losses.push(crate::loss::InventorLossCode::FeatureMotionOperandsNative.note(
            "Retained an Inventor Motion natively: body selection produced an empty native reference.",
        ));
        return None;
    };
    let Some(result) =
        FeatureResult::new(&source.identity, bodies, motion.selection.id()).transpose()
    else {
        losses.push(
            crate::loss::InventorLossCode::FeatureMotionOperandsNative.note(
                "Retained an Inventor Motion natively: result body identity does not resolve.",
            ),
        );
        return None;
    };
    if let Err(error) = ctx
        .charge_entities(1, "project Inventor motion result topology")
        .and_then(|()| super::charge_history_feature(ctx))
    {
        return Some(Err(error));
    }
    index.note_operation(&source.id(), motion.operation);
    Some(result)
}

#[cfg(test)]
mod tests;

pub(super) fn parser(type_id: [u8; 16]) -> Option<super::PropertyParser> {
    match type_id {
        TRANSFORM_LIST_TYPE => Some(parse_transform_list),
        BODY_SELECTION_TYPE => Some(parse_body_selection),
        MOTION_MODE_TYPE => Some(parse_mode),
        _ => None,
    }
}

fn parse_transform_list(
    _: &DecodeContext<'_>,
    source: cadmpeg_core::decode::View<'_>,
    version: u8,
) -> Result<super::PmDcFeaturePropertyPayload, CodecError> {
    super::parse_references(source, version, PmDcFeatureReferenceFamily::TransformList)
}

fn parse_body_selection(
    _: &DecodeContext<'_>,
    source: cadmpeg_core::decode::View<'_>,
    version: u8,
) -> Result<super::PmDcFeaturePropertyPayload, CodecError> {
    super::parse_references(source, version, PmDcFeatureReferenceFamily::BodySelection)
}

fn parse_mode(
    _: &DecodeContext<'_>,
    source: cadmpeg_core::decode::View<'_>,
    version: u8,
) -> Result<super::PmDcFeaturePropertyPayload, CodecError> {
    super::parse_enumeration(source, version, PmDcFeatureEnumFamily::Motion)
}

pub(crate) fn property_is_valid<'a>(
    property: &PmDcFeatureProperty,
    record_type: impl Fn(PmDcReference) -> Option<&'a str>,
) -> bool {
    use crate::pmdc::type_id_eq;
    let id = property.identity.type_id.as_str();
    let (expected, member_type): ([u8; 16], Option<[u8; 16]>) = match &property.kind {
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::ObjectCollection,
            ..
        } => (super::OBJECT_COLLECTION_TYPE, None),
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::FeatureDimensions,
            ..
        } => (super::FEATURE_DIMENSIONS_TYPE, None),
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::TransformList,
            ..
        } => (TRANSFORM_LIST_TYPE, Some(crate::sketch::TRANSFORM_TYPE)),
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::BodySelection,
            ..
        } => (BODY_SELECTION_TYPE, Some(super::SURFACE_BODY_TYPE)),
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::FaceCollection,
            ..
        } => (super::FACE_COLLECTION_TYPE, Some(super::FACE_ITEM_TYPE)),
        PmDcFeaturePropertyKind::FaceItem { index_references } => {
            return type_id_eq(id, super::FACE_ITEM_TYPE) && index_references.marker() == 2;
        }
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::Motion,
            type_value,
            ..
        } => {
            return type_id_eq(id, MOTION_MODE_TYPE) && *type_value == 2;
        }
        PmDcFeaturePropertyKind::SurfaceBody { .. } => {
            return type_id_eq(id, super::SURFACE_BODY_TYPE);
        }
        PmDcFeaturePropertyKind::Boolean { .. } => {
            return type_id_eq(id, super::BOOLEAN_TYPE)
                || type_id_eq(id, super::split::SPLIT_BOOLEAN_TYPE);
        }
        _ => {
            return ![
                super::OBJECT_COLLECTION_TYPE,
                super::FEATURE_DIMENSIONS_TYPE,
                super::SURFACE_BODY_TYPE,
                super::BOOLEAN_TYPE,
                TRANSFORM_LIST_TYPE,
                BODY_SELECTION_TYPE,
                super::FACE_COLLECTION_TYPE,
                super::FACE_ITEM_TYPE,
                MOTION_MODE_TYPE,
            ]
            .into_iter()
            .any(|reserved| type_id_eq(id, reserved));
        }
    };
    type_id_eq(id, expected)
        && match &property.kind {
            PmDcFeaturePropertyKind::References { family, items } => {
                let selection = matches!(
                    family,
                    PmDcFeatureReferenceFamily::BodySelection
                        | PmDcFeatureReferenceFamily::FaceCollection
                );
                let mut distinct = HashSet::new();
                let null_admitted = matches!(family, PmDcFeatureReferenceFamily::BodySelection);
                items.marker() == 2
                    && items.references().iter().all(|reference| {
                        (null_admitted && reference.index() == 0)
                            || ((!selection || distinct.insert(reference.index()))
                                && member_type.is_none_or(|expected| {
                                    record_type(*reference)
                                        .is_some_and(|found| type_id_eq(found, expected))
                                }))
                    })
            }
            _ => false,
        }
}

pub(crate) fn class_admits(class: crate::label::ClassId, property_count: usize) -> bool {
    match property_count {
        3 => [MOVE_CLASS_ID, MOVE_BODY_CLASS_ID, ROTATE_CLASS_ID].contains(&class),
        13 => class == MOVE_CLASS_ID,
        _ => false,
    }
}
