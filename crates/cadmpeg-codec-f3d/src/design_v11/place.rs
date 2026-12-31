// SPDX-License-Identifier: Apache-2.0
//! Component placements and component patterns in the v11 design layer
//! (§6.7).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{CodecName, InstanceIndex};
use cadmpeg_ir::design::ops::assembly::{
    ComponentInstance, ComponentPattern, MirrorComponents, MirrorResult, Place, PlaceSet,
};
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{PickTarget, Witness};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;

use super::body::{input, Source, MM_PER_CM};
use super::component_mirror::{Item, Items};
use super::joint::Places;
use super::read::named;
use super::records::Records;
use crate::design::datum::Frame;
use crate::design::features::{composed_name_loss, stored_name};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentMirrorStep, DesignDerivedInstanceConstruction,
};
use cadmpeg_f3d_native::records::feature::occurrence_transfer::{
    DesignOccurrenceTransferIntent, DesignOccurrenceTransferMode,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload,
};
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::design::construction::{
    kinds, Construction, PlaneValue, PostStep, Relation, Subject,
};
use cadmpeg_ir::design::ops::assembly::PlacementBase;

/// The operand of an occurrence that the scope of the feature does not place.
const PLACED: &str = "a placed component";

pub(super) fn creations(
    features: &mut [Feature],
    containers: &[Container],
    items: &BTreeMap<FeatureId, (String, u64)>,
    (records, mirrors): (&Records, &Items<'_>),
    places: &Places<'_>,
    spanned: &BTreeSet<ProductDefinitionId>,
) -> HashMap<FeatureId, OccurrenceId> {
    let Some(item_kind) = NonBlankString::new("NewComponent") else {
        return HashMap::new();
    };
    let mut carriers = HashMap::new();
    for carrier in &records.design_component_occurrences {
        if let Some(stream) = native_stream(&carrier.id) {
            cadmpeg_core::decode::insert_unique(
                &mut carriers,
                (stream, carrier.record_index),
                carrier,
            );
        }
    }
    let mut occurrences = HashMap::new();
    for occurrence in places.occurrences {
        if let Some(native) = occurrence.native_ref.as_ref() {
            cadmpeg_core::decode::insert_unique(&mut occurrences, native.as_str(), occurrence);
        }
    }
    let mut groups = HashMap::new();
    for group in &records.design_new_components {
        if let Some(stream) = native_stream(&group.id) {
            cadmpeg_core::decode::insert_unique(
                &mut groups,
                (stream, u64::from(group.record_index)),
                group,
            );
        }
    }
    let scopes = records
        .design_parameter_scopes
        .iter()
        .map(|scope| (scope.id.as_str(), scope))
        .collect::<HashMap<_, _>>();
    let listed = containers
        .iter()
        .filter_map(|container| match container {
            Container::Ordered { members, .. } => Some(members),
            Container::Unordered { .. } | Container::Unstated { .. } => None,
        })
        .flatten()
        .filter_map(|member| match member {
            Member::Feature(id) => Some(id),
            Member::Container(_) => None,
        })
        .collect::<HashSet<_>>();
    let mut existing = HashSet::new();
    for feature in features.iter() {
        let Some(scope) = feature
            .native_ref
            .as_ref()
            .and_then(|id| scopes.get(id.as_str()))
        else {
            continue;
        };
        if let Some(item) = mirrors.of_step(scope) {
            existing.extend(item.placed().occurrences);
        } else if let Some(placed) = &scope.placed_occurrences {
            existing.extend(placed.occurrences.iter().skip(seed_count(scope)).cloned());
        }
    }
    let mut candidates = HashMap::new();
    let mut placed = HashMap::<OccurrenceId, Option<()>>::new();
    for feature in features.iter() {
        if !listed.contains(&feature.id) {
            continue;
        }
        let Some((stream, record)) = items.get(&feature.id) else {
            continue;
        };
        let Some(Some(group)) = groups.get(&(stream.as_str(), *record)) else {
            continue;
        };
        let FeatureOperation::Native { kind, .. } = &feature.definition.operation else {
            continue;
        };
        if kind.as_str() != "f3d:NewComponent" {
            continue;
        }
        let Some(Some(carrier)) = carriers.get(&(stream.as_str(), group.occurrence_record_index))
        else {
            continue;
        };
        let Some(Some(occurrence)) = occurrences.get(carrier.id.as_str()) else {
            continue;
        };
        if existing.contains(&occurrence.id)
            || !places
                .owner(&occurrence.id)
                .is_some_and(|owner| spanned.contains(owner))
        {
            continue;
        }
        cadmpeg_core::decode::insert_unique(&mut placed, occurrence.id.clone(), ());
        candidates.insert(
            feature.id.clone(),
            (stream.as_str(), group, carrier, occurrence.id.clone()),
        );
    }
    candidates.retain(|_, (_, _, _, occurrence)| placed.get(occurrence) == Some(&Some(())));
    let by_feature = features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect::<HashMap<_, _>>();
    let mut moves = HashMap::new();
    let mut ambiguous = std::collections::HashSet::new();
    for feature in features.iter() {
        let Some(scope) = feature
            .native_ref
            .as_ref()
            .and_then(|id| scopes.get(id.as_str()))
        else {
            continue;
        };
        let Some(intent) = scope.occurrence_transfer_intent.as_ref() else {
            continue;
        };
        if scope.kind_name() != "CutPaste" || !intent.valid_for_scope(scope) {
            continue;
        }
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let Some(index) = intent.occurrence_record_index else {
            continue;
        };
        let local = carriers
            .get(&(stream, index))
            .and_then(|carrier| *carrier)
            .filter(|carrier| {
                intent
                    .component_record_index
                    .is_none_or(|component| component == carrier.component_record_index)
            })
            .map(|carrier| carrier.id.as_str());
        let external = records
            .xref_references
            .iter()
            .filter(|reference| {
                reference.placement_source.as_ref().is_some_and(|source| {
                    source.stream == stream && source.carrier_record_index == u64::from(index)
                })
            })
            .map(|reference| reference.id.as_str());
        let mut joined = local
            .into_iter()
            .chain(external)
            .filter_map(|native| occurrences.get(native).and_then(|occurrence| *occurrence))
            .filter(|occurrence| {
                places
                    .owner(&occurrence.id)
                    .is_some_and(|owner| spanned.contains(owner))
            });
        match (joined.next(), joined.next()) {
            (Some(occurrence), None) => {
                moves.insert(feature.id.clone(), occurrence.id.clone());
            }
            (Some(_), Some(_)) => {
                ambiguous.insert(feature.id.clone());
            }
            (None, _) => {}
        }
    }
    for container in containers {
        let Container::Ordered { members, .. } = container else {
            continue;
        };
        let mut earlier = HashMap::new();
        for member in members {
            let Member::Feature(id) = member else {
                continue;
            };
            if let Some((stream, _, carrier, occurrence)) = candidates.get(id) {
                earlier.insert(
                    (*stream, carrier.record_index),
                    (carrier.component_record_index, occurrence),
                );
                continue;
            }
            let Some((stream, _)) = items.get(id) else {
                continue;
            };
            let Some(feature) = by_feature.get(id) else {
                continue;
            };
            let Some(scope) = feature
                .native_ref
                .as_ref()
                .and_then(|id| scopes.get(id.as_str()))
            else {
                continue;
            };
            let Some(intent) = scope.occurrence_transfer_intent.as_ref() else {
                continue;
            };
            if native_stream(&scope.id) != Some(stream.as_str())
                || scope.kind_name() != "CutPaste"
                || intent.mode != DesignOccurrenceTransferMode::Reparent
                || !intent.valid_for_scope(scope)
            {
                continue;
            }
            let Some(occurrence_index) = intent.occurrence_record_index else {
                continue;
            };
            let Some((component, occurrence)) = earlier.get(&(stream.as_str(), occurrence_index))
            else {
                continue;
            };
            if intent.component_record_index == Some(*component) && !ambiguous.contains(id) {
                match moves.get(id) {
                    None => {
                        moves.insert(id.clone(), (*occurrence).clone());
                    }
                    Some(existing) if existing == *occurrence => {}
                    Some(_) => {
                        moves.remove(id);
                        ambiguous.insert(id.clone());
                    }
                }
            }
        }
    }
    drop(by_feature);
    for feature in features {
        let Some((_, group, _, occurrence)) = candidates.get(&feature.id) else {
            continue;
        };
        feature.definition.operation = FeatureOperation::Place(Box::new(Place {
            source_settings: NativeOptions::from([(
                cadmpeg_ir::codec_name!("f3d:item_kind"),
                NativeOption::Text(Dimension::Literal(item_kind.clone())),
            )]),
            ..Place::new(occurrence.clone())
        }));
        feature.native_ref = cadmpeg_ir::native::native_record_id(group.id.clone());
    }
    moves
}

fn component_name(definition: &ProductDefinition) -> Option<&str> {
    let stored = definition.source_name.as_deref();
    let document = match &definition.storage {
        Storage::File { document, .. } | Storage::External(document) => document,
        Storage::Embedded => return stored,
    };
    let path = document.path.as_ref().map(NonBlankString::as_str);
    definition
        .label
        .as_deref()
        .filter(|label| path != Some(*label))
        .or(stored)
}

pub(super) fn names(
    features: &mut [Feature],
    occurrences: &[Occurrence],
    definitions: &[ProductDefinition],
    records: &Records,
    losses: &mut Vec<LossNote>,
) {
    let scopes = records
        .design_parameter_scopes
        .iter()
        .filter(|scope| {
            matches!(
                scope.kind_name(),
                "Component Insert" | "CopyPaste" | "CutPaste"
            ) && stored_name(scope).is_none()
        })
        .map(|scope| (scope.id.as_str(), scope))
        .collect::<HashMap<_, _>>();
    if scopes.is_empty() {
        return;
    }
    let occurrences = occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, occurrence))
        .collect::<HashMap<_, _>>();
    let definitions = definitions
        .iter()
        .filter_map(|definition| Some((&definition.id, component_name(definition)?)))
        .collect::<HashMap<_, _>>();
    let ordinals = records
        .design_component_occurrences
        .iter()
        .map(|carrier| (carrier.id.as_str(), carrier.occurrence_ordinal()))
        .chain(records.xref_references.iter().filter_map(|reference| {
            Some((
                reference.id.as_str(),
                crate::xref::instance_ordinal(reference)?,
            ))
        }))
        .collect::<HashMap<_, _>>();
    for feature in features {
        let Some(scope) = feature
            .native_ref
            .as_ref()
            .and_then(|id| scopes.get(id.as_str()))
        else {
            continue;
        };
        let shown = match &feature.definition.operation {
            FeatureOperation::Place(place) => {
                occurrences.get(&place.occurrence).and_then(|occurrence| {
                    occurrence.name.clone().or_else(|| {
                        let ordinal = ordinals.get(occurrence.native_ref.as_ref()?.as_str())?;
                        let definition = definitions.get(&occurrence.prototype)?;
                        Some(format!("{definition}:{ordinal}"))
                    })
                })
            }
            _ => None,
        };
        if let Some(shown) = shown {
            feature.name = Some(format!("{} {shown}", scope.source_kind_name()));
        }
        losses.push(composed_name_loss(
            scope,
            feature.name.as_deref().unwrap_or_default(),
        ));
    }
}

/// The rows of a stored placement, its translation in centimetres.
fn matrix_option(transform: SketchPlacementMatrix) -> Option<NativeOption> {
    transform
        .rows()
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|value| {
                    FiniteReal::new(value)
                        .map(|value| NativeOption::Real(Dimension::Literal(value)))
                })
                .collect::<Option<Vec<_>>>()
                .map(NativeOption::List)
        })
        .collect::<Option<Vec<_>>>()
        .map(NativeOption::List)
}

/// The records that a paste names for its relation, occurrence and component.
fn record_options(
    intent: &DesignOccurrenceTransferIntent,
    options: &mut NativeOptions,
) -> Option<()> {
    for (name, value) in [
        ("relation", intent.relation_record_index.map(u64::from)),
        ("occurrence", intent.occurrence_record_index.map(u64::from)),
        ("component", intent.component_record_index),
    ] {
        if let Some(value) = value.and_then(|value| i64::try_from(value).ok()) {
            let key = CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name)?;
            options.insert(key, NativeOption::Integer(Dimension::Literal(value)));
        }
    }
    Some(())
}

/// A component paste whose copy joins no occurrence: a placement with the
/// operands that the paste stores.
fn unjoined_copy(source: &mut Source<'_>) -> Option<FeatureOperation> {
    if source.scope.kind() != DesignFeatureKind::CopyPaste {
        return None;
    }
    let intent = source.scope.occurrence_transfer_intent.as_ref()?;
    let mut native_options = NativeOptions::new();
    record_options(intent, &mut native_options)?;
    if let Some(owner) = intent.target_owner_component_record_index {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:target_owner"),
            NativeOption::Integer(Dimension::Literal(i64::from(owner))),
        );
    }
    for (name, transform) in [
        (
            cadmpeg_ir::codec_name!("f3d:source_transform_cm"),
            intent.source_transform,
        ),
        (
            cadmpeg_ir::codec_name!("f3d:target_transform_cm"),
            intent.target_transform,
        ),
    ] {
        if let Some(transform) = transform {
            native_options.insert(name, matrix_option(transform)?);
        }
    }
    source.unread.push("the copied occurrence");
    if intent.target_transform.is_none() {
        source.unread.push("the pasted placement");
    }
    Some(FeatureOperation::Unresolved {
        family: OperationFamily::Place,
        native_options,
        source_settings: NativeOptions::new(),
    })
}

pub(super) fn place(source: &mut Source<'_>) -> Option<FeatureOperation> {
    if source.scope.kind_name() == "CutPaste" {
        let intent = source.scope.occurrence_transfer_intent.as_ref()?;
        let mut options = NativeOptions::new();
        for (name, value) in [
            (
                "source_owner",
                intent.source_owner_component_record_index.map(u64::from),
            ),
            (
                "target_owner",
                intent.target_owner_component_record_index.map(u64::from),
            ),
        ] {
            if let Some(value) = value.and_then(|value| i64::try_from(value).ok()) {
                let key = CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name)?;
                options.insert(key, NativeOption::Integer(Dimension::Literal(value)));
            }
        }
        for (name, transform) in [
            (
                cadmpeg_ir::codec_name!("f3d:source_world_transform_cm"),
                intent.source_transform,
            ),
            (
                cadmpeg_ir::codec_name!("f3d:target_transform_cm"),
                intent.target_transform,
            ),
        ] {
            let Some(transform) = transform else { continue };
            options.insert(name, matrix_option(transform)?);
        }
        if let Some(collection) = intent.target_owner_collection_record_index {
            options.insert(
                cadmpeg_ir::codec_name!("f3d:target_owner_collection"),
                NativeOption::Integer(Dimension::Literal(i64::from(collection))),
            );
        }
        if let Some(occurrence) = source.cut_occurrence {
            if intent.source_transform.is_none() {
                source.unread.push("the earlier placement (DR-1193)");
            }
            let placement = intent.target_transform.and_then(|matrix| {
                let transform = crate::design::components::neutral_affine(matrix)?;
                let mut placement = Construction::<kinds::Frame>::default();
                placement.after.push(PostStep::Fixed(transform));
                Some(placement)
            });
            if placement.is_none() {
                source.unread.push("the target placement");
            } else {
                options.remove(&cadmpeg_ir::codec_name!("f3d:target_transform_cm"));
            }
            return Some(FeatureOperation::Place(Box::new(Place {
                base: placement.as_ref().map(|_| PlacementBase::Parent),
                placement,
                native_options: options,
                source_settings: NativeOptions::from([(
                    cadmpeg_ir::codec_name!("f3d:item_kind"),
                    NativeOption::Text(Dimension::Literal(NonBlankString::new("CutPaste")?)),
                )]),
                ..Place::new(occurrence.clone())
            })));
        }
        let mode = match intent.mode {
            cadmpeg_f3d_native::records::feature::occurrence_transfer::DesignOccurrenceTransferMode::Copy => "copy",
            cadmpeg_f3d_native::records::feature::occurrence_transfer::DesignOccurrenceTransferMode::Reparent => "reparent",
        };
        options.insert(
            cadmpeg_ir::codec_name!("f3d:mode"),
            NativeOption::Text(Dimension::Literal(NonBlankString::new(mode)?)),
        );
        record_options(intent, &mut options)?;
        source.unread.push(if intent.source_transform.is_some() {
            "the transferred occurrence"
        } else {
            "the transferred occurrence and earlier placement"
        });
        return Some(FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("f3d:CutPaste"),
            marker: None,
            geometry: None,
            native_options: options,
            source_settings: NativeOptions::new(),
        });
    }
    let source_settings = NativeOptions::from([(
        cadmpeg_ir::codec_name!("f3d:item_kind"),
        NativeOption::Text(Dimension::Literal(NonBlankString::new(
            source.scope.kind_name(),
        )?)),
    )]);
    if let Some(mirror) = mirror(source, &source_settings) {
        return Some(mirror);
    }
    let mirrored = source.read.mirror_item(source.scope).map(Item::placed);
    let Some(placed) = mirrored
        .as_ref()
        .or(source.scope.placed_occurrences.as_ref())
    else {
        return unjoined_copy(source);
    };
    let occurrences = placed
        .occurrences
        .iter()
        .filter(|occurrence| source.read.places_occurrence(occurrence))
        .cloned()
        .collect::<Vec<_>>();
    if occurrences.len() != placed.occurrences.len() {
        if occurrences.is_empty() {
            source.unread.push(PLACED);
        } else {
            source.unstated(PLACED);
        }
    }
    Some(match occurrences.as_slice() {
        [] => {
            let sources = placed
                .unjoined
                .len()
                .checked_add(placed.occurrences.len())?;
            FeatureOperation::unresolved(if sources > 1 {
                OperationFamily::PlaceSet
            } else {
                OperationFamily::Place
            })
        }
        [occurrence] if placed.complete() => FeatureOperation::Place(Box::new(Place {
            source_settings,
            ..Place::new(occurrence.clone())
        })),
        _ => {
            let mut native_options = NativeOptions::new();
            if !placed.complete() {
                let records = placed
                    .unjoined
                    .iter()
                    .filter_map(|record| i64::try_from(*record).ok())
                    .map(|record| NativeOption::Integer(Dimension::Literal(record)))
                    .collect();
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:insert_members"),
                    NativeOption::List(records),
                );
            }
            FeatureOperation::PlaceSet(Box::new(PlaceSet {
                occurrences,
                native_options,
                source_settings,
                ..PlaceSet::new()
            }))
        }
    })
}

/// The largest distance, in millimetres, between the stored origin of a
/// mirrored occurrence and the reflection of its seed's origin.
const EPS_MIRRORED_ORIGIN_MM: f64 = 1.0e-5;

/// The largest distance between a stored unit axis of a mirrored occurrence
/// and the reflection of the axis of its seed.
const EPS_MIRRORED_AXIS: f64 = 1.0e-6;

/// The plane that one step of a component mirror gives, in the component of
/// the feature.
struct StepPlane {
    plane: PlaneValue,
    /// The component that contains the seed is placed in that of the feature.
    moved: bool,
    /// The axes of the seed and of its copy confirm the plane.
    confirmed: bool,
}

impl StepPlane {
    fn read(
        step: &DesignComponentMirrorStep,
        construction: &DesignDerivedInstanceConstruction,
        holder: Option<Transform>,
        source: &Source<'_>,
    ) -> Option<Self> {
        let framed = step
            .plane
            .as_ref()
            .and_then(|plane| Frame::from(plane.placement).plane(&source.read.tolerances))
            .filter(|plane| mirrors(construction, plane))?;
        let confirmed = turns(construction, &framed);
        Some(Self {
            plane: super::pattern_layouts::placed(framed, Some(holder?))?,
            moved: holder != Some(Transform::identity()),
            confirmed,
        })
    }

    /// Whether both planes hold the same points.
    fn agrees(&self, other: &Self) -> bool {
        let [at, to] = [self, other].map(|step| step.plane.origin.get());
        let [normal, turned] = [self, other].map(|step| *step.plane.normal.as_raw());
        let along = Vector3::new(to.x - at.x, to.y - at.y, to.z - at.z).dot(normal);
        let same = Vector3::new(
            turned.x - normal.x,
            turned.y - normal.y,
            turned.z - normal.z,
        );
        let reversed = Vector3::new(
            turned.x + normal.x,
            turned.y + normal.y,
            turned.z + normal.z,
        );
        along.abs() <= EPS_MIRRORED_ORIGIN_MM
            && same.norm().min(reversed.norm()) <= EPS_MIRRORED_AXIS
    }
}

/// The one plane of the steps that give `planes`, and the losses of its
/// assumptions. A plane that the axes confirm and that lies in the component
/// of the feature stands before another one.
fn mirror_plane(planes: Vec<Option<StepPlane>>, source: &mut Source<'_>) -> Option<PlaneValue> {
    let steps = planes.len();
    let mut read = planes.into_iter().flatten().collect::<Vec<_>>();
    let partial = read.len() != steps;
    read.sort_by_key(|step| (step.moved, !step.confirmed));
    let mut read = read.into_iter();
    let best = read.next()?;
    if best.moved {
        source.assume(
            F3dLossCode::FeatureMirrorPlaneFrameAssumed,
            "the frame of the mirror plane is read in the component that contains the mirrored component, and the placement of that component takes it into the component of the feature (DR-4625)",
        );
    } else if !best.confirmed {
        source.assume(
            F3dLossCode::FeatureMirrorPlaneFrameAssumed,
            "the axes of the mirrored component and of its copy do not confirm the mirror plane; its frame is read in the component that contains the mirrored component (DR-4625)",
        );
    }
    if partial || read.any(|step| !best.agrees(&step)) {
        source.assume(
            F3dLossCode::FeatureMirrorPlaneFrameAssumed,
            "the placements of the mirrored components and of their copies do not all give one mirror plane; the plane that one of them gives is stated (DR-4625)",
        );
    }
    Some(best.plane)
}

/// The parts of a step that places one mirror image: its construction, its
/// mirror, the occurrence of its seed, and that of its result.
fn mirrored(
    scope: &DesignParameterScope,
) -> Option<(
    &DesignDerivedInstanceConstruction,
    &DesignComponentMirrorStep,
    &OccurrenceId,
    &OccurrenceId,
)> {
    let construction = scope.derived_instance_construction()?;
    let placed = scope.placed_occurrences.as_ref()?;
    let [result] = placed.occurrences.as_slice() else {
        return None;
    };
    placed.complete().then_some((
        construction,
        construction.component_mirror.as_ref()?,
        placed.mirror_seed.as_ref()?,
        result,
    ))
}

/// The mirror that a component-mirror item states with its steps, or that one
/// step states whose item is no operation of its own: each result is the
/// opposite-hand copy of the seed at the same position. A step whose seed or
/// result is not read gives neither.
fn mirror(source: &mut Source<'_>, source_settings: &NativeOptions) -> Option<FeatureOperation> {
    const SEED: &str = "the mirrored component";
    const PLANE: &str = "the mirror plane";
    let scope = source.scope;
    let steps = source
        .read
        .mirror_item(scope)
        .map_or_else(|| vec![scope], |item| item.mirrors().to_vec());
    let mut seeds = Vec::with_capacity(steps.len());
    let mut results = Vec::with_capacity(steps.len());
    let mut planes = Vec::with_capacity(steps.len());
    let (mut seed_unread, mut result_unread) = (false, false);
    for scope in steps {
        let Some((construction, step, seed_occurrence, result)) =
            mirrored(scope).filter(|(.., result)| source.read.places_occurrence(result))
        else {
            result_unread = true;
            continue;
        };
        let Some((seed, holder)) =
            source
                .read
                .held_component(&step.seed_path, seed_occurrence, source.component)
        else {
            seed_unread = true;
            continue;
        };
        planes.push(StepPlane::read(step, construction, holder, source));
        seeds.push(seed);
        results.push(MirrorResult::new(result.clone()));
    }
    if seed_unread {
        source.unread.push(SEED);
    }
    if seeds.is_empty() {
        return None;
    }
    if result_unread {
        source.unstated(PLACED);
    }
    let stored = scope
        .derived_instance_construction()?
        .component_mirror
        .as_ref()?
        .plane
        .as_ref();
    let resolved = mirror_plane(planes, source);
    if stored.is_some() && resolved.is_none() {
        source.unstated("the position of the mirror plane");
    }
    let pick = stored.map(|plane| {
        let record = plane.selection_record_index;
        plane
            .identity
            .and_then(|identity| {
                source
                    .read
                    .identified_plane(scope, source.component, record, identity)
            })
            .unwrap_or_else(|| {
                let mut pick = named(PickTarget::Native { within: None }, record);
                pick.witness = resolved.as_ref().map(|plane| Witness {
                    point: Some(plane.origin),
                    direction: Some(plane.normal),
                    ..Witness::default()
                });
                pick
            })
    });
    let selection = source.selection(pick.into_iter().collect(), PLANE);
    Some(FeatureOperation::MirrorComponents(Box::new(
        MirrorComponents {
            results,
            source_settings: source_settings.clone(),
            ..MirrorComponents::new(
                source.selection(seeds, SEED),
                Construction::new(
                    vec![input(
                        selection,
                        Some((Subject::Whole, Relation::Coincident)),
                    )],
                    resolved,
                ),
            )
        },
    )))
}

/// Whether `plane` takes the origin of the seed of `construction` to the
/// origin of its result.
fn mirrors(construction: &DesignDerivedInstanceConstruction, plane: &PlaneValue) -> bool {
    let origin =
        |rows: [[f64; 4]; 4]| Vector3::new(rows[0][3], rows[1][3], rows[2][3]).scale(MM_PER_CM);
    let Some(result) = construction.placement_for(construction.primary_reference.target) else {
        return false;
    };
    let seed = origin(construction.context_placement.value());
    let at = plane.origin.get();
    let at = Vector3::new(at.x, at.y, at.z);
    let delta = Vector3::new(seed.x - at.x, seed.y - at.y, seed.z - at.z);
    let r = reflected(delta, plane);
    let reflected = Vector3::new(at.x + r.x, at.y + r.y, at.z + r.z);
    let target = origin(result.value());
    Vector3::new(
        reflected.x - target.x,
        reflected.y - target.y,
        reflected.z - target.z,
    )
    .norm()
        <= EPS_MIRRORED_ORIGIN_MM
}

/// Whether `plane` takes the axes of the seed of `construction` to the axes
/// of its result, whose definition is reversed along its own z axis.
fn turns(construction: &DesignDerivedInstanceConstruction, plane: &PlaneValue) -> bool {
    let Some(result) = construction.placement_for(construction.primary_reference.target) else {
        return false;
    };
    let seed = construction.context_placement.value();
    let result = result.value();
    let axis = |rows: &[[f64; 4]; 4], column: usize| {
        Vector3::new(rows[0][column], rows[1][column], rows[2][column])
    };
    [1.0, 1.0, -1.0]
        .into_iter()
        .enumerate()
        .all(|(column, sign)| {
            let turned = axis(&result, column).scale(sign);
            let r = reflected(axis(&seed, column), plane);
            Vector3::new(r.x - turned.x, r.y - turned.y, r.z - turned.z).norm() <= EPS_MIRRORED_AXIS
        })
}

/// The reflection of the direction `vector` across `plane`.
fn reflected(vector: Vector3, plane: &PlaneValue) -> Vector3 {
    let normal = *plane.normal.as_raw();
    let scaled = normal.scale(2.0 * vector.dot(normal));
    Vector3::new(
        vector.x - scaled.x,
        vector.y - scaled.y,
        vector.z - scaled.z,
    )
}

fn seed_count(scope: &DesignParameterScope) -> usize {
    match scope.payload() {
        DesignScopePayload::RPattern(_)
        | DesignScopePayload::RectangularPattern(_)
        | DesignScopePayload::CPattern(_)
        | DesignScopePayload::CircularPattern(_) => scope
            .component_pattern
            .as_ref()
            .map_or(1, |run| run.seeds.len().max(1)),
        _ => 0,
    }
}

fn seeds_and_copies(scope: &DesignParameterScope) -> (&[OccurrenceId], &[OccurrenceId], usize) {
    let seed_count = seed_count(scope).max(1);
    let (seeds, copies) = scope
        .placed_occurrences
        .as_ref()
        .and_then(|placed| placed.occurrences.split_at_checked(seed_count))
        .unwrap_or((&[], &[]));
    (seeds, copies, seed_count)
}

pub(super) fn instances(
    index: impl Fn(u32) -> Option<InstanceIndex>,
    source: &Source<'_>,
) -> Vec<ComponentInstance> {
    let (_, copies, seed_count) = seeds_and_copies(source.scope);
    (1..)
        .zip(copies.chunks_exact(seed_count))
        .filter(|(_, copies)| {
            copies
                .iter()
                .all(|copy| source.read.places_occurrence(copy))
        })
        .filter_map(|(position, copies)| {
            Some(ComponentInstance {
                occurrences: copies.to_vec(),
                ..ComponentInstance::new(index(position)?)
            })
        })
        .collect()
}

pub(super) fn pattern(
    layout: PatternLayout,
    instances: Vec<ComponentInstance>,
    native_options: NativeOptions,
    source: &mut Source<'_>,
) -> FeatureOperation {
    const SEED: &str = "the seed component";
    let placed = source.scope.placed_occurrences.as_ref();
    let (seeds, _, seed_count) = seeds_and_copies(source.scope);
    let seeds = seeds
        .iter()
        .map(|seed| source.read.component(seed, source.component))
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default();
    let seeds = source.selection(seeds, SEED);
    let stored = match placed {
        Some(placed) => placed.occurrences.len().checked_add(placed.unjoined.len()),
        None => Some(0_usize),
    };
    let min_expected = seed_count.checked_mul(2_usize);
    let actual = instances
        .len()
        .checked_add(1_usize)
        .and_then(|count| count.checked_mul(seed_count));
    let short = match (actual, stored, min_expected) {
        (Some(actual), Some(stored), Some(min_expected)) => actual < stored.max(min_expected),
        (Some(_), None, _) => true,
        (Some(actual), Some(stored), None) => actual < stored,
        (None, _, _) => false,
    };
    if short {
        source.unstated("an instance of the pattern");
    }
    FeatureOperation::ComponentPattern(Box::new(ComponentPattern {
        instances,
        native_options,
        ..ComponentPattern::new(seeds, layout)
    }))
}

#[cfg(test)]
pub(super) mod tests;
