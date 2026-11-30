// SPDX-License-Identifier: Apache-2.0
//! Primitive solids and the plane patch as their properties store them.
//!
//! `arena` is the feature-arena copy. The design statement matches the record.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::geometry::FeatureRigidPlacement;
use cadmpeg_ir::features::primitives::{PrimitiveSolid, PrimitiveSolidKind};
use cadmpeg_ir::features::FeatureOperation;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};

use super::operand::{Links, ReadBoolean};
use super::PropertyRecord;

/// The dimensions of a primitive solid, named as `FreeCAD` names them.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadSolid {
    Box {
        length: Length,
        width: Length,
        height: Length,
    },
    Cylinder {
        radius: Length,
        height: Length,
        angle: Angle,
    },
    Cone {
        radius1: Length,
        radius2: Length,
        height: Length,
        angle: Angle,
    },
    Sphere {
        radius: Length,
        angles: [Angle; 3],
    },
    Ellipsoid {
        radius1: Length,
        radius2: Length,
        /// Zero stands for `radius2`.
        radius3: Length,
        angles: [Angle; 3],
    },
    Torus {
        radius1: Length,
        radius2: Length,
        angles: [Angle; 3],
    },
    Prism {
        sides: u32,
        circumradius: Length,
        height: Length,
    },
    Wedge {
        y: [Length; 2],
        base: [Length; 4],
        top: [Length; 4],
    },
}

impl ReadSolid {
    /// Whether the dimensions enclose a volume.
    fn encloses(&self) -> bool {
        let positive = |values: &[Length]| values.iter().all(|value| value.get() > 0.0);
        match self {
            Self::Box {
                length,
                width,
                height,
            } => positive(&[*length, *width, *height]),
            Self::Cylinder { radius, height, .. } => positive(&[*radius, *height]),
            Self::Cone {
                radius1,
                radius2,
                height,
                ..
            } => {
                let radii = [radius1.get(), radius2.get()];
                positive(&[*height])
                    && radii.iter().all(|radius| *radius >= 0.0)
                    && radii.iter().any(|radius| *radius > 0.0)
            }
            Self::Sphere { radius, angles } => positive(&[*radius]) && angles[0] < angles[1],
            Self::Ellipsoid {
                radius1,
                radius2,
                radius3,
                angles,
            } => positive(&[*radius1, *radius2]) && radius3.get() >= 0.0 && angles[0] < angles[1],
            Self::Torus {
                radius1,
                radius2,
                angles,
            } => positive(&[*radius1, *radius2]) && angles[0] < angles[1],
            Self::Prism {
                sides,
                circumradius,
                height,
            } => *sides >= 3 && positive(&[*circumradius, *height]),
            Self::Wedge { y, base, top } => {
                y[0] < y[1]
                    && base[0] < base[1]
                    && base[2] < base[3]
                    && top[0] <= top[1]
                    && top[2] <= top[3]
            }
        }
    }
}

/// One primitive solid.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadPrimitive {
    pub(super) solid: ReadSolid,
    pub(super) boolean: ReadBoolean,
    /// `FirstAngle` and `SecondAngle`, between the height and the axis of a
    /// cylinder or prism, where one is not zero. `None` is a value not read.
    pub(super) skew: Option<[Option<Angle>; 2]>,
    /// The frame that the feature arena states.
    pub(super) arena_frame: Option<FeatureRigidPlacement>,
}

impl ReadPrimitive {
    /// The feature-arena copy. `None` where the arena refuses a dimension.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        use PrimitiveSolidKind as Kind;
        let solid = match &self.solid {
            ReadSolid::Box {
                length,
                width,
                height,
            } => Kind::Box {
                length: *length,
                width: *width,
                height: *height,
            },
            ReadSolid::Cylinder {
                radius,
                height,
                angle,
            } => Kind::Cylinder {
                radius: *radius,
                height: *height,
                angle: *angle,
            },
            ReadSolid::Cone {
                radius1,
                radius2,
                height,
                angle,
            } => Kind::Cone {
                radius1: *radius1,
                radius2: *radius2,
                height: *height,
                angle: *angle,
            },
            ReadSolid::Sphere {
                radius,
                angles: [latitude1, latitude2, longitude],
            } => Kind::Sphere {
                radius: *radius,
                latitude1: *latitude1,
                latitude2: *latitude2,
                longitude: *longitude,
            },
            ReadSolid::Ellipsoid {
                radius1,
                radius2,
                radius3,
                angles: [latitude1, latitude2, longitude],
            } => Kind::Ellipsoid {
                x_radius: *radius2,
                y_radius: if radius3.get() == 0.0 {
                    *radius2
                } else {
                    *radius3
                },
                z_radius: *radius1,
                latitude1: *latitude1,
                latitude2: *latitude2,
                longitude: *longitude,
            },
            ReadSolid::Torus {
                radius1,
                radius2,
                angles: [latitude1, latitude2, longitude],
            } => Kind::Torus {
                major_radius: *radius1,
                minor_radius: *radius2,
                latitude1: *latitude1,
                latitude2: *latitude2,
                longitude: *longitude,
            },
            ReadSolid::Prism {
                sides,
                circumradius,
                height,
            } => Kind::Prism {
                sides: *sides,
                circumradius: *circumradius,
                height: *height,
            },
            ReadSolid::Wedge {
                y: [ymin, ymax],
                base: [xmin, xmax, zmin, zmax],
                top: [x2min, x2max, z2min, z2max],
            } => Kind::Wedge {
                xmin: *xmin,
                ymin: *ymin,
                zmin: *zmin,
                x2min: *x2min,
                z2min: *z2min,
                xmax: *xmax,
                ymax: *ymax,
                zmax: *zmax,
                x2max: *x2max,
                z2max: *z2max,
            },
        };
        Some(FeatureOperation::Primitive {
            solid: PrimitiveSolid::new(solid).ok()?,
            placement: self.arena_frame,
            op: self.boolean.arena(),
        })
    }
}

/// A `Part::Plane`: a rectangle in its frame's xy plane.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadPlane {
    pub(super) length: PositiveLength,
    pub(super) width: PositiveLength,
}

impl ReadPlane {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> FeatureOperation {
        FeatureOperation::PlanarPatch {
            length: self.length,
            width: self.width,
        }
    }
}

/// The solid of class `kind`, with no feature-arena frame.
pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadPrimitive>, CodecError> {
    let length = |name: &str| -> Result<_, CodecError> {
        Ok(super::scalar_named(ctx, properties, name)?.map(Length::from_assigned_real))
    };
    let angle = |name: &str| -> Result<_, CodecError> {
        Ok(super::scalar_named(ctx, properties, name)?
            .and_then(|value| Angle::new(value.get().to_radians())))
    };
    let angles = || -> Result<Option<[Angle; 3]>, CodecError> {
        Ok(Some([
            required!(angle("Angle1")?),
            required!(angle("Angle2")?),
            required!(angle("Angle3")?),
        ]))
    };
    let solid = if kind.ends_with("Box") {
        ReadSolid::Box {
            length: required!(length("Length")?),
            width: required!(length("Width")?),
            height: required!(length("Height")?),
        }
    } else if kind.ends_with("Cylinder") {
        ReadSolid::Cylinder {
            radius: required!(length("Radius")?),
            height: required!(length("Height")?),
            angle: required!(angle("Angle")?),
        }
    } else if kind.ends_with("Cone") {
        ReadSolid::Cone {
            radius1: required!(length("Radius1")?),
            radius2: required!(length("Radius2")?),
            height: required!(length("Height")?),
            angle: required!(angle("Angle")?),
        }
    } else if kind.ends_with("Sphere") {
        ReadSolid::Sphere {
            radius: required!(length("Radius")?),
            angles: required!(angles()?),
        }
    } else if kind.ends_with("Ellipsoid") {
        ReadSolid::Ellipsoid {
            radius1: required!(length("Radius1")?),
            radius2: required!(length("Radius2")?),
            radius3: required!(length("Radius3")?),
            angles: required!(angles()?),
        }
    } else if kind.ends_with("Torus") {
        ReadSolid::Torus {
            radius1: required!(length("Radius1")?),
            radius2: required!(length("Radius2")?),
            angles: required!(angles()?),
        }
    } else if kind.ends_with("Prism") {
        ReadSolid::Prism {
            sides: required!(u32::try_from(required!(super::integer_property(
                ctx, properties, "Polygon"
            )?))
            .ok()),
            circumradius: required!(length("Circumradius")?),
            height: required!(length("Height")?),
        }
    } else if kind.ends_with("Wedge") {
        ReadSolid::Wedge {
            y: [required!(length("Ymin")?), required!(length("Ymax")?)],
            base: [
                required!(length("Xmin")?),
                required!(length("Xmax")?),
                required!(length("Zmin")?),
                required!(length("Zmax")?),
            ],
            top: [
                required!(length("X2min")?),
                required!(length("X2max")?),
                required!(length("Z2min")?),
                required!(length("Z2max")?),
            ],
        }
    } else {
        return Ok(None);
    };
    let boolean = if kind.contains("Subtractive") {
        ReadBoolean::Cut
    } else {
        match links.starts_body {
            Some(starts) => ReadBoolean::additive(starts),
            None if kind.contains("Additive") => ReadBoolean::Join,
            None => ReadBoolean::NewBody,
        }
    };
    let mut skew = None;
    if kind.ends_with("Cylinder") || kind.ends_with("Prism") {
        let mut angles = [Some(Angle::ZERO); 2];
        for (read, name) in angles.iter_mut().zip(["FirstAngle", "SecondAngle"]) {
            if super::property(properties, name).is_some() {
                *read = angle(name)?;
            }
        }
        if angles != [Some(Angle::ZERO); 2] {
            skew = Some(angles);
        }
    }
    Ok(solid.encloses().then_some(ReadPrimitive {
        solid,
        boolean,
        skew,
        arena_frame: None,
    }))
}

pub(super) fn read_plane(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<Option<ReadPlane>, CodecError> {
    let length =
        |name: &str| -> Result<_, CodecError> {
            Ok(super::scalar_named(ctx, properties, name)?
                .and_then(PositiveLength::from_assigned_real))
        };
    Ok(Some(ReadPlane {
        length: required!(length("Length")?),
        width: required!(length("Width")?),
    }))
}
