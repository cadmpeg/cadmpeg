// SPDX-License-Identifier: Apache-2.0
//! The parameter owners that belong to one Design scope.

use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::parameters::DesignParameterOwner;

/// The owners in the stream of `scope` that name it as their scope.
pub(crate) fn scope_owners<'s, 'a, I>(
    scope: &'s DesignParameterScope,
    owners: I,
) -> impl Iterator<Item = &'a DesignParameterOwner> + use<'s, 'a, I>
where
    I: IntoIterator<Item = &'a DesignParameterOwner>,
{
    let stream = native_stream(&scope.id);
    owners.into_iter().filter(move |owner| {
        native_stream(owner.id()) == stream && owner.scope_record_index() == scope.record_index
    })
}

/// The owners of `scope` that its reference table names.
pub(crate) fn referenced_scope_owners<'s, 'a, I>(
    scope: &'s DesignParameterScope,
    owners: I,
) -> impl Iterator<Item = &'a DesignParameterOwner> + use<'s, 'a, I>
where
    I: IntoIterator<Item = &'a DesignParameterOwner>,
{
    scope_owners(scope, owners).filter(move |owner| {
        scope
            .reference_members()
            .values()
            .any(|member| *member == owner.record_index())
    })
}

/// The owners of `scope` in local order, when their ordinals count from 0
/// without a gap.
pub(crate) fn contiguous_scope_owners<'a>(
    scope: &DesignParameterScope,
    owners: &'a [DesignParameterOwner],
) -> Option<Vec<&'a DesignParameterOwner>> {
    let mut lanes = scope_owners(scope, owners).collect::<Vec<_>>();
    lanes.sort_by_key(|owner| owner.local_ordinal());
    (0_u32..)
        .zip(&lanes)
        .all(|(ordinal, owner)| owner.local_ordinal() == ordinal)
        .then_some(lanes)
}
