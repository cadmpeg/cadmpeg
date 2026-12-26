// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{AttributeJson, AttributeTarget, AttributeValue, SourceAttribute};
use crate::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

impl RewriteIdentities for AttributeTarget {
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        let _depth = ctx.enter_nested("walk typed reference fields")?;

        match self {
            Self::Document => Ok(()),
            Self::Body(id) => id.visit_identity_references(ctx, visitor),
            Self::Face(id) => id.visit_identity_references(ctx, visitor),
            Self::Shell(id) => id.visit_identity_references(ctx, visitor),
            Self::Loop(id) => id.visit_identity_references(ctx, visitor),
            Self::Coedge(id) => id.visit_identity_references(ctx, visitor),
            Self::Edge(id) => id.visit_identity_references(ctx, visitor),
            Self::Vertex(id) => id.visit_identity_references(ctx, visitor),
            Self::Region(id) => id.visit_identity_references(ctx, visitor),
            Self::Surface(id) => id.visit_identity_references(ctx, visitor),
            Self::Curve(id) => id.visit_identity_references(ctx, visitor),
            Self::Point(id) => id.visit_identity_references(ctx, visitor),
            Self::Feature(id) => id.visit_identity_references(ctx, visitor),
            Self::Sketch(id) => id.visit_identity_references(ctx, visitor),
            Self::Parameter(id) => id.visit_identity_references(ctx, visitor),
            Self::ProductDefinition(id) => id.visit_identity_references(ctx, visitor),
            Self::Occurrence(id) => id.visit_identity_references(ctx, visitor),
            Self::Tessellation(id) => id.visit_identity_references(ctx, visitor),
            Self::Pmi(id) => id.visit_identity_references(ctx, visitor),
            Self::Drawing(id) => id.visit_identity_references(ctx, visitor),
            Self::Configuration(id) => id.visit_identity_references(ctx, visitor),
            Self::Record { arena, id } => {
                arena.visit_identity_references(ctx, visitor)?;
                id.visit_identity_references(ctx, visitor)
            }
        }
    }
    fn rewrite_identities(
        self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        let _depth = ctx.enter_nested("typed rewrite variant")?;

        Ok(match self {
            Self::Document => Self::Document,
            Self::Body(id) => Self::Body(id.rewrite_identities(ctx, map)?),
            Self::Face(id) => Self::Face(id.rewrite_identities(ctx, map)?),
            Self::Shell(id) => Self::Shell(id.rewrite_identities(ctx, map)?),
            Self::Loop(id) => Self::Loop(id.rewrite_identities(ctx, map)?),
            Self::Coedge(id) => Self::Coedge(id.rewrite_identities(ctx, map)?),
            Self::Edge(id) => Self::Edge(id.rewrite_identities(ctx, map)?),
            Self::Vertex(id) => Self::Vertex(id.rewrite_identities(ctx, map)?),
            Self::Region(id) => Self::Region(id.rewrite_identities(ctx, map)?),
            Self::Surface(id) => Self::Surface(id.rewrite_identities(ctx, map)?),
            Self::Curve(id) => Self::Curve(id.rewrite_identities(ctx, map)?),
            Self::Point(id) => Self::Point(id.rewrite_identities(ctx, map)?),
            Self::Feature(id) => Self::Feature(id.rewrite_identities(ctx, map)?),
            Self::Sketch(id) => Self::Sketch(id.rewrite_identities(ctx, map)?),
            Self::Parameter(id) => Self::Parameter(id.rewrite_identities(ctx, map)?),
            Self::ProductDefinition(id) => {
                Self::ProductDefinition(id.rewrite_identities(ctx, map)?)
            }
            Self::Occurrence(id) => Self::Occurrence(id.rewrite_identities(ctx, map)?),
            Self::Tessellation(id) => Self::Tessellation(id.rewrite_identities(ctx, map)?),
            Self::Pmi(id) => Self::Pmi(id.rewrite_identities(ctx, map)?),
            Self::Drawing(id) => Self::Drawing(id.rewrite_identities(ctx, map)?),
            Self::Configuration(id) => Self::Configuration(id.rewrite_identities(ctx, map)?),
            Self::Record { arena, id } => Self::Record {
                arena: arena.rewrite_identities(ctx, map)?,
                id: id.rewrite_identities(ctx, map)?,
            },
        })
    }
}

rewrite_enum!(AttributeValue, []; {
    Integer(field0),
    Float(field0),
    Quantity {value, quantity},
    String(field0),
    Boolean(field0),
    Reference(field0),
    Parameter(field0),
    Vector(field0),
    SubReference {object, subelements},
    ExternalReference {document, object, subelements},
    EmptyReference,
});
rewrite_enum!(AttributeJson, []; {
    Null,
    Boolean(field0),
    Integer(field0),
    Unsigned(field0),
    Float(field0),
    String(field0),
    Array(field0),
    Object(field0),
});
rewrite_record!(SourceAttribute, []; {id, target, name, values});

one_zero_enum!(AttributeTarget; {
    Document, Body(value), Face(value), Shell(value), Loop(value), Coedge(value), Edge(value),
    Vertex(value), Region(value), Surface(value), Curve(value), Point(value), Feature(value),
    Sketch(value), Parameter(value), ProductDefinition(value), Occurrence(value),
    Tessellation(value), Pmi(value), Drawing(value), Configuration(value), Record {arena, id},
});
