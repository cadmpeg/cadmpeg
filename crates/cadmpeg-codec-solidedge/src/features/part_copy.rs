// SPDX-License-Identifier: Apache-2.0
//! Part-copy features (`docs/formats/solidedge.md` §6.6), projected as stored
//! bodies that link to an external document.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{Anchor, DefinitionRef, PickTarget, Picked, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::transform::Transform;

use crate::assembly::{SiteDocuments, SITE_CLASSES};
use crate::body_records::BodyRecords;
use crate::container::DocStreams;
use crate::extents::slot;
use crate::feature_list::{
    apply, feature_id, feature_indices, function_span, keep_native, sole_changing_feature, Kind,
    Listed,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};
use crate::slots::double_object;

const FUNCTION: &str = "JMPartCopyFunction";
const RESULT_BODY: &str = "result_body";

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
    let mut documents = SiteDocuments::of(ir);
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
            apply(
                &mut ir.design.features[index],
                Err((SolidEdgeLossCode::FeatureKindUnknown,
                    "part-copy first source slot does not name a readable CLSID_JMPartReference; the operation stays native".to_owned())),
                losses,
            );
            continue;
        };
        let mut native_options = BTreeMap::new();
        let mut scales = Vec::new();
        let site = View::u32_le_at(source.bytes, crate::layout::part_reference::SITE)
            .and_then(|id| cluster.object_of_classes(types, id, &SITE_CLASSES));
        let document = match site {
            Some(site) => {
                let (definition, read) =
                    documents.definition(ctx, snapshot, site.id, ir, losses)?;
                read.then_some(DefinitionRef::new(definition))
            }
            None => None,
        };
        let mut unread = vec!["source selection", "associativity", "link health"];
        if document.is_none() {
            unread.push("external document");
        }
        for (offset, name) in [
            (crate::layout::part_copy::DOUBLE_1, "copy_scale_x"),
            (crate::layout::part_copy::DOUBLE_2, "copy_scale_y"),
            (crate::layout::part_copy::DOUBLE_3, "copy_scale_z"),
            (crate::layout::part_copy::DOUBLE_4, "copy_double_4"),
        ] {
            let value = slot(&object, end, offset)
                .ok()
                .and_then(|id| double_object(cluster, types, id))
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
            PositiveReal::new(scales[0].get())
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
        if document.is_none() || transform.is_none() {
            keep_native(feature, FUNCTION, native_options);
        } else {
            let operation = FeatureOperation::Stored {
                bodies: None,
                tessellations: Vec::new(),
                origin: StoredOrigin::Linked(Box::new(Link {
                    document,
                    transform,
                    scale,
                    ..Link::new()
                })),
                native_options,
                source_settings: BTreeMap::new(),
            };
            apply(feature, Ok((operation, true)), losses);
        }
        losses.push(SolidEdgeLossCode::FeaturePartCopyAssumed.note(format!("part copy uses a linked source; the first three double slots are assumed to be x, y and z scale factors; equal positive factors state uniform scale; {placement}")));
        losses.push(
            SolidEdgeLossCode::FeaturePartCopyUnread
                .note(format!("part-copy operands unread: {}", unread.join(", "))),
        );
    }
    Ok(())
}

pub(crate) fn state_bodies(
    listed: &[Listed],
    records: &BodyRecords,
    keys: &BTreeMap<u32, BodyId>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let sole_feature = sole_changing_feature(ir);
    let held: Vec<_> = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| !definition.is_root())
        .flat_map(|definition| definition.listed_bodies())
        .collect();
    let mut unowned = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| !held.contains(&&body.id));
    let sole_body = unowned
        .next()
        .filter(|_| unowned.next().is_none())
        .map(|body| body.id.clone());
    let indices = feature_indices(&ir.design.features);
    for (position, entry) in listed.iter().enumerate() {
        if entry.suppressed != Some(false)
            || !matches!(&entry.kind, Kind::Function(Some(name)) if name == FUNCTION)
        {
            continue;
        }
        let Some(&index) = indices.get(&feature_id(entry.object)) else {
            continue;
        };
        let FeatureOperation::Stored {
            bodies,
            origin: StoredOrigin::Linked(_),
            native_options,
            ..
        } = &mut ir.design.features[index].definition.operation
        else {
            continue;
        };
        if !records.design.iter().any(|record| record.copied) {
            *bodies = sole_body
                .clone()
                .filter(|_| sole_feature == Some(index))
                .map(|body| vec![body]);
            continue;
        }
        let made: Vec<_> = records
            .design
            .iter()
            .filter(|record| record.copied && record.creator == Some(entry.object))
            .collect();
        if made.is_empty() {
            continue;
        }
        let saved: BTreeSet<_> = made.iter().map(|record| record.body_id).collect();
        let results: Option<Vec<_>> = saved.iter().map(|body| keys.get(body).cloned()).collect();
        let unchanged = made.iter().all(|record| {
            crate::body_targets::copy_is_unchanged(listed, position, record, &records.design)
        });
        losses.push(SolidEdgeLossCode::FeaturePartCopyAssumed.note(
            "a design body record with marker 0x9c names the part copy as creator; a text creator uses the number before the plus sign when the record lists it; the record is assumed to list each later feature that changed its body",
        ).with_entity(feature_id(entry.object).to_string()));
        if unchanged && results.is_some() {
            *bodies = results;
        }
        let picks = saved
            .iter()
            .map(|body| Picked {
                native: Some(NativeName {
                    codec: cadmpeg_ir::codec_id!("solidedge"),
                    value: NativeNameValue::Integers(vec![i64::from(*body)]),
                }),
                resolved: keys
                    .get(body)
                    .map(|body| vec![EntityRef::Body(body.clone())]),
                ..Picked::new(PickTarget::Native { within: None })
            })
            .collect();
        if let (Some(name), Ok(selection)) = (
            CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), RESULT_BODY),
            Selection::named(Anchor::Current, picks),
        ) {
            native_options.insert(name, NativeOption::Selection(selection));
        }
    }
}

pub(crate) fn resolve_bodies(designed: &[BodyId], ir: &mut CadIr, losses: &mut Vec<LossNote>) {
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root());
    for feature in &mut ir.design.features {
        let active = feature.suppressed == Some(Dimension::Literal(false));
        if let FeatureOperation::Stored {
            bodies,
            origin: StoredOrigin::Linked(_),
            native_options,
            ..
        } = &mut feature.definition.operation
        {
            if !active
                || bodies.as_ref().is_some_and(|bodies| {
                    bodies.iter().any(|body| {
                        !designed.contains(body)
                            || !root.is_some_and(|definition| definition.bodies.contains(body))
                    })
                })
            {
                *bodies = None;
            }
            if bodies.is_none() {
                losses.push(SolidEdgeLossCode::FeaturePartCopyUnread.note(
                    "part-copy result body is unresolved: the copy is not built, another feature can change a body, or the document does not store one design body",
                ));
            } else if let Some(name) =
                CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), RESULT_BODY)
            {
                native_options.remove(&name);
            }
        }
    }
}
