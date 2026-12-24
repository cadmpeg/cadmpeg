// SPDX-License-Identifier: Apache-2.0
//! Facade-level measurement of built documents.

use crate::test_support::builders::Builder;
use cadmpeg_ir::ids::EdgeId;

mod acceptance;
mod aggregates;
mod body_boxes;
mod boundaries;
mod canal_solids;
mod closed_nurbs;
mod compare;
mod cone_apex_rings;
mod cones;
mod cube;
mod cylinders;
mod declared;
mod empty_scope;
mod extrusion;
mod findings;
mod horn_tori;
mod instances;
mod mass;
mod meshes;
mod nurbs;
mod nurbs_bands;
mod occurrences;
mod offsets;
mod pcurves;
mod pole_crossings;
mod pole_witness;
mod serialization;
mod spheres;
mod spindle_tori;
mod state_boxes;
mod surfaces;
mod tori;
mod volume;
mod witnesses;

pub(crate) mod procedural;

/// The circle of the plane `z = c` with `radius`, counterclockwise about
/// `+z`, through a new vertex on `+x`.
fn parallel(builder: &mut Builder, c: f64, radius: f64) -> EdgeId {
    let vertex = builder.vertex([radius, 0.0, c]);
    builder.circle(
        [0.0, 0.0, c],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        radius,
        &vertex,
    )
}

/// The [`parallel`] at `z` of the cone of half-angle `atan(1/2)` about `+z`
/// with its apex at the origin.
fn closed_section(builder: &mut Builder, z: f64) -> EdgeId {
    parallel(builder, z, z.abs() / 2.0)
}
