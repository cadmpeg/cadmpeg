// SPDX-License-Identifier: Apache-2.0
//! Primitives stated from the records their properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::design::ops::shared::RadialDimension;
use cadmpeg_ir::design::ops::swept::{Primitive, PrimitiveShape};
use cadmpeg_ir::scalar::{NonNegativeLength, PositiveLength};

use crate::design::primitive::{ReadPlane, ReadPrimitive, ReadSolid};

use super::{
    stated_boolean, Angle, BodyForm, Boolean, Dimension, FeatureOperation, Length, LossNote,
    NativeOption, SolidOutput, Stating,
};

/// The design primitive of `read`, and whether a stored operand is not in it.
pub(super) fn solid(
    read: &ReadPrimitive,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let sizes = Sizes(stating);
    let (positive, nonnegative) = (
        |name, value| sizes.positive(name, value),
        |name, value| sizes.nonnegative(name, value),
    );
    let angle = |name: &str, value: Angle| Some(stating.dimension(name, value, value.get()));
    let length = |name: &str, value: Length| Some(stating.dimension(name, value, value.get()));
    let shape = match &read.solid {
        ReadSolid::Box {
            length,
            width,
            height,
        } => PrimitiveShape::Box {
            size: [
                positive("Length", *length),
                positive("Width", *width),
                positive("Height", *height),
            ],
        },
        ReadSolid::Cylinder {
            radius,
            height,
            angle: sweep,
        } => PrimitiveShape::Cylinder {
            radius: positive("Radius", *radius).map(RadialDimension::Radius),
            height: positive("Height", *height),
            angle: angle("Angle", *sweep),
        },
        ReadSolid::Cone {
            radius1,
            radius2,
            height,
            angle: sweep,
        } => PrimitiveShape::Cone {
            radii: [
                nonnegative("Radius1", *radius1).map(RadialDimension::Radius),
                nonnegative("Radius2", *radius2).map(RadialDimension::Radius),
            ],
            height: positive("Height", *height),
            angle: angle("Angle", *sweep),
        },
        ReadSolid::Sphere { radius, angles } => PrimitiveShape::Sphere {
            radius: positive("Radius", *radius).map(RadialDimension::Radius),
            latitudes: Some([angle("Angle1", angles[0]), angle("Angle2", angles[1])]),
            longitude: angle("Angle3", angles[2]),
        },
        ReadSolid::Ellipsoid {
            radius1,
            radius2,
            radius3,
            angles,
        } => PrimitiveShape::Ellipsoid {
            radii: [
                positive("Radius2", *radius2),
                if radius3.get() == 0.0 {
                    positive("Radius2", *radius2)
                } else {
                    positive("Radius3", *radius3)
                },
                positive("Radius1", *radius1),
            ],
            latitudes: Some([angle("Angle1", angles[0]), angle("Angle2", angles[1])]),
            longitude: angle("Angle3", angles[2]),
        },
        ReadSolid::Torus {
            radius1,
            radius2,
            angles,
        } => PrimitiveShape::Torus {
            radii: [
                positive("Radius1", *radius1).map(RadialDimension::Radius),
                positive("Radius2", *radius2).map(RadialDimension::Radius),
            ],
            latitudes: Some([
                angle("Angle2", angles[1].negated()),
                angle("Angle1", angles[0].negated()),
            ]),
            longitude: angle("Angle3", angles[2]),
        },
        ReadSolid::Prism {
            sides,
            circumradius,
            height,
        } => PrimitiveShape::Prism {
            sides: Some(stating.dimension("Polygon", *sides, f64::from(*sides))),
            circumradius: positive("Circumradius", *circumradius),
            height: positive("Height", *height),
        },
        ReadSolid::Wedge { y, base, top } => PrimitiveShape::Wedge {
            y: [length("Ymin", y[0]), length("Ymax", y[1])],
            base: [
                length("Xmin", base[0]),
                length("Xmax", base[1]),
                length("Zmin", base[2]),
                length("Zmax", base[3]),
            ],
            top: [
                length("X2min", top[0]),
                length("X2max", top[1]),
                length("Z2min", top[2]),
                length("Z2max", top[3]),
            ],
        },
    };
    let mut native_options = BTreeMap::new();
    if let Some(skew) = read.skew {
        stating.note(&["primitive skew"], losses);
        let names = [
            ("FirstAngle", cadmpeg_ir::codec_name!("fcstd:FirstAngle")),
            ("SecondAngle", cadmpeg_ir::codec_name!("fcstd:SecondAngle")),
        ];
        for ((name, key), value) in names.into_iter().zip(skew) {
            if let Some(angle) = value.and_then(|value| angle(name, value)) {
                native_options.insert(key, NativeOption::Angle(angle));
            }
        }
    }
    let operation = FeatureOperation::Primitive(Box::new(Primitive {
        shape,
        placement: stating.frame(losses),
        output: SolidOutput {
            body: Some(BodyForm::Solid),
            boolean: Some(stated_boolean(read.boolean, &stating.anchor)),
        },
        native_options,
        source_settings: BTreeMap::new(),
    }));
    (operation, read.skew.is_some())
}

/// The design rectangle of `read`, and whether a stored operand is not in it.
pub(super) fn plane(
    read: &ReadPlane,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let sizes = Sizes(stating);
    let operation = FeatureOperation::Primitive(Box::new(Primitive {
        shape: PrimitiveShape::Plane {
            size: [
                sizes.positive("Length", read.length.into()),
                sizes.positive("Width", read.width.into()),
            ],
        },
        placement: stating.frame(losses),
        output: SolidOutput {
            body: Some(BodyForm::Sheet),
            boolean: Some(Boolean::NewBody),
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    (operation, false)
}

struct Sizes<'a>(&'a Stating<'a>);

impl Sizes<'_> {
    fn positive(&self, name: &str, value: Length) -> Option<Dimension<PositiveLength>> {
        let size = PositiveLength::try_from(value).ok()?;
        Some(self.0.dimension(name, size, value.get()))
    }

    fn nonnegative(&self, name: &str, value: Length) -> Option<Dimension<NonNegativeLength>> {
        let size = NonNegativeLength::try_from(value).ok()?;
        Some(self.0.dimension(name, size, value.get()))
    }
}
