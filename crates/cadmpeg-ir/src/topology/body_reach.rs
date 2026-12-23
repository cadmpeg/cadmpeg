// SPDX-License-Identifier: Apache-2.0
//! The records of one topology that one body reaches.

use std::collections::{HashMap, HashSet, VecDeque};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::document::Topology;
use crate::schema::EntitySchema;

/// One record of a topology, by identity.
#[derive(Clone, Copy)]
enum Record<'a> {
    Body(&'a super::Body),
    Region(&'a super::Region),
    Shell(&'a super::Shell),
    Face(&'a super::Face),
    Loop(&'a super::Loop),
    Coedge(&'a super::Coedge),
    Edge(&'a super::Edge),
    Vertex(&'a super::Vertex),
    /// A carrier. It names a procedural construction or a source object at
    /// most, which the walk does not follow.
    Surface,
    /// A carrier, as for [`Record::Surface`].
    Curve,
    Pcurve(&'a crate::geometry::pcurve::Pcurve),
    Point(&'a super::Point),
}

impl Record<'_> {
    fn references(
        self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        match self {
            Self::Surface | Self::Curve => Ok(()),
            Self::Body(record) => record.visit_references(ctx, visitor),
            Self::Region(record) => record.visit_references(ctx, visitor),
            Self::Shell(record) => record.visit_references(ctx, visitor),
            Self::Face(record) => record.visit_references(ctx, visitor),
            Self::Loop(record) => record.visit_references(ctx, visitor),
            Self::Coedge(record) => record.visit_references(ctx, visitor),
            Self::Edge(record) => record.visit_references(ctx, visitor),
            Self::Vertex(record) => record.visit_references(ctx, visitor),
            Self::Pcurve(record) => record.visit_references(ctx, visitor),
            Self::Point(record) => record.visit_references(ctx, visitor),
        }
    }
}

/// One index of a topology, shared by every body walked in it.
pub struct BodyIndex<'a> {
    table: HashMap<&'a str, Record<'a>>,
    children: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> BodyIndex<'a> {
    /// Indexes the records of `geometry` and the regions, shells and faces
    /// under each parent.
    #[must_use]
    pub fn new(geometry: &'a Topology) -> Self {
        let mut table = HashMap::<&str, Record<'_>>::new();
        macro_rules! index {
            ($arena:ident, $variant:ident) => {
                for record in &geometry.$arena {
                    table.insert(record.identity(), Record::$variant(record));
                }
            };
        }
        index!(bodies, Body);
        index!(regions, Region);
        index!(shells, Shell);
        index!(faces, Face);
        index!(loops, Loop);
        index!(coedges, Coedge);
        index!(edges, Edge);
        index!(vertices, Vertex);
        for record in &geometry.surfaces {
            table.insert(record.identity(), Record::Surface);
        }
        for record in &geometry.curves {
            table.insert(record.identity(), Record::Curve);
        }
        index!(pcurves, Pcurve);
        index!(points, Point);
        let mut children = HashMap::<&str, Vec<&str>>::new();
        for region in &geometry.regions {
            children
                .entry(region.body.as_str())
                .or_default()
                .push(region.id.as_str());
        }
        for shell in &geometry.shells {
            children
                .entry(shell.region.as_str())
                .or_default()
                .push(shell.id.as_str());
        }
        for face in &geometry.faces {
            children
                .entry(face.shell.as_str())
                .or_default()
                .push(face.id.as_str());
        }
        Self { table, children }
    }

    /// The records reachable from `body`, with the count of references that
    /// name no indexed record. Both are empty when `body` is not indexed.
    ///
    /// # Errors
    ///
    /// Returns the refusal of reading a record's references.
    pub fn reach(
        &self,
        ctx: &DecodeContext<'_>,
        body: &str,
    ) -> Result<(HashSet<&'a str>, usize), CodecError> {
        let Some((&start, _)) = self.table.get_key_value(body) else {
            return Ok((HashSet::new(), 0));
        };
        let mut seen = HashSet::from([start]);
        let mut queue = VecDeque::from([start]);
        let mut missing = 0;
        while let Some(id) = queue.pop_front() {
            for &child in self.children.get(id).into_iter().flatten() {
                if seen.insert(child) {
                    queue.push_back(child);
                }
            }
            let Some(record) = self.table.get(id).copied() else {
                continue;
            };
            let mut targets = Vec::new();
            record.references(ctx, &mut |target| {
                targets.push(target.to_owned());
                Ok(())
            })?;
            for target in targets {
                match self.table.get_key_value(target.as_str()) {
                    Some((&key, _)) => {
                        if seen.insert(key) {
                            queue.push_back(key);
                        }
                    }
                    None => missing += 1,
                }
            }
        }
        Ok((seen, missing))
    }
}
