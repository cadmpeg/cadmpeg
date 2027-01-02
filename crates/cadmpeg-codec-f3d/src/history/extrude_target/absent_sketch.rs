// SPDX-License-Identifier: Apache-2.0
//! Read the profile of an Extrude whose Sketch or whose faces the design does
//! not hold
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).
//!
//! The end face of a blind extrusion repeats its profile. The stored rings of
//! the selection name lost curves, but they give the number of the regions and
//! of their loops. Two selections with equal rings of one Sketch take one
//! region. A Cut through the body shows its profile at the face that it enters,
//! and a drafted extrusion shows it where its walls leave the body.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::scope_histories::ScopeHistories;
use std::collections::BTreeSet;
use std::f64::consts::TAU;
use std::sync::Arc;

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FinitePoint2, FiniteReal, UnitVector3};

use super::changed_faces;
use crate::design::decode::operands::sketch_profiles::SketchlessProfile;
use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::extrusions::Extrusion;
use crate::design::profile_select::cap_regions::outline::{
    face_beside, outline, plane, wall_runs_along, within, OutlineEdge,
};
use crate::design::profile_select::cap_regions::HistoricalTopologyIndex;
use crate::design::sketches::SketchFrame;
use crate::history::face_selections::extrude_selection_state;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, AsmHistory};
use cadmpeg_f3d_native::records::feature::extrude::cap_profile::{
    DesignExtrudeCapCurve, DesignExtrudeCapProfile, DesignExtrudeCapRegion,
};
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeOperation, DesignExtrudePrologue,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignParameterScope, DesignScopePayload, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileRegionGroup;

mod bounded_end;
pub(crate) mod component_turn;
mod feet;
mod floors;
mod growth;
mod mouths;
mod moved;

const EPS_NORMAL: f64 = 1.0e-9;
const EPS_FULL_TURN: f64 = 1.0e-9;

pub(crate) struct Inputs<'a> {
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) scope_histories: &'a ScopeHistories,
    pub(crate) linear_tolerance: f64,
    pub(crate) angular_tolerance: f64,
}

/// The profile of one Extrude and how it is read.
pub(crate) struct CapProfile {
    scope_id: String,
    feature: FeatureId,
    profile: DesignExtrudeCapProfile,
    source: Source,
    /// The asset GUID of the selection, when it is not the one of the Design.
    foreign_asset: Option<String>,
    /// The stored kind of the ring entries, when it is read by assumption.
    assumed_kind: Option<u32>,
    /// Whether the selection names faces that the design lost.
    from_cache: bool,
}

#[derive(Clone)]
enum Source {
    EndFaces {
        met: bool,
    },
    SameRings(FeatureId),
    /// The profile of another Extrude whose selection stores the same pieces of
    /// the same curves, for an Extrude that changes no face.
    SamePieces {
        twin: FeatureId,
        is_turned: bool,
    },
    /// The holes that a Cut makes in the face that it enters.
    Mouths,
    /// The loops in which drafted walls meet the body in the start plane.
    Feet,
    /// The end face of a Join, which the body can bound.
    BoundedEnd,
    /// The floor of a Cut, which can leave the body at a side.
    Floors {
        is_turned: bool,
    },
    /// The face that the step moves as a whole.
    Moved {
        is_turned: bool,
        /// The signed distance of the moved face from the profile plane, where
        /// the Extrude stores no distance.
        target: Option<FiniteReal>,
    },
}

/// One region: its outer loop, then its holes.
type Region = Vec<Vec<PlanarSegment>>;

/// The faces around one loop, and its edges.
type InnerLoop = (BTreeSet<i64>, Vec<OutlineEdge>);

#[derive(Clone)]
struct Shown {
    frame: SketchFrame,
    regions: Vec<Region>,
    /// Whether material that the body had before bounds a region.
    met: bool,
}

struct Step {
    history: usize,
    /// The place of the state after the step in the history.
    state: usize,
    before: Arc<AsmHistoricalTopology>,
    after: Arc<AsmHistoricalTopology>,
    changed: Vec<i64>,
}

/// One end of an extrusion. The signs are along the profile normal.
struct End {
    /// The sign of the outward normal of the faces at the end.
    outward: f64,
    /// The sign of the direction that leaves the extrusion.
    beyond: f64,
    /// The signed distance of the end from the profile plane.
    from_profile: f64,
}

pub(crate) fn read(
    extrusions: &[Extrusion<'_>],
    selections: &[SketchlessProfile],
    inputs: &Inputs<'_>,
) -> Vec<CapProfile> {
    let steps = selections
        .iter()
        .filter_map(|selection| {
            let extrusion = extrusions
                .iter()
                .find(|extrusion| extrusion.scope.id == selection.scope_id)?;
            // The states have the frame of the component that the Extrude works in.
            let turns = extrusion
                .profile_places
                .as_ref()
                .is_some_and(|places| component_turn::is_turned(places, selection.normal));
            if turns {
                return None;
            }
            Some((selection, extrusion, inputs.step(extrusion.scope)?))
        })
        .collect::<Vec<_>>();
    let own = steps
        .iter()
        .map(|(selection, extrusion, step)| {
            if selection.is_turned {
                return None;
            }
            inputs.end_faces(selection, extrusion, step)
        })
        .collect::<Vec<_>>();
    let mut found = Vec::new();
    let mut read = Vec::new();
    for (at, (selection, extrusion, step)) in steps.iter().enumerate() {
        let shown = match &own[at] {
            Some(shown) => Some((shown.clone(), Source::EndFaces { met: shown.met })),
            None if selection.is_turned => None,
            None => {
                let twins = steps
                    .iter()
                    .zip(&own)
                    .filter(|((other, _, held), _)| {
                        held.history == step.history && same_pick(selection, other)
                    })
                    .filter_map(|((_, twin, _), shown)| Some((*twin, shown.as_ref()?)))
                    .collect::<Vec<_>>();
                inputs
                    .shared(&twins)
                    .filter(|(_, shown)| inputs.ends_on_a_face(extrusion, step, shown))
                    .map(|(twin, shown)| (shown.clone(), Source::SameRings(twin.feature.clone())))
                    .or_else(|| {
                        let shown = inputs.mouths(selection, extrusion, step)?;
                        Some((shown, Source::Mouths))
                    })
                    .or_else(|| {
                        let shown = inputs.feet(selection, extrusion, step)?;
                        Some((shown, Source::Feet))
                    })
            }
        };
        let is_turned = selection.is_turned;
        let shown = shown
            .or_else(|| {
                let shown = inputs.floors(selection, extrusion, step)?;
                Some((shown, Source::Floors { is_turned }))
            })
            .or_else(|| {
                let shown = inputs.bounded_end(selection, extrusion, step)?;
                Some((shown, Source::BoundedEnd))
            })
            .or_else(|| {
                let moved = inputs.moved(selection, extrusion, step)?;
                let target = match signed_length(extrusion) {
                    Some(_) => None,
                    None => Some(FiniteReal::new(moved.end)?),
                };
                Some((moved.shown, Source::Moved { is_turned, target }))
            });
        if let Some((shown, source)) = &shown {
            found.extend(CapProfile::new(selection, extrusion, shown, source.clone()));
        }
        read.push(shown);
    }
    for (at, (selection, extrusion, step)) in steps.iter().enumerate() {
        if read[at].is_some() || !step.keeps_every_face() {
            continue;
        }
        let twins = steps
            .iter()
            .zip(&read)
            .filter(|((other, _, held), _)| {
                held.history == step.history
                    && other.is_turned == selection.is_turned
                    && same_pieces(selection, other)
            })
            .filter_map(|((_, twin, _), read)| {
                let (shown, source) = read.as_ref()?;
                source.has_the_profile_plane().then_some((*twin, shown))
            })
            .collect::<Vec<_>>();
        let twin = inputs
            .shared(&twins)
            .filter(|(_, shown)| inputs.ends_on_a_face(extrusion, step, shown));
        if let Some((twin, shown)) = twin {
            let source = Source::SamePieces {
                twin: twin.feature.clone(),
                is_turned: selection.is_turned,
            };
            found.extend(CapProfile::new(selection, extrusion, shown, source));
        }
    }
    found
}

pub(crate) fn state(scopes: &mut [DesignParameterScope], profiles: Vec<CapProfile>) {
    for read in profiles {
        let Some(scope) = scopes.iter_mut().find(|scope| scope.id == read.scope_id) else {
            continue;
        };
        if let DesignScopePayloadMut::Extrude(Some(extrude)) = scope.payload_mut() {
            extrude.extrude_cap_profile = Some(read.profile);
        }
    }
}

impl Source {
    /// Whether the step shows the plane of the profile itself. A target gives no
    /// distance to compare it with.
    fn has_the_profile_plane(&self) -> bool {
        matches!(
            self,
            Self::EndFaces { .. } | Self::Moved { target: None, .. }
        )
    }
}

impl Step {
    fn keeps_every_face(&self) -> bool {
        self.changed.is_empty()
            && self
                .before
                .faces
                .iter()
                .all(|face| self.after.faces.contains(face))
    }
}

impl CapProfile {
    fn new(
        selection: &SketchlessProfile,
        extrusion: &Extrusion<'_>,
        shown: &Shown,
        source: Source,
    ) -> Option<Self> {
        Some(Self {
            scope_id: extrusion.scope.id.clone(),
            feature: extrusion.feature.clone(),
            profile: record(shown)?,
            source,
            foreign_asset: selection.is_foreign.then(|| selection.asset_guid.clone()),
            assumed_kind: selection.assumed_kind(),
            from_cache: selection.cached_faces.is_some(),
        })
    }

    pub(crate) fn is_of(&self, scope: &DesignParameterScope) -> bool {
        self.scope_id == scope.id
    }

    /// The signed distance from the profile plane to the face that an Extrude
    /// to a target moves, along the profile normal.
    pub(crate) fn moved_end(&self) -> Option<FiniteReal> {
        match self.source {
            Source::Moved { target, .. } => target,
            _ => None,
        }
    }

    /// Whether `loss` says that the profile stays native, because its Sketch
    /// is absent.
    pub(crate) fn settles(&self, loss: &LossNote) -> bool {
        [
            F3dLossCode::FeatureExtrudeProfileSketchAbsent,
            F3dLossCode::FeatureProfileRegionUnresolved,
        ]
        .iter()
        .any(|code| loss.code == code.kind())
            && loss.is_about(&self.feature)
    }

    pub(crate) fn losses(&self) -> impl Iterator<Item = LossNote> {
        let kind = self.assumed_kind.map(|kind| {
            F3dLossCode::FeatureProfileEntryKindAssumed.note(format!(
                "Feature {}: the selection of its profile stores curve entries of kind {kind}, which are read as entries of kind 2 (DR-124).",
                self.feature
            )).with_entity(self.feature.as_str())
        });
        std::iter::once(self.loss()).chain(kind)
    }

    /// How the stored normal is taken into the frame of the component of the
    /// feature, where an occurrence turns it and `face` lies across it.
    fn turned(&self, is_turned: bool, face: &str) -> String {
        if !is_turned {
            return String::new();
        }
        if self.from_cache {
            format!("; an occurrence can turn the component of the feature, and the stored profile normal is assumed to hold in the frame of that component, where it is the normal of this {face}")
        } else {
            format!("; an occurrence turns the component of the feature, and its present place is assumed to be the one at the pick, which makes the stored profile normal the normal of this {face}")
        }
    }

    fn loss(&self) -> LossNote {
        let reading = match &self.source {
            Source::EndFaces { met: false } => {
                "the end faces that it makes are read as its profile".to_owned()
            }
            Source::EndFaces { met: true } => {
                "the area by which its end face grows is read as its profile, and the body before it bounds a part of that area".to_owned()
            }
            Source::SameRings(twin) => format!(
                "its selection stores the same rings as the selection of {twin}, and the profile of that feature is read as its profile"
            ),
            Source::SamePieces { twin, is_turned } => {
                let turned = self.turned(*is_turned, "profile");
                format!("it changes no face, its selection stores the same pieces of the same curves as the selection of {twin}, and the profile of that feature is read as its profile{turned}")
            }
            Source::Mouths => {
                "the holes that it cuts into the face that it enters are read as its profile, and the plane of that face as its profile plane".to_owned()
            }
            Source::Feet => {
                "the loops in which its drafted walls meet the body in the plane that it starts in are read as its profile".to_owned()
            }
            Source::BoundedEnd => {
                "the end face that it makes is read as its profile, which can reach farther into the body where the body bounds this face".to_owned()
            }
            Source::Floors { is_turned } => {
                let turned = self.turned(*is_turned, "floor");
                format!("the floor that it cuts into the body is read as its profile, which can reach farther where the floor leaves the body{turned}")
            }
            Source::Moved { is_turned, target } => {
                let turned = self.turned(*is_turned, "face");
                let plane = if target.is_some() {
                    ", and the plane of that face as the plane that it starts in"
                } else {
                    ""
                };
                format!("the face of the body that it moves as a whole is read as its profile{plane}; the profile can reach farther where that changes no material{turned}")
            }
        };
        let asset = self
            .foreign_asset
            .as_ref()
            .map_or_else(String::new, |guid| {
                format!(", whose asset GUID {guid} is not the Design's asset GUID")
            });
        let missing = if self.from_cache {
            "the design lost the faces of its profile and uses their cached geometry"
        } else {
            "the design does not hold the Sketch of its profile"
        };
        F3dLossCode::FeatureExtrudeProfileCapAssumed
            .note(format!(
                "Feature {}: {missing}{asset}; {reading}.",
                self.feature
            ))
            .with_entity(self.feature.as_str())
    }
}

/// Whether two selections name the same pieces of the same curves of one
/// Sketch.
fn same_pick(left: &SketchlessProfile, right: &SketchlessProfile) -> bool {
    same_rings(left, right, false)
}

/// Whether two selections name the same pieces of the same curves of one Sketch
/// in any order. The same pieces close to the same ring.
fn same_pieces(left: &SketchlessProfile, right: &SketchlessProfile) -> bool {
    same_rings(left, right, true)
}

fn same_rings(left: &SketchlessProfile, right: &SketchlessProfile, in_any_order: bool) -> bool {
    let rings = |groups: &[DesignProfileRegionGroup]| {
        groups
            .iter()
            .map(|group| {
                std::iter::once(&group.region)
                    .chain(&group.further)
                    .map(|region| {
                        region
                            .iter()
                            .map(|ring| {
                                let mut entries = ring
                                    .entries
                                    .iter()
                                    .map(|entry| {
                                        (entry.primary_id, entry.secondary_id, entry.entry_fields)
                                    })
                                    .collect::<Vec<_>>();
                                if in_any_order {
                                    entries.sort_unstable();
                                }
                                (ring.outer, entries)
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    left.cached_faces.is_none()
        && right.cached_faces.is_none()
        && left.asset_guid.eq_ignore_ascii_case(&right.asset_guid)
        && left.owner_text == right.owner_text
        && 1.0 - left.normal.dot(right.normal) <= EPS_NORMAL
        && rings(&left.groups) == rings(&right.groups)
}

impl Inputs<'_> {
    fn step(&self, scope: &DesignParameterScope) -> Option<Step> {
        let state =
            extrude_selection_state(scope, self.scope_histories.of(&scope.id), self.histories)?;
        let history = &self.histories[state.history];
        let current = &history.states()[state.state];
        let previous = &history.states()[state.previous];
        Some(Step {
            history: state.history,
            state: state.state,
            before: history.topology(previous)?,
            after: history.topology(current)?,
            changed: changed_faces(history, current, previous)?,
        })
    }

    /// The profile that the faces at the ends of the travel show.
    fn end_faces(
        &self,
        selection: &SketchlessProfile,
        extrusion: &Extrusion<'_>,
        step: &Step,
    ) -> Option<Shown> {
        let travel = &extrusion.travel;
        if !is_solid(extrusion) {
            return None;
        }
        let start = travel.start_height()?;
        let length = self.stored_length(extrusion, false)?;
        let end = start + length;
        let ahead = length.signum();
        let ends = match travel.operation {
            DesignExtrudeOperation::NewBody | DesignExtrudeOperation::Join => vec![
                End {
                    outward: ahead,
                    beyond: ahead,
                    from_profile: end,
                },
                End {
                    outward: -ahead,
                    beyond: -ahead,
                    from_profile: start,
                },
            ],
            DesignExtrudeOperation::Cut => vec![End {
                outward: -ahead,
                beyond: ahead,
                from_profile: end,
            }],
            DesignExtrudeOperation::Intersect => return None,
        };
        let normal = selection.normal.unit()?;
        let after = HistoricalTopologyIndex::new(&step.after);
        let before = HistoricalTopologyIndex::new(&step.before);
        let show = |end: &End| self.shown_at(end, (step, &after, &before), normal, selection);
        let mut shown = ends.iter().map(show).collect::<Vec<_>>();
        if travel.operation == DesignExtrudeOperation::Cut && shown.iter().all(Vec::is_empty) {
            // A Cut that starts in the body makes a face in its start plane.
            let mut at_start = show(&End {
                outward: ahead,
                beyond: -ahead,
                from_profile: start,
            });
            at_start.retain(|shown| self.is_whole_cut(shown, step, [end, start]));
            shown.push(at_start);
        }
        if travel.operation == DesignExtrudeOperation::NewBody && shown.iter().any(Vec::is_empty) {
            return None;
        }
        let mut shown = shown.into_iter().flatten();
        let first = shown.next()?;
        shown
            .all(|other| self.agree(&first, &other))
            .then_some(first)
    }

    /// The profile that the faces at one end show, for each plane across
    /// `normal` with such a face.
    fn shown_at(
        &self,
        end: &End,
        (step, after, before): (
            &Step,
            &HistoricalTopologyIndex<'_>,
            &HistoricalTopologyIndex<'_>,
        ),
        normal: Vector3,
        selection: &SketchlessProfile,
    ) -> Vec<Shown> {
        let faces = self.parallel_faces(&step.after, after, &step.changed, normal, end.outward);
        let left = step
            .before
            .faces
            .iter()
            .copied()
            .filter(|face| step.changed.contains(face) || !step.after.faces.contains(face))
            .collect::<Vec<_>>();
        let left = self.parallel_faces(&step.before, before, &left, normal, end.outward);
        let mut heights = Vec::<f64>::new();
        for (_, height) in &faces {
            if !heights.iter().any(|held| self.level(*held, *height)) {
                heights.push(*height);
            }
        }
        heights
            .into_iter()
            .filter_map(|height| {
                let frame = frame(normal, height - end.from_profile)?;
                let at = |faces: &[(i64, f64)]| {
                    faces
                        .iter()
                        .filter(|(_, other)| self.level(*other, height))
                        .map(|(face, _)| *face)
                        .collect::<Vec<_>>()
                };
                let (faces, held) = (at(&faces), at(&left));
                let beyond = normal.scale(end.beyond);
                if held.is_empty() {
                    self.whole_faces(frame, (after, &faces), beyond, selection)
                } else {
                    self.grown_faces(frame, (after, &faces), (before, &held), beyond, selection)
                }
            })
            .collect()
    }

    /// The signed stored distance along the profile normal of a travel that is
    /// not empty, where one side ends at a distance that has a draft or not.
    fn stored_length(&self, extrusion: &Extrusion<'_>, with_draft: bool) -> Option<f64> {
        let TravelSides::One(TravelEnd::Distance { length, drafted }) = &extrusion.travel.sides
        else {
            return None;
        };
        let length = extrusion.travel.sign()? * length;
        (*drafted == with_draft
            && length.abs() > self.linear_tolerance
            && !extrusion.scope.extrude_prologue()?.direction_reversed())
        .then_some(length)
    }

    fn level(&self, left: f64, right: f64) -> bool {
        (left - right).abs() <= self.linear_tolerance
    }

    /// The faces of `slots` in planes across `normal` whose outward normal has
    /// the sign `outward`, each with the height of its plane.
    fn parallel_faces(
        &self,
        topology: &AsmHistoricalTopology,
        index: &HistoricalTopologyIndex<'_>,
        slots: &[i64],
        normal: Vector3,
        outward: f64,
    ) -> Vec<(i64, f64)> {
        slots
            .iter()
            .filter_map(|slot| {
                let (origin, axis) = plane(index, *slot)?;
                (super::aligned(axis, normal, self.angular_tolerance)
                    && topology.outward_normal(*slot)?.dot(normal) * outward > 0.0)
                    .then(|| (*slot, origin.vector_from(ORIGIN).dot(normal)))
            })
            .collect()
    }

    /// The profile that whole end faces show. Each wall at the outer loop and
    /// at a hole runs back along the extrusion. A loop with walls that all run
    /// on is a cavity that the body had before.
    fn whole_faces(
        &self,
        frame: SketchFrame,
        (index, faces): (&HistoricalTopologyIndex<'_>, &[i64]),
        direction: Vector3,
        selection: &SketchlessProfile,
    ) -> Option<Shown> {
        let mut regions = Vec::new();
        let mut cavities = false;
        for face in faces {
            let mut region = Region::new();
            let loops = outline(frame, index, *face, self.linear_tolerance)?;
            let outer = outer_loop(&loops)?;
            for (at, ring) in loops.iter().enumerate() {
                let runs_on = ring
                    .iter()
                    .map(|edge| {
                        wall_runs_along(index, (*face, edge.edge), direction, self.linear_tolerance)
                    })
                    .collect::<Option<Vec<_>>>()?;
                let pieces = ring.iter().map(|edge| edge.piece).collect::<Vec<_>>();
                if runs_on.iter().all(|on| !on) {
                    if at == outer {
                        region.insert(0, pieces);
                    } else {
                        region.push(pieces);
                    }
                } else if at != outer && runs_on.iter().all(|on| *on) {
                    cavities = true;
                } else {
                    return None;
                }
            }
            regions.push(region);
        }
        holds_the_stored_loops(&regions, selection, cavities).then_some(Shown {
            frame,
            regions,
            met: false,
        })
    }

    /// The inner loops of `face` whose other faces are all in `made`, each with
    /// these faces. `None` where another loop meets a face in `made`.
    fn inner_loops(
        &self,
        frame: SketchFrame,
        index: &HistoricalTopologyIndex<'_>,
        face: i64,
        made: &BTreeSet<i64>,
    ) -> Option<Vec<InnerLoop>> {
        let loops = outline(frame, index, face, self.linear_tolerance)?;
        let outer = outer_loop(&loops)?;
        let mut found = Vec::new();
        for (at, ring) in loops.into_iter().enumerate() {
            let around = ring
                .iter()
                .map(|edge| face_beside(index, (face, edge.edge)))
                .collect::<Option<BTreeSet<_>>>()?;
            if around.is_disjoint(made) {
                continue;
            }
            if at == outer || !around.is_subset(made) {
                return None;
            }
            found.push((around, ring));
        }
        Some(found)
    }

    /// The one profile of `twins`, when those that show one agree.
    fn shared<'t, 'e>(
        &self,
        twins: &[(&'t Extrusion<'e>, &'t Shown)],
    ) -> Option<(&'t Extrusion<'e>, &'t Shown)> {
        let (first, others) = twins.split_first()?;
        others
            .iter()
            .all(|other| self.agree(first.1, other.1))
            .then_some(*first)
    }

    fn agree(&self, left: &Shown, right: &Shown) -> bool {
        left.frame.origin.get().distance(right.frame.origin.get()) <= self.linear_tolerance
            && self.same_outline(&left.regions, &right.regions)
    }

    /// Whether the boundaries of `left` and `right` run along each other.
    fn same_outline(&self, left: &[Region], right: &[Region]) -> bool {
        let pieces = |regions: &[Region]| {
            regions
                .iter()
                .flatten()
                .flatten()
                .copied()
                .collect::<Vec<_>>()
        };
        let covers = |these: &[PlanarSegment], those: &[PlanarSegment]| {
            these
                .iter()
                .all(|piece| piece.covered_by(those, self.linear_tolerance))
        };
        let (these, those) = (pieces(left), pieces(right));
        covers(&these, &those) && covers(&those, &these)
    }

    /// The region that the loops of `face` bound.
    fn region_of(
        &self,
        frame: SketchFrame,
        index: &HistoricalTopologyIndex<'_>,
        face: i64,
    ) -> Option<Region> {
        let mut loops = outline(frame, index, face, self.linear_tolerance)?;
        let outer = outer_loop(&loops)?;
        loops.swap(0, outer);
        let pieces = |ring: &Vec<OutlineEdge>| ring.iter().map(|edge| edge.piece).collect();
        Some(loops.iter().map(pieces).collect())
    }

    /// Whether the step changes a face in the plane at the end of its stored
    /// distance. An extent of another kind has no such plane.
    fn ends_on_a_face(&self, extrusion: &Extrusion<'_>, step: &Step, shown: &Shown) -> bool {
        let Some(end) = signed_length(extrusion) else {
            return true;
        };
        let normal = shown.frame.normal.get();
        let start = match extrusion.travel.start_height() {
            Some(offset) => shown.frame.origin.get().translated(normal, offset + end),
            None => return true,
        };
        let index = HistoricalTopologyIndex::new(&step.after);
        step.changed
            .iter()
            .filter_map(|slot| plane(&index, *slot))
            .any(|(origin, axis)| {
                super::aligned(axis, normal, self.angular_tolerance)
                    && self.level(origin.vector_from(start).dot(normal), 0.0)
            })
    }
}

const ORIGIN: Point3 = Point3 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};

/// Whether `extrusion` makes a solid without a thin wall.
fn is_solid(extrusion: &Extrusion<'_>) -> bool {
    let is_thin = matches!(
        extrusion.scope.payload(),
        DesignScopePayload::Extrude(Some(extrude))
            if extrude.extrude_walls.as_ref().is_some_and(|walls| walls.thin)
    );
    !is_thin
        && extrusion
            .scope
            .extrude_prologue()
            .is_some_and(DesignExtrudePrologue::solid_operation)
}

/// The stored distance along the profile normal, where one side ends at an
/// undrafted distance.
fn signed_length(extrusion: &Extrusion<'_>) -> Option<f64> {
    let TravelSides::One(TravelEnd::Distance {
        length,
        drafted: false,
    }) = &extrusion.travel.sides
    else {
        return None;
    };
    Some(extrusion.travel.sign()? * length)
}

fn frame(normal: Vector3, height: f64) -> Option<SketchFrame> {
    let [u_axis, _] = UnitVector3::normalized(normal)?.derived_basis();
    SketchFrame::new(
        ORIGIN.translated(normal, height),
        normal,
        Vector3::from(u_axis),
    )
}

fn outer_loop(loops: &[Vec<OutlineEdge>]) -> Option<usize> {
    let rings = loops
        .iter()
        .map(|ring| ring.iter().map(|edge| edge.piece).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    outermost(&rings)
}

/// The loop that holds every other one.
fn outermost(rings: &[Vec<PlanarSegment>]) -> Option<usize> {
    let mut outer = rings.iter().enumerate().filter(|(at, ring)| {
        rings.iter().enumerate().all(|(other, inner)| {
            other == *at
                || inner
                    .first()
                    .is_some_and(|piece| within(piece.middle(), std::slice::from_ref(*ring)))
        })
    });
    let (first, None) = (outer.next()?, outer.next()) else {
        return None;
    };
    Some(first.0)
}

/// Whether the regions have the loops of the stored groups. The further regions
/// of a group can fill holes of its first region. Cached faces that touch make
/// one region.
fn holds_the_stored_loops(regions: &[Region], selection: &SketchlessProfile, exact: bool) -> bool {
    if let Some(faces) = selection.cached_faces {
        return (1..=faces).contains(&regions.len());
    }
    let groups = selection.groups.as_slice();
    let mut shown = regions.iter().map(Vec::len).collect::<Vec<_>>();
    let mut stored = groups
        .iter()
        .map(|group| (group.region.len(), group.further.is_empty()))
        .collect::<Vec<_>>();
    shown.sort_unstable();
    stored.sort_unstable();
    let one_outer = |group: &DesignProfileRegionGroup| {
        group.region.iter().filter(|ring| ring.outer).count() == 1
    };
    !regions.is_empty()
        && shown.len() == stored.len()
        && groups.iter().all(one_outer)
        && shown
            .iter()
            .zip(&stored)
            .all(|(shown, (stored, alone))| shown == stored || (!alone && !exact && shown < stored))
}

fn record(shown: &Shown) -> Option<DesignExtrudeCapProfile> {
    let curves = |ring: &Vec<PlanarSegment>| ring.iter().map(curve).collect::<Option<Vec<_>>>();
    let regions = shown
        .regions
        .iter()
        .map(|region| {
            let (outer, holes) = region.split_first()?;
            Some(DesignExtrudeCapRegion {
                outer: curves(outer)?,
                holes: holes.iter().map(curves).collect::<Option<_>>()?,
            })
        })
        .collect::<Option<_>>()?;
    Some(DesignExtrudeCapProfile {
        origin: shown.frame.origin.get(),
        normal: shown.frame.normal.get(),
        u_axis: shown.frame.u_axis.get(),
        regions,
    })
}

fn curve(piece: &PlanarSegment) -> Option<DesignExtrudeCapCurve> {
    let (curve, reversed) = match *piece {
        PlanarSegment::Line { start, end } => {
            let (start, end) = (FinitePoint2::new(start)?, FinitePoint2::new(end)?);
            (PlanarCurve::Line { start, end }, false)
        }
        PlanarSegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let center = FinitePoint2::new(center)?;
            let first = start_angle.min(end_angle);
            let sweep = start_angle.max(end_angle) - first;
            let curve = if sweep >= TAU - EPS_FULL_TURN {
                PlanarCurve::Circle { center, radius }
            } else {
                let start = f64::rem_euclid(first, TAU);
                PlanarCurve::Arc {
                    center,
                    radius,
                    start: Angle::new(start)?,
                    end: Angle::new(start + sweep)?,
                }
            };
            (curve, end_angle < start_angle)
        }
    };
    Some(DesignExtrudeCapCurve { curve, reversed })
}

#[cfg(test)]
pub(crate) mod tests;
