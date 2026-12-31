// SPDX-License-Identifier: Apache-2.0
//! Lookups of the operand groups and the operands that Design scopes store.

use std::borrow::Cow;

use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::feature::work_geometry::DesignEdgeTreatmentVertexOperand;
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::edge_identity::{
    DesignEdgeIdentityOperand, DesignEdgeOperand,
};
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignEntitySelectionOperand, DesignProfileCurveSelection,
};
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

/// The operand groups of each scope, in list order.
pub(crate) struct ScopeGroups<'a>(
    FastMap<(Option<&'a str>, u32), Vec<&'a DesignConstructionOperandGroup>>,
);

impl<'a> ScopeGroups<'a> {
    pub(crate) fn of(groups: &'a [DesignConstructionOperandGroup]) -> Self {
        let mut held = FastMap::<_, Vec<_>>::default();
        for group in groups {
            held.entry((native_stream(&group.id), group.scope_record_index))
                .or_default()
                .push(group);
        }
        Self(held)
    }

    pub(crate) fn at<'s>(
        &'s self,
        stream: Option<&'s str>,
        scope_record_index: u32,
    ) -> &'s [&'a DesignConstructionOperandGroup] {
        self.0
            .get(&(stream, scope_record_index))
            .map_or(&[], Vec::as_slice)
    }

    pub(crate) fn of_scope<'s>(
        &'s self,
        scope: &'s DesignParameterScope,
    ) -> &'s [&'a DesignConstructionOperandGroup] {
        self.at(native_stream(&scope.id), scope.record_index)
    }
}

pub(crate) trait ScopeOperand {
    fn id(&self) -> &str;
    fn scope_record_index(&self) -> u32;
    fn record_index(&self) -> u32;
    /// The group and the member ordinal that the operand states.
    fn member(&self) -> Option<(u32, u32)>;
}

macro_rules! scope_operands {
    ($($operand:ty: $record:expr, $member:expr;)*) => {$(
        impl ScopeOperand for $operand {
            fn id(&self) -> &str {
                &self.id
            }

            fn scope_record_index(&self) -> u32 {
                self.scope_record_index
            }

            fn record_index(&self) -> u32 {
                let record: fn(&Self) -> u32 = $record;
                record(self)
            }

            fn member(&self) -> Option<(u32, u32)> {
                let member: fn(&Self) -> Option<(u32, u32)> = $member;
                member(self)
            }
        }
    )*};
}

scope_operands! {
    DesignFaceOperand: Self::record_index,
        |operand| operand.group_record_index().zip(operand.group_member_ordinal());
    DesignEdgeOperand: Self::record_index, |_| None;
    DesignEdgeIdentityOperand: Self::record_index,
        |operand| Some((operand.group_record_index, operand.group_member_ordinal));
    DesignBodyRecipeOperand: Self::record_index, |operand| operand.owner.group();
    DesignEntitySelectionOperand: Self::record_index,
        |operand| Some((operand.group_record_index, operand.group_member_ordinal));
    DesignProfileCurveSelection: |operand| operand.record_index,
        |operand| Some((operand.group_record_index, operand.group_member_ordinal));
    DesignEdgeTreatmentVertexOperand: |operand| operand.recipe.record_index(),
        |operand| Some((operand.group_record_index, operand.group_member_ordinal));
}

/// The positions of a list of operands by stream, scope and record index. They
/// stay valid while the list keeps its order and its operands keep their names.
#[derive(Clone)]
pub(crate) struct OperandPlaces {
    by_record: FastMap<String, FastMap<(u32, u32), Vec<usize>>>,
    by_scope: FastMap<String, FastMap<u32, Vec<usize>>>,
}

impl OperandPlaces {
    pub(crate) fn of<T: ScopeOperand>(operands: &[T]) -> Self {
        let mut by_record = FastMap::<String, FastMap<_, Vec<_>>>::default();
        let mut by_scope = FastMap::<String, FastMap<_, Vec<_>>>::default();
        for (position, operand) in operands.iter().enumerate() {
            let stream = native_stream(operand.id()).unwrap_or_default();
            if !by_record.contains_key(stream) {
                by_record.insert(stream.to_owned(), FastMap::default());
                by_scope.insert(stream.to_owned(), FastMap::default());
            }
            if let Some(records) = by_record.get_mut(stream) {
                records
                    .entry((operand.scope_record_index(), operand.record_index()))
                    .or_default()
                    .push(position);
            }
            if let Some(scopes) = by_scope.get_mut(stream) {
                scopes
                    .entry(operand.scope_record_index())
                    .or_default()
                    .push(position);
            }
        }
        Self {
            by_record,
            by_scope,
        }
    }

    pub(crate) fn list<'a, T>(&'a self, operands: &'a [T]) -> Operands<'a, T> {
        Operands {
            operands,
            places: Cow::Borrowed(self),
        }
    }
}

/// A list of operands with their places.
pub(crate) struct Operands<'a, T> {
    operands: &'a [T],
    places: Cow<'a, OperandPlaces>,
}

impl<T> std::ops::Deref for Operands<'_, T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        self.operands
    }
}

impl<'a, T: ScopeOperand> Operands<'a, T> {
    pub(crate) fn of(operands: &'a [T]) -> Self {
        Self {
            operands,
            places: Cow::Owned(OperandPlaces::of(operands)),
        }
    }

    /// Whether `scope` stores an operand at a record index.
    pub(crate) fn holds(&self, scope: &DesignParameterScope, record_index: u32) -> bool {
        self.positions(&scope.id, scope.record_index, record_index)
            .next()
            .is_some()
    }

    fn positions(
        &self,
        id: &str,
        scope_record_index: u32,
        record_index: u32,
    ) -> impl Iterator<Item = usize> + '_ {
        self.places
            .by_record
            .get(native_stream(id).unwrap_or_default())
            .and_then(|records| records.get(&(scope_record_index, record_index)))
            .into_iter()
            .flatten()
            .copied()
    }

    /// The operands of the scope of `group`, in list order.
    pub(crate) fn in_scope(
        &self,
        group: &DesignConstructionOperandGroup,
    ) -> impl Iterator<Item = &'a T> + '_ {
        let operands = self.operands;
        self.places
            .by_scope
            .get(native_stream(&group.id).unwrap_or_default())
            .and_then(|scopes| scopes.get(&group.scope_record_index))
            .into_iter()
            .flatten()
            .filter_map(move |position| operands.get(*position))
    }

    /// The operands of the scope of `group` at a record index, in list order,
    /// with their positions.
    pub(crate) fn placed(
        &self,
        group: &DesignConstructionOperandGroup,
        record_index: u32,
    ) -> impl Iterator<Item = (usize, &'a T)> + '_ {
        let operands = self.operands;
        self.positions(&group.id, group.scope_record_index, record_index)
            .filter_map(move |position| Some((position, operands.get(position)?)))
    }

    /// Build a list that lives as long as its operands, for a fixture that
    /// returns what borrows it.
    #[cfg(test)]
    pub(crate) fn held(operands: &'a [T]) -> &'a Self {
        Box::leak(Box::new(Self::of(operands)))
    }

    /// The operands that state a member of `group`, with their positions.
    pub(crate) fn members(
        &self,
        group: &DesignConstructionOperandGroup,
        ordinal: u32,
        record_index: u32,
    ) -> impl Iterator<Item = (usize, &'a T)> + '_ {
        let member = Some((group.record_index, ordinal));
        self.placed(group, record_index)
            .filter(move |(_, operand)| operand.member() == member)
    }

    /// The one operand that states a member of `group`.
    pub(crate) fn sole_member(
        &self,
        group: &DesignConstructionOperandGroup,
        ordinal: u32,
        record_index: u32,
    ) -> Option<&'a T> {
        sole(self.members(group, ordinal, record_index)).map(|(_, operand)| operand)
    }

    pub(crate) fn at(
        &self,
        group: &DesignConstructionOperandGroup,
        record_index: u32,
    ) -> impl Iterator<Item = &'a T> + '_ {
        self.placed(group, record_index).map(|(_, operand)| operand)
    }

    /// The one operand of the scope of `group` at a record index.
    pub(crate) fn sole(
        &self,
        group: &DesignConstructionOperandGroup,
        record_index: u32,
    ) -> Option<&'a T> {
        sole(self.at(group, record_index))
    }
}

/// Whether `operand` is one of the operands of `group`: of its stream, its
/// scope and its group record.
pub(crate) fn in_group(
    operand: &impl ScopeOperand,
    group: &DesignConstructionOperandGroup,
) -> bool {
    operand.scope_record_index() == group.scope_record_index
        && operand
            .member()
            .is_some_and(|(record, _)| record == group.record_index)
        && native_stream(operand.id()) == native_stream(&group.id)
}

#[cfg(test)]
mod tests {
    use super::{native_stream, Operands, ScopeGroups, ScopeOperand};
    use cadmpeg_f3d_native::records::topology::construction::{
        DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
        DesignConstructionOperandRole,
    };
    use cadmpeg_f3d_native::records::topology::extrude_selection::{
        DesignExtrudeFaceEncoding, DesignExtrudeFaceRole,
    };

    struct Stored {
        id: String,
        scope: u32,
        record: u32,
        member: (u32, u32),
    }

    impl ScopeOperand for Stored {
        fn id(&self) -> &str {
            &self.id
        }

        fn scope_record_index(&self) -> u32 {
            self.scope
        }

        fn record_index(&self) -> u32 {
            self.record
        }

        fn member(&self) -> Option<(u32, u32)> {
            Some(self.member)
        }
    }

    fn group(stream: &str, scope: u32) -> DesignConstructionOperandGroup {
        DesignConstructionOperandGroupDraft {
            scope_reference_ordinal: 4,
            byte_offset: 900,
            class_tag: "317".to_owned().try_into().unwrap(),
            frame: crate::test_support::operand_group_frame(921, 971)
                .try_into()
                .unwrap(),
            role_offset: 953,
            paired_class_tag: "265".to_owned().try_into().unwrap(),
            paired_byte_offset: 1024,
            ..crate::design::test_support::operand_group_draft(
                format!("f3d:{stream}/BulkStream.dat:operand-group#{scope}"),
                scope,
                100,
                crate::design::test_support::located_members(&[201], 926),
                DesignConstructionOperandRole::ExtrudeFaces {
                    encoding: DesignExtrudeFaceEncoding::Faces,
                    usage: DesignExtrudeFaceRole::Termination,
                },
            )
        }
        .try_into()
        .unwrap()
    }

    #[test]
    fn a_lookup_gives_the_operands_that_a_search_of_the_list_gives() {
        let mut stored = Vec::new();
        // The last operand repeats the first.
        for (stream, scope, record, member) in [
            ("a", 1, 7, (100, 0)),
            ("a", 1, 7, (100, 1)),
            ("a", 1, 8, (100, 1)),
            ("a", 2, 7, (100, 0)),
            ("b", 1, 7, (100, 0)),
            ("a", 1, 7, (100, 0)),
        ] {
            stored.push(Stored {
                id: format!("f3d:{stream}/BulkStream.dat:operand#{}", stored.len()),
                scope,
                record,
                member,
            });
        }
        let operands = Operands::of(&stored);
        let groups = ["a", "b", "c"].map(|stream| [1, 2].map(|scope| group(stream, scope)));
        let groups = groups.into_iter().flatten().collect::<Vec<_>>();
        let by_scope = ScopeGroups::of(&groups);
        for group in &groups {
            let stream = native_stream(&group.id);
            let held = by_scope.at(stream, group.scope_record_index);
            assert_eq!(held.len(), 1);
            assert!(std::ptr::eq(held[0], group));
            for record in [7, 8, 9] {
                let search = |ordinal: Option<u32>| {
                    (0..stored.len())
                        .filter(|&at| {
                            let operand = &stored[at];
                            native_stream(&operand.id) == stream
                                && operand.scope == group.scope_record_index
                                && operand.record == record
                                && ordinal.is_none_or(|ordinal| operand.member == (100, ordinal))
                        })
                        .collect::<Vec<_>>()
                };
                let placed = operands.placed(group, record).map(|(at, _)| at);
                assert_eq!(placed.collect::<Vec<_>>(), search(None));
                assert_eq!(
                    operands.sole(group, record).is_some(),
                    search(None).len() == 1
                );
                for ordinal in [0, 1] {
                    let members = operands.members(group, ordinal, record).map(|(at, _)| at);
                    let expected = search(Some(ordinal));
                    assert_eq!(members.collect::<Vec<_>>(), expected);
                    let sole = operands.sole_member(group, ordinal, record);
                    assert_eq!(sole.is_some(), expected.len() == 1);
                }
            }
        }
    }
}
