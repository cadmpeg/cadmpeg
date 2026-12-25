// SPDX-License-Identifier: Apache-2.0
//! The geometry records that the topology of a body uses.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::body_reach::{BodyIndex, ReachedIds, UsedRecord};
use cadmpeg_parasolid::xt::encode::{CarrierId, NamedCarriers};

pub(super) struct BodyRecords<'a> {
    geometry: &'a Topology,
    by_body: HashMap<&'a BodyId, ReachedIds<'a>>,
}

impl<'a> BodyRecords<'a> {
    pub(super) fn new(geometry: &'a Topology) -> Self {
        let index = BodyIndex::new(geometry);
        let named = NamedCarriers::new(geometry);
        let by_body = geometry
            .bodies
            .iter()
            .map(|body| (&body.id, written_records(&index, &named, &body.id)))
            .collect();
        Self { geometry, by_body }
    }

    pub(super) fn subset(&self, selected: &[BodyId]) -> Result<Topology, CodecError> {
        let mut ids = ReachedIds::default();
        for body in selected {
            ids.extend(self.by_body.get(body).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "configuration references missing body {}",
                    body.as_str()
                ))
            })?);
        }
        let mut subset = self.geometry.subset(|id| ids.contains(id));
        subset.subds.clone_from(&self.geometry.subds);
        subset
            .procedural_surfaces
            .clone_from(&self.geometry.procedural_surfaces);
        subset
            .procedural_curves
            .clone_from(&self.geometry.procedural_curves);
        Ok(subset)
    }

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

fn written_records<'a>(
    index: &BodyIndex<'a>,
    named: &NamedCarriers<'a>,
    body: &'a BodyId,
) -> ReachedIds<'a> {
    let mut reached = ReachedIds::default();
    let mut carriers = BTreeSet::new();
    index.walk(UsedRecord::Body(body), |record| {
        match record {
            UsedRecord::Surface(id) => {
                carriers.insert(CarrierId::Surface(id));
            }
            UsedRecord::Curve(id) => {
                carriers.insert(CarrierId::Curve(id));
            }
            _ => {}
        }
        reached.insert(record.as_str())
    });
    named.extend(&mut carriers);
    for carrier in carriers {
        let start = match carrier {
            CarrierId::Surface(id) => UsedRecord::Surface(id),
            CarrierId::Curve(id) => UsedRecord::Curve(id),
        };
        index.walk(start, |record| reached.insert(record.as_str()));
    }
    reached
}
