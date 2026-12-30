// SPDX-License-Identifier: Apache-2.0
//! Mirror operands and reflection in the part coordinate system.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FinitePoint3;

use super::operation::{MirrorPlane, Operation, PatternLaw, Seed};
use super::result::FeatureResult;
use super::{
    PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily, PmDcPatternFamily,
    PmDcPatternFeature, PmDcWorkPlane,
};
use crate::label::{ClassId, PmDcFeatureLabel};
use crate::pmdc::PmDcReference;
use crate::record_identity::history_feature_id;
use crate::sketch::PmDcTransform;
use crate::units::point_mm;

pub(crate) mod body_result;
pub(crate) mod instance_map;
pub(crate) mod plane_reference;
mod plane_result;

pub(crate) const SELECTION_TYPE: [u8; 16] = [
    0xbe, 0xf0, 0x6e, 0x8d, 0x35, 0x4c, 0xc7, 0xaa, 0xd7, 0xc8, 0x8d, 0xb7, 0xea, 0x9b, 0x0f, 0xfb,
];
pub(crate) const OPTIONS_TYPE: [u8; 16] = [
    0x5a, 0x4a, 0x68, 0x99, 0xd2, 0x11, 0x7f, 0xec, 0x60, 0x00, 0xb0, 0xab, 0xc8, 0x43, 0x3c, 0xb0,
];

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Property {
    Selection {
        control: u32,
        value: u32,
    },
    Options {
        bytes: cadmpeg_ir::native::bytes::NativeBytes<[u8; 9]>,
    },
    InstanceMap {
        source: PmDcReference,
        result: PmDcReference,
        owner: PmDcReference,
    },
    PlaneMap {
        source_index: u32,
        result: PmDcReference,
        owner: PmDcReference,
    },
    PlaneReference {
        owner: PmDcReference,
        target: PmDcReference,
        role: u32,
    },
}

fn parse_tail(
    source: cadmpeg_core::decode::View<'_>,
    version: u8,
    len: usize,
    definition: impl FnOnce(crate::reader::Cursor<'_>) -> Result<Property, CodecError>,
) -> Result<Option<super::PmDcFeaturePropertyPayload>, CodecError> {
    let mut cursor = crate::reader::Cursor::new(source);
    let header = crate::pmdc::content_header(&mut cursor, version)?;
    if cursor.remaining() != len {
        return Ok(None);
    }
    Ok(Some(super::property(
        version,
        header,
        PmDcFeaturePropertyKind::Mirror {
            definition: definition(cursor)?,
        },
    )))
}

pub(super) fn parse_selection(
    _: &DecodeContext<'_>,
    source: cadmpeg_core::decode::View<'_>,
    version: u8,
) -> Result<Option<super::PmDcFeaturePropertyPayload>, CodecError> {
    use crate::layout::pm_dc_mirror_selection_tail as layout;

    parse_tail(source, version, layout::LEN, |cursor| {
        let mut tail = cursor.into_view();
        let control = tail.req_u32_le()?;
        let value = tail.req_u32_le()?;
        Ok(Property::Selection { control, value })
    })
}

pub(super) fn parse_options(
    _: &DecodeContext<'_>,
    source: cadmpeg_core::decode::View<'_>,
    version: u8,
) -> Result<Option<super::PmDcFeaturePropertyPayload>, CodecError> {
    use crate::layout::pm_dc_mirror_options_tail as layout;

    parse_tail(source, version, layout::LEN, |mut cursor| {
        let bytes = cursor.array::<{ layout::LEN }>("mirror option bytes")?;
        Ok(Property::Options {
            bytes: bytes.into(),
        })
    })
}

const EPS_MIRROR_FRAME: f64 = 1.0e-10;
const MIRROR_CLASS: ClassId = ClassId(cadmpeg_ir::native::bytes::NativeBytes::new([
    0xa3, 0x26, 0xc2, 0xb6, 0xd2, 0x11, 0x26, 0x36, 0x60, 0x00, 0x2c, 0xab, 0x01, 0xf3, 0x1b, 0xb0,
]));
pub(crate) const IDENTITY: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

pub(crate) struct MirrorIndex<'a> {
    properties: HashMap<(&'a str, u32), Option<&'a PmDcFeatureProperty>>,
    transforms: HashMap<(&'a str, u32), Option<&'a PmDcTransform>>,
    planes: HashMap<(&'a str, u32), Option<&'a PmDcWorkPlane>>,
    plane_references: HashMap<(&'a str, u32), Option<&'a PmDcFeatureProperty>>,
    parents: HashMap<(&'a str, u32), Option<&'a super::sheet_metal::flange::Flange>>,
    generated_features: Option<HashMap<(&'a str, u32), Option<&'a super::PmDcFeature>>>,
    labels: HashMap<(&'a str, u32), Option<&'a PmDcFeatureLabel>>,
}

struct ResolvedMirror {
    operation: Operation,
    result: Option<MirrorResult>,
}

struct MirrorResult {
    native: String,
    bodies: Vec<NonBlankString>,
}

#[derive(Clone, Copy)]
pub(crate) enum Refusal {
    Slot7,
    Slot11,
    InstanceMap,
}

impl Refusal {
    fn note(self) -> cadmpeg_ir::report::loss::LossNote {
        let slot = match self {
            Self::Slot7 => 7,
            Self::Slot11 => 11,
            Self::InstanceMap => return crate::loss::InventorLossCode::FeatureMirrorInstanceMapNative.note(
                "Mirror instance-map or generated-body operands remain native outside the resolved body-copy and work-plane forms.",
            ),
        };
        crate::loss::InventorLossCode::FeatureMirrorBooleanNative.note(format!(
            "Mirror slot {slot} has a true Boolean with an unresolved construction role."
        ))
    }
}

impl<'a> MirrorIndex<'a> {
    pub(crate) fn new(
        properties: &'a [PmDcFeatureProperty],
        transforms: &'a [PmDcTransform],
        planes: &'a [PmDcWorkPlane],
    ) -> Self {
        Self {
            generated_features: None,
            labels: HashMap::new(),
            parents: HashMap::new(),
            properties: crate::record_identity::record_index(properties),
            transforms: crate::record_identity::record_index(transforms),
            planes: crate::record_identity::record_index(planes),
            plane_references: unique_index(properties.iter().filter_map(|record| {
                let PmDcFeaturePropertyKind::Mirror {
                    definition: Property::PlaneReference { owner, .. },
                } = &record.kind
                else {
                    return None;
                };
                Some((
                    (
                        record.identity.segment_token.as_str(),
                        owner.record_ordinal()?,
                    ),
                    record,
                ))
            })),
        }
    }

    /// Record ordinal of the work plane that supplied the plane record
    /// `plane`, when a plane-reference record owned by `plane` targets a work
    /// plane that gives the same plane.
    pub(crate) fn supplying_plane(&self, token: &str, plane: u32) -> Option<u32> {
        let record = self
            .plane_references
            .get(&(token, plane))?
            .as_ref()
            .copied()?;
        let PmDcFeaturePropertyKind::Mirror {
            definition: Property::PlaneReference { owner, target, .. },
        } = &record.kind
        else {
            return None;
        };
        if !plane_reference::reference_form(*owner, *target) || owner.record_ordinal()? != plane {
            return None;
        }
        let supplier = self
            .planes
            .get(&(token, target.record_ordinal()?))?
            .as_ref()?;
        let snapshot = self.planes.get(&(token, plane))?.as_ref()?;
        (supplier.identity.type_id
            == crate::record_identity::RecordTypeId::from_bytes(super::WORK_PLANE_TYPE)
            && plane_reference::same_plane(supplier, snapshot))
        .then_some(supplier.identity.record_ordinal)
    }

    pub(crate) fn with_sheet_metal_parents(
        mut self,
        parents: impl Iterator<Item = &'a super::sheet_metal::flange::Flange>,
    ) -> Self {
        self.parents = unique_index(parents.filter_map(|parent| {
            super::sheet_metal::flange::FlangeKind::of(parent)?;
            Some((
                (
                    parent.identity.segment_token.as_str(),
                    parent.identity.record_ordinal,
                ),
                parent,
            ))
        }));
        self
    }

    pub(crate) fn with_generated_nodes(
        mut self,
        features: &'a [super::PmDcFeature],
        labels: &'a [PmDcFeatureLabel],
    ) -> Self {
        self.generated_features = Some(crate::record_identity::record_index(features));
        self.labels = crate::label::labels_by_owner(labels);
        self
    }

    fn is_fillet(&self, token: &str, ordinal: u32) -> bool {
        matches!(
            self.labels.get(&(token, ordinal)),
            Some(Some(label)) if label.class_id() == super::FILLET_CLASS_ID
        )
    }

    fn body_operand(
        &self,
        token: &str,
        collection: &PmDcFeatureProperty,
        items: &[PmDcReference],
    ) -> Option<super::maps::BodyOperand> {
        let mut wrappers = Vec::new();
        for reference in items {
            let wrapper = self.property(token, *reference)?;
            if !matches!(wrapper.kind, PmDcFeaturePropertyKind::SurfaceBody { .. }) {
                return None;
            }
            wrappers.push(wrapper.id());
        }
        Some(super::maps::BodyOperand::local(collection.id(), wrappers))
    }

    fn property(&self, token: &str, reference: PmDcReference) -> Option<&'a PmDcFeatureProperty> {
        let property = self
            .properties
            .get(&(token, reference.record_ordinal()?))?
            .as_ref()
            .copied()?;
        let type_id = match &property.kind {
            PmDcFeaturePropertyKind::Mirror { definition } => match definition {
                Property::Selection { .. } => SELECTION_TYPE,
                Property::Options { .. } => OPTIONS_TYPE,
                Property::InstanceMap {
                    source,
                    result,
                    owner,
                } if instance_map::reference_form(&[*source, *result, *owner]) => {
                    instance_map::TYPE
                }
                Property::InstanceMap { .. } => return None,
                Property::PlaneMap { .. } => instance_map::TYPE,
                Property::PlaneReference { .. } => return None,
            },
            PmDcFeaturePropertyKind::Boolean { .. } => super::BOOLEAN_TYPE,
            PmDcFeaturePropertyKind::RdxVariable { .. } => super::RDX_VARIABLE_TYPE,
            PmDcFeaturePropertyKind::SurfaceBody { .. } => super::SURFACE_BODY_TYPE,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                ..
            } => super::OBJECT_COLLECTION_TYPE,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FeatureDimensions,
                ..
            } => super::FEATURE_DIMENSIONS_TYPE,
            _ => return None,
        };
        (property.identity.type_id == crate::record_identity::RecordTypeId::from_bytes(type_id))
            .then_some(property)
    }

    fn resolve_with_refusal(
        &self,
        source: &PmDcPatternFeature,
        label: &PmDcFeatureLabel,
        mut seed_feature: impl FnMut(u32) -> Option<FeatureId>,
        mut refused: impl FnMut(Refusal),
    ) -> Option<ResolvedMirror> {
        let extension_count = match source.save_version_major {
            0..=20 => 0,
            21..=28 => 6,
            _ => 14,
        };
        if !crate::pmdc::record_version_supported(source.save_version_major)
            || source.family != PmDcPatternFamily::Mirror
            || !is_mirror_record(source)
            || source.property_slots.len() != 13
            || source.extension_values.len() != extension_count
            || source.control != 0
            || source.value != 0
            || source.properties.marker() != 2
            || source.participants.marker() != 2
            || label.participants.marker() != 2
            || !source.properties.references().is_empty()
            || label.header.owner.record_ordinal() != Some(source.identity.record_ordinal)
            || label.identity.segment_token != source.identity.segment_token
            || label.identity.type_id
                != crate::record_identity::RecordTypeId::from_bytes(
                    crate::label::FEATURE_LABEL_TYPE,
                )
            || label.class_id() != MIRROR_CLASS
        {
            return None;
        }
        let token = source.identity.segment_token.as_str();
        let slot = |n: usize| source.property_slots.get(n).copied();
        if !matches!(
            self.property(token, slot(1)?)?.kind,
            PmDcFeaturePropertyKind::Mirror {
                definition: Property::Selection {
                    control: crate::layout::pm_dc_mirror_selection_tail::CONTROL_VALUE,
                    value: crate::layout::pm_dc_mirror_selection_tail::VALUE_VALUE
                }
            }
        ) || !matches!(
            &self.property(token, slot(4)?)?.kind,
            PmDcFeaturePropertyKind::Mirror {
                definition: Property::Options { bytes }
            } if *bytes == crate::layout::pm_dc_mirror_options_tail::OPTIONS_VALUE
        ) {
            return None;
        }
        if !matches!(
            &self.property(token, slot(5)?)?.kind,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FeatureDimensions,
                items
            } if items.marker() == 2 && items.references().is_empty()
        ) {
            return None;
        }
        let boolean = |n| match &self.property(token, slot(n)?)?.kind {
            PmDcFeaturePropertyKind::Boolean {
                name_value: 0,
                value,
                ..
            } => Some(*value),
            _ => None,
        };
        if !self.extension_options(source) {
            return None;
        }
        let bodies_mode = boolean(6)?;
        let replace_source = boolean(7)?;
        let replacement = replace_source
            .then(|| body_result::replacement(self, source, label))
            .flatten();
        if replace_source && (!bodies_mode || replacement.is_none()) {
            refused(Refusal::Slot7);
            return None;
        }
        if slot(3)?.index() != 0 || slot(if bodies_mode { 9 } else { 10 })?.index() != 0 {
            return None;
        }
        let has_instance_map = slot(8)?.index() != 0;
        if !has_instance_map && !label.participants.references().is_empty() {
            return None;
        }
        let new_body = slot(11)?.index() != 0 && boolean(11)?;
        if new_body && !has_instance_map {
            refused(Refusal::Slot11);
            return None;
        }
        if has_instance_map && new_body != bodies_mode {
            refused(Refusal::InstanceMap);
            return None;
        }
        if !matches!(
            self.property(token, slot(2)?)?.kind,
            PmDcFeaturePropertyKind::RdxVariable {
                name_value: 0,
                nominal_value: 0,
                model_value: 0,
                ..
            }
        ) {
            return None;
        }
        let placement = self
            .transforms
            .get(&(token, slot(0)?.record_ordinal()?))?
            .as_ref()?;
        if placement.identity.type_id
            != crate::record_identity::RecordTypeId::from_bytes(crate::sketch::TRANSFORM_TYPE)
            || placement.matrix.rows() != IDENTITY
        {
            return None;
        }
        let plane = self
            .planes
            .get(&(token, slot(12)?.record_ordinal()?))?
            .as_ref()?;
        if plane.identity.type_id
            != crate::record_identity::RecordTypeId::from_bytes(super::WORK_PLANE_TYPE)
            || plane.entity_flags != 0
            || plane.marker
            || plane.values.len() != if source.save_version_major > 21 { 4 } else { 3 }
            || plane.values.iter().any(|&value| value != 0)
        {
            return None;
        }
        let u = Vector3::from(plane.u_axis.map(cadmpeg_ir::scalar::FiniteReal::get));
        let v = Vector3::from(plane.v_axis.map(cadmpeg_ir::scalar::FiniteReal::get));
        if (u.norm() - 1.0).abs() > EPS_MIRROR_FRAME
            || (v.norm() - 1.0).abs() > EPS_MIRROR_FRAME
            || u.dot(v).abs() > EPS_MIRROR_FRAME
        {
            return None;
        }
        let normal = cadmpeg_ir::scalar::UnitVector3::normalized(u.cross(v))?;
        let origin = plane.origin.map(cadmpeg_ir::scalar::FiniteReal::get);
        let origin = FinitePoint3::new(point_mm(&origin))?;
        let supplier = self
            .supplying_plane(token, plane.identity.record_ordinal)
            .and_then(&mut seed_feature);
        let mirror_plane = MirrorPlane {
            origin,
            normal,
            record: plane.id(),
            supplier,
        };
        let mirrored_plane = if has_instance_map && !bodies_mode {
            let mirrored = self
                .property(token, slot(8)?)
                .and_then(|map| plane_result::source(self, source, label, map, &mirror_plane));
            if mirrored.is_none() {
                refused(Refusal::InstanceMap);
                return None;
            }
            mirrored
        } else {
            None
        };
        if !bodies_mode && slot(9)?.index() == 0 {
            let mut seeds = source.participants.references().iter();
            if !seeds.all(|seed| {
                seed.record_ordinal()
                    .is_some_and(|ordinal| self.is_fillet(token, ordinal))
            }) {
                return None;
            }
            return Some(ResolvedMirror {
                operation: Operation::Pattern {
                    seeds: self.feature_seeds(source, mirrored_plane, seed_feature)?,
                    law: PatternLaw::Mirror(mirror_plane),
                },
                result: None,
            });
        }
        let collection = self.property(token, slot(if bodies_mode { 10 } else { 9 })?)?;
        let PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::ObjectCollection,
            items,
        } = &collection.kind
        else {
            return None;
        };
        if items.marker() != 2 {
            return None;
        }
        if let Some(output) = replacement {
            let bodies = vec![NonBlankString::new(output.id())?];
            return Some(ResolvedMirror {
                operation: Operation::MirrorBodies {
                    source: self.body_operand(token, collection, items.references())?,
                    plane: mirror_plane,
                },
                result: Some(MirrorResult {
                    native: collection.id(),
                    bodies,
                }),
            });
        }
        if new_body {
            if !source.participants.references().is_empty() {
                return None;
            }
            let Some(map) = self.property(token, slot(8)?) else {
                refused(Refusal::InstanceMap);
                return None;
            };
            let Some(output) = body_result::resolve(self, source, label, map, collection) else {
                refused(Refusal::InstanceMap);
                return None;
            };
            let bodies = vec![NonBlankString::new(output.id())?];
            return Some(ResolvedMirror {
                operation: Operation::MirrorBodies {
                    source: self.body_operand(token, collection, items.references())?,
                    plane: mirror_plane,
                },
                result: Some(MirrorResult {
                    native: map.id(),
                    bodies,
                }),
            });
        }
        let mut bodies = Vec::new();
        for reference in items.references() {
            let body = self.property(token, *reference)?;
            if !matches!(body.kind, PmDcFeaturePropertyKind::SurfaceBody { .. }) {
                return None;
            }
            bodies.push(NonBlankString::new(body.id())?);
        }
        if bodies.is_empty() || bodies.iter().collect::<HashSet<_>>().len() != bodies.len() {
            return None;
        }
        let seeds = if bodies_mode {
            if !source.participants.references().is_empty() {
                return None;
            }
            vec![Seed::Bodies(
                self.body_operand(token, collection, items.references())
                    .unwrap_or_else(|| super::maps::BodyOperand::one(collection.id())),
            )]
        } else {
            self.feature_seeds(source, mirrored_plane, seed_feature)?
        };
        Some(ResolvedMirror {
            operation: Operation::Pattern {
                seeds,
                law: PatternLaw::Mirror(mirror_plane),
            },
            result: Some(MirrorResult {
                native: collection.id(),
                bodies,
            }),
        })
    }

    fn feature_seeds(
        &self,
        source: &PmDcPatternFeature,
        mirrored_plane: Option<&PmDcWorkPlane>,
        mut seed_feature: impl FnMut(u32) -> Option<FeatureId>,
    ) -> Option<Vec<Seed>> {
        let token = source.identity.segment_token.as_str();
        if source.participants.references().is_empty() {
            return None;
        }
        let mut seen = HashSet::new();
        let mut seeds = Vec::new();
        for reference in source.participants.references() {
            let ordinal = reference.record_ordinal()?;
            if !seen.insert(ordinal) {
                return None;
            }
            if self.planes.contains_key(&(token, ordinal))
                && mirrored_plane.is_none_or(|plane| plane.identity.record_ordinal != ordinal)
            {
                return None;
            }
            let Some(parent) = self.parents.get(&(token, ordinal)) else {
                seeds.push(Seed::Feature(seed_feature(ordinal)?));
                continue;
            };
            let children = parent.as_ref()?.children.references();
            if children.is_empty() {
                return None;
            }
            for child in children {
                let child = child.record_ordinal()?;
                if !seen.insert(child) {
                    return None;
                }
                seeds.push(Seed::Feature(seed_feature(child)?));
            }
        }
        Some(seeds)
    }

    fn extension_options(&self, source: &PmDcPatternFeature) -> bool {
        let values = &source.extension_values;
        if source.save_version_major <= 20 {
            return values.is_empty();
        }
        let Some((&reference, rest)) = values.split_first() else {
            return false;
        };
        if !matches!(
            self.property(
                source.identity.segment_token.as_str(),
                PmDcReference::from_packed(reference)
            )
            .map(|p| &p.kind),
            Some(PmDcFeaturePropertyKind::Boolean {
                name_value: 0,
                value: false,
                ..
            })
        ) {
            return false;
        }
        if source.save_version_major >= 29 {
            rest == [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0]
        } else {
            rest == [0; 5]
        }
    }

    pub(crate) fn project(
        &self,
        ctx: &DecodeContext<'_>,
        source: &PmDcPatternFeature,
        label: &PmDcFeatureLabel,
        seed_feature: impl FnMut(u32) -> Option<FeatureId>,
        refused: impl FnMut(Refusal),
        note: impl FnOnce(Operation),
    ) -> Option<Result<Option<FeatureResult>, CodecError>> {
        let resolved = self.resolve_with_refusal(source, label, seed_feature, refused)?;
        let result = match resolved.result {
            Some(result) => FeatureResult::new(&source.identity, result.bodies, result.native)
                .transpose()?
                .map(Some),
            None => Ok(None),
        };
        if let Err(error) = super::charge_history_feature(ctx)
            .and_then(|()| ctx.charge_entities(1, "project Inventor mirror result topology"))
        {
            return Some(Err(error));
        }
        note(resolved.operation);
        Some(result)
    }
}

pub(crate) fn seed_feature_id(
    history: &super::history::History,
    mirror_ordinal: u32,
    seed: &crate::record_identity::RecordIdentity,
) -> Option<FeatureId> {
    use super::history::HistoryNodeKind;

    let current = history.placement(mirror_ordinal)?;
    let before = history.placement(seed.record_ordinal)?;
    if before.ordinal >= current.ordinal || before.model_root != current.model_root {
        return None;
    }
    let seed_types: &[[u8; 16]] = match before.kind {
        HistoryNodeKind::Feature => &[super::FEATURE_TYPE],
        HistoryNodeKind::Pattern => &super::PATTERN_FEATURE_TYPES,
        HistoryNodeKind::WorkPlane => &[super::WORK_PLANE_TYPE],
        _ => return None,
    };
    if !seed_types
        .iter()
        .any(|type_id| seed.type_id == crate::record_identity::RecordTypeId::from_bytes(*type_id))
    {
        return None;
    }
    history_feature_id(seed).ok()
}

#[cfg(test)]
mod tests;

pub(super) fn native_loss() -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::InventorLossCode::FeatureMirrorOperandsNative.note(
        "Mirror construction operands remain native outside the identity-frame, zero-option solid-feature or same-body form.",
    )
}

pub(super) fn native_losses(
    patterns: &[PmDcPatternFeature],
    nodes: super::node::Nodes<'_>,
    refusals: &[Option<Refusal>],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    use super::operation::PatternLaw;
    let neutral = nodes
        .stated()
        .filter(|(_, operation)| {
            matches!(
                operation,
                Operation::MirrorBodies { .. }
                    | Operation::Pattern {
                        law: PatternLaw::Mirror(_),
                        ..
                    }
            )
        })
        .map(|(node, _)| node.record.as_str())
        .collect::<HashSet<_>>();
    patterns
        .iter()
        .enumerate()
        .filter(|(_, source)| is_mirror_record(source) && !neutral.contains(source.id().as_str()))
        .map(|(index, _)| {
            refusals
                .get(index)
                .copied()
                .flatten()
                .map_or_else(native_loss, Refusal::note)
        })
        .collect()
}

pub(crate) fn is_mirror_record(source: &PmDcPatternFeature) -> bool {
    source.identity.type_id
        == crate::record_identity::RecordTypeId::from_bytes(super::MIRROR_FEATURE_TYPE)
}

fn mirror_records<'a, I: IntoIterator<Item = PmDcReference>>(
    patterns: &'a [PmDcPatternFeature],
    references: impl Fn(&'a PmDcPatternFeature) -> I,
) -> HashSet<(&'a str, u32)> {
    patterns
        .iter()
        .filter(|source| is_mirror_record(source))
        .flat_map(|source| {
            let token = source.identity.segment_token.as_str();
            references(source)
                .into_iter()
                .filter_map(move |reference| Some((token, reference.record_ordinal()?)))
        })
        .collect()
}

fn operand_references(patterns: &[PmDcPatternFeature]) -> HashSet<(&str, u32)> {
    mirror_records(patterns, |source| {
        [1, 4, 8]
            .into_iter()
            .filter_map(move |slot| source.property_slots.get(slot).copied())
    })
}

pub(super) fn admit_operands(
    ctx: &DecodeContext<'_>,
    document: &crate::rse::RseInventory<'_>,
    inventory: &mut super::FeatureInventory,
) -> Result<(), CodecError> {
    use crate::rse::SegmentKind;

    let needed = operand_references(&inventory.pattern_features);
    if needed.is_empty() {
        return Ok(());
    }
    let participants = participant_references(&inventory.pattern_features);
    let planes = plane_operands(&inventory.pattern_features);
    for (segment, version, table) in document.readable_tables(&[SegmentKind::PmDc]) {
        for record in &table.records {
            let key = (segment.pair.token.key().as_str(), record.ordinal);
            let parsed = match record.type_id {
                SELECTION_TYPE if needed.contains(&key) => {
                    parse_selection(ctx, record.payload, version)
                }
                OPTIONS_TYPE if needed.contains(&key) => {
                    parse_options(ctx, record.payload, version)
                }
                instance_map::TYPE if needed.contains(&key) => {
                    instance_map::parse(ctx, record.payload, version)
                }
                super::sheet_metal::flange::FACE_TYPE if participants.contains(&key) => {
                    super::sheet_metal::flange::parse(record.payload, version)
                        .and_then(|face| {
                            super::push_record(
                                ctx,
                                &mut inventory.sheet_metal_faces,
                                face,
                                segment.pair.token.key(),
                                record,
                                "admit Inventor mirror seed face",
                            )
                        })
                        .map(|()| None)
                }
                plane_reference::TYPE => {
                    plane_reference::parse(ctx, record.payload, version).map(|parsed| {
                        parsed.filter(|property| {
                            matches!(
                                &property.kind,
                                PmDcFeaturePropertyKind::Mirror {
                                    definition: Property::PlaneReference { owner, .. },
                                } if owner
                                    .record_ordinal()
                                    .is_some_and(|plane| planes.contains(&(key.0, plane)))
                            )
                        })
                    })
                }
                _ => continue,
            };
            match parsed {
                Ok(Some(property)) => super::push_record(
                    ctx,
                    &mut inventory.properties,
                    property,
                    segment.pair.token.key(),
                    record,
                    "admit Inventor mirror operand",
                )?,
                Ok(None) => {}
                Err(error) => {
                    crate::record_issue::RecordIssue::admit(
                        ctx,
                        &mut inventory.issues,
                        crate::record_issue::RecordIssueFamily::Feature {
                            type_id: crate::record_identity::RecordTypeId::from_bytes(
                                record.type_id,
                            ),
                        },
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor mirror operand issue",
                        error,
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn participant_references(patterns: &[PmDcPatternFeature]) -> HashSet<(&str, u32)> {
    mirror_records(patterns, |source| {
        source.participants.references().iter().copied()
    })
}

fn plane_operands(patterns: &[PmDcPatternFeature]) -> HashSet<(&str, u32)> {
    mirror_records(patterns, |source| source.property_slots.get(12).copied())
}
