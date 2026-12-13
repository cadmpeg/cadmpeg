// SPDX-License-Identifier: Apache-2.0
//! The emitted-projection policy contract.
//!
//! The generic XT projection mints identities, writes annotations, and sets
//! exactness through [`EmittedProjectionHost`]. `ParasolidProjectionPolicy`
//! reproduces the shared defaults; a host implementation replaces the parts its
//! output needs. Every method has a default except [`EmittedProjectionHost::profiles`].

use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::{Exactness, SourceObjectAssociation};

use super::identity::{XtIdScope, XtIdentityKind, XtProfiles, XtScopeRole};
use crate::xmt::NonNullXmt;

/// One site the generic projection mints or annotates.
///
/// Host-only sites are included so a policy can suppress them with
/// [`EmittedProjectionHost::emits`].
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
    /// The IR exactness this policy value states.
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

/// One retained stream record a policy admits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XtRetainedRecord {
    /// Ordinal of the retained stream.
    pub(crate) stream: usize,
    /// Unconsumed byte range of the stream.
    pub(crate) range: std::ops::Range<usize>,
}

/// One candidate record a site's identity key may read.
///
/// The projection records the node and owner XMTs of the record it
/// stages, the record's ordinal in its stream, and the composite key the host
/// composed for a host-keyed site. The policy maps the site to one of them;
/// `crate::xt::emitted::project::mint` reads the value.
#[derive(Debug, Clone, Copy, Default)]
pub struct IdentityCandidate<'a> {
    /// The XMT of the node the identity names.
    pub(crate) node: Option<NonNullXmt>,
    /// The XMT of the record that owns the carrier.
    pub(crate) owner: Option<NonNullXmt>,
    /// The record's ordinal in its stream.
    pub(crate) ordinal: usize,
    /// The composite key a host-composed identity names.
    pub composite: Option<&'a str>,
    /// The site key a site-local identity carries after its `@`, when selected.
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

    /// Whether the projection emits one site.
    fn emits(&self, _site: XtProjectionSite) -> bool {
        true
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

    /// The retained record of one stream, when the policy admits one.
    fn retained_stream(&self, _stream_index: usize) -> Option<XtRetainedRecord> {
        None
    }

    /// Whether one stream's data is retained in its unknown record.
    fn retain_projected_stream(&self, _stream_index: usize) -> bool {
        true
    }

    /// The emitted body kind of one typed body record.
    fn body_kind(&self, kind: BodyKind) -> BodyKind {
        kind
    }

    /// The source object association of one site, when it states one.
    fn source_object(
        &self,
        _site: XtProjectionSite,
        association: Option<SourceObjectAssociation>,
    ) -> Option<SourceObjectAssociation> {
        association
    }

    /// Whether the projection admits one emitted entity.
    fn admit_entity(&self, _site: XtProjectionSite) -> bool {
        true
    }

    /// Whether the projection emits derived point-only topology.
    fn derived_point_topology(&self) -> bool {
        true
    }

    /// Whether the projection annotates stored surface frames.
    fn annotate_surface_frame(&self) -> bool {
        true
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

/// The labels the shared projection writes before any policy.
const fn default_label(site: XtProjectionSite) -> Option<&'static str> {
    match site {
        XtProjectionSite::Body => Some("BODY"),
        XtProjectionSite::Region => Some("REGION"),
        XtProjectionSite::Shell => Some("SHELL"),
        XtProjectionSite::Face => Some("FACE"),
        XtProjectionSite::Loop => Some("LOOP"),
        XtProjectionSite::Coedge => Some("FIN"),
        XtProjectionSite::Edge => Some("EDGE"),
        XtProjectionSite::Point => Some("POINT"),
        _ => None,
    }
}

/// The entity exactness the shared projection writes before any policy.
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

/// The field exactness the shared projection writes before any policy.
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
        default_label(site)
    }

    fn annotation_exactness(&self, site: XtProjectionSite) -> Option<XtExactness> {
        default_exactness(site)
    }

    fn annotation_fields(&self, site: XtProjectionSite) -> &'static [(&'static str, XtExactness)] {
        default_fields(site)
    }
}

/// Write one site's entity exactness through the policy.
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

/// Write one site's field exactness through the policy.
///
/// # Errors
///
/// Returns [`CodecError`] when the annotation field does not admit.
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

/// The annotation label of one site: the policy's fixed label, else `fallback`.
#[must_use]
pub(crate) fn label_for(
    projection: &dyn EmittedProjectionHost,
    site: XtProjectionSite,
    fallback: &'static str,
) -> &'static str {
    projection.annotation_label(site).unwrap_or(fallback)
}

/// The entity exactness of one site: the policy's value, else `fallback`.
#[must_use]
pub(crate) fn exactness_for(
    projection: &dyn EmittedProjectionHost,
    site: XtProjectionSite,
    fallback: XtExactness,
) -> XtExactness {
    projection.annotation_exactness(site).unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::{
        exactness_for, label_for, write_exactness, write_fields, EmittedProjectionHost,
        IdentityCandidate, ParasolidProjectionPolicy, XtExactness, XtKeySources, XtProjectionSite,
    };
    use crate::xt::identity::{
        ParasolidAnnotationProfile, ParasolidIdentityProfile, XtIdScope, XtIdentityKind,
        XtProfiles, XtScopeRole,
    };
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
    use cadmpeg_ir::topology::BodyKind;
    use cadmpeg_ir::{Annotations, Exactness, SourceObjectAssociation};

    const PARASOLID: ParasolidIdentityProfile<'static> = ParasolidIdentityProfile::new("nx");

    fn profiles() -> XtProfiles<'static> {
        XtProfiles::new(&PARASOLID, &ParasolidAnnotationProfile)
    }

    fn policy() -> ParasolidProjectionPolicy<'static> {
        ParasolidProjectionPolicy::new(profiles())
    }

    #[test]
    fn the_default_policy_reproduces_every_hardcoded_topology_label() {
        let policy = policy();
        for (site, label) in [
            (XtProjectionSite::Body, "BODY"),
            (XtProjectionSite::Region, "REGION"),
            (XtProjectionSite::Shell, "SHELL"),
            (XtProjectionSite::Face, "FACE"),
            (XtProjectionSite::Loop, "LOOP"),
            (XtProjectionSite::Coedge, "FIN"),
            (XtProjectionSite::Edge, "EDGE"),
            (XtProjectionSite::Point, "POINT"),
        ] {
            assert_eq!(label_for(&policy, site, "FALLBACK"), label, "{site:?}");
        }
        // Sites the caller labels from its annotation profile keep that label.
        for site in [
            XtProjectionSite::Vertex,
            XtProjectionSite::Surface,
            XtProjectionSite::NurbsSurface,
            XtProjectionSite::Curve,
            XtProjectionSite::NurbsCurve,
            XtProjectionSite::Pcurve,
            XtProjectionSite::IntersectionCurve,
            XtProjectionSite::BlendSurface,
            XtProjectionSite::MeshSurface,
            XtProjectionSite::PolylineCurve,
            XtProjectionSite::DerivedPointTopology,
        ] {
            assert_eq!(
                label_for(&policy, site, "PROFILE_LABEL"),
                "PROFILE_LABEL",
                "{site:?}"
            );
        }
    }

    #[test]
    fn the_default_policy_reproduces_every_entity_exactness() {
        let policy = policy();
        for site in [
            XtProjectionSite::UnresolvedSurface,
            XtProjectionSite::UnresolvedCurve,
            XtProjectionSite::UnresolvedBody,
            XtProjectionSite::UnresolvedRegion,
        ] {
            assert_eq!(
                policy.annotation_exactness(site),
                Some(XtExactness::Unknown),
                "{site:?}"
            );
        }
        for site in [
            XtProjectionSite::ClosedEdgePoint,
            XtProjectionSite::ClosedEdgeVertex,
            XtProjectionSite::DerivedPointTopology,
        ] {
            assert_eq!(
                policy.annotation_exactness(site),
                Some(XtExactness::Inferred),
                "{site:?}"
            );
        }
        assert_eq!(
            policy.annotation_exactness(XtProjectionSite::RetainedStream),
            Some(XtExactness::Derived)
        );
        for site in [
            XtProjectionSite::Body,
            XtProjectionSite::Surface,
            XtProjectionSite::Curve,
            XtProjectionSite::IntersectionCurve,
            XtProjectionSite::Point,
            XtProjectionSite::Shell,
            XtProjectionSite::SurfaceFrame,
        ] {
            assert_eq!(policy.annotation_exactness(site), None, "{site:?}");
        }
        assert_eq!(
            exactness_for(
                &policy,
                XtProjectionSite::IntersectionCurve,
                XtExactness::Unknown
            ),
            XtExactness::Unknown
        );
    }

    #[test]
    fn the_default_policy_reproduces_every_derived_field_set() {
        use XtExactness::Derived;
        let policy = policy();
        for (site, fields) in [
            (XtProjectionSite::Region, &[("body", Derived)][..]),
            (XtProjectionSite::Vertex, &[("tolerance", Derived)]),
            (XtProjectionSite::Edge, &[("tolerance", Derived)]),
            (XtProjectionSite::Face, &[("tolerance", Derived)]),
            (XtProjectionSite::Point, &[("position", Derived)]),
            (XtProjectionSite::Surface, &[("geometry", Derived)]),
            (XtProjectionSite::NurbsSurface, &[("geometry", Derived)]),
            (XtProjectionSite::Curve, &[("geometry", Derived)]),
            (XtProjectionSite::NurbsCurve, &[("geometry", Derived)]),
            (XtProjectionSite::Pcurve, &[("geometry", Derived)]),
            (XtProjectionSite::MeshSurface, &[("geometry", Derived)]),
            (XtProjectionSite::PolylineCurve, &[("geometry", Derived)]),
            (XtProjectionSite::BlendSurface, &[("geometry", Derived)]),
            (XtProjectionSite::OffsetSurface, &[("geometry", Derived)]),
            (XtProjectionSite::SweptSurface, &[("geometry", Derived)]),
            (XtProjectionSite::SpunSurface, &[("geometry", Derived)]),
            (
                XtProjectionSite::IntersectionCurve,
                &[("geometry", Derived)],
            ),
            (
                XtProjectionSite::TolerantEdgeCurve,
                &[("geometry", Derived)],
            ),
            (
                XtProjectionSite::EdgeParametricCurve,
                &[("geometry", Derived)],
            ),
            (
                XtProjectionSite::BlendConstruction,
                &[("definition", Derived)],
            ),
            (
                XtProjectionSite::OffsetConstruction,
                &[("definition", Derived)],
            ),
            (
                XtProjectionSite::SweptConstruction,
                &[("definition", Derived)],
            ),
            (
                XtProjectionSite::SpunConstruction,
                &[("definition", Derived)],
            ),
            (
                XtProjectionSite::IntersectionConstruction,
                &[("definition", Derived)],
            ),
            (
                XtProjectionSite::EdgeParametricConstruction,
                &[("definition", Derived)],
            ),
            (
                XtProjectionSite::IntersectionPcurve,
                &[
                    ("geometry", Derived),
                    ("metadata.form.parameter_range", Derived),
                ],
            ),
            (XtProjectionSite::RetainedStream, &[("links", Derived)]),
        ] {
            assert_eq!(policy.annotation_fields(site), fields, "{site:?}");
        }
        for site in [
            XtProjectionSite::Body,
            XtProjectionSite::Shell,
            XtProjectionSite::ShellComponent,
            XtProjectionSite::Loop,
            XtProjectionSite::Coedge,
            XtProjectionSite::ClosedEdgePoint,
            XtProjectionSite::ClosedEdgeVertex,
            XtProjectionSite::SurfaceFrame,
            XtProjectionSite::UnresolvedSurface,
            XtProjectionSite::UnresolvedCurve,
            XtProjectionSite::UnresolvedBody,
            XtProjectionSite::UnresolvedRegion,
            XtProjectionSite::DerivedPointTopology,
            XtProjectionSite::SyntheticGrouping,
        ] {
            assert!(policy.annotation_fields(site).is_empty(), "{site:?}");
        }
    }

    #[test]
    fn the_default_policy_reproduces_the_identity_scope_kind_and_stream_naming() {
        let policy = policy();
        assert_eq!(
            policy
                .identity_scope(XtScopeRole::Stream(3))
                .unwrap()
                .prefix(),
            "nx:s3"
        );
        assert_eq!(
            policy
                .identity_scope(XtScopeRole::Container)
                .unwrap()
                .prefix(),
            "nx:container"
        );
        assert_eq!(
            policy
                .identity_scope(XtScopeRole::Derived)
                .unwrap()
                .prefix(),
            "nx:derived"
        );
        assert_eq!(policy.identity_kind(XtIdentityKind::Body), "body");
        assert_eq!(policy.identity_kind(XtIdentityKind::Coedge), "fin");
        let handle = policy
            .stream_handle(3, "partition")
            .expect("default stream handle");
        assert!(
            format!("{handle:?}").contains("nx:parasolid#3:partition"),
            "{handle:?}"
        );
        assert_eq!(policy.profiles().identity.format(), "nx");
    }

    #[test]
    fn the_default_policy_states_the_current_key_sources_and_passthroughs() {
        let policy = policy();
        for site in [
            XtProjectionSite::Body,
            XtProjectionSite::Surface,
            XtProjectionSite::Curve,
            XtProjectionSite::Point,
            XtProjectionSite::IntersectionPcurve,
            XtProjectionSite::ClosedEdgePoint,
            XtProjectionSite::UnresolvedSurface,
        ] {
            assert_eq!(
                policy.identity_key(site, &IdentityCandidate::default()),
                XtKeySources::RecordAttr,
                "{site:?}"
            );
        }
        assert_eq!(
            policy.identity_key(
                XtProjectionSite::RetainedStream,
                &IdentityCandidate::default()
            ),
            XtKeySources::Ordinal
        );
        assert_eq!(
            policy.identity_key(
                XtProjectionSite::DerivedPointTopology,
                &IdentityCandidate::default()
            ),
            XtKeySources::Ordinal
        );
        for site in [
            XtProjectionSite::Body,
            XtProjectionSite::Surface,
            XtProjectionSite::RetainedStream,
        ] {
            assert_eq!(policy.identity_tail(site, None), None);
            assert!(policy.emits(site));
            assert!(policy.admit_entity(site));
        }
        assert_eq!(policy.body_kind(BodyKind::Wire), BodyKind::Wire);
        assert_eq!(policy.source_object(XtProjectionSite::Surface, None), None);
        assert_eq!(policy.retained_stream(0), None);
        assert!(policy.retain_projected_stream(0));
        assert!(policy.derived_point_topology());
        assert!(policy.annotate_surface_frame());
    }

    #[test]
    fn the_annotation_helpers_write_the_default_exactness_and_fields() {
        let policy = policy();
        let mut annotations = AnnotationBuilder::new();
        write_exactness(
            &mut annotations,
            &policy,
            XtProjectionSite::UnresolvedSurface,
            cadmpeg_ir::ids::Identity::new("nx:s0:surface#1").unwrap(),
        );
        write_fields(
            &mut annotations,
            &policy,
            XtProjectionSite::Surface,
            cadmpeg_ir::ids::Identity::new("nx:s0:surf#2").unwrap(),
        )
        .expect("default field set admits");
        let built: Annotations = annotations.build();
        assert!(matches!(
            &built.exactness()["nx:s0:surface#1"],
            cadmpeg_ir::annotations::ExactnessNote::Entity {
                entity: cadmpeg_ir::annotations::Inexactness::Unknown,
                ..
            }
        ));
        let note = &built.exactness()["nx:s0:surf#2"];
        assert_eq!(note.entity(), Exactness::ByteExact);
        assert!(note
            .fields()
            .iter()
            .any(|(field, exactness)| field.as_str() == "geometry"
                && *exactness == Exactness::Derived));
    }

    struct CustomPolicy;

    impl EmittedProjectionHost for CustomPolicy {
        fn profiles(&self) -> XtProfiles<'_> {
            profiles()
        }

        fn identity_scope(&self, _role: XtScopeRole) -> Result<XtIdScope, CodecError> {
            XtIdScope::new("sldprt", "brep")
        }

        fn identity_kind(&self, kind: XtIdentityKind) -> &'static str {
            match kind {
                XtIdentityKind::Face => "00_0e",
                other => other.parasolid_name(),
            }
        }

        fn identity_key(
            &self,
            site: XtProjectionSite,
            _candidate: &IdentityCandidate<'_>,
        ) -> XtKeySources {
            match site {
                XtProjectionSite::Surface => XtKeySources::OwnerAttr,
                _ => XtKeySources::RecordAttr,
            }
        }

        fn identity_tail(
            &self,
            _site: XtProjectionSite,
            _site_key: Option<&str>,
        ) -> Option<String> {
            Some("@site".to_owned())
        }

        fn emits(&self, site: XtProjectionSite) -> bool {
            site != XtProjectionSite::Loop
        }

        fn annotation_label(&self, site: XtProjectionSite) -> Option<&'static str> {
            match site {
                XtProjectionSite::Body => Some("00_51_body"),
                XtProjectionSite::Face => Some("00_0e"),
                _ => None,
            }
        }

        fn annotation_exactness(&self, site: XtProjectionSite) -> Option<XtExactness> {
            match site {
                XtProjectionSite::Surface => Some(XtExactness::ByteExact),
                _ => None,
            }
        }

        fn annotation_fields(
            &self,
            site: XtProjectionSite,
        ) -> &'static [(&'static str, XtExactness)] {
            match site {
                XtProjectionSite::Surface => &[("geometry.u_axis", XtExactness::ByteExact)],
                XtProjectionSite::Curve => &[],
                _ => &[],
            }
        }

        fn stream_handle(
            &self,
            _ordinal: usize,
            _kind_label: &str,
        ) -> Result<StreamHandle, CodecError> {
            let name = cadmpeg_ir::StreamName::try_from("sldprt:section".to_owned())
                .map_err(CodecError::malformed)?;
            Ok(StreamHandle::new(name))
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

        fn source_object(
            &self,
            _site: XtProjectionSite,
            association: Option<SourceObjectAssociation>,
        ) -> Option<SourceObjectAssociation> {
            association
        }
    }

    #[test]
    fn a_custom_policy_changes_every_routed_default() {
        let policy = CustomPolicy;
        assert_eq!(
            policy
                .identity_scope(XtScopeRole::Stream(0))
                .unwrap()
                .prefix(),
            "sldprt:brep"
        );
        assert_eq!(policy.identity_kind(XtIdentityKind::Face), "00_0e");
        assert_eq!(
            policy.identity_key(XtProjectionSite::Surface, &IdentityCandidate::default()),
            XtKeySources::OwnerAttr
        );
        assert_eq!(
            policy.identity_tail(XtProjectionSite::Surface, Some("7")),
            Some("@site".to_owned())
        );
        assert!(!policy.emits(XtProjectionSite::Loop));
        assert_eq!(
            label_for(&policy, XtProjectionSite::Body, "BODY"),
            "00_51_body"
        );
        assert_eq!(label_for(&policy, XtProjectionSite::Face, "FACE"), "00_0e");
        assert_eq!(
            policy.annotation_exactness(XtProjectionSite::Surface),
            Some(XtExactness::ByteExact)
        );
        assert!(policy.annotation_fields(XtProjectionSite::Curve).is_empty());
        let handle = policy
            .stream_handle(0, "partition")
            .expect("custom stream handle");
        assert!(
            format!("{handle:?}").contains("sldprt:section"),
            "{handle:?}"
        );
        assert!(!policy.retain_projected_stream(0));
        assert!(!policy.derived_point_topology());
        assert!(!policy.annotate_surface_frame());
    }
}
