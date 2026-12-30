// SPDX-License-Identifier: Apache-2.0
//! The emitted-projection policy contract.
//!
//! The generic XT projection mints identities, writes annotations, and sets
//! exactness through [`EmittedProjectionHost`]. `ParasolidProjectionPolicy`
//! reproduces the shared defaults; a host implementation replaces the parts its
//! output needs. Every method has a default except [`EmittedProjectionHost::profiles`].

use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
use cadmpeg_ir::Exactness;

use super::identity::{
    ParasolidAnnotationProfile, XtAnnotationProfile, XtAnnotationSite, XtIdScope, XtIdentityKind,
    XtProfiles, XtScopeRole,
};
use crate::xmt::NonNullXmt;

/// One site the generic projection mints or annotates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum XtProjectionSite {
    /// A BODY record.
    Body,
    /// A REGION record.
    Region,
    /// A SHELL record.
    Shell,
    /// A shell used as a component of another shell.
    ShellComponent,
    /// A FACE record.
    Face,
    /// A LOOP record.
    Loop,
    /// A FIN record.
    Coedge,
    /// An EDGE record.
    Edge,
    /// A topology vertex.
    Vertex,
    /// A decoded point carrier.
    Point,
    /// A solved analytic surface carrier.
    Surface,
    /// A B-spline surface carrier.
    NurbsSurface,
    /// A solved analytic curve carrier.
    Curve,
    /// A B-spline curve carrier.
    NurbsCurve,
    /// A parameter-space curve carrier.
    Pcurve,
    /// A surface-intersection curve.
    IntersectionCurve,
    /// A surface-intersection construction.
    IntersectionConstruction,
    /// A parameter-space curve of an intersection construction.
    IntersectionPcurve,
    /// The curve lifted from an edge parameterization.
    EdgeParametricCurve,
    /// The construction of an edge-parametric curve.
    EdgeParametricConstruction,
    /// A tolerant intersection curve.
    TolerantEdgeCurve,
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
    /// A polyline curve.
    PolylineCurve,
    /// The point synthesized for a closed edge.
    ClosedEdgePoint,
    /// The vertex synthesized for a closed edge.
    ClosedEdgeVertex,
    /// The frame fields of a stored surface carrier.
    SurfaceFrame,
    /// A surface reference with no decoded carrier.
    UnresolvedSurface,
    /// A curve reference with no decoded carrier.
    UnresolvedCurve,
    /// A body reference with no decoded record.
    UnresolvedBody,
    /// A region reference with no decoded record.
    UnresolvedRegion,
    /// A retained whole stream record.
    RetainedStream,
    /// Topology derived from a point-only model.
    DerivedPointTopology,
    /// A synthetic grouping record.
    SyntheticGrouping,
}

impl XtProjectionSite {
    /// The matching [`XtAnnotationSite`] for sites that share an annotation
    /// label table entry.
    #[must_use]
    pub const fn annotation_site(self) -> Option<XtAnnotationSite> {
        match self {
            Self::Body => Some(XtAnnotationSite::Body),
            Self::Region => Some(XtAnnotationSite::Region),
            Self::Shell => Some(XtAnnotationSite::Shell),
            Self::Face => Some(XtAnnotationSite::Face),
            Self::Loop => Some(XtAnnotationSite::Loop),
            Self::Coedge => Some(XtAnnotationSite::Coedge),
            Self::Edge => Some(XtAnnotationSite::Edge),
            Self::Vertex => Some(XtAnnotationSite::Vertex),
            Self::Surface | Self::NurbsSurface => Some(XtAnnotationSite::NurbsSurface),
            Self::Curve | Self::NurbsCurve => Some(XtAnnotationSite::NurbsCurve),
            Self::BlendSurface => Some(XtAnnotationSite::BlendSurface),
            Self::OffsetSurface => Some(XtAnnotationSite::OffsetSurface),
            Self::SweptSurface => Some(XtAnnotationSite::SweptSurface),
            Self::SpunSurface => Some(XtAnnotationSite::SpunSurface),
            Self::IntersectionCurve => Some(XtAnnotationSite::Intersection),
            Self::IntersectionPcurve => Some(XtAnnotationSite::IntersectionPcurve),
            Self::EdgeParametricCurve | Self::EdgeParametricConstruction => {
                Some(XtAnnotationSite::ParametricSurfaceCurve)
            }
            Self::ClosedEdgePoint => Some(XtAnnotationSite::ClosedEdgePoint),
            Self::ClosedEdgeVertex => Some(XtAnnotationSite::ClosedEdgeVertex),
            Self::UnresolvedSurface => Some(XtAnnotationSite::UnresolvedSurfaceReference),
            Self::UnresolvedCurve => Some(XtAnnotationSite::UnresolvedCurveReference),
            Self::UnresolvedBody => Some(XtAnnotationSite::UnresolvedBodyReference),
            Self::UnresolvedRegion => Some(XtAnnotationSite::UnresolvedRegionReference),
            Self::MeshSurface => Some(XtAnnotationSite::Mesh),
            Self::PolylineCurve => Some(XtAnnotationSite::Polyline),
            Self::DerivedPointTopology => Some(XtAnnotationSite::DerivedPointTopology),
            Self::ShellComponent
            | Self::Point
            | Self::Pcurve
            | Self::IntersectionConstruction
            | Self::TolerantEdgeCurve
            | Self::BlendConstruction
            | Self::OffsetConstruction
            | Self::SweptConstruction
            | Self::SpunConstruction
            | Self::SurfaceFrame
            | Self::RetainedStream
            | Self::SyntheticGrouping => None,
        }
    }
}

/// How one site's identity key is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum XtKeySources {
    /// The record attribute.
    RecordAttr,
    /// The owning record's attribute.
    OwnerAttr,
    /// The record ordinal in the stream.
    Ordinal,
    /// A composite host key.
    Composite,
}

/// The exactness a policy assigns to a site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum XtExactness {
    /// Read verbatim from the source.
    ByteExact,
    /// Computed deterministically from byte-exact inputs.
    Derived,
    /// Inferred from the surrounding records.
    Inferred,
    /// The source does not state the value.
    Unknown,
}

impl XtExactness {
    #[must_use]
    pub(crate) const fn into_ir(self) -> Exactness {
        match self {
            Self::ByteExact => Exactness::ByteExact,
            Self::Derived => Exactness::Derived,
            Self::Inferred => Exactness::Inferred,
            Self::Unknown => Exactness::Unknown,
        }
    }
}

/// One candidate record a site's identity key may read.
///
/// The projection records the node and owner XMTs of the record it
/// stages, the record's ordinal in its stream, and the composite key the host
/// composed for a host-keyed site. The policy maps the site to one of them;
/// `crate::xt::emitted::project::mint` reads the value.
#[derive(Debug, Clone, Copy, Default)]
pub struct IdentityCandidate<'a> {
    pub(crate) node: Option<NonNullXmt>,
    pub(crate) owner: Option<NonNullXmt>,
    pub(crate) ordinal: usize,
    /// The composite key a host-composed identity names.
    pub composite: Option<&'a str>,
    pub(crate) site_key: Option<&'a str>,
}

/// The host policy of the emitted projection.
///
/// Every method but [`Self::profiles`] has a default that keeps the shared
/// output unchanged.
pub trait EmittedProjectionHost {
    /// The identity and annotation profiles every minted record reads.
    fn profiles(&self) -> XtProfiles<'_>;

    /// The identity scope of one scope role.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::Malformed`] when the scope text does not admit.
    fn identity_scope(&self, role: XtScopeRole) -> Result<XtIdScope, CodecError> {
        self.profiles().identity.scope(role)
    }

    /// The kind text of one identity role.
    fn identity_kind(&self, kind: XtIdentityKind) -> &'static str {
        self.profiles().identity.kind(kind)
    }

    /// How one site's identity key is read.
    fn identity_key(
        &self,
        _site: XtProjectionSite,
        _candidate: &IdentityCandidate<'_>,
    ) -> XtKeySources {
        XtKeySources::RecordAttr
    }

    /// The `@<site>` tail one identity carries, when it carries one.
    fn identity_tail(&self, _site: XtProjectionSite, _site_key: Option<&str>) -> Option<String> {
        None
    }

    /// The annotation label of one site, when the policy fixes it.
    ///
    /// `None` keeps the caller's default label.
    fn annotation_label(&self, _site: XtProjectionSite) -> Option<&'static str> {
        None
    }

    /// The entity exactness of one site, when the policy states it.
    fn annotation_exactness(&self, _site: XtProjectionSite) -> Option<XtExactness> {
        None
    }

    /// The field exactness one site's annotation carries.
    fn annotation_fields(&self, _site: XtProjectionSite) -> &'static [(&'static str, XtExactness)] {
        &[]
    }

    /// The source stream handle of one stream.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::Malformed`] when the stream name does not admit.
    fn stream_handle(&self, ordinal: usize, kind_label: &str) -> Result<StreamHandle, CodecError> {
        self.profiles().identity.stream_handle(ordinal, kind_label)
    }
}

/// The default emitted-projection policy: the shared output of the generic
/// projection.
#[derive(Clone, Copy)]
pub struct ParasolidProjectionPolicy<'a> {
    profiles: XtProfiles<'a>,
}

impl<'a> ParasolidProjectionPolicy<'a> {
    /// The default policy over the caller's profiles.
    #[must_use]
    pub const fn new(profiles: XtProfiles<'a>) -> Self {
        Self { profiles }
    }
}

const fn default_exactness(site: XtProjectionSite) -> Option<XtExactness> {
    match site {
        XtProjectionSite::UnresolvedSurface
        | XtProjectionSite::UnresolvedCurve
        | XtProjectionSite::UnresolvedBody
        | XtProjectionSite::UnresolvedRegion => Some(XtExactness::Unknown),
        XtProjectionSite::ClosedEdgePoint
        | XtProjectionSite::ClosedEdgeVertex
        | XtProjectionSite::DerivedPointTopology => Some(XtExactness::Inferred),
        XtProjectionSite::RetainedStream => Some(XtExactness::Derived),
        _ => None,
    }
}

const fn default_fields(site: XtProjectionSite) -> &'static [(&'static str, XtExactness)] {
    match site {
        XtProjectionSite::Region => &[("body", XtExactness::Derived)],
        XtProjectionSite::Vertex | XtProjectionSite::Edge | XtProjectionSite::Face => {
            &[("tolerance", XtExactness::Derived)]
        }
        XtProjectionSite::Point => &[("position", XtExactness::Derived)],
        XtProjectionSite::Surface
        | XtProjectionSite::NurbsSurface
        | XtProjectionSite::Curve
        | XtProjectionSite::NurbsCurve
        | XtProjectionSite::Pcurve
        | XtProjectionSite::MeshSurface
        | XtProjectionSite::PolylineCurve
        | XtProjectionSite::BlendSurface
        | XtProjectionSite::OffsetSurface
        | XtProjectionSite::SweptSurface
        | XtProjectionSite::SpunSurface
        | XtProjectionSite::IntersectionCurve
        | XtProjectionSite::TolerantEdgeCurve
        | XtProjectionSite::EdgeParametricCurve => &[("geometry", XtExactness::Derived)],
        XtProjectionSite::BlendConstruction
        | XtProjectionSite::OffsetConstruction
        | XtProjectionSite::SweptConstruction
        | XtProjectionSite::SpunConstruction
        | XtProjectionSite::IntersectionConstruction
        | XtProjectionSite::EdgeParametricConstruction => &[("definition", XtExactness::Derived)],
        XtProjectionSite::IntersectionPcurve => &[
            ("geometry", XtExactness::Derived),
            ("metadata.form.parameter_range", XtExactness::Derived),
        ],
        XtProjectionSite::RetainedStream => &[("links", XtExactness::Derived)],
        _ => &[],
    }
}

impl EmittedProjectionHost for ParasolidProjectionPolicy<'_> {
    fn profiles(&self) -> XtProfiles<'_> {
        self.profiles
    }

    fn identity_key(
        &self,
        site: XtProjectionSite,
        _candidate: &IdentityCandidate<'_>,
    ) -> XtKeySources {
        match site {
            XtProjectionSite::RetainedStream | XtProjectionSite::DerivedPointTopology => {
                XtKeySources::Ordinal
            }
            _ => XtKeySources::RecordAttr,
        }
    }

    fn annotation_label(&self, site: XtProjectionSite) -> Option<&'static str> {
        match site {
            XtProjectionSite::Body
            | XtProjectionSite::Region
            | XtProjectionSite::Shell
            | XtProjectionSite::Face
            | XtProjectionSite::Loop
            | XtProjectionSite::Coedge
            | XtProjectionSite::Edge => site
                .annotation_site()
                .map(|ann| ParasolidAnnotationProfile.label(ann)),
            XtProjectionSite::Point => Some("POINT"),
            _ => None,
        }
    }

    fn annotation_exactness(&self, site: XtProjectionSite) -> Option<XtExactness> {
        default_exactness(site)
    }

    fn annotation_fields(&self, site: XtProjectionSite) -> &'static [(&'static str, XtExactness)] {
        default_fields(site)
    }
}

/// [`ParasolidProjectionPolicy`] that selects [`XtKeySources::Composite`]
/// whenever a candidate carries composite key data.
pub struct CompositeProjectionPolicy<'a>(pub ParasolidProjectionPolicy<'a>);

impl EmittedProjectionHost for CompositeProjectionPolicy<'_> {
    fn profiles(&self) -> XtProfiles<'_> {
        self.0.profiles()
    }

    fn identity_key(
        &self,
        site: XtProjectionSite,
        candidate: &IdentityCandidate<'_>,
    ) -> XtKeySources {
        if candidate.composite.is_some() {
            return XtKeySources::Composite;
        }
        self.0.identity_key(site, candidate)
    }

    fn annotation_label(&self, site: XtProjectionSite) -> Option<&'static str> {
        self.0.annotation_label(site)
    }

    fn annotation_exactness(&self, site: XtProjectionSite) -> Option<XtExactness> {
        self.0.annotation_exactness(site)
    }

    fn annotation_fields(&self, site: XtProjectionSite) -> &'static [(&'static str, XtExactness)] {
        self.0.annotation_fields(site)
    }
}

pub(crate) fn write_exactness(
    annotations: &mut AnnotationBuilder,
    projection: &dyn EmittedProjectionHost,
    site: XtProjectionSite,
    id: impl Into<cadmpeg_ir::annotations::AnnotationKey>,
) {
    if let Some(exactness) = projection.annotation_exactness(site) {
        annotations.exactness(id, exactness.into_ir());
    }
}

pub(crate) fn write_fields(
    annotations: &mut AnnotationBuilder,
    projection: &dyn EmittedProjectionHost,
    site: XtProjectionSite,
    id: impl Into<cadmpeg_ir::annotations::AnnotationKey>,
) -> Result<(), CodecError> {
    let id = id.into();
    for (field, exactness) in projection.annotation_fields(site) {
        annotations
            .field_exactness(&id, *field, exactness.into_ir())
            .map_err(CodecError::from)?;
    }
    Ok(())
}

#[must_use]
pub(crate) fn label_for(
    projection: &dyn EmittedProjectionHost,
    site: XtProjectionSite,
    fallback: &'static str,
) -> &'static str {
    projection.annotation_label(site).unwrap_or(fallback)
}

#[must_use]
pub(crate) fn exactness_for(
    projection: &dyn EmittedProjectionHost,
    site: XtProjectionSite,
    fallback: XtExactness,
) -> XtExactness {
    projection.annotation_exactness(site).unwrap_or(fallback)
}
