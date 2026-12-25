//! Tests for the `transforms` module.

use crate::design_read::parameters::{Parameter, ParameterValue};
use crate::records::{SketchInputEntity, SketchInputKind};
use crate::test_support::sketch_records::unstated_marker;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::scalar::Length;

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
        id: cadmpeg_ir::design::ids::FeatureId::mint("synthetic:test:id#feature").unwrap(),
        name: None,
        suppressed: false,
        native_ref: native.into(),
        role: crate::design_read::nodes::Role::Sketch(sketch),
        references: Vec::new(),
        repeats: None,
    }
}

/// The dimension `D1` of the sketch feature, read from the scalar `scalar`.
fn distance_parameter(millimetres: f64) -> Parameter {
    Parameter {
        id: ParameterId::mint("synthetic:test:id#distance").expect("identity grammar"),
        owner: Some(FeatureId::mint("synthetic:test:id#feature").expect("identity grammar")),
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
