// SPDX-License-Identifier: Apache-2.0
//! The parameter owners that belong to one Design scope.

use super::scope::DesignParameterScope;
use super::scope_layout::sole;
use crate::ids::native_stream;
use crate::records::parameters::DesignParameterOwner;

impl DesignParameterScope {
    /// Whether `owner` names this scope and the reference table names `owner`.
    /// The streams are not compared.
    pub fn names_owner(&self, owner: &DesignParameterOwner) -> bool {
        self.record_index == owner.scope_record_index()
            && self
                .reference_members()
                .values()
                .any(|member| *member == owner.record_index())
    }

    /// The owners in the stream of this scope that name it as their scope.
    pub fn owners_among<'s, 'a, I>(
        &'s self,
        owners: I,
    ) -> impl Iterator<Item = &'a DesignParameterOwner> + use<'s, 'a, I>
    where
        I: IntoIterator<Item = &'a DesignParameterOwner>,
    {
        let stream = native_stream(&self.id);
        owners.into_iter().filter(move |owner| {
            owner.scope_record_index() == self.record_index && native_stream(owner.id()) == stream
        })
    }

    /// The owners of this scope that its reference table names.
    pub fn referenced_owners<'s, 'a, I>(
        &'s self,
        owners: I,
    ) -> impl Iterator<Item = &'a DesignParameterOwner> + use<'s, 'a, I>
    where
        I: IntoIterator<Item = &'a DesignParameterOwner>,
    {
        self.owners_among(owners)
            .filter(move |owner| self.names_owner(owner))
    }

    /// The owners of this scope in local order, when their ordinals count from
    /// 0 without a gap.
    pub fn contiguous_owners<'a>(
        &self,
        owners: &'a [DesignParameterOwner],
    ) -> Option<Vec<&'a DesignParameterOwner>> {
        let mut lanes = self.owners_among(owners).collect::<Vec<_>>();
        lanes.sort_by_key(|owner| owner.local_ordinal());
        (0_u32..)
            .zip(&lanes)
            .all(|(ordinal, owner)| owner.local_ordinal() == ordinal)
            .then_some(lanes)
    }

    /// The owners of this scope with the record number `record_index`.
    pub fn owners_at<'s, 'a>(
        &'s self,
        record_index: u32,
        owners: &'a [DesignParameterOwner],
    ) -> impl Iterator<Item = &'a DesignParameterOwner> + use<'s, 'a> {
        self.owners_among(owners)
            .filter(move |owner| owner.record_index() == record_index)
    }

    /// The only owner of this scope with the record number `record_index`.
    pub fn sole_owner_at<'a>(
        &self,
        record_index: u32,
        owners: &'a [DesignParameterOwner],
    ) -> Option<&'a DesignParameterOwner> {
        sole(self.owners_at(record_index, owners))
    }
}
