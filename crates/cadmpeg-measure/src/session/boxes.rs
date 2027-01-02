// SPDX-License-Identifier: Apache-2.0
//! Body boxes from one box pass.

use crate::{fast_map, fast_map_with_capacity, FastMap};
use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};

use super::{faces_by_inverted_boundary, placement_in, MeasureSession};
use crate::body::BodyInput;
use crate::boundary::EdgeGeometry;
use crate::context::{Eval, Work};
use crate::edges::measure_edge;
use crate::face::{FaceInput, FaceNeeds, FaceResult};
use crate::report::BodyBox;

impl<'ir> MeasureSession<'_, 'ir> {
    pub(super) fn boxes(&self, ctx: &DecodeContext<'_>) -> Result<Vec<BodyBox>, ResourceLimit> {
        let geometry = &self.input.ir.geometry;
        let pass = self.pass("measurement box allowance")?;
        let placements = self.body_placements()?;

        let mut needed_faces: BTreeSet<&'ir str> = BTreeSet::new();
        let mut needed_edges: BTreeSet<&'ir str> = BTreeSet::new();
        for body in &geometry.bodies {
            needed_faces.extend(self.owners.body_faces(body.id.as_str()));
            needed_edges.extend(self.owners.body_edges(body.id.as_str()));
        }
        for face in &needed_faces {
            if let Some(face) = self.owners.face(face) {
                needed_edges.extend(self.owners.face_edges(face));
            }
        }

        let surfaces =
            self.procedural_surfaces(&needed_faces, &needed_edges, std::iter::empty())?;
        let sampled = self.sample_procedural(ctx, surfaces)?;
        if !sampled.is_empty() {
            let prepared = MeasureSession {
                input: self.input,
                options: self.options.clone(),
                owners: self.owners.with_samples(&sampled),
            };
            return prepared.boxes_in(ctx, &pass, &placements, &needed_faces, needed_edges);
        }
        self.boxes_in(ctx, &pass, &placements, &needed_faces, needed_edges)
    }

    fn boxes_in(
        &self,
        ctx: &DecodeContext<'_>,
        pass: &crate::budget::PassAllowance,
        placements: &FastMap<&'ir str, crate::failure::Outcome<crate::cached_values::Placement>>,
        needed_faces: &BTreeSet<&'ir str>,
        needed_edges: BTreeSet<&'ir str>,
    ) -> Result<Vec<BodyBox>, ResourceLimit> {
        let geometry = &self.input.ir.geometry;
        let placement_of = |body: Option<&str>| placement_in(placements, body);

        let mut edges: FastMap<&'ir str, EdgeGeometry<'ir>> =
            fast_map_with_capacity(needed_edges.len());
        for edge_id in needed_edges {
            let Some(edge) = self.owners.edge(edge_id) else {
                continue;
            };
            let slice = pass.edge_slice();
            let eval = Eval {
                ctx,
                index: &self.owners.index,
                work: &slice,
            };
            let placement = placement_of(self.owners.edge_body(edge_id));
            edges.insert(
                edge_id,
                measure_edge(&eval, &self.owners, edge, &placement, Work::Box)?,
            );
        }

        let mut faces: FastMap<&'ir str, FaceResult<'ir>> =
            fast_map_with_capacity(needed_faces.len());
        for face_id in faces_by_inverted_boundary(&self.owners, needed_faces) {
            let Some(face) = self.owners.face(face_id) else {
                continue;
            };
            let body = self.owners.face_body(face);
            let slice = pass.face_slice();
            let eval = Eval {
                ctx,
                index: &self.owners.index,
                work: &slice,
            };
            let input = FaceInput {
                work: Work::Box,
                owners: &self.owners,
                edges: &edges,
                fidelity: None,
                body,
                placement: placement_of(body),
                flux_origin: None,
                unsummed: None,
            };
            faces.insert(face_id, input.measure(&eval, face, FaceNeeds::Report)?);
        }
        self.run_witnesses(ctx, pass, &edges, placements, &mut faces)?;

        let empty_origins = fast_map();
        let bodies = BodyInput {
            owners: &self.owners,
            faces: &faces,
            edges: &edges,
            origins: &empty_origins,
            placements,
            density: None,
        };
        Ok(geometry
            .bodies
            .iter()
            .map(|body| bodies.boxes(body))
            .collect())
    }
}
