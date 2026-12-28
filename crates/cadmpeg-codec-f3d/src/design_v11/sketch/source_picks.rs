// SPDX-License-Identifier: Apache-2.0
//! The construction and origin entities that sketch derivations take as their
//! source, and the components that hold the sources (f3d.md §3.1, "Sketch
//! derivation record").

use std::collections::HashMap;

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, SketchEntity, SketchSpace};
use cadmpeg_ir::design::selection::{Members, PickContext, PickTarget, Picks};
use cadmpeg_ir::ids::ProductDefinitionId;

use super::Sketches;
use crate::design_v11::read::Read;
use crate::xref::operation_pose::agree;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::sketch_geometry::SketchDerivation;

/// What the pick of each selection record states, by stream and record.
pub(in crate::design_v11) struct SourcePicks<'a>(FastMap<(&'a str, i64), SourcePick>);

struct SourcePick {
    datum: Option<PickTarget>,
    context: Option<PickContext>,
}

impl<'a> SourcePicks<'a> {
    pub(in crate::design_v11) fn new(
        derivations: &'a [SketchDerivation],
        read: &Read<'_>,
        components: &HashMap<&FeatureId, &ProductDefinitionId>,
    ) -> Self {
        let sources = derivations.iter().filter_map(|derivation| {
            let stream = native_stream(&derivation.id)?;
            let scope = read.scope_at(stream, derivation.sketch_reference)?;
            let sketch = crate::record_ids::neutral_feature_id(scope);
            let component = components.get(&sketch).copied();
            if let Some(places) = &derivation.source_places {
                let record = derivation
                    .resolved_source
                    .as_ref()
                    .map_or(derivation.source_reference, |source| {
                        source.member_record_index
                    });
                let reach = read.place_reach((&places.own, &places.source), component)?;
                let picked = places.source.placement_in(&places.own);
                let stands = reach
                    .placement
                    .zip(picked)
                    .is_some_and(|(present, picked)| agree(present, picked));
                if derivation.assumed_source.is_some() && !stands {
                    return None;
                }
                let pick = SourcePick {
                    datum: None,
                    context: Some(reach.context?),
                };
                return Some(((stream, i64::from(record)), pick));
            }
            let source = derivation.datum_source?;
            let (target, context) =
                read.datum_entity((&sketch, scope), source.entity_record_index, component)?;
            let pick = SourcePick {
                datum: Some(target),
                context,
            };
            Some(((stream, i64::from(source.member_record_index)), pick))
        });
        Self(sources.collect())
    }

    /// State the sources in `sketches`. Returns whether a derivation takes a
    /// construction or origin entity.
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
            let Some(source) = self.0.get(&(stream, *record)) else {
                continue;
            };
            let mut pick = pick.clone();
            pick.context.clone_from(&source.context);
            if let Some(target) = &source.datum {
                pick.target = target.clone();
            }
            if let Ok(held) = Members::new(vec![pick]) {
                *members = held;
                stated |= source.datum.is_some();
            }
        }
        stated
    }
}
