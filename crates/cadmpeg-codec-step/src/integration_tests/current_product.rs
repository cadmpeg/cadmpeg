// SPDX-License-Identifier: Apache-2.0
//! The product that a written file shows, for documents whose product is
//! written out by hand.

use std::collections::BTreeMap;

use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::queries::{CurrentProducts, Placement, Shows};
use cadmpeg_ir::topology::owners::EntityOwners;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::product_state::{documents, shown};

use crate::loss::StepLossCode;
use crate::test_support::exchange::{decode_source, written_step};
use crate::StepSchema;

/// The bodies that `products` shows at stated places.
fn placed(products: &CurrentProducts<'_>) -> Vec<(BodyId, Transform)> {
    let inner: Vec<bool> = products
        .definitions
        .iter()
        .flat_map(|entry| &entry.occurrences)
        .fold(
            vec![false; products.definitions.len()],
            |mut inner, held| {
                if let Shows::Definition(at) = held.shows {
                    inner[at] = true;
                }
                inner
            },
        );
    let mut pending: Vec<_> = (0..products.definitions.len())
        .filter(|&at| !inner[at])
        .map(|at| (at, Transform::identity()))
        .collect();
    let mut placed = Vec::new();
    while let Some((at, place)) = pending.pop() {
        let entry = &products.definitions[at];
        placed.extend(entry.bodies.iter().map(|body| (body.clone(), place)));
        for held in &entry.occurrences {
            if let (Shows::Definition(child), Placement::At(step)) = (held.shows, held.placement) {
                pending.push((child, place.compose(step).expect("a finite placement")));
            }
        }
    }
    placed
}

/// The corners of the boxes of `placed`, in whole micrometres and in order.
fn boxes(ir: &CadIr, placed: Vec<(BodyId, Transform)>) -> Vec<[[f64; 3]; 2]> {
    let geometry = &ir.geometry;
    let points: BTreeMap<_, _> = geometry
        .points
        .iter()
        .map(|held| (&held.id, held))
        .collect();
    let vertices: BTreeMap<_, _> = (geometry.vertices.iter())
        .map(|held| (&held.id, points[&held.point].position()))
        .collect();
    let index = EntityOwners::from_refs(
        &geometry.regions,
        &geometry.shells,
        &geometry.faces,
        &geometry.loops,
        &geometry.coedges,
        &geometry.edges,
    );
    let mut boxes: Vec<_> = placed
        .into_iter()
        .map(|(body, place)| {
            let corners = (vertices.iter())
                .filter(|(id, _)| index.of_vertex(id.as_str()).contains(&body.as_str()))
                .map(|(_, at)| place.apply_point(at.get()).expect("a finite corner"))
                .map(cadmpeg_ir::scalar::FinitePoint3::get)
                .map(|at| [at.x, at.y, at.z].map(|lane| (lane * 1000.0).round() + 0.0));
            corners.fold(
                [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]],
                |[low, high], at| {
                    [
                        std::array::from_fn(|lane| low[lane].min(at[lane])),
                        std::array::from_fn(|lane| high[lane].max(at[lane])),
                    ]
                },
            )
        })
        .collect();
    boxes.sort_by(|left, right| {
        (left.as_flattened().iter().zip(right.as_flattened()))
            .map(|(left, right)| left.total_cmp(right))
            .find(|order| order.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    boxes
}

#[test]
fn a_written_file_shows_the_current_product() {
    for stated in documents() {
        for schema in [StepSchema::Ap214, StepSchema::Ap242Edition3] {
            let (step, report) = written_step(&stated.ir, schema);
            let decoded = decode_source(&step);
            let ir = decoded.ir();
            assert_eq!(
                boxes(ir, placed(&ir.current_products())),
                boxes(&stated.ir, shown(&stated.current)),
                "{} {schema:?} {:#?}",
                stated.name,
                report.losses
            );
        }
    }
}

#[test]
fn a_placement_the_document_does_not_state_is_reported() {
    let stated = documents()
        .into_iter()
        .find(|stated| stated.name == "an unstated placement")
        .expect("the document");
    let (_, report) = written_step(&stated.ir, StepSchema::Ap242Edition3);
    assert_eq!(
        (report.losses.iter())
            .filter(|loss| loss.code == StepLossCode::OccurrencePlacementUnstated.kind())
            .count(),
        1
    );
}
