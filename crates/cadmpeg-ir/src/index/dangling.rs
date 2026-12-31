// SPDX-License-Identifier: Apache-2.0
//! The links of a topology record that name no record.

use crate::index::records::TopologyRecords;
use crate::topology::{Coedge, Edge, Face, Loop, LoopBoundary, Region, Shell, Vertex};

/// A record that names other records of its topology.
pub trait Links {
    /// Gives `found` each link of the record that names no record of `records`,
    /// as the role of the link and the identity that it names.
    fn missing_links<'a>(
        &'a self,
        records: &TopologyRecords<'_>,
        found: &mut impl FnMut(&'static str, &'a str),
    );
}

/// Gives `found` the link where `present` does not hold.
fn link<'a>(
    present: bool,
    role: &'static str,
    target: &'a str,
    found: &mut impl FnMut(&'static str, &'a str),
) {
    if !present {
        found(role, target);
    }
}

impl Links for Region {
    fn missing_links<'a>(
        &'a self,
        records: &TopologyRecords<'_>,
        found: &mut impl FnMut(&'static str, &'a str),
    ) {
        let body = self.body.as_str();
        link(records.bodies(body).is_some(), "body", body, found);
        for shell in self.stated_shells() {
            let shell = shell.as_str();
            link(records.shells(shell).is_some(), "shell", shell, found);
        }
    }
}

impl Links for Shell {
    fn missing_links<'a>(
        &'a self,
        records: &TopologyRecords<'_>,
        found: &mut impl FnMut(&'static str, &'a str),
    ) {
        let region = self.region.as_str();
        link(records.regions(region).is_some(), "region", region, found);
        for edge in self.wire_edges() {
            let edge = edge.as_str();
            link(records.edges(edge).is_some(), "wire edge", edge, found);
        }
        for vertex in self.free_vertices() {
            let vertex = vertex.as_str();
            let present = records.vertices(vertex).is_some();
            link(present, "free vertex", vertex, found);
        }
        for cage in self.subds() {
            let cage = cage.as_str();
            let present = records.subds(cage).is_some();
            link(present, "subdivision cage", cage, found);
        }
    }
}

impl Links for Face {
    fn missing_links<'a>(
        &'a self,
        records: &TopologyRecords<'_>,
        found: &mut impl FnMut(&'static str, &'a str),
    ) {
        let shell = self.shell.as_str();
        link(records.shells(shell).is_some(), "shell", shell, found);
        let surface = self.surface.as_str();
        let present = records.surfaces(surface).is_some();
        link(present, "surface", surface, found);
        for loop_ in self.loops.stated() {
            let loop_ = loop_.as_str();
            link(records.loops(loop_).is_some(), "loop", loop_, found);
        }
    }
}

impl Links for Loop {
    fn missing_links<'a>(
        &'a self,
        records: &TopologyRecords<'_>,
        found: &mut impl FnMut(&'static str, &'a str),
    ) {
        let face = self.face.as_str();
        link(records.faces(face).is_some(), "face", face, found);
        match &self.boundary {
            LoopBoundary::Vertex { vertex, pcurves } => {
                let vertex = vertex.as_str();
                link(records.vertices(vertex).is_some(), "vertex", vertex, found);
                for use_ in pcurves {
                    let pcurve = use_.pcurve.as_str();
                    let present = records.pcurves(pcurve).is_some();
                    link(present, "pcurve(vertex use)", pcurve, found);
                }
            }
            LoopBoundary::Ring(ring) => {
                for coedge in ring.coedges() {
                    let coedge = coedge.as_str();
                    link(records.coedges(coedge).is_some(), "coedge", coedge, found);
                }
                for use_ in ring.vertex_uses() {
                    let vertex = use_.vertex.as_str();
                    link(records.vertices(vertex).is_some(), "vertex", vertex, found);
                    let after = use_.after.as_str();
                    let present = records.coedges(after).is_some();
                    link(present, "coedge(vertex-use after)", after, found);
                    for use_ in &use_.pcurves {
                        let pcurve = use_.pcurve.as_str();
                        let present = records.pcurves(pcurve).is_some();
                        link(present, "pcurve(vertex use)", pcurve, found);
                    }
                }
            }
        }
    }
}

impl Links for Coedge {
    fn missing_links<'a>(
        &'a self,
        records: &TopologyRecords<'_>,
        found: &mut impl FnMut(&'static str, &'a str),
    ) {
        let owner = self.owner_loop.as_str();
        link(records.loops(owner).is_some(), "loop", owner, found);
        let edge = self.edge.as_str();
        link(records.edges(edge).is_some(), "edge", edge, found);
        let next = self.radial_next.as_str();
        let present = records.coedges(next).is_some();
        link(present, "coedge(radial_next)", next, found);
        for use_ in &self.pcurves {
            let pcurve = use_.pcurve.as_str();
            link(records.pcurves(pcurve).is_some(), "pcurve", pcurve, found);
        }
        if let Some(use_curve) = &self.use_curve {
            let curve = use_curve.curve.as_str();
            let present = records.curves(curve).is_some();
            link(present, "coedge use curve", curve, found);
        }
    }
}

impl Links for Edge {
    fn missing_links<'a>(
        &'a self,
        records: &TopologyRecords<'_>,
        found: &mut impl FnMut(&'static str, &'a str),
    ) {
        if let Some(curve) = self.curve() {
            let curve = curve.as_str();
            link(records.curves(curve).is_some(), "curve", curve, found);
        }
        if let Some(ends) = &self.ends {
            for (role, vertex) in [("vertex(start)", &ends.start), ("vertex(end)", &ends.end)] {
                let vertex = vertex.as_str();
                link(records.vertices(vertex).is_some(), role, vertex, found);
            }
        }
    }
}

impl Links for Vertex {
    fn missing_links<'a>(
        &'a self,
        records: &TopologyRecords<'_>,
        found: &mut impl FnMut(&'static str, &'a str),
    ) {
        let point = self.point.as_str();
        link(records.points(point).is_some(), "point", point, found);
    }
}
