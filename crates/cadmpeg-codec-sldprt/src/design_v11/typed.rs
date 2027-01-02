// SPDX-License-Identifier: Apache-2.0
//! The sketches of the timeline, typed from the decoder's own records, the
//! operations stated from theirs, and what their dimensions state of the
//! parameters they bind.

use cadmpeg_core::collections::insert_consistent;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId, SketchId};
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId};
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::parameter::DimensionDisplay;
use cadmpeg_ir::design::selection::{PickTarget, Picked, Picks, PrincipalEntity};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::Tessellation;

use super::configurations::definitions::Stated;
use super::names::{Names, Persistent};
use super::parameters::Entries;
use super::profile_check::{Difference, Unchecked};
use super::read::Read;
use super::sketch::points::AmbiguousText;
use super::sketch::{DimensionCircle, Sketches};
use super::tree::Timeline;
use super::{break_corner, ops, sheet_metal, sketch, swept};
use crate::design_read::relations::RowRelations;
use crate::design_read::DesignRead;
use crate::history::extrude_direction::Evidence;
use crate::loss::SldprtLossCode;
use crate::resolved_features::side_generators::SideGenerators;

pub(super) struct Typed<'a> {
    pub(super) sketches: Sketches,
    pub(super) names: Names<'a>,
    pub(super) bound: HashMap<ParameterId, ValueKind>,
    pub(super) conic_ratio: HashSet<ParameterId>,
    /// The parameters a helix bound as its number of turns.
    pub(super) turns: HashSet<ParameterId>,
    pub(super) measured: HashMap<ParameterId, DimensionDisplay>,
    pub(super) references: HashSet<ParameterId>,
    pub(super) loss: Option<LossNote>,
    pub(super) state_construction: Vec<SketchEntityId>,
    pub(super) dimension_circles: Option<LossNote>,
    pub(super) sketch_notes: SketchNotes,
    pub(super) operations: Vec<LossNote>,
    pub(super) unread: Vec<(FeatureId, &'static str)>,
    pub(super) configured_unread: Vec<(FeatureId, &'static str)>,
    pub(super) extrude_profiles_differ: Vec<(FeatureId, Option<String>, Vec<Difference>)>,
    /// The features that take contours that the decoder matches to no region of their sketch.
    pub(super) unmatched_contours: Vec<FeatureId>,
    pub(super) configured: Vec<Stated>,
    pub(super) active: Vec<Feature>,
    pub(super) named: Vec<(FeatureId, FeatureId)>,
    pub(super) inferred: Vec<(FeatureId, &'static str)>,
    pub(super) corner_breaks: break_corner::Stated,
    pub(super) flange_edges: BTreeMap<FeatureId, Vec<Picked>>,
    pub(super) hem_edges: BTreeMap<FeatureId, Vec<Picked>>,
    pub(super) external: Vec<ProductDefinition>,
}

impl Typed<'_> {
    #[cfg(test)]
    pub(super) fn operation_notes(&self) -> Vec<LossNote> {
        let mut notes = self.operations.clone();
        notes.extend(extrude_profiles_differ(&self.extrude_profiles_differ, &[]));
        notes.extend(unmatched_contours(&self.unmatched_contours));
        notes
    }
}

/// The rows that no sketch of the design holds and that their sketch does not apply.
fn unowned_unapplied(read: &RowRelations) -> BTreeSet<SketchConstraintId> {
    let rows = read.unowned.values().flatten().filter(|row| !row.applied);
    rows.filter_map(|row| SketchConstraintId::mint(row.id.clone()).ok())
        .collect()
}

/// Whether the feature `id` of `features` does not take named regions of its sketch.
fn takes_whole_sketch(id: &FeatureId, features: &[Feature]) -> bool {
    let mut features = features.iter();
    features
        .find(|feature| &feature.id == id)
        .is_none_or(|feature| match &feature.definition.operation {
            FeatureOperation::Extrude(extrude) => matches!(
                &extrude.profile.picks,
                Picks::Named(picks)
                    if matches!(picks.as_slice(), [only] if matches!(only.target, PickTarget::Sketch(_)))
            ),
            _ => true,
        })
}

/// The notes of the features of `unmatched`, which take what a feature without contours takes.
pub(super) fn unmatched_contours(
    unmatched: &[FeatureId],
) -> impl Iterator<Item = LossNote> + use<'_> {
    SldprtLossCode::DesignProfileContourUnmatched.notes_about(
        unmatched,
        "the feature takes contours of its sketch that name curves which the sketch does not hold, \
         or that close no region of it, and picks what a feature without contours picks",
    )
}

fn passed_over_contours(passed_over: &[FeatureId]) -> impl Iterator<Item = LossNote> + use<'_> {
    SldprtLossCode::DesignProfileContourPassedOver.notes_about(
        passed_over,
        "the feature takes several contours of its sketch, of which some name curves that the \
         sketch does not hold; the others are assumed to be all that it takes",
    )
}

pub(super) fn extrude_profiles_differ(
    differs: &[(FeatureId, Option<String>, Vec<Difference>)],
    features: &[Feature],
) -> Option<LossNote> {
    let differs = differs
        .iter()
        .filter(|(feature, _, _)| takes_whole_sketch(feature, features))
        .cloned()
        .collect::<Vec<_>>();
    profile_differs(
        SldprtLossCode::DesignExtrudeProfileDiffers,
        "extrudes",
        &differs,
    )
}

pub(super) struct Scope<'a> {
    pub(super) ctx: &'a cadmpeg_core::decode::DecodeContext<'a>,
    pub(super) definition: &'a ProductDefinitionId,
    pub(super) outside_profile: &'a HashSet<SketchEntityId>,
    pub(super) geometry: &'a Topology,
    pub(super) linear: f64,
    pub(super) configured: &'a [(ConfigurationId, Read<'a>)],
    pub(super) active: Option<&'a ConfigurationId>,
    pub(super) built: Option<usize>,
    pub(super) sheet: sheet_metal::Inputs<'a>,
}

/// Those of `features` that are suppressed, or that stand after the first `built` ones.
fn idle(features: &[Feature], built: Option<usize>) -> HashSet<FeatureId> {
    let features = features.iter().enumerate();
    let idle = features.filter(|(index, feature)| {
        feature.is_suppressed() || built.is_some_and(|built| *index >= built)
    });
    idle.map(|(_, feature)| feature.id.clone()).collect()
}

pub(super) fn project<'a>(
    tessellations: &[Tessellation],
    stated: &DesignRead,
    read: &Read<'_>,
    timeline: &mut Timeline,
    entries: &Entries<'_>,
    scope: &Scope<'_>,
    persistent: Persistent<'a>,
) -> Result<Typed<'a>, cadmpeg_core::decode::ResourceLimit> {
    let supports = supports(stated, timeline);
    let mut sketches = sketch::project(
        &mut timeline.features,
        &sketch::Context {
            ctx: scope.ctx,
            records: &sketch::records::Records::of(stated),
            entries,
            scope: scope.definition,
            supports: &supports,
            outside_profile: scope.outside_profile,
            geometry: scope.geometry,
            linear: scope.linear,
        },
    )?;
    sketches
        .not_applied
        .extend(unowned_unapplied(&stated.row_relations));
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
    let drawn_by = sketches.records.iter().filter_map(|sketch| {
        let record = stated.row_relations.sketch_features.get(&sketch.id)?;
        let feature = timeline.features_by_record.get(record)?;
        (feature != &sketch.owner).then(|| (sketch.owner.clone(), feature.clone()))
    });
    let drawn_by = drawn_by.collect();
    for entity in &sketches.entities {
        let Some(curve) = entity.definition.solved_curve() else {
            continue;
        };
        if curve.ends().is_none() {
            if let Some(ends) = curve.evaluated_ends(scope.ctx)? {
                sketches.evaluated_ends.insert(entity.id.clone(), ends);
            }
        }
    }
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
        drawn_by,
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
        evaluated_ends: &sketches.evaluated_ends,
        merged: &sketches.merged,
        helper_points: &sketches.helper_points,
        point_records: &sketches.point_records,
        pieces: {
            let pieces = sketches.rows.iter().filter_map(ops::outside::Row::piece);
            pieces.map(|[_, piece]| piece).collect()
        },
        helper_curves: &sketches.helpers.curves,
        deleted: &sketches.deleted,
        slots: &stated.row_relations.slots,
        stored: &sketches.stored,
        frames: stated
            .sketches
            .iter()
            .filter_map(|sketch| {
                let frame = sketch::curves::frame(sketch.placement)?;
                Some((sketch.id.clone(), frame))
            })
            .collect(),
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
        idle: idle(&timeline.features, scope.built),
        solid: Evidence::new(scope.geometry, tessellations),
        outside_profile: scope.outside_profile,
        profiles: RefCell::default(),
        face_by_id: scope
            .geometry
            .faces
            .iter()
            .map(|row| (&row.id, row))
            .collect(),
        surface_by_id: scope
            .geometry
            .surfaces
            .iter()
            .map(|row| (&row.id, row))
            .collect(),
        identities_by_producer: {
            let mut by_producer =
                HashMap::<u32, Vec<&crate::brep::attrib::NativeIdentity<_>>>::new();
            for identity in names.identities() {
                if let Some(&producer) = identity.values.get(1) {
                    by_producer.entry(producer).or_default().push(identity);
                }
            }
            by_producer
        },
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
    let flange_edges = ops::flange_edges(&timeline.features, &context, &mut operations);
    let hem_edges = ops::hem_edges(
        &timeline.features,
        &context,
        scope.sheet.hems,
        &mut operations,
    );
    let mut rows = ops::outside::rows(
        &timeline.features,
        &context,
        (&sketches.rows, &stated.row_relations),
        &sketches.constraints,
        &mut operations,
    );
    ops::relation_groups::state(
        &timeline.features,
        &context,
        &stated.row_relations,
        &mut operations,
        &mut rows,
    );
    let sized = ops::dimensions::state(
        &timeline.features,
        &context,
        (&sketches.dimensions, &stated.row_relations),
        &sketches.constraints,
        &mut operations,
        &mut rows,
    );
    let spatial_rows = ops::spatial_rows::state(
        &timeline.features,
        &context,
        &stated.row_relations,
        &sketches.spatial,
        &mut operations,
    );
    let mut named = context.named.take();
    let mut configured = Vec::new();
    let mut configured_kinds = Vec::new();
    let mut active = Vec::new();
    let mut configured_unread = Vec::new();
    let mut push_unread = |items: Vec<(FeatureId, &'static str)>| {
        for item in items {
            if !configured_unread.contains(&item) {
                configured_unread.push(item);
            }
        }
    };
    let mut lanes = scope.configured.iter();
    if let Some((id, read)) = lanes.find(|(id, _)| Some(id) == scope.active) {
        configure_context(&mut context, stated, id, read, true);
        active.clone_from(&untyped);
        let projected = ops::project(&mut active, &context);
        push_unread(projected.table_pattern_unread_operands());
        operations.retain_paths_of(&projected);
    }
    context.solid = Evidence::new(&no_solid, &[]);
    context.surfaces = &no_solid.surfaces;
    context.faces = &no_solid.faces;
    let mut conic_ratio: HashSet<ParameterId> = operations.conic_ratio.iter().cloned().collect();
    let mut turns: HashSet<ParameterId> = operations.turns.iter().cloned().collect();
    let mut external = operations.foreign.definitions.clone();
    for (configuration, read) in scope.configured {
        configure_context(
            &mut context,
            stated,
            configuration,
            read,
            scope.active == Some(configuration),
        );
        let mut features = untyped.clone();
        let projected = ops::project(&mut features, &context);
        if scope.active != Some(configuration) {
            push_unread(projected.table_pattern_unread_operands());
        }
        operations.retain_paths_of(&projected);
        conic_ratio.extend(projected.conic_ratio.iter().cloned());
        turns.extend(projected.turns.iter().cloned());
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
        insert_consistent(&mut bound, parameter.clone(), kind);
    }
    for (parameter, kind) in configured_kinds {
        bound.entry(parameter).or_insert(Some(kind));
    }
    let unsized_offsets = std::mem::take(&mut rows.unsized_offsets);
    let differing_offsets = std::mem::take(&mut rows.differing);
    sketches.state_rows(rows);
    sketches.unnamed_spatial = spatial_rows.apply(&mut sketches.spatial);
    sketches.constraints.extend(sized.added);
    sketches.unstated_dimensions = sized.unstated;
    sketches.unstated_dimensions.extend(unsized_offsets);
    sketches.differing_dimensions = sized.differing;
    sketches.differing_dimensions.extend(differing_offsets);
    let loss = loss(&sketches.unprojected);
    let state_construction = sketches.outside_profile.clone();
    let dimension_circles = dimension_circles(&sketches.dimension_circles);
    let mut notes = operations.notes_with_configured(&configured_unread);
    notes.extend(passed_over_contours(&operations.passed_over_contours()));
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
            conflicts.len(), NamedCount::of(conflicts)
        )));
    }
    let mut sketch_notes = sketch_notes(&sketches);
    let planar_lanes = sketches.records.iter().map(|sketch| {
        let configuration = sketches
            .stored
            .get(&sketch.id)
            .and_then(|stored| stored.configuration.as_deref());
        (
            sketch.id.as_str(),
            sketch.native_ref.as_ref(),
            configuration,
        )
    });
    let spatial_lanes = sketches.spatial.iter().map(|spatial| {
        (
            spatial.sketch.id.as_str(),
            spatial.sketch.native_ref.as_ref(),
            spatial.configuration.as_deref(),
        )
    });
    let unlinked = planar_lanes
        .chain(spatial_lanes)
        .filter_map(|(id, native_ref, configuration)| {
            let configuration = configuration?;
            let native = native_ref.map(cadmpeg_ir::ids::Identity::as_str);
            let linked = read.lanes.iter().any(|lane| {
                Some(lane.id.as_str()) == native
                    && lane.configuration.as_deref() == Some(configuration)
            });
            (!linked).then(|| format!("{id} in {configuration}"))
        })
        .collect::<Vec<_>>();
    if !unlinked.is_empty() {
        sketch_notes
            .rest
            .push(
                SldprtLossCode::DesignConfigurationDefinitionUnstated.note(format!(
                    "{} sketches do not name the lane that states their configuration: {}",
                    unlinked.len(),
                    NamedCount::of(unlinked)
                )),
            );
    }
    sketches.measure();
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
        turns,
        sketches,
        names,
        loss,
        state_construction,
        dimension_circles,
        sketch_notes,
        operations: notes,
        unread: operations.unread_operands(),
        configured_unread,
        extrude_profiles_differ: operations.extrude_profiles_differ(),
        unmatched_contours: operations.unmatched_contours(),
        configured,
        active,
        named,
        inferred: operations.inferred,
        corner_breaks,
        flange_edges,
        hem_edges,
        external: external.into_values().collect(),
    })
}

fn configure_context<'c>(
    context: &mut swept::Context<'c>,
    stated: &'c DesignRead,
    id: &ConfigurationId,
    read: &'c Read<'c>,
    compare_keywords: bool,
) {
    context.read = read;
    context.compare_keywords = compare_keywords;
    context.sweep_paths = stated
        .configuration_sweep_paths
        .get(id)
        .unwrap_or(&stated.sweep_paths);
    let nodes = stated.configuration_nodes.get(id).unwrap_or(&stated.nodes);
    context.stated_profiles = stated_profiles(nodes);
    context.sketch_aliases = sketch_aliases(nodes, &stated.sketches);
}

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
            Some((
                entity.id.as_str().to_owned(),
                format!("{kind}: stored geometry has no resolved planar curve"),
            ))
        })
        .chain(sketches.spatial.iter().flat_map(|restated| {
            restated.native_entities.iter().map(|(entity, shape)| {
                let reason = match *shape {
                    "line" => "line: stored endpoints have no finite nonzero spatial direction",
                    "arc" => "arc: stored arc has no valid circle geometry",
                    "spline" => "spline: stored spline has no resolved spatial curve",
                    other => other,
                };
                (entity.as_str().to_owned(), reason.to_owned())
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
    let spatial_not_applied = sketches.spatial_not_applied.iter();
    let spatial_not_applied = spatial_not_applied.map(|constraint| constraint.as_str().to_owned());
    let not_applied = sketches
        .not_applied
        .iter()
        .map(|constraint| constraint.as_str().to_owned())
        .chain(spatial_not_applied)
        .collect::<Vec<_>>();
    let unstated_dimensions = sketches
        .unstated_dimensions
        .iter()
        .map(|constraint| constraint.as_str().to_owned())
        .collect::<Vec<_>>();
    let differing_dimensions = sketches
        .differing_dimensions
        .iter()
        .map(|constraint| constraint.as_str().to_owned())
        .collect::<Vec<_>>();
    let unnamed_references = sketches
        .unnamed_references
        .iter()
        .map(|constraint| constraint.as_str().to_owned())
        .chain(
            sketches
                .unnamed_spatial
                .iter()
                .map(|row| row.as_str().to_owned()),
        )
        .collect::<Vec<_>>();
    let past_arcs = sketches
        .past_arcs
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
            NamedCount::of(sketches.built_lines.iter().map(|built| format!(
                "{} for {}",
                built.dropped.as_str(),
                built.kept.as_str()
            ))),
        )));
    }
    let ids = |texts: &[cadmpeg_ir::design::ids::SketchEntityId]| NamedCount::of(texts);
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
             font and size as `sldprt:text_*` options: they run along a path whose curve or whose \
             direction the decoder does not resolve, or their position does not project: {}",
            sketches.unplaced_texts.len(),
            ids(&sketches.unplaced_texts),
        )));
    }
    if !sketches.unstyled_texts.is_empty() {
        let causes = ops::by_group(
            sketches
                .unstyled_texts
                .iter()
                .map(|(text, cause)| (*cause, text.as_str().to_owned())),
        )
        .into_iter()
        .map(|(cause, texts)| format!("{cause} ({}: {})", texts.len(), NamedCount::of(texts)))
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
        not_applied,
        unnamed_references,
        past_arcs,
        unstated_dimensions,
        differing_dimensions,
        ambiguous: sketches.ambiguous.clone(),
        rest: notes,
    }
}

#[derive(Debug, Clone)]
pub(super) struct SketchNotes {
    /// Each entity, and why it states its native kind.
    native_entities: Vec<(String, String)>,
    unbound: Vec<String>,
    unplaced: Vec<String>,
    native_relations: Vec<String>,
    single_point: Vec<String>,
    not_applied: Vec<String>,
    unnamed_references: Vec<String>,
    past_arcs: Vec<String>,
    unstated_dimensions: Vec<String>,
    differing_dimensions: Vec<String>,
    ambiguous: Vec<AmbiguousText>,
    rest: Vec<LossNote>,
}

impl SketchNotes {
    #[cfg(test)]
    pub(super) fn notes(&self) -> Vec<LossNote> {
        self.clone().finish(&HashSet::new())
    }

    pub(super) fn finish(self, gone: &HashSet<&str>) -> Vec<LossNote> {
        let present = |list: Vec<String>| {
            list.into_iter()
                .filter(|id| !gone.contains(id.as_str()))
                .collect::<Vec<_>>()
        };
        let native_entities = self
            .native_entities
            .into_iter()
            .filter(|(entity, _)| !gone.contains(entity.as_str()))
            .map(|(entity, why)| format!("{entity} ({why})"))
            .collect::<Vec<_>>();
        let unbound = present(self.unbound);
        let unplaced = present(self.unplaced);
        let native_relations = present(self.native_relations);
        let single_point = present(self.single_point);
        let not_applied = present(self.not_applied);
        let unnamed_references = present(self.unnamed_references);
        let past_arcs = present(self.past_arcs);
        let ambiguous = self
            .ambiguous
            .into_iter()
            .filter(|point| {
                !gone.contains(point.curve.as_str())
                    && point
                        .candidates
                        .iter()
                        .filter(|id| !gone.contains(id.as_str()))
                        .count()
                        >= 2
            })
            .map(|point| point.text)
            .collect::<Vec<_>>();
        let mut notes = Vec::new();
        if !native_entities.is_empty() {
            notes.push(SldprtLossCode::DesignSketchEntityNative.note(format!(
                "{} sketch entities have no planar or spatial curve and state their native kind \
                 with no solved curve: {}",
                native_entities.len(),
                NamedCount::of(native_entities),
            )));
        }
        if !unbound.is_empty() {
            notes.push(SldprtLossCode::DesignSketchDimensionUnbound.note(format!(
                "{} sketch dimensions bind no parameter of the design and state the value their \
                 parameter record stores, or no value: {}",
                unbound.len(),
                NamedCount::of(unbound),
            )));
        }
        if !unplaced.is_empty() {
            notes.push(SldprtLossCode::DesignSketchLocusUnplaced.note(format!(
                "{} sketch relations name an end of a closed or unbounded curve, the center of a \
                 curve that has none, or a point whose minted id another entity holds, and state \
                 the curve: {}",
                unplaced.len(),
                NamedCount::of(unplaced),
            )));
        }
        if !native_relations.is_empty() {
            notes.push(SldprtLossCode::DesignSketchRelationNative.note(format!(
                "{} sketch relations have no typed relation of their operands and value, and \
                 state their native kind: {}",
                native_relations.len(),
                NamedCount::of(native_relations),
            )));
        }
        if !single_point.is_empty() {
            notes.push(
                SldprtLossCode::DesignSketchRelationSinglePoint.note(format!(
                    "{} sketch relations name one point entity for both operands of a coincidence; \
                 the point states the coincidence, and the design holds no relation record for them: {}",
                    single_point.len(),
                    NamedCount::of(single_point),
                )),
            );
        }
        if !not_applied.is_empty() {
            notes.push(SldprtLossCode::DesignSketchRelationNotApplied.note(format!(
                "{} rows of sketch relation tables have row flag 1, or are dimensions whose \
                 parameter word has bit 0 set, which the decoder takes for a relation that the \
                 sketch does not apply; the design holds no relation for them: {}",
                not_applied.len(),
                NamedCount::of(not_applied),
            )));
        }
        if !self.unstated_dimensions.is_empty() {
            notes.push(SldprtLossCode::DesignSketchDimensionUnstated.note(format!(
                "{} dimensions of sketch objects have no relation in the design, or an offset that \
                 states its distance without them: the design does not name an operand or the \
                 parameter, the dimension measures the size of a curve outside the sketch, or the \
                 class has no known relation: {}",
                self.unstated_dimensions.len(),
                NamedCount::of(self.unstated_dimensions),
            )));
        }
        if !self.differing_dimensions.is_empty() {
            notes.push(SldprtLossCode::DesignSketchDimensionDiffers.note(format!(
                "{} dimensions of sketch objects have a value that the stored geometry of the \
                 sketch does not have; the design states the value, and the decoder assumes that \
                 the geometry is an older solution of the sketch: {}",
                self.differing_dimensions.len(),
                NamedCount::of(self.differing_dimensions),
            )));
        }
        notes.extend(SldprtLossCode::DesignSketchRelationPastArcAssumed.notes_about(
            &past_arcs,
            "the row of the sketch relation table holds a point or a tangent on the ellipse of an \
             elliptical arc, past the ends of the arc; the decoder assumes that the relation is \
             one to the whole ellipse, as that to a circular arc is one to the circle",
        ));
        if !unnamed_references.is_empty() {
            notes.push(SldprtLossCode::DesignSketchReferenceUnnamed.note(format!(
                "{} rows of sketch relation tables relate an entity to one outside the sketch \
                 that the design does not name, and state it by its native record: {}",
                unnamed_references.len(),
                NamedCount::of(unnamed_references),
            )));
        }
        if !ambiguous.is_empty() {
            notes.push(SldprtLossCode::DesignSketchLocusAmbiguous.note(format!(
                "{} points of sketch curves hold two or more point entities that the curve \
                 record names alike: a center the record names by its position alone, or a \
                 point record that two point entities hold; no point entity holds the role \
                 there, and a relation on such a point names a point minted there: {}",
                ambiguous.len(),
                NamedCount::of(ambiguous),
            )));
        }
        notes.extend(self.rest);
        notes
    }
}

/// The notes of the Origin features of inserted parts, which the first Origin places.
pub(super) fn further_origins(origins: &[FeatureId]) -> impl Iterator<Item = LossNote> + use<'_> {
    SldprtLossCode::DesignDatumSupportAssumed.notes_about(
        origins,
        "the Origin feature of an inserted part is assumed to lie on the origin of the part",
    )
}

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
            NamedCount::of(items.iter().map(name))
        ))
    })
}

/// The note of each sketch curve the design states construction because
/// its curve record has state `0`, which the decoder reads as a curve outside
/// the profile (open item EV-32), with its record's construction bit clear.
pub(super) fn state_construction(
    entities: &[SketchEntityId],
) -> impl Iterator<Item = LossNote> + use<'_> {
    SldprtLossCode::DesignSketchConstructionAssumed.notes_about(
        entities,
        "the curve record of the sketch curve has state 0 and no construction bit; the curve is \
         construction, as a curve outside the profile of its sketch (EV-32)",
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
        NamedCount::of(circles.into_iter().map(DimensionCircle::text)),
    )))
}

fn profile_note<T, R: std::borrow::Borrow<(FeatureId, Option<String>, T)>>(
    code: SldprtLossCode,
    kind: &str,
    clause: &str,
    features: &[R],
    detail: impl Fn(&T) -> String,
) -> Option<LossNote> {
    counted_note(
        code,
        features,
        format_args!("{kind} pick their whole sketch, whose closed regions {clause}"),
        |entry| {
            let (feature, name, value) = entry.borrow();
            format!("{} ({})", named(feature, name.as_deref()), detail(value))
        },
    )
}

pub(super) fn profile_differs(
    code: SldprtLossCode,
    kind: &str,
    features: &[(FeatureId, Option<String>, Vec<Difference>)],
) -> Option<LossNote> {
    profile_note(
        code,
        kind,
        "differ from the profile the decoder read from the stored records",
        features,
        |differences| {
            differences
                .iter()
                .copied()
                .map(Difference::text)
                .collect::<Vec<_>>()
                .join("; ")
        },
    )
}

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
        NamedCount::of(empty),
    )))
}

pub(super) fn profile_unchecked(
    code: SldprtLossCode,
    kind: &str,
    features: &[&(FeatureId, Option<String>, Unchecked)],
) -> Option<LossNote> {
    profile_note(
        code,
        kind,
        "the decoder did not compare with the stored profile",
        features,
        |why| why.text().to_owned(),
    )
}

pub(super) fn named(feature: &FeatureId, name: Option<&str>) -> String {
    match name {
        Some(name) => format!("{} \"{name}\"", feature.as_str()),
        None => feature.as_str().to_owned(),
    }
}

fn supports(
    stated: &DesignRead,
    timeline: &Timeline,
) -> HashMap<FeatureId, (FeatureId, PrincipalEntity)> {
    let principal = timeline
        .features
        .iter()
        .filter_map(|feature| Some((&feature.id, principal_plane(feature)?)))
        .collect::<HashMap<_, _>>();
    stated
        .sketch_supports
        .iter()
        .filter_map(|(sketch, plane)| {
            let sketch = timeline.features_by_record.get(sketch)?;
            let plane = timeline.features_by_record.get(plane)?;
            let entity = *principal.get(plane)?;
            Some((sketch.clone(), (plane.clone(), entity)))
        })
        .collect()
}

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

fn loss(sketches: &[(FeatureId, &'static str)]) -> Option<LossNote> {
    if sketches.is_empty() {
        return None;
    }
    let reasons = ops::by_group(sketches.iter().map(|(feature, reason)| (*reason, feature)));
    Some(SldprtLossCode::DesignFeatureUnresolved.note(format!(
        "{} sketch features state their family without operands: {}",
        sketches.len(),
        reasons
            .iter()
            .map(|(reason, features)| format!(
                "{reason} ({}: {})",
                features.len(),
                NamedCount::of(features)
            ))
            .collect::<Vec<_>>()
            .join("; "),
    )))
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::options::Boolean;
    use cadmpeg_ir::design::selection::{BoundaryUse, PickTarget, Picked, SketchRegion};
    use cadmpeg_ir::scalar::UnitVector3;
    use cadmpeg_test_support::design::{
        cube, feature_id, frame, line, polygon, push_extrusion, push_sketch, sketch_id,
    };

    use super::super::profile_check::Difference;
    use super::super::sketch::selection;
    use crate::loss::SldprtLossCode;

    #[test]
    fn a_row_of_no_sketch_is_reported_where_its_sketch_does_not_apply_it() {
        use crate::design_read::relations::{RowRelations, UnownedRow};
        let row = |place: u32, applied| UnownedRow {
            stated: None,
            id: format!("sldprt:model:sketch-constraint#relation-row:1:{place}"),
            feature: None,
            applied,
        };
        let mut read = RowRelations::default();
        let rows = vec![row(20, false), row(10, false), row(30, true)];
        read.unowned.insert("lane".to_owned(), rows);
        let listed = super::unowned_unapplied(&read);
        let listed = listed.iter().map(|id| id.as_str().to_owned());
        assert_eq!(
            listed.collect::<Vec<_>>(),
            [row(10, false).id, row(20, false).id]
        );
    }

    #[test]
    fn a_suppressed_or_rolled_back_feature_is_idle() {
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::design::feature::FeatureOperation;
        use cadmpeg_ir::design::ids::{FeatureId, SketchId};
        use cadmpeg_test_support::design::bare_feature;
        use cadmpeg_test_support::ids::mint;

        let feature = |key: &str, suppressed: bool| {
            let id = mint::<FeatureId>(&format!("synthetic:test:feature#{key}"));
            let sketch = mint::<SketchId>("synthetic:test:sketch#one");
            let mut feature = bare_feature(id, FeatureOperation::Sketch(sketch));
            feature.suppressed = Some(Dimension::Literal(suppressed));
            feature
        };
        let features = [feature("a", false), feature("b", true), feature("c", false)];
        let idle = |built| {
            let idle = super::idle(&features, built);
            features
                .iter()
                .map(|feature| idle.contains(&feature.id))
                .collect::<Vec<_>>()
        };
        assert_eq!(idle(None), [false, true, false]);
        assert_eq!(idle(Some(2)), [false, true, true]);
    }

    #[test]
    fn the_profile_note_leaves_out_an_extrude_whose_caps_pick_its_regions() {
        let mut ir = cube();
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
            .map(|entity| BoundaryUse::new(entity.id.clone()))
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
                ..SketchRegion::new()
            },
        })])
        .expect("one pick");
        assert!(super::extrude_profiles_differ(&differs, &ir.design.features).is_none());
    }

    #[test]
    fn dropping_one_of_three_ambiguous_candidates_keeps_the_ambiguity_loss() {
        let mut gone = std::collections::HashSet::new();
        gone.insert("p1");
        let notes = super::SketchNotes {
            native_entities: Vec::new(),
            unbound: Vec::new(),
            unplaced: Vec::new(),
            native_relations: Vec::new(),
            single_point: Vec::new(),
            not_applied: Vec::new(),
            unnamed_references: Vec::new(),
            past_arcs: Vec::new(),
            unstated_dimensions: Vec::new(),
            differing_dimensions: Vec::new(),
            ambiguous: vec![super::AmbiguousText {
                curve: "C".to_owned(),
                candidates: vec!["p1".to_owned(), "p2".to_owned(), "p3".to_owned()],
                text: "the center of C (p1, p2, p3)".to_owned(),
            }],
            rest: Vec::new(),
        };
        let finished = notes.finish(&gone);
        assert!(
            finished
                .iter()
                .any(|note| note.code == SldprtLossCode::DesignSketchLocusAmbiguous.kind()),
            "expected ambiguity note when p2 and p3 remain"
        );
    }

    #[test]
    fn spatial_unread_spline_native_entity_reports_spline_not_line() {
        let sketch = cadmpeg_test_support::ids::mint::<cadmpeg_ir::design::ids::SpatialSketchId>(
            "synthetic:test:spatial-sketch#one",
        );
        let owner = cadmpeg_test_support::ids::mint::<cadmpeg_ir::design::ids::FeatureId>(
            "synthetic:test:feature#s3d",
        );
        let entity = cadmpeg_test_support::ids::mint::<
            cadmpeg_ir::design::ids::SpatialSketchEntityId,
        >("synthetic:test:spatial-entity#spl");
        let mut sketches = super::Sketches::default();
        sketches
            .spatial
            .push(super::super::sketch::spatial::Restated {
                sketch: cadmpeg_ir::design::ops::sketch::SpatialSketch::new(
                    sketch,
                    owner,
                    cadmpeg_ir::design::ops::sketch::SketchSolve::new(
                        cadmpeg_ir::design::evaluation::EvaluationStatus::Current,
                    ),
                ),
                configuration: None,
                entities: Vec::new(),
                constraints: Vec::new(),
                native_entities: vec![(entity, "spline")],
                native_relations: Vec::new(),
                unbound: Vec::new(),
                helper_points: std::collections::HashMap::new(),
            });
        let notes = super::sketch_notes(&sketches).notes();
        let note = notes
            .iter()
            .find(|note| note.code == SldprtLossCode::DesignSketchEntityNative.kind())
            .expect("native entity note");
        assert!(
            note.message.contains("spline"),
            "expected spline in {:?}",
            note.message
        );
        assert!(
            !note.message.contains("(line:"),
            "unexpected line label in {:?}",
            note.message
        );
    }
}
