// SPDX-License-Identifier: Apache-2.0
//! Presentation state and layer validation.

use cadmpeg_core::graph::keyed_cycles;

use super::record_finding;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::index::identities::BorrowedIdentities;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

pub(super) fn check_presentation(ids: &ModelIndex<'_>, findings: &mut Vec<Finding>) {
    let ir: &CadIr = ids.ir();
    if ir.model.presentation_layers.is_empty() {
        return;
    }
    let products = BorrowedIdentities::build(|add| {
        for item in &ir.model.product_definitions {
            add(item.id.as_str(), ());
        }
    });
    let occurrences = BorrowedIdentities::build(|add| {
        for item in &ir.model.occurrences {
            add(item.id.as_str(), ());
        }
    });
    let pmi = BorrowedIdentities::build(|add| {
        for item in &ir.model.pmi {
            add(item.id.as_str(), ());
        }
    });
    let point_clouds = BorrowedIdentities::build(|add| {
        for item in &ir.model.point_clouds {
            add(item.id.as_str(), ());
        }
    });
    let layers = BorrowedIdentities::build(|add| {
        for layer in &ir.model.presentation_layers {
            add(layer.id.as_str(), ());
        }
    });
    let mut parents = Vec::new();
    for layer in &ir.model.presentation_layers {
        if let Some(parent) = &layer.parent {
            if layers.contains(parent.as_str()) {
                parents.push((layer.id.as_str(), [parent.as_str()]));
            } else {
                record_finding(
                    findings,
                    Check::ReferentialIntegrity,
                    Severity::Error,
                    Some(layer.id.as_str()),
                    cadmpeg_ir::rule!(
                        "presentation.unresolved-presentation-layer-parent",
                        "{}",
                        "unresolved presentation-layer parent"
                    ),
                );
            }
        }
        for item in &layer.items {
            let resolved = match &item.entity {
                PresentationItem::Body { body } => {
                    ids.bodies(body.as_str(), StandardIndex).is_some()
                }
                PresentationItem::Face { face } => {
                    ids.faces(face.as_str(), StandardIndex).is_some()
                }
                PresentationItem::Edge { edge } => {
                    ids.edges(edge.as_str(), StandardIndex).is_some()
                }
                PresentationItem::Vertex { vertex } => {
                    ids.vertices(vertex.as_str(), StandardIndex).is_some()
                }
                PresentationItem::Point { point } => {
                    ids.points(point.as_str(), StandardIndex).is_some()
                }
                PresentationItem::Curve { curve } => {
                    ids.curves(curve.as_str(), StandardIndex).is_some()
                }
                PresentationItem::Surface { surface } => {
                    ids.surfaces(surface.as_str(), StandardIndex).is_some()
                }
                PresentationItem::Product { product } => products.contains(product.as_str()),
                PresentationItem::Occurrence { occurrence } => {
                    occurrences.contains(occurrence.as_str())
                }
                PresentationItem::Pmi { annotation } => pmi.contains(annotation.as_str()),
                PresentationItem::Tessellation { tessellation } => ids
                    .tessellations(tessellation.as_str(), StandardIndex)
                    .is_some(),
                PresentationItem::PointCloud { point_cloud } => {
                    point_clouds.contains(point_cloud.as_str())
                }
                PresentationItem::Source { .. } => true,
            };
            if !resolved {
                record_finding(
                    findings,
                    Check::Presentation,
                    cadmpeg_ir::report::Severity::Error,
                    Some(layer.id.as_str()),
                    cadmpeg_ir::rule!(
                        "presentation.unresolved-presentation-layer-item",
                        "{}",
                        "unresolved presentation-layer item"
                    ),
                );
            }
        }
    }
    for layer in keyed_cycles(parents).members() {
        record_finding(
            findings,
            Check::Presentation,
            Severity::Error,
            Some(layer),
            cadmpeg_ir::rule!(
                "presentation.presentation-layer-own-ancestor-through-parent",
                "presentation layer is its own ancestor through `parent`"
            ),
        );
    }
}
