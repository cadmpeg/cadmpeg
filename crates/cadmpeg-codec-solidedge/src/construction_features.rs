// SPDX-License-Identifier: Apache-2.0
//! Construction surface operations.

use crate::extents::{extrusion, finite_depth, slot, FeatureSlots};
use crate::feature_list::{
    apply, construction_function, feature_id, Kind, Listed, EXTRUDE_FUNCTION, INTERSECTION_FUNCTION,
};
use crate::layout::{
    all_faces_proxy, construction_extrude_slots, construction_intersection_slots,
    construction_offset_slots,
};
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{counted_name_end, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::profiles_selection;
use crate::slots::ScalarSlot::{Double, Measure};
use crate::slots::{named, profile_side, single_side};
use crate::units::MM_PER_M;
use cadmpeg_core::decode::View;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::dressup::{Offset, OffsetResult, OffsetSet};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::surface::{CurveDefinition, CurveFeature};
use cadmpeg_ir::design::options::{BodyForm, Boolean, SheetOutput, SolidOutput, SymmetricMeasure};
use cadmpeg_ir::design::selection::{
    Anchor, Members, NativeSelections, PickTarget, Picked, Picks, Selection, SetSelection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;

const ALL_FACES_NAME: &[u8] = b"JMGetAllFacesOfFeature\0";

fn function_end(bytes: &[u8]) -> Option<usize> {
    counted_name_end(bytes, b"JMOffsetSurfaceAssocFunc\0")
}

/// An offset whose operands read, and what its losses state.
struct ReadOffset {
    operation: FeatureOperation,
    /// Whether every selected face states its carrier.
    faces_read: bool,
    /// Why the side of the offset does not read.
    side_unread: Option<String>,
}

/// The sign of the distance along the outward face normals (§12.1).
fn offset_sign(slots: &FeatureSlots<'_, '_>) -> Result<f64, String> {
    let side = slots.scalar(construction_offset_slots::SIDE, "offset side", Double)?;
    Ok(if single_side(side)? { -1.0 } else { 1.0 })
}

fn read_offset(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<ReadOffset, String> {
    let slots = FeatureSlots::new(cluster, types, object, end);
    let distance = slots.scalar(
        construction_offset_slots::DISTANCE,
        "surface offset distance",
        Measure,
    )?;
    let (sign, side_unread) = match offset_sign(&slots) {
        Ok(sign) => (sign, None),
        Err(reason) => (1.0, Some(reason)),
    };
    // A zero distance copies the faces in place and has no sign.
    let distance = if distance == 0.0 {
        0.0
    } else {
        sign * distance
    };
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
    let (mut faces, faces_read) = crate::proxy::face_selection(&proxy_object);
    faces.native = native;
    let operation = FeatureOperation::Offset(Box::new(Offset {
        sets: vec![OffsetSet {
            distance,
            ..OffsetSet::new(faces)
        }],
        ..Offset::new(OffsetResult::Copy(SheetOutput::new()))
    }));
    Ok(ReadOffset {
        operation,
        faces_read,
        side_unread,
    })
}

/// The extrusion of a sketch into a sheet body of its own (§12.1).
fn read_extrude(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    ir: &CadIr,
) -> Result<FeatureOperation, String> {
    let slots = FeatureSlots::new(cluster, types, object, end);
    let depth = finite_depth(
        &slots,
        construction_extrude_slots::KIND,
        construction_extrude_slots::DEPTH,
    )?;
    let side = slots.scalar(construction_extrude_slots::SIDE, "side", Double)?;
    let (against, both) = profile_side(side)?;
    let span = if both {
        Span::symmetric(depth, SymmetricMeasure::Total)
    } else {
        Span::one_side(Limit::Amount(depth))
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
    let output = SolidOutput {
        body: Some(BodyForm::Sheet),
        boolean: Some(Boolean::NewBody),
        ..SolidOutput::new()
    };
    Ok(extrusion(selection, span, against, output))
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
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("solidedge"),
            value: NativeNameValue::Integers(vec![i64::from(id)]),
        }),
        ..Picked::new(PickTarget::FeatureResult(feature_id(feature)))
    };
    let selection = Selection::new(
        Anchor::Input,
        Picks::Named(Members::new(vec![pick]).map_err(|_| "the face set selection is invalid")?),
    );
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
    Ok(FeatureOperation::Curve(Box::new(CurveFeature::new(
        CurveDefinition::Intersection { first, second },
    ))))
}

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
    let object = entry.object;
    if read.is_ok() {
        losses.push(assumed.note(format!("feature object {object:#x}: {assumption}")));
    }
    let projected = read
        .map(|operation| (operation, false))
        .map_err(|reason| (unread, format!("feature object {object:#x}: {reason}")));
    apply(feature, projected, losses);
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
        let projected = match read_offset(cluster, types, &object, end) {
            Ok(read) => {
                let unresolved = if read.faces_read {
                    "the output closure is"
                } else {
                    losses.push(SolidEdgeLossCode::FeatureSelectionUnread.note(format!(
                        "feature object {:#x}: the faces that the offset selects are not all read: a record states no plane, cylinder or spline surface, or the record count differs from the stored count",
                        entry.object
                    )));
                    "face membership and output closure are"
                };
                let direction = read.side_unread.map_or_else(
                    || {
                        "side 1 is read against the outward face normals and side 2 along them, which is assumed for the faces of a construction surface"
                            .to_owned()
                    },
                    |reason| {
                        format!("{reason}, so the offset is stated along the outward face normals")
                    },
                );
                losses.push(SolidEdgeLossCode::FeatureConstructionOffsetAssumed.note(format!(
                    "feature object {:#x}: the counted offset-surface function is read as a copy offset; {direction}; {unresolved} not resolved",
                    entry.object
                )));
                Ok((read.operation, !read.faces_read))
            }
            Err(reason) => Err((
                SolidEdgeLossCode::FeatureConstructionOffsetUnread,
                format!("feature object {:#x}: {reason}", entry.object),
            )),
        };
        apply(feature, projected, losses);
    }
}
