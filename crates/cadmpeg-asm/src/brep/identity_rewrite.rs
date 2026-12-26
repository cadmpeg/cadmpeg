// SPDX-License-Identifier: Apache-2.0
//! Walk the typed ASM graph without rebuilding it through serde, and move its
//! ids under the scope of one body stream.

use super::annotations::AnnotationRecord;
use super::given_up::WithheldRecord;
use super::{
    ApproximatedProceduralCurveEdge, AsmBrep, Stats, UnboundedFace, UndecodedProceduralCurveEdge,
};
use crate::ids::IdFormat;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};

/// Gives each id of the graph of one body stream the id it takes in the scope
/// `brep/<namespace>/` of its format, so that the graphs of two streams stay
/// disjoint.
#[derive(Clone)]
pub struct Qualifier {
    /// The text that opens an id of the format.
    format: String,
    /// The text that the scope adds after the format.
    inserted: String,
}

impl Qualifier {
    /// The scope `namespace` of `format`.
    #[must_use]
    pub fn new(format: IdFormat, namespace: &str) -> Self {
        Self {
            format: format!("{format}:"),
            inserted: format!("brep/{namespace}/"),
        }
    }

    /// The id `source` takes.
    #[must_use]
    pub fn id(&self, source: &str) -> String {
        let suffix = source.strip_prefix(self.format.as_str()).unwrap_or(source);
        [self.format.as_str(), &self.inserted, suffix].concat()
    }

    /// The map that gives each id of a graph its id in the scope.
    #[must_use]
    pub fn identity_map<'a>(self) -> IdentityMap<'a> {
        self.identity_map_watching(|| ())
    }

    /// [`Self::identity_map`], which calls `foreign` for an id that lacks the
    /// format prefix.
    #[must_use]
    pub fn identity_map_watching<'a>(self, foreign: impl Fn() + Clone + 'a) -> IdentityMap<'a> {
        let Self { format, inserted } = self.clone();
        let rule = move |source: &str| {
            if !source.starts_with(self.format.as_str()) {
                foreign();
            }
            Ok(self.id(source))
        };
        IdentityMap::bijective_prefix(&format, &inserted, rule.clone())
            .unwrap_or_else(|| IdentityMap::new(rule))
    }

    /// `graph` with each of its ids moved into the scope. Ordinary text and
    /// numeric payloads stay.
    ///
    /// # Errors
    ///
    /// An id that the scope makes no identity, or a refusal of the walk.
    pub fn qualify<T: RewriteIdentities>(
        self,
        ctx: &DecodeContext<'_>,
        graph: T,
    ) -> Result<T, CodecError> {
        let mut map = self.identity_map();
        let rewritten = graph.rewrite_identities(ctx, &mut map);
        map.finish()?;
        rewritten
    }
}

macro_rules! graph {
    ($owner:ty; $($field:ident),*) => {
        impl RewriteIdentities for $owner {
            fn visit_identity_references(&self, ctx: &DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>) -> Result<(), CodecError> {
                let _depth = ctx.enter_nested("walk ASM graph references")?;
                $(self.$field.visit_identity_references(ctx, visitor)?;)*
                Ok(())
            }
            fn rewrite_identities(mut self, ctx: &DecodeContext<'_>, map: &mut IdentityMap<'_>) -> Result<Self, CodecError> {
                let _depth = ctx.enter_nested("rewrite ASM graph fields")?;
                $(self.$field = self.$field.rewrite_identities(ctx, map)?;)*
                Ok(self)
            }
        }
    };
}
graph!(AsmBrep; bodies, regions, shells, faces, loops, coedges, edges, vertices, points, surfaces, curves, pcurves, procedural_surfaces, procedural_curves, edge_continuities, edge_ownerships, vertex_ownerships, face_sidedness, face_native_keys, tolerant_coedge_parameters, tolerant_edge_tails, tolerant_vertex_tails, mesh_surface_sentinels, transform_hints, body_native_keys, wire_topologies, attributes, unknowns, stats, annotation_records, unbounded_faces, withheld, undecoded_procedural_curve_edges, approximated_procedural_curve_edges);
graph!(Stats; missing_face_surface_kinds, unknown_surface_kinds, mesh_surface_faces, nurbs_surfaces, nurbs_curves, procedural_curve_kinds, undecoded_pcurve_kinds, partial_procedural_supports, helix_axes_assumed, other_record_kinds);

impl RewriteIdentities for UnboundedFace {
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.face.visit_identity_references(ctx, visitor)
    }
    fn rewrite_identities(
        mut self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        self.face = self.face.rewrite_identities(ctx, map)?;
        Ok(self)
    }
}

impl RewriteIdentities for AnnotationRecord {
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.id.visit_identity_references(ctx, visitor)
    }
    fn rewrite_identities(
        mut self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        self.id = self.id.rewrite_identities(ctx, map)?;
        Ok(self)
    }
}

impl RewriteIdentities for WithheldRecord {
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.dropped.visit_identity_references(ctx, visitor)?;
        self.marked.visit_identity_references(ctx, visitor)
    }
    fn rewrite_identities(
        mut self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        self.dropped = self.dropped.rewrite_identities(ctx, map)?;
        self.marked = self.marked.rewrite_identities(ctx, map)?;
        Ok(self)
    }
}

impl RewriteIdentities for UndecodedProceduralCurveEdge {
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.edge.visit_identity_references(ctx, visitor)
    }
    fn rewrite_identities(
        mut self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        self.edge = self.edge.rewrite_identities(ctx, map)?;
        Ok(self)
    }
}

impl RewriteIdentities for ApproximatedProceduralCurveEdge {
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.edge.visit_identity_references(ctx, visitor)
    }
    fn rewrite_identities(
        mut self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        self.edge = self.edge.rewrite_identities(ctx, map)?;
        Ok(self)
    }
}
