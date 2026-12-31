// SPDX-License-Identifier: Apache-2.0
//! The construction and origin entities that sketch derivations take as their
//! source, and the components that hold the sources (f3d.md §3.1, "Sketch
//! derivation record").

use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::decode::unique_index;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, SketchEntity, SketchSpace};
use cadmpeg_ir::design::selection::{Members, PickContext, PickTarget, Picks};
use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::Exactness;

use super::Sketches;
use crate::design_v11::exactness::{Mark, MarkOwner};
use crate::design_v11::read::{Read, SoleTypes};
use crate::design_v11::state_picks::{derivation_losses, DERIVATION_PICKS};
use crate::loss::F3dLossCode;
use crate::xref::operation_pose::agree;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::sketch_geometry::SketchDerivation;

/// What the pick of each selection record states, by stream and record.
pub(in crate::design_v11) struct SourcePicks<'a>(FastMap<(&'a str, i64), SourcePick<'a>>);

struct SourcePick<'a> {
    derivation: &'a str,
    datum: Option<PickTarget>,
    context: Option<PickContext>,
    /// Whether the component that `context` states is an assumption.
    assumed: bool,
}

/// The derivations whose picks state an entity or a component that their
/// selection records name.
#[derive(Default)]
pub(in crate::design_v11) struct StatedSources<'a> {
    datums: BTreeSet<&'a str>,
    components: BTreeSet<&'a str>,
    placed: BTreeSet<String>,
}

impl StatedSources<'_> {
    pub(in crate::design_v11) fn has_datum(&self) -> bool {
        !self.datums.is_empty()
    }

    /// The derivations whose picks state where the source is, or that it is in
    /// the component of the Sketch.
    pub(in crate::design_v11) fn into_placed(self) -> BTreeSet<String> {
        self.placed
    }

    pub(in crate::design_v11) fn losses(&self) -> Vec<LossNote> {
        let mut losses = derivation_losses(
            F3dLossCode::DesignSketchDerivationSourceAssumed,
            &self.datums,
            "names a construction or origin entity of the Design stream; this entity is assumed to be the source of the solved results",
            "the construction and origin entities that their selection records name",
        );
        losses.extend(component_losses(&self.components));
        losses
    }
}

/// The losses of the derivations whose source is assumed to be in the component
/// of their second locator.
pub(in crate::design_v11) fn component_losses(derivations: &BTreeSet<&str>) -> Vec<LossNote> {
    derivation_losses(
        F3dLossCode::DesignSketchDerivationComponentAssumed,
        derivations,
        "has two locators, and no member context is read or a locator names several occurrences; its source is assumed to be in the component of the second locator",
        "the components of the second locators of their selection records",
    )
}

/// The derivations of each Sketch feature, in stored order.
pub(in crate::design_v11) struct SketchSources<'a>(
    HashMap<FeatureId, Vec<(&'a DesignParameterScope, &'a SketchDerivation)>>,
);

impl<'a> SketchSources<'a> {
    pub(in crate::design_v11) fn new(
        derivations: &'a [SketchDerivation],
        scopes: &'a [DesignParameterScope],
    ) -> Self {
        let mut sources = HashMap::<_, Vec<_>>::new();
        if derivations.is_empty() {
            return Self(sources);
        }
        let scopes =
            unique_index(scopes.iter().filter_map(|scope| {
                Some(((native_stream(&scope.id)?, scope.record_index), scope))
            }));
        for derivation in derivations {
            let scope = native_stream(&derivation.id)
                .and_then(|stream| scopes.get(&(stream, derivation.sketch_reference)))
                .copied()
                .flatten();
            if let Some(scope) = scope {
                sources
                    .entry(crate::record_ids::neutral_feature_id(scope))
                    .or_default()
                    .push((scope, derivation));
            }
        }
        Self(sources)
    }
}

impl<'a> SourcePicks<'a> {
    pub(in crate::design_v11) fn new(
        sources: &SketchSources<'a>,
        read: &Read<'_>,
        components: &HashMap<&FeatureId, &ProductDefinitionId>,
    ) -> Self {
        let mut types = SoleTypes::default();
        let held = read.features.iter().filter_map(|sketch| {
            let derivations = sources.0.get(sketch)?;
            Some(derivations.iter().map(move |held| (sketch, *held)))
        });
        let sources = held.flatten().filter_map(|(sketch, (scope, derivation))| {
            let stream = native_stream(&derivation.id)?;
            // The model owner of a feature of an archive member that states no
            // component is not used here.
            let component = components
                .get(sketch)
                .copied()
                .filter(|_| !read.member_owners.contains_key(sketch));
            if let Some(places) = &derivation.source_places {
                if places.own.is_same_occurrence(&places.source) {
                    return None;
                }
                let record = derivation
                    .resolved_source
                    .as_ref()
                    .map_or(derivation.source_reference, |source| {
                        source.member_record_index
                    });
                let reach = read.place_reach((&places.own, &places.source), component, None)?;
                let picked = places.source.placement_in(&places.own);
                let stands = reach
                    .placement
                    .zip(picked)
                    .is_some_and(|(present, picked)| agree(present, picked));
                if derivation.assumed_source.is_some() && !stands {
                    return None;
                }
                let pick = SourcePick {
                    derivation: &derivation.id,
                    datum: None,
                    context: reach.context,
                    assumed: places.assumed,
                };
                return Some(((stream, i64::from(record)), pick));
            }
            let source = derivation.datum_source?;
            let (target, context) = read.datum_entity(
                (sketch, scope),
                source.entity_record_index,
                component,
                &mut types,
            )?;
            let pick = SourcePick {
                derivation: &derivation.id,
                datum: Some(target),
                context,
                assumed: false,
            };
            Some(((stream, i64::from(source.member_record_index)), pick))
        });
        Self(sources.collect())
    }

    /// State the sources in `sketches`, and add their derivations to `stated`.
    pub(in crate::design_v11) fn state(
        &self,
        sketches: &mut Sketches,
        stated: &mut StatedSources<'a>,
        marks: &mut Vec<Mark>,
    ) {
        if self.0.is_empty() {
            return;
        }
        let placed = self.0.values().filter(|source| source.datum.is_none());
        stated
            .placed
            .extend(placed.map(|source| source.derivation.to_owned()));
        self.state_entities(&mut sketches.entities, stated, marks);
        self.state_entities(&mut sketches.spatial_entities, stated, marks);
    }

    fn state_entities<S: SketchSpace>(
        &self,
        entities: &mut [SketchEntity<S>],
        stated: &mut StatedSources<'a>,
        marks: &mut Vec<Mark>,
    ) where
        S::Entity: AsRef<Identity>,
    {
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
                let field = if source.datum.is_some() {
                    stated.datums.insert(source.derivation);
                    "target"
                } else if source.assumed && source.context.is_some() {
                    stated.components.insert(source.derivation);
                    "context"
                } else {
                    continue;
                };
                marks.push(Mark {
                    owner: MarkOwner::SketchEntity((&entity.id).into()),
                    field: format!("{DERIVATION_PICKS}.0.{field}"),
                    exactness: Exactness::Inferred,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design_v11::body::tests::mirror_plane_placement::{placed_at, with_part};
    use crate::design_v11::body::tests::{scope_at, Document, SCOPE, STREAM};
    use crate::design_v11::extrude::tests::profile_place::place;
    use crate::design_v11::unstated_member_owners;
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
    use cadmpeg_f3d_native::records::sketch_geometry::{
        SketchDerivationAssumedSource, SketchDerivationEntityKind, SketchDerivationPlaces,
        SketchDerivationResolvedSource,
    };
    use cadmpeg_ir::design::feature::{
        Feature, FeatureDefinition, FeatureOperation, OperationFamily,
    };
    use cadmpeg_ir::design::selection::DefinitionRef;
    use cadmpeg_ir::transform::Transform;

    const GROUP: u32 = 200;
    const MEMBER: u32 = 201;

    fn derivation(assumed: bool, own: &[&str], source: &[&str]) -> SketchDerivation {
        let face = SketchDerivationResolvedSource {
            member_record_index: MEMBER,
            state_id: 1,
            brep_source: Some("BREP.b.smbh".to_owned()),
            entity_kind: SketchDerivationEntityKind::Face,
            slot: 10,
            history_assumed: false,
            every_name: false,
        };
        SketchDerivation {
            id: format!("{STREAM}:sketch-derivation#100"),
            record_index: 100,
            byte_offset: 100,
            version: 1,
            projected: true,
            kind: 1,
            sketch_reference: SCOPE,
            source_reference: GROUP,
            results: vec![Some(1)],
            resolved_source: (!assumed).then(|| face.clone()),
            resolved_sketch_source: None,
            datum_source: None,
            sibling_candidates: Vec::new(),
            recipe_search_exhausted: false,
            sibling_occurrence_records: Vec::new(),
            assumed_source: assumed.then(|| SketchDerivationAssumedSource {
                source: face,
                occurrence_records: Vec::new(),
                of_first_operand: false,
            }),
            source_places: Some(SketchDerivationPlaces {
                own: place(own, 0.0),
                source: place(source, 1.7),
                assumed: false,
            }),
        }
    }

    /// What a pick states of the place of its source.
    #[derive(Debug, PartialEq)]
    enum Place {
        Unknown,
        Here,
        Of(PickContext),
    }

    /// The context of the pick, where the occurrence of the part is `height` mm
    /// above the root component.
    fn context(derivation: &SketchDerivation, height: f64) -> Option<PickContext> {
        context_in(derivation, height, |_| None)
    }

    fn context_in(
        derivation: &SketchDerivation,
        height: f64,
        owner: impl FnOnce(&mut Document) -> Option<ProductDefinitionId>,
    ) -> Option<PickContext> {
        match stated_in(derivation, height, owner) {
            Place::Of(context) => Some(context),
            Place::Unknown | Place::Here => None,
        }
    }

    /// As [`context`], where the Sketch feature has the component that `owner`
    /// gives.
    fn stated_in(
        derivation: &SketchDerivation,
        height: f64,
        owner: impl FnOnce(&mut Document) -> Option<ProductDefinitionId>,
    ) -> Place {
        let record = if derivation.assumed_source.is_some() {
            GROUP
        } else {
            MEMBER
        };
        let sketch = scope_at(DesignFeatureKind::Sketch, SCOPE);
        let mut document = with_part(Document::new([sketch]), false, &["1"]);
        document.occurrences[0].transform = Some(
            Transform::affine([
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, height],
            ])
            .unwrap(),
        );
        let owner = owner(&mut document);
        let feature = document.id();
        let components = owner.iter().map(|owner| (&feature, owner)).collect();
        document.with_read(|read, _, _| {
            let sources = SketchSources::new(
                std::slice::from_ref(derivation),
                &document.records.design_parameter_scopes,
            );
            let picks = SourcePicks::new(&sources, read, &components);
            let Some(pick) = picks.0.get(&(STREAM, i64::from(record))) else {
                return Place::Unknown;
            };
            assert!(pick.datum.is_none());
            pick.context.clone().map_or(Place::Here, Place::Of)
        })
    }

    /// cadir-v11.md §5.8: a pick resolves in the component of its feature unless
    /// its context names another one.
    #[test]
    fn a_source_in_another_component_states_its_occurrence() {
        for assumed in [true, false] {
            assert_eq!(
                context(&derivation(assumed, &[], &["1"]), 17.0),
                Some(PickContext::Occurrence(placed_at("1"))),
                "{assumed}"
            );
            let unknown = derivation(assumed, &[], &["2"]);
            assert_eq!(stated_in(&unknown, 17.0, |_| None), Place::Unknown);
        }
    }

    /// The Sketch of the archive member lies in occurrence 1, and its feature
    /// states no component.
    #[test]
    fn a_source_in_the_root_component_of_an_archive_member_states_no_context() {
        let part = |document: &Document| document.definitions[1].id.clone();
        for assumed in [true, false] {
            let stored = || {
                let mut derivation = derivation(assumed, &[], &[]);
                derivation.source_places = Some(SketchDerivationPlaces {
                    own: place(&["1"], 1.7),
                    source: place(&[], 0.0),
                    assumed: false,
                });
                derivation
            };
            let member = stated_in(&stored(), 17.0, |document| {
                document.member_owner = Some(part(document));
                document.member_owner.clone()
            });
            assert_eq!(member, Place::Here);
            let plain = context_in(&stored(), 17.0, |document| Some(part(document)));
            assert!(plain.is_some());
        }
    }

    /// cadir-v11.md §5.8: a pick resolves in the component of its feature unless its
    /// context names another one. The Sketch lies in occurrence 1 of an archive
    /// member, and its source in the root component of the member.
    #[test]
    fn a_sketch_of_an_archive_member_that_states_its_component_places_its_source_from_there() {
        for assumed in [true, false] {
            for states_component in [true, false] {
                let mut derivation = derivation(assumed, &[], &[]);
                derivation.source_places = Some(SketchDerivationPlaces {
                    own: place(&["1"], 1.7),
                    source: place(&[], 0.0),
                    assumed: false,
                });
                let mut assembly = None;
                let stated = stated_in(&derivation, 17.0, |document| {
                    let part = document.definitions[1].id.clone();
                    let feature = Feature {
                        component: states_component.then(|| part.clone()),
                        native_ref: cadmpeg_ir::native::native_record_id(
                            "f3d:member.f3d@Design/BulkStream.dat:design-parameter-scope#10",
                        ),
                        ..Feature::new(
                            document.id(),
                            FeatureDefinition::new(FeatureOperation::unresolved(
                                OperationFamily::Sketch,
                            )),
                        )
                    };
                    let owners = HashMap::from([(document.id(), part.clone())]);
                    document.member_owner =
                        unstated_member_owners(&[feature], &owners).remove(&document.id());
                    assembly = Some(document.definitions[0].id.clone());
                    Some(part)
                });
                let expected = if states_component {
                    Place::Of(PickContext::InContext {
                        assembly: DefinitionRef::new(assembly.unwrap()),
                        own: Some(placed_at("1")),
                        target: None,
                    })
                } else {
                    Place::Here
                };
                assert_eq!(stated, expected, "{assumed} {states_component}");
            }
        }
    }

    #[test]
    fn a_source_in_the_occurrence_of_the_sketch_states_no_context() {
        for assumed in [true, false] {
            assert_eq!(context(&derivation(assumed, &["1"], &["1"]), 17.0), None);
        }
    }

    #[test]
    fn a_moved_occurrence_states_only_a_source_that_the_recipe_names() {
        let moved = derivation(true, &[], &["1"]);
        assert_eq!(stated_in(&moved, 20.0, |_| None), Place::Unknown);
        assert_eq!(
            context(&derivation(false, &[], &["1"]), 20.0),
            Some(PickContext::Occurrence(placed_at("1")))
        );
    }
}
