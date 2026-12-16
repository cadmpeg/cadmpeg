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
    axis_at, double_slot, is, output, profile_of, profile_selection, Profile, KIND_FINITE,
    MM_PER_M, PART_CLASS,
};
use crate::features::{feature_id, function_span, Kind, Listed};
use crate::layout::helix_options;
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};

/// The function of a helical protrusion.
const HELIX_FUNCTION: &str = "JMHelixProtrusionFunction";

/// The additional stored options (§6.5).
const UNSETTLED_AFTER_NAME: [usize; 6] = [
    helix_options::TAPER_ANGLE,
    helix_options::END_PITCH,
    helix_options::PITCH_INCREMENT,
    helix_options::START_RADIUS,
    helix_options::END_RADIUS,
    helix_options::OPTION_SELECTOR,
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
) -> Result<FeatureOperation, String> {
    let kind = double_slot(
        cluster,
        types,
        object,
        end,
        helix_options::EXTENT_KIND,
        "extent kind",
    )?;
    if !is(kind, KIND_FINITE) {
        return Err(format!("the extent kind {kind} of a helix is not 13"));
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
        return Err(format!("the start-end value {from} is not 29 or 30"));
    };
    let hand = double_slot(cluster, types, object, end, helix_options::HAND, "hand")?;
    let hand = if is(hand, HAND_RIGHT) {
        Hand::Right
    } else if is(hand, HAND_LEFT) {
        Hand::Left
    } else {
        return Err(format!("the hand value {hand} is not 1 or 2"));
    };
    let height = double_slot(cluster, types, object, end, helix_options::HEIGHT, "height")?;
    let pitch = double_slot(cluster, types, object, end, helix_options::PITCH, "pitch")?;
    let turns = double_slot(
        cluster,
        types,
        object,
        end,
        helix_options::TURNS,
        "revolutions",
    )?;
    if !(height > 0.0 && pitch > 0.0 && turns > 0.0) {
        return Err("the height, pitch or revolutions is not positive".to_owned());
    }
    if (pitch * turns - height).abs() > EPS_LAW * height {
        return Err("the pitch times the revolutions is not the height".to_owned());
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
    for after in UNSETTLED_AFTER_NAME {
        // A slot that holds no number states nothing.
        if let Ok(value) = double_slot(cluster, types, object, end, after, "unsettled slot") {
            if let Some(value) = FiniteReal::new(value) {
                insert(
                    &mut native_options,
                    &format!("slot_{after}"),
                    NativeOption::Real(Dimension::Literal(value)),
                );
            }
        }
    }
    let angle = double_slot(cluster, types, object, end, 352, "taper angle").unwrap_or(0.0);
    let start_radius = double_slot(cluster, types, object, end, 464, "start radius").unwrap_or(0.0);
    let end_radius = double_slot(cluster, types, object, end, 492, "end radius").unwrap_or(0.0);
    let taper = taper(angle, start_radius, end_radius)?;
    Ok(FeatureOperation::HelicalSweep(Box::new(HelicalSweep {
        section: HelicalSection::Profile(profile_selection(&profile.id)?),
        helix: Helix {
            placement: Construction::<kinds::Frame> {
                resolved: Some(placement),
                ..construction::empty()
            },
            start: None,
            shape: HelixShape::Helix {
                law: Some(HelixLaw::PitchHeight {
                    pitch: Some(positive_length(pitch, "pitch")?),
                    height: Some(positive_length(height, "height")?),
                }),
                taper,
            },
            hand: Some(Dimension::Literal(hand)),
        },
        output: output(false),
        native_options,
        source_settings: BTreeMap::new(),
    })))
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
        let read = match profile_of(ir, &id) {
            Some(profile) => helix(cluster, types, &object, end, &profile),
            None => Err("the profile is not a stated sketch".to_owned()),
        };
        match read {
            Ok(operation) => {
                let variable_pitch = [408, 436].into_iter().any(|after| {
                    double_slot(cluster, types, &object, end, after, "pitch option")
                        .is_ok_and(|value| value != 0.0)
                });
                if variable_pitch {
                    losses.push(SolidEdgeLossCode::FeatureHelixPitchAssumed.note(
                        "The helix uses the stored nominal pitch and height; the end pitch and pitch increment remain native options.",
                    ));
                }
                if let Some(feature) = ir.design.features.iter_mut().find(|f| f.id == id) {
                    feature.definition.operation = operation;
                }
            }
            Err(reason) => losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                "the helix of feature object {:#x} ({function}) does not read: {reason}; the \
                 feature stays unresolved",
                entry.object
            ))),
        }
    }
}

#[cfg(test)]
mod tests;
