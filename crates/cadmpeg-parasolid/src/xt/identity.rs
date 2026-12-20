// SPDX-License-Identifier: Apache-2.0
//! The identity scope the shared XT layer mints from.
//!
//! The host supplies its format name. An identity profile supplies the kind
//! and scope texts: [`ParasolidIdentityProfile`] states the Parasolid texts,
//! and a host may supply its own. The shared layer composes
//! `<format>:<scope>:<kind>#<key>` from the host format name.

use std::fmt::Display;

use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::ids::{Identity, IdentityComponent};
use cadmpeg_ir::StreamName;

/// The `<format>:<scope>` half of every identity one XT decode mints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XtIdScope {
    format: IdentityComponent,
    scope: IdentityComponent,
}

impl XtIdScope {
    #[cfg(any(test, feature = "test-support"))]
    /// Mint `<format>:<scope>:<kind>#<key>` from a displayed key, refusing
    /// text outside the identity grammar.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::Malformed`] when the displayed key leaves the
    /// identity grammar.
    pub fn id_from_display<T: From<Identity>>(
        &self,
        kind: &IdentityComponent,
        key: impl Display,
    ) -> Result<T, CodecError> {
        Identity::new(format!("{}:{}#{key}", self.prefix(), kind.as_str()))
            .map(Into::into)
            .map_err(CodecError::malformed)
    }

    /// A scope under the caller's format name.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::Malformed`] when the format name or scope text
    /// leaves the identity component grammar.
    pub fn new(format: &str, scope: &str) -> Result<Self, CodecError> {
        Ok(Self {
            format: IdentityComponent::try_new(format).map_err(CodecError::malformed)?,
            scope: IdentityComponent::try_new(scope).map_err(CodecError::malformed)?,
        })
    }

    /// The scope of one Parasolid stream of the container.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::Malformed`] when the format name leaves the
    /// identity component grammar.
    pub fn stream(format: &str, stream_index: usize) -> Result<Self, CodecError> {
        let scope = format!("s{stream_index}");
        Self::new(format, &scope)
    }

    /// The `<format>:<scope>` prefix every identity of this scope carries.
    #[must_use]
    pub fn prefix(&self) -> String {
        let format = self.format.as_str();
        let scope = self.scope.as_str();
        format!("{format}:{scope}")
    }

    /// The scope of an identity `<format>:<scope>:<kind>#<key>` minted under
    /// `format`.
    #[must_use]
    pub fn of_identity(format: &str, id: &str) -> Option<Self> {
        let (scope, _) = id
            .strip_prefix(format)?
            .strip_prefix(':')?
            .split_once(':')?;
        Some(Self {
            format: IdentityComponent::try_new(format).ok()?,
            scope: IdentityComponent::try_new(scope).ok()?,
        })
    }

    /// The stream index of a scope that [`Self::stream`] mints.
    #[must_use]
    pub fn stream_index(&self) -> Option<usize> {
        let index: usize = self.scope.as_str().strip_prefix('s')?.parse().ok()?;
        (self.scope.as_str() == format!("s{index}")).then_some(index)
    }

    /// Mint `<format>:<scope>:<kind>#<key>` from a host-supplied kind text.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::Malformed`] when the displayed key leaves the
    /// identity grammar.
    pub fn id_from_display_kind<T: From<Identity>>(
        &self,
        kind: &str,
        key: impl Display,
    ) -> Result<T, CodecError> {
        Identity::new(format!("{}:{kind}#{key}", self.prefix()))
            .map(Into::into)
            .map_err(CodecError::malformed)
    }
}

/// One identity role the shared XT layer mints.
///
/// An identity profile maps every role to the kind text its identities
/// carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum XtIdentityKind {
    /// A body.
    Body,
    /// A region.
    Region,
    /// A shell.
    Shell,
    /// A face.
    Face,
    /// A loop.
    Loop,
    /// A coedge.
    Coedge,
    /// An edge.
    Edge,
    /// A topology vertex.
    Vertex,
    /// A topology point.
    Point,
    /// The point synthesized for a closed edge.
    ClosedEdgePoint,
    /// The vertex synthesized for a closed edge.
    ClosedEdgeVertex,
    /// A decoded point carrier.
    PointCarrier,
    /// The vertex paired with a decoded point carrier.
    VertexCarrier,
    /// The derived body of a point-only model.
    DerivedPointBody,
    /// The derived region of a point-only model.
    DerivedPointRegion,
    /// The derived shell of a point-only model.
    DerivedPointShell,
    /// A derived vertex of a point-only model.
    DerivedPointVertex,
    /// A solved analytic surface carrier.
    Surface,
    /// A B-spline surface carrier.
    NurbsSurface,
    /// A blend surface.
    BlendSurface,
    /// A blend surface construction.
    BlendConstruction,
    /// An offset surface.
    OffsetSurface,
    /// An offset surface construction.
    OffsetConstruction,
    /// A swept surface.
    SweptSurface,
    /// A swept surface construction.
    SweptConstruction,
    /// A spun surface.
    SpunSurface,
    /// A spun surface construction.
    SpunConstruction,
    /// A mesh surface.
    MeshSurface,
    /// The shaded tessellation of a mesh surface.
    MeshTessellation,
    /// A polyline curve.
    PolylineCurve,
    /// A solved analytic curve carrier.
    Curve,
    /// A B-spline curve carrier.
    NurbsCurve,
    /// A parameter-space B-spline curve.
    NurbsPcurve,
    /// A derived parameter-space curve.
    Pcurve,
    /// A surface-intersection curve.
    IntersectionCurve,
    /// A surface-intersection construction.
    IntersectionConstruction,
    /// A parameter-space curve of an intersection construction.
    IntersectionPcurve,
    /// A parameter-space curve completed by a later pass.
    IntersectionPcurveCompleted,
    /// A tolerant intersection curve.
    TolerantCurve,
    /// A tolerant intersection construction.
    TolerantIntersection,
    /// The curve lifted from an edge parameterization.
    EdgeParametricCurve,
    /// The construction of an edge-parametric curve.
    EdgeParametricConstruction,
    /// A retained unknown surface carrier.
    UnresolvedSurface,
    /// A retained unknown curve carrier.
    UnresolvedCurve,
    /// A retained whole stream record.
    RetainedStream,
    /// The product definition of one BODY or ASSEMBLY part.
    Part,
    /// The occurrence one INSTANCE places.
    Instance,
    /// The root occurrence of one unreferenced ASSEMBLY.
    RootOccurrence,
}

impl XtIdentityKind {
    /// The kind text the Parasolid identity profile mints for this role.
    #[must_use]
    pub const fn parasolid_name(self) -> &'static str {
        match self {
            Self::Body => "body",
            Self::Region => "region",
            Self::Shell => "shell",
            Self::Face => "face",
            Self::Loop => "loop",
            Self::Coedge => "fin",
            Self::Edge => "edge",
            Self::Vertex => "vertex",
            Self::Point => "point",
            Self::ClosedEdgePoint => "point",
            Self::ClosedEdgeVertex => "vertex",
            Self::PointCarrier => "pt",
            Self::VertexCarrier => "v",
            Self::DerivedPointBody => "point-body",
            Self::DerivedPointRegion => "point-region",
            Self::DerivedPointShell => "point-shell",
            Self::DerivedPointVertex => "point-vertex",
            Self::Surface => "surf",
            Self::NurbsSurface => "nurbs-surf",
            Self::BlendSurface => "blend-surf",
            Self::BlendConstruction => "blend",
            Self::OffsetSurface => "offset-surf",
            Self::OffsetConstruction => "offset",
            Self::SweptSurface => "swept-surf",
            Self::SweptConstruction => "swept",
            Self::SpunSurface => "spun-surf",
            Self::SpunConstruction => "spun",
            Self::MeshSurface => "mesh-surf",
            Self::MeshTessellation => "mesh-tess",
            Self::PolylineCurve => "polyline-crv",
            Self::Curve => "crv",
            Self::NurbsCurve => "nurbs-crv",
            Self::NurbsPcurve => "pcurve",
            Self::Pcurve => "pcurve",
            Self::IntersectionCurve => "intersection-crv",
            Self::IntersectionConstruction => "intersection",
            Self::IntersectionPcurve => "intersection-pcurve",
            Self::IntersectionPcurveCompleted => "intersection-pcurve-completed",
            Self::TolerantCurve => "tolerant-curve",
            Self::TolerantIntersection => "tolerant-intersection",
            Self::EdgeParametricCurve => "edge-parametric-curve",
            Self::EdgeParametricConstruction => "edge-parametric-construction",
            Self::UnresolvedSurface => "surface",
            Self::UnresolvedCurve => "curve",
            Self::RetainedStream => "parasolid",
            Self::Part => "part",
            Self::Instance => "instance",
            Self::RootOccurrence => "root",
        }
    }
}

/// The scope role one identity group mints under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XtScopeRole {
    /// The scope of one stream.
    Stream(usize),
    /// The scope of whole-container evidence.
    Container,
    /// The scope of derived topology.
    Derived,
}

/// The host identity profile the shared driver and projection mint through.
pub trait XtIdentityProfile {
    /// The identity format prefix every minted identity and native kind uses.
    fn format(&self) -> &str;

    /// The kind text of one identity role.
    fn kind(&self, kind: XtIdentityKind) -> &'static str;

    /// The identity scope of one scope role.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::Malformed`] when a scope or format text leaves the
    /// identity component grammar.
    fn scope(&self, role: XtScopeRole) -> Result<XtIdScope, CodecError>;

    /// The source stream name one stream's annotations carry.
    ///
    /// `kind_label` is the declared stream form label.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::Malformed`] when the stream name leaves the stream
    /// name grammar.
    fn stream_name(&self, ordinal: usize, kind_label: &str) -> Result<StreamName, CodecError>;

    /// The source stream handle one stream's annotations name.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::Malformed`] when the stream name leaves the stream
    /// name grammar.
    fn stream_handle(&self, ordinal: usize, kind_label: &str) -> Result<StreamHandle, CodecError> {
        Ok(StreamHandle::new(self.stream_name(ordinal, kind_label)?))
    }

    /// The key of the carrier minted for the record `xmt`, the `ordinal`-th
    /// carrier of its kind in its stream.
    fn carrier_key(&self, ordinal: usize, _xmt: Option<u32>) -> CarrierKey {
        CarrierKey::Ordinal(ordinal)
    }
}

/// The key of a carrier identity: the carrier's ordinal among the carriers of
/// its kind in its stream, or the node index of its record, which names the
/// same carrier in every transmit of one model that holds the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarrierKey {
    /// The ordinal among the carriers of one kind.
    Ordinal(usize),
    /// The node index of the carrier's record.
    Record(u32),
    /// The ordinal of a carrier whose record has no node index, where the
    /// other carriers of its kind are keyed by record.
    Unrecorded(usize),
}

impl Display for CarrierKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ordinal(ordinal) => write!(f, "{ordinal}"),
            Self::Record(xmt) => write!(f, "{xmt}"),
            Self::Unrecorded(ordinal) => write!(f, "unrecorded-{ordinal}"),
        }
    }
}

/// The Parasolid identity profile: one identity scope per stream.
///
/// The host format name is the identity prefix. `stream_base`
/// lives on the host, which passes the already-based stream ordinal here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParasolidIdentityProfile<'a> {
    format: &'a str,
}

impl<'a> ParasolidIdentityProfile<'a> {
    /// The identity profile of the host format named `format`.
    #[must_use]
    pub const fn new(format: &'a str) -> Self {
        Self { format }
    }
}

impl XtIdentityProfile for ParasolidIdentityProfile<'_> {
    fn format(&self) -> &str {
        self.format
    }

    fn kind(&self, kind: XtIdentityKind) -> &'static str {
        kind.parasolid_name()
    }

    fn scope(&self, role: XtScopeRole) -> Result<XtIdScope, CodecError> {
        match role {
            XtScopeRole::Stream(ordinal) => XtIdScope::stream(self.format, ordinal),
            XtScopeRole::Container => XtIdScope::new(self.format, "container"),
            XtScopeRole::Derived => XtIdScope::new(self.format, "derived"),
        }
    }

    fn stream_name(&self, ordinal: usize, kind_label: &str) -> Result<StreamName, CodecError> {
        let name = format!("{}:parasolid#{ordinal}:{kind_label}", self.format);
        StreamName::try_from(name).map_err(CodecError::malformed)
    }
}

/// One annotation label site the shared projection writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum XtAnnotationSite {
    /// A body record.
    Body,
    /// A region record.
    Region,
    /// A shell record.
    Shell,
    /// A face record.
    Face,
    /// A loop record.
    Loop,
    /// A coedge record.
    Coedge,
    /// An edge record.
    Edge,
    /// A vertex record.
    Vertex,
    /// A body reference with no decoded record.
    UnresolvedBodyReference,
    /// A region reference with no decoded record.
    UnresolvedRegionReference,
    /// A surface reference with no decoded carrier.
    UnresolvedSurfaceReference,
    /// A curve reference with no decoded carrier.
    UnresolvedCurveReference,
    /// A plane carrier.
    Plane,
    /// A cylinder carrier.
    Cylinder,
    /// A cone carrier.
    Cone,
    /// A sphere carrier.
    Sphere,
    /// A torus carrier.
    Torus,
    /// A B-spline surface carrier.
    NurbsSurface,
    /// A polygonal surface carrier.
    PolygonalSurface,
    /// An untyped surface carrier.
    UnknownSurface,
    /// A line carrier.
    Line,
    /// A circle carrier.
    Circle,
    /// An ellipse carrier.
    Ellipse,
    /// A parabola carrier.
    Parabola,
    /// A hyperbola carrier.
    Hyperbola,
    /// A degenerate curve.
    DegenerateCurve,
    /// A B-spline curve carrier.
    NurbsCurve,
    /// A composite curve.
    CompositeCurve,
    /// A polyline curve.
    Polyline,
    /// An untyped curve carrier.
    UnknownCurve,
    /// An offset surface.
    OffsetSurface,
    /// A blend surface.
    BlendSurface,
    /// A swept surface.
    SweptSurface,
    /// A spun surface.
    SpunSurface,
    /// A mesh surface.
    Mesh,
    /// A surface-intersection curve.
    Intersection,
    /// A surface-intersection parameter-space curve.
    IntersectionPcurve,
    /// A parameter-space B-spline curve.
    BCurve2d,
    /// A tolerant edge intersection.
    TolerantEdgeIntersection,
    /// A curve lifted from an edge parameterization.
    ParametricSurfaceCurve,
    /// Topology derived from a point-only model.
    DerivedPointTopology,
    /// The point synthesized for a closed edge.
    ClosedEdgePoint,
    /// The vertex synthesized for a closed edge.
    ClosedEdgeVertex,
}

/// The host annotation label profile the shared projection writes through.
pub trait XtAnnotationProfile {
    /// The label text of one annotation site.
    fn label(&self, site: XtAnnotationSite) -> &'static str;
}

/// The Parasolid annotation label profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParasolidAnnotationProfile;

impl XtAnnotationProfile for ParasolidAnnotationProfile {
    fn label(&self, site: XtAnnotationSite) -> &'static str {
        match site {
            XtAnnotationSite::Body => "BODY",
            XtAnnotationSite::Region => "REGION",
            XtAnnotationSite::Shell => "SHELL",
            XtAnnotationSite::Face => "FACE",
            XtAnnotationSite::Loop => "LOOP",
            XtAnnotationSite::Coedge => "FIN",
            XtAnnotationSite::Edge => "EDGE",
            XtAnnotationSite::Vertex => "VERTEX",
            XtAnnotationSite::UnresolvedBodyReference => "UNRESOLVED_BODY_REFERENCE",
            XtAnnotationSite::UnresolvedRegionReference => "UNRESOLVED_REGION_REFERENCE",
            XtAnnotationSite::UnresolvedSurfaceReference => "UNRESOLVED_SURFACE_REFERENCE",
            XtAnnotationSite::UnresolvedCurveReference => "UNRESOLVED_CURVE_REFERENCE",
            XtAnnotationSite::Plane => "PLANE",
            XtAnnotationSite::Cylinder => "CYLINDER",
            XtAnnotationSite::Cone => "CONE",
            XtAnnotationSite::Sphere => "SPHERE",
            XtAnnotationSite::Torus => "TORUS",
            XtAnnotationSite::NurbsSurface => "B_SPLINE_SURFACE",
            XtAnnotationSite::PolygonalSurface => "POLYGONAL_SURFACE",
            XtAnnotationSite::UnknownSurface => "UNKNOWN_SURFACE",
            XtAnnotationSite::Line => "LINE",
            XtAnnotationSite::Circle => "CIRCLE",
            XtAnnotationSite::Ellipse => "ELLIPSE",
            XtAnnotationSite::Parabola => "PARABOLA",
            XtAnnotationSite::Hyperbola => "HYPERBOLA",
            XtAnnotationSite::DegenerateCurve => "DEGENERATE_CURVE",
            XtAnnotationSite::NurbsCurve => "B_SPLINE_CURVE",
            XtAnnotationSite::CompositeCurve => "COMPOSITE_CURVE",
            XtAnnotationSite::Polyline => "POLYLINE",
            XtAnnotationSite::UnknownCurve => "UNKNOWN_CURVE",
            XtAnnotationSite::OffsetSurface => "OFFSET_SURF",
            XtAnnotationSite::BlendSurface => "BLEND_SURF",
            XtAnnotationSite::SweptSurface => "SWEPT_SURF",
            XtAnnotationSite::SpunSurface => "SPUN_SURF",
            XtAnnotationSite::Mesh => "MESH",
            XtAnnotationSite::Intersection => "INTERSECTION",
            XtAnnotationSite::IntersectionPcurve => "INTERSECTION_PCURVE",
            XtAnnotationSite::BCurve2d => "B_CURVE_2D",
            XtAnnotationSite::TolerantEdgeIntersection => "TOLERANT_EDGE_INTERSECTION",
            XtAnnotationSite::ParametricSurfaceCurve => "PARAMETRIC_SURFACE_CURVE",
            XtAnnotationSite::DerivedPointTopology => "derived_point_topology",
            XtAnnotationSite::ClosedEdgePoint => "CLOSED_EDGE_POINT",
            XtAnnotationSite::ClosedEdgeVertex => "CLOSED_EDGE_VERTEX",
        }
    }
}

/// The identity and annotation profiles one projection reads.
#[derive(Clone, Copy)]
pub struct XtProfiles<'a> {
    /// Host identity profile.
    pub identity: &'a dyn XtIdentityProfile,
    /// Host annotation label profile.
    pub(crate) annotation: &'a dyn XtAnnotationProfile,
}

impl<'a> XtProfiles<'a> {
    /// The profiles of one host.
    #[must_use]
    pub const fn new(
        identity: &'a dyn XtIdentityProfile,
        annotation: &'a dyn XtAnnotationProfile,
    ) -> Self {
        Self {
            identity,
            annotation,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ParasolidAnnotationProfile, ParasolidIdentityProfile, XtAnnotationProfile,
        XtAnnotationSite, XtIdScope, XtIdentityKind, XtIdentityProfile, XtProfiles, XtScopeRole,
    };
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::ids::{FaceId, Identity};
    use cadmpeg_ir::StreamName;

    #[test]
    fn identity_scope_reads_the_stream_index_of_a_minted_identity() {
        let scope = XtIdScope::of_identity("nx", "nx:s12:body#3").unwrap();
        assert_eq!(scope, XtIdScope::stream("nx", 12).unwrap());
        assert_eq!(scope.stream_index(), Some(12));
        assert_eq!(XtIdScope::of_identity("xt", "nx:s12:body#3"), None);
        assert_eq!(XtIdScope::of_identity("nx", "nx:s12"), None);
        for scope in ["container", "s", "s01", "s+1", "sx"] {
            assert_eq!(XtIdScope::new("nx", scope).unwrap().stream_index(), None);
        }
    }

    #[test]
    fn parasolid_identity_profile_mints_stream_scopes_and_kind_names() {
        let identity = ParasolidIdentityProfile::new("nx");
        assert_eq!(identity.kind(XtIdentityKind::Body), "body");
        assert_eq!(identity.kind(XtIdentityKind::PointCarrier), "pt");
        assert_eq!(identity.kind(XtIdentityKind::Coedge), "fin");
        assert_eq!(
            identity.scope(XtScopeRole::Stream(3)).unwrap().prefix(),
            "nx:s3"
        );
        assert_eq!(
            identity.scope(XtScopeRole::Container).unwrap().prefix(),
            "nx:container"
        );
        assert_eq!(
            identity.scope(XtScopeRole::Derived).unwrap().prefix(),
            "nx:derived"
        );
        let scope = identity.scope(XtScopeRole::Stream(3)).unwrap();
        let id: Identity = scope
            .id_from_display_kind(identity.kind(XtIdentityKind::Face), 7)
            .unwrap();
        assert_eq!(id.as_str(), "nx:s3:face#7");
        assert_eq!(
            String::from(identity.stream_name(3, "partition").unwrap()),
            "nx:parasolid#3:partition"
        );
    }

    #[test]
    fn parasolid_annotation_profile_names_every_site() {
        let annotation = ParasolidAnnotationProfile;
        assert_eq!(annotation.label(XtAnnotationSite::Body), "BODY");
        assert_eq!(annotation.label(XtAnnotationSite::Coedge), "FIN");
        assert_eq!(
            annotation.label(XtAnnotationSite::UnresolvedBodyReference),
            "UNRESOLVED_BODY_REFERENCE"
        );
        assert_eq!(
            annotation.label(XtAnnotationSite::NurbsSurface),
            "B_SPLINE_SURFACE"
        );
        assert_eq!(
            annotation.label(XtAnnotationSite::OffsetSurface),
            "OFFSET_SURF"
        );
        assert_eq!(
            annotation.label(XtAnnotationSite::DerivedPointTopology),
            "derived_point_topology"
        );
    }

    #[test]
    fn a_custom_profile_changes_ids_and_labels_only_through_the_hook() {
        struct CustomIdentity;

        impl XtIdentityProfile for CustomIdentity {
            fn format(&self) -> &'static str {
                "test"
            }

            fn kind(&self, kind: XtIdentityKind) -> &'static str {
                match kind {
                    XtIdentityKind::Face => "f",
                    other => other.parasolid_name(),
                }
            }

            fn scope(&self, _role: XtScopeRole) -> Result<XtIdScope, CodecError> {
                XtIdScope::new("test", "brep")
            }

            fn stream_name(
                &self,
                _ordinal: usize,
                _kind_label: &str,
            ) -> Result<StreamName, CodecError> {
                StreamName::try_from("test:brep".to_owned()).map_err(CodecError::malformed)
            }
        }

        struct CustomAnnotation;

        impl XtAnnotationProfile for CustomAnnotation {
            fn label(&self, site: XtAnnotationSite) -> &'static str {
                match site {
                    XtAnnotationSite::Face => "00_0e",
                    other => ParasolidAnnotationProfile.label(other),
                }
            }
        }

        let profiles = XtProfiles::new(&CustomIdentity, &CustomAnnotation);
        let scope = profiles.identity.scope(XtScopeRole::Stream(0)).unwrap();
        let id: FaceId = scope
            .id_from_display_kind(profiles.identity.kind(XtIdentityKind::Face), 9)
            .unwrap();
        assert_eq!(id.as_str(), "test:brep:f#9");
        assert_eq!(profiles.annotation.label(XtAnnotationSite::Face), "00_0e");
        assert_eq!(
            String::from(
                profiles
                    .identity
                    .stream_name(0, "partition")
                    .expect("custom stream name")
            ),
            "test:brep"
        );
    }
}
