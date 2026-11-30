//! Tests for the `transforms` module.

use super::sketch_entity_locus_points;
use crate::records::{SketchInputEntity, SketchInputKind};
use crate::resolved_features::relation_loci::marker_accepts_locus;
use crate::resolved_features::relation_loci::qualified_point_marker_key;
use crate::resolved_features::LEGACY_SKETCH_MARKER;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::sketches::SketchEntity;
use cadmpeg_ir::sketches::SketchGeometryDefinition;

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
        cadmpeg_ir::sketches::SketchEntityId::mint("synthetic:test:id#entity").unwrap(),
        cadmpeg_ir::sketches::SketchId::mint("synthetic:test:id#sketch").unwrap(),
        cadmpeg_ir::sketches::SketchGeometry::try_from(geometry).unwrap(),
    )
}

#[test]
fn a_text_and_a_reference_line_have_no_locus_points() {
    let text = sketch_entity(SketchGeometryDefinition::Text {
        text: cadmpeg_core::text::NonBlankString::new("cadmpeg").unwrap(),
        font_family: cadmpeg_core::text::NonBlankString::new("sans").unwrap(),
        font_weight: cadmpeg_ir::sketches::SketchFontWeight::Regular,
        height: cadmpeg_ir::scalar::Length::new(4.0).unwrap(),
        width_factor: None,
        placement: None,
        horizontal_alignment: None,
        vertical_alignment: None,
    });
    assert_eq!(
        sketch_entity_locus_points(&text)
            .into_iter()
            .flatten()
            .count(),
        0
    );

    let reference_line = sketch_entity(SketchGeometryDefinition::ReferenceLine {
        origin: Point2::new(0.0, 0.0),
        direction: Point2::new(1.0, 0.0),
    });
    assert_eq!(
        sketch_entity_locus_points(&reference_line)
            .into_iter()
            .flatten()
            .count(),
        0
    );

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
