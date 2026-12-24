// SPDX-License-Identifier: Apache-2.0
//! Construction surface operations.

use crate::extents::{
    double_slot, is, measure_slot, named, slot, KIND_FINITE, MM_PER_M, SIDE_AGAINST, SIDE_ALONG,
    SIDE_BOTH,
};
use crate::features::{construction_function, feature_id, Kind, Listed};
use crate::layout::{
    all_faces_proxy, construction_extrude_slots, construction_intersection_slots,
    construction_offset_slots,
};
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{counted_name_end, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::profiles_selection;
use cadmpeg_core::decode::View;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::dressup::{Offset, OffsetResult, OffsetSet};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::surface::{CurveDefinition, CurveFeature};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin};
use cadmpeg_ir::design::options::{BodyForm, Boolean, SheetOutput, SolidOutput, SymmetricMeasure};
use cadmpeg_ir::design::selection::{
    Anchor, Members, NativeSelections, PickTarget, Picked, Picks, Selection, SetSelection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::topology::Unstated;
use std::collections::BTreeMap;

/// The function of an extruded construction surface.
pub(crate) const EXTRUDE_FUNCTION: &str = "JMExtrudedSurfaceAssocFunc";
/// The function of the curve where the faces of two features meet.
pub(crate) const INTERSECTION_FUNCTION: &str = "JMIntersectionCurveAssocFunc";
/// The counted name of a proxy that selects each face of one feature.
const ALL_FACES_NAME: &[u8] = b"JMGetAllFacesOfFeature\0";

fn function_end(bytes: &[u8]) -> Option<usize> {
    counted_name_end(bytes, b"JMOffsetSurfaceAssocFunc\0")
}

fn read_offset(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<(FeatureOperation, bool), String> {
    let distance = measure_slot(
        cluster,
        types,
        object,
        end,
        construction_offset_slots::DISTANCE,
        "surface offset distance",
    )?;
    let distance = Some(Dimension::Literal(
        Length::new(distance * MM_PER_M).ok_or("the offset distance is out of range")?,
    ));
    let source = slot(object, end, construction_offset_slots::SOURCE)?;
    let (_, source_class) = named(cluster, types, source, "offset source")?;
    if !matches!(source_class, "CLSID_JMPart" | "CLSID_JMConstruction") {
        return Err("the offset source has an unsupported class".into());
    }
    let proxy = slot(object, end, construction_offset_slots::FACES)?;
    let (proxy_object, proxy_class) = named(cluster, types, proxy, "offset faces")?;
    if proxy_class != PROXY_CLASS {
        return Err("the offset faces object is not a topology proxy".into());
    }
    let native = Some(
        NativeSelections::try_from(vec![format!(
            "solidedge:feature:{source:#x}/proxy:{proxy:#x}"
        )])
        .map_err(|_| "the offset selection is invalid")?,
    );
    let (mut faces, complete) = crate::proxy::face_selection(&proxy_object);
    faces.native = native;
    let operation = FeatureOperation::Offset(Box::new(Offset {
        sets: vec![OffsetSet { faces, distance }],
        result: OffsetResult::Copy(SheetOutput {
            solid: None,
            boolean: None,
        }),
        join: None,
        face_meeting: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    Ok((operation, complete))
}

/// The extrusion of a sketch into a sheet body of its own (§12.1).
fn read_extrude(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    ir: &CadIr,
) -> Result<FeatureOperation, String> {
    let double = |after, what| double_slot(cluster, types, object, end, after, what);
    let kind = double(construction_extrude_slots::KIND, "extent kind")?;
    if !is(kind, KIND_FINITE) {
        return Err(format!("the extent kind {kind} of a surface is not 13"));
    }
    let side = double(construction_extrude_slots::SIDE, "side")?;
    let against = is(side, SIDE_AGAINST);
    let both = is(side, SIDE_BOTH);
    if !against && !both && !is(side, SIDE_ALONG) {
        return Err(format!("the side value {side} is not 1, 2 or 3"));
    }
    let depth = measure_slot(
        cluster,
        types,
        object,
        end,
        construction_extrude_slots::DEPTH,
        "depth",
    )?;
    if depth <= 0.0 {
        return Err(format!("the depth {depth} is not positive"));
    }
    let amount =
        Dimension::Literal(Length::new(depth * MM_PER_M).ok_or("the depth is out of range")?);
    let span = if both {
        // The stored depth is the total extent of both sides.
        Span::Symmetric {
            amount: Some(amount),
            measure: Some(SymmetricMeasure::Total),
            limit: None,
        }
    } else {
        Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(amount)),
        }
    };
    let profile = slot(object, end, construction_extrude_slots::PROFILE)?;
    let selection = profiles_selection(
        ir,
        cluster,
        types,
        &feature_id(object.id),
        &[profile],
        false,
        "surface",
    )?;
    Ok(FeatureOperation::Extrude(Box::new(Extrude {
        profile: selection,
        loops: None,
        direction: Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(against)),
        }),
        origin: Some(ExtrudeOrigin::ProfilePlane),
        span: Some(span),
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: Some(BodyForm::Sheet),
            boolean: Some(Boolean::NewBody),
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}

/// The selection of the result of the feature whose faces the proxy named at
/// `after` selects, and that feature's object. The feature is one of `earlier`
/// (§12.1).
fn faces_of_feature(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    earlier: &[Listed],
    object: &Object<'_>,
    end: usize,
    after: usize,
) -> Result<(u32, SetSelection), String> {
    let id = slot(object, end, after)?;
    let (proxy, class) = named(cluster, types, id, "face set")?;
    if class != PROXY_CLASS {
        return Err("the face set object is not a topology proxy".into());
    }
    let feature = counted_name_end(proxy.bytes, ALL_FACES_NAME)
        .and_then(|name_end| name_end.checked_add(all_faces_proxy::FEATURE))
        .and_then(|at| View::u32_le_at(proxy.bytes, at))
        .ok_or("the face set proxy does not name the faces of one feature")?;
    if !earlier.iter().any(|entry| {
        entry.object == feature && !matches!(entry.kind, Kind::Folder(_) | Kind::Unreadable)
    }) {
        return Err(format!(
            "the face set names feature object {feature:#x}, which no earlier step is"
        ));
    }
    let pick = Picked {
        target: PickTarget::FeatureResult(feature_id(feature)),
        context: None,
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("solidedge"),
            value: NativeNameValue::Integers(vec![i64::from(id)]),
        }),
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    };
    let selection = Selection {
        at: Anchor::Input,
        picks: Picks::Named(
            Members::new(vec![pick]).map_err(|_| "the face set selection is invalid")?,
        ),
        native: None,
    };
    Ok((feature, selection))
}

/// The curve where the faces of two of the `earlier` features meet (§12.1).
fn read_intersection(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    earlier: &[Listed],
    object: &Object<'_>,
    end: usize,
) -> Result<FeatureOperation, String> {
    let set = |after| faces_of_feature(cluster, types, earlier, object, end, after);
    let (first_feature, first) = set(construction_intersection_slots::FIRST)?;
    let (second_feature, second) = set(construction_intersection_slots::SECOND)?;
    if first_feature == second_feature {
        return Err("both face sets name one feature".into());
    }
    Ok(FeatureOperation::Curve(Box::new(CurveFeature {
        definition: CurveDefinition::Intersection { first, second },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}

/// State the extruded surface or the intersection curve of the construction
/// `entry`, which follows the `earlier` features.
fn project_construction(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    earlier: &[Listed],
    entry: &Listed,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let Kind::Construction(Some(function)) = &entry.kind else {
        return;
    };
    let Some(object) = cluster.object(entry.object) else {
        return;
    };
    let Some((_, end)) = construction_function(object.bytes) else {
        return;
    };
    let (read, assumed, unread, assumption) = match function.as_str() {
        EXTRUDE_FUNCTION => (
            read_extrude(cluster, types, &object, end, ir),
            SolidEdgeLossCode::FeatureConstructionExtrudeAssumed,
            SolidEdgeLossCode::FeatureConstructionExtrudeUnread,
            "the extrusion is read as a sheet in a construction body of its own",
        ),
        INTERSECTION_FUNCTION => (
            read_intersection(cluster, types, earlier, &object, end),
            SolidEdgeLossCode::FeatureConstructionIntersectionAssumed,
            SolidEdgeLossCode::FeatureConstructionIntersectionUnread,
            "the curve is read as the whole intersection of the faces of the two features",
        ),
        _ => return,
    };
    let Some(feature) = ir
        .design
        .features
        .iter_mut()
        .find(|feature| feature.id == feature_id(entry.object))
    else {
        return;
    };
    match read {
        Ok(operation) => {
            feature.definition.operation = operation;
            losses.push(assumed.note(format!("feature object {:#x}: {assumption}", entry.object)));
        }
        Err(reason) => {
            feature.unstated = Some(Unstated::Members);
            losses.push(unread.note(format!("feature object {:#x}: {reason}", entry.object)));
        }
    }
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    for (position, entry) in listed.iter().enumerate() {
        if !matches!(entry.kind, Kind::Construction(_)) {
            continue;
        }
        let earlier = listed.get(..position).unwrap_or_default();
        project_construction(cluster, types, earlier, entry, ir, losses);
        let Some(object) = cluster.object(entry.object) else {
            continue;
        };
        let Some(end) = function_end(object.bytes) else {
            continue;
        };
        let Some(feature) = ir
            .design
            .features
            .iter_mut()
            .find(|feature| feature.id == feature_id(entry.object))
        else {
            continue;
        };
        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        let complete = match read_offset(cluster, types, &object, end) {
            Ok((operation, complete)) => {
                feature.definition.operation = operation;
                complete
            }
            Err(reason) => {
                losses.push(
                    SolidEdgeLossCode::FeatureConstructionOffsetUnread
                        .note(format!("feature object {:#x}: {reason}", entry.object)),
                );
                continue;
            }
        };
        let unresolved = if complete {
            feature.unstated = None;
            "the output closure is"
        } else {
            losses.push(SolidEdgeLossCode::FeatureSelectionUnread.note(format!(
                "feature object {:#x}: the faces that the offset selects are not all read: a record states no plane, cylinder or spline surface, or the record count differs from the stored count",
                entry.object
            )));
            "face membership and output closure are"
        };
        losses.push(SolidEdgeLossCode::FeatureConstructionOffsetAssumed.note(format!("feature object {:#x}: the counted offset-surface function is read as a copy offset; the dimension is read along the selected surface normals; {unresolved} not resolved", entry.object)));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::psm::SpaceMap;
    use crate::test_support::{cluster_and_map, type_table, Object as Stored};

    fn objects(source_class: u16) -> Vec<Stored> {
        let mut body = vec![0; 128];
        body[40..44].copy_from_slice(&2_u32.to_le_bytes());
        body[68..72].copy_from_slice(&3_u32.to_le_bytes());
        body[124..128].copy_from_slice(&4_u32.to_le_bytes());
        let mut dimension = vec![0; 182];
        dimension[116..120].copy_from_slice(&1_u32.to_le_bytes());
        dimension[120..124].copy_from_slice(&2_u32.to_le_bytes());
        dimension[170..174].copy_from_slice(&2_u32.to_le_bytes());
        dimension[174..182].copy_from_slice(&0.025_f64.to_le_bytes());
        vec![
            Stored {
                id: 1,
                form: 0,
                flags: 0,
                body,
            },
            Stored {
                id: 2,
                form: source_class,
                flags: 0,
                body: vec![],
            },
            Stored {
                id: 3,
                form: 2,
                flags: 0,
                body: vec![],
            },
            Stored {
                id: 4,
                form: 3,
                flags: 0,
                body: dimension,
            },
        ]
    }
    fn read(objects: &[Stored]) -> Result<FeatureOperation, String> {
        let (bytes, map) = cluster_and_map(objects);
        let map = SpaceMap::parse(&map).unwrap();
        let maps = [(0, map)];
        let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
        let types = TypeTable::parse(&type_table(
            &[
                "CLSID_JMConstruction",
                "CLSID_JMPart",
                "CLSID_JMTopologyProxy",
                "CLSID_JDim",
            ],
            &[],
        ))
        .unwrap();
        read_offset(&cluster, &types, &cluster.object(1).unwrap(), 8)
            .map(|(operation, _)| operation)
    }
    #[test]
    fn offset_accepts_part_and_construction_sources() {
        for class in [0, 1] {
            let FeatureOperation::Offset(offset) = read(&objects(class)).unwrap() else {
                panic!("offset")
            };
            assert_eq!(
                offset.sets[0].distance,
                Some(Dimension::Literal(Length::new(25.0).unwrap()))
            );
            assert!(offset.sets[0].faces.native.is_some());
        }
    }
    #[test]
    fn offset_rejects_wrong_classes_and_truncated_slots() {
        for (target, wrong) in [(1, 2), (2, 1), (3, 1)] {
            let mut data = objects(1);
            data[target].form = wrong;
            assert!(read(&data).is_err());
        }
        for slot in [40, 68, 124] {
            let mut data = objects(1);
            data[0].body.truncate(slot + 3);
            assert!(read(&data).is_err());
        }
        let mut data = objects(1);
        data[3].body.truncate(181);
        assert!(read(&data).is_err());
        let mut data = objects(1);
        data[3].body[174..182].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(read(&data).is_err());
    }

    #[test]
    fn offset_function_requires_count_and_unique_name() {
        let name = b"JMOffsetSurfaceAssocFunc\0";
        let mut bytes = 25_u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(name);
        assert_eq!(function_end(&bytes), Some(bytes.len()));
        bytes[0] = 0;
        assert_eq!(function_end(&bytes), None);
        bytes[0] = 25;
        bytes.extend_from_within(..);
        assert_eq!(function_end(&bytes), None);
    }
}
