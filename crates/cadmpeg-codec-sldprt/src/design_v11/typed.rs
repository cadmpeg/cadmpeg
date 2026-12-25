// SPDX-License-Identifier: Apache-2.0
//! The sketches of the timeline, typed from the decoder's own records, the
//! operations stated from theirs, and what their dimensions state of the
//! parameters they bind.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId, SketchId};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::parameter::DimensionDisplay;
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::Tessellation;

use super::configurations::definitions::Stated;
use super::names::{Names, Persistent};
use super::parameters::Entries;
use super::profile_check::{Difference, Unchecked};
use super::read::Read;
use super::sketch::{DimensionCircle, Sketches};
use super::tree::Timeline;
use super::{break_corner, ops, sheet_metal, sketch, swept};
use crate::design_read::nodes::Node;
use crate::design_read::DesignRead;
use crate::history::extrude_direction::Evidence;
use crate::loss::{SldprtLossCode, NAMED_INSTANCES_PER_NOTE};
use crate::resolved_features::side_generators::SideGenerators;

/// The sketch records, the kind of each parameter a dimension binds, and
/// the note of the features left `Unresolved`.
pub(super) struct Typed<'a> {
    pub(super) sketches: Sketches,
    /// The names the persistent ids of the part state.
    pub(super) names: Names<'a>,
    pub(super) bound: HashMap<ParameterId, ValueKind>,
    /// The parameters a fillet bound as its conic ratio.
    pub(super) conic_ratio: HashSet<ParameterId>,
    pub(super) measured: HashMap<ParameterId, DimensionDisplay>,
    /// The tree parameters a reference dimension binds.
    pub(super) references: HashSet<ParameterId>,
    pub(super) loss: Option<LossNote>,
    /// The sketch curves stated construction for the state of their curve
    /// record ([`state_construction`]), noted once the helpers that leave
    /// the design are known.
    pub(super) state_construction: Vec<SketchEntityId>,
    /// The note of the circles built from a dimension record that the
    /// design leaves out or states construction.
    pub(super) dimension_circles: Option<LossNote>,
    /// The notes of the sketches outside the timeline, the entities stated
    /// by their native kind, and the dimensions that bind no parameter.
    /// The notes on sketches, written once the helpers that leave the
    /// design are known.
    pub(super) sketch_notes: SketchNotes,
    /// The notes of the operations stated from their records.
    pub(super) operations: Vec<LossNote>,
    /// The operands that no record states, as the notes of `operations` name
    /// them ([`ops::operand_note`]) before the stored states settle any.
    pub(super) unread: Vec<(FeatureId, &'static str)>,
    /// The extrudes whose `Sketch` pick's closed regions differ from the
    /// stored profile loops, noted ([`profile_differs`]) once the stored
    /// states settle each extrude's picks.
    pub(super) extrude_profiles_differ: Vec<(FeatureId, Option<String>, Vec<Difference>)>,
    /// The features as the lane of each configuration states them.
    pub(super) configured: Vec<Stated>,
    /// The features as the lane of the active configuration states them and
    /// the solid settles them.
    pub(super) active: Vec<Feature>,
    /// Each feature that a record names, with the feature of that record.
    pub(super) named: Vec<(FeatureId, FeatureId)>,
    /// The fields of features whose value no record stores.
    pub(super) inferred: Vec<(FeatureId, &'static str)>,
    /// What the records of the break corners state.
    pub(super) corner_breaks: break_corner::Stated,
    /// The assemblies that picks of other documents run through.
    pub(super) external: Vec<ProductDefinition>,
}

impl Typed<'_> {
    /// The notes of the operations, the extrude profile note included, as
    /// they stand before the stored states settle any pick.
    #[cfg(test)]
    pub(super) fn operation_notes(&self) -> Vec<LossNote> {
        let mut notes = self.operations.clone();
        notes.extend(extrude_profiles_differ(&self.extrude_profiles_differ, &[]));
        notes
    }
}

/// The note on the extrudes of `differs` that still pick their whole sketch
/// in `features`. An extrude that `features` does not hold keeps its entry.
pub(super) fn extrude_profiles_differ(
    differs: &[(FeatureId, Option<String>, Vec<Difference>)],
    features: &[Feature],
) -> Option<LossNote> {
    let whole_sketch = |id: &FeatureId| {
        features
            .iter()
            .find(|feature| &feature.id == id)
            .is_none_or(|feature| match &feature.definition.operation {
                FeatureOperation::Extrude(extrude) => matches!(
                    &extrude.profile.picks,
                    Picks::Named(picks)
                        if matches!(picks.as_slice(), [only] if matches!(only.target, PickTarget::Sketch(_)))
                ),
                _ => true,
            })
    };
    let differs = differs
        .iter()
        .filter(|(feature, _, _)| whole_sketch(feature))
        .cloned()
        .collect::<Vec<_>>();
    profile_differs(
        SldprtLossCode::DesignExtrudeProfileDiffers,
        "extrudes",
        &differs,
    )
}

/// The scope the typed records belong to, and what the decoder read of
/// their sketches' profiles.
pub(super) struct Scope<'a> {
    pub(super) ctx: &'a cadmpeg_core::decode::DecodeContext<'a>,
    pub(super) definition: &'a ProductDefinitionId,
    /// The sketch entities read from a curve record of state `0`.
    pub(super) outside_profile: &'a HashSet<SketchEntityId>,
    /// The current geometry.
    pub(super) geometry: &'a Topology,
    pub(super) linear: f64,
    /// The lane of each configuration, and what is read from it.
    pub(super) configured: &'a [(ConfigurationId, Read<'a>)],
    pub(super) active: Option<&'a ConfigurationId>,
    /// How many leading features of the timeline the stored solid builds,
    /// where the rollback position is read.
    pub(super) built: Option<usize>,
    /// What the sheet-metal features are typed from.
    pub(super) sheet: sheet_metal::Inputs<'a>,
}

/// Type the sketches, then the other operations, of `timeline`.
pub(super) fn project<'a>(
    tessellations: &[Tessellation],
    stated: &DesignRead,
    read: &Read<'_>,
    timeline: &mut Timeline,
    entries: &Entries<'_>,
    scope: &Scope<'_>,
    persistent: Persistent<'a>,
) -> Result<Typed<'a>, cadmpeg_core::decode::ResourceLimit> {
    let supports = supports(&stated.nodes, read, timeline);
    let mut sketches = sketch::project(
        &mut timeline.features,
        &sketch::Context {
            ctx: scope.ctx,
            records: &sketch::records::Records::of(stated),
            entries,
            scope: scope.definition,
            supports: &supports,
            outside_profile: scope.outside_profile,
            surfaces: &scope.geometry.surfaces,
            linear: scope.linear,
        },
    )?;
    let designed = sketches
        .entities
        .iter()
        .map(|entity| &entity.id)
        .collect::<HashSet<_>>();
    let generators = SideGenerators::derive(
        stated,
        read.histories,
        read.lanes,
        read.tag_classes(),
        scope.outside_profile,
    )
    .redirect(|id| {
        sketches
            .merged
            .iter()
            .find(|(dropped, _)| &dropped.id == id)
            .map(|(_, kept)| kept.clone())
    })
    .retain_stated(|id| designed.contains(id));
    let names = Names::new(persistent, read.histories, &timeline.features_by_record)
        .with_generators(generators.clone().into_stated(|_| true));
    let order = timeline
        .features
        .iter()
        .enumerate()
        .map(|(index, feature)| (feature.id.clone(), index))
        .collect();
    let no_solid = Topology::default();
    let active_nodes = scope
        .active
        .filter(|active| scope.configured.iter().any(|(id, _)| id == *active))
        .and_then(|active| stated.configuration_nodes.get(active))
        .unwrap_or(&stated.nodes);
    let mut context = swept::Context {
        read,
        compare_keywords: scope.active.is_some(),
        sweep_paths: &stated.sweep_paths,
        entries,
        names: &names,
        features: &timeline.features_by_record,
        order,
        named: RefCell::default(),
        stated_profiles: stated_profiles(active_nodes),
        sketch_aliases: sketch_aliases(active_nodes, &stated.sketches),
        spatial: &sketches.spatial,
        sketch_of: timeline
            .features
            .iter()
            .filter_map(|feature| match &feature.definition.operation {
                FeatureOperation::Sketch(sketch) => Some((feature.id.clone(), sketch.clone())),
                _ => None,
            })
            .collect(),
        entities: &sketches.entities,
        merged: &sketches.merged,
        helper_points: &sketches.helper_points,
        point_records: &sketches.point_records,
        helper_curves: &sketches.helpers.curves,
        stored: &sketches.stored,
        surfaces: &scope.geometry.surfaces,
        faces: &scope.geometry.faces,
        last_body: scope
            .built
            .and_then(|built| timeline.features.get(..built))
            .and_then(|built| {
                built
                    .iter()
                    .rev()
                    .find(|feature| swept::changes_body(feature, read))
            })
            .map(|feature| feature.id.clone()),
        solid: Evidence::new(scope.geometry, tessellations),
        outside_profile: scope.outside_profile,
        profiles: RefCell::default(),
    };
    let untyped = timeline.features.clone();
    let mut operations = ops::project(&mut timeline.features, &context);
    let sheet = sheet_metal::project(&mut timeline.features, &context, &scope.sheet);
    let walls = sheet
        .bound
        .into_iter()
        .map(|(parameter, quantity)| (parameter, ValueKind::Quantity(quantity)));
    operations.bound.extend(walls);
    let corner_breaks = ops::break_corners(&timeline.features, &context, &mut operations);
    let mut named = context.named.take();
    let mut configured = Vec::new();
    let mut configured_kinds = Vec::new();
    let mut active = Vec::new();
    let mut lanes = scope.configured.iter();
    if let Some((id, read)) = lanes.find(|(id, _)| Some(id) == scope.active) {
        context.read = read;
        context.compare_keywords = true;
        context.sweep_paths = stated
            .configuration_sweep_paths
            .get(id)
            .unwrap_or(&stated.sweep_paths);
        let nodes = stated.configuration_nodes.get(id).unwrap_or(&stated.nodes);
        context.stated_profiles = stated_profiles(nodes);
        context.sketch_aliases = sketch_aliases(nodes, &stated.sketches);
        active.clone_from(&untyped);
        ops::project(&mut active, &context);
    }
    context.solid = Evidence::new(&no_solid, &[]);
    context.surfaces = &no_solid.surfaces;
    context.faces = &no_solid.faces;
    let mut conic_ratio: HashSet<ParameterId> = operations.conic_ratio.iter().cloned().collect();
    let mut external = operations.foreign.definitions.clone();
    for (configuration, read) in scope.configured {
        context.read = read;
        context.compare_keywords = scope.active == Some(configuration);
        context.sweep_paths = stated
            .configuration_sweep_paths
            .get(configuration)
            .unwrap_or(&stated.sweep_paths);
        let nodes = stated
            .configuration_nodes
            .get(configuration)
            .unwrap_or(&stated.nodes);
        context.stated_profiles = stated_profiles(nodes);
        context.sketch_aliases = sketch_aliases(nodes, &stated.sketches);
        let mut features = untyped.clone();
        let projected = ops::project(&mut features, &context);
        conic_ratio.extend(projected.conic_ratio.iter().cloned());
        external.extend(projected.foreign.definitions);
        configured_kinds.extend(projected.bound);
        let mut unread = read.objects.unread.clone();
        unread.extend(projected.configuration_conflicts);
        configured.push(Stated {
            configuration: configuration.clone(),
            features,
            held: read.objects.held.clone(),
            unread,
        });
    }
    named.extend(context.named.take());
    named.extend(
        supports
            .into_iter()
            .map(|(sketch, (datum, _))| (datum, sketch)),
    );
    for feature in &timeline.features {
        if let FeatureOperation::Datum(datum) = &feature.definition.operation {
            let picked = ops::datum::picked(&datum.element);
            named.extend(picked.map(|picked| (picked.clone(), feature.id.clone())));
        }
    }
    let mut bound = HashMap::<ParameterId, Option<ValueKind>>::new();
    let quantities = sketches
        .bound
        .iter()
        .map(|(parameter, quantity)| (parameter, ValueKind::Quantity(*quantity)));
    let kinds = operations.bound.iter();
    for (parameter, kind) in quantities.chain(kinds.map(|(id, kind)| (id, kind.clone()))) {
        bound
            .entry(parameter.clone())
            .and_modify(|known| {
                if known.as_ref() != Some(&kind) {
                    *known = None;
                }
            })
            .or_insert(Some(kind));
    }
    for (parameter, kind) in configured_kinds {
        bound.entry(parameter).or_insert(Some(kind));
    }
    let loss = loss(&sketches.unprojected);
    let state_construction = sketches.outside_profile.clone();
    let dimension_circles = dimension_circles(&sketches.dimension_circles);
    let mut notes = operations.notes();
    notes.extend(sketch_records_unread(
        &operations.picked_sketches(),
        &sketches,
    ));
    crate::resolved_features::projections::note_blend_edge_generators(
        &timeline.features,
        read.lanes,
        &mut notes,
    );
    notes.extend(sheet.notes);
    if scope.configured.is_empty() && !operations.configuration_conflicts.is_empty() {
        let mut conflicts = operations
            .configuration_conflicts
            .iter()
            .cloned()
            .collect::<Vec<_>>();
        conflicts.sort_unstable();
        notes.push(SldprtLossCode::DesignConfigurationDefinitionUnstated.note(format!(
            "{} feature records have history attributes that disagree with their lane, whose configuration is not identified: {}",
            conflicts.len(), listed(conflicts.into_iter())
        )));
    }
    let mut sketch_notes = sketch_notes(&sketches);
    let mut unlinked = Vec::new();
    for sketch in &sketches.records {
        let Some(configuration) = sketches
            .stored
            .get(&sketch.id)
            .and_then(|stored| stored.configuration.as_deref())
        else {
            continue;
        };
        let native = sketch
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str);
        if !read.lanes.iter().any(|lane| {
            Some(lane.id.as_str()) == native && lane.configuration.as_deref() == Some(configuration)
        }) {
            unlinked.push(format!("{} in {}", sketch.id, configuration));
        }
    }
    for spatial in &sketches.spatial {
        let Some(configuration) = spatial.configuration.as_deref() else {
            continue;
        };
        let native = spatial
            .sketch
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str);
        if !read.lanes.iter().any(|lane| {
            Some(lane.id.as_str()) == native && lane.configuration.as_deref() == Some(configuration)
        }) {
            unlinked.push(format!("{} in {}", spatial.sketch.id, configuration));
        }
    }
    if !unlinked.is_empty() {
        sketch_notes
            .rest
            .push(
                SldprtLossCode::DesignConfigurationDefinitionUnstated.note(format!(
                    "{} sketches do not name the lane that states their configuration: {}",
                    unlinked.len(),
                    listed(unlinked.into_iter())
                )),
            );
    }
    let measured = std::mem::take(&mut sketches.measured);
    let references = std::mem::take(&mut sketches.references);
    Ok(Typed {
        measured,
        references,
        bound: bound
            .into_iter()
            .filter_map(|(parameter, quantity)| Some((parameter, quantity?)))
            .collect(),
        conic_ratio,
        sketches,
        names,
        loss,
        state_construction,
        dimension_circles,
        sketch_notes,
        operations: notes,
        unread: operations.unread_operands(),
        extrude_profiles_differ: operations.extrude_profiles_differ(),
        configured,
        active,
        named,
        inferred: operations.inferred,
        corner_breaks,
        external: external.into_values().collect(),
    })
}

/// The uniquely identified sketch that each alias repeats.
fn sketch_aliases(
    nodes: &[crate::design_read::nodes::Node],
    sketches: &[crate::design_read::sketches::Sketch],
) -> HashMap<FeatureId, FeatureId> {
    use crate::design_read::nodes::Role;
    nodes
        .iter()
        .filter_map(|node| {
            if let Some(owner) = &node.repeats {
                return Some((node.id.clone(), owner.clone()));
            }
            let Role::Dissected(owner) = &node.role else {
                return None;
            };
            let sketch = nodes
                .iter()
                .find(|candidate| &candidate.id == owner)?
                .sketch()?;
            sketches
                .iter()
                .find(|candidate| &candidate.id == sketch && candidate.profiles.len() == 1)?;
            Some((node.id.clone(), owner.clone()))
        })
        .collect()
}

/// The profiles bound to swept features by a decode's node pass.
fn stated_profiles(
    nodes: &[crate::design_read::nodes::Node],
) -> HashMap<String, crate::design_read::nodes::Profile> {
    nodes
        .iter()
        .filter_map(|node| match &node.role {
            crate::design_read::nodes::Role::Sweep { profile, .. }
            | crate::design_read::nodes::Role::Extrude(profile)
            | crate::design_read::nodes::Role::Revolve(profile) => {
                Some((node.native_ref.clone(), profile.clone()))
            }
            _ => None,
        })
        .collect()
}

/// One note for each kind of sketch fact the design restates with a loss:
/// entities and relations stated by their native kind, dimensions that bind
/// no parameter of the design, unplaced and ambiguous points of curves, and
/// coincidences of one point.
fn sketch_notes(sketches: &Sketches) -> SketchNotes {
    let native_entities = sketches
        .entities
        .iter()
        .filter_map(|entity| {
            use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm};
            let EntityDefinition::Defined { form, solved: None } = &entity.definition else {
                return None;
            };
            let EntityForm::Native(kind) = form.as_ref() else {
                return None;
            };
            Some(format!(
                "{} ({kind}: stored geometry has no resolved planar curve)",
                entity.id
            ))
        })
        .chain(sketches.spatial.iter().flat_map(|restated| {
            restated.native_entities.iter().map(|entity| {
                format!(
                    "{entity} (line: stored endpoints have no finite nonzero spatial direction)"
                )
            })
        }))
        .collect::<Vec<_>>();
    let unbound = sketches
        .unbound
        .iter()
        .map(|constraint| constraint.as_str().to_owned())
        .chain(sketches.spatial.iter().flat_map(|restated| {
            restated
                .unbound
                .iter()
                .map(|constraint| constraint.as_str().to_owned())
        }))
        .collect::<Vec<_>>();
    let native_relations = sketches
        .native_relations
        .iter()
        .map(|constraint| constraint.as_str().to_owned())
        .chain(sketches.spatial.iter().flat_map(|restated| {
            restated
                .native_relations
                .iter()
                .map(|constraint| constraint.as_str().to_owned())
        }))
        .collect::<Vec<_>>();
    let single_point = sketches
        .single_point
        .iter()
        .map(|constraint| constraint.as_str().to_owned())
        .collect::<Vec<_>>();
    let unplaced = sketches
        .unplaced
        .iter()
        .map(|constraint| constraint.as_str().to_owned())
        .collect::<Vec<_>>();
    let mut notes = Vec::new();
    if !sketches.built_lines.is_empty() {
        notes.push(SldprtLossCode::DesignSketchBuiltLineFolded.note(format!(
            "{} lines built for sketch relations leave the design for the line record between \
             the same points, and the {} relations that name them name the line record: {}",
            sketches.built_lines.len(),
            sketches
                .built_lines
                .iter()
                .map(|built| built.moved.len())
                .sum::<usize>(),
            listed(sketches.built_lines.iter().map(|built| format!(
                "{} for {}",
                built.dropped.as_str(),
                built.kept.as_str()
            ))),
        )));
    }
    let ids = |texts: &[cadmpeg_ir::design::ids::SketchEntityId]| {
        listed(texts.iter().map(|text| text.as_str().to_owned()))
    };
    if !sketches.texts.is_empty() {
        notes.push(SldprtLossCode::DesignSketchTextOutlineDropped.note(format!(
            "{} sketch texts drop the glyph outlines they store, which a writer regenerates \
             from the font: {}",
            sketches.texts.len(),
            ids(&sketches.texts),
        )));
    }
    if !sketches.unplaced_texts.is_empty() {
        notes.push(SldprtLossCode::DesignSketchTextUnplaced.note(format!(
            "{} sketch texts have no anchor and state their native kind, with their content, \
             font and size as `sldprt:text_*` options: they run along a path whose curve the \
             decoder does not resolve, or their position does not project: {}",
            sketches.unplaced_texts.len(),
            ids(&sketches.unplaced_texts),
        )));
    }
    if !sketches.unstyled_texts.is_empty() {
        let mut causes = Vec::<(&str, Vec<String>)>::new();
        for (text, cause) in &sketches.unstyled_texts {
            match causes.iter_mut().find(|(known, _)| known == cause) {
                Some((_, texts)) => texts.push(text.as_str().to_owned()),
                None => causes.push((*cause, vec![text.as_str().to_owned()])),
            }
        }
        let causes = causes
            .into_iter()
            .map(|(cause, texts)| {
                format!("{cause} ({}: {})", texts.len(), listed(texts.into_iter()))
            })
            .collect::<Vec<_>>();
        let texts = sketches
            .unstyled_texts
            .iter()
            .map(|(text, _)| text)
            .collect::<std::collections::HashSet<_>>()
            .len();
        notes.push(SldprtLossCode::DesignSketchTextStyleUnread.note(format!(
            "{texts} sketch texts state no font or no cap height: {}",
            causes.join("; "),
        )));
    }
    SketchNotes {
        native_entities,
        unbound,
        unplaced,
        native_relations,
        single_point,
        ambiguous: sketches.ambiguous.clone(),
        rest: notes,
    }
}

/// The notes on the sketches of a part: lists that name entities and
/// relations, which [`SketchNotes::finish`] writes without those that leave
/// the design, and the notes that name neither.
#[derive(Debug, Clone)]
pub(super) struct SketchNotes {
    native_entities: Vec<String>,
    unbound: Vec<String>,
    unplaced: Vec<String>,
    native_relations: Vec<String>,
    single_point: Vec<String>,
    ambiguous: Vec<String>,
    rest: Vec<LossNote>,
}

impl SketchNotes {
    /// Every note, no entity or relation left out.
    #[cfg(test)]
    pub(super) fn notes(&self) -> Vec<LossNote> {
        self.clone().finish(&HashSet::new())
    }

    /// The notes, each list without the entities and relations of `gone`.
    pub(super) fn finish(self, gone: &HashSet<&str>) -> Vec<LossNote> {
        let present = |list: Vec<String>| {
            list.into_iter()
                .filter(|text| !names_any(text, gone))
                .collect::<Vec<_>>()
        };
        let native_entities = present(self.native_entities);
        let unbound = present(self.unbound);
        let unplaced = present(self.unplaced);
        let native_relations = present(self.native_relations);
        let single_point = present(self.single_point);
        let ambiguous = present(self.ambiguous);
        let mut notes = Vec::new();
        if !native_entities.is_empty() {
            notes.push(SldprtLossCode::DesignSketchEntityNative.note(format!(
                "{} sketch entities have no planar or spatial curve and state their native kind \
                 with no solved curve: {}",
                native_entities.len(),
                listed(native_entities.into_iter()),
            )));
        }
        if !unbound.is_empty() {
            notes.push(SldprtLossCode::DesignSketchDimensionUnbound.note(format!(
                "{} sketch dimensions bind no parameter of the design and state the value their \
                 parameter record stores, or no value: {}",
                unbound.len(),
                listed(unbound.into_iter()),
            )));
        }
        if !unplaced.is_empty() {
            notes.push(SldprtLossCode::DesignSketchLocusUnplaced.note(format!(
                "{} sketch relations name an end of a closed or unbounded curve, the center of a \
                 curve that has none, or a point whose minted id another entity holds, and state \
                 the curve: {}",
                unplaced.len(),
                listed(unplaced.into_iter()),
            )));
        }
        if !native_relations.is_empty() {
            notes.push(SldprtLossCode::DesignSketchRelationNative.note(format!(
                "{} sketch relations have no typed relation of their operands and value, and \
                 state their native kind: {}",
                native_relations.len(),
                listed(native_relations.into_iter()),
            )));
        }
        if !single_point.is_empty() {
            notes.push(
                SldprtLossCode::DesignSketchRelationSinglePoint.note(format!(
                    "{} sketch relations name one point entity for both operands of a coincidence; \
                 the point states the coincidence, and the design holds no relation record for them: {}",
                    single_point.len(),
                    listed(single_point.into_iter()),
                )),
            );
        }
        if !ambiguous.is_empty() {
            notes.push(SldprtLossCode::DesignSketchLocusAmbiguous.note(format!(
                "{} points of sketch curves hold two or more point entities that the curve \
                 record names alike: a center the record names by its position alone, or a \
                 point record that two point entities hold; no point entity holds the role \
                 there, and a relation on such a point names a point minted there: {}",
                ambiguous.len(),
                listed(ambiguous.into_iter()),
            )));
        }
        notes.extend(self.rest);
        notes
    }
}

/// Whether `text` names one of the ids of `gone`: a word of it, between
/// spaces, parentheses and commas, is one.
pub(super) fn names_any(text: &str, gone: &HashSet<&str>) -> bool {
    text.split([' ', '(', ')', ','])
        .any(|word| gone.contains(word.trim_end_matches(':')))
}

/// The text naming the first [`NAMED_INSTANCES_PER_NOTE`] of `named`, and
/// how many more there are.
pub(super) fn listed(named: impl Iterator<Item = String>) -> String {
    let mut shown = Vec::new();
    let mut rest = 0_usize;
    for name in named {
        if shown.len() < NAMED_INSTANCES_PER_NOTE {
            shown.push(name);
        } else {
            rest += 1;
        }
    }
    let shown = shown.join(", ");
    match rest {
        0 => shown,
        rest => format!("{shown}, and {rest} more"),
    }
}

/// One `code` note that counts `items`, says `what` they are and names them.
/// No note without an item.
pub(super) fn counted_note<T>(
    code: SldprtLossCode,
    items: &[T],
    what: std::fmt::Arguments<'_>,
    name: impl Fn(&T) -> String,
) -> Option<LossNote> {
    (!items.is_empty()).then(|| {
        code.note(format!(
            "{} {what}: {}",
            items.len(),
            listed(items.iter().map(name))
        ))
    })
}

/// One note naming each sketch curve the design states construction because
/// its curve record has state `0`, which the decoder reads as a curve outside
/// the profile (open item EV-32), with its record's construction bit clear.
pub(super) fn state_construction(entities: &[SketchEntityId]) -> Option<LossNote> {
    counted_note(
        SldprtLossCode::DesignSketchConstructionAssumed,
        entities,
        format_args!(
            "sketch curves whose curve record has state 0 and no construction bit are \
             construction, as curves outside their sketch's profile (EV-32)"
        ),
        |entity| entity.as_str().to_owned(),
    )
}

/// One note naming each circle built from a dimension record whose value the
/// design does not keep, with what its sketch and the solid say of it and, for
/// a circle left out on a stored curve, the dimensions that name that curve
/// (open item DI-83). The design keeps the value of a circle that exactly one
/// stored circle or arc of its sketch states, where every relation naming the
/// circle names that curve instead.
fn dimension_circles(circles: &[DimensionCircle]) -> Option<LossNote> {
    let circles = circles
        .iter()
        .filter(|circle| circle.charged())
        .collect::<Vec<_>>();
    if circles.is_empty() {
        return None;
    }
    Some(SldprtLossCode::DesignSketchDimensionCircle.note(format!(
        "{} sketch circles the decoder built from a dimension record state a value that the \
         design does not keep (DI-83): {}",
        circles.len(),
        listed(circles.into_iter().map(DimensionCircle::text)),
    )))
}

/// One note naming each typed feature of kind `kind` whose
/// `Sketch` pick's closed regions differ from the profile loops the decoder
/// resolved from the stored records, with how they differ (§6 "Sources").
pub(super) fn profile_differs(
    code: SldprtLossCode,
    kind: &str,
    features: &[(FeatureId, Option<String>, Vec<Difference>)],
) -> Option<LossNote> {
    counted_note(
        code,
        features,
        format_args!(
            "{kind} pick their whole sketch, whose closed regions differ from the profile \
             the decoder read from the stored records"
        ),
        |(feature, name, differences)| {
            format!(
                "{} ({})",
                named(feature, name.as_deref()),
                differences
                    .iter()
                    .copied()
                    .map(Difference::text)
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        },
    )
}

/// One note naming each typed extrude whose `Sketch` pick takes no region,
/// because its sketch holds no curve other than points and construction
/// curves.
pub(super) fn sketch_empty(
    extrudes: &[&(FeatureId, Option<String>, Unchecked)],
) -> Option<LossNote> {
    counted_note(
        SldprtLossCode::DesignExtrudeSketchEmpty,
        extrudes,
        format_args!(
            "extrudes pick their whole sketch, which holds no profile curve, so the pick takes \
             no region"
        ),
        |(feature, name, _)| named(feature, name.as_deref()),
    )
}

/// One note naming each sketch that an extrude or a revolve picks and that
/// holds no entity: the sketch object states no curve and no point that the
/// decoder reads, so the curves the pick takes are unread.
pub(super) fn sketch_records_unread(
    picks: &[(FeatureId, Option<String>, SketchId)],
    sketches: &Sketches,
) -> Option<LossNote> {
    let records = sketches
        .records
        .iter()
        .map(|record| &record.id)
        .collect::<HashSet<_>>();
    let held = sketches
        .entities
        .iter()
        .map(|entity| &entity.sketch)
        .collect::<HashSet<_>>();
    let mut seen = HashSet::new();
    let empty = picks
        .iter()
        .filter(|(_, _, sketch)| records.contains(sketch) && !held.contains(sketch))
        .filter(|(_, _, sketch)| seen.insert(sketch))
        .map(|(feature, name, sketch)| {
            format!("{} ({})", sketch.as_str(), named(feature, name.as_deref()))
        })
        .collect::<Vec<_>>();
    if empty.is_empty() {
        return None;
    }
    let (noun, verb) = if empty.len() == 1 {
        ("sketch", "holds")
    } else {
        ("sketches", "hold")
    };
    Some(SldprtLossCode::SketchRecordsUnread.note(format!(
        "{} {noun} that an extrude or a revolve picks {verb} no entity: no curve record of the \
         sketch object gives a curve or a point of the sketch, so the curves the pick takes are \
         unread: {}",
        empty.len(),
        listed(empty.into_iter()),
    )))
}

/// One note naming each typed feature of kind `kind` whose
/// `Sketch` pick's closed regions the check did not compare with the stored
/// profile, with why.
pub(super) fn profile_unchecked(
    code: SldprtLossCode,
    kind: &str,
    features: &[&(FeatureId, Option<String>, Unchecked)],
) -> Option<LossNote> {
    counted_note(
        code,
        features,
        format_args!(
            "{kind} pick their whole sketch, whose closed regions the decoder did not compare \
             with the stored profile"
        ),
        |(feature, name, why)| format!("{} ({})", named(feature, name.as_deref()), why.text()),
    )
}

/// A feature's id, and its name where it has one.
pub(super) fn named(feature: &FeatureId, name: Option<&str>) -> String {
    match name {
        Some(name) => format!("{} \"{name}\"", feature.as_str()),
        None => feature.as_str().to_owned(),
    }
}

/// The datum feature of the built-in plane each sketch feature's profile
/// names, and that plane's principal entity.
fn supports(
    nodes: &[Node],
    read: &Read<'_>,
    timeline: &Timeline,
) -> HashMap<FeatureId, (FeatureId, PrincipalEntity)> {
    let principal = timeline
        .features
        .iter()
        .filter_map(|feature| Some((&feature.id, principal_plane(feature)?)))
        .collect::<HashMap<_, _>>();
    crate::resolved_features::sketch_supports::sketch_supports(nodes, read.histories, read.lanes)
        .into_iter()
        .filter_map(|(sketch, plane)| {
            let sketch = timeline.features_by_record.get(sketch)?;
            let plane = timeline.features_by_record.get(plane)?;
            let entity = *principal.get(plane)?;
            Some((sketch.clone(), (plane.clone(), entity)))
        })
        .collect()
}

/// The principal plane a datum feature is coincident with.
fn principal_plane(feature: &Feature) -> Option<PrincipalEntity> {
    let FeatureOperation::Datum(datum) = &feature.definition.operation else {
        return None;
    };
    let DatumElement::Plane(plane) = &datum.element else {
        return None;
    };
    let [input] = plane.inputs.as_slice() else {
        return None;
    };
    let Some(InputReference::Picks(selection)) = &input.reference else {
        return None;
    };
    let Picks::Named(picks) = &selection.picks else {
        return None;
    };
    match picks.as_slice() {
        [pick] => match pick.target {
            PickTarget::Principal {
                entity,
                container: None,
            } => Some(entity),
            _ => None,
        },
        _ => None,
    }
}

/// One note naming the sketch features the decoder typed in its own records
/// that the design states `Unresolved`, under each reason, so that every
/// reason is named however many features the note lists.
fn loss(sketches: &[(FeatureId, &'static str)]) -> Option<LossNote> {
    if sketches.is_empty() {
        return None;
    }
    let mut reasons = Vec::<(&str, Vec<&FeatureId>)>::new();
    for (feature, reason) in sketches {
        match reasons.iter_mut().find(|(known, _)| known == reason) {
            Some((_, features)) => features.push(feature),
            None => reasons.push((reason, vec![feature])),
        }
    }
    Some(SldprtLossCode::DesignFeatureUnresolved.note(format!(
        "{} sketch features state their family without operands: {}",
        sketches.len(),
        reasons
            .iter()
            .map(|(reason, features)| format!(
                "{reason} ({}: {})",
                features.len(),
                listed(features.iter().map(|feature| feature.as_str().to_owned()))
            ))
            .collect::<Vec<_>>()
            .join("; "),
    )))
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::design::evaluation::EvaluationStatus;
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::ops::sketch::{Sketch, SketchPlane, SketchSolve};
    use cadmpeg_ir::design::options::NativeOptions;

    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::options::Boolean;
    use cadmpeg_ir::design::selection::{BoundaryUse, PickTarget, Picked, SketchRegion};
    use cadmpeg_ir::units::UnitVector3;
    use cadmpeg_test_support::design::{
        cube, feature_id, frame, line, polygon, push_extrusion, push_sketch, sketch_id,
    };

    use super::super::profile_check::Difference;
    use super::super::sketch::selection;
    use super::Sketches;
    use crate::loss::SldprtLossCode;

    /// An empty planar sketch of the part.
    fn empty_sketch() -> Sketch {
        Sketch {
            id: json::from_value(cadmpeg_core::json!("sldprt:model:sketch#test:1")).unwrap(),
            owner: json::from_value(cadmpeg_core::json!("sldprt:model:feature#test:1")).unwrap(),
            name: None,
            plane: SketchPlane::Block,
            origin: None,
            solve: SketchSolve {
                state: None,
                status: EvaluationStatus::Current,
            },
            loops: Vec::new(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        }
    }

    /// The profile note names an extrude that picks its whole sketch, and
    /// not one whose caps replaced that pick with the regions they bound.
    #[test]
    fn the_profile_note_leaves_out_an_extrude_whose_caps_pick_its_regions() {
        let mut ir = cube();
        // The 10 mm square the extrusion extrudes and a strip beside it.
        let mut curves = polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
        curves.extend([
            line([10.0, 0.0], [14.0, 0.0]),
            line([14.0, 0.0], [14.0, 10.0]),
            line([14.0, 10.0], [10.0, 10.0]),
        ]);
        push_sketch(&mut ir, "Profile", frame(UnitVector3::Z_AXIS), curves);
        push_extrusion(&mut ir, "Boss", "Profile", Boolean::NewBody, 10.0);
        let differs = vec![(feature_id("Boss"), None, vec![Difference::Extra])];
        let note = super::extrude_profiles_differ(&differs, &ir.design.features)
            .expect("the whole-sketch pick is noted");
        assert_eq!(
            note.code,
            SldprtLossCode::DesignExtrudeProfileDiffers.kind()
        );

        let square = ir.design.sketch_entities[..4]
            .iter()
            .map(|entity| BoundaryUse {
                entity: entity.id.clone(),
                fragment: None,
                reversed: None,
            })
            .collect();
        let boss = ir
            .design
            .features
            .iter_mut()
            .find(|feature| feature.id == feature_id("Boss"))
            .expect("the extrusion");
        let FeatureOperation::Extrude(extrude) = &mut boss.definition.operation else {
            panic!("an extrusion");
        };
        extrude.profile = selection(vec![Picked::new(PickTarget::SketchRegion {
            sketch: sketch_id("Profile"),
            region: SketchRegion {
                outer: square,
                holes: Vec::new(),
            },
        })])
        .expect("one pick");
        assert!(super::extrude_profiles_differ(&differs, &ir.design.features).is_none());
    }

    /// A sketch that no feature picks states no unread records, and one that
    /// a feature picks does.
    #[test]
    fn only_a_picked_sketch_states_unread_records() {
        let sketch = empty_sketch();
        let mut sketches = Sketches::default();
        sketches.records.push(sketch.clone());
        assert_eq!(sketches.records.len(), 1);
        assert!(super::sketch_records_unread(&[], &sketches).is_none());
        let pick = (sketch.owner.clone(), None, sketch.id.clone());
        let note = super::sketch_records_unread(&[pick], &sketches)
            .expect("the picked sketch's records are reported");
        assert_eq!(note.code, super::SldprtLossCode::SketchRecordsUnread.kind());
        assert!(
            note.message.contains(sketch.id.as_str()),
            "{}",
            note.message
        );
    }

    #[test]
    fn the_unresolved_note_names_every_reason_however_many_features_it_lists() {
        let id = |index: usize| -> FeatureId {
            json::from_value(cadmpeg_core::json!(format!("sldprt:model:feature#{index}"))).unwrap()
        };
        let mut sketches = (0..12)
            .map(|index| (id(index), "the sketch is not placed"))
            .collect::<Vec<_>>();
        sketches.push((id(20), "the sketch holds no entity"));
        sketches.push((id(21), "the sketch is not read"));
        let message = super::loss(&sketches).unwrap().message;
        assert!(
            message.starts_with("14 sketch features")
                && message.contains("the sketch is not placed (12: ")
                && message.contains("and 4 more")
                && message.contains(&format!(
                    "the sketch holds no entity (1: {})",
                    id(20).as_str()
                ))
                && message.contains(&format!("the sketch is not read (1: {})", id(21).as_str())),
            "{message}"
        );
    }
}
