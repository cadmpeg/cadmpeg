// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::AttributeTarget;

rewrite_enum_identity!(AttributeTarget, []; {
    Document,
    Body(id),
    Face(id),
    Shell(id),
    Loop(id),
    Coedge(id),
    Edge(id),
    Vertex(id),
    Region(id),
    Surface(id),
    Curve(id),
    Point(id),
    Feature(id),
    Sketch(id),
    Parameter(id),
    ProductDefinition(id),
    Occurrence(id),
    Tessellation(id),
    Pmi(id),
    Drawing(id),
    Configuration(id),
    Record { arena, id },
});
