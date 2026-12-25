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

use crate::design::selection::{OccurrencePath, StepRef};
use crate::document::CadIr;
use crate::index::FastBuildHasher;
use crate::pmi::{PmiAnnotation, PmiDimension, PmiDimensionKind, PmiTarget};
use crate::products::ProductDefinition;
use crate::references::InstanceTarget;
use crate::tessellation::Meshed;
use crate::topology::{LoopBoundary, ShellMember};
use crate::validate::design::records::{DesignRecords, MemberKey};

/// What the targets of one annotation name.
pub(super) enum Agreement<'a> {
    /// No target, or a target that names no context definition.
    None,
    /// Every target names this definition.
    One(&'a str),
    /// Every target names a definition, and they are not the same one.
    Several,
}

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;

/// Body, occurrence, and feature owners used to derive a context definition.
pub(super) struct Context<'a> {
    ir: &'a CadIr,
    body_definition: FastMap<&'a str, Option<&'a str>>,
    face_body: FastMap<&'a str, Option<&'a str>>,
    edge_body: FastMap<&'a str, Option<&'a str>>,
    vertex_body: FastMap<&'a str, Option<&'a str>>,
    point_vertices: FastMap<&'a str, Vec<&'a str>>,
    curve_edges: FastMap<&'a str, Vec<&'a str>>,
    occurrence_definition: FastMap<&'a str, Option<&'a str>>,
    definitions: FastMap<&'a str, &'a ProductDefinition>,
    feature_scopes: OnceCell<FastMap<&'a str, &'a str>>,
    meshes: OnceCell<FastMap<&'a str, &'a Meshed>>,
}

impl<'a> Context<'a> {
    pub(super) fn new(ir: &'a CadIr) -> Self {
        let geometry = &ir.geometry;
        let mut body_definition = FastMap::default();
        let mut occurrence_definition = FastMap::default();
        let mut definitions = FastMap::default();
        for definition in &ir.model.product_definitions {
            definitions.insert(definition.id.as_str(), definition);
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

        let mut region_body = FastMap::default();
        for region in &geometry.regions {
            region_body.insert(region.id.as_str(), region.body.as_str());
        }
        let mut shell_body = FastMap::default();
        for shell in &geometry.shells {
            if let Some(body) = region_body.get(shell.region.as_str()) {
                shell_body.insert(shell.id.as_str(), *body);
            }
        }
        let mut face_body = FastMap::default();
        for face in &geometry.faces {
            if let Some(body) = shell_body.get(face.shell.as_str()) {
                face_body.insert(face.id.as_str(), Some(*body));
            }
        }
        let mut loop_body = FastMap::default();
        for loop_ in &geometry.loops {
            if let Some(body) = face_body.get(loop_.face.as_str()).copied().flatten() {
                loop_body.insert(loop_.id.as_str(), body);
            }
        }
        let coedges: FastMap<&str, &crate::topology::Coedge> = geometry
            .coedges
            .iter()
            .map(|coedge| (coedge.id.as_str(), coedge))
            .collect();
        let mut edge_body = FastMap::default();
        for loop_ in &geometry.loops {
            let body = loop_body.get(loop_.id.as_str()).copied();
            for coedge in loop_.coedges() {
                let Some(coedge) = coedges.get(coedge.as_str()) else {
                    continue;
                };
                match body {
                    Some(body) => insert_consistent(&mut edge_body, coedge.edge.as_str(), body),
                    None => poison(&mut edge_body, coedge.edge.as_str()),
                }
            }
        }
        for shell in &geometry.shells {
            let body = shell_body.get(shell.id.as_str()).copied();
            for member in &shell.members {
                let ShellMember::WireEdge { id } = member else {
                    continue;
                };
                match body {
                    Some(body) => insert_consistent(&mut edge_body, id.as_str(), body),
                    None => poison(&mut edge_body, id.as_str()),
                }
            }
        }

        let mut vertex_body = FastMap::default();
        for edge in &geometry.edges {
            let Some(ends) = &edge.ends else {
                continue;
            };
            for vertex in [ends.start.as_str(), ends.end.as_str()] {
                inherit(&mut vertex_body, &edge_body, vertex, edge.id.as_str());
            }
        }
        for loop_ in &geometry.loops {
            let body = loop_body.get(loop_.id.as_str()).copied();
            match &loop_.boundary {
                LoopBoundary::Vertex { vertex, .. } => match body {
                    Some(body) => insert_consistent(&mut vertex_body, vertex.as_str(), body),
                    None => poison(&mut vertex_body, vertex.as_str()),
                },
                LoopBoundary::Ring(ring) => {
                    for vertex_use in ring.vertex_uses() {
                        match body {
                            Some(body) => insert_consistent(
                                &mut vertex_body,
                                vertex_use.vertex.as_str(),
                                body,
                            ),
                            None => poison(&mut vertex_body, vertex_use.vertex.as_str()),
                        }
                    }
                }
            }
        }
        for shell in &geometry.shells {
            let body = shell_body.get(shell.id.as_str()).copied();
            for member in &shell.members {
                let ShellMember::FreeVertex { id } = member else {
                    continue;
                };
                match body {
                    Some(body) => insert_consistent(&mut vertex_body, id.as_str(), body),
                    None => poison(&mut vertex_body, id.as_str()),
                }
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
            body_definition,
            face_body,
            edge_body,
            vertex_body,
            point_vertices,
            curve_edges,
            occurrence_definition,
            definitions,
            feature_scopes: OnceCell::new(),
            meshes: OnceCell::new(),
        }
    }

    pub(super) fn definition(&self, id: &str) -> Option<&'a ProductDefinition> {
        self.definitions.get(id).copied()
    }

    /// The context definition of a dimension's annotation: its targets and,
    /// for a curve length, the curve the length follows.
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

    /// The definition whose coordinates a datum target states: the one that
    /// its targets name, or the only one of the document where they name none.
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

    /// The context definition that `targets` name.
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
        let step = path.0.first()?;
        let StepRef::Occurrence(occurrence) = &step.occurrence else {
            return None;
        };
        self.occurrence_definition
            .get(occurrence.as_str())
            .copied()
            .flatten()
    }

    fn entity_definition(&self, entity: &PmiTarget) -> Option<&'a str> {
        match entity {
            PmiTarget::Body { body } => self.definition_of_body(body.as_str()),
            PmiTarget::Face { face } => self
                .face_body
                .get(face.as_str())
                .copied()
                .flatten()
                .and_then(|body| self.definition_of_body(body)),
            PmiTarget::Edge { edge } => self
                .edge_body
                .get(edge.as_str())
                .copied()
                .flatten()
                .and_then(|body| self.definition_of_body(body)),
            PmiTarget::Vertex { vertex } => self
                .vertex_body
                .get(vertex.as_str())
                .copied()
                .flatten()
                .and_then(|body| self.definition_of_body(body)),
            PmiTarget::Point { point } => {
                self.agreed(self.point_vertices.get(point.as_str())?, &self.vertex_body)
            }
            PmiTarget::Curve { curve } => {
                self.agreed(self.curve_edges.get(curve.as_str())?, &self.edge_body)
            }
            PmiTarget::Product { product } => self
                .definitions
                .get(product.as_str())
                .map(|definition| definition.id.as_str()),
            PmiTarget::Occurrence { occurrence } => self
                .occurrence_definition
                .get(occurrence.as_str())
                .copied()
                .flatten(),
            PmiTarget::Feature { feature } => self.feature_scope(feature.as_str()),
            PmiTarget::Tessellation { tessellation } => {
                let meshes = self.meshes.get_or_init(|| {
                    let meshes = self.ir.model.tessellations.iter();
                    meshes.map(|mesh| (mesh.id.as_str(), &mesh.of)).collect()
                });
                match meshes.get(tessellation.as_str())? {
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

    /// Every use names one definition. A use with no body, or two definitions,
    /// is no context: the specification requires each of them.
    fn agreed(
        &self,
        ids: &[&'a str],
        bodies: &FastMap<&'a str, Option<&'a str>>,
    ) -> Option<&'a str> {
        if ids.is_empty() {
            return None;
        }
        let mut found = None;
        for id in ids {
            let definition = self.definition_of_body(bodies.get(id).copied().flatten()?)?;
            match found {
                None => found = Some(definition),
                Some(current) if current == definition => {}
                Some(_) => return None,
            }
        }
        found
    }

    fn definition_of_body(&self, body: &str) -> Option<&'a str> {
        self.body_definition.get(body).copied().flatten()
    }

    /// The definition whose scope owns the feature. A path on the target is
    /// the path rule, not this one.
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
pub struct PmiContexts<'a>(Context<'a>);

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

fn poison<'a>(map: &mut FastMap<&'a str, Option<&'a str>>, key: &'a str) {
    map.insert(key, None);
}

/// A vertex inherits an edge's body. An edge whose uses disagree poisons it.
fn inherit<'a>(
    vertices: &mut FastMap<&'a str, Option<&'a str>>,
    edges: &FastMap<&'a str, Option<&'a str>>,
    vertex: &'a str,
    edge: &str,
) {
    match edges.get(edge).copied() {
        Some(Some(body)) => insert_consistent(vertices, vertex, body),
        Some(None) => poison(vertices, vertex),
        None => {}
    }
}
