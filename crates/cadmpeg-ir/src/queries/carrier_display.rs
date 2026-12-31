// SPDX-License-Identifier: Apache-2.0
//! The display state of the curves, surfaces and points of a document, and
//! which of them stand alone. A carrier has no field for a colour, a flag or a
//! name, so a binding and an attribute state them.

use std::collections::HashSet;

use crate::appearance::{AppearanceBinding, AppearanceTarget};
use crate::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use crate::brep::Topology;
use crate::identity_hash::FastBuildHasher;
use crate::ids::{
    AppearanceBindingId, AppearanceId, AttributeId, CurveId, Identity, IdentityKey,
    IdentityNamespace, PointId, SurfaceId,
};
use crate::presentation::PresentationItem;
use crate::queries::carrier_use::visit_supports;
use crate::topology::ShellMember;
use crate::{SourceGeometryRole, SourceObjectAssociation};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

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

    /// Each carrier of [`Self::all`] with its source association, for a reader
    /// that states roles. A carrier that other geometry is built from is a
    /// [`SourceGeometryRole::Support`]; one that its source also lists as an
    /// item of its own is [`SourceGeometryRole::Independent`].
    pub fn all_mut(
        geometry: &'a mut Topology,
    ) -> impl Iterator<Item = (Self, &'a mut Option<SourceObjectAssociation>)> {
        let curves = geometry
            .curves
            .iter_mut()
            .map(|curve| (Self::Curve(&curve.id), &mut curve.source_object));
        let surfaces = geometry
            .surfaces
            .iter_mut()
            .map(|surface| (Self::Surface(&surface.id), &mut surface.source_object));
        let points = geometry
            .points
            .iter_mut()
            .map(|point| (Self::Point(&point.id), &mut point.source_object));
        curves.chain(surfaces).chain(points)
    }

    fn id(self) -> &'a Identity {
        match self {
            Self::Curve(id) => id.as_ref(),
            Self::Surface(id) => id.as_ref(),
            Self::Point(id) => id.as_ref(),
        }
    }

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
            values: vec![Some(AttributeValue::String(name.to_owned()))],
            ..SourceAttribute::new(
                AttributeId::compose(namespace, self.key()),
                target.into(),
                "name".to_owned(),
            )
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
            visible,
            ..AppearanceBinding::new(
                AppearanceBindingId::compose(namespace, self.key()),
                target,
                appearance,
            )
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

/// The bindings that state how carriers show, and the number of hidden
/// carriers that no binding can state.
#[derive(Debug, Default)]
pub struct CarrierBindings {
    /// One binding for each carrier with an appearance.
    pub bindings: Vec<AppearanceBinding>,
    /// The hidden carriers without an appearance, which a reader reports.
    pub hidden_without_color: usize,
}

impl CarrierBindings {
    /// State that `carrier` shows with `appearance` and the flag `visible`.
    pub fn state(
        &mut self,
        namespace: &IdentityNamespace,
        carrier: CarrierRef<'_>,
        appearance: Option<AppearanceId>,
        visible: Option<bool>,
    ) {
        if let Some(appearance) = appearance {
            self.bindings
                .push(carrier.binding(namespace, appearance, visible));
        } else if visible == Some(false) {
            self.hidden_without_color += 1;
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

/// The carriers that stand alone in a document: no topology uses them, and no
/// other carrier is built from them.
#[derive(Debug, Default)]
pub struct LooseCarriers<'a>(HashSet<&'a str, FastBuildHasher>);

impl<'a> LooseCarriers<'a> {
    /// The loose curves, surfaces and points of `geometry`. `used` holds the
    /// carriers that its topology uses.
    ///
    /// A carrier that its source states as a support is never loose. A carrier
    /// that a composite curve, a construction or a parameter-space curve names
    /// is loose only where its source states it as independent.
    ///
    /// # Errors
    ///
    /// Propagates the nesting refusal of the reference walk.
    pub fn of(
        ctx: &DecodeContext<'_>,
        geometry: &'a Topology,
        used: &UsedCarriers<'a>,
    ) -> Result<Self, CodecError> {
        Self::beside_left_out(ctx, geometry, used, |_| false)
    }

    /// The loose carriers as [`Self::of`] states them, for a writer that leaves
    /// out a part of the topology: a used carrier for which `left_out` holds is
    /// loose too, unless its source states it as a support.
    ///
    /// # Errors
    ///
    /// Propagates the nesting refusal of the reference walk.
    pub fn beside_left_out(
        ctx: &DecodeContext<'_>,
        geometry: &'a Topology,
        used: &UsedCarriers<'a>,
        left_out: impl Fn(CarrierRef<'a>) -> bool,
    ) -> Result<Self, CodecError> {
        let mut loose = HashSet::default();
        let mut independent = Vec::new();
        for (carrier, source) in CarrierRef::all(geometry) {
            let used = used.contains(carrier);
            if used && !left_out(carrier) {
                continue;
            }
            match source.and_then(|source| source.geometry_role) {
                Some(SourceGeometryRole::Support) => {}
                None if !used => {
                    loose.insert(carrier.id().as_str());
                }
                None | Some(SourceGeometryRole::Independent) => {
                    independent.push(carrier.id().as_str());
                }
            }
        }
        if !loose.is_empty() {
            visit_supports(ctx, geometry, &mut |id| {
                loose.remove(id);
                Ok(())
            })?;
        }
        loose.extend(independent);
        Ok(Self(loose))
    }

    /// Whether `carrier` stands alone.
    #[must_use]
    pub fn contains(&self, carrier: CarrierRef<'_>) -> bool {
        self.0.contains(carrier.id().as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::{CarrierRef, LooseCarriers, UsedCarriers, WireCarriers};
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

    #[test]
    fn a_carrier_is_loose_where_nothing_uses_it_or_its_source_states_it_alone() {
        use crate::geometry::{
            CompositeCurveSegment, CompositeCurveTransition, CurveGeometry, SolvedCurveGeometry,
        };
        use crate::ids::CurveId;
        use crate::{SourceGeometryRole, SourceObjectAssociation};

        let mut ir = crate::examples::unit_cube().unwrap();
        let mut curve = |name: &str, role: Option<SourceGeometryRole>| {
            let mut curve = ir.geometry.curves[0].clone();
            curve.id = CurveId::mint(format!("test:model:curve#{name}")).unwrap();
            curve.source_object = role.map(|role| SourceObjectAssociation {
                geometry_role: Some(role),
                ..SourceObjectAssociation::new(
                    crate::codec_id!("rhino"),
                    cadmpeg_core::text::NonBlankString::new(name).unwrap(),
                )
            });
            ir.geometry.curves.push(curve.clone());
            curve.id
        };
        let independent = Some(SourceGeometryRole::Independent);
        let support = Some(SourceGeometryRole::Support);
        let alone = curve("alone", None);
        curve("support", support);
        let beside = curve("beside", None);
        let pieces = [
            curve("piece", None),
            curve("support-piece", support),
            curve("independent-piece", independent),
        ];
        ir.geometry.coedges[0].use_curve = Some(crate::topology::CoedgeUseCurve {
            curve: beside.clone(),
            parameter_range: crate::scalar::ParameterInterval::UNIT,
        });
        let segments = pieces.clone().map(|curve| CompositeCurveSegment {
            curve,
            same_sense: true,
            transition: CompositeCurveTransition::Continuous,
        });
        ir.geometry.curves[0].geometry = CurveGeometry::Solved(SolvedCurveGeometry::Composite {
            segments: Vec::from(segments).try_into().unwrap(),
            self_intersect: None,
        });

        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let used = UsedCarriers::of(&ir.geometry, WireCarriers::OfTheBody);
        let all = |loose: LooseCarriers<'_>| {
            CarrierRef::all(&ir.geometry)
                .filter(|(carrier, _)| loose.contains(*carrier))
                .map(|(carrier, _)| carrier)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            all(LooseCarriers::of(&ctx, &ir.geometry, &used).unwrap()),
            [&alone, &pieces[2]].map(CarrierRef::Curve)
        );
        let left_out = |carrier: CarrierRef<'_>| carrier == CarrierRef::Curve(&beside);
        let loose = LooseCarriers::beside_left_out(&ctx, &ir.geometry, &used, left_out);
        assert_eq!(
            all(loose.unwrap()),
            [&alone, &beside, &pieces[2]].map(CarrierRef::Curve)
        );
    }
}
