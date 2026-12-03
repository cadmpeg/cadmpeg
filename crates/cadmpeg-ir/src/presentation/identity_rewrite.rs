// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{PresentationItem, PresentationLayer};

rewrite_enum!(PresentationItem, []; {
    Body {body},
    Face {face},
    Edge {edge},
    Vertex {vertex},
    Point {point},
    Curve {curve},
    Surface {surface},
    Product {product},
    Occurrence {occurrence},
    Pmi {annotation},
    Tessellation {tessellation},
    PointCloud {point_cloud},
    Source {source_id},
});
rewrite_record!(PresentationLayer, []; {id, name, parent, description, visible, items, native_ref});

impl crate::one_zero::ZeroFree for PresentationItem {}
