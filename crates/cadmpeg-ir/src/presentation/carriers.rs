// SPDX-License-Identifier: Apache-2.0
//! The display state of the curves, surfaces and points of a document. A
//! carrier has no field for a colour, a flag or a name, so a binding and an
//! attribute state them.

use std::collections::{BTreeMap, HashSet};

use crate::appearance::{AppearanceBinding, AppearanceTarget};
use crate::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use crate::document::Topology;
use crate::ids::{
    AppearanceBindingId, AppearanceId, AttributeId, CurveId, Identity, IdentityKey,
    IdentityNamespace, PointId, SurfaceId,
};
use crate::index::FastBuildHasher;
use crate::presentation::PresentationItem;
use crate::topology::ShellMember;
use crate::SourceObjectAssociation;

/// One curve, surface or point of a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarrierRef<'a> {
    /// A model-space curve.
    Curve(&'a CurveId),
    /// A surface.
    Surface(&'a SurfaceId),
    /// A point.
    Point(&'a PointId),
}

impl<'a> CarrierRef<'a> {
    /// The curves, the surfaces and the points of `geometry`, each with its
    /// source association.
    pub fn all(
        geometry: &'a Topology,
    ) -> impl Iterator<Item = (Self, Option<&'a SourceObjectAssociation>)> {
        let curves = geometry
            .curves
            .iter()
            .map(|curve| (Self::Curve(&curve.id), curve.source_object.as_ref()));
        let surfaces = geometry
            .surfaces
            .iter()
            .map(|surface| (Self::Surface(&surface.id), surface.source_object.as_ref()));
        let points = geometry
            .points
            .iter()
            .map(|point| (Self::Point(&point.id), point.source_object.as_ref()));
        curves.chain(surfaces).chain(points)
    }

    fn id(self) -> &'a Identity {
        match self {
            Self::Curve(id) => id.as_ref(),
            Self::Surface(id) => id.as_ref(),
            Self::Point(id) => id.as_ref(),
        }
    }

    /// The identity key of the records stated about this carrier.
    fn key(self) -> IdentityKey {
        match self {
            Self::Curve(id) => crate::identity_key!("curve.").then(id.key()),
            Self::Surface(id) => crate::identity_key!("surface.").then(id.key()),
            Self::Point(id) => crate::identity_key!("point.").then(id.key()),
        }
    }

    /// The attribute of `namespace` that states the name of this carrier.
    #[must_use]
    pub fn name_attribute(self, namespace: &IdentityNamespace, name: &str) -> SourceAttribute {
        let target = match self {
            Self::Curve(id) => AttributeTarget::Curve(id.clone()),
            Self::Surface(id) => AttributeTarget::Surface(id.clone()),
            Self::Point(id) => AttributeTarget::Point(id.clone()),
        };
        SourceAttribute {
            id: AttributeId::compose(namespace, self.key()),
            target: target.into(),
            name: "name".to_owned(),
            values: vec![Some(AttributeValue::String(name.to_owned()))],
        }
    }

    /// The binding of `namespace` that gives this carrier `appearance` and
    /// the flag `visible`.
    #[must_use]
    pub fn binding(
        self,
        namespace: &IdentityNamespace,
        appearance: AppearanceId,
        visible: Option<bool>,
    ) -> AppearanceBinding {
        let target = match self {
            Self::Curve(id) => AppearanceTarget::Curve(id.clone()),
            Self::Surface(id) => AppearanceTarget::Surface(id.clone()),
            Self::Point(id) => AppearanceTarget::Point(id.clone()),
        };
        AppearanceBinding {
            id: AppearanceBindingId::compose(namespace, self.key()),
            target: target.into(),
            appearance,
            precedence: None,
            source_entity_id: None,
            visible,
            channels: BTreeMap::new(),
            native_ref: None,
        }
    }

    /// This carrier as an item of a presentation layer.
    #[must_use]
    pub fn presentation_item(self) -> PresentationItem {
        match self {
            Self::Curve(id) => PresentationItem::Curve { curve: id.clone() },
            Self::Surface(id) => PresentationItem::Surface {
                surface: id.clone(),
            },
            Self::Point(id) => PresentationItem::Point { point: id.clone() },
        }
    }
}

/// What the curve of a wire edge and the point of a free vertex are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireCarriers {
    /// Parts of the body that holds the edge or the vertex.
    OfTheBody,
    /// Source entities with a display of their own.
    Free,
}

/// The carriers that the topology of a document names.
#[derive(Debug)]
pub struct UsedCarriers<'a>(HashSet<&'a Identity, FastBuildHasher>);

impl<'a> UsedCarriers<'a> {
    /// The carriers that the faces, the coedges, the edges and the vertices of
    /// `geometry` name, without those of the wire edges and the free vertices
    /// where `wires` counts them as free.
    #[must_use]
    pub fn of(geometry: &'a Topology, wires: WireCarriers) -> Self {
        let mut free: HashSet<&Identity, FastBuildHasher> = HashSet::default();
        if wires == WireCarriers::Free {
            let members = geometry.shells.iter().flat_map(|shell| &shell.members);
            free.extend(members.filter_map(|member| match member {
                ShellMember::WireEdge { id } => Some(id.as_ref()),
                ShellMember::FreeVertex { id } => Some(id.as_ref()),
                ShellMember::Subd { .. } => None,
            }));
        }
        let edges = geometry
            .edges
            .iter()
            .filter(|edge| !free.contains(edge.id.as_ref()))
            .filter_map(|edge| edge.curve().map(AsRef::as_ref));
        let vertices = geometry
            .vertices
            .iter()
            .filter(|vertex| !free.contains(vertex.id.as_ref()))
            .map(|vertex| vertex.point.as_ref());
        let coedges = geometry
            .coedges
            .iter()
            .filter_map(|coedge| Some(coedge.use_curve.as_ref()?.curve.as_ref()));
        let faces = geometry.faces.iter().map(|face| face.surface.as_ref());
        Self(edges.chain(vertices).chain(coedges).chain(faces).collect())
    }

    /// Whether the topology names `carrier`.
    #[must_use]
    pub fn contains(&self, carrier: CarrierRef<'_>) -> bool {
        self.0.contains(carrier.id())
    }
}

#[cfg(test)]
mod tests {
    use super::{CarrierRef, UsedCarriers, WireCarriers};
    use crate::document::CadIr;

    #[test]
    fn the_curve_of_a_wire_edge_is_free_where_the_source_shows_it_alone() {
        let mut ir = crate::examples::unit_cube().unwrap();
        let wire = |ir: &mut CadIr, name: &str| {
            let edge = &ir.geometry.edges[0];
            let mut copy = edge.clone();
            let mut curve = ir.geometry.curves[0].clone();
            copy.id = format!("test:model:edge#{name}").try_into().unwrap();
            curve.id = format!("test:model:curve#{name}").try_into().unwrap();
            copy.carrier = crate::topology::EdgeCarrier::unbounded(Some(curve.id.clone()));
            ir.geometry.shells[0]
                .members
                .push(crate::topology::ShellMember::WireEdge {
                    id: copy.id.clone(),
                });
            ir.geometry.edges.push(copy);
            ir.geometry.curves.push(curve);
        };
        wire(&mut ir, "wire");
        let named = ir.geometry.curves.last().unwrap().id.clone();
        let free = |wires| {
            let used = UsedCarriers::of(&ir.geometry, wires);
            CarrierRef::all(&ir.geometry)
                .filter(|(carrier, _)| !used.contains(*carrier))
                .map(|(carrier, _)| carrier)
                .collect::<Vec<_>>()
        };
        assert_eq!(free(WireCarriers::OfTheBody), []);
        assert_eq!(free(WireCarriers::Free), [CarrierRef::Curve(&named)]);
    }
}
