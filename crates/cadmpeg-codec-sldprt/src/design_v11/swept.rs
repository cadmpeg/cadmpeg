// SPDX-License-Identifier: Apache-2.0
//! What the readers of the operations read besides the feature, and the
//! check of a profile against its stored loops.

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{Planar, SketchEntity};
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget, Picked};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::ids::{FaceId, SurfaceId};
use cadmpeg_ir::native::NativeIdentity;
use cadmpeg_ir::topology::Face;

use super::names::Names;
use super::parameters::Entries;
use super::profile_check::{self, Difference, Unchecked};
use super::read::Read;
use super::sketch::{selection, Stored};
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
    pub(super) spatial: &'a [super::sketch::spatial::Restated],
    pub(super) stated_profiles: HashMap<String, crate::design_read::nodes::Profile>,
    pub(super) entities: &'a [SketchEntity<Planar>],
    pub(super) merged: &'a [(SketchEntity<Planar>, SketchEntityId)],
    pub(super) helper_points: &'a HashMap<SketchEntityId, crate::design_read::sketches::Helper>,
    /// Each point that a record of a planar sketch states, with its helper kind.
    pub(super) point_records:
        &'a HashMap<SketchEntityId, Option<crate::design_read::sketches::Helper>>,
    pub(super) helper_curves: &'a HashSet<SketchEntityId>,
    pub(super) stored: &'a HashMap<SketchId, Stored>,
    pub(super) surfaces: &'a [Surface],
    pub(super) faces: &'a [Face],
    pub(super) last_body: Option<FeatureId>,
    /// The features that did not run: the suppressed ones, and those after the rollback position.
    pub(super) idle: HashSet<FeatureId>,
    pub(super) solid: Evidence<'a>,
    pub(super) outside_profile: &'a HashSet<SketchEntityId>,
    pub(super) profiles: RefCell<HashMap<(SketchId, bool), Profiled>>,
    pub(super) face_by_id: OnceCell<HashMap<&'a FaceId, &'a Face>>,
    pub(super) surface_by_id: OnceCell<HashMap<&'a SurfaceId, &'a Surface>>,
    pub(super) identities_by_producer: OnceCell<HashMap<u32, Vec<&'a NativeIdentity<FaceId>>>>,
}

impl<'a> Context<'a> {
    pub(super) fn face(&self, face: &FaceId) -> Option<&'a Face> {
        let map = self
            .face_by_id
            .get_or_init(|| self.faces.iter().map(|row| (&row.id, row)).collect());
        map.get(face).copied()
    }

    pub(super) fn surface(&self, face: &Face) -> Option<&'a Surface> {
        let map = self
            .surface_by_id
            .get_or_init(|| self.surfaces.iter().map(|row| (&row.id, row)).collect());
        map.get(&face.surface).copied()
    }

    pub(super) fn surface_of(&self, face: &FaceId) -> Option<&'a Surface> {
        self.surface(self.face(face)?)
    }

    pub(super) fn identities_of_producer(&self, producer: u32) -> &[&'a NativeIdentity<FaceId>] {
        let map = self.identities_by_producer.get_or_init(|| {
            let mut by_producer = HashMap::<u32, Vec<&'a NativeIdentity<FaceId>>>::new();
            for identity in self.names.identities() {
                if let Some(&producer) = identity.values.get(1) {
                    by_producer.entry(producer).or_default().push(identity);
                }
            }
            by_producer
        });
        map.get(&producer).map_or(&[], Vec::as_slice)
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
        && class != Some("moSketchBitmap_c")
}

const MODELED_THREAD_CLASS: &str = "moSweepThread_c";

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

type Profiled = Result<Profile, &'static str>;

#[derive(Clone)]
pub(super) struct Profile {
    pub(super) picks: OrderedSelection,
    pub(super) differences: Result<Vec<Difference>, Unchecked>,
}

pub(super) fn profile(sketch: &SketchId, context: &Context<'_>, solid: bool) -> Profiled {
    let mut profiles = context.profiles.borrow_mut();
    profiles
        .entry((sketch.clone(), solid))
        .or_insert_with(|| check(sketch, context, solid))
        .clone()
}

fn check(sketch: &SketchId, context: &Context<'_>, solid: bool) -> Profiled {
    let stored = context.stored.get(sketch);
    let loops = stored.map_or(&[][..], |stored| &stored.loops[..]);
    let inspection = (|| {
        let mut curves = profile_check::curves(sketch, context.entities)?;
        curves.retain(|id, _| !context.helper_curves.contains(*id));
        let differences = profile_check::check(sketch, loops, &curves)?;
        if !solid || differences.is_empty() || context.outside_profile.is_empty() {
            return Ok((differences, None));
        }
        let count = curves.len();
        curves.retain(|id, _| !context.outside_profile.contains(id));
        if curves.len() == count
            || !profile_check::check(sketch, loops, &curves).is_ok_and(|after| after.is_empty())
        {
            return Ok((differences, None));
        }
        Ok((
            differences,
            profile_check::stored_regions(sketch, loops, &curves),
        ))
    })();
    let (picks, differences) = match inspection {
        Ok((_, Some(regions))) => (
            regions
                .into_iter()
                .map(|region| {
                    Picked::new(PickTarget::SketchRegion {
                        sketch: sketch.clone(),
                        region,
                    })
                })
                .collect(),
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
    })
}
