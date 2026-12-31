// SPDX-License-Identifier: Apache-2.0
//! Primitive solids and the plane patch as their properties store them.

use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};

use super::operand::{Links, ReadBoolean};
use super::PropertyRecord;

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

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadPrimitive {
    pub(super) solid: ReadSolid,
    pub(super) boolean: ReadBoolean,
    pub(super) skew: Option<[Option<Angle>; 2]>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadPlane {
    pub(super) length: PositiveLength,
    pub(super) width: PositiveLength,
}

pub(super) fn read(
    kind: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Option<ReadPrimitive> {
    let length = |name: &str| super::scalar_named(properties, name).map(Length::from_assigned_real);
    let angle = |name: &str| {
        super::scalar_named(properties, name).and_then(|value| Angle::new(value.get().to_radians()))
    };
    let angles = || Some([angle("Angle1")?, angle("Angle2")?, angle("Angle3")?]);
    let solid = if kind.ends_with("Box") {
        ReadSolid::Box {
            length: length("Length")?,
            width: length("Width")?,
            height: length("Height")?,
        }
    } else if kind.ends_with("Cylinder") {
        ReadSolid::Cylinder {
            radius: length("Radius")?,
            height: length("Height")?,
            angle: angle("Angle")?,
        }
    } else if kind.ends_with("Cone") {
        ReadSolid::Cone {
            radius1: length("Radius1")?,
            radius2: length("Radius2")?,
            height: length("Height")?,
            angle: angle("Angle")?,
        }
    } else if kind.ends_with("Sphere") {
        ReadSolid::Sphere {
            radius: length("Radius")?,
            angles: angles()?,
        }
    } else if kind.ends_with("Ellipsoid") {
        ReadSolid::Ellipsoid {
            radius1: length("Radius1")?,
            radius2: length("Radius2")?,
            radius3: length("Radius3")?,
            angles: angles()?,
        }
    } else if kind.ends_with("Torus") {
        ReadSolid::Torus {
            radius1: length("Radius1")?,
            radius2: length("Radius2")?,
            angles: angles()?,
        }
    } else if kind.ends_with("Prism") {
        ReadSolid::Prism {
            sides: u32::try_from(super::integer_property(properties, "Polygon")?).ok()?,
            circumradius: length("Circumradius")?,
            height: length("Height")?,
        }
    } else if kind.ends_with("Wedge") {
        ReadSolid::Wedge {
            y: [length("Ymin")?, length("Ymax")?],
            base: [
                length("Xmin")?,
                length("Xmax")?,
                length("Zmin")?,
                length("Zmax")?,
            ],
            top: [
                length("X2min")?,
                length("X2max")?,
                length("Z2min")?,
                length("Z2max")?,
            ],
        }
    } else {
        return None;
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
        let mut driven = false;
        let engine = crate::native::property(properties, "ExpressionEngine");
        for (read, name) in angles.iter_mut().zip(["FirstAngle", "SecondAngle"]) {
            if crate::native::property(properties, name).is_some() {
                *read = angle(name);
                driven |= engine.is_some_and(|engine| {
                    engine
                        .bindings()
                        .any(|binding| binding.path == name && binding.expression.is_some())
                });
            }
        }
        if driven || angles != [Some(Angle::ZERO); 2] {
            skew = Some(angles);
        }
    }
    solid.encloses().then_some(ReadPrimitive {
        solid,
        boolean,
        skew,
    })
}

pub(super) fn read_plane(properties: &[&PropertyRecord]) -> Option<ReadPlane> {
    let length = |name: &str| {
        super::scalar_named(properties, name).and_then(PositiveLength::from_assigned_real)
    };
    Some(ReadPlane {
        length: length("Length")?,
        width: length("Width")?,
    })
}
