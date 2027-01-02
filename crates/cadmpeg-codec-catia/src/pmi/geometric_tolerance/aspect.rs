// SPDX-License-Identifier: Apache-2.0
//! The geometry that a source shape aspect groups (`catia.md` §7.3.1).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::pmi::PmiTarget;

use super::{inline_type, Graph};
use crate::native::display::record_key;
use crate::native::entity_record::CatiaEntityRecord;

pub(super) const ASPECT: &str = "CATMmrTTRS";
const COMPONENT: &str = "CATMmrRGE";

/// The current geometry of each stored selection, by its record key.
pub(crate) type SelectedTargets = BTreeMap<String, Vec<PmiTarget>>;

enum Part<'g> {
    Group(Vec<u32>),
    Geometry(&'g [PmiTarget]),
}

/// The targets of the shape aspects of one annotation, without repetition.
#[derive(Default)]
pub(super) struct Targets {
    pub(super) found: Vec<PmiTarget>,
    pub(super) unresolved: usize,
    stated: HashSet<String>,
}

impl Targets {
    fn add(&mut self, target: PmiTarget) -> Result<(), CodecError> {
        let key = identity(&target).ok_or_else(|| {
            CodecError::malformed("a CATIA shape aspect names an entity of another kind")
        })?;
        if self.stated.insert(key.to_owned()) {
            self.unresolved = self
                .unresolved
                .checked_add(usize::from(target.unresolved_text().is_some()))
                .ok_or_else(|| {
                    CodecError::malformed("CATIA shape aspect unresolved target count overflow")
                })?;
            self.found.push(target);
        }
        Ok(())
    }
}

pub(super) fn identity(target: &PmiTarget) -> Option<&str> {
    match target {
        PmiTarget::Face { face } => Some(face.as_str()),
        PmiTarget::Edge { edge } => Some(edge.as_str()),
        PmiTarget::Feature { feature } => Some(feature.as_str()),
        target => target.unresolved_text(),
    }
}

impl<'a> Graph<'a, '_, '_> {
    /// Adds the geometry of each component of `aspect`. A component without a
    /// current face, edge, or plane adds its own source identity.
    pub(super) fn aspect(
        &self,
        ctx: &DecodeContext<'_>,
        aspect: &'a CatiaEntityRecord,
        targets: &mut Targets,
    ) -> Result<(), CodecError> {
        let mut entered = HashSet::new();
        let mut open = vec![aspect];
        while let Some(entity) = open.pop() {
            if !entered.insert(entity.entity_id) {
                continue;
            }
            ctx.charge_entities(1, "read a CATIA shape aspect")?;
            let part = self.part(entity);
            let members = match &part {
                Some(Part::Group(members)) => members
                    .iter()
                    .map(|id| Some(self.record(*id)?.0))
                    .collect::<Option<Vec<_>>>(),
                _ => None,
            };
            match (part, members) {
                (Some(Part::Geometry(geometry)), _) => {
                    for target in geometry {
                        targets.add(target.clone())?;
                    }
                }
                (_, Some(members)) => open.extend(members.into_iter().rev()),
                _ => {
                    if let Some(id) = NonBlankString::new(entity.id.clone()) {
                        let codec = cadmpeg_ir::codec_id!("catia");
                        targets.add(PmiTarget::unresolved(codec, id))?;
                    }
                }
            }
        }
        Ok(())
    }

    fn part(&self, entity: &CatiaEntityRecord) -> Option<Part<'_>> {
        let id = entity.entity_id;
        match inline_type(entity, self.catalog)? {
            ASPECT => {
                let field = self.selected(id, ["Components", "RGESpecObject"])?;
                (field.parameters.count == 0 && field.references.count > 0).then_some(())?;
                let members = (0..field.references.count)
                    .map(|at| field.references.reference(at)?.entity())
                    .collect::<Option<Vec<_>>>()?;
                Some(Part::Group(members))
            }
            COMPONENT => {
                let field = self.selected(id, ["AgregatedGeom", "RGEComponent"])?;
                (field.references.count == 0).then_some(())?;
                let selection = record_key(self.root.byte_offset, field.parameters.single()?);
                Some(Part::Geometry(self.targets.get(&selection)?))
            }
            _ => None,
        }
    }
}
