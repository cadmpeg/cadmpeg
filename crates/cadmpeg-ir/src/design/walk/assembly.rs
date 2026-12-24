// SPDX-License-Identifier: Apache-2.0
//! The walk over assembly operations (§6.7).

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::{propagations, Visit, Walk};
use crate::design::ops::assembly::{
    AssemblyContext, ComponentInstance, ComponentPattern, MirrorComponents, MirrorResult, Place,
    PlaceSet, RigidGroup,
};

walk_fields! {
    struct ComponentPattern { instances, seeds, layout, native_options, source_settings }
    struct MirrorComponents { results, seeds, plane, native_options, source_settings }
    struct Place {
        occurrence,
        placement,
        scale,
        base: _,
        constraints,
        packaged: _,
        native_options,
        source_settings,
    }
    struct PlaceSet { occurrences, native_options, source_settings }
    struct RigidGroup { members: _, native_options, source_settings }
    struct ComponentInstance { index: _, occurrences }
    struct MirrorResult { occurrence, orientation: _ }
}

impl Walk for AssemblyContext {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        let Self { participants } = self;
        for selection in participants.values() {
            visit.participants(selection)?;
            propagations(selection, ctx, visit)?;
        }
        Ok(())
    }
}

walk_mut_fields! {
    struct AssemblyContext { participants }
}
