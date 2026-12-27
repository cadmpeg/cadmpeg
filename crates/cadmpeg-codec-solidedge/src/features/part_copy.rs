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
use cadmpeg_ir::design::selection::{
    Anchor, DefinitionRef, Members, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::transform::Transform;

use crate::assembly::{site_definition, site_document, SITE_CLASSES};
use crate::body_records::BodyRecords;
use crate::container::DocStreams;
use crate::extents::{slot, FeatureSlots, ScalarSlot};
use crate::feature_list::{
    feature_id, feature_indices, function_span, sole_changing_feature, Kind, Listed,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};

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
        if let (Some(name), Ok(members)) = (
            CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), RESULT_BODY),
            Members::new(picks),
        ) {
            native_options.insert(
                name,
                NativeOption::Selection(Selection {
                    at: Anchor::Current,
                    picks: Picks::Named(members),
                    native: None,
                }),
            );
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::test_support::body_records::{copy_document, part_copy_body_record, CopySpec};
    use crate::test_support::{body_record, decode};

    fn result_option(
        result: &cadmpeg_ir::codec::DecodeResult,
    ) -> Option<&cadmpeg_ir::design::selection::SetSelection> {
        let FeatureOperation::Stored { native_options, .. } =
            &result.ir().design.features[0].definition.operation
        else {
            panic!("expected stored part copy");
        };
        match native_options
            .get(&CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), RESULT_BODY).unwrap())
        {
            Some(NativeOption::Selection(selection)) => Some(selection),
            None => None,
            _ => panic!("expected result-body selection"),
        }
    }

    fn assert_result(result: &cadmpeg_ir::codec::DecodeResult, stated: bool) {
        let ir = result.ir();
        let FeatureOperation::Stored { bodies, .. } = &ir.design.features[0].definition.operation
        else {
            panic!("expected stored part copy");
        };
        let expected = stated.then(|| vec![ir.geometry.bodies[0].id.clone()]);
        assert_eq!(*bodies, expected);
        assert!(ir.design.features[0].unstated.is_some());
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| { loss.code == SolidEdgeLossCode::FeaturePartCopyUnread.note("").code }));
        let mut ir = ir.clone();
        ir.source = None;
        let report = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
        assert!(
            report
                .findings
                .iter()
                .all(|finding| { finding.severity < cadmpeg_ir::report::Severity::Error }),
            "{:?}",
            report.findings
        );
    }

    #[test]
    fn part_copy_text_creator_states_its_unchanged_saved_body() {
        let result = decode(copy_document(&CopySpec {
            records: &[part_copy_body_record(1, "10+1", &[10])],
            ..CopySpec::default()
        }));
        assert_result(&result, true);
        assert!(result_option(&result).is_none());
        assert!(result.report().losses.iter().any(|loss| {
            loss.code == SolidEdgeLossCode::FeaturePartCopyAssumed.note("").code
                && loss.entity.as_deref() == Some(feature_id(10).as_str())
        }));
    }

    #[test]
    fn part_copy_before_a_hole_names_the_final_body_and_the_hole_target() {
        use cadmpeg_ir::design::options::Targets;
        for features in [&[10, 11][..], &[10][..]] {
            let result = decode(copy_document(&CopySpec {
                functions: &[(FUNCTION, false), ("JMHoleFunction", false)],
                records: &[part_copy_body_record(1, "10+1", features)],
                ..CopySpec::default()
            }));
            assert_result(&result, false);
            let selection = result_option(&result).unwrap();
            assert_eq!(selection.at, Anchor::Current);
            let Picks::Named(picks) = &selection.picks else {
                panic!("expected named result body");
            };
            let [pick] = picks.as_slice() else {
                panic!("expected one saved body");
            };
            assert_eq!(
                pick.native.as_ref().unwrap().value,
                NativeNameValue::Integers(vec![1])
            );
            assert_eq!(
                pick.resolved,
                Some(vec![EntityRef::Body(
                    result.ir().geometry.bodies[0].id.clone()
                )])
            );
            let FeatureOperation::Hole(hole) = &result.ir().design.features[1].definition.operation
            else {
                panic!("expected hole");
            };
            assert_eq!(hole.targets, Some(Targets::All));
        }
    }

    #[test]
    fn part_copy_unlisted_or_invalid_text_creator_states_no_body() {
        for (text, features) in [("12+1", vec![10]), ("10+1", vec![11]), ("10", vec![10])] {
            let result = decode(copy_document(&CopySpec {
                records: &[part_copy_body_record(1, text, &features)],
                ..CopySpec::default()
            }));
            assert_result(&result, false);
            assert!(result_option(&result).is_none());
        }
    }

    #[test]
    fn part_copy_numeric_creator_keeps_the_sole_body_reading() {
        let result = decode(copy_document(&CopySpec {
            records: &[body_record(1, 0x0c, 10, &[10], "")],
            ..CopySpec::default()
        }));
        assert_result(&result, true);
        assert!(result_option(&result).is_none());
    }

    #[test]
    fn part_copy_saved_body_needs_an_active_copy_and_the_end_state() {
        for spec in [
            CopySpec {
                functions: &[(FUNCTION, true)],
                ..CopySpec::default()
            },
            CopySpec {
                functions: &[(FUNCTION, false), ("JMHoleFunction", false)],
                last: Some(10),
                ..CopySpec::default()
            },
        ] {
            let result = decode(copy_document(&CopySpec {
                records: &[part_copy_body_record(1, "10+1", &[10])],
                ..spec
            }));
            assert_result(&result, false);
            assert!(result_option(&result).is_none());
        }
    }

    #[test]
    fn part_copy_missing_saved_body_keeps_its_native_identifier() {
        for saved in [true, false] {
            let result = decode(copy_document(&CopySpec {
                records: &[part_copy_body_record(9, "10+1", &[10])],
                saved,
                ..CopySpec::default()
            }));
            assert_result(&result, false);
            let selection = result_option(&result).unwrap();
            let Picks::Named(picks) = &selection.picks else {
                panic!("expected named result body");
            };
            assert_eq!(selection.at, Anchor::Current);
            assert_eq!(
                picks.as_slice()[0].native.as_ref().unwrap().value,
                NativeNameValue::Integers(vec![9])
            );
            assert!(picks.as_slice()[0].resolved.is_none());
        }
    }

    #[test]
    fn part_copy_unchanged_body_requires_each_later_effect_to_be_accounted_for() {
        for (function, suppressed, other_record, stated) in [
            ("JMHoleFunction", true, false, true),
            ("JMHoleFunction", false, false, false),
            ("JMHoleFunction", false, true, true),
            ("JMThinwallAssocFunctionNew", false, true, false),
            ("UnreadFunction", false, true, false),
            (FUNCTION, false, true, true),
            (FUNCTION, false, false, false),
        ] {
            let mut records = vec![part_copy_body_record(1, "10+1", &[10])];
            if other_record {
                let mut record = body_record(1, 0x0c, 11, &[11], "");
                let at = 8 + crate::layout::part_owner_body_tail::BODY_ID;
                record[at..at + 4].copy_from_slice(&2_u32.to_le_bytes());
                records.push(record);
            }
            let result = decode(copy_document(&CopySpec {
                functions: &[(FUNCTION, false), (function, suppressed)],
                records: &records,
                ..CopySpec::default()
            }));
            assert_result(&result, stated);
            assert_eq!(result_option(&result).is_some(), !stated);
        }
    }

    #[test]
    fn part_copy_record_ignores_only_listed_suppressed_features() {
        for (other, suppressed, stated) in [(11, true, true), (11, false, false), (99, true, false)]
        {
            let result = decode(copy_document(&CopySpec {
                functions: &[(FUNCTION, false), ("JMHoleFunction", suppressed)],
                records: &[part_copy_body_record(1, "10+1", &[10, other])],
                ..CopySpec::default()
            }));
            assert_result(&result, stated);
            assert_eq!(result_option(&result).is_some(), !stated);
        }
    }

    #[test]
    fn part_copy_other_body_proof_needs_a_different_body_identifier() {
        for other_body in [1, 2] {
            let result = decode(copy_document(&CopySpec {
                functions: &[(FUNCTION, false), ("JMHoleFunction", false)],
                records: &[
                    part_copy_body_record(1, "10+1", &[10]),
                    part_copy_body_record(other_body, "99+1", &[11]),
                ],
                ..CopySpec::default()
            }));
            assert_result(&result, other_body == 2);
            assert_eq!(result_option(&result).is_some(), other_body == 1);
        }
    }
}
