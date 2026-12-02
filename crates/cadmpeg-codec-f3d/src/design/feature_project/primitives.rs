// SPDX-License-Identifier: Apache-2.0
//! The arena copy of a solid primitive.

use cadmpeg_ir::features::geometry::FeatureRigidPlacement;
use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::features::primitives::{PrimitiveSolid, PrimitiveSolidKind};
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};

use crate::design::primitive::{read, Shape, Size};
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::placement_construction::DesignPlacementConstruction;

pub(super) fn project_solid_primitive(
    scope: &DesignParameterScope,
    placements: &[DesignPlacementConstruction],
) -> Option<FeatureDefinition> {
    let primitive = read(scope, placements, &mut Vec::new())?;
    let op = match primitive.operation {
        DesignExtrudeOperation::Join => BooleanOp::Join,
        DesignExtrudeOperation::Cut => BooleanOp::Cut,
        DesignExtrudeOperation::Intersect => BooleanOp::Intersect,
        DesignExtrudeOperation::NewBody => BooleanOp::NewBody,
    };
    let length = |size: Size| PositiveLength::new(size.value * 10.0);
    let radius = |size: Size| PositiveLength::new(size.value * 5.0);
    let operation = match primitive.shape {
        Shape::Box([x, y, z]) => FeatureOperation::Block {
            dimensions: Some([length(x)?, length(y)?, length(z)?]),
            placement: Some(FeatureRigidPlacement::new(primitive.frame?)?),
            op,
        },
        Shape::Cylinder { diameter, height } => FeatureOperation::Primitive {
            solid: PrimitiveSolid::new(PrimitiveSolidKind::Cylinder {
                radius: Length::new(diameter.value * 5.0)?,
                height: Length::new(height.value * 10.0)?,
                angle: Angle::FULL_TURN,
            })
            .ok()?,
            placement: match primitive.frame {
                Some(frame) => Some(FeatureRigidPlacement::new(frame)?),
                None => None,
            },
            op,
        },
        Shape::Sphere { diameter } => FeatureOperation::Sphere {
            center: primitive
                .frame?
                .apply_point(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0))?,
            radius: radius(diameter)?,
            op,
        },
        Shape::Torus { major, minor } => {
            let frame = primitive.frame?;
            let [x, y, z] = frame.affine_rows();
            FeatureOperation::Torus {
                center: frame.apply_point(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0))?,
                axis: cadmpeg_ir::units::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
                    x[2], y[2], z[2],
                ))?,
                major_radius: radius(major)?,
                minor_radius: radius(minor)?,
                op,
            }
        }
    };
    Some(FeatureDefinition::Operation(operation))
}
