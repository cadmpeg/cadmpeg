// SPDX-License-Identifier: Apache-2.0
//! Datum, curve, helix, and wrap projection.

use crate::records::{
    Feature, CONSTRUCTED_MID_PLANE_U_AXIS_SOURCE, REFERENCE_PLANE_U_AXIS_SOURCE_PROPERTY,
};
use crate::resolved_features::datums::{
    Datums, Offset, OffsetReference, PlaneFace, PlaneFaceIdentity,
};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::{nonblank_const, nonblank_literal, CodecError};
use cadmpeg_ir::features::datums::DatumPlaneReference;
use cadmpeg_ir::features::geometry::{
    FeatureCoordinateFrame, FeatureDatumPlaneFrame, FeatureDirection3, FeatureSupportPlaneFrame,
    FeatureUnitPlaneFrame, FinitePoint3,
};
use cadmpeg_ir::features::profiles::{PathRef, PlanarProfileRef};
use cadmpeg_ir::features::selections::FaceSelection;
use cadmpeg_ir::features::surface_inputs::{
    CurveProjectionDirection, CurveProjectionDirectionState, WrapMode,
};
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::Angle;
use std::collections::{BTreeMap, HashMap};

use super::neutral_feature_id;
use crate::history::literals::{
    parse_angle_rad, parse_bool, parse_dimension_length_mm, parse_length_mm, parse_point3_mm,
    parse_positive_length_mm, parse_valid_direction,
};

/// Copy what the object of the datum of `feature` stores into the source
/// properties of its v10 feature.
pub(super) fn copy_datum(
    feature: &Feature,
    datums: &Datums,
    properties: &mut BTreeMap<NonBlankString, String>,
) {
    let mut set = |name: NonBlankString, value: String| {
        properties.insert(name, value);
    };
    let point = |point: Point3| format!("{}mm,{}mm,{}mm", point.x, point.y, point.z);
    let vector = |vector: Vector3| format!("{},{},{}", vector.x, vector.y, vector.z);
    if let Some(plane) = datums.planes.get(&feature.id) {
        if let Some((origin, normal, u_axis)) = plane.frame {
            set(nonblank_literal!("Origin"), point(origin));
            set(nonblank_literal!("Normal"), vector(normal));
            set(nonblank_literal!("UAxis"), vector(u_axis));
        }
        if plane.constructed {
            set(
                nonblank_const!(REFERENCE_PLANE_U_AXIS_SOURCE_PROPERTY),
                CONSTRUCTED_MID_PLANE_U_AXIS_SOURCE.to_owned(),
            );
        }
        if let Some((origin, normal, u_axis)) = plane.support {
            set(nonblank_literal!("ReferenceFaceOrigin"), point(origin));
            set(nonblank_literal!("ReferenceFaceNormal"), vector(normal));
            set(nonblank_literal!("ReferenceFaceUAxis"), vector(u_axis));
        }
        if let Some(face) = &plane.face {
            set(nonblank_literal!("ReferenceFaceNative"), native_face(face));
        }
        if let Some(owner) = &plane.face_owner {
            set(nonblank_literal!("ReferenceFaceFeature"), owner.clone());
        }
    }
    if let Some(axis) = datums.axes.get(&feature.id) {
        if let Some((origin, direction)) = axis.line {
            set(nonblank_literal!("Origin"), point(origin));
            set(nonblank_literal!("Direction"), vector(direction));
        }
        if let Some([first, second]) = axis.planes {
            set(nonblank_literal!("Planes"), format!("{first},{second}"));
        }
    }
}

/// The v10 key of the face that a reference plane names.
fn native_face(face: &PlaneFace) -> String {
    match &face.identity {
        PlaneFaceIdentity::Alias { identity, owner } => format!(
            "sldprt:feature-input:legacy-face-alias#{}:{}:{identity}:{owner}",
            face.lane, face.at
        ),
        PlaneFaceIdentity::Components(ids) => {
            let mut native = format!(
                "sldprt:feature-input:surface-component-ids#{}:{}:",
                face.lane, face.at
            );
            for (position, id) in ids.iter().enumerate() {
                if position > 0 {
                    native.push(',');
                }
                native.push_str(&id.to_string());
            }
            native
        }
    }
}

pub(super) fn project_datum_plane(feature: &Feature, datums: &Datums) -> Option<FeatureDefinition> {
    let (origin, normal, u_axis) = datums.planes.get(&feature.id)?.frame?;
    Some(FeatureDefinition::Operation(FeatureOperation::DatumPlane {
        frame: FeatureDatumPlaneFrame::new(origin, normal, u_axis)?,
    }))
}

pub(super) fn project_offset_plane(offset: &Offset) -> Result<FeatureDefinition, CodecError> {
    let reference = match &offset.reference {
        Some(OffsetReference::Plane(plane)) => Some(DatumPlaneReference::Feature {
            feature: neutral_feature_id(plane)?,
        }),
        Some(OffsetReference::Support((origin, normal, u_axis))) => {
            FeatureSupportPlaneFrame::new(*origin, *normal, *u_axis)
                .map(|frame| DatumPlaneReference::ResolvedPlane { frame })
        }
        Some(OffsetReference::Face(face)) => Some(DatumPlaneReference::Face {
            face: FaceSelection::Native(native_face(face)),
        }),
        None => None,
    };
    Ok(FeatureDefinition::Operation(
        FeatureOperation::DatumOffsetPlane {
            reference,
            distance: offset.distance,
        },
    ))
}

pub(super) fn project_datum_axis(feature: &Feature, datums: &Datums) -> Option<FeatureDefinition> {
    let (origin, direction) = datums.axes.get(&feature.id)?.line?;
    Some(FeatureDefinition::Operation(FeatureOperation::datum_axis(
        FinitePoint3::new(origin)?,
        FeatureDirection3::new(direction)?,
    )))
}

pub(super) fn project_datum_point(feature: &Feature, datums: &Datums) -> Option<FeatureDefinition> {
    Some(FeatureDefinition::Operation(FeatureOperation::DatumPoint {
        position: FinitePoint3::new(*datums.points.get(&feature.id)?)?,
        construction: None,
    }))
}

pub(super) fn project_datum_coordinate_system(
    feature: &Feature,
    datums: &Datums,
) -> Option<FeatureDefinition> {
    let &(origin, x_axis, y_axis, z_axis) = datums.frames.get(&feature.id)?;
    Some(FeatureDefinition::Operation(
        FeatureOperation::DatumCoordinateSystem {
            frame: FeatureCoordinateFrame::from_parts(
                FeatureUnitPlaneFrame::from_parts(
                    FinitePoint3::new(origin)?,
                    cadmpeg_ir::units::UnitVector3::new(x_axis)?,
                    cadmpeg_ir::units::UnitVector3::new(y_axis)?,
                )?,
                cadmpeg_ir::units::UnitVector3::new(z_axis)?,
            )?,
        },
    ))
}

pub(super) fn project_equation_curve(feature: &Feature) -> Option<FeatureDefinition> {
    let (parameter, x_expression, y_expression, z_expression, start, end) = (|| {
        Some((
            feature.properties.get("Parameter")?.trim(),
            feature.properties.get("XEquation")?.trim(),
            feature.properties.get("YEquation")?.trim(),
            feature.properties.get("ZEquation")?.trim(),
            feature
                .properties
                .get("Start")?
                .trim()
                .parse::<f64>()
                .ok()?,
            feature.properties.get("End")?.trim().parse::<f64>().ok()?,
        ))
    })()?;
    cadmpeg_ir::features::geometry::FeatureEquationCurve::new(
        parameter.to_owned(),
        x_expression.to_owned(),
        y_expression.to_owned(),
        z_expression.to_owned(),
        start,
        end,
    )
    .map(|curve| FeatureDefinition::Operation(FeatureOperation::EquationCurve { curve }))
}

pub(super) fn project_projected_curve(
    feature: &Feature,
    native_by_source: &HashMap<String, &str>,
) -> Option<FeatureDefinition> {
    let (source, target_faces, direction, bidirectional) = (|| {
        let source = feature.properties.get("Source")?;
        let source = native_by_source
            .get(source.as_str())
            .copied()
            .unwrap_or(source);
        let direction = match feature.properties.get("Direction") {
            Some(value) => CurveProjectionDirection::Vector(parse_valid_direction(value)?),
            None => CurveProjectionDirection::State(CurveProjectionDirectionState::TargetNormal),
        };
        Some((
            source,
            feature.properties.get("TargetFaces")?,
            direction,
            feature
                .properties
                .get("Bidirectional")
                .and_then(|value| parse_bool(value))
                .unwrap_or(false),
        ))
    })()?;
    Some(FeatureDefinition::Operation(
        FeatureOperation::ProjectedCurve {
            source: PathRef::Native(source.to_owned()),
            target_faces: FaceSelection::Native(target_faces.to_owned()),
            direction,
            bidirectional: Some(bidirectional),
        },
    ))
}

pub(super) fn project_composite_curve(
    feature: &Feature,
    native_by_source: &HashMap<String, &str>,
) -> Option<FeatureDefinition> {
    let segment_text = feature.properties.get("Segments")?;
    let mut segments = Vec::new();
    for source in segment_text
        .split(';')
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let source = native_by_source.get(source).copied().unwrap_or(source);
        let segment = PathRef::Native(source.to_owned());
        segments.push(segment);
    }
    if segments.is_empty() {
        return None;
    }
    let closed = feature
        .properties
        .get("Closed")
        .map_or(Some(false), |value| parse_bool(value))?;
    segments.try_into().ok().map(|segments| {
        FeatureDefinition::Operation(FeatureOperation::CompositeCurve { segments, closed })
    })
}

pub(super) fn project_helix(feature: &Feature) -> Option<FeatureDefinition> {
    let axis_origin = parse_point3_mm(feature.properties.get("AxisOrigin")?)?;
    let axis_direction = parse_valid_direction(feature.properties.get("AxisDirection")?)?;
    let radius = parse_positive_length_mm(feature.parameters.get("Radius")?)?;
    let pitch = parse_length_mm(feature.parameters.get("Pitch")?)?;
    let revolutions = feature
        .parameters
        .get("Revolutions")?
        .trim()
        .parse::<f64>()
        .ok()
        .and_then(cadmpeg_ir::scalar::PositiveReal::new)?;
    let clockwise = feature
        .properties
        .get("Clockwise")
        .and_then(|value| parse_bool(value))
        .unwrap_or(false);
    let start_angle = match feature.parameters.get("StartAngle") {
        Some(value) => parse_angle_rad(value)?,
        None => Angle::ZERO,
    };
    Some(FeatureDefinition::Operation(FeatureOperation::Helix {
        axis_origin,
        axis_direction,
        radius,
        shape: cadmpeg_ir::features::sweeps::HelixShape::Cylindrical {
            pitch: cadmpeg_ir::scalar::NonZeroLength::try_from(pitch).ok()?,
        },
        revolutions,
        start_angle,
        clockwise,
        segment_turns: None,
        construction_style: None,
    }))
}

pub(super) fn project_native_axis_helix(feature: &Feature) -> Option<FeatureDefinition> {
    let (axial_rise, pitch, revolutions, start_angle, clockwise) = (|| {
        let axial_rise = parse_dimension_length_mm(feature.parameters.get("D3")?)?;
        let pitch = parse_dimension_length_mm(feature.parameters.get("D4")?)?;
        let revolutions = feature
            .parameters
            .get("D5")?
            .trim()
            .parse::<f64>()
            .ok()
            .and_then(cadmpeg_ir::scalar::PositiveReal::new)?;
        let start_angle = parse_angle_rad(feature.parameters.get("D7")?)?;
        let clockwise = feature
            .properties
            .get("Clockwise")
            .and_then(|value| parse_bool(value))
            .unwrap_or(false);
        Some((axial_rise, pitch, revolutions, start_angle, clockwise))
    })()?;
    let axis_native_ref = cadmpeg_core::text::NonBlankString::new(feature.id.clone());
    axis_native_ref.map(|axis_native_ref| {
        FeatureDefinition::Operation(FeatureOperation::HelixNativeAxis {
            axis_native_ref,
            axial_rise,
            pitch,
            revolutions,
            start_angle,
            clockwise,
        })
    })
}

pub(super) fn project_wrap(
    feature: &Feature,
    native_by_source: &HashMap<String, &str>,
) -> Option<FeatureDefinition> {
    let (profile, face, mode) = (|| {
        let profile = feature.properties.get("Profile")?;
        let profile = native_by_source
            .get(profile.as_str())
            .copied()
            .unwrap_or(profile);
        let face = feature.properties.get("Face")?;
        let mode_name = feature.properties.get("Mode")?;
        let mode = if mode_name.eq_ignore_ascii_case("emboss") {
            WrapMode::Emboss {
                depth: parse_positive_length_mm(feature.parameters.get("Depth")?)?,
            }
        } else if mode_name.eq_ignore_ascii_case("deboss") {
            WrapMode::Deboss {
                depth: parse_positive_length_mm(feature.parameters.get("Depth")?)?,
            }
        } else if mode_name.eq_ignore_ascii_case("scribe") {
            WrapMode::Scribe
        } else {
            return None;
        };
        Some((profile, face, mode))
    })()?;
    Some(FeatureDefinition::Operation(FeatureOperation::Wrap {
        profile: PlanarProfileRef::Native(profile.to_owned()),
        face: FaceSelection::Native(face.to_owned()),
        mode,
    }))
}

#[cfg(test)]
mod tests {
    use super::{project_helix, project_native_axis_helix};
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    fn parameter(feature: &mut crate::records::Feature, name: &str, value: &str) {
        feature.parameters.insert(
            NonBlankString::new(name.to_owned()).expect("nonblank test parameter name"),
            value.to_owned(),
        );
    }

    fn property(feature: &mut crate::records::Feature, name: &str, value: &str) {
        feature.properties.insert(
            NonBlankString::new(name.to_owned()).expect("nonblank test property name"),
            value.to_owned(),
        );
    }

    #[test]
    fn helix_revolutions_are_admitted_once_into_the_operation() {
        let mut feature = crate::history::tests::feature("helix", None, 1);
        property(&mut feature, "AxisOrigin", "0mm,0mm,0mm");
        property(&mut feature, "AxisDirection", "0,0,1");
        parameter(&mut feature, "Radius", "2mm");
        parameter(&mut feature, "Pitch", "1mm");
        parameter(&mut feature, "Revolutions", "2.5");

        assert!(matches!(
            project_helix(&feature),
            Some(FeatureDefinition::Operation(FeatureOperation::Helix { revolutions, .. }))
                if revolutions.get() == 2.5
        ));
        parameter(&mut feature, "Revolutions", "0");
        assert!(project_helix(&feature).is_none());
    }

    #[test]
    fn native_axis_helix_revolutions_are_admitted_once_into_the_operation() {
        let mut feature = crate::history::tests::feature("helix", None, 1);
        parameter(&mut feature, "D3", "2mm");
        parameter(&mut feature, "D4", "1mm");
        parameter(&mut feature, "D5", "2.5");
        parameter(&mut feature, "D7", "0rad");

        assert!(matches!(
            project_native_axis_helix(&feature),
            Some(FeatureDefinition::Operation(FeatureOperation::HelixNativeAxis { revolutions, .. }))
                if revolutions.get() == 2.5
        ));
        parameter(&mut feature, "D5", "0");
        assert!(project_native_axis_helix(&feature).is_none());
    }
}
