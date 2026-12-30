// SPDX-License-Identifier: Apache-2.0
//! The context definition of a PMI annotation (§8, §8.1).
//!
//! A target with a path takes the definition that holds the path's first
//! occurrence, and does not fall through to the entity when that step does
//! not resolve. A target with no path takes the definition that owns the
//! entity. `Annotation`, `ViewElement`, `External`, and `Unresolved` have none
//! either way.
//! `Surface` and `Subd` have none without a path: the specification names no
//! owner for them. One target with no context means the annotation has none.

use cadmpeg_core::collections::insert_consistent;
use std::cell::OnceCell;
use std::collections::HashMap;

use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDimension, PmiDimensionKind, PmiTarget};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::queries::design::{DesignRecords, MemberKey};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::owners::EntityOwners;

pub(super) enum Agreement<'a> {
    None,
    One(&'a str),
    Several,
}

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;

pub(super) struct Context<'a, 'idx> {
    ir: &'a CadIr,
    ids: Option<&'idx ModelIndex<'a>>,
    body_definition: FastMap<&'a str, Option<&'a str>>,
    owners: OnceCell<EntityOwners<'a>>,
    point_vertices: FastMap<&'a str, Vec<&'a str>>,
    curve_edges: FastMap<&'a str, Vec<&'a str>>,
    occurrence_definition: FastMap<&'a str, Option<&'a str>>,
    definitions: FastMap<&'a str, &'a ProductDefinition>,
    feature_scopes: OnceCell<FastMap<&'a str, &'a str>>,
    meshes: OnceCell<FastMap<&'a str, &'a Meshed>>,
}

impl<'a, 'idx> Context<'a, 'idx> {
    pub(super) fn new(ir: &'a CadIr) -> Self {
        Self::build(ir, None)
    }

    pub(super) fn with_index(ir: &'a CadIr, ids: &'idx ModelIndex<'a>) -> Self {
        Self::build(ir, Some(ids))
    }

    fn build(ir: &'a CadIr, ids: Option<&'idx ModelIndex<'a>>) -> Self {
        let geometry = &ir.geometry;
        let mut body_definition = FastMap::default();
        let mut occurrence_definition = FastMap::default();
        let mut definitions = FastMap::default();
        for definition in &ir.model.product_definitions {
            if ids.is_none() {
                definitions.insert(definition.id.as_str(), definition);
            }
            for body in &definition.bodies {
                insert_consistent(&mut body_definition, body.as_str(), definition.id.as_str());
            }
            for occurrence in &definition.occurrences {
                insert_consistent(
                    &mut occurrence_definition,
                    occurrence.as_str(),
                    definition.id.as_str(),
                );
            }
        }

        let mut point_vertices: FastMap<&str, Vec<&str>> = FastMap::default();
        for vertex in &geometry.vertices {
            point_vertices
                .entry(vertex.point.as_str())
                .or_default()
                .push(vertex.id.as_str());
        }
        let mut curve_edges: FastMap<&str, Vec<&str>> = FastMap::default();
        for edge in &geometry.edges {
            if let Some(curve) = edge.curve() {
                curve_edges
                    .entry(curve.as_str())
                    .or_default()
                    .push(edge.id.as_str());
            }
        }
        for coedge in &geometry.coedges {
            if let Some(use_curve) = &coedge.use_curve {
                curve_edges
                    .entry(use_curve.curve.as_str())
                    .or_default()
                    .push(coedge.edge.as_str());
            }
        }

        Self {
            ir,
            ids,
            body_definition,
            owners: OnceCell::new(),
            point_vertices,
            curve_edges,
            occurrence_definition,
            definitions,
            feature_scopes: OnceCell::new(),
            meshes: OnceCell::new(),
        }
    }

    pub(super) fn definition(&self, id: &str) -> Option<&'a ProductDefinition> {
        match self.ids {
            Some(ids) => ids.product_definitions(id, StandardIndex),
            None => self.definitions.get(id).copied(),
        }
    }

    pub(super) fn of_dimension(
        &self,
        annotation: &PmiAnnotation,
        dimension: &PmiDimension,
    ) -> Agreement<'a> {
        let path = match &dimension.dimension {
            PmiDimensionKind::CurveLength { path } => path.as_slice(),
            _ => &[],
        };
        self.of_targets(annotation.targets.iter().chain(path))
    }

    pub(super) fn of_datum_target(&self, annotation: &PmiAnnotation) -> Option<&'a str> {
        match self.of_targets(annotation.targets.iter()) {
            Agreement::One(definition) => Some(definition),
            Agreement::None => match &self.ir.model.product_definitions[..] {
                [definition] => Some(definition.id.as_str()),
                _ => None,
            },
            Agreement::Several => None,
        }
    }

    fn of_targets<'t>(
        &self,
        targets: impl Iterator<Item = &'t InstanceTarget<PmiTarget>>,
    ) -> Agreement<'a> {
        let mut found = None;
        for target in targets {
            let Some(definition) = self.of_target(target) else {
                return Agreement::None;
            };
            match found {
                None => found = Some(definition),
                Some(current) if current == definition => {}
                Some(_) => return Agreement::Several,
            }
        }
        match found {
            Some(definition) => Agreement::One(definition),
            None => Agreement::None,
        }
    }

    fn of_target(&self, target: &InstanceTarget<PmiTarget>) -> Option<&'a str> {
        if matches!(
            target.entity,
            PmiTarget::Annotation { .. }
                | PmiTarget::ViewElement { .. }
                | PmiTarget::External { .. }
                | PmiTarget::Unresolved { .. }
        ) {
            return None;
        }
        if let Some(path) = &target.path {
            return self.path_definition(path);
        }
        self.entity_definition(&target.entity)
    }

    fn path_definition(&self, path: &OccurrencePath) -> Option<&'a str> {
        let occurrence = path.first_occurrence_id()?;
        self.occurrence_definition
            .get(occurrence.as_str())
            .copied()
            .flatten()
    }

    fn entity_definition(&self, entity: &PmiTarget) -> Option<&'a str> {
        match entity {
            PmiTarget::Body { body } => self.definition_of_body(body.as_str()),
            PmiTarget::Face { face } => {
                self.definition_of_holder(&self.owners().of_face(face.as_str()))
            }
            PmiTarget::Edge { edge } => {
                self.definition_of_holder(&self.owners().of_edge(edge.as_str()))
            }
            PmiTarget::Vertex { vertex } => {
                self.definition_of_holder(&self.owners().of_vertex(vertex.as_str()))
            }
            PmiTarget::Point { point } => {
                let vertices = self.point_vertices.get(point.as_str())?;
                self.agreed(vertices, |vertex| self.owners().of_vertex(vertex))
            }
            PmiTarget::Curve { curve } => {
                let edges = self.curve_edges.get(curve.as_str())?;
                self.agreed(edges, |edge| self.owners().of_edge(edge))
            }
            PmiTarget::Product { product } => self
                .definition(product.as_str())
                .map(|definition| definition.id.as_str()),
            PmiTarget::Occurrence { occurrence } => self
                .occurrence_definition
                .get(occurrence.as_str())
                .copied()
                .flatten(),
            PmiTarget::Feature { feature } => self.feature_scope(feature.as_str()),
            PmiTarget::Tessellation { tessellation } => {
                let of = match self.ids {
                    Some(ids) => &ids.tessellations(tessellation.as_str(), StandardIndex)?.of,
                    None => {
                        let meshes = self.meshes.get_or_init(|| {
                            let meshes = self.ir.model.tessellations.iter();
                            meshes.map(|mesh| (mesh.id.as_str(), &mesh.of)).collect()
                        });
                        meshes.get(tessellation.as_str())?
                    }
                };
                match of {
                    Meshed::Body { body, .. } => self.definition_of_body(body.as_str()),
                    Meshed::Display { definition } | Meshed::Definition { definition, .. } => {
                        Some(definition.as_str())
                    }
                    Meshed::Presentation { .. } | Meshed::Unresolved => None,
                }
            }
            PmiTarget::Surface { .. } | PmiTarget::Subd { .. } => None,
            PmiTarget::Annotation { .. }
            | PmiTarget::ViewElement { .. }
            | PmiTarget::External { .. }
            | PmiTarget::Unresolved { .. } => None,
        }
    }

    fn agreed(&self, ids: &[&'a str], bodies: impl Fn(&str) -> Vec<&'a str>) -> Option<&'a str> {
        if ids.is_empty() {
            return None;
        }
        let mut found = None;
        for id in ids {
            let definition = self.definition_of_holder(&bodies(id))?;
            match found {
                None => found = Some(definition),
                Some(current) if current == definition => {}
                Some(_) => return None,
            }
        }
        found
    }

    fn owners(&self) -> &EntityOwners<'a> {
        (self.owners).get_or_init(|| EntityOwners::from_topologies(&[&self.ir.geometry]))
    }

    fn definition_of_holder(&self, bodies: &[&str]) -> Option<&'a str> {
        let [body] = bodies else { return None };
        self.definition_of_body(body)
    }

    fn definition_of_body(&self, body: &str) -> Option<&'a str> {
        self.body_definition.get(body).copied().flatten()
    }

    fn feature_scope(&self, feature: &str) -> Option<&'a str> {
        self.feature_scopes
            .get_or_init(|| {
                let records = DesignRecords::new(self.ir);
                records
                    .features
                    .keys()
                    .filter_map(|&id| {
                        records
                            .scope_of(MemberKey::Feature(id))
                            .map(|scope| (id, scope))
                    })
                    .collect()
            })
            .get(feature)
            .copied()
    }
}

/// The context definitions of the targets of a document.
pub struct PmiContexts<'a>(Context<'a, 'a>);

impl<'a> PmiContexts<'a> {
    /// The contexts of `ir`.
    pub fn new(ir: &'a CadIr) -> Self {
        Self(Context::new(ir))
    }

    /// The definition that `target` names.
    pub fn of_target(&self, target: &InstanceTarget<PmiTarget>) -> Option<&'a str> {
        self.0.of_target(target)
    }

    /// The definition whose coordinates a datum target states.
    pub fn of_datum_target(&self, annotation: &PmiAnnotation) -> Option<&'a str> {
        self.0.of_datum_target(annotation)
    }

    /// The definition that the targets of a dimension name.
    pub fn of_dimension(
        &self,
        annotation: &PmiAnnotation,
        dimension: &PmiDimension,
    ) -> Option<&'a str> {
        match self.0.of_dimension(annotation, dimension) {
            Agreement::One(definition) => Some(definition),
            Agreement::None | Agreement::Several => None,
        }
    }
}
