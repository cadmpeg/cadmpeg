// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{ExtrudeDirection, ExtrudeOrigin};
use cadmpeg_ir::design::parameter::ParameterValue;

/// Each part extrudes one sketch on the front plane by 10 mm along its normal,
/// from a start plane 5 mm off the profile plane. The solid of the first part
/// spans 5 mm to 15 mm along the normal, so its start lies on the side of the
/// travel; the solid of the second spans -5 mm to 5 mm, so its start lies
/// against the travel.
#[test]
fn an_offset_start_lies_on_the_side_that_its_solid_shows() {
    for (file, along) in [
        ("extrude_start_offset_pos.SLDPRT", true),
        ("extrude_start_offset_flip.SLDPRT", false),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/sldprt/Pair2")
            .join(file);
        let result = super::decode(std::fs::read(path).unwrap());
        let design = &result.ir().design;
        let extrude = design
            .features
            .iter()
            .find_map(|feature| match &feature.definition.operation {
                FeatureOperation::Extrude(extrude) => Some(extrude),
                _ => None,
            })
            .expect("the extrude");
        assert_eq!(
            extrude.direction,
            Some(ExtrudeDirection::ProfileNormal { reversed: None }),
            "{file}"
        );
        let Some(ExtrudeOrigin::Offset(distance)) = &extrude.origin else {
            panic!("{file}: an offset origin: {:?}", extrude.origin);
        };
        let ((Dimension::Parameter(id), true) | (Dimension::Negated(id), false)) =
            (distance, along)
        else {
            panic!("{file}: the side of the offset: {distance:?}");
        };
        let parameter = design
            .parameters
            .iter()
            .find(|parameter| &parameter.id == id)
            .expect("the offset parameter");
        let Some(ParameterValue::Number(offset)) = parameter.value.as_ref() else {
            panic!("{file}: the offset value");
        };
        assert!((offset.get() - 5.0).abs() < 1e-9, "{file}: {offset:?}");
    }
}
