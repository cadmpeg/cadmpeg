// SPDX-License-Identifier: Apache-2.0
//! `SolidWorks` identity and annotation profiles, and the projection policy the
//! graph builder passes to the shared chain.

use cadmpeg_core::CodecError;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::SourceObjectAssociation;
use cadmpeg_ir::StreamName;

use cadmpeg_parasolid::xt::identity::{
    XtAnnotationProfile, XtAnnotationSite, XtIdScope, XtIdentityKind, XtIdentityProfile,
    XtProfiles, XtScopeRole,
};
use cadmpeg_parasolid::xt::policy::{
    EmittedProjectionHost, XtExactness, XtKeySources, XtProjectionSite,
};

/// The host identity profile: one `sldprt:brep` scope for every role.
pub(super) struct SldprtIdentityProfile;

impl XtIdentityProfile for SldprtIdentityProfile {
    fn format(&self) -> &'static str {
        "sldprt"
    }

    fn kind(&self, kind: XtIdentityKind) -> &'static str {
        match kind {
            XtIdentityKind::Body | XtIdentityKind::DerivedPointBody => "body",
            XtIdentityKind::Region | XtIdentityKind::DerivedPointRegion => "region",
            XtIdentityKind::Shell | XtIdentityKind::DerivedPointShell => "shell",
            XtIdentityKind::Face => "face",
            XtIdentityKind::Loop => "loop",
            XtIdentityKind::Coedge => "coedge",
            XtIdentityKind::Edge => "edge",
            XtIdentityKind::Vertex
            | XtIdentityKind::ClosedEdgeVertex
            | XtIdentityKind::VertexCarrier
            | XtIdentityKind::DerivedPointVertex => "vertex",
            XtIdentityKind::Point
            | XtIdentityKind::ClosedEdgePoint
            | XtIdentityKind::PointCarrier => "point",
            XtIdentityKind::Surface
            | XtIdentityKind::NurbsSurface
            | XtIdentityKind::BlendSurface
            | XtIdentityKind::OffsetSurface
            | XtIdentityKind::SweptSurface
            | XtIdentityKind::SpunSurface
            | XtIdentityKind::MeshSurface
            | XtIdentityKind::UnresolvedSurface => "surf",
            XtIdentityKind::BlendConstruction => "blend-construction",
            XtIdentityKind::OffsetConstruction => "offset-construction",
            XtIdentityKind::SweptConstruction | XtIdentityKind::SpunConstruction => "surf",
            XtIdentityKind::MeshTessellation => "tessellation",
            XtIdentityKind::Curve
            | XtIdentityKind::NurbsCurve
            | XtIdentityKind::IntersectionCurve
            | XtIdentityKind::TolerantCurve
            | XtIdentityKind::EdgeParametricCurve
            | XtIdentityKind::PolylineCurve
            | XtIdentityKind::UnresolvedCurve => "curve",
            XtIdentityKind::NurbsPcurve
            | XtIdentityKind::Pcurve
            | XtIdentityKind::IntersectionPcurve
            | XtIdentityKind::IntersectionPcurveCompleted => "pcurve",
            XtIdentityKind::IntersectionConstruction
            | XtIdentityKind::TolerantIntersection
            | XtIdentityKind::EdgeParametricConstruction => "sp-curve",
            XtIdentityKind::RetainedStream => "parasolid",
            XtIdentityKind::Part => "part",
            XtIdentityKind::Instance => "instance",
            XtIdentityKind::RootOccurrence => "root",
        }
    }

    fn scope(&self, role: XtScopeRole) -> Result<XtIdScope, CodecError> {
        match role {
            XtScopeRole::Stream(ordinal) if ordinal > 0 => {
                XtIdScope::new("sldprt", &format!("brep-s{ordinal}"))
            }
            XtScopeRole::Stream(_) | XtScopeRole::Container | XtScopeRole::Derived => {
                XtIdScope::new("sldprt", "brep")
            }
        }
    }

    fn stream_name(&self, ordinal: usize, kind_label: &str) -> Result<StreamName, CodecError> {
        let name = format!("{}:parasolid#{ordinal}:{kind_label}", self.format());
        StreamName::try_from(name).map_err(CodecError::malformed)
    }
}

/// The host annotation profile: the record tags the graph writer emits.
pub(super) struct SldprtAnnotationProfile;

impl XtAnnotationProfile for SldprtAnnotationProfile {
    fn label(&self, site: XtAnnotationSite) -> &'static str {
        match site {
            XtAnnotationSite::Body => "00_51_body",
            XtAnnotationSite::Region => "00_51_region",
            XtAnnotationSite::Shell => "00_51_shell",
            XtAnnotationSite::Face => "00_0e",
            XtAnnotationSite::Loop => "00_0f",
            XtAnnotationSite::Coedge => "00_11",
            XtAnnotationSite::Edge => "00_10",
            XtAnnotationSite::Vertex => "00_12",
            XtAnnotationSite::UnresolvedBodyReference => "unresolved_body_reference",
            XtAnnotationSite::UnresolvedRegionReference => "unresolved_region_reference",
            XtAnnotationSite::UnresolvedSurfaceReference => "unknown_surface",
            XtAnnotationSite::UnresolvedCurveReference => "unknown_curve",
            XtAnnotationSite::Plane
            | XtAnnotationSite::Cylinder
            | XtAnnotationSite::Cone
            | XtAnnotationSite::Sphere
            | XtAnnotationSite::Torus
            | XtAnnotationSite::NurbsSurface
            | XtAnnotationSite::PolygonalSurface
            | XtAnnotationSite::UnknownSurface => "compact_surface",
            XtAnnotationSite::Line
            | XtAnnotationSite::Circle
            | XtAnnotationSite::Ellipse
            | XtAnnotationSite::Parabola
            | XtAnnotationSite::Hyperbola
            | XtAnnotationSite::DegenerateCurve
            | XtAnnotationSite::NurbsCurve
            | XtAnnotationSite::CompositeCurve
            | XtAnnotationSite::Polyline
            | XtAnnotationSite::UnknownCurve => "compact_curve",
            XtAnnotationSite::OffsetSurface => "00_3c",
            XtAnnotationSite::BlendSurface => "00_38",
            XtAnnotationSite::SweptSurface => "00_43",
            XtAnnotationSite::SpunSurface => "00_44",
            XtAnnotationSite::Mesh => "mesh_unsupported",
            XtAnnotationSite::Intersection => "surface_intersection",
            XtAnnotationSite::IntersectionPcurve => "surface_intersection_uv",
            XtAnnotationSite::BCurve2d => "pcurve",
            XtAnnotationSite::TolerantEdgeIntersection => "tolerant_edge_intersection",
            XtAnnotationSite::ParametricSurfaceCurve => "sp_curve",
            XtAnnotationSite::DerivedPointTopology => "derived_point_topology",
            XtAnnotationSite::ClosedEdgePoint | XtAnnotationSite::ClosedEdgeVertex => {
                "derived_closed_circle_seam"
            }
        }
    }
}

/// The host identity profile every projection mint reads.
pub(super) static SLDPRT_IDENTITY: SldprtIdentityProfile = SldprtIdentityProfile;

/// The host annotation profile every projection label reads.
pub(super) static SLDPRT_ANNOTATION: SldprtAnnotationProfile = SldprtAnnotationProfile;

/// The host emitted-projection policy.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct SldprtProjectionPolicy;

impl EmittedProjectionHost for SldprtProjectionPolicy {
    fn profiles(&self) -> XtProfiles<'_> {
        XtProfiles::new(&SLDPRT_IDENTITY, &SLDPRT_ANNOTATION)
    }

    fn identity_key(
        &self,
        site: XtProjectionSite,
        candidate: &cadmpeg_parasolid::xt::policy::IdentityCandidate<'_>,
    ) -> XtKeySources {
        // A site whose host-composed key text the projection supplies mints
        // that text, whatever its default source.
        if candidate.composite.is_some() {
            return XtKeySources::Composite;
        }
        match site {
            XtProjectionSite::Surface
            | XtProjectionSite::NurbsSurface
            | XtProjectionSite::BlendSurface
            | XtProjectionSite::OffsetSurface
            | XtProjectionSite::SweptSurface
            | XtProjectionSite::SpunSurface
            | XtProjectionSite::BlendConstruction
            | XtProjectionSite::OffsetConstruction => XtKeySources::OwnerAttr,
            XtProjectionSite::RetainedStream | XtProjectionSite::DerivedPointTopology => {
                XtKeySources::Ordinal
            }
            XtProjectionSite::Pcurve
            | XtProjectionSite::IntersectionPcurve
            | XtProjectionSite::ClosedEdgePoint
            | XtProjectionSite::ClosedEdgeVertex
            | XtProjectionSite::ShellComponent
            | XtProjectionSite::Body
            | XtProjectionSite::Region
            | XtProjectionSite::Shell => XtKeySources::Composite,
            _ => XtKeySources::RecordAttr,
        }
    }

    fn identity_tail(&self, _site: XtProjectionSite, site_key: Option<&str>) -> Option<String> {
        site_key.map(|key| format!("@{key}"))
    }

    fn emits(&self, site: XtProjectionSite) -> bool {
        !matches!(
            site,
            XtProjectionSite::TolerantEdgeCurve
                | XtProjectionSite::SweptConstruction
                | XtProjectionSite::SpunConstruction
                | XtProjectionSite::DerivedPointTopology
                | XtProjectionSite::UnresolvedBody
                | XtProjectionSite::UnresolvedRegion
                | XtProjectionSite::NurbsSurface
                | XtProjectionSite::NurbsCurve
                | XtProjectionSite::Pcurve
                | XtProjectionSite::MeshSurface
                | XtProjectionSite::PolylineCurve
                | XtProjectionSite::IntersectionConstruction
                | XtProjectionSite::SurfaceFrame
                | XtProjectionSite::SyntheticGrouping
        )
    }

    fn annotation_label(&self, site: XtProjectionSite) -> Option<&'static str> {
        Some(match site {
            XtProjectionSite::Body => "00_51_body",
            XtProjectionSite::Region => "00_51_region",
            XtProjectionSite::Shell => "00_51_shell",
            XtProjectionSite::ShellComponent => "synthetic_grouping",
            XtProjectionSite::Face => "00_0e",
            XtProjectionSite::Loop => "00_0f",
            XtProjectionSite::Coedge => "00_11",
            XtProjectionSite::Edge => "00_10",
            XtProjectionSite::Vertex => "00_12",
            XtProjectionSite::Point => "00_1d",
            XtProjectionSite::Surface | XtProjectionSite::NurbsSurface => "compact_surface",
            XtProjectionSite::Curve | XtProjectionSite::NurbsCurve => "compact_curve",
            XtProjectionSite::BlendSurface => "00_38",
            XtProjectionSite::OffsetSurface => "00_3c",
            XtProjectionSite::SweptSurface => "00_43",
            XtProjectionSite::SpunSurface => "00_44",
            XtProjectionSite::IntersectionCurve => "surface_intersection",
            XtProjectionSite::IntersectionPcurve => "surface_intersection_uv",
            XtProjectionSite::EdgeParametricCurve
            | XtProjectionSite::EdgeParametricConstruction => "sp_curve",
            XtProjectionSite::ClosedEdgePoint | XtProjectionSite::ClosedEdgeVertex => {
                "derived_closed_circle_seam"
            }
            XtProjectionSite::SyntheticGrouping => "synthetic_grouping",
            XtProjectionSite::UnresolvedSurface => "unknown_surface",
            XtProjectionSite::UnresolvedCurve => "unknown_curve",
            XtProjectionSite::BlendConstruction
            | XtProjectionSite::OffsetConstruction
            | XtProjectionSite::TolerantEdgeCurve
            | XtProjectionSite::SweptConstruction
            | XtProjectionSite::SpunConstruction
            | XtProjectionSite::Pcurve
            | XtProjectionSite::MeshSurface
            | XtProjectionSite::PolylineCurve
            | XtProjectionSite::IntersectionConstruction
            | XtProjectionSite::SurfaceFrame
            | XtProjectionSite::UnresolvedBody
            | XtProjectionSite::UnresolvedRegion
            | XtProjectionSite::DerivedPointTopology
            | XtProjectionSite::RetainedStream => return None,
        })
    }

    fn annotation_exactness(&self, site: XtProjectionSite) -> Option<XtExactness> {
        match site {
            XtProjectionSite::Surface
            | XtProjectionSite::NurbsSurface
            | XtProjectionSite::BlendSurface
            | XtProjectionSite::OffsetSurface
            | XtProjectionSite::SweptSurface
            | XtProjectionSite::SpunSurface
            | XtProjectionSite::Curve
            | XtProjectionSite::NurbsCurve
            | XtProjectionSite::IntersectionCurve => Some(XtExactness::ByteExact),
            XtProjectionSite::UnresolvedSurface | XtProjectionSite::UnresolvedCurve => {
                Some(XtExactness::Unknown)
            }
            XtProjectionSite::ClosedEdgePoint
            | XtProjectionSite::ClosedEdgeVertex
            | XtProjectionSite::EdgeParametricCurve
            | XtProjectionSite::EdgeParametricConstruction
            | XtProjectionSite::ShellComponent
            | XtProjectionSite::SyntheticGrouping => Some(XtExactness::Derived),
            XtProjectionSite::RetainedStream => Some(XtExactness::ByteExact),
            _ => None,
        }
    }

    fn annotation_fields(&self, site: XtProjectionSite) -> &'static [(&'static str, XtExactness)] {
        match site {
            // The graph applies the frame field of the stored surface class.
            XtProjectionSite::Surface | XtProjectionSite::NurbsSurface => &[
                ("geometry.u_axis", XtExactness::Derived),
                ("geometry.ref_direction", XtExactness::Derived),
                ("geometry.axis", XtExactness::Derived),
            ],
            // Written when the edge range is not the stored carrier range.
            XtProjectionSite::Edge => &[("carrier.param_range", XtExactness::Derived)],
            // Written when the blend cache is derived.
            XtProjectionSite::BlendSurface => &[("geometry.cache", XtExactness::Derived)],
            _ => &[],
        }
    }

    fn source_object(
        &self,
        _site: XtProjectionSite,
        _association: Option<SourceObjectAssociation>,
    ) -> Option<SourceObjectAssociation> {
        None
    }

    fn retain_projected_stream(&self, _stream_index: usize) -> bool {
        false
    }

    fn derived_point_topology(&self) -> bool {
        false
    }

    fn annotate_surface_frame(&self) -> bool {
        false
    }

    fn body_kind(&self, kind: BodyKind) -> BodyKind {
        kind
    }

    fn admit_entity(&self, _site: XtProjectionSite) -> bool {
        true
    }
}
