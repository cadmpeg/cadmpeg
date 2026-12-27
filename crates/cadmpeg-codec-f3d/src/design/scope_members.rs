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
use cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand;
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
    DesignEdgeIdentityOperand: Self::record_index, |_| None;
    DesignBodyRecipeOperand: Self::record_index, |operand| operand.owner.group();
    DesignEntitySelectionOperand: Self::record_index,
        |operand| Some((operand.group_record_index, operand.group_member_ordinal));
    DesignEdgeTreatmentVertexOperand: |operand| operand.recipe.record_index(),
        |operand| Some((operand.group_record_index, operand.group_member_ordinal));
}

/// The positions of a list of operands by stream, scope and record index. They
/// stay valid while the list keeps its order and its operands keep their names.
#[derive(Clone)]
pub(crate) struct OperandPlaces(FastMap<String, FastMap<(u32, u32), Vec<usize>>>);

impl OperandPlaces {
    pub(crate) fn of<T: ScopeOperand>(operands: &[T]) -> Self {
        let mut places = FastMap::<String, FastMap<_, Vec<_>>>::default();
        for (position, operand) in operands.iter().enumerate() {
            let stream = native_stream(operand.id()).unwrap_or_default();
            if !places.contains_key(stream) {
                places.insert(stream.to_owned(), FastMap::default());
            }
            if let Some(records) = places.get_mut(stream) {
                records
                    .entry((operand.scope_record_index(), operand.record_index()))
                    .or_default()
                    .push(position);
            }
        }
        Self(places)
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
            .0
            .get(native_stream(id).unwrap_or_default())
            .and_then(|records| records.get(&(scope_record_index, record_index)))
            .into_iter()
            .flatten()
            .copied()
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
