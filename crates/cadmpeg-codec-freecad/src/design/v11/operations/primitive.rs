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
        placement: stating.frame(losses),
        native_options,
        ..Primitive::new(
            shape,
            SolidOutput {
                body: Some(BodyForm::Solid),
                boolean: Some(stated_boolean(read.boolean, &stating.anchor)),
                ..SolidOutput::new()
            },
        )
    }));
    (operation, read.skew.is_some())
}

pub(super) fn plane(
    read: &ReadPlane,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let sizes = Sizes(stating);
    let operation = FeatureOperation::Primitive(Box::new(Primitive {
        placement: stating.frame(losses),
        ..Primitive::new(
            PrimitiveShape::Plane {
                size: [
                    sizes.positive("Length", read.length.into()),
                    sizes.positive("Width", read.width.into()),
                ],
            },
            SolidOutput {
                body: Some(BodyForm::Sheet),
                boolean: Some(Boolean::NewBody),
                ..SolidOutput::new()
            },
        )
    }));
    (operation, false)
}

struct Sizes<'a, 'c>(&'a Stating<'c>);

impl Sizes<'_, '_> {
    fn positive(&self, name: &str, value: Length) -> Option<Dimension<PositiveLength>> {
        let size = PositiveLength::try_from(value).ok()?;
        Some(self.0.dimension(name, size, value.get()))
    }

    fn nonnegative(&self, name: &str, value: Length) -> Option<Dimension<NonNegativeLength>> {
        let size = NonNegativeLength::try_from(value).ok()?;
        Some(self.0.dimension(name, size, value.get()))
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::{Codec, DecodeOptions};

    use crate::test_support::test_archive::archive;
    use crate::FcstdCodec;

    #[test]
    fn driven_zero_skew_angle_is_kept_as_native_option() {
        let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Spreadsheet::Sheet" name="Sheet"/>
 <Object type="Part::Cylinder" name="Cyl"/>
</Objects>
<ObjectData Count="2">
 <Object name="Sheet"><Properties Count="1">
  <Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1"><Cell address="A1" content="0"/></Cells></Property>
 </Properties></Object>
 <Object name="Cyl"><Properties Count="6">
  <Property name="Radius" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="360"/></Property>
  <Property name="FirstAngle" type="App::PropertyAngle"><Float value="0"/></Property>
  <Property name="SecondAngle" type="App::PropertyAngle"><Float value="0"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="FirstAngle" expression="Sheet.A1 * 1 deg"/></ExpressionEngine></Property>
 </Properties></Object>
</ObjectData></Document>"#;
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("decode");
        let feature = decoded
            .ir()
            .design
            .features
            .iter()
            .find(|f| crate::test_support::of_object(f, "Cyl"))
            .expect("cylinder feature");
        let FeatureOperation::Primitive(prim) = &feature.definition.operation else {
            panic!("expected primitive")
        };
        assert!(
            prim.native_options
                .contains_key(&cadmpeg_ir::codec_name!("fcstd:FirstAngle")),
            "expected fcstd:FirstAngle native option: {:?}",
            prim.native_options
        );
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "feature.operand-not-transferred"),
            "expected feature.operand-not-transferred loss"
        );
    }
}
