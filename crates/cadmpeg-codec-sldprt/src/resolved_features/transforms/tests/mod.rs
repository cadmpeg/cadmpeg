//! Tests for the `transforms` module.

use crate::design_read::parameters::{Parameter, ParameterValue};
use crate::records::{SketchInputEntity, SketchInputKind};
use crate::test_support::sketch_records::unstated_marker;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::scalar::Length;
use cadmpeg_test_support::ids::mint;

pub(in crate::resolved_features) fn marker(
    id: &str,
    coordinates_m: Option<[f64; 2]>,
) -> SketchInputEntity {
    unstated_marker(
        id,
        "feature-native",
        0,
        0,
        SketchInputKind::Point,
        coordinates_m,
    )
}

fn sketch_node(
    sketch: Option<cadmpeg_ir::design::ids::SketchId>,
    native: &str,
) -> crate::design_read::nodes::Node {
    crate::design_read::nodes::Node {
        id: mint::<cadmpeg_ir::design::ids::FeatureId>("synthetic:test:id#feature"),
        name: None,
        suppressed: false,
        native_ref: native.into(),
        role: crate::design_read::nodes::Role::Sketch(sketch),
        references: Vec::new(),
        repeats: None,
    }
}

#[test]
fn an_identity_transform_places_a_metre_point_on_the_millimetre_grid() {
    use crate::resolved_features::transforms::MarkerTransform;
    use cadmpeg_ir::math::Point2;
    assert_eq!(
        MarkerTransform::identity().place_native([0.00125, -0.0025]),
        Some(Point2::new(1.25, -2.5))
    );
}

fn distance_parameter(millimetres: f64) -> Parameter {
    Parameter {
        id: mint::<ParameterId>("synthetic:test:id#distance"),
        owner: Some(mint::<FeatureId>("synthetic:test:id#feature")),
        ordinal: 0,
        name: "D1".into(),
        expression: format!("{millimetres}mm"),
        display: None,
        value: Some(ParameterValue::Length(Length::new(millimetres).unwrap())),
        dependencies: Vec::new(),
        properties: std::collections::BTreeMap::new(),
        pmi: None,
        native_ref: Some("scalar".into()),
    }
}

mod frames;
mod join;
mod oblique_frames;
mod patterns;
mod principal_top;
mod profile;
mod relation_links;
mod relation_operands;
mod selection;
