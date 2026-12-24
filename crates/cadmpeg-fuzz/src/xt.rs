// SPDX-License-Identifier: Apache-2.0
//! `()`-returning wrappers over the shared Parasolid XT parsers.
//!
//! Each wrapper feeds arbitrary bytes to one shared parser and discards the
//! result. The host supplies the fixed-record layout, the missing-tolerance
//! sentinel, the stream kind, and the chart point layout; the wrappers read no
//! host layout constants.

use cadmpeg_parasolid::xt::carrier::{self, intersection::ChartPointLayout, nurbs};
use cadmpeg_parasolid::xt::node_kind::NodeKind;
use cadmpeg_parasolid::xt::record::FixedLayout;
use cadmpeg_parasolid::xt::topology::{self, Graph};
use cadmpeg_parasolid::xt::XtKind;

/// Exercise analytic point extraction.
pub fn geometry_points(data: &[u8], layout: &dyn FixedLayout) {
    for node in Graph::parse(data, layout).nodes() {
        // discarded-value: fuzz the point reading without using its value.
        let _ = node.point_position();
    }
}

/// Exercise analytic curve extraction.
pub fn geometry_curves(data: &[u8], layout: &dyn FixedLayout) {
    for node in Graph::parse(data, layout).nodes() {
        // discarded-value: fuzz the curve reading without using its value.
        let _ = node.curve_geometry();
    }
}

/// Exercise analytic surface extraction.
pub fn geometry_surfaces(data: &[u8], layout: &dyn FixedLayout) {
    for node in Graph::parse(data, layout).nodes() {
        // discarded-value: fuzz the surface reading without using its value.
        let _ = node.surface_geometry();
    }
}

/// Exercise surface-intersection chart decoding.
pub fn intersection(
    data: &[u8],
    layout: &dyn FixedLayout,
    kind: XtKind,
    point_layout: ChartPointLayout,
) {
    if let Ok(curves) = carrier::intersection::curves(layout, data, kind, point_layout) {
        for curve in curves {
            // discarded-value: fuzz decoded curve fields without using their values.
            let _ = (curve.references, curve.pos);
        }
    }
}

/// Exercise NURBS curve extraction.
pub fn nurbs_curves(data: &[u8], layout: &dyn FixedLayout) {
    let graph = Graph::parse(data, layout);
    drop(nurbs::parse_with_graph(layout, data, &graph).curves);
}

/// Exercise NURBS surface extraction.
pub fn nurbs_surfaces(data: &[u8], layout: &dyn FixedLayout) {
    let graph = Graph::parse(data, layout);
    drop(nurbs::parse_with_graph(layout, data, &graph).surfaces);
}

/// Exercise Parasolid topology parsing.
pub fn topology(data: &[u8], layout: &dyn FixedLayout, kind: XtKind) {
    let graph = Graph::parse(data, layout);
    for node in graph.of_kind(NodeKind::Body) {
        // discarded-value: fuzz this bounded node read without using its value.
        let _ = node.byte_at(0);
        // discarded-value: fuzz this bounded scalar read without using its value.
        let _ = node.f64_at(0);
    }
    drop(topology::composite_curves(data, layout));
    drop(topology::declared_composite_curves(data, layout, kind));
    drop(topology::blend_surfaces(data, layout));
    drop(topology::offset_surfaces(data, layout));
    drop(topology::surface_curves(data, layout));
    drop(topology::trimmed_curves(data, layout));
}

#[cfg(all(test, feature = "nx"))]
mod tests {
    use cadmpeg_codec_nx::fuzz::{xt_kind, xt_layout};
    use cadmpeg_parasolid::xt::carrier::intersection::ChartPointLayout;

    #[test]
    fn wrappers_accept_empty() {
        let layout = xt_layout();
        super::geometry_points(&[], layout);
        super::geometry_curves(&[], layout);
        super::geometry_surfaces(&[], layout);
        super::intersection(&[], layout, xt_kind(&[]), ChartPointLayout::Xyz3);
        super::nurbs_curves(&[], layout);
        super::nurbs_surfaces(&[], layout);
        super::topology(&[], layout, xt_kind(&[]));
    }
}
