// SPDX-License-Identifier: Apache-2.0
//! The walk over the cell field, living hinge, and plate joint operations.

use crate::design::ops::fabrication::{
    CellBoundary, CellField, CellShape, LivingHinge, PlateJoint, PlateJointKind, TabRelief,
    TabSlot, TabVariation,
};

walk_fields! {
    struct CellField { region, cells, web, angle, anchor, boundary, keep_out_boundary, margin, form: _, extent, targets, native_options, source_settings }
    enum CellShape { Hexagon { size }, Square { size }, Triangle { size }, Circle { size, lattice: _ }, Polygon { size, sides, lattice: _ }, Voronoi { size, seed, irregularity, corner_radius }, Profile { profile, origin, pitch, stagger, angle, alternate_mirrored: _ } }
    enum CellBoundary { Whole, Snapped { inset }, Trimmed }
    struct LivingHinge { region, slot_length, bridge, row_spacing, slot_width, angle, anchor, boundary: _, margin, targets, native_options, source_settings }
    struct PlateJoint { kind, clearance, native_options, source_settings }
    enum PlateJointKind { Finger { plates, count, inverted: _, edge_offset }, TabSlot(f0) }
    struct TabSlot { tabbed, slotted, count, spacing, tab_width, end_distance, thickness_clearance, protrusion, tip_chamfer, variation, relief }
    struct TabVariation { width, seed }
    struct TabRelief { style: _, diameter, tab_roots: _ }
}
