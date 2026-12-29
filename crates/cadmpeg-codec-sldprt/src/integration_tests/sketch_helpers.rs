// SPDX-License-Identifier: Apache-2.0
//! The helper point records of two full circles leave the sketch, and the
//! circles state their geometry. The relations to geometry outside a sketch
//! name it.

use super::decode;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchRelation};
use std::collections::HashSet;

#[test]
fn two_concentric_circles_keep_their_centre_and_drop_the_points_they_run_through() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/sldprt/Pair3/sketch_concentric_ring.SLDPRT"
    );
    let result = decode(std::fs::read(path).expect("read the corpus file"));
    let design = &result.ir().design;
    let [sketch] = design.sketches.as_slice() else {
        panic!("one sketch");
    };
    let mut kinds = design
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id)
        .map(|entity| match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Point(_)) => "point",
            EntityDefinition::Free(PlanarCurve::Circle { .. }) => "circle",
            _ => "other",
        })
        .collect::<Vec<_>>();
    kinds.sort_unstable();
    assert_eq!(kinds, ["circle", "circle", "point"]);
    assert!(result.report().losses.iter().any(|note| {
        note.code.namespace() == "sldprt"
            && note.code.local_code() == "design.sketch-helper-left-out"
    }));
}

/// The one relation of `kind` in the part `name` whose operand lies outside its sketch.
fn outside(name: &str, kind: &str) -> serde_json::Value {
    let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/sldprt/");
    let result = decode(std::fs::read(format!("{corpus}{name}")).expect("read the corpus file"));
    let relations = result.ir().design.sketch_constraints.iter();
    let relations = relations.map(|constraint| {
        cadmpeg_core::serde_erase::to_json_value(&constraint.relation).expect("a relation as JSON")
    });
    let relations = relations
        .filter(|relation| relation["kind"] == kind && relation.to_string().contains("\"model\""))
        .collect::<Vec<_>>();
    let [relation] = relations.as_slice() else {
        panic!("one {kind} relation: {relations:#?}");
    };
    relation.clone()
}

#[test]
fn a_circle_center_coincides_with_the_origin_outside_its_sketch() {
    let relation = outside("Pair3/sketch_concentric_ring.SLDPRT", "coincident");
    let picks = &relation["value"]["a"]["value"]["picks"]["value"];
    assert_eq!(picks[0]["target"]["kind"], "datum");
    assert_eq!(relation["value"]["b"]["kind"], "entity");
}

#[test]
fn a_sketch_point_stands_at_the_middle_of_a_model_edge() {
    let relation = outside("extrude_up_to_vertex_high.SLDPRT", "midpoint");
    let picks = &relation["value"]["of"]["value"]["picks"]["value"];
    assert_eq!(picks[0]["target"]["value"]["kind"], "bounded");
}

/// The diameters of two concentric circles are bound to the dimensions of the sketch.
#[test]
fn each_dimension_of_a_sketch_states_its_measure() {
    let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/sldprt/");
    let path = format!("{corpus}Pair3/sketch_concentric_ring.SLDPRT");
    let result = decode(std::fs::read(path).expect("read the corpus file"));
    let design = &result.ir().design;
    let relations = design.sketch_constraints.iter();
    let bound = relations.filter_map(|constraint| match &constraint.relation {
        SketchRelation::Radial {
            of,
            value: Dimension::Parameter(parameter),
            ..
        } => Some((of, parameter)),
        _ => None,
    });
    let (circles, parameters): (HashSet<_>, HashSet<_>) = bound.unzip();
    assert_eq!((circles.len(), parameters.len()), (2, 2));
}
