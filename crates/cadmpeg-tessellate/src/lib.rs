// SPDX-License-Identifier: Apache-2.0
//! Display tessellation for B-rep faces in [`cadmpeg_ir::CadIr`].
//!
//! [`Tessellator`] triangulates each face in its surface parameter space;
//! [`Tessellator::faces`] meshes several faces on worker threads.
//! Loops are built from coedge pcurves when valid, falling back to inverted
//! edge-curve samples shared across adjacent faces. Triangulation refines
//! until the chordal deviation and normal-angle bounds of [`Options`] hold.
//! Each [`FaceMesh`] also carries directed parameter-space [`CoedgeTrace`]
//! polylines, cubic [`DerivedPcurve`]s where [`Options::pcurve_tolerance`]
//! asks for them, and the maximum boundary-to-surface deviation.
//!
//! ```
//! use cadmpeg_tessellate::{Options, Tessellator};
//!
//! let cube = cadmpeg_ir::examples::unit_cube().expect("fixture");
//! let mut tessellator = Tessellator::new(&cube, Options::default());
//! let face = &cube.geometry.faces[0].id;
//! let mesh = tessellator.face(face).expect("planar face");
//! assert_eq!(mesh.triangles.len(), 2);
//! ```

mod ahead;
mod boundary;
mod count;
mod domain;
mod face;
mod ordered;
mod pcurve;
mod plane;
mod refine;
mod surface;
mod triangulate;

pub use face::{CoedgeTrace, FaceMesh, Refusal};
pub use pcurve::DerivedPcurve;

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::CadIr;

/// Accuracy and size limits of a tessellation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// Largest distance, in model length units, between a triangle and the
    /// surface, and between a boundary segment and its edge curve.
    pub chord: f64,
    /// Largest angle, in radians, between the surface normals at two
    /// vertices of one triangle, and between two consecutive boundary
    /// segments.
    pub angle: f64,
    /// Largest distance, in model length units, between a derived pcurve
    /// mapped onto the surface and its edge curve. `None` derives the pcurve
    /// at the display accuracy.
    pub pcurve_tolerance: Option<f64>,
    /// Largest vertex count of one face mesh.
    pub max_vertices: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            chord: 0.01,
            angle: 0.25,
            pcurve_tolerance: None,
            max_vertices: 200_000,
        }
    }
}

/// Tessellates the faces of one model.
pub struct Tessellator<'ir> {
    index: ModelIndex<'ir>,
    options: Options,
    edges: boundary::EdgeCache,
    admission: EvaluationAdmission<'ir, 'ir>,
    schedule: cadmpeg_core::parallelism::Schedule,
    ahead: ahead::Ahead,
}

impl<'ir> Tessellator<'ir> {
    /// A tessellator of `ir` whose evaluations run under their own limits
    /// ([`EvaluationAdmission::Standard`]).
    #[must_use]
    pub fn new(ir: &'ir CadIr, options: Options) -> Self {
        Self {
            index: ModelIndex::new_model_only(ir),
            options,
            edges: boundary::EdgeCache::default(),
            admission: EvaluationAdmission::Standard,
            schedule: cadmpeg_core::parallelism::Schedule::default(),
            ahead: ahead::Ahead::default(),
        }
    }

    /// This tessellator with each evaluation under `admission`, so that a
    /// write session's refusal refuses the faces meshed after it.
    #[must_use]
    pub fn within(mut self, admission: EvaluationAdmission<'ir, 'ir>) -> Self {
        self.admission = admission;
        self
    }

    /// The options of this tessellator.
    #[must_use]
    pub const fn options(&self) -> Options {
        self.options
    }

    /// Replaces the options for the faces tessellated next. Edge samples
    /// already taken are kept, so faces that share an edge share its
    /// samples.
    pub fn set_options(&mut self, options: Options) {
        self.options = options;
    }

    /// The mesh of face `face`.
    ///
    /// # Errors
    ///
    /// Returns the reason when the face's boundary or surface cannot be
    /// evaluated, or its domain cannot be triangulated.
    pub fn face(&mut self, face: &FaceId) -> Result<FaceMesh, Refusal> {
        self.sample_edges(&[face]);
        face::tessellate(self.scope(), face)
    }

    /// The mesh of each of `faces`, in order, as [`Self::face`] gives it.
    /// The faces mesh on [`cadmpeg_core::parallelism`] threads.
    ///
    /// A face that [`Self::mesh_ahead`] meshed under the options and edge
    /// samples this call uses is taken from there.
    pub fn faces(&mut self, faces: &[&FaceId]) -> Vec<Result<FaceMesh, Refusal>> {
        self.faces_deriving(faces, |_| true)
    }

    /// [`Self::faces`], with the pcurves of a face for which `derives`
    /// fails traced at the display accuracy, as with no
    /// [`Options::pcurve_tolerance`].
    pub fn faces_deriving(
        &mut self,
        faces: &[&FaceId],
        derives: impl Fn(&FaceId) -> bool + Sync,
    ) -> Vec<Result<FaceMesh, Refusal>> {
        self.sample_edges(faces);
        let options = self.options;
        let options = |face: &FaceId| {
            if derives(face) {
                options
            } else {
                Options {
                    pcurve_tolerance: None,
                    ..options
                }
            }
        };
        let early = faces
            .iter()
            .map(|face| {
                let (inputs, mesh) = self.ahead.faces.remove(face.as_str())?;
                let live = ahead::FaceInputs::read(&self.index, options(face), face, |edge| {
                    self.edges.get(edge)
                });
                (live.as_ref() == Some(&inputs)).then_some(mesh)
            })
            .collect();
        let scope = self.scope();
        ahead::take_or_run(
            self.schedule,
            self.admission,
            faces,
            early,
            |admission, face| {
                let scope = face::Scope {
                    admission,
                    options: options(face),
                    ..scope
                };
                face::tessellate(scope, face)
            },
        )
    }

    /// Meshes the faces of `batches`, each batch under its options, on
    /// worker threads, before the [`Self::faces`] calls that ask for them.
    /// The edges of the batches are sampled first, each under the options
    /// of the first batch that has it.
    ///
    /// A later call takes a face meshed here when it meshes the face under
    /// the same options and edge samples and, within a write session, the
    /// session admits the face's evaluations at that call. Otherwise the
    /// call meshes the face itself, so every result is the one the call
    /// gives without this one. Each call drops what the previous call
    /// meshed and no later call took.
    pub fn mesh_ahead(&mut self, batches: &[(&[&FaceId], Options)]) {
        self.ahead = ahead::Ahead::default();
        let index = &self.index;
        let mut seen = HashSet::new();
        let edges: Vec<_> = batches
            .iter()
            .flat_map(|(faces, options)| {
                faces
                    .iter()
                    .flat_map(|face| face::boundary_edges(index, face))
                    .map(|edge| (edge, [options.chord, options.angle]))
            })
            .filter(|(edge, _)| self.edges.get(&edge.id).is_none() && seen.insert(&edge.id))
            .collect();
        let sampled = ahead::run(
            self.schedule,
            self.admission,
            &edges,
            |admission, (edge, [chord, angle])| {
                boundary::samples(index, admission, *chord, *angle, edge)
            },
        );
        let mut early = ahead::Ahead {
            edges: edges
                .iter()
                .zip(sampled)
                .map(|((edge, limits), sampled)| (edge.id.as_str().to_owned(), (*limits, sampled)))
                .collect(),
            faces: HashMap::new(),
        };
        let known = |edge: &cadmpeg_ir::ids::EdgeId| {
            self.edges.get(edge).or_else(|| early.edge(edge.as_str()))
        };
        let mut seen = HashSet::new();
        let faces: Vec<_> = batches
            .iter()
            .flat_map(|(faces, options)| faces.iter().map(|face| (*face, *options)))
            .filter(|(face, _)| seen.insert(*face))
            .filter_map(|(face, options)| {
                Some((face, ahead::FaceInputs::read(index, options, face, known)?))
            })
            .collect();
        let mut view = boundary::EdgeCache::default();
        for edge in faces
            .iter()
            .flat_map(|(face, _)| face::boundary_edges(index, face))
        {
            if let Some(sampled) = known(&edge.id) {
                view.insert(&edge.id, sampled.clone());
            }
        }
        let meshed = ahead::run(
            self.schedule,
            self.admission,
            &faces,
            |admission, (face, inputs)| {
                let scope = face::Scope {
                    index,
                    options: inputs.options,
                    admission,
                    edges: &view,
                };
                face::tessellate(scope, face)
            },
        );
        early.faces = faces
            .into_iter()
            .zip(meshed)
            .map(|((face, inputs), mesh)| (face.as_str().to_owned(), (inputs, mesh)))
            .collect();
        self.ahead = early;
    }

    /// Samples each edge of `faces` that has no samples yet, taking the
    /// samples [`Self::mesh_ahead`] took to the same limits.
    fn sample_edges(&mut self, faces: &[&FaceId]) {
        let index = &self.index;
        let mut seen = HashSet::new();
        let edges: Vec<_> = faces
            .iter()
            .flat_map(|face| face::boundary_edges(index, face))
            .filter(|edge| self.edges.get(&edge.id).is_none() && seen.insert(&edge.id))
            .collect();
        let Options { chord, angle, .. } = self.options;
        let early = edges
            .iter()
            .map(|edge| {
                let (limits, sampled) = self.ahead.edges.remove(edge.id.as_str())?;
                (limits == [chord, angle]).then_some(sampled)
            })
            .collect();
        let sampled = ahead::take_or_run(
            self.schedule,
            self.admission,
            &edges,
            early,
            |admission, edge| boundary::samples(index, admission, chord, angle, edge),
        );
        for (edge, sampled) in edges.iter().zip(sampled) {
            self.edges.insert(&edge.id, sampled);
        }
    }

    fn scope(&self) -> face::Scope<'_, 'ir> {
        face::Scope {
            index: &self.index,
            options: self.options,
            admission: self.admission,
            edges: &self.edges,
        }
    }

    /// The mesh of `face` with `limit` units of evaluation work.
    #[cfg(test)]
    pub(crate) fn face_within(&mut self, face: &FaceId, limit: usize) -> Result<FaceMesh, Refusal> {
        self.sample_edges(&[face]);
        face::tessellate_within(self.scope(), face, limit)
    }
}

#[cfg(test)]
mod integration_tests;
