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

use crate::extents::{
    axis_at, axis_length_at, double_slot, is, measure_slot, named, optional_double_slot, output,
    profile_of_selection, real_at, slot, Profile, KIND_FINITE, MM_PER_M,
};
use crate::features::{feature_id, feature_indices, part_functions, Listed};
use crate::layout::{helix_options, sweep_list_header};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::{HELIX_CUTOUT_FUNCTION, HELIX_FUNCTION};
use cadmpeg_core::decode::View;

fn pitch_increment(pitch: f64, ratio: f64, turns: f64) -> f64 {
    pitch * ratio / (1.0 - ratio * turns / 2.0)
}

/// Byte offset relative to the end of the function name for the thin-wall
/// list header (`0x8000_0010, 5, 0x8000_0000`) (§6.5).
const THIN_WALL_HEADER: usize = 624;

/// Whether the feature stores the 5-entry thin-wall list at `THIN_WALL_HEADER`.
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

struct HelixMode {
    cut: bool,
    thin_wall_present: bool,
    section: cadmpeg_ir::design::selection::OrderedSelection,
    selector: Option<f64>,
    thin_wall: [Option<f64>; THIN_WALL_SLOTS.len()],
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
) -> Result<(FeatureOperation, TaperSide, bool, Vec<&'static str>), HelixError> {
    let kind = double_slot(
        cluster,
        types,
        object,
        end,
        helix_options::EXTENT_KIND,
        "extent kind",
    )?;
    if is(kind, 15.0) {
        return Err(HelixError::FromTo("From/To limits remain native: the reverse-side parallel plane sets the extent; turns follow the extent at the stored pitch. The normal-side plane gives no body".to_owned()));
    }
    if !is(kind, KIND_FINITE) {
        return Err(HelixError::Unread(format!(
            "the extent kind {kind} of a helix is not 13"
        )));
    }
    let from = double_slot(
        cluster,
        types,
        object,
        end,
        helix_options::START_END,
        "start end",
    )?;
    let reversed = if is(from, FROM_START) {
        false
    } else if is(from, FROM_END) {
        true
    } else {
        return Err(HelixError::Unread(format!(
            "the start-end value {from} is not 29 or 30"
        )));
    };
    let hand = double_slot(cluster, types, object, end, helix_options::HAND, "hand")?;
    let (hand, hand_assumed) = if is(hand, HAND_RIGHT) {
        (Hand::Right, false)
    } else if is(hand, HAND_LEFT) {
        (Hand::Left, true)
    } else {
        return Err(HelixError::Unread(format!(
            "the hand value {hand} is not 1 or 2"
        )));
    };
    let mut height = double_slot(cluster, types, object, end, helix_options::HEIGHT, "height")?;
    let mut pitch = double_slot(cluster, types, object, end, helix_options::PITCH, "pitch")?;
    let mut turns = double_slot(
        cluster,
        types,
        object,
        end,
        helix_options::TURNS,
        "revolutions",
    )?;
    if height == 0.0 {
        if let Some(axis_length) = axis_length_at(cluster, types, object, end, helix_options::AXIS)
        {
            height = axis_length;
            if turns == 0.0 && pitch > 0.0 {
                turns = height / pitch;
            } else if pitch == 0.0 && turns > 0.0 {
                pitch = height / turns;
            }
        }
    }
    if !(height > 0.0 && pitch > 0.0 && turns > 0.0) {
        return Err(HelixError::Unread(
            "the height, pitch or revolutions is not positive".to_owned(),
        ));
    }
    let mut law = [None; LAW_SLOTS.len()];
    for ((after, what), stored) in LAW_SLOTS.into_iter().zip(&mut law) {
        *stored = optional_double_slot(cluster, types, object, end, after, what)?;
    }
    let [angle, end_pitch, delta_pitch, start_radius, end_radius] =
        law.map(|value| value.unwrap_or(0.0));
    if delta_pitch * turns / 2.0 >= 1.0 {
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
    let axis = axis_at(cluster, types, object, end, helix_options::AXIS)?;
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
            if start_radius > 0.0
                && end_radius > 0.0
                && (is(value.get(), 4.0) || is(value.get(), 5.0))
            {
                TaperSide::Kept
            } else if is(value.get(), 5.0) {
                taper = if angle == 0.0 {
                    None
                } else {
                    Some(HelixTaper::Angle(Dimension::Literal(
                        Angle::new(angle)
                            .ok_or_else(|| "the taper angle is not finite".to_owned())?,
                    )))
                };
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
    let operation = FeatureOperation::HelicalSweep(Box::new(HelicalSweep {
        section: HelicalSection::Profile(mode.section),
        helix: Helix {
            placement: Construction::<kinds::Frame> {
                resolved: Some(placement),
                ..Construction::default()
            },
            start: None,
            shape: HelixShape::Helix {
                law: Some(law),
                taper,
            },
            hand: Some(Dimension::Literal(hand)),
        },
        output: output(mode.cut),
        native_options,
        source_settings: BTreeMap::new(),
    }));
    Ok((operation, taper_side, hand_assumed, unread_thin_wall))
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
    let after = helix_options::TAPER_SIDE;
    let id = slot(object, end, after)?;
    if id == 0 {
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
    let feature_indices = feature_indices(&ir.design.features);
    let mut owner_sketches = BTreeMap::new();
    for sketch in &ir.design.sketches {
        owner_sketches
            .entry(sketch.owner.clone())
            .or_insert_with(|| sketch.id.clone());
    }
    for (object_id, function, object, end) in part_functions(cluster, types, listed, |function| {
        matches!(function, HELIX_FUNCTION | HELIX_CUTOUT_FUNCTION)
    }) {
        let id = feature_id(object_id);
        let cut = function == HELIX_CUTOUT_FUNCTION;
        let thin_wall_present = has_thin_wall_list(&object, end);
        let mut members_unread = false;
        let mut thin_wall = [None; THIN_WALL_SLOTS.len()];
        if thin_wall_present {
            for ((after, name), slot_val) in THIN_WALL_SLOTS.into_iter().zip(&mut thin_wall) {
                match slot(&object, end, after) {
                    Ok(0) => {}
                    Ok(_) => match measure_slot(cluster, types, &object, end, after, name) {
                        Ok(value) => *slot_val = Some(value),
                        Err(reason) => {
                            members_unread = true;
                            losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                                "the {name} of feature object {object_id:#x} does not read: {reason}"
                            )));
                        }
                    },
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
            match slot(&object, end, after) {
                Ok(0) => None,
                Ok(_) => match double_slot(cluster, types, &object, end, after, name) {
                    Ok(value) => Some(value),
                    Err(reason) => {
                        members_unread = true;
                        losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                            "the {name} of feature object {object_id:#x} does not read: {reason}"
                        )));
                        None
                    }
                },
                Err(reason) => {
                    members_unread = true;
                    losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                        "the {name} of feature object {object_id:#x} does not read: {reason}"
                    )));
                    None
                }
            }
        };
        let stored_profile = slot(&object, end, helix_options::PROFILE).ok();
        let sketch = stored_profile
            .and_then(|profile| crate::sketches::stated_sketch(ir, &id, profile, "helix").ok())
            .or_else(|| owner_sketches.get(&id).cloned());
        let read = match sketch {
            Some(sketch) => {
                let section = match stored_profile {
                    Some(profile_id) => crate::sketches::profiles_selection(
                        ir,
                        cluster,
                        types,
                        &id,
                        &[profile_id],
                        false,
                        "helix",
                    ),
                    None => crate::extents::profile_selection(&sketch),
                };
                section.map_err(HelixError::Unread).and_then(|section| {
                    let profile = profile_of_selection(ir, &sketch, &section).ok_or_else(|| {
                        HelixError::Unread("the profile is not a stated sketch".to_owned())
                    })?;
                    helix(
                        cluster,
                        types,
                        &object,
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
                })
            }
            None => Err(HelixError::Unread(
                "the profile is not a stated sketch".to_owned(),
            )),
        };
        let is_from_to = matches!(read, Err(HelixError::FromTo(_)));
        match read {
            Ok((operation, taper_side, hand_assumed, unread_thin_wall)) => {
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
                if let Some(feature) = feature_indices
                    .get(&id)
                    .and_then(|&i| ir.design.features.get_mut(i))
                {
                    feature.definition.operation = operation;
                    if members_unread {
                        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                    }
                }
            }
            Err(err) => {
                let (code, reason) = match err {
                    HelixError::InvalidPitch(reason) => {
                        (SolidEdgeLossCode::FeatureHelixPitchInvalid, reason)
                    }
                    HelixError::Unread(reason) | HelixError::FromTo(reason) => {
                        (SolidEdgeLossCode::FeatureExtentUnread, reason)
                    }
                };
                losses.push(code.note(format!(
                    "the helix of feature object {object_id:#x} ({function}) does not read: {reason}; the \
                 feature stays unresolved"
                )));
            }
        }
        if is_from_to {
            if let Some(feature) = feature_indices
                .get(&id)
                .and_then(|&i| ir.design.features.get_mut(i))
            {
                let native_options = match &mut feature.definition.operation {
                    FeatureOperation::Native { native_options, .. }
                    | FeatureOperation::Unresolved { native_options, .. } => native_options,
                    FeatureOperation::HelicalSweep(sweep) => &mut sweep.native_options,
                    _ => continue,
                };
                for (after, name) in [
                    (helix_options::FIRST_LIMIT, "first_limit"),
                    (helix_options::SECOND_LIMIT, "second_limit"),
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
                    if after != helix_options::FIRST_LIMIT {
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
                                "the first limit plane of feature object {object_id:#x} ({function}) \
                                 does not read: {reason}"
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
