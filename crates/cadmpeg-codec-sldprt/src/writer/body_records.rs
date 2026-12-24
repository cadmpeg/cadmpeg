// SPDX-License-Identifier: Apache-2.0
//! The geometry records that the topology of a body uses.

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::body_reach::{BodyIndex, ReachedIds, UsedRecord};

/// The records that each body of a geometry uses ([`BodyIndex`]).
///
/// A surface that only a construction names, such as the support of a blend,
/// is not among them. The encoder writes the face from the solved surface, but
/// refuses a partition with a carrier that it has no record for.
pub(super) struct BodyRecords<'a> {
    geometry: &'a Topology,
    by_body: HashMap<&'a BodyId, ReachedIds<'a>>,
}

impl<'a> BodyRecords<'a> {
    pub(super) fn new(geometry: &'a Topology) -> Self {
        let index = BodyIndex::new(geometry);
        let by_body = geometry
            .bodies
            .iter()
            .map(|body| (&body.id, index.reach(UsedRecord::Body(&body.id))))
            .collect();
        Self { geometry, by_body }
    }

    /// The geometry with the records of the `selected` bodies only.
    /// Subdivision surfaces and constructions stay whole.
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
