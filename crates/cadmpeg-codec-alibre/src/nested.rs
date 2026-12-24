// SPDX-License-Identifier: Apache-2.0
//! The components below a subassembly that a parent assembly names.
//!
//! An inclusion of a subassembly lists one member for each component below it,
//! and attribute 6 of that member is the GUID of a member in the file of the
//! subassembly (`alibre.md` §5.2.2). That member can itself name a component
//! of a further subassembly, by the same attribute. A member thus names one
//! component through a path of occurrences.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::transform::Transform;

use crate::assembly::Member;
use crate::configurations::Configurations;
use crate::merge::{scoped, scoped_datums};
use crate::operands::Elements;
use crate::references::Record;

/// The component that a member of an assembly names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reached {
    /// The occurrences from the assembly to the component, outermost first.
    pub(crate) path: Vec<OccurrenceId>,
    /// The placement of the component in the frame of the assembly, or `None`
    /// where an occurrence of the path has no rigid placement.
    pub(crate) placement: Option<Transform>,
    /// The definition of the component.
    pub(crate) component: ProductDefinitionId,
    /// The file name of the component.
    pub(crate) file: String,
    /// Whether the assembly hides the component.
    pub(crate) hidden: bool,
}

impl Reached {
    /// The same component, reached through an occurrence of the assembly that
    /// this path starts in.
    pub(crate) fn through(&self, outer: &OccurrenceId, placement: Option<Transform>) -> Self {
        let mut path = Vec::with_capacity(self.path.len() + 1);
        path.push(outer.clone());
        path.extend(self.path.iter().cloned());
        Self {
            path,
            placement: placement
                .zip(self.placement)
                .and_then(|(outer, inner)| outer.compose(inner).ok()),
            component: self.component.clone(),
            file: self.file.clone(),
            hidden: self.hidden,
        }
    }

    /// The same component as it reads in a parent assembly that merges the
    /// file of this assembly under `key`.
    fn scoped(self, key: &str) -> Option<Self> {
        let path = self
            .path
            .iter()
            .map(|id| OccurrenceId::mint(scoped(key, id.as_str())?).ok())
            .collect::<Option<Vec<_>>>()?;
        let component = ProductDefinitionId::mint(scoped(key, self.component.as_str())?).ok()?;
        Some(Self {
            path,
            component,
            ..self
        })
    }
}

/// The components that the members of an assembly name, by the upper-case GUID
/// of the member (attribute 5).
///
/// A member of a further subassembly that did not decode has the entry `None`:
/// the file holds the member, and the component it names is not known.
pub(crate) type Members = BTreeMap<String, Option<Reached>>;

/// What the subassembly that a member lies below holds for it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Answer<'k> {
    /// The component that the member names.
    Component(&'k Reached),
    /// The file holds the member, but not the component that it names.
    Unreached,
    /// The file holds no such member.
    Absent,
}

impl<'k> Answer<'k> {
    /// The component, where the member names one that is known.
    pub(crate) fn component(self) -> Option<&'k Reached> {
        match self {
            Self::Component(reached) => Some(reached),
            Self::Unreached | Self::Absent => None,
        }
    }
}

/// What `members`, the members of the subassembly that `member` of a parent
/// assembly lies below, hold for it.
pub(crate) fn answered<'k>(members: &'k Members, member: &Member) -> Answer<'k> {
    let held = member
        .target
        .as_ref()
        .and_then(|target| members.get(&target.to_ascii_uppercase()));
    match held {
        Some(Some(reached)) => Answer::Component(reached),
        Some(None) => Answer::Unreached,
        None => Answer::Absent,
    }
}

/// What an assembly gives to a parent assembly that places it.
#[derive(Debug, Default)]
pub(crate) struct Below {
    pub(crate) members: Members,
    /// The elements of each definition that a member reaches, where the parent
    /// asks for them.
    pub(crate) elements: BTreeMap<ProductDefinitionId, Elements>,
}

impl Below {
    /// The same as it reads in a parent assembly that merges the file under
    /// `key`.
    pub(crate) fn scoped(self, ctx: &DecodeContext<'_>, key: &str) -> Result<Self, CodecError> {
        let members = self
            .members
            .into_iter()
            .map(|(guid, reached)| (guid, reached.and_then(|reached| reached.scoped(key))))
            .collect();
        let mut elements = BTreeMap::new();
        for (definition, stated) in self.elements {
            let Some(id) =
                scoped(key, definition.as_str()).and_then(|id| ProductDefinitionId::mint(id).ok())
            else {
                continue;
            };
            elements.insert(
                id,
                Elements {
                    datums: scoped_datums(ctx, key, stated.datums)?,
                    refused: stated.refused,
                },
            );
        }
        Ok(Self { members, elements })
    }
}

/// What the file of a component gives to the assembly that places it, apart
/// from its decode.
#[derive(Debug, Default)]
pub(crate) struct Facts {
    /// Whether the assembly asks for the elements that constraints name.
    pub(crate) wants_elements: bool,
    pub(crate) elements: Elements,
    /// The configurations of the file, where its feature model reads.
    pub(crate) configurations: Option<Configurations>,
    /// The reference that the `VERSION` stream of the file states.
    pub(crate) reference: Option<Record>,
}

#[cfg(test)]
mod tests {
    use super::Reached;
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::transform::Transform;

    fn lifted(z: f64) -> Transform {
        Transform::affine([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, z],
        ])
        .unwrap()
    }

    #[test]
    fn a_component_two_levels_down_keeps_its_whole_path() {
        let part = Reached {
            path: vec![OccurrenceId::mint("alibre:model:occurrence#7").unwrap()],
            placement: Some(lifted(20.0)),
            component: ProductDefinitionId::mint("alibre:xref:product-definition#m0").unwrap(),
            file: "part".to_owned(),
            hidden: true,
        };
        let below = part.scoped("m1").unwrap();
        assert_eq!(below.path[0].as_str(), "alibre:m1@model:occurrence#7");
        assert_eq!(
            below.component.as_str(),
            "alibre:m1@xref:product-definition#m1/m0"
        );
        let outer = OccurrenceId::mint("alibre:model:occurrence#9").unwrap();
        let reached = below.through(&outer, Some(lifted(50.0)));
        assert_eq!(
            reached
                .path
                .iter()
                .map(OccurrenceId::as_str)
                .collect::<Vec<_>>(),
            ["alibre:model:occurrence#9", "alibre:m1@model:occurrence#7"]
        );
        assert_eq!(reached.placement, Some(lifted(70.0)));
        assert_eq!(reached.file, "part");
        assert!(reached.hidden);
        // One occurrence without a placement leaves the component without one.
        assert_eq!(below.through(&outer, None).placement, None);
    }
}
