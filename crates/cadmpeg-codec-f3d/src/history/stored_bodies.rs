// SPDX-License-Identifier: Apache-2.0
//! Bind stored-body scopes.

use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::Body;
use std::collections::HashMap;

pub(super) struct ActiveBodies<'a> {
    by_slot: HashMap<i64, Vec<&'a BodyId>>,
    unqualified_source: Option<&'a str>,
}

impl<'a> ActiveBodies<'a> {
    pub(super) fn new(bodies: &'a [Body], primary_brep: Option<&'a str>) -> Self {
        let mut by_slot = HashMap::<i64, Vec<&BodyId>>::new();
        for body in bodies {
            if let Some(slot) = super::body_closures::stable_ref(body.id.as_str()) {
                by_slot.entry(slot).or_default().push(&body.id);
            }
        }
        Self {
            by_slot,
            unqualified_source: primary_brep
                .and_then(|name| name.rsplit('/').next())
                .and_then(|name| name.strip_prefix("BREP.")),
        }
    }

    /// Whether `body` belongs to `source`. An unqualified solid identity joins
    /// every source. An unqualified saved edge joins the primary BREP only.
    fn in_source(&self, body: &BodyId, source: Option<&str>) -> bool {
        let Some(source) = source else {
            return true;
        };
        let id = body.as_str();
        if id.starts_with("f3d:brep:entity#") {
            true
        } else if id.starts_with("f3d:brep:") {
            self.unqualified_source == Some(source)
        } else {
            super::face_resolution::entity_in_brep_source(id, source)
        }
    }

    /// The one identity at `slot` in `source`. Several identities leave the
    /// slot unresolved, whatever their kinds.
    fn unique_member(&self, slot: i64, source: Option<&str>) -> Option<&'a BodyId> {
        let mut matches = self
            .by_slot
            .get(&slot)?
            .iter()
            .copied()
            .filter(|body| self.in_source(body, source));
        let body = matches.next()?;
        (!matches.any(|candidate| candidate != body)).then_some(body)
    }

    /// Whether the only body at `slot` in `source` is a saved free edge.
    pub(super) fn is_saved_edge(&self, slot: i64, source: Option<&str>) -> bool {
        source.is_some()
            && self
                .unique_member(slot, source)
                .is_some_and(cadmpeg_asm::brep::emit::is_saved_free_edge_body)
    }

    /// The result bodies at `slots`. A saved free edge is not a result body.
    pub(super) fn resolve(
        &self,
        slots: &[i64],
        source: Option<&str>,
    ) -> Option<cadmpeg_ir::features::selections::DistinctMembers<BodyId>> {
        let mut bodies = Vec::new();
        for slot in slots {
            let body = self.unique_member(*slot, source)?;
            if cadmpeg_asm::brep::emit::is_saved_free_edge_body(body) {
                return None;
            }
            bodies.push(body.clone());
        }
        bodies.try_into().ok()
    }
}

#[cfg(test)]
mod tests;
