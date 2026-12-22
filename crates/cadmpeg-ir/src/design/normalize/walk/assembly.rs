// SPDX-License-Identifier: Apache-2.0
//! The walk over assembly operations (§6.7).

use cadmpeg_core::CodecError;

use crate::design::ops::assembly::{
    AssemblyContext, ComponentPattern, MirrorComponents, Place, PlaceSet, RigidGroup,
};

use super::{Visit, Walk};

impl Walk for AssemblyContext {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { participants } = self;
        participants.walk(into)
    }
}

normalize_fields! {
    struct ComponentPattern { seeds, layout, instances: _, native_options, source_settings }
    struct MirrorComponents { seeds, plane, results: _, native_options, source_settings }
    struct Place {
        occurrence: _,
        placement,
        scale,
        base: _,
        constraints,
        packaged: _,
        native_options,
        source_settings,
    }
    struct PlaceSet { occurrences: _, native_options, source_settings }
    struct RigidGroup { members: _, native_options, source_settings }
}
