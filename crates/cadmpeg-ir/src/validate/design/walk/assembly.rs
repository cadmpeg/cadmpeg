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

impl Walk for ComponentPattern {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            seeds,
            layout,
            instances,
            native_options,
            source_settings,
        } = self;
        instances.walk(into)?;
        seeds.walk(into)?;
        layout.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl Walk for MirrorComponents {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            seeds,
            plane,
            results,
            native_options,
            source_settings,
        } = self;
        results.walk(into)?;
        seeds.walk(into)?;
        plane.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl Walk for Place {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            occurrence,
            placement,
            scale,
            base: _,
            constraints,
            packaged: _,
            native_options,
            source_settings,
        } = self;
        occurrence.walk(into)?;
        placement.walk(into)?;
        scale.walk(into)?;
        constraints.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl Walk for PlaceSet {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            occurrences,
            native_options,
            source_settings,
        } = self;
        occurrences.walk(into)?;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl Walk for RigidGroup {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            members: _,
            native_options,
            source_settings,
        } = self;
        native_options.walk(into)?;
        source_settings.walk(into)?;
        Ok(())
    }
}

impl Walk for ComponentInstance {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            index: _,
            occurrences,
        } = self;
        occurrences.walk(into)
    }
}

impl Walk for MirrorResult {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            occurrence,
            orientation: _,
        } = self;
        occurrence.walk(into)
    }
}
