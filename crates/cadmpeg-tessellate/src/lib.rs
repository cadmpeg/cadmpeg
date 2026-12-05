// SPDX-License-Identifier: Apache-2.0
//! Display tessellation for B-rep faces in [`cadmpeg_ir::CadIr`].
//!
//! [`Tessellator`] triangulates faces one at a time in surface parameter space.
//! Loops are built from coedge pcurves when valid, falling back to inverted
//! edge-curve samples shared across adjacent faces. Triangulation refines
//! until the chordal deviation and normal-angle bounds of [`Options`] hold.
//! Each [`FaceMesh`] also carries directed parameter-space [`CoedgeTrace`]
//! polylines and the maximum boundary-to-surface deviation.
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

mod boundary;
mod count;
mod domain;
mod face;
mod plane;
mod refine;
mod surface;
mod triangulate;

pub use face::{CoedgeTrace, FaceMesh, Refusal};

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
        face::tessellate(self, face)
    }
}

#[cfg(test)]
mod integration_tests;
