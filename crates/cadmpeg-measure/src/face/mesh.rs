// SPDX-License-Identifier: Apache-2.0
//! The measurement of a face on a polygonal carrier.
//!
//! A face without loops covers its whole mesh: its area is the sum of the
//! triangle areas, its box the box of the triangle corners, and its fluxes
//! the closed-form sums over the triangles. Its region reaches a natural
//! edge of the mesh unless the mesh is closed. A face with loops has no
//! region rule: its area, box and fluxes are `region.polygonal-loops`.

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::geometry::sampled::PolygonalSurface;
use cadmpeg_ir::topology::{Coedge, Face};

use super::{
    box_value, not_computed, Boundary, FaceFlux, FaceInput, FaceReadings, FaceResult, Readings,
    Trim, Verdict,
};
use crate::canonical::Carrier;
use crate::context::{Eval, Work};
use crate::failure::{settle, Missing, Outcome};
use crate::mesh::{mesh_facts, MeshFacts};
use crate::orientation::{declared_normal, face_orientation};
use crate::reason::UnavailableReason;
use crate::report::{CarrierMeasures, FaceMeasures, FaceQuantities, RegionRule, RowPlacement};
use crate::tolerance::model_tolerance;
use crate::value::{measured, BoxKind, Errors, Method, Scalar, Unit};

/// What the measurement of a face on a polygonal carrier reads beyond the
/// face input.
pub(super) struct MeshFace<'a, 'ir> {
    pub(super) face: &'ir Face,
    pub(super) carrier: &'a Carrier<'ir>,
    pub(super) mesh: &'ir PolygonalSurface,
    pub(super) carrier_row: CarrierMeasures,
    pub(super) coedges: &'a [&'ir Coedge],
    pub(super) alpha: f64,
    pub(super) tau: f64,
}

impl<'ir> FaceInput<'_, 'ir> {
    /// Measure one face on a polygonal carrier.
    pub(super) fn measure_mesh(
        &self,
        eval: &Eval<'_, '_>,
        input: MeshFace<'_, 'ir>,
    ) -> Result<FaceResult<'ir>, ResourceLimit> {
        let MeshFace {
            face,
            carrier,
            mesh,
            carrier_row,
            coedges,
            alpha,
            tau,
        } = input;
        let id = face.id.as_str();
        let body_or_row = matches!(self.work, Work::Row | Work::Body);
        let box_work = self.work == Work::Box;
        let linear = self.owners.ir.tolerances.linear.get();
        let surface_tau = model_tolerance(
            linear,
            face.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get),
        )
        .max(carrier.fit)
        .max(
            mesh.chordal_deflection()
                .map_or(0.0, cadmpeg_ir::scalar::NonNegativeReal::get),
        );
        let placement_term = |dimension: u8, value: f64| match &self.placement {
            Ok(placement) => placement.model_term(dimension, value),
            Err(_) => 0.0,
        };
        let facts: Outcome<MeshFacts> = if face.loops.stated().next().is_some() {
            Err(Missing {
                reason: UnavailableReason::RegionPolygonalLoops,
                entity: Some(id.to_owned()),
                message: "the region that loops trim from a triangle mesh is not computed"
                    .to_owned(),
            })
        } else if !body_or_row && !box_work && self.flux_origin.is_none() {
            Err(Missing {
                reason: UnavailableReason::EvaluationWorkExhausted,
                entity: Some(id.to_owned()),
                message: "an orientation pass does not compute this quantity".to_owned(),
            })
        } else {
            match &self.placement {
                Ok(_) => settle(
                    mesh_facts(eval, mesh, carrier.placement, self.flux_origin)
                        .map_err(|failure| failure.at(id)),
                )?,
                Err(missing) => Err(missing.clone()),
            }
        };

        let area = match &facts {
            Ok(facts) => measured(
                Scalar::new(facts.area),
                Unit::SquareMillimeter,
                Method::ClosedForm,
                Errors::new(
                    0.0,
                    surface_tau * facts.area_lever + placement_term(2, facts.area),
                ),
                id,
            ),
            Err(missing) => missing.quantity(),
        };
        let (bbox, aabb) = match &facts {
            _ if !body_or_row && !box_work => (not_computed(id), None),
            Ok(facts) => (
                measured(
                    box_value(facts.aabb, BoxKind::Tight, None),
                    Unit::Millimeter,
                    Method::ClosedForm,
                    Errors::new(0.0, surface_tau),
                    id,
                ),
                Some(facts.aabb),
            ),
            Err(missing) => (missing.quantity(), None),
        };
        let flux = self.flux_origin.map(|_| match &facts {
            Ok(MeshFacts {
                flux: Some(flux), ..
            }) => Ok(FaceFlux {
                declared: *flux,
                complement: None,
            }),
            Ok(_) => Err(Missing {
                reason: UnavailableReason::AggregateMemberUnavailable,
                entity: Some(id.to_owned()),
                message: "the mesh fluxes were not computed".to_owned(),
            }),
            Err(missing) => Err(missing.clone()),
        });
        let region = facts.as_ref().ok().map(|_| RegionRule::WholeSurface);
        let natural = facts.as_ref().is_ok_and(|facts| !facts.closed);

        let lengths = self.lengths(face, coedges);
        let boundary_length = match &lengths.failure {
            None => measured(
                Scalar::new(lengths.boundary),
                Unit::Millimeter,
                lengths.method,
                Errors::new(
                    lengths.boundary_error,
                    lengths.boundary_model + placement_term(1, lengths.boundary),
                ),
                id,
            ),
            Some(missing) => missing.quantity(),
        };
        let seam_length = match &lengths.failure {
            None => measured(
                Scalar::new(lengths.seam),
                Unit::Millimeter,
                lengths.seam_method,
                Errors::new(
                    lengths.seam_error,
                    lengths.seam_model + placement_term(1, lengths.seam),
                ),
                id,
            ),
            Some(missing) => missing.quantity(),
        };
        let mut caveats = Vec::new();
        let no_boundary: Outcome<Boundary<'ir>> = Err(Missing {
            reason: UnavailableReason::RegionPolygonalLoops,
            entity: Some(id.to_owned()),
            message: "loops on a triangle mesh are not resolved".to_owned(),
        });
        let loops = self.loops(face, &no_boundary, None, &mut caveats);
        let trims = match &facts {
            Ok(_) => Some(Vec::<Trim>::new()),
            Err(_) => None,
        };

        let readings = FaceReadings {
            area: Readings::single(area),
            bbox: Readings::single(bbox),
            latitude: None,
            sweep: None,
        };
        let measures = FaceQuantities {
            area: readings.area.declared.clone(),
            boundary_length,
            seam_length,
            bbox: readings.bbox.declared.clone(),
            axial_range: None,
            axial_extent: None,
            angular_sweep: None,
            latitude_range: None,
            radius_range: None,
            u_range: None,
            v_range: None,
            region,
            loops,
        };
        let row = FaceMeasures {
            face: id.to_owned(),
            placement: RowPlacement::Model {},
            name: face.name.clone(),
            body: self.body.map(str::to_owned),
            shell: face.shell.as_str().to_owned(),
            sense: face.sense,
            carrier: carrier_row,
            measures,
            orientation: face_orientation(declared_normal(face, None), None, &[]),
            caveats,
            status: crate::report::RowStatus::Measured,
        };
        let mut result = FaceResult {
            row: Box::new(row),
            aabb,
            aabbs: [aabb, None],
            readings: Box::new(readings),
            chart: None,
            span_bases: None,
            alpha,
            tau,
            radius: None,
            flux,
            verdict: Verdict::Settled,
            natural,
            tau_b: tau.max(surface_tau),
            boundary_length: lengths.boundary,
            surface_tau,
            trims,
        };
        result.settle_reading(Verdict::Settled, None);
        Ok(result)
    }
}
