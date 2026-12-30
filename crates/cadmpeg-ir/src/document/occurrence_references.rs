// SPDX-License-Identifier: Apache-2.0
//! The occurrences that the records of the design class name.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::Design;
use crate::design::selection::OccurrencePath;
use crate::design::walk::{Named, Reference, Visit, Walk};

impl Design {
    /// Visits every occurrence id referenced anywhere in this design's arenas
    /// through the exhaustive typed design walk, without JSON serialization.
    ///
    /// # Errors
    ///
    /// Returns any error from `visitor` or depth exhaustion from `ctx`.
    #[doc(hidden)]
    pub fn visit_occurrence_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        use crate::schema::rewrite::typed::RewriteIdentities;
        struct OccurrenceIds<'f>(&'f mut dyn FnMut(&str) -> Result<(), CodecError>);
        impl<'a> Visit<'a> for OccurrenceIds<'_> {
            fn reference(&mut self, reference: Reference<'a>) -> Result<(), CodecError> {
                if reference.kind == Named::Occurrence {
                    (self.0)(reference.id)?;
                }
                Ok(())
            }
            fn occurrence_path(&mut self, path: &'a OccurrencePath) -> Result<(), CodecError> {
                for step in &path.0 {
                    if let Some(id) = step.occurrence.occurrence_id() {
                        (self.0)(id.as_str())?;
                    }
                }
                Ok(())
            }
        }
        let mut visit = OccurrenceIds(visitor);
        self.scopes.walk(ctx, &mut visit)?;
        self.containers.walk(ctx, &mut visit)?;
        self.features.walk(ctx, &mut visit)?;
        self.sketches.walk(ctx, &mut visit)?;
        self.sketch_entities.walk(ctx, &mut visit)?;
        self.sketch_constraints.walk(ctx, &mut visit)?;
        self.spatial_sketches.walk(ctx, &mut visit)?;
        self.spatial_sketch_entities.walk(ctx, &mut visit)?;
        self.spatial_sketch_constraints.walk(ctx, &mut visit)?;
        self.parameters.walk(ctx, &mut visit)?;
        self.sheet_metal_rules.walk(ctx, &mut visit)?;
        self.programs.walk(ctx, &mut visit)?;
        self.configurations.walk(ctx, &mut visit)?;
        self.arrangements.walk(ctx, &mut visit)?;
        for overrides in self
            .configurations
            .iter()
            .map(|config| &config.overrides)
            .chain(
                self.arrangements
                    .iter()
                    .map(|arrangement| &arrangement.overrides),
            )
        {
            for feature_override in overrides.features.values() {
                if let Some(definition) = &feature_override.definition {
                    definition.walk(ctx, &mut visit)?;
                }
            }
        }
        self.publications.walk(ctx, &mut visit)?;
        for evaluation in &self.evaluations {
            if let Some(content) = &evaluation.content {
                let delta = &content.delta;
                delta
                    .members
                    .keys()
                    .try_for_each(|id| id.walk(ctx, &mut visit))?;
                delta
                    .instance_bodies
                    .keys()
                    .try_for_each(|path| visit.occurrence_path(path))?;
                delta
                    .poses
                    .keys()
                    .try_for_each(|path| visit.occurrence_path(path))?;
                delta.records.visit_identity_references(ctx, visit.0)?;
            }
        }
        Ok(())
    }
}
