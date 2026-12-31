// SPDX-License-Identifier: Apache-2.0
//! Construction surface operations.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::body_records::RecordedBody;
use crate::extents::{
    charge_external_vertex, charge_key_point, ends_at_key_points, extrusion, finite_depth,
    key_point_limit, optional_slot, slot, FeatureSlots, KIND_KEY_POINT,
};
use crate::feature_list::{
    apply, construction_function, feature_id, Kind, Listed, EXTRUDE_FUNCTION,
    INTERSECTION_FUNCTION, LOFT_SURFACE_FUNCTION,
};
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
use crate::slots::{
    has_slot_header, is, named, profile_side, single_side,
    ScalarSlot::{Double, Measure},
    SIDE_BOTH, SLOT_HEADER_LEN,
};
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
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{
    Anchor, Members, NativeSelections, PickTarget, Picked, Picks, Selection, SetSelection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length};
use std::collections::{BTreeMap, BTreeSet};

/// The option that names the bodies a feature made (§6.6, §12.1).
pub(crate) const RESULT_BODY: &str = "result_body";
const ALL_FACES_NAME: &[u8] = b"JMGetAllFacesOfFeature\0";
const FACE_OFFSET_NAME: &[u8] = b"SEFaceOffsetAssocFunction\0";

const FACE_OFFSET_SOURCE: usize = 40;
const FACE_OFFSET_FACES: usize = 68;
const FACE_OFFSET_MODE: usize = 124;
const FACE_OFFSET_DISTANCE: usize = 152;
const FACE_OFFSET_OPTION_1: usize = 208;
const FACE_OFFSET_OPTION_2: usize = 236;
const FACE_OFFSET_OPTION_3: usize = 264;
const FACE_OFFSET_SIDE: usize = 336;

fn function_end(bytes: &[u8]) -> Option<usize> {
    counted_name_end(bytes, b"JMOffsetSurfaceAssocFunc\0")
}

fn face_offset_end(bytes: &[u8]) -> Option<usize> {
    counted_name_end(bytes, FACE_OFFSET_NAME)
}

/// An offset whose operands read, and what its losses state.
struct ReadOffset {
    operation: FeatureOperation,
    /// Whether every selected face states its carrier.
    faces_read: bool,
    /// Why the side of the offset does not read.
    side_unread: Option<String>,
}

/// The slot offsets of one offset-surface or face-offset feature after its name.
struct OffsetSlots {
    source: usize,
    faces: usize,
    distance: usize,
    side: usize,
}

const OFFSET_SLOTS: OffsetSlots = OffsetSlots {
    source: construction_offset_slots::SOURCE,
    faces: construction_offset_slots::FACES,
    distance: construction_offset_slots::DISTANCE,
    side: construction_offset_slots::SIDE,
};

const FACE_OFFSET_SLOTS: OffsetSlots = OffsetSlots {
    source: FACE_OFFSET_SOURCE,
    faces: FACE_OFFSET_FACES,
    distance: FACE_OFFSET_DISTANCE,
    side: FACE_OFFSET_SIDE,
};

fn read_offset_operands(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    layout: &OffsetSlots,
    result: OffsetResult,
    native_options: BTreeMap<CodecName, NativeOption>,
) -> Result<ReadOffset, String> {
    let slots = FeatureSlots::new(cluster, types, object, end);
    let distance = slots.scalar(layout.distance, "surface offset distance", Measure)?;
    let (sign, side_unread) = match slots
        .scalar(layout.side, "offset side", Double)
        .and_then(single_side)
        .map(|side| if side { -1.0 } else { 1.0 })
    {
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
    let source = slot(object, end, layout.source)?;
    let (_, source_class) = named(cluster, types, source, "offset source")?;
    if !matches!(source_class, "CLSID_JMPart" | "CLSID_JMConstruction") {
        return Err("the offset source has an unsupported class".into());
    }
    let proxy = slot(object, end, layout.faces)?;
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
        native_options,
        ..Offset::new(result)
    }));
    Ok(ReadOffset {
        operation,
        faces_read,
        side_unread,
    })
}

fn read_offset(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<ReadOffset, String> {
    read_offset_operands(
        cluster,
        types,
        object,
        end,
        &OFFSET_SLOTS,
        OffsetResult::Copy(SheetOutput::new()),
        BTreeMap::new(),
    )
}

fn read_face_offset(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<ReadOffset, String> {
    let slots = FeatureSlots::new(cluster, types, object, end);
    let mut native_options = BTreeMap::new();
    for (name, after) in [
        ("face_offset_mode", FACE_OFFSET_MODE),
        ("face_offset_option_1", FACE_OFFSET_OPTION_1),
        ("face_offset_option_2", FACE_OFFSET_OPTION_2),
        ("face_offset_option_3", FACE_OFFSET_OPTION_3),
    ] {
        if let Ok(value) = slots.scalar(after, name, Double) {
            if let (Some(key), Some(real)) = (
                CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name),
                FiniteReal::new(value),
            ) {
                native_options.insert(key, NativeOption::Real(Dimension::Literal(real)));
            }
        }
    }
    read_offset_operands(
        cluster,
        types,
        object,
        end,
        &FACE_OFFSET_SLOTS,
        OffsetResult::Move {},
        native_options,
    )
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

/// The start of the option names that belong to the second direction.
const SECOND_PREFIX: &str = "second-";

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
    profile_side(side)?;
    let limit = if is(kind, KIND_KEY_POINT) {
        key_point_limit(cluster, types, object, end, direction.extent)?
    } else {
        Limit::Amount(finite_depth(&slots, direction.kind, direction.extent)?)
    };
    Ok((side, limit))
}

/// The limit of the second direction, which runs opposite to `side`. `None`
/// where the surface stores one direction. Other data lies at these offsets in
/// older releases, so only a slot behind its header counts.
fn read_second_limit(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    side: f64,
) -> Result<Option<Limit<Length>>, String> {
    let mut stored = false;
    for after in [
        SECOND_DIRECTION.kind,
        SECOND_DIRECTION.side,
        SECOND_DIRECTION.extent,
    ] {
        let rel = after
            .checked_sub(SLOT_HEADER_LEN)
            .ok_or_else(|| "second direction slot offset underflow".to_owned())?;
        let headed = end
            .checked_add(rel)
            .is_some_and(|at| has_slot_header(object.bytes, at));
        stored |= headed && optional_slot(object, end, after)?.is_some();
    }
    if !stored {
        return Ok(None);
    }
    let (other, limit) = read_direction(cluster, types, object, end, &SECOND_DIRECTION)?;
    if is(side, SIDE_BOTH) || is(other, SIDE_BOTH) || is(side, other) {
        return Err(format!(
            "the side values {side} and {other} of the two directions are not opposite"
        ));
    }
    Ok(Some(limit))
}

/// The span of an extruded surface, whether it runs against the profile
/// normal, and the reason for a second direction that does not read.
fn read_span(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<(Span<Length>, bool, Option<String>), String> {
    let (side, limit) = read_direction(cluster, types, object, end, &FIRST_DIRECTION)?;
    let (second, unread) = match read_second_limit(cluster, types, object, end, side) {
        Ok(second) => (second, None),
        Err(reason) => (None, Some(format!("the second direction: {reason}"))),
    };
    let span = if let Some(start) = second {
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
    Ok((span, profile_side(side)?.0, unread))
}

fn read_extrude(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    ir: &CadIr,
    losses: &mut Vec<LossNote>,
) -> Read {
    let (span, against, unread) = read_span(cluster, types, object, end)?;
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
    let mut operation = extrusion(selection, span, against, output);
    let (first, second) = ends_at_key_points(&operation);
    let slots = FeatureSlots::new(cluster, types, object, end);
    for (at_point, direction, prefix) in [
        (first, &FIRST_DIRECTION, ""),
        (second, &SECOND_DIRECTION, SECOND_PREFIX),
    ] {
        if at_point {
            charge_external_vertex(&slots, direction.extent, prefix, &mut operation, losses);
        }
    }
    Ok((operation, unread.into_iter().collect()))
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
        unread.push("a section or a guide does not read whole".to_owned());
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
        ..SolidOutput::new()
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
    let whole = |operation| (operation, Vec::new());
    let (read, assumed, unread, assumption) = match function.as_str() {
        EXTRUDE_FUNCTION => (
            read_extrude(cluster, types, &object, end, ir, losses),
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
    let object = entry.object;
    if let Ok((operation, missing)) = &read {
        charge_key_point(operation, object, losses);
        for reason in missing {
            losses.push(unread.note(format!("feature object {object:#x}: {reason}")));
        }
        losses.push(assumed.note(format!("feature object {object:#x}: {assumption}")));
    }
    let projected = read
        .map(|(operation, missing)| (operation, !missing.is_empty()))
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
        if let Some(suppressed) = entry.suppressed {
            losses.push(
                SolidEdgeLossCode::FeatureConstructionStateAssumed.note(format!(
                    "feature object {:#x}: the construction suppressed state {suppressed} is read \
                 from bit 0x10 of its state word, as for a part function",
                    entry.object
                )),
            );
        }
        let earlier = listed.get(..position).unwrap_or_default();
        project_construction(cluster, types, earlier, entry, ir, losses);
        let Some(object) = cluster.object(entry.object) else {
            continue;
        };
        let (read, label) = if let Some(end) = function_end(object.bytes) {
            (
                read_offset(cluster, types, &object, end),
                "the counted offset-surface function is read as a copy offset",
            )
        } else if let Some(end) = face_offset_end(object.bytes) {
            (
                read_face_offset(cluster, types, &object, end),
                "the face-offset function is read as an in-place face offset",
            )
        } else {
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
        let projected = match read {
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
                losses.push(
                    SolidEdgeLossCode::FeatureConstructionOffsetAssumed.note(format!(
                        "feature object {:#x}: {label}; {direction}; {unresolved} not resolved",
                        entry.object
                    )),
                );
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

/// The [`RESULT_BODY`] option for the bodies `made`. A body without a stored
/// shape keeps its native identifier only.
pub(crate) fn result_body_option(
    made: &BTreeSet<u32>,
    keys: &BTreeMap<u32, BodyId>,
) -> Option<(CodecName, NativeOption)> {
    let picks = made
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
    Some((
        CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), RESULT_BODY)?,
        NativeOption::Selection(Selection::named(Anchor::Current, picks).ok()?),
    ))
}

/// State the bodies that each offset made, from the construction body
/// records `records` (§12.3). An offset that is stated as suppressed made none.
pub(crate) fn state_result_bodies(
    listed: &[Listed],
    records: &[RecordedBody],
    keys: &BTreeMap<u32, BodyId>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    for entry in listed.iter().filter(|entry| entry.suppressed != Some(true)) {
        let (named, by_list): (Vec<_>, Vec<_>) = records
            .iter()
            .filter(|record| {
                record.creator.map_or_else(
                    || record.features.contains(&entry.object),
                    |creator| creator == entry.object,
                )
            })
            .partition(|record| record.creator.is_some());
        let made: BTreeSet<_> = named
            .iter()
            .chain(&by_list)
            .map(|record| record.body_id)
            .collect();
        if made.is_empty() {
            continue;
        }
        let Some(feature) = ir
            .design
            .features
            .iter_mut()
            .find(|feature| feature.id == feature_id(entry.object))
        else {
            continue;
        };
        if let FeatureOperation::Offset(offset) = &mut feature.definition.operation {
            if !matches!(offset.result, OffsetResult::Copy(_)) {
                continue;
            }
            offset
                .native_options
                .extend(result_body_option(&made, keys));
            if !by_list.is_empty() {
                losses.push(SolidEdgeLossCode::FeatureConstructionOffsetAssumed.note(
                    "a construction body record states no creator identifier and lists the offset; the offset is assumed to have made the body",
                ).with_entity(feature_id(entry.object).to_string()));
            }
        }
    }
}
