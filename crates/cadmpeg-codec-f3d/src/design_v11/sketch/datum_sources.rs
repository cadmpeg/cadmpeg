// SPDX-License-Identifier: Apache-2.0
//! The construction and origin entities that sketch derivations take as their
//! source (f3d.md §3.1, "Sketch derivation record").

use std::collections::HashMap;

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, SketchEntity, SketchSpace};
use cadmpeg_ir::design::selection::{Members, PickContext, PickTarget, Picks};
use cadmpeg_ir::ids::ProductDefinitionId;

use super::Sketches;
use crate::design_v11::read::Read;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::sketch_geometry::SketchDerivation;

/// The entity that each selection member names, by stream and record.
pub(in crate::design_v11) struct DatumSources<'a>(
    FastMap<(&'a str, i64), (PickTarget, Option<PickContext>)>,
);

impl<'a> DatumSources<'a> {
    pub(in crate::design_v11) fn new(
        derivations: &'a [SketchDerivation],
        read: &Read<'_>,
        components: &HashMap<&FeatureId, &ProductDefinitionId>,
    ) -> Self {
        let sources = derivations.iter().filter_map(|derivation| {
            let source = derivation.datum_source?;
            let stream = native_stream(&derivation.id)?;
            let scope = read.scope_at(stream, derivation.sketch_reference)?;
            let sketch = crate::record_ids::neutral_feature_id(scope);
            let component = components.get(&sketch).copied();
            let entity =
                read.datum_entity((&sketch, scope), source.entity_record_index, component)?;
            Some(((stream, i64::from(source.member_record_index)), entity))
        });
        Self(sources.collect())
    }

    /// State the sources in `sketches`. Returns whether a derivation takes one.
    pub(in crate::design_v11) fn state(&self, sketches: &mut Sketches) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let planar = self.state_entities(&mut sketches.entities);
        self.state_entities(&mut sketches.spatial_entities) || planar
    }

    fn state_entities<S: SketchSpace>(&self, entities: &mut [SketchEntity<S>]) -> bool {
        let mut stated = false;
        for entity in entities {
            let Some(stream) = entity
                .native_ref
                .as_ref()
                .and_then(|native| native_stream(native.as_str()))
            else {
                continue;
            };
            let EntityDefinition::Defined { form, .. } = &mut entity.definition else {
                continue;
            };
            let EntityForm::Derived(derivation) = form.as_mut() else {
                continue;
            };
            let Picks::Named(members) = &mut derivation.source.picks else {
                continue;
            };
            let [pick] = members.as_slice() else {
                continue;
            };
            let Some(NativeNameValue::Integers(record)) =
                pick.native.as_ref().map(|native| &native.value)
            else {
                continue;
            };
            let [record] = record.as_slice() else {
                continue;
            };
            let Some((target, context)) = self.0.get(&(stream, *record)) else {
                continue;
            };
            let mut pick = pick.clone();
            pick.target = target.clone();
            pick.context.clone_from(context);
            if let Ok(held) = Members::new(vec![pick]) {
                *members = held;
                stated = true;
            }
        }
        stated
    }
}
