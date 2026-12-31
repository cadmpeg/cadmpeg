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
mod display;
mod domain;
mod face;
mod ordered;
mod pcurve;
mod plane;
mod refine;
mod refusal;
mod surface;
mod triangulate;

/// Maximum vertex count for ear-clipping a simple non-fan polygon before
/// [`polygon`] switches to y-monotone decomposition.
pub const POLYGON_EAR_LIMIT: usize = 8192;

pub use display::display_options;
pub use face::{CoedgeTrace, FaceMesh};
pub use pcurve::DerivedPcurve;
pub use refusal::Refusal;
pub use triangulate::{bridge_holes, polygon};

/// What a decoder reports for the `count` rings that [`polygon`] returned
/// `false` for, and nothing for none.
pub fn outside_outline(count: usize) -> Option<String> {
    (count > 0).then(|| format!("{count} polygon(s) have triangles outside their outline"))
}

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::CadIr;

pub(crate) fn eval_in_slice<T, R>(
    admission: EvaluationAdmission<'_, '_>,
    work: &cadmpeg_core::decode::WorkBudget,
    eval: impl FnOnce(EvaluationAdmission<'_, '_>) -> Result<T, cadmpeg_ir::eval::EvaluationFailure<R>>,
) -> Result<Option<T>, Refusal> {
    cadmpeg_ir::eval::finite_or_refusal(admission.within_work_slice(work, eval))
        .map_err(Refusal::resource)
}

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
        let mut batch = self.batch();
        batch.sample_edges(&[face]);
        face::tessellate(batch.scope(), face)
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
        self.batch().faces_deriving(faces, derives)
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

    /// Borrows the current edge cache for a group of face calls.
    pub fn batch(&mut self) -> FaceBatch<'_, 'ir> {
        FaceBatch {
            index: &self.index,
            options: self.options,
            edges: &mut self.edges,
            admission: self.admission,
            schedule: self.schedule,
            ahead: &mut self.ahead,
        }
    }

    /// Runs independent groups of faces on forks of the write session.
    /// Each group starts with the same options. Only the edge samples are
    /// shared between groups. If a group needs an edge sampled earlier,
    /// or its fork cannot commit, replay it and the suffix in order.
    /// `run` must have no side effects outside its batch.
    pub fn map_batches<I: Sync, R: Send>(
        &mut self,
        items: &[I],
        max_inflight_weight: u64,
        weigh: impl Fn(&I) -> u64,
        run: impl Fn(&I, &mut FaceBatch<'_, 'ir>) -> R + Sync,
    ) -> Vec<R> {
        let mut results = Vec::with_capacity(items.len());
        if let EvaluationAdmission::Write(context) = self.admission {
            let index = &self.index;
            let options = self.options;
            let schedule = self.schedule;
            let inner_workers = if items.len() >= schedule.workers {
                1
            } else {
                (schedule.workers / items.len().max(1)).max(1)
            };
            let inner_schedule = cadmpeg_core::parallelism::Schedule::at_once(inner_workers);
            let forks = context.fork_each_with(
                cadmpeg_core::decode::ForkOptions {
                    workers: schedule.workers,
                    max_inflight_weight: Some(max_inflight_weight),
                },
                items,
                weigh,
                |child, item| {
                    let mut edges = boundary::EdgeCache::default();
                    let result = run(
                        item,
                        &mut FaceBatch {
                            index,
                            options,
                            admission: EvaluationAdmission::Write(child),
                            edges: &mut edges,
                            ahead: &mut ahead::Ahead::default(),
                            schedule: inner_schedule,
                        },
                    );
                    Some((result, edges))
                },
            );
            for fork in forks {
                if (!self.edges.is_empty() && self.edges.overlaps(&fork.value.1))
                    || !context.commit_fork(&fork)
                {
                    break;
                }
                self.edges.extend(fork.value.1);
                results.push(fork.value.0);
            }
        }
        for item in &items[results.len()..] {
            results.push(run(item, &mut self.batch()));
        }
        results
    }

    #[cfg(test)]
    pub(crate) fn face_within(&mut self, face: &FaceId, limit: usize) -> Result<FaceMesh, Refusal> {
        let mut batch = self.batch();
        batch.sample_edges(&[face]);
        face::tessellate_within(batch.scope(), face, limit)
    }
}

/// A group of face evaluations sharing one model, edge cache and budget.
pub struct FaceBatch<'a, 'ir> {
    index: &'a ModelIndex<'ir>,
    options: Options,
    edges: &'a mut boundary::EdgeCache,
    admission: EvaluationAdmission<'a, 'a>,
    schedule: cadmpeg_core::parallelism::Schedule,
    ahead: &'a mut ahead::Ahead,
}

impl<'ir> FaceBatch<'_, 'ir> {
    /// Sets the accuracy for subsequent calls in this batch.
    pub fn set_options(&mut self, options: Options) {
        self.options = options;
    }

    /// Evaluates the faces in order with the batch options.
    pub fn faces(&mut self, faces: &[&FaceId]) -> Vec<Result<FaceMesh, Refusal>> {
        self.faces_deriving(faces, |_| true)
    }

    /// As in [`Tessellator::faces_deriving`], select the pcurve accuracy per face.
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
                let live = ahead::FaceInputs::read(self.index, options(face), face, |edge| {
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

    fn sample_edges(&mut self, faces: &[&FaceId]) {
        let index = self.index;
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
            index: self.index,
            options: self.options,
            admission: self.admission,
            edges: self.edges,
        }
    }
}

#[cfg(test)]
mod integration_tests;
