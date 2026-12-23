// SPDX-License-Identifier: Apache-2.0
//! Lookups by name in a decoded design, and checks against its native record.

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::CadIr;

use super::native::sldprt_native;
use crate::design_read::sketches::{
    Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition, SketchPlacement, SketchProfiles,
};

/// The feature named `name`.
#[track_caller]
pub(crate) fn feature<'a>(ir: &'a CadIr, name: &str) -> &'a Feature {
    ir.design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing feature {name}"))
}

/// The operation of the feature named `name`.
#[track_caller]
pub(crate) fn operation<'a>(ir: &'a CadIr, name: &str) -> &'a FeatureOperation {
    &feature(ir, name).definition.operation
}

/// The first parameter named `name`, whatever owns it.
#[track_caller]
pub(crate) fn parameter<'a>(ir: &'a CadIr, name: &str) -> &'a DesignParameter {
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|stated| stated.as_str() == name)
        })
        .unwrap_or_else(|| panic!("missing parameter {name}"))
}

/// The parameter named `name` that the feature named `owner` owns.
#[track_caller]
pub(crate) fn owned_parameter<'a>(ir: &'a CadIr, owner: &str, name: &str) -> &'a DesignParameter {
    let stated_owner = ParameterOwner::Feature(feature(ir, owner).id.clone());
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter.owner.as_ref() == Some(&stated_owner)
                && parameter
                    .name
                    .as_ref()
                    .is_some_and(|stated| stated.as_str() == name)
        })
        .unwrap_or_else(|| panic!("missing parameter {name} of feature {owner}"))
}

/// The feature `name` refers to the native record of that name, which states
/// `properties` and `dimensions`.
#[track_caller]
pub(crate) fn assert_native(
    ir: &CadIr,
    name: &str,
    properties: &[(&str, &str)],
    dimensions: &[(&str, &str)],
) {
    let native = sldprt_native(ir);
    let record = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|record| record.name == name)
        .unwrap();
    assert_eq!(
        feature(ir, name)
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(record.id.as_str())
    );
    for &(key, value) in properties {
        assert_eq!(record.properties.get(key).map(String::as_str), Some(value));
    }
    for &(key, value) in dimensions {
        assert_eq!(record.parameters.get(key).map(String::as_str), Some(value));
    }
}

pub(crate) fn line_entity(
    id: impl Into<String>,
    sketch: &SketchId,
    start: Point2,
    end: Point2,
) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(id.into()).unwrap(),
        sketch.clone(),
        SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end }).unwrap(),
    )
}

pub(crate) fn point_entity(
    id: impl Into<String>,
    sketch: &SketchId,
    position: Point2,
) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(id.into()).unwrap(),
        sketch.clone(),
        SketchGeometry::try_from(SketchGeometryDefinition::Point { position }).unwrap(),
    )
}

/// The unnamed sketch `id` on the plane through the origin with normal `+Z` and
/// u axis `+X`.
pub(crate) fn front_sketch(id: SketchId) -> Sketch {
    Sketch {
        id,
        name: None,
        configuration: None,
        placement: SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: SketchProfiles::default(),
        native_ref: None,
    }
}

/// The marker-backed sketches that `history` and `lanes` give `nodes`.
pub(crate) fn project_marker_sketches(
    nodes: &mut [crate::design_read::nodes::Node],
    history: &crate::records::FeatureHistory,
    lanes: &[crate::records::FeatureInputLane],
) -> (Vec<Sketch>, Vec<SketchEntity>) {
    use crate::resolved_features::profiles::{
        project_marker_backed_sketches, HeldMarkerGeometry, MarkerSketchEntities, MarkerSources,
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("fixture fits service policy");
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    project_marker_backed_sketches(
        &ctx,
        nodes,
        &mut sketches,
        MarkerSketchEntities {
            projected: &mut entities,
            held: &mut HeldMarkerGeometry::default(),
            texts: &mut Vec::new(),
        },
        MarkerSources {
            histories: std::slice::from_ref(history),
            lanes,
            solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
        },
        &mut Vec::new(),
    )
    .expect("marker projection fits service policy");
    (sketches, entities)
}
