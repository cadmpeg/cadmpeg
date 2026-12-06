//! Tests for the `transforms` module.

use super::sketch_entity_locus_points;
use crate::design_read::sketches::SketchEntity;
use crate::design_read::sketches::SketchGeometryDefinition;
use crate::records::{SketchInputEntity, SketchInputKind};
use crate::resolved_features::relation_loci::marker_accepts_locus;
use crate::resolved_features::relation_loci::qualified_point_marker_key;
use crate::resolved_features::LEGACY_SKETCH_MARKER;
use cadmpeg_ir::math::Point2;

pub(in crate::resolved_features) fn marker(
    id: &str,
    coordinates_m: Option<[f64; 2]>,
) -> SketchInputEntity {
    {
        let marker_id: String = id.into();
        let marker_parent: String = "lane".into();
        let mut constructed_marker = crate::records::SketchInputEntity::new(
            marker_id,
            marker_parent,
            0,
            0,
            SketchInputKind::Point,
        );
        constructed_marker.feature_ref = Some("feature-native".into());
        constructed_marker.state_value = None;
        constructed_marker.coordinates_m =
            coordinates_m.and_then(cadmpeg_ir::units::FiniteVector::new);
        constructed_marker.links = None;
        constructed_marker
    }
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
        component: None,
        references: Vec::new(),
        repeats: None,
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
mod transform_votes;

fn sketch_entity(geometry: SketchGeometryDefinition) -> SketchEntity {
    SketchEntity::new(
        cadmpeg_ir::design::ids::SketchEntityId::mint("synthetic:test:id#entity").unwrap(),
        cadmpeg_ir::design::ids::SketchId::mint("synthetic:test:id#sketch").unwrap(),
        crate::design_read::sketches::SketchGeometry::try_from(geometry).unwrap(),
    )
}

#[test]
fn a_point_has_one_locus_point() {
    let point = sketch_entity(SketchGeometryDefinition::Point {
        position: Point2::new(1.0, 2.0),
    });
    assert_eq!(
        sketch_entity_locus_points(&point)
            .into_iter()
            .flatten()
            .count(),
        1
    );
}
