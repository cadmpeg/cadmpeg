// SPDX-License-Identifier: Apache-2.0
//! Part-copy features (`docs/formats/solidedge.md` §6.6), projected as stored
//! bodies that link to an external document.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::DefinitionRef;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::transform::Transform;

use crate::assembly::{site_definition, site_document, SITE_CLASSES};
use crate::container::DocStreams;
use crate::extents::{slot, FeatureSlots, ScalarSlot};
use crate::feature_list::{
    feature_id, feature_indices, function_span, sole_changing_feature, Kind, Listed,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};

const FUNCTION: &str = "JMPartCopyFunction";

enum Mirror {
    Absent,
    Plane { normal: [f64; 3], distance: f64 },
}

impl Mirror {
    fn read(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Option<Self> {
        if id == 0 {
            return Some(Self::Absent);
        }
        let object = cluster.object_of_class(types, id, "ReferencePlaneObject")?;
        let plane = crate::reference_planes::plane(&object).ok()?.resolved?;
        let normal = Vector3::from(plane.normal);
        let origin = plane.origin.get();
        Some(Self::Plane {
            normal: [normal.x, normal.y, normal.z],
            distance: normal.dot(Vector3::new(origin.x, origin.y, origin.z)),
        })
    }

    fn placement(&self, scale: PositiveReal) -> Option<Transform> {
        match *self {
            Self::Absent => Some(Transform::identity()),
            Self::Plane { normal, distance } => {
                if distance != 0.0 && scale.get() != 1.0 {
                    return None;
                }
                Transform::affine(std::array::from_fn(|row| {
                    std::array::from_fn(|column| match normal.get(column) {
                        Some(value) => {
                            f64::from(u8::from(row == column)) - 2.0 * normal[row] * value
                        }
                        None => 2.0 * distance * normal[row] + 0.0,
                    })
                }))
            }
        }
    }
}

fn source_document<'a>(
    ctx: &DecodeContext<'a>,
    streams: &DocStreams<'_, 'a>,
    site: u32,
    known: &mut BTreeMap<ProductDefinitionId, bool>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<Option<DefinitionRef>, CodecError> {
    let definition = site_definition(site);
    let read = match known.get(&definition) {
        Some(read) => *read,
        None => {
            let document = site_document(ctx, streams, site, losses)?;
            let read = document.unstated.is_none();
            if read {
                ir.model.product_definitions.push(document);
            }
            known.insert(definition.clone(), read);
            read
        }
    };
    Ok(read.then_some(DefinitionRef {
        definition,
        configuration: None,
    }))
}

pub(super) fn project<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &DocStreams<'_, 'a>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let feature_indices = feature_indices(&ir.design.features);
    let mut known: BTreeMap<_, _> = ir
        .model
        .product_definitions
        .iter()
        .map(|definition| (definition.id.clone(), definition.unstated.is_none()))
        .collect();
    let mut native_fallbacks = 0_usize;
    for entry in listed {
        if entry.kind != Kind::Function(Some(FUNCTION.to_owned())) {
            continue;
        }
        let Some(&index) = feature_indices.get(&feature_id(entry.object)) else {
            continue;
        };
        let source_and_object = cluster.object(entry.object).and_then(|object| {
            let (_, end) = function_span(&object)?;
            let source_id = slot(&object, end, crate::layout::part_copy::SOURCE).ok()?;
            let source = cluster.object_of_class(types, source_id, "CLSID_JMPartReference")?;
            Some((object, end, source))
        });
        let Some((object, end, source)) = source_and_object else {
            let feature = &mut ir.design.features[index];
            if matches!(
                feature.definition.operation,
                FeatureOperation::Native { .. }
            ) {
                feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                native_fallbacks += 1;
            }
            continue;
        };
        let mut native_options = BTreeMap::new();
        let mut scales = Vec::new();
        let site = View::u32_le_at(source.bytes, crate::layout::part_reference::SITE)
            .and_then(|id| cluster.object_of_classes(types, id, &SITE_CLASSES));
        let document = match site {
            Some(site) => source_document(ctx, snapshot, site.id, &mut known, ir, losses)?,
            None => None,
        };
        let mut unread = vec!["source selection", "associativity", "link health"];
        if document.is_none() {
            unread.push("external document");
        }
        let slots = FeatureSlots::new(cluster, types, &object, end);
        for (offset, name) in [
            (crate::layout::part_copy::DOUBLE_1, "copy_scale_x"),
            (crate::layout::part_copy::DOUBLE_2, "copy_scale_y"),
            (crate::layout::part_copy::DOUBLE_3, "copy_scale_z"),
            (crate::layout::part_copy::DOUBLE_4, "copy_double_4"),
        ] {
            let value = slots
                .scalar(offset, name, ScalarSlot::Double)
                .ok()
                .and_then(FiniteReal::new);
            if value.is_none() {
                unread.push(name);
            }
            if let (Some(key), Some(value)) = (
                CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name),
                value,
            ) {
                if offset != crate::layout::part_copy::DOUBLE_4 {
                    scales.push(value);
                }
                native_options.insert(key, NativeOption::Real(Dimension::Literal(value)));
            }
        }
        let scale = if scales.len() == 3 && scales[0] == scales[1] && scales[1] == scales[2] {
            cadmpeg_ir::scalar::PositiveReal::new(scales[0].get())
        } else {
            None
        };
        let mirror = slot(&object, end, crate::layout::part_copy::OPTIONAL_PLANE)
            .ok()
            .and_then(|id| Mirror::read(cluster, types, id));
        let transform = scale.and_then(|scale| mirror.as_ref()?.placement(scale));
        let placement = match (&mirror, transform.is_some()) {
            (_, false) => {
                unread.push("placement");
                "the placement stays unread"
            }
            (Some(Mirror::Plane { .. }), true) => {
                "the copy is assumed to be reflected about the mirror plane, with no other placement"
            }
            (_, true) => "the copy is assumed to keep the source coordinates",
        };
        let feature = &mut ir.design.features[index];
        feature.definition.operation = FeatureOperation::Stored {
            bodies: None,
            tessellations: Vec::new(),
            origin: StoredOrigin::Linked(Box::new(Link {
                source: None,
                document,
                transform,
                scale,
                associative: None,
                state: None,
                native_ref: None,
            })),
            native_options,
            source_settings: BTreeMap::new(),
        };
        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        losses.push(SolidEdgeLossCode::FeaturePartCopyAssumed.note(format!("part copy is read as a linked stored body; the first three double slots are assumed to be x, y and z scale factors; equal positive factors state uniform scale; {placement}")));
        losses.push(
            SolidEdgeLossCode::FeaturePartCopyUnread
                .note(format!("part-copy operands unread: {}", unread.join(", "))),
        );
    }
    for _ in 0..native_fallbacks {
        losses.push(SolidEdgeLossCode::FeatureKindUnknown.note("part-copy first source slot does not name a readable CLSID_JMPartReference; the operation stays native"));
    }
    Ok(())
}

pub(crate) fn resolve_bodies(designed: &[BodyId], ir: &mut CadIr, losses: &mut Vec<LossNote>) {
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root());
    let sole_body = match root.map(|definition| definition.bodies.as_slice()) {
        Some([body]) if designed.contains(body) => Some(body.clone()),
        _ => None,
    };
    let sole_feature = sole_changing_feature(ir);
    for (position, feature) in ir.design.features.iter_mut().enumerate() {
        let active = feature.suppressed == Some(Dimension::Literal(false));
        if let FeatureOperation::Stored {
            bodies,
            origin: StoredOrigin::Linked(_),
            ..
        } = &mut feature.definition.operation
        {
            *bodies = sole_body
                .clone()
                .filter(|_| active && sole_feature == Some(position))
                .map(|body| vec![body]);
            if bodies.is_none() {
                losses.push(SolidEdgeLossCode::FeaturePartCopyUnread.note(
                    "part-copy result body is unresolved: the copy is not built, another feature can change a body, or the document does not store one design body",
                ));
            }
        }
    }
}
