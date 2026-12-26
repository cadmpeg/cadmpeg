// SPDX-License-Identifier: Apache-2.0
//! Geometric measurement and model-space comparison for [`cadmpeg_ir::CadIr`].
//!
//! [`Measurer`] computes carrier parameters, trimmed areas, boundary lengths,
//! bounding boxes, volumes, centroids, moments, and orientation readings across
//! bodies, faces, edges, surfaces, and assembly occurrences. Every quantity
//! carries a unit, method, numeric error bound, and model uncertainty, or an
//! unavailable status with a pinned reason code (see [`reason`]).
//!
//! [`body_boxes`] gives the box of each body of the current model, and
//! [`state_body_boxes`] the box of each body of a resolved design state.
//! [`state_document`] gives [`Measurer`] the other quantities of such a state.
//!
//! [`compare::compare`] compares two measured models without relying on entity
//! IDs. [`check_findings`] and [`declared_findings`] supply bounded geometric
//! checks for validation. Measurement acts as an oracle on decoded output; the
//! sole codec use permitted by source policy is [`body_boxes`] during Fusion
//! export.
//!
//! ```
//! use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};
//!
//! let cube = cadmpeg_ir::examples::unit_cube().expect("fixture");
//! let arena = cadmpeg_core::decode::DecodeArena::new();
//! let policy = cadmpeg_core::decode::DecodePolicy::service();
//! let ctx = cadmpeg_core::decode::DecodeContext::for_loaded_input(&arena, &policy, 0)
//!     .expect("context");
//! let input = MeasureInput { ir: &cube, fidelity: None, geometry_transferred: true };
//! let report = Measurer::new(input, MeasureOptions::default())
//!     .measure(&ctx, &Selection::default())
//!     .expect("measured");
//! let area = report.bodies()[0].area().as_ref().and_then(|area| area.measured());
//! assert!((area.expect("area").value().value.get() - 600.0).abs() < 1.0e-9);
//! ctx.finish_session().expect("session");
//! ```

mod aggregate;
mod ahead;
mod area;
mod body;
mod boundary;
mod budget;
mod canonical;
pub mod compare;
mod context;
mod declared;
mod edges;
mod eigen;
mod extent;
mod face;
mod failure;
mod flux;
mod geom;
mod instances;
mod length;
mod loss;
mod mesh;
mod occurrence;
mod orientation;
mod owners;
mod quadrature;
pub mod reason;
mod region;
pub mod report;
mod select;
mod session;
mod state;
mod surface;
mod tolerance;
mod traversal;
pub mod value;
mod visibility;
mod witness;

mod bbox;

pub use budget::{
    WorkProfile, MAX_MEASURE_PASS_WORK_PER_ITEM, MAX_MEASURE_PASS_WORK_PER_ITEM_SERVICE,
    MEASURE_PASS_WORK_FLOOR,
};

pub(crate) const MIN_PARALLEL_ITEMS: usize = 16;

pub(crate) type FastMap<K, V> = std::collections::HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;

#[inline]
pub(crate) fn fast_map<K, V>() -> FastMap<K, V> {
    std::collections::HashMap::with_hasher(cadmpeg_ir::index::FastBuildHasher::default())
}

#[inline]
pub(crate) fn fast_map_with_capacity<K, V>(capacity: usize) -> FastMap<K, V> {
    std::collections::HashMap::with_capacity_and_hasher(
        capacity,
        cadmpeg_ir::index::FastBuildHasher::default(),
    )
}
pub use declared::{declared_findings, declared_findings_with_index};
pub use select::{FaceFilter, RadiusRange, Selection, SurfaceKind};
pub use session::{
    body_boxes, check_findings, check_findings_with_index, findings, Density, MeasureError,
    MeasureInput, MeasureOptions, Measurer,
};
pub use state::{state_body_boxes, state_document};

/// Distinct bodies placed by active, non-suppressed root assembly instances.
///
/// Matches the body scope of [`Selection::instances`]: returns an empty set
/// when instance enumeration fails.
pub fn placed_instance_bodies(
    ir: &cadmpeg_ir::CadIr,
) -> std::collections::BTreeSet<cadmpeg_ir::ids::BodyId> {
    match instances::enumerate_instances(ir) {
        Ok(list) => list.into_iter().map(|inst| inst.body.clone()).collect(),
        Err(_) => std::collections::BTreeSet::new(),
    }
}

/// The bodies and the definitions that a document shows, each with its
/// placement in the space of the document.
#[derive(Debug, Clone, Default)]
pub struct Placements {
    /// Every shown instance of a body, in the order of the occurrences.
    pub bodies: Vec<(cadmpeg_ir::ids::BodyId, cadmpeg_ir::transform::Transform)>,
    /// Every shown instance of a definition, the root definitions first.
    pub definitions: Vec<(
        cadmpeg_ir::ids::ProductDefinitionId,
        cadmpeg_ir::transform::Transform,
    )>,
}

/// The placed bodies and definitions of a document. A placement that does not
/// resolve is refused with the reason.
pub fn placements(ir: &cadmpeg_ir::CadIr) -> Result<Placements, &'static str> {
    let mut definitions = Vec::new();
    let bodies = instances::enumerate_with(ir, &mut |definition, placement| {
        definitions.push((definition.clone(), placement));
    })
    .map_err(|failure| failure.message)?
    .into_iter()
    .map(|instance| (instance.body.clone(), instance.placement))
    .collect();
    Ok(Placements {
        bodies,
        definitions,
    })
}

#[cfg(test)]
mod integration_tests;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
