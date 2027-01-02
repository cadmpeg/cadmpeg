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

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{kinds, AxisValue, Construction, FrameValue, Subject};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::Law;
use cadmpeg_ir::design::ops::swept::{
    HelicalSection, HelicalSweep, Helix, HelixLaw, HelixShape, HelixTaper,
};
use cadmpeg_ir::design::options::{Hand, NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

use cadmpeg_ir::design::names::CodecName;

use crate::axis_source::{AxisSource, AxisSources, AxisStep};
use crate::extents::{
    axis_at, axis_length_at, finite_kind, output, positive_length, profile_of_selection, slot,
    FeatureSlots, Profile, KIND_FROM_TO,
};
use crate::feature_list::{project_part_functions, Listed};
use crate::layout::{helix_options, sweep_list_header};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::{HELIX_CUTOUT_FUNCTION, HELIX_FUNCTION};
use crate::slots::ScalarSlot::{Double, Measure};
use crate::slots::{is, named, real_at};
use crate::units::MM_PER_M;
use cadmpeg_core::decode::View;

fn pitch_increment(pitch: f64, ratio: f64, turns: f64) -> f64 {
    pitch * ratio / (1.0 - ratio * turns / 2.0)
}

/// Byte offset relative to the end of the function name for the thin-wall
/// list header (`0x8000_0010, 5, 0x8000_0000`) (§6.5).
const THIN_WALL_HEADER: usize = 624;

fn has_thin_wall_list(object: &Object<'_>, end: usize) -> bool {
    let Some(header) = end.checked_add(THIN_WALL_HEADER) else {
        return false;
    };
    View::u32_le_at(object.bytes, header) == Some(sweep_list_header::OPENING_VALUE)
        && header
            .checked_add(sweep_list_header::COUNT)
            .and_then(|at| View::u32_le_at(object.bytes, at))
            == Some(5)
        && header
            .checked_add(sweep_list_header::CLOSING)
            .and_then(|at| View::u32_le_at(object.bytes, at))
            == Some(sweep_list_header::CLOSING_VALUE)
}

/// The stored options that set the pitch law and the taper (§6.5).
const LAW_SLOTS: [(usize, &str); 5] = [
    (helix_options::TAPER_ANGLE, "taper_angle"),
    (helix_options::END_PITCH, "end_pitch"),
    (helix_options::PITCH_INCREMENT, "delta_pitch"),
    (helix_options::START_RADIUS, "start_radius"),
    (helix_options::END_RADIUS, "end_radius"),
];

const OPTION_SELECTOR: (usize, &str) = (helix_options::OPTION_SELECTOR, "slot_520");

const THIN_WALL_SLOTS: [(usize, &str); 5] = [
    (helix_options::THIN_WALL_ENABLED, "thin_wall_enabled"),
    (helix_options::THIN_WALL_END_CAPS, "thin_wall_end_caps"),
    (
        helix_options::THIN_WALL_REMOVE_INSIDE,
        "thin_wall_remove_inside",
    ),
    (helix_options::THIN_WALL_THICKNESS, "thin_wall_thickness"),
    (helix_options::THIN_WALL_SIDE, "thin_wall_side"),
];

const FROM_START: f64 = 29.0;
const FROM_END: f64 = 30.0;
const HAND_LEFT: f64 = 1.0;
const HAND_RIGHT: f64 = 2.0;

const EPS_LAW: f64 = 1e-6;
const EPS_OFF_AXIS: f64 = 1e-9;

fn frame(axis: &AxisValue, reversed: bool, profile: &Profile) -> Result<FrameValue, String> {
    let z_axis = if reversed {
        axis.direction.negated()
    } else {
        axis.direction
    };
    let origin = axis.origin.get();
    let centre = profile
        .centre()
        .ok_or_else(|| "the profile has no curve".to_owned())?;
    let offset = Vector3::new(
        centre.x - origin.x,
        centre.y - origin.y,
        centre.z - origin.z,
    );
    let radial = z_axis.perpendicular_part(offset);
    if radial.norm() <= EPS_OFF_AXIS {
        return Err("the profile centre lies on the axis".to_owned());
    }
    let x_axis = UnitVector3::normalized(radial)
        .ok_or_else(|| "the profile centre has no direction from the axis".to_owned())?;
    FrameValue::from_axes(axis.origin, z_axis, x_axis)
        .ok_or_else(|| "the helix frame has no y axis".to_owned())
}

struct HelixMode {
    cut: bool,
    thin_wall_present: bool,
    section: cadmpeg_ir::design::selection::OrderedSelection,
    selector: Option<f64>,
    thin_wall: [Option<f64>; THIN_WALL_SLOTS.len()],
}

struct ReadHelix {
    sweep: Box<HelicalSweep>,
    axis_source: AxisSource,
    taper_side: TaperSide,
    hand_assumed: bool,
    unread_thin_wall: Vec<&'static str>,
}

enum HelixError {
    Unread(String),
    InvalidPitch(String),
    FromTo(String),
}

impl From<String> for HelixError {
    fn from(reason: String) -> Self {
        Self::Unread(reason)
    }
}

fn helix(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    profile: &Profile,
    mode: HelixMode,
) -> Result<ReadHelix, HelixError> {
    let slots = FeatureSlots::new(cluster, types, object, end);
    let kind = slots.scalar(helix_options::EXTENT_KIND, "extent kind", Double)?;
    if is(kind, KIND_FROM_TO) {
        return Err(HelixError::FromTo("From/To limits remain native: the reverse-side parallel plane sets the extent; turns follow the extent at the stored pitch. The normal-side plane gives no body".to_owned()));
    }
    finite_kind(kind).map_err(HelixError::Unread)?;
    let from = slots.scalar(helix_options::START_END, "start end", Double)?;
    let reversed = if is(from, FROM_START) {
        false
    } else if is(from, FROM_END) {
        true
    } else {
        return Err(HelixError::Unread(format!(
            "the start-end value {from} is not 29 or 30"
        )));
    };
    let hand = slots.scalar(helix_options::HAND, "hand", Double)?;
    let (hand, hand_assumed) = if is(hand, HAND_RIGHT) {
        (Hand::Right, false)
    } else if is(hand, HAND_LEFT) {
        (Hand::Left, true)
    } else {
        return Err(HelixError::Unread(format!(
            "the hand value {hand} is not 1 or 2"
        )));
    };
    let mut height = slots.scalar(helix_options::HEIGHT, "height", Double)?;
    let mut pitch = slots.scalar(helix_options::PITCH, "pitch", Double)?;
    let mut turns = slots.scalar(helix_options::TURNS, "revolutions", Double)?;
    let mut law = [None; LAW_SLOTS.len()];
    for ((after, what), stored) in LAW_SLOTS.into_iter().zip(&mut law) {
        *stored = slots.optional_scalar(after, what, Double)?;
    }
    let [angle, end_pitch, delta_pitch, start_radius, end_radius] =
        law.map(|value| value.unwrap_or(0.0));
    // Both together select the constant start pitch.
    let combined_pitch = end_pitch != 0.0 && delta_pitch != 0.0;
    if height == 0.0 {
        if let Some(axis_length) = axis_length_at(cluster, types, object, end, helix_options::AXIS)
        {
            height = axis_length;
            let (end_pitch, ratio) = if combined_pitch {
                (0.0, 0.0)
            } else {
                (end_pitch, delta_pitch)
            };
            if turns == 0.0 && pitch > 0.0 {
                turns = if end_pitch == 0.0 {
                    height / (pitch + ratio * height / 2.0)
                } else {
                    2.0 * height / (pitch + end_pitch)
                };
            } else if pitch == 0.0 && turns > 0.0 {
                pitch = if end_pitch == 0.0 {
                    height * (1.0 - ratio * turns / 2.0) / turns
                } else {
                    2.0 * height / turns - end_pitch
                };
            }
        }
    }
    if !(height > 0.0 && pitch > 0.0 && turns > 0.0) {
        return Err(HelixError::Unread(
            "the height, pitch or revolutions is not positive".to_owned(),
        ));
    }
    if !combined_pitch && delta_pitch * turns / 2.0 >= 1.0 {
        return Err(HelixError::InvalidPitch(
            "the DeltaPitch ratio times the revolution count divided by two must be less than one"
                .to_owned(),
        ));
    }
    if end_pitch == 0.0 && delta_pitch == 0.0 && (pitch * turns - height).abs() > EPS_LAW * height {
        return Err(HelixError::Unread(
            "the pitch times the revolutions is not the height".to_owned(),
        ));
    }
    let (axis, axis_source) = axis_at(cluster, types, object, end, helix_options::AXIS)?;
    let placement = frame(&axis, reversed, profile)?;
    let mut native_options = NativeOptions::new();
    let revolutions =
        FiniteReal::new(turns).ok_or_else(|| "the revolutions are not finite".to_owned())?;
    insert(
        &mut native_options,
        "revolutions",
        NativeOption::Real(Dimension::Literal(revolutions)),
    );
    for ((_, name), value) in LAW_SLOTS
        .into_iter()
        .zip(law)
        .chain([(OPTION_SELECTOR, mode.selector)])
    {
        if let Some(value) = value.and_then(FiniteReal::new) {
            insert(
                &mut native_options,
                name,
                NativeOption::Real(Dimension::Literal(value)),
            );
        }
    }
    let mut unread_thin_wall = Vec::new();
    if mode.thin_wall_present {
        for ((after, name), value) in THIN_WALL_SLOTS.into_iter().zip(mode.thin_wall) {
            if let Some(value) = value {
                let value = if after == helix_options::THIN_WALL_THICKNESS {
                    Length::new(value * MM_PER_M)
                        .map(|value| NativeOption::Length(Dimension::Literal(value)))
                } else {
                    FiniteReal::new(value)
                        .map(|value| NativeOption::Real(Dimension::Literal(value)))
                };
                if let Some(value) = value {
                    insert(&mut native_options, name, value);
                } else {
                    unread_thin_wall.push(name);
                }
            }
        }
    }
    let mut taper = taper(angle, start_radius, end_radius)?;
    let taper_side = match taper_side(cluster, types, object, end) {
        Ok(None) => TaperSide::Absent,
        Ok(Some(value)) => {
            insert(
                &mut native_options,
                "taper_side",
                NativeOption::Real(Dimension::Literal(value)),
            );
            let outward = is(value.get(), 5.0);
            if outward {
                taper = self::taper(-angle, start_radius, end_radius)?;
            }
            if outward || is(value.get(), 4.0) || taper.is_none() {
                TaperSide::Kept
            } else {
                TaperSide::Assumed
            }
        }
        Err(reason) => TaperSide::Unread(reason),
    };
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
        let increment = pitch_increment(pitch * MM_PER_M, delta_pitch, turns);
        if !increment.is_finite() {
            return Err(HelixError::InvalidPitch(
                "the DeltaPitch ratio produces a non-finite pitch increment".to_owned(),
            ));
        }
        HelixLaw::Native(
            NonBlankString::new(format!(
                "z(t) = {}*t + {increment}*t^2/2 + ({} - {})*t^2/(2*{}) mm; 0 <= t <= {}",
                pitch * MM_PER_M,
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
    let sweep = Box::new(HelicalSweep {
        native_options,
        ..HelicalSweep::new(
            HelicalSection::Profile(mode.section),
            Helix {
                hand: Some(Dimension::Literal(hand)),
                ..Helix::new(
                    Construction::<kinds::Frame> {
                        resolved: Some(placement),
                        ..Construction::default()
                    },
                    HelixShape::Helix {
                        law: Some(law),
                        taper,
                    },
                )
            },
            output(mode.cut),
        )
    });
    Ok(ReadHelix {
        sweep,
        axis_source,
        taper_side,
        hand_assumed,
        unread_thin_wall,
    })
}

enum TaperSide {
    Absent,
    Kept,
    Assumed,
    Unread(String),
}

/// The taper side (§6.5): the value of the `Double Value Object` the field
/// at 380 names. An absent field or identifier `0` names no object; a cut-off
/// field returns an error.
fn taper_side(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<Option<FiniteReal>, String> {
    let Some(value) = FeatureSlots::new(cluster, types, object, end).optional_scalar(
        helix_options::TAPER_SIDE,
        "taper side",
        Double,
    )?
    else {
        return Ok(None);
    };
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
    let taper = if start_radius.min(end_radius) >= 0.0 && start_radius.max(end_radius) > 0.0 {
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

fn insert(options: &mut NativeOptions, name: &str, value: NativeOption) {
    if let Some(key) = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name) {
        options.insert(key, value);
    }
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    axes: &mut AxisSources<'_, '_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    project_part_functions(
        cluster,
        types,
        listed,
        |function| matches!(function, HELIX_FUNCTION | HELIX_CUTOUT_FUNCTION),
        ir,
        losses,
        |feature, function, object, end, ir, losses| {
            let object_id = object.id;
            let id = &feature.id;
            let cut = function == HELIX_CUTOUT_FUNCTION;
            let slots = FeatureSlots::new(cluster, types, object, end);
            let thin_wall_present = has_thin_wall_list(object, end);
            let mut members_unread = false;
            let mut thin_wall = [None; THIN_WALL_SLOTS.len()];
            if thin_wall_present {
                for ((after, name), slot_val) in THIN_WALL_SLOTS.into_iter().zip(&mut thin_wall) {
                    match slots.optional_nonzero_scalar(after, name, Measure) {
                        Ok(value) => *slot_val = value,
                        Err(reason) => {
                            members_unread = true;
                            losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                            "the {name} of feature object {object_id:#x} does not read: {reason}"
                        )));
                        }
                    }
                }
            }
            let selector = {
                let (after, name) = OPTION_SELECTOR;
                match slots.optional_nonzero_scalar(after, name, Double) {
                    Ok(value) => value,
                    Err(reason) => {
                        members_unread = true;
                        losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                            "the {name} of feature object {object_id:#x} does not read: {reason}"
                        )));
                        None
                    }
                }
            };
            let read = slot(object, end, helix_options::PROFILE)
                .map_err(|_| "the profile is not a stated sketch".to_owned())
                .and_then(|profile_id| {
                    let sketch = crate::sketches::stated_sketch(ir, id, profile_id, "helix")?;
                    let section = crate::sketches::profiles_selection(
                        ir,
                        cluster,
                        types,
                        id,
                        &[profile_id],
                        false,
                        "helix",
                    )?;
                    Ok((profile_id, sketch, section))
                })
                .map_err(HelixError::Unread)
                .and_then(|(profile_id, sketch, section)| {
                    let profile = profile_of_selection(ir, &sketch, &section).ok_or_else(|| {
                        HelixError::Unread("the profile is not a stated sketch".to_owned())
                    })?;
                    helix(
                        cluster,
                        types,
                        object,
                        end,
                        &profile,
                        HelixMode {
                            cut,
                            thin_wall_present,
                            section,
                            selector,
                            thin_wall,
                        },
                    )
                    .map(|read| (read, profile_id, sketch))
                });
            let unread = |reason: &str| {
                format!(
                "the helix of feature object {object_id:#x} ({function}) does not read: {reason}; the \
                 feature stays unresolved"
            )
            };
            match read {
                Ok((read, profile_id, sketch)) => {
                    let ReadHelix {
                        mut sweep,
                        axis_source,
                        taper_side,
                        hand_assumed,
                        unread_thin_wall,
                    } = read;
                    let placement = &mut sweep.helix.placement;
                    if let Some(frame) = &placement.resolved {
                        let step = AxisStep {
                            object: object_id,
                            sketch: &sketch,
                            profile: Some(profile_id),
                            subject: Subject::ZAxis,
                        };
                        let axis = AxisValue {
                            origin: frame.origin,
                            direction: frame.z_axis,
                        };
                        placement.inputs = axes.inputs(ir, &step, axis_source, &axis, losses);
                    }
                    if cut {
                        losses.push(SolidEdgeLossCode::FeatureHelixCutoutAssumed.note(format!(
                        "feature object {object_id:#x}: the helical cutout uses the slots and axis-length height fallback of a helical protrusion with a cut boolean; unstated cutout options could differ"
                    )));
                    }
                    if hand_assumed {
                        losses.push(SolidEdgeLossCode::FeatureHelixHandAssumed.note(format!(
                        "feature object {object_id:#x}: helix hand value 1 is assumed to be left-handed by symmetry with value 2 (right-handed)"
                    )));
                    }
                    match taper_side {
                        TaperSide::Absent | TaperSide::Kept => {}
                        TaperSide::Assumed => {
                            losses.push(SolidEdgeLossCode::FeatureHelixTaperSideAssumed.note(format!(
                            "feature object {object_id:#x}: the helix taper applies without a side; the stored taper side remains the native option taper_side."
                        )));
                        }
                        TaperSide::Unread(reason) => {
                            members_unread = true;
                            losses.push(SolidEdgeLossCode::FeatureHelixTaperSideUnread.note(format!(
                            "the taper side of feature object {object_id:#x} ({function}) does not read: \
                             {reason}; the helix has no taper_side option"
                        )));
                        }
                    }
                    for name in unread_thin_wall {
                        members_unread = true;
                        losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                        "the {name} of feature object {object_id:#x} is not finite after unit conversion"
                    )));
                    }
                    if thin_wall_present && thin_wall.iter().any(Option::is_some) {
                        losses.push(SolidEdgeLossCode::FeatureHelixThinWallNative.note(format!(
                        "feature object {object_id:#x}: helix thin-wall enabled, end caps, remove-inside, thickness and side remain native; the helical sweep has no thin-wall fields."
                    )));
                    }
                    Ok((FeatureOperation::HelicalSweep(sweep), members_unread))
                }
                Err(HelixError::InvalidPitch(reason)) => {
                    Err((SolidEdgeLossCode::FeatureHelixPitchInvalid, unread(&reason)))
                }
                Err(HelixError::Unread(reason)) => {
                    Err((SolidEdgeLossCode::FeatureExtentUnread, unread(&reason)))
                }
                Err(HelixError::FromTo(reason)) => {
                    losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(unread(&reason)));
                    let mut operation = feature.definition.operation.clone();
                    if let Some(native_options) = operation.native_options_mut() {
                        state_limits(
                            cluster,
                            types,
                            object,
                            end,
                            function,
                            native_options,
                            losses,
                        );
                    }
                    Ok((operation, true))
                }
            }
        },
    );
}

/// States the two limit planes of a from-to helix as native options.
fn state_limits(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    function: &str,
    native_options: &mut NativeOptions,
    losses: &mut Vec<LossNote>,
) {
    for (after, name) in [
        (helix_options::FIRST_LIMIT, "first_limit"),
        (helix_options::SECOND_LIMIT, "second_limit"),
    ] {
        let Ok(target) = slot(object, end, after) else {
            continue;
        };
        let Ok((limit, "ReferencePlaneObject")) = named(cluster, types, target, name) else {
            continue;
        };
        insert(
            native_options,
            name,
            NativeOption::Integer(Dimension::Literal(i64::from(target))),
        );
        if after != helix_options::FIRST_LIMIT {
            continue;
        }
        match first_limit_offset(&limit) {
            Ok(offset) => insert(
                native_options,
                "first_limit_offset",
                NativeOption::Length(Dimension::Literal(offset)),
            ),
            Err(reason) => losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                "the first limit plane of feature object {:#x} ({function}) does not read: \
                 {reason}",
                object.id
            ))),
        }
    }
}

#[cfg(test)]
mod tests;
