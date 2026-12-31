// SPDX-License-Identifier: Apache-2.0
//! Geometry carriers: analytic surfaces, analytic curves, NURBS, and pcurves.
//!
//! Carriers are stored in their own arenas and referenced by id from the
//! topology graph (a face references a [`Surface`], an edge a [`Curve`], a
//! coedge a [`pcurve::Pcurve`]). One carrier may therefore support several topological
//! entities.

use crate::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId, UnknownId};
use crate::math::Point3;
use crate::provenance::SourceObjectAssociation;
use crate::scalar::DirectedParameterRange;
use crate::scalar::FiniteReal;
use crate::scalar::{FinitePoint3, UnitVector3};
use crate::transform::Transform;
use analytic::{
    CircleCurve, ConeSurface, CylinderSurface, DegenerateCurve, EllipseCurve, HyperbolaCurve,
    LineCurve, ParabolaCurve, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_derive::DeserializeName;
use intersection_curves::IntcurveSupportContext;
use legacy_cache::{CacheContractError, FitTolerance, LegacyCache};
use nurbs::{NurbsCurve, NurbsSurface};
use pcurve::PcurveGeometry;
use procedural_curves::ProceduralCurveDefinition;
use procedural_surfaces::ProceduralSurfaceDefinition;
use revision_forms::RevisionSurfaceForm;
use sampled::{PolygonalSurface, PolylineCurve};
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub mod blends;
pub mod curve_offsets;
pub mod deformable_surfaces;
pub mod helix;
pub mod intersection_curves;
pub mod laws;
pub mod legacy_cache;
pub mod lofts;
pub mod procedural_curves;
pub mod procedural_surfaces;
pub mod revision_forms;
pub mod skin_surfaces;
pub mod surface_curves;
pub mod sweep_surfaces;
pub mod tsplines;
pub mod variable_blends;

pub mod analytic;
pub mod isoline;
pub mod nurbs;
pub mod pcurve;
#[doc(hidden)]
pub mod periods;
pub mod placement;
pub mod revolved;
pub mod sampled;
pub mod scaling;
pub mod section;

/// Checked procedural curve payloads.
pub mod curve_payloads;
mod lanes;
/// Checked procedural surface payloads.
pub mod surface_payloads;

/// Greatest number of nesting carriers the IR admits over one geometry leaf.
///
/// A nesting carrier holds its basis inline in a `Box` rather than by arena id:
/// [`PlacedSurface`], [`PlacedCurve`], and a pcurve's
/// [`PlacedPcurve`](pcurve::PlacedPcurve),
/// [`TrimmedPcurve`](pcurve::TrimmedPcurve) and
/// [`OffsetPcurve`](pcurve::OffsetPcurve). Each one's `try_new` refuses a
/// result past this depth and stores the depth it holds, so no value of the
/// three carriers nests deeper however it was built or deserialized, and every
/// consumer that reads through a basis is bounded without a check of its own.
// resource-cap: MAX_GEOMETRY_NESTING = 1
pub const MAX_GEOMETRY_NESTING: usize = 256;

/// The constructor, accessors and wire admission of a placement of an inline
/// basis carrier.
macro_rules! placed_carrier {
    ($placed:ident($basis:ty, $transform:ty) from $wire:ident) => {
        impl $placed {
            /// Place a basis, refusing a chain past
            /// [`MAX_GEOMETRY_NESTING`](crate::geometry::MAX_GEOMETRY_NESTING).
            ///
            /// # Errors
            ///
            /// Refuses a basis already at the bound, whose placement would
            /// produce a carrier one deeper than the IR admits.
            pub fn try_new(
                basis: Box<$basis>,
                transform: $transform,
            ) -> Result<Self, &'static str> {
                let depth = crate::geometry::depth_above(basis.nesting_depth()).ok_or(concat!(
                    stringify!($placed),
                    ".basis nests past the admitted inline basis depth"
                ))?;
                Ok(Self {
                    basis,
                    transform,
                    depth,
                })
            }

            /// Return the basis.
            #[must_use]
            pub const fn basis(&self) -> &$basis {
                &self.basis
            }

            /// Return the transform.
            #[must_use]
            pub const fn transform(&self) -> &$transform {
                &self.transform
            }
        }

        impl TryFrom<$wire> for $placed {
            type Error = &'static str;
            fn try_from(wire: $wire) -> Result<Self, Self::Error> {
                Self::try_new(wire.basis, wire.transform)
            }
        }
    };
}
pub(crate) use placed_carrier;

/// Edits a copy of `value` and stores it, unless the edit refuses.
fn edit_atomically<T: Clone, E>(
    value: &mut T,
    edit: impl FnOnce(&mut T) -> Result<(), E>,
) -> Result<(), E> {
    let mut candidate = value.clone();
    edit(&mut candidate)?;
    *value = candidate;
    Ok(())
}

/// The depth of a carrier over a basis of depth `basis`, or `None` past
/// [`MAX_GEOMETRY_NESTING`].
pub(crate) fn depth_above(basis: usize) -> Option<usize> {
    basis
        .checked_add(1)
        .filter(|depth| *depth <= MAX_GEOMETRY_NESTING)
}

/// Admitted conditional flag shapes in the pre-revision offset-surface layout.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub enum LegacyExtensionFlags {
    /// The compact `offsur` layout has no extension flag.
    Absent {},
    /// The extension gate is false, so no dependent flags follow it.
    Disabled {},
    /// The extension gate is true and carries its required flag and optional
    /// later-revision flag.
    Enabled {
        /// Required flag following the true extension gate.
        secondary: bool,
        /// Optional flag admitted by the later legacy layout.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_tertiary"
        )]
        tertiary: Option<bool>,
    },
}

/// Mutually exclusive pre-revision and revision-gated offset layouts.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(bound = "R: JsonSchema + Serialize"))]
#[derive(cadmpeg_derive::Identities, cadmpeg_derive::LaneRecord)]
pub enum OffsetAsm<R = f64> {
    /// Pre-revision record.
    Legacy {
        /// ASM code of the U sense slot.
        u_sense: i64,
        /// ASM code of the V sense slot.
        v_sense: i64,
        /// Conditional flag sequence in its positional wire form.
        flags: LegacyExtensionFlags,
        /// Solved-cache fit contract this layout states itself.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_cache"
        )]
        cache: Option<LegacyCache>,
    },
    /// Revision-gated record with the required four-boolean carrier run, whose
    /// first two booleans take the place of the sense codes.
    Revision {
        /// Revision-gated form whose carrier run is exactly four booleans.
        form: Box<RevisionSurfaceForm<[bool; 4], R>>,
    },
}

/// Analytic, NURBS, or opaque surface geometry established without a
/// construction.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum SolvedSurfaceGeometry {
    /// Infinite plane through `origin` with the given `normal`.
    Plane(PlaneSurface),
    /// Right circular cylinder of the given `radius` about the axis line.
    Cylinder(CylinderSurface),
    /// Right elliptical cone. `radius` is the major radius at `origin`;
    /// `ratio` is the minor-to-major radius ratio; `half_angle` is the major
    /// half-angle between the axis and the cone surface, in radians.
    Cone(ConeSurface),
    /// Sphere.
    Sphere(SphereSurface),
    /// Torus. `major_radius` is the distance from `center` to the tube center;
    /// `minor_radius` is the tube radius.
    Torus(TorusSurface),
    /// Free-form NURBS surface.
    Nurbs(NurbsSurface),
    /// Source-native polygonal surface with an explicit chordal error bound.
    Polygonal(PolygonalSurface),
    /// Exact affine placement of an inline basis surface.
    Transformed(PlacedSurface),
    /// Surface geometry that has no typed neutral representation.
    ///
    /// `record` links to retained source bytes when available.
    ///
    /// A [`Surface`] carrying this variant should have entity exactness
    /// [`Exactness::Unknown`](crate::provenance::Exactness::Unknown) in the
    /// document's [`Annotations`](crate::annotations::Annotations): the shape was
    /// not established, so nothing about it is byte-exact or derived.
    Unknown {
        /// Link to the preserved raw record, when the decoder kept the bytes.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_record"
        )]
        record: Option<UnknownId>,
    },
}

/// Calls `visit` with the identity of each carrier and construction among the
/// four arenas that links a kept source record, and with that link.
pub fn visit_record_links(
    surfaces: &mut [Surface],
    curves: &mut [Curve],
    procedural_curves: &mut [ProceduralCurve],
    procedural_surfaces: &mut [ProceduralSurface],
    mut visit: impl FnMut(&str, &mut Option<UnknownId>),
) {
    for surface in surfaces {
        if let Some(record) = surface.geometry.record_link_mut() {
            visit(surface.id.as_str(), record);
        }
    }
    for curve in curves {
        if let Some(record) = curve.geometry.record_link_mut() {
            visit(curve.id.as_str(), record);
        }
    }
    for procedural in procedural_curves {
        let carrier = procedural.id.clone();
        procedural.edit_definition(|definition| {
            if let Some(record) = definition.record_link_mut() {
                visit(carrier.as_str(), record);
            }
        });
    }
    for procedural in procedural_surfaces {
        let carrier = procedural.id.clone();
        procedural.edit_definition(|definition| {
            if let Some(record) = definition.record_link_mut() {
                visit(carrier.as_str(), record);
            }
        });
    }
}

impl SolvedSurfaceGeometry {
    /// The link to a kept source record that an unknown surface holds, also
    /// under placements, to change it.
    pub fn record_link_mut(&mut self) -> Option<&mut Option<UnknownId>> {
        match self {
            Self::Unknown { record } => Some(record),
            Self::Transformed(placed) => placed.basis.record_link_mut(),
            _ => None,
        }
    }

    pub(crate) fn is_stated(&self) -> bool {
        !matches!(self.unplaced(), Self::Unknown { record: None })
    }

    #[must_use]
    pub(crate) const fn nesting_depth(&self) -> usize {
        match self {
            Self::Transformed(placed) => placed.depth,
            Self::Plane(_)
            | Self::Cylinder(_)
            | Self::Cone(_)
            | Self::Sphere(_)
            | Self::Torus(_)
            | Self::Nurbs(_)
            | Self::Polygonal(_)
            | Self::Unknown { .. } => 0,
        }
    }

    /// `"plane"`, `"cylinder"`, or `"cone"` where this carrier is one through
    /// every placement: a surface no face covers whole, so a face on it states
    /// a loop (part 10, Topology and model records).
    #[must_use]
    pub fn plane_cylinder_or_cone(&self) -> Option<&'static str> {
        match self {
            Self::Plane(_) => Some("plane"),
            Self::Cylinder(_) => Some("cylinder"),
            Self::Cone(_) => Some("cone"),
            Self::Transformed(placed) => placed.basis().plane_cylinder_or_cone(),
            Self::Sphere(_)
            | Self::Torus(_)
            | Self::Nurbs(_)
            | Self::Polygonal(_)
            | Self::Unknown { .. } => None,
        }
    }

    /// Whether this carrier is a sphere or a torus through every placement.
    /// A face can cover one whole, so a face on it that states no loop closes.
    #[must_use]
    pub fn sphere_or_torus(&self) -> bool {
        match self {
            Self::Sphere(_) | Self::Torus(_) => true,
            Self::Transformed(placed) => placed.basis().sphere_or_torus(),
            Self::Plane(_)
            | Self::Cylinder(_)
            | Self::Cone(_)
            | Self::Nurbs(_)
            | Self::Polygonal(_)
            | Self::Unknown { .. } => false,
        }
    }

    /// A point and the direction of the axis that a cylinder, a cone or a
    /// torus turns about.
    #[must_use]
    pub const fn revolution_axis(&self) -> Option<(FinitePoint3, UnitVector3)> {
        let (origin, frame) = match self {
            Self::Cylinder(cylinder) => (cylinder.origin(), cylinder.frame()),
            Self::Cone(cone) => (cone.origin(), cone.frame()),
            Self::Torus(torus) => (torus.center(), torus.frame()),
            Self::Plane(_)
            | Self::Sphere(_)
            | Self::Nurbs(_)
            | Self::Polygonal(_)
            | Self::Transformed(_)
            | Self::Unknown { .. } => return None,
        };
        Some((origin, *frame.axis()))
    }
}

/// Reduces a carrier to what was read (§3.3) and gives the solved carrier that
/// replaces it, if any. `cache` is the cache slot of a procedural carrier and
/// absent for a solved one. `construction` states whether the procedural
/// construction is dropped, and `held` whether the geometry held besides that
/// construction needs a dropped record. A procedural carrier whose construction
/// stays loses its cache where the cache needs a dropped record. One whose
/// construction is dropped is its cache where the cache needs none, and
/// `unknown` otherwise. A solved carrier that needs a dropped record is
/// `unknown`.
fn released_carrier<S>(
    cache: Option<&mut Option<S>>,
    unknown: S,
    construction: bool,
    held: bool,
) -> Option<S> {
    match cache {
        Some(cache) if construction => Some(cache.take().filter(|_| !held).unwrap_or(unknown)),
        Some(cache) => {
            if held {
                *cache = None;
            }
            None
        }
        None => held.then_some(unknown),
    }
}

/// Exact affine placement of an inline basis surface.
///
/// `try_new` is the only constructor and refuses a chain deeper than
/// [`MAX_GEOMETRY_NESTING`], so no [`SolvedSurfaceGeometry`] value nests past
/// the bound however it was built or read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "PlacedSurfaceWire")]
#[derive(cadmpeg_derive::Identities)]
pub struct PlacedSurface {
    basis: Box<SolvedSurfaceGeometry>,
    transform: Transform,
    #[serde(skip)]
    depth: usize,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct PlacedSurfaceWire {
    /// Unplaced basis geometry with unchanged parameterization.
    basis: Box<SolvedSurfaceGeometry>,
    /// Affine map from basis coordinates to model coordinates.
    transform: Transform,
}

placed_carrier!(PlacedSurface(SolvedSurfaceGeometry, Transform) from PlacedSurfaceWire);

impl PlacedSurface {
    /// Replace the transform. The basis chain, and so the depth, is unchanged.
    pub const fn set_transform(&mut self, transform: Transform) {
        self.transform = transform;
    }
}

/// Analytic, NURBS, procedural, or opaque surface geometry.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum SurfaceGeometry {
    /// Exact surface defined by a procedural construction in the same model.
    Procedural {
        /// Construction that produces this carrier.
        construction: ProceduralSurfaceId,
        /// Solved carrier geometry retained from the source cache.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_surface_geometry_cache"
        )]
        cache: Option<SolvedSurfaceGeometry>,
    },
    /// A carrier whose shape is established without a construction.
    Solved(SolvedSurfaceGeometry),
}

impl SurfaceGeometry {
    /// [`SolvedSurfaceGeometry::record_link_mut`] of the solved surface, or of the
    /// cache of a procedural one.
    pub fn record_link_mut(&mut self) -> Option<&mut Option<UnknownId>> {
        match self {
            Self::Solved(solved)
            | Self::Procedural {
                cache: Some(solved),
                ..
            } => solved.record_link_mut(),
            Self::Procedural { cache: None, .. } => None,
        }
    }

    /// Construction that owns this carrier, when it is procedural.
    #[must_use]
    pub const fn procedural_construction(&self) -> Option<&ProceduralSurfaceId> {
        match self {
            Self::Procedural { construction, .. } => Some(construction),
            Self::Solved(_) => None,
        }
    }

    /// States this carrier in the form that holds only what was read
    /// (§3.3), by [`released_carrier`].
    pub(crate) fn release(&mut self, construction: bool, held: bool) {
        let cache = match self {
            Self::Procedural { cache, .. } => Some(cache),
            Self::Solved(_) => None,
        };
        let unknown = SolvedSurfaceGeometry::Unknown { record: None };
        if let Some(solved) = released_carrier(cache, unknown, construction, held) {
            *self = Self::Solved(solved);
        }
    }

    /// Solved carrier retained from the source cache, when this carrier is
    /// procedural.
    #[must_use]
    pub const fn solved_cache(&self) -> Option<&SolvedSurfaceGeometry> {
        match self {
            Self::Procedural { cache, .. } => cache.as_ref(),
            Self::Solved(_) => None,
        }
    }

    /// Geometry that evaluates this carrier without following a construction.
    #[must_use]
    pub const fn solved(&self) -> Option<&SolvedSurfaceGeometry> {
        match self {
            Self::Procedural { cache, .. } => cache.as_ref(),
            Self::Solved(geometry) => Some(geometry),
        }
    }
}

/// An identified surface carrier.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    Deserialize,
    cadmpeg_derive::StructuralOrd,
    cadmpeg_derive::New,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct Surface {
    /// Arena id.
    pub id: SurfaceId,
    /// Surface shape.
    pub geometry: SurfaceGeometry,
    /// Native source-object identity and effective display metadata.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_object"
    )]
    pub source_object: Option<SourceObjectAssociation>,
}

entity_schema!(Surface, Surface);

/// The analytic or free-form shape of a 3D curve carrier established without a
/// construction.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum SolvedCurveGeometry {
    /// Infinite line.
    Line(LineCurve),
    /// Full circle.
    Circle(CircleCurve),
    /// Ellipse.
    Ellipse(EllipseCurve),
    /// Parabola in STEP conic form.
    Parabola(ParabolaCurve),
    /// Hyperbola in STEP conic form.
    Hyperbola(HyperbolaCurve),
    /// A curve collapsed to one model-space point at a topological singularity.
    Degenerate(DegenerateCurve),
    /// Ordered child curves joined into one bounded carrier.
    Composite {
        /// Ordered curve uses and their continuity contracts.
        segments: CompositeCurveSegments,
        /// Whether the source classifies the complete curve as self-intersecting.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_self_intersect"
        )]
        self_intersect: Option<bool>,
    },
    /// Free-form NURBS curve.
    Nurbs(NurbsCurve),
    /// Source-native polyline with an explicit chordal error bound.
    Polyline(PolylineCurve),
    /// Exact affine placement of an inline basis curve.
    Transformed(PlacedCurve),
    /// Native curve carrier whose shape is not decoded.
    Unknown {
        /// Retained native record containing the curve carrier.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_record"
        )]
        record: Option<UnknownId>,
    },
}

impl SolvedCurveGeometry {
    /// The link to a kept source record that an unknown curve holds, also
    /// under placements, to change it.
    pub fn record_link_mut(&mut self) -> Option<&mut Option<UnknownId>> {
        match self {
            Self::Unknown { record } => Some(record),
            Self::Transformed(placed) => placed.basis.record_link_mut(),
            _ => None,
        }
    }

    pub(crate) fn is_stated(&self) -> bool {
        !matches!(self.unplaced(), Self::Unknown { record: None })
    }

    #[must_use]
    pub(crate) const fn nesting_depth(&self) -> usize {
        match self {
            Self::Transformed(placed) => placed.depth,
            Self::Line(_)
            | Self::Circle(_)
            | Self::Ellipse(_)
            | Self::Parabola(_)
            | Self::Hyperbola(_)
            | Self::Degenerate(_)
            | Self::Composite { .. }
            | Self::Nurbs(_)
            | Self::Polyline(_)
            | Self::Unknown { .. } => 0,
        }
    }

    /// The canonical interval of one traversal of this carrier as a closed
    /// curve: one revolution `[0, 2π]` of a circle or an ellipse, and the
    /// effective knot domain of a clamped or periodic NURBS curve. A placement
    /// keeps the interval of its basis. The carrier closes over the interval
    /// only where both ends evaluate to one point, so a closed edge with no
    /// stored range traverses this interval when its vertex lies at both ends.
    #[must_use]
    pub fn closed_traversal_range(&self) -> Option<crate::scalar::IncreasingParameterInterval> {
        match self.unplaced() {
            Self::Circle(_) | Self::Ellipse(_) => {
                crate::scalar::IncreasingParameterInterval::new([0.0, std::f64::consts::TAU])
            }
            Self::Nurbs(nurbs) => crate::geometry::nurbs::nurbs_curve_parameter_domain(nurbs),
            Self::Line(_)
            | Self::Parabola(_)
            | Self::Hyperbola(_)
            | Self::Degenerate(_)
            | Self::Composite { .. }
            | Self::Polyline(_)
            | Self::Transformed(_)
            | Self::Unknown { .. } => None,
        }
    }

    /// The [closed traversal](Self::closed_traversal_range) of a curve that
    /// repeats with it: a circle, an ellipse or a periodic NURBS curve, at any
    /// placement.
    #[must_use]
    pub fn period(&self) -> Option<crate::scalar::IncreasingParameterInterval> {
        match self.unplaced() {
            Self::Circle(_) | Self::Ellipse(_) => self.closed_traversal_range(),
            Self::Nurbs(nurbs) if nurbs.periodic() => self.closed_traversal_range(),
            _ => None,
        }
    }

    /// The point of a degenerate curve, at any placement.
    #[must_use]
    pub fn single_point(&self) -> Option<Point3> {
        match self {
            Self::Degenerate(degenerate) => Some(degenerate.point().get()),
            Self::Transformed(placed) => placed
                .transform()
                .apply_point(placed.basis().single_point()?)
                .map(FinitePoint3::get),
            _ => None,
        }
    }
}

/// Exact affine placement of an inline basis curve.
///
/// `try_new` is the only constructor and refuses a chain deeper than
/// [`MAX_GEOMETRY_NESTING`], so no [`SolvedCurveGeometry`] value nests past the
/// bound however it was built or read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "PlacedCurveWire")]
#[derive(cadmpeg_derive::Identities)]
pub struct PlacedCurve {
    basis: Box<SolvedCurveGeometry>,
    transform: Transform,
    #[serde(skip)]
    depth: usize,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct PlacedCurveWire {
    /// Unplaced basis geometry with unchanged parameterization.
    basis: Box<SolvedCurveGeometry>,
    /// Affine map from basis coordinates to model coordinates.
    transform: Transform,
}

placed_carrier!(PlacedCurve(SolvedCurveGeometry, Transform) from PlacedCurveWire);

impl PlacedCurve {
    /// Replace the transform. The basis chain, and so the depth, is unchanged.
    pub const fn set_transform(&mut self, transform: Transform) {
        self.transform = transform;
    }
}

/// A curve carrier held outside a `Topology`: a leaf carrier, or an inline
/// placement of one. It names no record.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum InlineCurve {
    /// Infinite line.
    Line(LineCurve),
    /// Full circle.
    Circle(CircleCurve),
    /// Ellipse.
    Ellipse(EllipseCurve),
    /// Parabola in STEP conic form.
    Parabola(ParabolaCurve),
    /// Hyperbola in STEP conic form.
    Hyperbola(HyperbolaCurve),
    /// Free-form NURBS curve.
    Nurbs(NurbsCurve),
    /// Source-native polyline with an explicit chordal error bound.
    Polyline(PolylineCurve),
    /// Exact affine placement of an inline basis curve.
    Transformed {
        /// Unplaced basis geometry with unchanged parameterization.
        basis: Box<InlineCurve>,
        /// Affine map from basis coordinates to model coordinates.
        transform: Transform,
    },
}

pub(crate) enum CurveLeafMut<'a> {
    Line(&'a mut LineCurve),
    Circle(&'a mut CircleCurve),
    Ellipse(&'a mut EllipseCurve),
    Parabola(&'a mut ParabolaCurve),
    Hyperbola(&'a mut HyperbolaCurve),
    Nurbs(&'a mut NurbsCurve),
    Polyline(&'a mut PolylineCurve),
}

pub(crate) enum SurfaceLeafMut<'a> {
    Plane(&'a mut PlaneSurface),
    Cylinder(&'a mut CylinderSurface),
    Cone(&'a mut ConeSurface),
    Sphere(&'a mut SphereSurface),
    Torus(&'a mut TorusSurface),
    Nurbs(&'a mut NurbsSurface),
    Polygonal(&'a mut PolygonalSurface),
}

macro_rules! impl_leaf_mut {
    ($enum:ident -> $leaf:ident { $($variant:ident),* $(,)? }) => {
        impl $enum {
            pub(crate) fn leaf_mut(&mut self) -> Option<$leaf<'_>> {
                Some(match self {
                    $(Self::$variant(value) => $leaf::$variant(value),)*
                    _ => return None,
                })
            }
        }
    };
}

impl_leaf_mut!(SolvedCurveGeometry -> CurveLeafMut { Line, Circle, Ellipse, Parabola, Hyperbola, Nurbs, Polyline });
impl_leaf_mut!(InlineCurve -> CurveLeafMut { Line, Circle, Ellipse, Parabola, Hyperbola, Nurbs, Polyline });

macro_rules! impl_open_carrier {
    ($enum:ident) => {
        impl $enum {
            /// Whether the carrier under every placement is a line, parabola,
            /// or hyperbola, which has no finite domain without a stated range.
            #[must_use]
            pub fn is_open(&self) -> bool {
                matches!(
                    self.unplaced(),
                    Self::Line(_) | Self::Parabola(_) | Self::Hyperbola(_)
                )
            }
        }
    };
}

impl_open_carrier!(SolvedCurveGeometry);
impl_open_carrier!(InlineCurve);

impl InlineCurve {
    /// The carrier under every placement of this one.
    #[must_use]
    pub fn unplaced(&self) -> &Self {
        let mut current = self;
        while let Self::Transformed { basis, .. } = current {
            current = basis;
        }
        current
    }

    /// The inline form of a solved curve. A degenerate, composite or unknown
    /// curve has none.
    #[must_use]
    pub fn from_solved(curve: &SolvedCurveGeometry) -> Option<Self> {
        match curve {
            SolvedCurveGeometry::Line(c) => Some(Self::Line(*c)),
            SolvedCurveGeometry::Circle(c) => Some(Self::Circle(*c)),
            SolvedCurveGeometry::Ellipse(c) => Some(Self::Ellipse(*c)),
            SolvedCurveGeometry::Parabola(c) => Some(Self::Parabola(*c)),
            SolvedCurveGeometry::Hyperbola(c) => Some(Self::Hyperbola(*c)),
            SolvedCurveGeometry::Nurbs(c) => Some(Self::Nurbs(c.clone())),
            SolvedCurveGeometry::Polyline(c) => Some(Self::Polyline(c.clone())),
            SolvedCurveGeometry::Transformed(placed) => Some(Self::Transformed {
                basis: Box::new(Self::from_solved(placed.basis())?),
                transform: *placed.transform(),
            }),
            SolvedCurveGeometry::Degenerate(_)
            | SolvedCurveGeometry::Composite { .. }
            | SolvedCurveGeometry::Unknown { .. } => None,
        }
    }
}

/// A surface carrier held outside a `Topology`: a leaf carrier, or an inline
/// placement of one. It names no record.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum InlineSurface {
    /// Infinite plane.
    Plane(PlaneSurface),
    /// Right circular cylinder.
    Cylinder(CylinderSurface),
    /// Right elliptical cone.
    Cone(ConeSurface),
    /// Sphere.
    Sphere(SphereSurface),
    /// Torus.
    Torus(TorusSurface),
    /// Free-form NURBS surface.
    Nurbs(NurbsSurface),
    /// Source-native polygonal surface with an explicit chordal error bound.
    Polygonal(PolygonalSurface),
    /// Exact affine placement of an inline basis surface.
    Transformed {
        /// Unplaced basis geometry with unchanged parameterization.
        basis: Box<InlineSurface>,
        /// Affine map from basis coordinates to model coordinates.
        transform: Transform,
    },
}

impl_leaf_mut!(SolvedSurfaceGeometry -> SurfaceLeafMut { Plane, Cylinder, Cone, Sphere, Torus, Nurbs, Polygonal });
impl_leaf_mut!(InlineSurface -> SurfaceLeafMut { Plane, Cylinder, Cone, Sphere, Torus, Nurbs, Polygonal });

impl InlineSurface {
    /// The inline form of a solved surface. An unknown surface has none.
    #[must_use]
    pub fn from_solved(surface: &SolvedSurfaceGeometry) -> Option<Self> {
        match surface {
            SolvedSurfaceGeometry::Plane(s) => Some(Self::Plane(*s)),
            SolvedSurfaceGeometry::Cylinder(s) => Some(Self::Cylinder(*s)),
            SolvedSurfaceGeometry::Cone(s) => Some(Self::Cone(*s)),
            SolvedSurfaceGeometry::Sphere(s) => Some(Self::Sphere(*s)),
            SolvedSurfaceGeometry::Torus(s) => Some(Self::Torus(*s)),
            SolvedSurfaceGeometry::Nurbs(s) => Some(Self::Nurbs(s.clone())),
            SolvedSurfaceGeometry::Polygonal(s) => Some(Self::Polygonal(s.clone())),
            SolvedSurfaceGeometry::Transformed(placed) => Some(Self::Transformed {
                basis: Box::new(Self::from_solved(placed.basis())?),
                transform: *placed.transform(),
            }),
            SolvedSurfaceGeometry::Unknown { .. } => None,
        }
    }
}

/// The analytic, free-form, procedural, or opaque shape of a 3D curve carrier.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    cadmpeg_derive::DeserializeTagged,
    cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum CurveGeometry {
    /// Exact curve defined by a procedural construction in the same model.
    Procedural {
        /// Construction that produces this carrier.
        construction: ProceduralCurveId,
        /// Solved carrier geometry retained from the source cache.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_curve_geometry_cache"
        )]
        cache: Option<SolvedCurveGeometry>,
    },
    /// A carrier whose shape is established without a construction.
    Solved(SolvedCurveGeometry),
}

impl CurveGeometry {
    /// [`SolvedCurveGeometry::record_link_mut`] of the solved curve, or of the
    /// cache of a procedural one.
    pub fn record_link_mut(&mut self) -> Option<&mut Option<UnknownId>> {
        match self {
            Self::Solved(solved)
            | Self::Procedural {
                cache: Some(solved),
                ..
            } => solved.record_link_mut(),
            Self::Procedural { cache: None, .. } => None,
        }
    }

    /// Construction that owns this carrier, when it is procedural.
    #[must_use]
    pub const fn procedural_construction(&self) -> Option<&ProceduralCurveId> {
        match self {
            Self::Procedural { construction, .. } => Some(construction),
            Self::Solved(_) => None,
        }
    }

    /// States this carrier in the form that holds only what was read
    /// (§3.3), by [`released_carrier`].
    pub(crate) fn release(&mut self, construction: bool, held: bool) {
        let cache = match self {
            Self::Procedural { cache, .. } => Some(cache),
            Self::Solved(_) => None,
        };
        let unknown = SolvedCurveGeometry::Unknown { record: None };
        if let Some(solved) = released_carrier(cache, unknown, construction, held) {
            *self = Self::Solved(solved);
        }
    }

    /// Solved carrier retained from the source cache, when this carrier is
    /// procedural.
    #[must_use]
    pub const fn solved_cache(&self) -> Option<&SolvedCurveGeometry> {
        match self {
            Self::Procedural { cache, .. } => cache.as_ref(),
            Self::Solved(_) => None,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub const fn solved_cache_mut(&mut self) -> Option<&mut SolvedCurveGeometry> {
        match self {
            Self::Procedural { cache, .. } => cache.as_mut(),
            Self::Solved(_) => None,
        }
    }

    pub(crate) fn read_cache(&self) -> Option<&SolvedCurveGeometry> {
        self.solved_cache()
            .filter(|cache| !matches!(cache, SolvedCurveGeometry::Unknown { .. }))
    }

    /// Geometry that evaluates this carrier without following a construction.
    #[must_use]
    pub const fn solved(&self) -> Option<&SolvedCurveGeometry> {
        match self {
            Self::Procedural { cache, .. } => cache.as_ref(),
            Self::Solved(geometry) => Some(geometry),
        }
    }
}

/// Non-empty ordered child uses of a composite curve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[serde(try_from = "Vec<CompositeCurveSegment>")]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[derive(cadmpeg_derive::Identities)]
pub struct CompositeCurveSegments(Vec<CompositeCurveSegment>);

impl TryFrom<Vec<CompositeCurveSegment>> for CompositeCurveSegments {
    type Error = &'static str;

    fn try_from(segments: Vec<CompositeCurveSegment>) -> Result<Self, Self::Error> {
        if segments.is_empty() {
            return Err("composite curve segments must not be empty");
        }
        Ok(Self(segments))
    }
}

impl std::ops::Deref for CompositeCurveSegments {
    type Target = [CompositeCurveSegment];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for CompositeCurveSegments {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<'a> IntoIterator for &'a CompositeCurveSegments {
    type Item = &'a CompositeCurveSegment;
    type IntoIter = std::slice::Iter<'a, CompositeCurveSegment>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// One directed child use in a composite curve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct CompositeCurveSegment {
    /// Referenced child curve carrier.
    pub curve: CurveId,
    /// Whether the child parameter direction is retained.
    pub same_sense: bool,
    /// Continuity from this segment to the next, or to the first for the last segment.
    pub transition: CompositeCurveTransition,
}

/// STEP composite-curve transition continuity.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName, cadmpeg_derive::StructuralOrd,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum CompositeCurveTransition {
    /// No positional continuity is asserted.
    Discontinuous,
    /// Positional continuity.
    Continuous,
    /// Positional and tangent continuity.
    ContSameGradient,
    /// Positional, tangent, and curvature continuity.
    ContSameGradientSameCurvature,
}

/// A 3D curve carrier.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Serialize,
    Deserialize,
    cadmpeg_derive::StructuralOrd,
    cadmpeg_derive::New,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct Curve {
    /// Arena id.
    pub id: CurveId,
    /// Curve shape.
    pub geometry: CurveGeometry,
    /// Finite source interval of the carrier, independent of topology trims.
    /// A non-composite carrier can still be used outside this interval.
    /// For a composite, pieces occupy consecutive intervals of their own domain
    /// lengths from this interval's start, reversed where `same_sense` is false.
    /// A composite without this interval has no stated parameterization.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_carrier_parameter_range"
    )]
    pub parameter_range: Option<crate::scalar::IncreasingParameterInterval>,
    /// Native source-object identity and effective display metadata.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_object"
    )]
    pub source_object: Option<SourceObjectAssociation>,
}

entity_schema!(Curve, Curve);

/// Four optional finite parameter bounds retained from one native surface
/// record.
///
/// The positions are the native record's fields. Their meaning is supplied
/// by the owning subtype, so a partial quartet remains valid. `None` in one
/// position means that field was absent in the source record.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "[Option<f64>; 4]", into = "[Option<f64>; 4]")]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub struct RecordBounds([Option<f64>; 4]);

/// A record-bound quartet contained a non-finite value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("record bounds must contain only finite values")]
pub struct RecordBoundsError;

impl RecordBounds {
    /// Admit a native quartet after checking every present value.
    pub fn try_new(raw: [Option<f64>; 4]) -> Result<Self, RecordBoundsError> {
        if raw.iter().flatten().all(|value| value.is_finite()) {
            Ok(Self(raw))
        } else {
            Err(RecordBoundsError)
        }
    }

    /// Build the quartet `[u_lower, v_lower, u_upper, v_upper]` of a
    /// parameter box: its lower corner, then its upper corner. Every endpoint
    /// of an admitted interval is finite, so nothing is checked.
    #[must_use]
    pub const fn from_corners(
        u: crate::scalar::IncreasingParameterInterval,
        v: crate::scalar::IncreasingParameterInterval,
    ) -> Self {
        Self([
            Some(u.lower()),
            Some(v.lower()),
            Some(u.upper()),
            Some(v.upper()),
        ])
    }

    /// Build the quartet of four present finite values in the native
    /// record's field order. Every value is finite, so nothing is checked.
    #[must_use]
    pub const fn from_finite([first, second, third, fourth]: [FiniteReal; 4]) -> Self {
        Self([
            Some(first.get()),
            Some(second.get()),
            Some(third.get()),
            Some(fourth.get()),
        ])
    }

    #[must_use]
    pub(crate) fn finite_values(self) -> [Option<FiniteReal>; 4] {
        self.0.map(|value| value.and_then(FiniteReal::new))
    }

    /// Return the admitted quartet. Every present position is finite.
    #[must_use]
    pub const fn get(self) -> [Option<f64>; 4] {
        self.0
    }
}

impl TryFrom<[Option<f64>; 4]> for RecordBounds {
    type Error = RecordBoundsError;

    fn try_from(raw: [Option<f64>; 4]) -> Result<Self, Self::Error> {
        Self::try_new(raw)
    }
}

impl From<RecordBounds> for [Option<f64>; 4] {
    fn from(bounds: RecordBounds) -> Self {
        bounds.get()
    }
}

/// A neutral surface construction linked to the carrier it produces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct ProceduralSurface {
    /// Stable construction identity.
    pub id: ProceduralSurfaceId,
    /// Neutral construction definition, which states its own cache contract.
    definition: ProceduralSurfaceDefinition,
    /// Four optional U/V parameter bounds following the record's subtype
    /// scope. For a procedural extrusion or revolution, the first pair is
    /// the neutral surface-carrier interval; its definition retains the
    /// source directrix interval separately. `None` when the record stores no
    /// bound fields.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_procedural_surface_record_bounds"
    )]
    record_bounds: Option<RecordBounds>,
}

entity_schema!(ProceduralSurface, ProceduralSurface);

impl ProceduralSurface {
    /// Build a procedural surface from its construction definition.
    pub fn new(
        id: ProceduralSurfaceId,
        definition: ProceduralSurfaceDefinition,
        record_bounds: Option<RecordBounds>,
    ) -> Self {
        Self {
            id,
            definition,
            record_bounds,
        }
    }

    /// Return the retained native record bounds, when present. The aggregate
    /// moves whole, so a reader that keeps it holds the finiteness the
    /// constructor established; `RecordBounds::get` opens it for computation.
    #[must_use]
    pub const fn record_bounds(&self) -> Option<RecordBounds> {
        self.record_bounds
    }

    /// The interval of the surface parameter `u` that maps affinely onto the
    /// directrix interval of an extrusion or a revolution.
    ///
    /// `None` for a construction that states a cache contract: its `u` is the
    /// directrix parameter, and its record bounds trim the surface.
    #[must_use]
    pub fn directrix_carrier_interval(&self) -> Option<[FiniteReal; 2]> {
        let revision_form = match &self.definition {
            ProceduralSurfaceDefinition::Extrusion(extrusion) => extrusion.revision_form(),
            ProceduralSurfaceDefinition::Revolution(revolution) => revolution.revision_form(),
            _ => return None,
        };
        if revision_form.is_some() || self.definition.legacy_cache().is_some() {
            return None;
        }
        let [Some(start), Some(end), _, _] = self.record_bounds?.finite_values() else {
            return None;
        };
        Some([start, end])
    }

    /// Borrow the neutral construction definition.
    #[must_use]
    pub fn definition(&self) -> &ProceduralSurfaceDefinition {
        &self.definition
    }

    /// Edit the definition in place.
    pub fn edit_definition<R>(
        &mut self,
        edit: impl FnOnce(&mut ProceduralSurfaceDefinition) -> R,
    ) -> R {
        edit(&mut self.definition)
    }

    /// Effective fit tolerance of the solved cache.
    #[must_use]
    pub fn cache_fit_tolerance(&self) -> Option<FitTolerance> {
        self.definition.cache_fit_tolerance()
    }

    /// Change the effective fit tolerance without permitting a parameterized
    /// cache to acquire one or a solved cache to lose it.
    pub fn set_cache_fit_tolerance(
        &mut self,
        value: Option<f64>,
    ) -> Result<(), CacheContractError> {
        let value = value.map(FitTolerance::try_new).transpose()?;
        self.definition.set_cache_fit_tolerance(value)
    }

    /// Scale the effective cache-fit tolerance in place.
    ///
    /// A positive scale keeps the tolerance non-negative, so the scaled
    /// tolerance is refused only when it overflows, with the admission's own
    /// error.
    pub fn scale_cache_fit_tolerance(
        &mut self,
        scale: crate::scalar::PositiveReal,
    ) -> Result<(), CacheContractError> {
        self.definition.scale_cache_fit_tolerance(scale)
    }
}

/// A neutral curve construction linked to its solved carrier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::StructuralOrd)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct ProceduralCurve {
    /// Stable construction identity.
    pub id: ProceduralCurveId,
    /// Neutral construction definition, which states its own cache contract.
    definition: ProceduralCurveDefinition,
}

entity_schema!(ProceduralCurve, ProceduralCurve);

impl ProceduralCurve {
    /// The sides of the support context that keep a native parameter curve
    /// with no neutral surface.
    pub fn unmapped_support_sides(&self) -> impl Iterator<Item = usize> + '_ {
        use procedural_curves::ProceduralCurveDefinition as Definition;
        let context = match self.definition() {
            Definition::Intersection { context, .. } => Some(context),
            Definition::SurfaceCurve { family, .. } => Some(family.context()),
            Definition::SurfaceOffset(offset) => Some(offset.context()),
            Definition::Deformable(deformable) => Some(deformable.context()),
            Definition::Spring(spring) => Some(spring.support_context()),
            _ => None,
        };
        context
            .into_iter()
            .flat_map(|context| context.sides().iter().enumerate())
            .filter(|(_, support)| support.surface.is_none() && support.pcurve.is_some())
            .map(|(side, _)| side)
    }

    /// Build a procedural curve from its construction definition.
    pub fn new(id: ProceduralCurveId, definition: ProceduralCurveDefinition) -> Self {
        Self { id, definition }
    }

    /// Borrow the neutral construction definition.
    #[must_use]
    pub fn definition(&self) -> &ProceduralCurveDefinition {
        &self.definition
    }

    /// Replace the construction definition. The cache contract travels with
    /// the definition, so nothing outside it changes.
    pub fn replace_definition(&mut self, definition: ProceduralCurveDefinition) {
        self.definition = definition;
    }

    /// Edit the definition in place.
    pub fn edit_definition<R>(
        &mut self,
        edit: impl FnOnce(&mut ProceduralCurveDefinition) -> R,
    ) -> R {
        edit(&mut self.definition)
    }

    /// Mutable checked support context of an intersection construction.
    pub fn intersection_context_mut(&mut self) -> Option<&mut IntcurveSupportContext> {
        match &mut self.definition {
            ProceduralCurveDefinition::Intersection { context, .. } => Some(context),
            _ => None,
        }
    }

    /// Effective fit tolerance of the solved cache.
    #[must_use]
    pub fn cache_fit_tolerance(&self) -> Option<FitTolerance> {
        self.definition.cache_fit_tolerance()
    }

    /// Fit tolerance of the solved cache as the source record states it.
    #[must_use]
    pub fn stated_cache_fit_tolerance(&self) -> Option<FitTolerance> {
        self.definition.stated_cache_fit_tolerance()
    }

    /// Change the effective fit tolerance without permitting a parameterized
    /// cache to acquire one or a solved cache to lose it.
    pub fn set_cache_fit_tolerance(
        &mut self,
        value: Option<f64>,
    ) -> Result<(), CacheContractError> {
        let value = value.map(FitTolerance::try_new).transpose()?;
        self.definition.set_cache_fit_tolerance(value)
    }

    /// State that a solved carrier of this construction was fitted to `value`,
    /// raising an existing contract rather than lowering it.
    pub fn require_cache_fit_tolerance(
        &mut self,
        value: FitTolerance,
    ) -> Result<(), CacheContractError> {
        self.definition.require_cache_fit_tolerance(value)
    }

    /// Scale the effective cache-fit tolerance in place.
    ///
    /// A positive scale keeps the tolerance non-negative, so the scaled
    /// tolerance is refused only when it overflows, with the admission's own
    /// error.
    pub fn scale_cache_fit_tolerance(
        &mut self,
        scale: crate::scalar::PositiveReal,
    ) -> Result<(), CacheContractError> {
        self.definition.scale_cache_fit_tolerance(scale)
    }
}

/// One procedural-surface row: the construction and the carrier it produces.
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct ProceduralSurfaceRow {
    /// Stable construction identity.
    id: ProceduralSurfaceId,
    /// Carrier surface this construction produces.
    surface: SurfaceId,
    /// Neutral construction definition.
    definition: ProceduralSurfaceDefinition,
    /// Four optional U/V parameter bounds following the record's subtype scope.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_record_bounds"
    )]
    record_bounds: Option<RecordBounds>,
}

/// One procedural-curve row: the construction and the carrier it produces.
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct ProceduralCurveRow {
    /// Stable construction identity.
    id: ProceduralCurveId,
    /// Carrier curve this construction produces.
    curve: CurveId,
    /// Neutral construction definition.
    definition: ProceduralCurveDefinition,
}

impl ProceduralSurfaceRow {
    pub(crate) fn id_str(&self) -> &str {
        self.id.as_str()
    }

    pub(crate) fn new(surface: SurfaceId, procedural: &ProceduralSurface) -> Self {
        Self {
            id: procedural.id.clone(),
            surface,
            definition: procedural.definition.clone(),
            record_bounds: procedural.record_bounds,
        }
    }

    pub(crate) fn into_parts(self) -> (SurfaceId, ProceduralSurface) {
        (
            self.surface,
            ProceduralSurface::new(self.id, self.definition, self.record_bounds),
        )
    }
}

impl ProceduralCurveRow {
    pub(crate) fn id_str(&self) -> &str {
        self.id.as_str()
    }

    pub(crate) fn new(curve: CurveId, procedural: &ProceduralCurve) -> Self {
        Self {
            id: procedural.id.clone(),
            curve,
            definition: procedural.definition.clone(),
        }
    }

    pub(crate) fn into_parts(self) -> (CurveId, ProceduralCurve) {
        (
            self.curve,
            ProceduralCurve {
                id: self.id,
                definition: self.definition,
            },
        )
    }
}

#[cfg(test)]
mod tests;

cadmpeg_core::named_optional_field!(
    deserialize_carrier_parameter_range,
    crate::scalar::IncreasingParameterInterval,
    "parameter_range"
);
cadmpeg_core::named_optional_field!(deserialize_tertiary, bool, "tertiary");
cadmpeg_core::named_optional_field!(deserialize_cache, LegacyCache, "cache");
cadmpeg_core::named_optional_field!(deserialize_record, UnknownId, "record");
cadmpeg_core::named_optional_field!(
    deserialize_surface_geometry_cache,
    SolvedSurfaceGeometry,
    "cache"
);
cadmpeg_core::named_optional_field!(
    deserialize_source_object,
    SourceObjectAssociation,
    "source_object"
);
cadmpeg_core::named_optional_field!(
    deserialize_curve_geometry_cache,
    SolvedCurveGeometry,
    "cache"
);

cadmpeg_core::named_optional_field!(deserialize_pcurve, PcurveGeometry, "pcurve");

cadmpeg_core::named_optional_field!(
    deserialize_parameter_range,
    DirectedParameterRange,
    "parameter_range"
);

cadmpeg_core::named_optional_field!(deserialize_record_bounds, RecordBounds, "record_bounds");

mod identity_rewrite;

mod reversal;

mod support_reversal;

cadmpeg_core::named_optional_field!(
    deserialize_procedural_surface_record_bounds,
    RecordBounds,
    "record_bounds"
);
cadmpeg_core::named_optional_field!(deserialize_self_intersect, bool, "self_intersect");
