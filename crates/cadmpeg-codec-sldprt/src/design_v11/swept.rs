// SPDX-License-Identifier: Apache-2.0
//! What the readers of the operations read besides the feature, and the
//! check of a profile against its stored loops.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{Planar, SketchEntity};
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget};
use cadmpeg_ir::geometry::Surface;

use super::names::Names;
use super::parameters::Entries;
use super::profile_check::{self, Difference, Unchecked};
use super::read::Read;
use super::sketch::{pick, selection, Stored};
use crate::history::extrude_direction::Evidence;

/// What the readers read besides the feature.
pub(super) struct Context<'a> {
    pub(super) read: &'a Read<'a>,
    /// Whether Keywords describes this lane's configuration.
    pub(super) compare_keywords: bool,
    pub(super) sweep_paths: &'a HashMap<String, crate::design_read::SweepPath>,
    pub(super) entries: &'a Entries<'a>,
    pub(super) names: &'a Names<'a>,
    /// The feature each member's native record became.
    pub(super) features: &'a HashMap<String, FeatureId>,
    /// The position of each feature in the timeline.
    pub(super) order: HashMap<FeatureId, usize>,
    /// Each feature that a record names, with the feature of that record.
    pub(super) named: RefCell<Vec<(FeatureId, FeatureId)>>,
    /// The sketch of each planar sketch feature.
    pub(super) sketch_of: HashMap<FeatureId, SketchId>,
    /// Sketch features that repeat a unique earlier sketch.
    pub(super) sketch_aliases: HashMap<FeatureId, FeatureId>,
    /// Spatial sketches and their restated entities.
    pub(super) spatial: &'a [super::sketch::spatial::Restated],
    /// The profile that each swept feature's decoded node names.
    pub(super) stated_profiles: HashMap<String, crate::design_read::nodes::Profile>,
    /// The entities of those sketches.
    pub(super) entities: &'a [SketchEntity<Planar>],
    /// Each curve left out for a curve it repeats, with that curve.
    pub(super) merged: &'a [(SketchEntity<Planar>, SketchEntityId)],
    /// The point records that are no position of a hole, each with its
    /// helper kind ([`crate::design_read::sketches::Helper::no_position`]).
    pub(super) helper_points: &'a HashMap<SketchEntityId, crate::design_read::sketches::Helper>,
    /// The helper curves that no profile of a feature takes.
    pub(super) helper_curves: &'a HashSet<SketchEntityId>,
    /// What the decoder read of those sketches besides their records.
    pub(super) stored: &'a HashMap<SketchId, Stored>,
    pub(super) surfaces: &'a [Surface],
    /// The faces of the stored solid.
    pub(super) faces: &'a [cadmpeg_ir::topology::Face],
    /// The last feature of the timeline that makes or changes a body: the
    /// stored solid is its result.
    pub(super) last_body: Option<FeatureId>,
    /// What the solid says of an extrude's travel.
    pub(super) solid: Evidence<'a>,
    pub(super) outside_profile: &'a HashSet<SketchEntityId>,
    /// The profile of each sketch, for a solid and for a sheet.
    pub(super) profiles: RefCell<HashMap<(SketchId, bool), Profiled>>,
}

impl Context<'_> {
    /// Records that the record of `other` names `feature`.
    pub(super) fn name(&self, feature: &FeatureId, other: &FeatureId) {
        let named = (feature.clone(), other.clone());
        self.named.borrow_mut().push(named);
    }

    /// Whether `feature`, which the record of `other` names, precedes it in
    /// the timeline. A feature with no place there precedes none.
    pub(super) fn precedes(&self, feature: &FeatureId, other: &FeatureId) -> bool {
        self.name(feature, other);
        matches!(
            (self.order.get(feature), self.order.get(other)),
            (Some(at), Some(other)) if at < other
        )
    }

    /// The points of `sketch` that are positions of a hole, each with its
    /// place in the sketch: no construction points and no helper points.
    pub(super) fn position_points<'e>(
        &'e self,
        sketch: &'e SketchId,
    ) -> impl Iterator<Item = (&'e SketchEntity<Planar>, [f64; 2])> {
        super::sketch::drawn_points(self.entities, sketch)
            .filter(|(entity, _)| !self.helper_points.contains_key(&entity.id))
    }

    /// The one 3D sketch of the feature of the record `position`, where that
    /// feature precedes `hole`.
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

/// Whether `feature` is an unsuppressed feature that makes or changes a body:
/// no reference geometry, cosmetic thread, sketch picture or timeline
/// marker. A modeled thread changes the body.
pub(super) fn changes_body(feature: &Feature, read: &Read<'_>) -> bool {
    let class = read
        .record(feature)
        .and_then(|record| record.input_class.as_deref());
    (class == Some(MODELED_THREAD_CLASS) || operation_changes_body(&feature.definition.operation))
        && !suppressed(feature)
        && class != Some("moSketchBitmap_c")
}

/// The class of a thread that the body holds as helical geometry. Its
/// operation is still unresolved when the readers ask which features before a
/// feature change the body.
const MODELED_THREAD_CLASS: &str = "moSweepThread_c";

/// Whether an operation of the kind of `operation` can change a body.
fn operation_changes_body(operation: &FeatureOperation) -> bool {
    !match operation {
        FeatureOperation::Unresolved { family, .. } => matches!(
            family,
            OperationFamily::Curve
                | OperationFamily::Datum
                | OperationFamily::Sketch
                | OperationFamily::SpatialSketch
                | OperationFamily::Thread
        ),
        FeatureOperation::Curve(_)
        | FeatureOperation::Datum(_)
        | FeatureOperation::Sketch(_)
        | FeatureOperation::SpatialSketch(_)
        | FeatureOperation::Native {
            marker: Some(_), ..
        } => true,
        FeatureOperation::Thread(thread) => {
            !matches!(thread.spec.modeled, Some(Dimension::Literal(true)))
        }
        _ => false,
    }
}

pub(super) fn suppressed(feature: &Feature) -> bool {
    matches!(feature.suppressed, Some(Dimension::Literal(true)))
}

type Profiled = Result<Profile, &'static str>;

#[derive(Clone)]
pub(super) struct Profile {
    pub(super) picks: OrderedSelection,
    pub(super) differences: Result<Vec<Difference>, Unchecked>,
}

/// The pick of the profile `sketch` of a solid or a sheet, and what the check
/// of it finds.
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
                    pick(PickTarget::SketchRegion {
                        sketch: sketch.clone(),
                        region,
                    })
                })
                .collect(),
            Ok(Vec::new()),
        ),
        other => (
            vec![pick(PickTarget::Sketch(sketch.clone()))],
            other.map(|(differences, _)| differences),
        ),
    };
    Ok(Profile {
        picks: selection(picks)?,
        differences,
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::dressup::{Thread, ThreadSpec};
    use cadmpeg_ir::design::options::NativeOptions;
    use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};

    use super::operation_changes_body;

    fn thread(modeled: Option<bool>) -> FeatureOperation {
        FeatureOperation::Thread(Box::new(Thread {
            face: Selection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            },
            start: None,
            spec: ThreadSpec {
                standard: None,
                major_diameter: None,
                minor_diameter: None,
                pitch_diameter: None,
                pitch: None,
                hand: None,
                length: None,
                modeled: modeled.map(Dimension::Literal),
            },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }))
    }

    #[test]
    fn a_modeled_thread_changes_the_body_and_a_cosmetic_thread_does_not() {
        assert!(operation_changes_body(&thread(Some(true))));
        assert!(!operation_changes_body(&thread(Some(false))));
        assert!(!operation_changes_body(&thread(None)));
    }
}
