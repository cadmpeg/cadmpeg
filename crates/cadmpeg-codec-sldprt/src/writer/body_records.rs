// SPDX-License-Identifier: Apache-2.0
//! The geometry records that the topology of a body uses.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_parasolid::xt::encode::{CarrierId, NamedCarriers};

/// The records that the topology of each body of a geometry uses: its regions,
/// shells, faces, loops, coedges, edges and vertices, and the points, surfaces,
/// curves and parameter-space curves that these name. A carrier with no solved
/// cache is written as its construction, so the carriers that its record names
/// are among them.
///
/// A surface that only the construction of a solved carrier names, such as the
/// support of a blend, is not. The encoder writes the face from the solved
/// surface, but refuses a partition with a carrier that it has no record for.
pub(super) struct BodyRecords<'a> {
    geometry: &'a Topology,
    by_body: HashMap<&'a BodyId, HashSet<&'a str>>,
}

impl<'a> BodyRecords<'a> {
    pub(super) fn new(geometry: &'a Topology) -> Self {
        let mut by_body = geometry
            .bodies
            .iter()
            .map(|body| (&body.id, HashSet::from([body.id.as_str()])))
            .collect::<HashMap<_, _>>();
        let shells = geometry
            .shells
            .iter()
            .map(|shell| (&shell.id, shell))
            .collect::<HashMap<_, _>>();
        let mut faces_by_shell = HashMap::<_, Vec<_>>::new();
        for face in &geometry.faces {
            faces_by_shell.entry(&face.shell).or_default().push(face);
        }
        let loops = geometry
            .loops
            .iter()
            .map(|loop_| (&loop_.id, loop_))
            .collect::<HashMap<_, _>>();
        let coedges = geometry
            .coedges
            .iter()
            .map(|coedge| (&coedge.id, coedge))
            .collect::<HashMap<_, _>>();
        let edges = geometry
            .edges
            .iter()
            .map(|edge| (&edge.id, edge))
            .collect::<HashMap<_, _>>();
        let vertices = geometry
            .vertices
            .iter()
            .map(|vertex| (&vertex.id, vertex))
            .collect::<HashMap<_, _>>();
        let named = NamedCarriers::new(geometry);
        for region in &geometry.regions {
            let Some(records) = by_body.get_mut(&region.body) else {
                continue;
            };
            records.insert(region.id.as_str());
            let mut carriers = BTreeSet::new();
            let mut edge_ids = Vec::new();
            let mut vertex_ids = Vec::new();
            for shell_id in region.stated_shells() {
                records.insert(shell_id.as_str());
                let Some(shell) = shells.get(shell_id) else {
                    continue;
                };
                edge_ids.extend(shell.wire_edges());
                vertex_ids.extend(shell.free_vertices());
                for face in faces_by_shell.get(shell_id).into_iter().flatten() {
                    records.insert(face.id.as_str());
                    carriers.insert(CarrierId::Surface(&face.surface));
                    for loop_id in face.loops.stated() {
                        records.insert(loop_id.as_str());
                        let Some(loop_) = loops.get(loop_id) else {
                            continue;
                        };
                        vertex_ids.extend(loop_.vertices());
                        for coedge_id in loop_.coedges() {
                            records.insert(coedge_id.as_str());
                            let Some(coedge) = coedges.get(coedge_id) else {
                                continue;
                            };
                            edge_ids.push(&coedge.edge);
                            records.extend(coedge.pcurves.iter().map(|use_| use_.pcurve.as_str()));
                            let use_curve = coedge.use_curve.iter();
                            carriers.extend(use_curve.map(|use_| CarrierId::Curve(&use_.curve)));
                        }
                    }
                }
            }
            for edge_id in edge_ids {
                records.insert(edge_id.as_str());
                let Some(edge) = edges.get(edge_id) else {
                    continue;
                };
                carriers.extend(edge.curve().map(CarrierId::Curve));
                vertex_ids.extend(edge.vertices());
            }
            named.extend(&mut carriers);
            records.extend(carriers.into_iter().map(CarrierId::as_str));
            for vertex_id in vertex_ids {
                records.insert(vertex_id.as_str());
                records.extend(vertices.get(vertex_id).map(|vertex| vertex.point.as_str()));
            }
        }
        Self { geometry, by_body }
    }

    /// The geometry with the records of the `selected` bodies only.
    /// Subdivision surfaces and constructions stay whole.
    pub(super) fn subset(&self, selected: &[BodyId]) -> Result<Topology, CodecError> {
        let mut ids = HashSet::<&str>::new();
        for body in selected {
            ids.extend(self.by_body.get(body).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "configuration references missing body {}",
                    body.as_str()
                ))
            })?);
        }
        let geometry = self.geometry;
        macro_rules! kept {
            ($arena:ident) => {
                geometry
                    .$arena
                    .iter()
                    .filter(|record| ids.contains(record.id.as_str()))
                    .cloned()
                    .collect()
            };
        }
        Ok(Topology {
            bodies: kept!(bodies),
            regions: kept!(regions),
            shells: kept!(shells),
            faces: kept!(faces),
            loops: kept!(loops),
            coedges: kept!(coedges),
            edges: kept!(edges),
            vertices: kept!(vertices),
            points: kept!(points),
            surfaces: kept!(surfaces),
            curves: kept!(curves),
            pcurves: kept!(pcurves),
            subds: geometry.subds.clone(),
            procedural_surfaces: geometry.procedural_surfaces.clone(),
            procedural_curves: geometry.procedural_curves.clone(),
        })
    }

    /// The bodies that use a record that `message` names as a whole token.
    pub(super) fn named_in(&self, message: &str) -> BTreeSet<BodyId> {
        let tokens = message
            .split_whitespace()
            .map(|token| {
                token.trim_matches(|c: char| {
                    matches!(c, ',' | ';' | ':' | '.' | '(' | ')' | '\'' | '"' | '`')
                })
            })
            .collect::<HashSet<_>>();
        self.by_body
            .iter()
            .filter(|(_, records)| tokens.iter().any(|token| records.contains(token)))
            .map(|(body, _)| (*body).clone())
            .collect()
    }
}
