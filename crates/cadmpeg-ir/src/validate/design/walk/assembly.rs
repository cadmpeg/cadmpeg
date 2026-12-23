// SPDX-License-Identifier: Apache-2.0
//! The walk over assembly operations (§6.7).

use cadmpeg_core::CodecError;

use crate::design::ops::assembly::{
    AssemblyContext, ComponentInstance, ComponentPattern, MirrorComponents, MirrorResult, Place,
    PlaceSet, RigidGroup,
};

use super::{Collect, Walk};

impl Walk for AssemblyContext {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self { participants } = self;
        into.in_participants = true;
        let walked = participants.walk(into);
        into.in_participants = false;
        walked
    }
}

collect_fields! {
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
