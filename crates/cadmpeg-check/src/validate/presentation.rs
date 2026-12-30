// SPDX-License-Identifier: Apache-2.0
//! Presentation state and layer validation.

use cadmpeg_core::graph::keyed_cycles;

use super::record_finding;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

pub(super) fn check_presentation(ids: &ModelIndex<'_>, findings: &mut Vec<Finding>) {
    let ir: &CadIr = ids.ir();
    if ir.model.presentation_layers.is_empty() {
        return;
    }
    let mut parents = Vec::new();
    for layer in &ir.model.presentation_layers {
        if let Some(parent) = &layer.parent {
            if ids
                .presentation_layers(parent.as_str(), StandardIndex)
                .is_some()
            {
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
                PresentationItem::Product { product } => ids
                    .product_definitions(product.as_str(), StandardIndex)
                    .is_some(),
                PresentationItem::Occurrence { occurrence } => ids
                    .occurrences(occurrence.as_str(), StandardIndex)
                    .is_some(),
                PresentationItem::Pmi { annotation } => {
                    ids.pmi(annotation.as_str(), StandardIndex).is_some()
                }
                PresentationItem::Tessellation { tessellation } => ids
                    .tessellations(tessellation.as_str(), StandardIndex)
                    .is_some(),
                PresentationItem::PointCloud { point_cloud } => ids
                    .point_clouds(point_cloud.as_str(), StandardIndex)
                    .is_some(),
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
