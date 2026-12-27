// SPDX-License-Identifier: Apache-2.0
//! Lower sweeps, lofts and coils.

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Law, RadialDimension};
use cadmpeg_ir::design::ops::swept::{
    HelicalSection, HelicalSweep, HelixLaw, HelixShape, HelixStart, Loft, LoftShape, ScalingLaw,
    SectionForm, SectionPlacement, SectionShape, Sweep, SweepOrientation, SweepSection, Twist,
};
use cadmpeg_ir::design::options::{BodyForm, Hand, ProfileRef, SolidOutput};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{Angle, FiniteReal, PositiveLength, PositiveReal};
use cadmpeg_ir::units::reference::ReferenceRule;
use serde_json::Value;

use super::expr::dimension;
use super::lower::{Lineage, LoweredFeature};
use super::planes::fixed;

/// The largest turn, in radians, of a start direction that is that of the coil.
const UNTURNED_START_RAD: f64 = 1.0e-12;

fn refuse(reason: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft {reason}"))
}

fn record(
    lineage: &Lineage,
    item: &LoweredFeature,
    kind: &str,
    output: &SolidOutput,
) -> Result<Value, CodecError> {
    if !matches!(output.body, None | Some(BodyForm::Solid)) {
        return Err(refuse("sweeps make solids alone"));
    }
    let name = item.feature.name.as_deref().unwrap_or(kind);
    let operation = super::extrude::operation(output.boolean.as_ref())?;
    let mut record = json!({"id": item.id, "name": name, "suppressed": item.suppressed,
        "type": kind, "operation": operation});
    super::extrude::set_targets(&mut record, lineage, output.boolean.as_ref())?;
    Ok(record)
}

fn set_profile(
    record: &mut Value,
    ir: &CadIr,
    lineage: &Lineage,
    profile: &ProfileRef,
) -> Result<(), CodecError> {
    let (_, sketch, profiles) = super::extrude::profile(ir, lineage, profile, None)?;
    record["sketch"] = json!(sketch);
    record["profiles"] = profiles;
    Ok(())
}

pub(super) fn sweep(
    ir: &CadIr,
    lineage: &Lineage,
    item: &LoweredFeature,
    sweep: &Sweep,
) -> Result<Value, CodecError> {
    let SweepSection::Profile(profile) = &sweep.section else {
        return Err(refuse("sweep has a generated section"));
    };
    if !sweep.guides.is_empty()
        || sweep.extent.is_some()
        || sweep.placement.is_some()
        || sweep.limits.start.is_some()
        || sweep.limits.end.is_some()
        || sweep.transition.is_some()
        || !sweep.native_options.is_empty()
    {
        return Err(refuse("sweep has unsupported options"));
    }
    let mut record = record(lineage, item, "sweep", &sweep.output)?;
    set_profile(&mut record, ir, lineage, profile)?;
    let (sketch, path) = super::body_ops::path_curves(ir, lineage, &sweep.path)?;
    record["path_sketch"] = json!(sketch);
    record["path"] = json!(path);
    match &sweep.controls.orientation {
        None | Some(SweepOrientation::FollowPath) => {}
        Some(SweepOrientation::Fixed) => record["orientation"] = json!("parallel"),
        _ => return Err(refuse("sweep has an unsupported orientation")),
    }
    match &sweep.controls.twist {
        None => {}
        Some(Twist::Angle(angle)) => {
            let angle = dimension(Some(angle), &lineage.parameters, Angle::get, " rad")?;
            record["twist"] = json!(angle);
        }
        Some(_) => return Err(refuse("sweep has an unsupported twist")),
    }
    match &sweep.controls.scaling {
        None => {}
        Some(ScalingLaw::Law(Law::Linear {
            start: Some(Dimension::Literal(start)),
            end: Some(end),
        })) if start.get() == 1.0 => {
            let end = dimension(Some(end), &lineage.parameters, FiniteReal::get, "")?;
            record["scale"] = json!(end);
        }
        Some(_) => return Err(refuse("sweep has an unsupported scaling")),
    }
    Ok(record)
}

pub(super) fn loft(
    ir: &CadIr,
    lineage: &Lineage,
    item: &LoweredFeature,
    loft: &Loft,
) -> Result<Value, CodecError> {
    let flag = |value: &Option<Dimension<bool>>| match value {
        None => Ok(false),
        Some(Dimension::Literal(value)) => Ok(*value),
        Some(_) => Err(refuse("loft has a bound option")),
    };
    let LoftShape { ruled, closed, .. } = &loft.shape;
    let plain = LoftShape {
        style: None,
        max_degree: None,
        rebuild: None,
        ruled: ruled.clone(),
        closed: closed.clone(),
        relimit: None,
        merge_tangent_faces: None,
        smoothing: None,
        section_law: None,
    };
    if loft.shape != plain
        || loft.start.is_some()
        || loft.end.is_some()
        || !loft.cross.is_empty()
        || loft.spine.is_some()
        || loft.correspondence.is_some()
        || !loft.native_options.is_empty()
    {
        return Err(refuse("loft has unsupported options"));
    }
    let mut record = record(lineage, item, "loft", &loft.output)?;
    record["ruled"] = json!(flag(ruled)?);
    record["closed"] = json!(flag(closed)?);
    let sections = loft.sections.iter().map(|section| {
        let SectionForm::Profile(profile) = &section.form else {
            return Err(refuse("loft has a placed section"));
        };
        if section.seam.is_some()
            || section.condition.is_some()
            || section.trim_support.is_some()
            || section.spine_point.is_some()
            || flag(&section.flip)?
        {
            return Err(refuse("loft has a section with unsupported options"));
        }
        let mut record = json!({});
        set_profile(&mut record, ir, lineage, profile)?;
        Ok(record)
    });
    record["sections"] = json!(sections.collect::<Result<Vec<_>, _>>()?);
    let rails = loft.guides.iter().map(|guide| {
        if guide.tangency.is_some() || guide.influence.is_some() {
            return Err(refuse("loft has a guide with unsupported options"));
        }
        let (sketch, curves) = super::body_ops::path_curves(ir, lineage, &guide.path)?;
        Ok(json!({"sketch": sketch, "curves": curves}))
    });
    let rails = rails.collect::<Result<Vec<_>, _>>()?;
    if !rails.is_empty() {
        record["rails"] = json!(rails);
    }
    Ok(record)
}

pub(super) fn coil(
    lineage: &Lineage,
    item: &LoweredFeature,
    sweep: &HelicalSweep,
) -> Result<Value, CodecError> {
    let length = |value| dimension(value, &lineage.parameters, PositiveLength::get, " mm");
    let HelicalSection::Generated { shape, placement } = &sweep.section else {
        return Err(refuse("coil has a sketched section"));
    };
    let (section, size) = match shape {
        SectionShape::Circle {
            diameter,
            inner_diameter: None,
        } => ("circular", diameter),
        SectionShape::Square { size } => ("square", size),
        _ => return Err(refuse("coil has an unsupported section")),
    };
    let helix = &sweep.helix;
    if !sweep.native_options.is_empty() || !fixed(&helix.placement) {
        return Err(refuse("coil has unsupported options"));
    }
    let frame = helix.placement.resolved.as_ref();
    let frame = frame.ok_or_else(|| refuse("coil has no resolved axis"))?;
    let Some(HelixStart::Radius {
        radius: Some(radius),
        angle,
    }) = &helix.start
    else {
        return Err(refuse("coil has no stated radius"));
    };
    let diameter = match radius {
        RadialDimension::Diameter(diameter) => length(Some(diameter))?,
        RadialDimension::Radius(radius) => format!("2 * ({})", length(Some(radius))?),
    };
    let real = |value| dimension(value, &lineage.parameters, PositiveReal::get, "");
    let HelixShape::Helix {
        law: Some(law),
        taper: None,
    } = &helix.shape
    else {
        return Err(refuse("coil has a taper or no stated law"));
    };
    let (pitch, turns) = match law {
        HelixLaw::PitchTurns { pitch, turns } => (length(pitch.as_ref())?, real(turns.as_ref())?),
        HelixLaw::PitchHeight { pitch, height } => {
            let pitch = length(pitch.as_ref())?;
            let turns = format!("({}) / ({pitch})", length(height.as_ref())?);
            (pitch, turns)
        }
        HelixLaw::HeightTurns { height, turns } => {
            let turns = real(turns.as_ref())?;
            (format!("({}) / ({turns})", length(height.as_ref())?), turns)
        }
        HelixLaw::Native(_) => return Err(refuse("coil has an unread law")),
    };
    let clockwise = match &helix.hand {
        Some(Dimension::Literal(Hand::Right)) => false,
        Some(Dimension::Literal(Hand::Left)) => true,
        Some(_) => return Err(refuse("coil has a bound hand")),
        None => return Err(refuse("coil has no stated hand")),
    };
    let axis = Vector3::from(frame.z_axis);
    let unturned = Vector3::from(ReferenceRule::SOLIDCRAFT_COIL.direction(frame.z_axis));
    let x_axis = Vector3::from(frame.x_axis);
    let turned = axis
        .dot(unturned.cross(x_axis))
        .portable_atan2(unturned.dot(x_axis));
    let start = match angle {
        Some(angle) => Some(dimension(
            Some(angle),
            &lineage.parameters,
            Angle::get,
            " rad",
        )?),
        None => None,
    };
    let start = match start {
        start if turned.abs() <= UNTURNED_START_RAD => start,
        Some(start) => Some(format!("({start}) + {turned} rad")),
        None => Some(format!("{turned} rad")),
    };
    let origin = frame.origin.get();
    let mut record = record(lineage, item, "coil", &sweep.output)?;
    record["axis"] = json!([axis.x, axis.y, axis.z]);
    record["base"] = json!([origin.x, origin.y, origin.z]);
    record["diameter"] = json!(diameter);
    record["pitch"] = json!(pitch);
    record["turns"] = json!(turns);
    record["section"] = json!(section);
    record["section_size"] = json!(length(size.as_ref())?);
    record["position"] = json!(match placement {
        Some(SectionPlacement::Center) => 0,
        Some(SectionPlacement::Inside) => -1,
        Some(SectionPlacement::Outside) => 1,
        None => return Err(refuse("coil has no stated section placement")),
    });
    record["clockwise"] = json!(clockwise);
    if let Some(start) = start {
        record["start_angle"] = json!(start);
    }
    Ok(record)
}
