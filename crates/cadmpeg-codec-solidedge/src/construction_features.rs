// SPDX-License-Identifier: Apache-2.0
//! Construction surface operations.

use crate::extents::ScalarSlot::{Double, Measure};
use crate::extents::{
    charge_key_point, extrusion, key_point_limit, named, optional_slot, slot, FeatureSlots,
    KIND_FINITE, KIND_KEY_POINT,
};
use crate::feature_list::{construction_function, feature_id, Kind, Listed};
use crate::feature_list::{EXTRUDE_FUNCTION, INTERSECTION_FUNCTION};
use crate::layout::{
    all_faces_proxy, construction_extrude_slots, construction_intersection_slots,
    construction_loft_slots, construction_offset_slots, feature_predecessor, sweep_list_header,
    sweep_profile_lists,
};
use crate::lofts;
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{counted_name_end, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::{profiles_selection, LOFT_SECTION_STRIDE};
use crate::slots::{is, SIDE_AGAINST, SIDE_ALONG, SIDE_BOTH};
use crate::units::MM_PER_M;
use cadmpeg_core::decode::View;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::dressup::{Offset, OffsetResult, OffsetSet};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::surface::{CurveDefinition, CurveFeature};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, NativeOption, SheetOutput, SolidOutput, SymmetricMeasure,
};
use cadmpeg_ir::design::selection::{
    Anchor, Members, NativeSelections, PickTarget, Picked, Picks, Selection, SetSelection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length};
use cadmpeg_ir::topology::Unstated;
use std::collections::BTreeMap;

pub(crate) const LOFT_SURFACE_FUNCTION: &str = "JMLoftedSurfaceAssocFunc";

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
    let distance = FeatureSlots::new(cluster, types, object, end).scalar(
        construction_offset_slots::DISTANCE,
        "surface offset distance",
        Measure,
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

/// The slots of one direction of an extruded surface.
struct DirectionSlots {
    kind: usize,
    side: usize,
    extent: usize,
}

const FIRST_DIRECTION: DirectionSlots = DirectionSlots {
    kind: construction_extrude_slots::KIND,
    side: construction_extrude_slots::SIDE,
    extent: construction_extrude_slots::DEPTH,
};

const SECOND_DIRECTION: DirectionSlots = DirectionSlots {
    kind: construction_extrude_slots::SECOND_KIND,
    side: construction_extrude_slots::SECOND_SIDE,
    extent: construction_extrude_slots::SECOND_DEPTH,
};

/// The side value and the limit that the slots of one direction state.
fn read_direction(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    direction: &DirectionSlots,
) -> Result<(f64, Limit<Length>), String> {
    let slots = FeatureSlots::new(cluster, types, object, end);
    let kind = slots.scalar(direction.kind, "extent kind", Double)?;
    let side = slots.scalar(direction.side, "side", Double)?;
    if !is(side, SIDE_AGAINST) && !is(side, SIDE_ALONG) && !is(side, SIDE_BOTH) {
        return Err(format!("the side value {side} is not 1, 2 or 3"));
    }
    let limit = if is(kind, KIND_KEY_POINT) {
        key_point_limit(cluster, types, object, end, direction.extent)?
    } else if is(kind, KIND_FINITE) {
        let depth = slots.scalar(direction.extent, "depth", Measure)?;
        if depth <= 0.0 {
            return Err(format!("the depth {depth} is not positive"));
        }
        Limit::Amount(Dimension::Literal(
            Length::new(depth * MM_PER_M).ok_or("the depth is out of range")?,
        ))
    } else {
        return Err(format!(
            "the extent kind {kind} of a surface is not 13 or 72"
        ));
    };
    Ok((side, limit))
}

fn read_span(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<(Span<Length>, bool), String> {
    let (side, limit) = read_direction(cluster, types, object, end, &FIRST_DIRECTION)?;
    let second = [
        SECOND_DIRECTION.kind,
        SECOND_DIRECTION.side,
        SECOND_DIRECTION.extent,
    ]
    .map(|after| optional_slot(object, end, after))
    .into_iter()
    .collect::<Result<Vec<_>, _>>()?;
    let span = if second.iter().any(Option::is_some) {
        let (other, start) = read_direction(cluster, types, object, end, &SECOND_DIRECTION)?;
        if is(side, SIDE_BOTH) || is(other, SIDE_BOTH) || is(side, other) {
            return Err(format!(
                "the side values {side} and {other} of the two directions are not opposite"
            ));
        }
        Span::Between {
            start: Box::new(start),
            end: Box::new(limit),
        }
    } else if !is(side, SIDE_BOTH) {
        Span::one_side(limit)
    } else if let Limit::Amount(amount) = limit {
        Span::symmetric(amount, SymmetricMeasure::Total)
    } else {
        Span::symmetric_limit(limit)
    };
    Ok((span, is(side, SIDE_AGAINST)))
}

fn read_extrude(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    ir: &CadIr,
) -> Result<FeatureOperation, String> {
    let (span, against) = read_span(cluster, types, object, end)?;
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
    };
    Ok(extrusion(selection, span, against, output))
}

/// The operation of a construction object, and the reason for each field that it
/// does not state.
type Read = Result<(FeatureOperation, Vec<String>), String>;

/// The loft through the sections of a construction surface into a sheet body of
/// its own (§12.1). A section can be a sketch of one of the `earlier` features.
fn read_loft(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    earlier: &[Listed],
    object: &Object<'_>,
    end: usize,
    ir: &CadIr,
    losses: &mut Vec<LossNote>,
) -> Read {
    let own = feature_id(object.id);
    let select = |profile, what: &str| {
        let for_owner =
            |owner| profiles_selection(ir, cluster, types, &owner, &[profile], false, what);
        for_owner(own.clone()).or_else(|reason| {
            earlier
                .iter()
                .find_map(|entry| for_owner(feature_id(entry.object)).ok())
                .ok_or(reason)
        })
    };
    let operands = lofts::operands(cluster, types, object, end, false, select, losses)?;
    let incomplete = operands.incomplete;
    let sections = operands.sections.len();
    let ends = [
        construction_loft_slots::FIRST_END,
        construction_loft_slots::LAST_END,
    ];
    let mut unread = Vec::new();
    if incomplete {
        unread.push("a section proxy does not state every edge".to_owned());
    }
    let closed = lofts::closed(cluster, types, object, end, sections, ends);
    if closed.is_none() {
        unread.push("the end kinds of the loft state neither an open nor a closed loft".to_owned());
    }
    let mut native_options = BTreeMap::new();
    for (name, base) in [
        ("loft_first_end_value", construction_loft_slots::FIRST_VALUE),
        ("loft_last_end_value", construction_loft_slots::LAST_VALUE),
    ] {
        let value = sections
            .checked_mul(LOFT_SECTION_STRIDE)
            .and_then(|span| span.checked_add(base))
            .ok_or_else(|| "the end value offset overflows".to_owned())
            .and_then(|after| {
                FeatureSlots::new(cluster, types, object, end).scalar(after, "end value", Double)
            })
            .and_then(|value| {
                FiniteReal::new(value).ok_or_else(|| "the end value is not finite".to_owned())
            });
        match value {
            Ok(value) => {
                if let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name) {
                    native_options.insert(key, NativeOption::Real(Dimension::Literal(value)));
                }
            }
            Err(reason) => unread.push(reason),
        }
    }
    let output = SolidOutput {
        body: Some(BodyForm::Sheet),
        boolean: Some(Boolean::NewBody),
    };
    let mut operation = lofts::operation(operands, closed, output);
    if let FeatureOperation::Loft(loft) = &mut operation {
        loft.native_options = native_options;
    }
    Ok((operation, unread))
}

/// The part that the lofted construction surface `bytes` names after its
/// section operands. `None` where the object is no lofted surface, or where it
/// names a predecessor (§4.2, §12.1).
pub(crate) fn loft_surface_part(bytes: &[u8]) -> Option<u32> {
    let (function, end) = construction_function(bytes)?;
    if function != LOFT_SURFACE_FUNCTION {
        return None;
    }
    let word = |after: usize| View::u32_le_at(bytes, end.checked_add(after)?);
    if word(feature_predecessor::PREVIOUS)? != 0 {
        return None;
    }
    let count = sweep_profile_lists::FIRST_HEADER.checked_add(sweep_list_header::COUNT)?;
    let sections = usize::try_from(word(count)?).ok()?;
    let part = sections
        .checked_mul(LOFT_SECTION_STRIDE)?
        .checked_add(construction_loft_slots::PART)?;
    word(part).filter(|part| *part != 0)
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
    let whole = |operation| (operation, Vec::new());
    let (read, assumed, unread, assumption) = match function.as_str() {
        EXTRUDE_FUNCTION => (
            read_extrude(cluster, types, &object, end, ir).map(whole),
            SolidEdgeLossCode::FeatureConstructionExtrudeAssumed,
            SolidEdgeLossCode::FeatureConstructionExtrudeUnread,
            "the extruded surface is read with no draft and with open ends",
        ),
        LOFT_SURFACE_FUNCTION => (
            read_loft(cluster, types, earlier, &object, end, ir, losses),
            SolidEdgeLossCode::FeatureConstructionLoftAssumed,
            SolidEdgeLossCode::FeatureConstructionLoftUnread,
            "the surface is read as a sheet loft through its ordered sections; the end kinds use loft values and the end values stay native options",
        ),
        INTERSECTION_FUNCTION => (
            read_intersection(cluster, types, earlier, &object, end).map(whole),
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
        Ok((operation, missing)) => {
            charge_key_point(&operation, entry.object, losses);
            if !missing.is_empty() {
                feature.unstated = Some(Unstated::Members);
            }
            for reason in missing {
                losses.push(unread.note(format!("feature object {:#x}: {reason}", entry.object)));
            }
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
