// SPDX-License-Identifier: Apache-2.0
//! Helical protrusions (`docs/formats/solidedge.md` §6.5): a
//! `JMHelixProtrusionFunction` feature names its axis, its section profile,
//! the end of the profile plane the helix runs from, its height, its pitch,
//! its revolution count and its hand, stated as a helical sweep of the
//! profile.
//!
//! A feature that does not read keeps its unresolved operation and adds
//! `feature.extent-unread`. Stored lengths are metres; the design states
//! millimetres.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{kinds, Construction, FrameValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::Law;
use cadmpeg_ir::design::ops::swept::{
    HelicalSection, HelicalSweep, Helix, HelixLaw, HelixShape, HelixTaper,
};
use cadmpeg_ir::design::options::{Hand, NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveLength};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use cadmpeg_ir::design::names::CodecName;

use crate::construction;
use crate::extents::{
    axis_at, double_slot, is, measure_slot, named, output, profile_of, profile_selection, real_at,
    slot, Profile, KIND_FINITE, MM_PER_M, PART_CLASS,
};
use crate::features::{feature_id, function_span, Kind, Listed};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};

fn pitch_increment(pitch: f64, ratio: f64, turns: f64) -> f64 {
    pitch * ratio / (1.0 - ratio * turns / 2.0)
}

/// The function of a helical protrusion.
const HELIX_FUNCTION: &str = "JMHelixProtrusionFunction";

/// Bytes from the end of the function name to each slot (§6.5).
const AXIS_AFTER_NAME: usize = crate::layout::helix_options::AXIS;
const FROM_AFTER_NAME: usize = crate::layout::helix_options::START_END;
const KIND_AFTER_NAME: usize = crate::layout::helix_options::EXTENT_KIND;
const HEIGHT_AFTER_NAME: usize = crate::layout::helix_options::HEIGHT;
const PITCH_AFTER_NAME: usize = crate::layout::helix_options::PITCH;
const TURNS_AFTER_NAME: usize = crate::layout::helix_options::TURNS;
const HAND_AFTER_NAME: usize = crate::layout::helix_options::HAND;
/// The additional stored options (§6.5).
const OPTION_SLOTS: [(usize, &str); 6] = [
    (crate::layout::helix_options::TAPER_ANGLE, "taper_angle"),
    (crate::layout::helix_options::END_PITCH, "end_pitch"),
    (crate::layout::helix_options::PITCH_INCREMENT, "delta_pitch"),
    (crate::layout::helix_options::START_RADIUS, "start_radius"),
    (crate::layout::helix_options::END_RADIUS, "end_radius"),
    (crate::layout::helix_options::OPTION_SELECTOR, "slot_520"),
];

const THIN_WALL_SLOTS: [(usize, &str); 5] = [
    (
        crate::layout::helix_options::THIN_WALL_ENABLED,
        "thin_wall_enabled",
    ),
    (
        crate::layout::helix_options::THIN_WALL_END_CAPS,
        "thin_wall_end_caps",
    ),
    (
        crate::layout::helix_options::THIN_WALL_REMOVE_INSIDE,
        "thin_wall_remove_inside",
    ),
    (
        crate::layout::helix_options::THIN_WALL_THICKNESS,
        "thin_wall_thickness",
    ),
    (
        crate::layout::helix_options::THIN_WALL_SIDE,
        "thin_wall_side",
    ),
];

/// The values of the slot that names the end of the profile plane the helix
/// runs from.
const FROM_START: f64 = 29.0;
const FROM_END: f64 = 30.0;
/// The values of the hand slot.
const HAND_LEFT: f64 = 1.0;
const HAND_RIGHT: f64 = 2.0;

/// The pitch times the revolutions equals the height within this fraction of
/// the height.
const EPS_LAW: f64 = 1e-6;
/// The profile centre is off the axis when its distance from the axis exceeds
/// this many millimetres.
const EPS_OFF_AXIS: f64 = 1e-9;

fn positive_length(metres: f64, what: &str) -> Result<Dimension<PositiveLength>, String> {
    PositiveLength::new(metres * MM_PER_M)
        .map(Dimension::Literal)
        .ok_or_else(|| format!("the {what} {metres} is not a positive length"))
}

/// The arithmetic mean of the profile's sample points.
fn centre(profile: &Profile) -> Option<Vector3> {
    let samples = profile.samples();
    let count = f64::from(u32::try_from(samples.len()).ok()?);
    if samples.is_empty() {
        return None;
    }
    let (x, y, z) = samples.iter().fold((0.0, 0.0, 0.0), |sum, p| {
        (sum.0 + p.x, sum.1 + p.y, sum.2 + p.z)
    });
    Some(Vector3::new(x / count, y / count, z / count))
}

/// The helix frame: its origin is the stored axis point, its z axis the
/// direction the helix advances along and its x axis the direction from the
/// axis to the centre of the profile.
fn frame(
    axis: &cadmpeg_ir::design::construction::AxisValue,
    reversed: bool,
    profile: &Profile,
) -> Result<FrameValue, String> {
    let direction = Vector3::from(axis.direction);
    let z = if reversed {
        Vector3::new(-direction.x, -direction.y, -direction.z)
    } else {
        direction
    };
    let origin = axis.origin.get();
    let centre = centre(profile).ok_or_else(|| "the profile has no curve".to_owned())?;
    let offset = Vector3::new(
        centre.x - origin.x,
        centre.y - origin.y,
        centre.z - origin.z,
    );
    let along = offset.dot(z);
    let radial = Vector3::new(
        offset.x - along * z.x,
        offset.y - along * z.y,
        offset.z - along * z.z,
    );
    if radial.norm() <= EPS_OFF_AXIS {
        return Err("the profile centre lies on the axis".to_owned());
    }
    let x_axis = UnitVector3::normalized(radial)
        .ok_or_else(|| "the profile centre has no direction from the axis".to_owned())?;
    let z_axis =
        UnitVector3::normalized(z).ok_or_else(|| "the axis direction is not a unit".to_owned())?;
    let y_axis = UnitVector3::normalized(Vector3::from(z_axis).cross(Vector3::from(x_axis)))
        .ok_or_else(|| "the helix frame has no y axis".to_owned())?;
    Ok(FrameValue {
        origin: FinitePoint3::new(Point3::new(origin.x, origin.y, origin.z))
            .ok_or_else(|| "the axis point is not finite".to_owned())?,
        x_axis,
        y_axis,
        z_axis,
    })
}

fn helix(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    profile: &Profile,
) -> Result<(FeatureOperation, TaperSide), String> {
    let kind = double_slot(cluster, types, object, end, KIND_AFTER_NAME, "extent kind")?;
    if is(kind, 15.0) {
        return Err("From/To limits remain native: the reverse-side parallel plane sets the extent; turns follow the extent at the stored pitch. The normal-side plane gives no body".to_owned());
    }
    if !is(kind, KIND_FINITE) {
        return Err(format!("the extent kind {kind} of a helix is not 13"));
    }
    let from = double_slot(cluster, types, object, end, FROM_AFTER_NAME, "start end")?;
    let reversed = if is(from, FROM_START) {
        false
    } else if is(from, FROM_END) {
        true
    } else {
        return Err(format!("the start-end value {from} is not 29 or 30"));
    };
    let hand = double_slot(cluster, types, object, end, HAND_AFTER_NAME, "hand")?;
    let hand = if is(hand, HAND_RIGHT) {
        Hand::Left
    } else if is(hand, HAND_LEFT) {
        Hand::Right
    } else {
        return Err(format!("the hand value {hand} is not 1 or 2"));
    };
    let height = double_slot(cluster, types, object, end, HEIGHT_AFTER_NAME, "height")?;
    let pitch = double_slot(cluster, types, object, end, PITCH_AFTER_NAME, "pitch")?;
    let turns = double_slot(cluster, types, object, end, TURNS_AFTER_NAME, "revolutions")?;
    if !(height > 0.0 && pitch > 0.0 && turns > 0.0) {
        return Err("the height, pitch or revolutions is not positive".to_owned());
    }
    let end_pitch = double_slot(
        cluster,
        types,
        object,
        end,
        crate::layout::helix_options::END_PITCH,
        "end pitch",
    )
    .unwrap_or(0.0);
    let delta_pitch = double_slot(
        cluster,
        types,
        object,
        end,
        crate::layout::helix_options::PITCH_INCREMENT,
        "delta pitch",
    )
    .unwrap_or(0.0);
    if delta_pitch * turns / 2.0 >= 1.0 {
        return Err(
            "the DeltaPitch ratio times the revolution count divided by two must be less than one"
                .to_owned(),
        );
    }
    if end_pitch == 0.0 && delta_pitch == 0.0 && (pitch * turns - height).abs() > EPS_LAW * height {
        return Err("the pitch times the revolutions is not the height".to_owned());
    }
    let axis = axis_at(cluster, types, object, end, AXIS_AFTER_NAME)?;
    let placement = frame(&axis, reversed, profile)?;
    let mut native_options = NativeOptions::new();
    let revolutions =
        FiniteReal::new(turns).ok_or_else(|| "the revolutions are not finite".to_owned())?;
    insert(
        &mut native_options,
        "revolutions",
        NativeOption::Real(Dimension::Literal(revolutions)),
    );
    for (after, name) in OPTION_SLOTS {
        // A slot that holds no number states nothing.
        if let Ok(value) = double_slot(cluster, types, object, end, after, "unsettled slot") {
            if let Some(value) = FiniteReal::new(value) {
                insert(
                    &mut native_options,
                    name,
                    NativeOption::Real(Dimension::Literal(value)),
                );
            }
        }
    }
    for (after, name) in THIN_WALL_SLOTS {
        if let Ok(value) = measure_slot(cluster, types, object, end, after, name) {
            let value = if after == crate::layout::helix_options::THIN_WALL_THICKNESS {
                Length::new(value * MM_PER_M)
                    .map(|value| NativeOption::Length(Dimension::Literal(value)))
            } else {
                FiniteReal::new(value).map(|value| NativeOption::Real(Dimension::Literal(value)))
            };
            if let Some(value) = value {
                insert(&mut native_options, name, value);
            }
        }
    }
    let angle = double_slot(
        cluster,
        types,
        object,
        end,
        crate::layout::helix_options::TAPER_ANGLE,
        "taper angle",
    )
    .unwrap_or(0.0);
    let start_radius = double_slot(
        cluster,
        types,
        object,
        end,
        crate::layout::helix_options::START_RADIUS,
        "start radius",
    )
    .unwrap_or(0.0);
    let end_radius = double_slot(
        cluster,
        types,
        object,
        end,
        crate::layout::helix_options::END_RADIUS,
        "end radius",
    )
    .unwrap_or(0.0);
    let mut taper = taper(angle, start_radius, end_radius)?;
    let taper_side = match taper_side(cluster, types, object, end) {
        Ok(None) => TaperSide::Absent,
        Ok(Some(value)) => {
            insert(
                &mut native_options,
                "taper_side",
                NativeOption::Real(Dimension::Literal(value)),
            );
            if start_radius > 0.0
                && end_radius > 0.0
                && (is(value.get(), 4.0) || is(value.get(), 5.0))
            {
                TaperSide::Kept
            } else if is(value.get(), 5.0) {
                taper = taper_angle_outward(angle)?;
                TaperSide::Kept
            } else if is(value.get(), 4.0) {
                TaperSide::Kept
            } else if taper.is_some() {
                TaperSide::Assumed
            } else {
                TaperSide::Kept
            }
        }
        Err(reason) => TaperSide::Unread(reason),
    };
    let combined_pitch = end_pitch != 0.0 && delta_pitch != 0.0;
    if end_pitch != 0.0 || delta_pitch != 0.0 {
        insert(
            &mut native_options,
            "stored_height",
            NativeOption::Length(Dimension::Literal(
                Length::new(height * MM_PER_M)
                    .ok_or_else(|| "the height is not finite".to_owned())?,
            )),
        );
    }
    let law = if !combined_pitch && (end_pitch != 0.0 || delta_pitch != 0.0) {
        HelixLaw::Native(
            NonBlankString::new(format!(
                "z(t) = {}*t + {}*t^2/2 + ({} - {})*t^2/(2*{}) mm; 0 <= t <= {}",
                pitch * MM_PER_M,
                pitch_increment(pitch * MM_PER_M, delta_pitch, turns),
                if end_pitch == 0.0 { pitch } else { end_pitch } * MM_PER_M,
                pitch * MM_PER_M,
                turns,
                turns
            ))
            .ok_or_else(|| "the pitch law is empty".to_owned())?,
        )
    } else {
        HelixLaw::PitchHeight {
            pitch: Some(positive_length(pitch, "pitch")?),
            height: Some(positive_length(
                if combined_pitch {
                    pitch * turns
                } else {
                    height
                },
                "height",
            )?),
        }
    };
    let operation = FeatureOperation::HelicalSweep(Box::new(HelicalSweep {
        section: HelicalSection::Profile(profile_selection(&profile.id)?),
        helix: Helix {
            placement: Construction::<kinds::Frame> {
                resolved: Some(placement),
                ..construction::empty()
            },
            start: None,
            shape: HelixShape::Helix {
                law: Some(law),
                taper,
            },
            hand: Some(Dimension::Literal(hand)),
        },
        output: output(false),
        native_options,
        source_settings: BTreeMap::new(),
    }));
    Ok((operation, taper_side))
}

/// What the decoder did with the taper side of a helix that reads.
enum TaperSide {
    /// The field names no object.
    Absent,
    /// The taper side is retained and resolved.
    Kept,
    /// The taper side is a native option and the taper applies without it.
    Assumed,
    /// The field names no `Double Value Object` with a finite value.
    Unread(String),
}

/// The taper side (§6.5): the value of the `Double Value Object` the field
/// at 380 names. Identifier `0` names no object.
fn taper_side(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<Option<FiniteReal>, String> {
    let after = crate::layout::helix_options::TAPER_SIDE;
    if !slot(object, end, after).is_ok_and(|id| id != 0) {
        return Ok(None);
    }
    let value = double_slot(cluster, types, object, end, after, "taper side")?;
    FiniteReal::new(value)
        .map(Some)
        .ok_or_else(|| "the taper side is not finite".to_owned())
}

/// The offset distance of the plane a first limit object names, in
/// millimetres (§6.5).
fn first_limit_offset(limit: &Object<'_>) -> Result<Length, String> {
    let stored = real_at(
        limit,
        crate::layout::helix_first_limit::OFFSET,
        "first limit offset",
    )?;
    Length::new(-stored * MM_PER_M).ok_or_else(|| "the first limit offset is not finite".to_owned())
}

fn taper(angle: f64, start_radius: f64, end_radius: f64) -> Result<Option<HelixTaper>, String> {
    let taper = if start_radius > 0.0 && end_radius > 0.0 {
        Some(HelixTaper::Radius(Law::Linear {
            start: Some(Dimension::Literal(
                Length::new(start_radius * MM_PER_M)
                    .ok_or_else(|| "the start radius is not finite".to_owned())?,
            )),
            end: Some(Dimension::Literal(
                Length::new(end_radius * MM_PER_M)
                    .ok_or_else(|| "the end radius is not finite".to_owned())?,
            )),
        }))
    } else if angle != 0.0 {
        Some(HelixTaper::Angle(Dimension::Literal(
            Angle::new(-angle).ok_or_else(|| "the taper angle is not finite".to_owned())?,
        )))
    } else {
        None
    };
    Ok(taper)
}

fn taper_angle_outward(angle: f64) -> Result<Option<HelixTaper>, String> {
    if angle == 0.0 {
        return Ok(None);
    }
    Ok(Some(HelixTaper::Angle(Dimension::Literal(
        Angle::new(angle).ok_or_else(|| "the taper angle is not finite".to_owned())?,
    ))))
}

fn insert(options: &mut NativeOptions, name: &str, value: NativeOption) {
    if let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name) {
        options.insert(key, value);
    }
}

/// State the helical sweep of each helical protrusion whose profile is a
/// stated sketch. A feature that does not read keeps its unresolved operation
/// and adds `feature.extent-unread`.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    for entry in listed {
        let Kind::Function(Some(function)) = &entry.kind else {
            continue;
        };
        if function != HELIX_FUNCTION {
            continue;
        }
        let Some(object) = cluster.object(entry.object) else {
            continue;
        };
        if types.class_name(object.form, object.flags) != Some(PART_CLASS) {
            continue;
        }
        let Some((_, end)) = function_span(&object) else {
            continue;
        };
        let id = feature_id(entry.object);
        let mut members_unread = false;
        for (after, name) in OPTION_SLOTS.into_iter().chain(THIN_WALL_SLOTS) {
            if !slot(&object, end, after).is_ok_and(|id| id != 0) {
                continue;
            }
            let read = if THIN_WALL_SLOTS.iter().any(|(offset, _)| *offset == after) {
                measure_slot(cluster, types, &object, end, after, name)
            } else {
                double_slot(cluster, types, &object, end, after, name)
            };
            if let Err(reason) = read {
                members_unread = true;
                losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                    "the {name} of feature object {:#x} does not read: {reason}",
                    entry.object
                )));
            }
        }
        let read = match profile_of(ir, &id) {
            Some(profile) => helix(cluster, types, &object, end, &profile),
            None => Err("the profile is not a stated sketch".to_owned()),
        };
        match read {
            Ok((operation, taper_side)) => {
                match taper_side {
                    TaperSide::Absent | TaperSide::Kept => {}
                    TaperSide::Assumed => {
                        losses.push(SolidEdgeLossCode::FeatureHelixTaperSideAssumed.note(
                            "The helix taper applies without a side; the stored taper side remains the native option taper_side.",
                        ));
                    }
                    TaperSide::Unread(reason) => {
                        members_unread = true;
                        losses.push(SolidEdgeLossCode::FeatureHelixTaperSideUnread.note(format!(
                            "the taper side of feature object {:#x} ({function}) does not read: \
                             {reason}; the helix has no taper_side option",
                            entry.object
                        )));
                    }
                }
                if THIN_WALL_SLOTS
                    .into_iter()
                    .any(|(after, _)| slot(&object, end, after).is_ok_and(|id| id != 0))
                {
                    losses.push(SolidEdgeLossCode::FeatureHelixThinWallNative.note(
                        "Helix thin-wall enabled, end caps, remove-inside, thickness and side remain native; the helical sweep has no thin-wall fields.",
                    ));
                }
                if let Some(feature) = ir.design.features.iter_mut().find(|f| f.id == id) {
                    feature.definition.operation = operation;
                    if members_unread {
                        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                    }
                }
            }
            Err(reason) => losses.push(
                if double_slot(
                    cluster,
                    types,
                    &object,
                    end,
                    crate::layout::helix_options::PITCH_INCREMENT,
                    "delta pitch",
                )
                .is_ok_and(|ratio| {
                    double_slot(
                        cluster,
                        types,
                        &object,
                        end,
                        TURNS_AFTER_NAME,
                        "revolutions",
                    )
                    .is_ok_and(|turns| ratio * turns / 2.0 >= 1.0)
                }) {
                    SolidEdgeLossCode::FeatureHelixPitchInvalid
                } else {
                    SolidEdgeLossCode::FeatureExtentUnread
                }
                .note(format!(
                    "the helix of feature object {:#x} ({function}) does not read: {reason}; the \
                 feature stays unresolved",
                    entry.object
                )),
            ),
        }
        if double_slot(cluster, types, &object, end, KIND_AFTER_NAME, "extent kind")
            .is_ok_and(|kind| is(kind, 15.0))
        {
            if let Some(feature) = ir.design.features.iter_mut().find(|f| f.id == id) {
                let native_options = match &mut feature.definition.operation {
                    FeatureOperation::Native { native_options, .. }
                    | FeatureOperation::Unresolved { native_options, .. } => native_options,
                    FeatureOperation::HelicalSweep(sweep) => &mut sweep.native_options,
                    _ => continue,
                };
                for (after, name) in [
                    (crate::layout::helix_options::FIRST_LIMIT, "first_limit"),
                    (crate::layout::helix_options::SECOND_LIMIT, "second_limit"),
                ] {
                    let Ok(target) = slot(&object, end, after) else {
                        continue;
                    };
                    let Ok((limit, "ReferencePlaneObject")) = named(cluster, types, target, name)
                    else {
                        continue;
                    };
                    insert(
                        native_options,
                        name,
                        NativeOption::Integer(Dimension::Literal(i64::from(target))),
                    );
                    if after != crate::layout::helix_options::FIRST_LIMIT {
                        continue;
                    }
                    match first_limit_offset(&limit) {
                        Ok(offset) => insert(
                            native_options,
                            "first_limit_offset",
                            NativeOption::Length(Dimension::Literal(offset)),
                        ),
                        Err(reason) => {
                            losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                                "the first limit plane of feature object {:#x} ({function}) \
                                 does not read: {reason}",
                                entry.object
                            )));
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
