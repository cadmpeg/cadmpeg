// SPDX-License-Identifier: Apache-2.0
//! What the readers of the operations read besides the feature, and the
//! check of a profile against its stored loops.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crate::brep::attrib::NativeIdentity;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{Planar, PlanarCurve, SketchEntity};
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, PickTarget, Picked, SketchRegion};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::ids::{FaceId, SurfaceId};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::topology::Face;

use super::names::Names;
use super::parameters::Entries;
use super::profile_check::contours::{chosen_curves, chosen_regions, open, NamedRegion};
use super::profile_check::{self, Difference, Unchecked};
use super::read::Read;
use super::sketch::{selection, Stored};
use crate::design_read::relations::ArrayKind;
use crate::history::extrude_direction::Evidence;

pub(super) struct Context<'a> {
    pub(super) read: &'a Read<'a>,
    pub(super) compare_keywords: bool,
    pub(super) sweep_paths: &'a HashMap<String, crate::design_read::SweepPath>,
    pub(super) entries: &'a Entries<'a>,
    pub(super) names: &'a Names<'a>,
    pub(super) features: &'a HashMap<String, FeatureId>,
    pub(super) order: HashMap<FeatureId, usize>,
    pub(super) named: RefCell<Vec<(FeatureId, FeatureId)>>,
    pub(super) sketch_of: HashMap<FeatureId, SketchId>,
    pub(super) sketch_aliases: HashMap<FeatureId, FeatureId>,
    /// The feature of the timeline that draws in one configuration the sketch of an owner outside
    /// the timeline.
    pub(super) drawn_by: HashMap<FeatureId, FeatureId>,
    pub(super) spatial: &'a [super::sketch::spatial::Restated],
    pub(super) stated_profiles: HashMap<String, crate::design_read::nodes::Profile>,
    pub(super) entities: &'a [SketchEntity<Planar>],
    /// The ends of each planar curve that states none, as evaluated.
    pub(super) evaluated_ends: &'a HashMap<SketchEntityId, [FinitePoint2; 2]>,
    pub(super) merged: &'a [(SketchEntity<Planar>, SketchEntityId)],
    pub(super) helper_points: &'a HashMap<SketchEntityId, crate::design_read::sketches::Helper>,
    /// Each point that a record of a planar sketch states, with its helper kind.
    pub(super) point_records:
        &'a HashMap<SketchEntityId, Option<crate::design_read::sketches::Helper>>,
    /// The curves that are pieces of the carrier of another curve of their sketch.
    pub(super) pieces: HashSet<SketchEntityId>,
    pub(super) helper_curves: &'a HashSet<SketchEntityId>,
    /// The entities that their sketch deleted.
    pub(super) deleted: &'a HashSet<SketchEntityId>,
    /// The entity of the record that each handle of a sketch selects.
    pub(super) slots: &'a HashMap<(SketchId, ArrayKind, u16), SketchEntityId>,
    pub(super) stored: &'a HashMap<SketchId, Stored>,
    /// The frame of each planar sketch in the model.
    pub(super) frames: HashMap<SketchId, FrameValue>,
    pub(super) surfaces: &'a [Surface],
    pub(super) faces: &'a [Face],
    pub(super) last_body: Option<FeatureId>,
    /// The features that did not run: the suppressed ones, and those after the rollback position.
    pub(super) idle: HashSet<FeatureId>,
    pub(super) solid: Evidence<'a>,
    pub(super) outside_profile: &'a HashSet<SketchEntityId>,
    pub(super) profiles: RefCell<HashMap<ProfileKey, Profiled>>,
    pub(super) face_by_id: HashMap<&'a FaceId, &'a Face>,
    pub(super) surface_by_id: HashMap<&'a SurfaceId, &'a Surface>,
    pub(super) identities_by_producer: HashMap<u32, Vec<&'a NativeIdentity<FaceId>>>,
}

impl<'a> Context<'a> {
    /// The feature of `features` whose object holds the sketch of `owner`.
    pub(super) fn sketch_feature<'f>(
        &self,
        features: &'f [Feature],
        owner: &FeatureId,
    ) -> Option<&'f Feature> {
        let owner = self.drawn_by.get(owner).unwrap_or(owner);
        features.iter().find(|feature| &feature.id == owner)
    }

    /// The state in which a sketch of `owner` picks what lies outside it: a feature of the timeline
    /// has an input state, and another has none.
    pub(super) fn sketch_anchor(&self, owner: &FeatureId) -> Anchor {
        if self.drawn_by.contains_key(owner) {
            Anchor::Current
        } else {
            Anchor::Input
        }
    }

    pub(super) fn face(&self, face: &FaceId) -> Option<&'a Face> {
        self.face_by_id.get(face).copied()
    }

    pub(super) fn surface(&self, face: &Face) -> Option<&'a Surface> {
        self.surface_by_id.get(&face.surface).copied()
    }

    pub(super) fn surface_of(&self, face: &FaceId) -> Option<&'a Surface> {
        self.surface(self.face(face)?)
    }

    pub(super) fn identities_of_producer(&self, producer: u32) -> &[&'a NativeIdentity<FaceId>] {
        self.identities_by_producer
            .get(&producer)
            .map_or(&[], Vec::as_slice)
    }

    /// The NURBS faces that the feature with the number `source` made.
    pub(super) fn nurbs_of(&self, source: u32) -> impl Iterator<Item = &'a NurbsSurface> + '_ {
        self.identities_of_producer(source)
            .iter()
            .filter_map(
                |identity| match self.surface_of(&identity.target)?.geometry.solved()? {
                    SolvedSurfaceGeometry::Nurbs(nurbs) => Some(nurbs),
                    _ => None,
                },
            )
    }

    pub(super) fn name(&self, feature: &FeatureId, other: &FeatureId) {
        let named = (feature.clone(), other.clone());
        self.named.borrow_mut().push(named);
    }

    /// Whether `read` holds. The features that it names order the timeline only where it does: a
    /// reading that the decoder drops states no operand.
    pub(super) fn holds_named(&self, read: impl FnOnce() -> bool) -> bool {
        let before = self.named.borrow().len();
        let held = read();
        if !held {
            self.named.borrow_mut().truncate(before);
        }
        held
    }

    pub(super) fn precedes(&self, feature: &FeatureId, other: &FeatureId) -> bool {
        self.name(feature, other);
        matches!(
            (self.order.get(feature), self.order.get(other)),
            (Some(at), Some(other)) if at < other
        )
    }

    pub(super) fn position_points<'e>(
        &'e self,
        sketch: &'e SketchId,
    ) -> impl Iterator<Item = (&'e SketchEntity<Planar>, [f64; 2])> {
        super::sketch::drawn_points(self.entities, sketch)
            .filter(|(entity, _)| !self.helper_points.contains_key(&entity.id))
    }

    pub(super) fn position_sketch(
        &self,
        position: &str,
        hole: &FeatureId,
    ) -> Option<&super::sketch::spatial::Restated> {
        let feature = self.features.get(position)?;
        if !self.precedes(feature, hole) {
            return None;
        }
        crate::sole::sole(
            self.spatial
                .iter()
                .filter(|sketch| &sketch.sketch.owner == feature),
        )
    }
}

pub(super) fn changes_body(feature: &Feature, read: &Read<'_>) -> bool {
    let class = read
        .record(feature)
        .and_then(|record| record.input_class.as_deref());
    (class == Some(MODELED_THREAD_CLASS) || operation_changes_body(&feature.definition.operation))
        && !feature.is_suppressed()
        && class.is_none_or(|class| !BODILESS_CLASSES.contains(&class))
}

pub(super) const MODELED_THREAD_CLASS: &str = "moSweepThread_c";

/// A sketch picture, a cosmetic weld bead, and the folders of the beads.
const BODILESS_CLASSES: [&str; 4] = [
    "moSketchBitmap_c",
    "moCosmeticWeldBead_c",
    "moCosmeticWeldCutList_c",
    "moCosmeticWeldSubFolder_c",
];

/// Whether an operation of the kind of `operation` can change a body: one
/// that can change a state (§5.4) and is no curve, no thread that the body
/// does not hold, and no timeline marker.
fn operation_changes_body(operation: &FeatureOperation) -> bool {
    match operation {
        FeatureOperation::Curve(_)
        | FeatureOperation::Native {
            marker: Some(_), ..
        }
        | FeatureOperation::Unresolved {
            family: OperationFamily::Curve | OperationFamily::Thread,
            ..
        } => false,
        FeatureOperation::Thread(thread) => {
            matches!(thread.spec.modeled, Some(Dimension::Literal(true)))
        }
        _ => !operation.cannot_change_state(),
    }
}

/// A sketch, the profile feature through which a feature takes it, and whether it makes a solid.
type ProfileKey = (SketchId, Option<String>, bool);

type Profiled = Result<Profile, &'static str>;

/// How the contours of a profile feature match its sketch.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Contours {
    /// The feature states none, or each names a region.
    Matched,
    /// The feature takes the regions of some; the others name curves that the sketch lacks.
    PassedOver,
    /// The feature takes the whole sketch in their place.
    Unmatched,
}

#[derive(Clone)]
pub(super) struct Profile {
    pub(super) picks: OrderedSelection,
    pub(super) differences: Result<Vec<Difference>, Unchecked>,
    pub(super) contours: Contours,
}

/// The profile that a feature takes of `sketch` through the profile feature `record`.
pub(super) fn profile(
    sketch: &SketchId,
    record: Option<&str>,
    context: &Context<'_>,
    solid: bool,
) -> Profiled {
    let mut profiles = context.profiles.borrow_mut();
    profiles
        .entry((sketch.clone(), record.map(str::to_owned), solid))
        .or_insert_with(|| check(sketch, record, context, solid))
        .clone()
}

/// What a profile feature takes of its sketch.
enum Taken {
    /// The regions, or none for the whole sketch, with whether a contour is passed over.
    Regions(Option<Vec<SketchRegion>>, bool),
    /// Curves, where the feature makes a sheet or a thin wall, in the order of the chains, or none
    /// for the whole sketch, with whether a contour is passed over.
    Curves(Option<Vec<SketchEntityId>>, bool),
    /// Contours that match no region of the sketch.
    Unmatched,
}

/// What the profile feature `record` takes of `sketch`. None where it states no selection.
fn taken_regions(
    sketch: &SketchId,
    record: &str,
    context: &Context<'_>,
    (curves, solid): (&HashMap<&SketchEntityId, &PlanarCurve>, bool),
) -> Option<Taken> {
    let record = context.read.record_of_id(record)?;
    let feature = context.features.get(&record.id)?;
    let base = match context.sketch_aliases.get(feature) {
        Some(owner) => {
            let (base, _) = context.features.iter().find(|(_, id)| *id == owner)?;
            context.read.record_of_id(base)?
        }
        None => record,
    };
    let (parts, records) = context.read.taken_parts(record, base)?;
    let merged = context.merged.iter().map(|(entity, into)| (entity, into));
    let stated = context.entities.iter().map(|entity| (entity, &entity.id));
    let stated = stated
        .chain(merged)
        .filter(|(entity, _)| &entity.sketch == sketch);
    let stated = stated.filter_map(|(entity, id)| Some((entity.native_ref.as_ref()?.as_str(), id)));
    let stated = stated.collect::<HashMap<_, _>>();
    let mut entities = HashMap::<u32, HashSet<&SketchEntityId>>::new();
    for (identifier, record) in records {
        let entity = stated
            .get(record)
            .filter(|entity| curves.contains_key(**entity));
        entities.entry(identifier).or_default().extend(entity);
    }
    let entity = |identifier: &u32| {
        let entity = entities.get(identifier)?.iter().copied();
        crate::sole::sole(entity).cloned()
    };
    let frame = context.stored.get(sketch).and_then(|stored| stored.frame);
    let regions = parts.regions.iter().map(|region| {
        let curves = region.curves.iter().map(|curve| {
            let beside = curve.beside.each_ref();
            let beside = beside.map(|end| end.as_ref().and_then(entity));
            Some((entity(&curve.curve)?, beside))
        });
        NamedRegion {
            curves: curves.collect(),
            around: region.around.zip(frame),
        }
    });
    let chains = parts.chains.iter().map(|chain| {
        let curves = chain.iter().map(entity);
        curves.collect::<Option<Vec<_>>>()
    });
    let regions = regions.collect::<Vec<_>>();
    // A chain that names a curve which the sketch does not hold takes nothing.
    let (chains, lost) = chains.partition::<Vec<_>, _>(Option::is_some);
    let chains = chains.into_iter().flatten().collect::<Vec<_>>();
    let passed_over = |contour: bool| contour || !lost.is_empty();
    let named = parts.chosen || !regions.is_empty() || !parts.chains.is_empty();
    let unmatched = || named.then_some(Taken::Unmatched);
    // A solid cut along an open chain takes the curves of the chain: it closes no region.
    let along = regions.is_empty() && open(sketch, &chains, curves);
    if !solid || along {
        return match chosen_curves(sketch, &regions, &chains, curves) {
            Some(chosen) => Some(Taken::Curves(
                (!chosen.whole).then_some(chosen.curves),
                passed_over(chosen.passed_over),
            )),
            None => unmatched(),
        };
    }
    match chosen_regions(sketch, &regions, &chains, curves) {
        Some(chosen) => Some(Taken::Regions(
            (!chosen.whole).then_some(chosen.regions),
            passed_over(chosen.passed_over),
        )),
        None => unmatched(),
    }
}

fn region_targets(sketch: &SketchId, regions: Vec<SketchRegion>) -> Vec<PickTarget> {
    let regions = regions.into_iter().map(|region| PickTarget::SketchRegion {
        sketch: sketch.clone(),
        region,
    });
    regions.collect()
}

fn check(sketch: &SketchId, record: Option<&str>, context: &Context<'_>, solid: bool) -> Profiled {
    let stored = context.stored.get(sketch);
    let loops = stored.map_or(&[][..], |stored| &stored.loops[..]);
    let mut contours = Contours::Matched;
    let inspection = (|| {
        let mut curves = profile_check::curves(sketch, context.entities)?;
        curves
            .retain(|id, _| !context.helper_curves.contains(*id) && !context.deleted.contains(*id));
        let taken =
            record.and_then(|record| taken_regions(sketch, record, context, (&curves, solid)));
        match taken {
            Some(Taken::Regions(regions, passed_over)) => {
                if passed_over {
                    contours = Contours::PassedOver;
                }
                let targets = regions.map(|regions| region_targets(sketch, regions));
                return Ok((Vec::new(), targets));
            }
            Some(Taken::Curves(curves, passed_over)) => {
                if passed_over {
                    contours = Contours::PassedOver;
                }
                let targets = curves.map(|curves| curves.into_iter().map(PickTarget::SketchEntity));
                return Ok((Vec::new(), targets.map(Iterator::collect)));
            }
            Some(Taken::Unmatched) => contours = Contours::Unmatched,
            None => {}
        }
        let differences = profile_check::check(sketch, loops, &curves)?;
        if solid && differences == [Difference::InternalEdge] {
            let regions = profile_check::stored_regions(sketch, loops, &curves);
            let targets = regions.map(|regions| region_targets(sketch, regions));
            return Ok((differences, targets));
        }
        if differences.is_empty() || context.outside_profile.is_empty() {
            return Ok((differences, None));
        }
        let count = curves.len();
        curves.retain(|id, _| !context.outside_profile.contains(id));
        if curves.len() == count
            || !profile_check::check(sketch, loops, &curves).is_ok_and(|after| after.is_empty())
        {
            return Ok((differences, None));
        }
        if !solid {
            let entities = context.entities.iter().map(|entity| &entity.id);
            let taken = entities.filter(|id| curves.contains_key(*id));
            let targets = taken.cloned().map(PickTarget::SketchEntity);
            return Ok((differences, Some(targets.collect())));
        }
        let regions = profile_check::stored_regions(sketch, loops, &curves);
        Ok((
            differences,
            regions.map(|regions| region_targets(sketch, regions)),
        ))
    })();
    let (picks, differences) = match inspection {
        Ok((_, Some(targets))) => (
            targets.into_iter().map(Picked::new).collect(),
            Ok(Vec::new()),
        ),
        other => (
            vec![Picked::new(PickTarget::Sketch(sketch.clone()))],
            other.map(|(differences, _)| differences),
        ),
    };
    Ok(Profile {
        picks: selection(picks)?,
        differences,
        contours,
    })
}
