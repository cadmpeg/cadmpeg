// SPDX-License-Identifier: Apache-2.0
//! Dress-up and holes (§6.4).

use super::options::{self, BooleanAt};
use super::{error, picks, warning, Site};
use std::collections::BTreeSet;

use super::super::frames;
use super::super::records::DesignRecords;
use crate::design::construction::{kinds, Construction, FrameValue, InputReference, Relation};
use crate::design::dimension::Dimension;
use crate::design::feature::FeatureOperation;
use crate::design::names::{GenerationRole, HoleFaceRole, TopoName};
use crate::design::ops::datum::DatumElement;
use crate::design::ops::dressup::{
    Along, BlendControls, Bore, CenterSource, Chamfer, ChamferSize, ConicShape, Decal, Dome, Draft,
    DraftAngle, Emboss, Fillet, FilletProfile, FilletSet, FilletSize, Hole, HoleBottom, HoleHead,
    HolePositions, HoleShape, Offset, OffsetResult, RoundSide, Setbacks, ShellFeature, SlotLength,
    StageHole, StationAt, Stations, Thicken, Thread, ThreadLength, ThreadSpec, Transition,
    TransitionKind,
};
use crate::design::ops::shared::Limit;
use crate::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchPlane, SpatialCurve};
use crate::design::selection::{
    DatumPart, OrderedSelection, PickTarget, Picked, PrincipalEntity, SetSelection,
};
use crate::math::{Point3, Vector3};
use crate::report::check::Finding;
use crate::scalar::PositiveLength;
use crate::units::FinitePoint2;

pub(super) fn check_fillet(site: Site<'_, '_>, fillet: &Fillet, findings: &mut Vec<Finding>) {
    if fillet.sets.is_empty() {
        error(
            findings,
            site.entity,
            crate::rule!("design.fillet-sets-empty", "Fillet.sets is empty"),
        );
    }
    for set in &fillet.sets {
        check_fillet_set(site, set, findings);
    }
    check_controls(site, &fillet.controls, fillet.sets.len(), findings);
    check_swept_around(site, fillet, findings);
    for set in &fillet.sets {
        if let (Some(keep), FilletSet::Edges { edges, .. }) = (&fillet.controls.keep, set) {
            if picks::share_pick(keep, edges) {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.blendcontrols-keep-shares-pick-set-edges",
                        "BlendControls.keep shares a pick with a set's edges"
                    ),
                );
            }
        }
    }
}

/// The radius a set's section states.
fn set_radius(set: &FilletSet) -> Option<&Dimension<PositiveLength>> {
    let (FilletSet::Edges { section, .. } | FilletSet::Faces { section, .. }) = set else {
        return None;
    };
    match &section.size {
        Some(FilletSize::Radius(radius)) => Some(radius),
        _ => None,
    }
}

/// On a `SweptAround` with three members a single listed piece is the
/// largest (§6.4), read from the radii the three sets state.
fn check_swept_around(site: Site<'_, '_>, fillet: &Fillet, findings: &mut Vec<Finding>) {
    for (at, transition) in fillet.controls.transitions.iter().enumerate() {
        if !matches!(transition.kind, Some(TransitionKind::SweptAround { .. })) {
            continue;
        }
        let radii: Option<Vec<&Dimension<PositiveLength>>> = transition
            .between
            .iter()
            .map(|&set| set_radius(fillet.sets.get(usize::try_from(set).ok()?)?))
            .collect();
        let Some(radii) = radii.filter(|radii| radii.len() == 3) else {
            continue;
        };
        site.bound(findings, |values| {
            let radii: Vec<f64> = radii
                .iter()
                .map(|radius| Some(values.get(radius)?.get()))
                .collect::<Option<_>>()?;
            let largest = radii.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            (radii.iter().filter(|&&radius| radius >= largest).count() > 1).then(|| {
                format!("transition {at} is a SweptAround of three members with no single largest piece")
            })
        });
    }
}

fn check_fillet_set(site: Site<'_, '_>, set: &FilletSet, findings: &mut Vec<Finding>) {
    let (section, holds) = match set {
        FilletSet::Edges { section, hold, .. } => (
            Some(section),
            hold.iter().filter(|hold| hold.is_some()).count(),
        ),
        FilletSet::Faces {
            first,
            second,
            section,
            ..
        } => {
            if picks::share_pick(&first.faces, &second.faces) {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.faces-first-faces-faces-second-faces",
                        "Faces.first.faces and Faces.second.faces share a pick"
                    ),
                );
            }
            let holds = usize::from(first.hold.is_some()) + usize::from(second.hold.is_some());
            (Some(section), holds)
        }
        FilletSet::FullRound {
            first,
            center,
            second,
        } => {
            for side in [first, second] {
                if let RoundSide::Faces(faces) = side {
                    if picks::share_pick(center, faces) {
                        error(
                            findings,
                            site.entity,
                            crate::rule!(
                                "design.fullround-center-side-selections-share-pick",
                                "a FullRound's center and side selections share a pick"
                            ),
                        );
                    }
                }
            }
            (None, 0)
        }
    };
    let Some(section) = section else {
        return;
    };
    match &section.size {
        Some(FilletSize::Held) if holds == 0 => error(
            findings,
            site.entity,
            crate::rule!(
                "design.filletsize-held-occurs-set-no-hold",
                "FilletSize::Held occurs in a set with no hold"
            ),
        ),
        Some(FilletSize::Variable(stations)) => {
            check_stations(site, stations, findings);
            site.bound(findings, |values| {
                for station in &stations.points {
                    if values.get(station.value.as_ref()?)?.get() > 0.0 {
                        return None;
                    }
                }
                Some("a Variable radius has no positive station value".to_owned())
            });
        }
        _ => {}
    }
    let center_and_rho = matches!(
        section.profile,
        Some(FilletProfile::Conic(ConicShape::CenterAndRho { .. }))
    );
    if matches!(section.size, Some(FilletSize::ByProfile)) != center_and_rho {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.filletsize-byprofile-occurs-exactly-where-profile",
                "FilletSize::ByProfile occurs exactly where the profile is Conic(CenterAndRho)"
            ),
        );
    }
    if let Some(FilletProfile::Conic(
        ConicShape::Rho { rho: Some(rho) } | ConicShape::CenterAndRho { rho: Some(rho), .. },
    )) = &section.profile
    {
        site.bound(findings, |values| {
            let rho = values.get(rho)?.get();
            (!(rho > 0.0 && rho < 1.0)).then(|| format!("a conic rho of {rho} lies outside (0, 1)"))
        });
    }
}

fn check_stations<Q>(site: Site<'_, '_>, stations: &Stations<Q>, findings: &mut Vec<Finding>) {
    if stations.points.len() < 2 {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.stations-points-holds-fewer-two-entries",
                "Stations.points holds fewer than two entries"
            ),
        );
    }
    let on_chain = stations.points.iter().any(|station| {
        matches!(
            &station.at,
            StationAt::Parameter {
                along: Along::Chain {},
                ..
            }
        )
    });
    site.bound(findings, |values| {
        let mut last: Vec<(&Along, f64)> = Vec::new();
        for station in &stations.points {
            let StationAt::Parameter {
                along,
                fraction: Some(fraction),
            } = &station.at
            else {
                continue;
            };
            let Some(fraction) = values.get(fraction) else {
                continue;
            };
            let fraction = fraction.get();
            if let Some((_, previous)) = last.iter_mut().find(|(other, _)| *other == along) {
                if fraction <= *previous {
                    return Some(
                        "station fractions on one Along do not strictly increase".to_owned(),
                    );
                }
                *previous = fraction;
            } else {
                last.push((along, fraction));
            }
        }
        None
    });
    if stations.chain_start.is_some() && !on_chain {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.stations-chain-start-occurs-where-no",
                "Stations.chain_start occurs where no station is on Along::Chain"
            ),
        );
    }
}

/// The controls shared by fillet and chamfer: corners, transitions.
fn check_controls(
    site: Site<'_, '_>,
    controls: &BlendControls,
    sets: usize,
    findings: &mut Vec<Finding>,
) {
    for corner in &controls.corners {
        if let Some(class) = picks::refused(&corner.vertex, picks::is_vertex) {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.corner-vertex-picks-not-vertex",
                    "Corner.vertex picks {class}, not a vertex"
                ),
            );
        }
        if let Some(Setbacks::PerEdge(setbacks)) = &corner.setbacks {
            for (at, setback) in setbacks.iter().enumerate() {
                if let Some(class) = picks::refused(&setback.edge, picks::is_edge) {
                    error(
                        findings,
                        site.entity,
                        crate::rule!(
                            "design.edgesetback-edge-picks-not-edge",
                            "EdgeSetback.edge picks {class}, not an edge"
                        ),
                    );
                }
                if setbacks[..at]
                    .iter()
                    .any(|other| picks::share_pick(&other.edge, &setback.edge))
                {
                    error(
                        findings,
                        site.entity,
                        crate::rule!(
                            "design.setbacks-peredge-names-one-edge-twice",
                            "Setbacks::PerEdge names one edge twice"
                        ),
                    );
                }
            }
        }
    }
    for (at, transition) in controls.transitions.iter().enumerate() {
        check_transition(site, at, sets, transition, findings);
    }
}

/// A transition's members by its kind, and its kind's own counts.
fn check_transition(
    site: Site<'_, '_>,
    at: usize,
    sets: usize,
    transition: &Transition,
    findings: &mut Vec<Finding>,
) {
    let members = transition.between.len();
    let fits = match &transition.kind {
        Some(TransitionKind::Intersect | TransitionKind::CornerSphere { .. }) => members >= 2,
        Some(TransitionKind::Blend) => members == 2,
        Some(TransitionKind::RollingBall { .. } | TransitionKind::SweptAround { .. }) => {
            (1..=3).contains(&members)
        }
        _ => members >= 1,
    };
    let in_range = transition
        .between
        .iter()
        .all(|&set| usize::try_from(set).is_ok_and(|set| set < sets));
    if !fits || !in_range {
        error(
            findings,
            site.entity,
            crate::rule!("design.transition-members-names-set-past-sets", 
                "transition {at} has {members} members or names a set past the {sets} sets; its kind takes other counts"
            ),
        );
    }
    if matches!(
        transition.kind,
        Some(TransitionKind::SweptAround { against: None, .. })
    ) && members == 2
    {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.transition-sweptaround-two-members-no-against",
                "transition {at} is a SweptAround of two members with no against"
            ),
        );
    }
    if let Some(TransitionKind::CornerSphere { lengths, .. }) = &transition.kind {
        if !matches!(lengths.len(), 0 | 3) {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.transition-cornersphere-lengths-states-none-three",
                    "transition {at} is a CornerSphere with {} lengths; it states none or three",
                    lengths.len()
                ),
            );
        }
    }
}

pub(super) fn check_chamfer(site: Site<'_, '_>, chamfer: &Chamfer, findings: &mut Vec<Finding>) {
    if chamfer.sets.is_empty() {
        error(
            findings,
            site.entity,
            crate::rule!("design.chamfer-sets-empty", "Chamfer.sets is empty"),
        );
    }
    for set in &chamfer.sets {
        if let Some(ChamferSize::Vertex(setbacks)) = &set.size {
            if setbacks.len() != 3 {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.chamfersize-vertex-holds-entries-holds-three",
                        "ChamferSize::Vertex holds {} entries; it holds three",
                        setbacks.len()
                    ),
                );
            }
        }
        if let Some(keep) = &chamfer.controls.keep {
            if picks::share_pick(keep, &set.edges) {
                error(
                    findings,
                    site.entity,
                    crate::rule!(
                        "design.blendcontrols-keep-shares-pick-set-edges",
                        "BlendControls.keep shares a pick with a set's edges"
                    ),
                );
            }
        }
    }
    check_controls(site, &chamfer.controls, chamfer.sets.len(), findings);
}

pub(super) fn check_shell(site: Site<'_, '_>, shell: &ShellFeature, findings: &mut Vec<Finding>) {
    for (at, faces) in shell.faces.iter().enumerate() {
        let shared = shell.faces[..at]
            .iter()
            .any(|other| picks::share_pick(&other.faces, &faces.faces))
            || picks::share_pick(&faces.faces, &shell.removed);
        if shared {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.shellfeature-faces-selections-share-pick-other",
                    "ShellFeature.faces selections share a pick with each other or with removed"
                ),
            );
        }
    }
    if let Some(thickness) = &shell.thickness {
        options::check_thickness(site, thickness, findings);
    }
}

pub(super) fn check_draft(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    draft: &Draft,
    findings: &mut Vec<Finding>,
) {
    if draft.sets.is_empty() {
        error(
            findings,
            site.entity,
            crate::rule!("design.draft-sets-empty", "Draft.sets is empty"),
        );
    }
    let anchored = draft.neutral.is_some() || draft.parting.is_some();
    for set in &draft.sets {
        if matches!(
            set.angle,
            Some(DraftAngle::Two { .. } | DraftAngle::Symmetric(_))
        ) && !anchored
        {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.two-symmetric-draft-angle-needs-neutral",
                    "a Two or Symmetric draft angle needs neutral or parting"
                ),
            );
        }
        if set.faces.is_none() && set.fixed.is_none() {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.draftset-faces-none-where-fixed-absent",
                    "DraftSet.faces is None where fixed is absent"
                ),
            );
        }
        if let Some(DraftAngle::Variable(stations)) = &set.angle {
            check_stations(site, stations, findings);
        }
    }
    let partly_read = index
        .features
        .get(site.feature)
        .is_some_and(|feature| feature.unstated.is_some());
    if !anchored && !partly_read && draft.sets.iter().all(|set| set.fixed.is_none()) {
        warning(
            findings,
            site.entity,
            crate::rule!(
                "design.draft-states-none-neutral-parting-set",
                "the draft states none of neutral, parting, or a set's fixed"
            ),
        );
    }
    if draft.steps.is_some() && draft.parting.is_none() {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.draft-steps-occurs-only-parting",
                "Draft.steps occurs only with parting"
            ),
        );
    }
}

pub(super) fn check_thicken(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    thicken: &Thicken,
    findings: &mut Vec<Finding>,
) {
    if let Some(thickness) = &thicken.thickness {
        options::check_thickness(site, thickness, findings);
    }
    if let Some(boolean) = &thicken.boolean {
        options::check_boolean(index, site, boolean, BooleanAt::Own, findings);
    }
}

pub(super) fn check_offset(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    offset: &Offset,
    findings: &mut Vec<Finding>,
) {
    if offset.sets.is_empty() {
        error(
            findings,
            site.entity,
            crate::rule!("design.offset-sets-empty", "Offset.sets is empty"),
        );
    }
    if let OffsetResult::Copy(output) = &offset.result {
        options::check_sheet_output(index, site, output, findings);
    }
}

pub(super) fn check_hole(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    hole: &Hole,
    findings: &mut Vec<Finding>,
) {
    match &hole.positions {
        HolePositions::Points { points, centers } => {
            check_hole_points(index, site, points, centers.as_ref(), findings);
        }
        HolePositions::Placed(placed) => {
            check_hole_placed(site, hole.start.as_ref(), placed, findings);
        }
        HolePositions::PointsAndPlaced {
            points,
            centers,
            placed,
        } => {
            check_hole_points(index, site, points, centers.as_ref(), findings);
            check_hole_placed(site, hole.start.as_ref(), placed, findings);
            check_hole_points_placed_agreement(
                index,
                site,
                points,
                centers.as_ref(),
                placed,
                findings,
            );
        }
    }
    check_hole_shape(site, &hole.shape, hole.extent.as_ref(), findings);
    if let Some(extent) = &hole.extent {
        options::check_limit(site, "Hole.extent", extent, false, findings);
    }
    if let Some(thread) = &hole.thread {
        check_thread_spec(site, thread, findings);
        if hole.standard.is_some() {
            error(
                findings,
                site.entity,
                crate::rule!("design.tapped-hole-states-hole-standard-designation", "a tapped hole states Hole.standard; its designation is only in thread.standard"),
            );
        }
    }
    options::check_targets(index, site, hole.targets.as_ref(), findings);
    check_series(index, site, hole, findings);
}

fn check_hole_points(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    points: &OrderedSelection,
    centers: Option<&BTreeSet<CenterSource>>,
    findings: &mut Vec<Finding>,
) {
    let whole = picks::named(points).is_some_and(|picks| {
        picks
            .iter()
            .any(|pick| matches!(pick.target, PickTarget::Sketch(_)))
    });
    if centers.is_some() && !whole && picks::named(points).is_some() {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.holepositions-points-centers-present-where-no",
                "HolePositions::Points.centers is present where no pick targets a whole sketch"
            ),
        );
    }
    let allowed = |class| picks::is_point(class) || class == picks::Class::Sketch;
    if let Some(class) = picks::refused(points, allowed) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.holepositions-points-picks-not-point-sketch",
                "HolePositions::Points picks {class}, not a point or a sketch"
            ),
        );
    }
    let no_point = picks::named(points).unwrap_or_default().iter().any(|pick| {
        super::sketches::picks_no_point(index, &pick.target)
            || picks_no_datum_point(index, &pick.target)
            || matches!(
                pick.target,
                PickTarget::SketchFrame { entity, .. } if entity != PrincipalEntity::Origin
            )
    });
    if no_point {
        error(
            findings,
            site.entity,
            crate::rule!("design.holepositions-points-picks-sketch-entity-datum", "HolePositions::Points picks a sketch entity, a datum, or a sketch frame entity that is no point"),
        );
    }
}

fn check_hole_placed(
    site: Site<'_, '_>,
    start: Option<&SetSelection>,
    placed: &[Construction<kinds::Point>],
    findings: &mut Vec<Finding>,
) {
    if placed.is_empty() {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.holepositions-placed-holds-no-construction",
                "HolePositions::Placed holds no construction"
            ),
        );
    }
    if let Some(start) = start {
        let restates = placed.iter().flat_map(|c| &c.inputs).any(|input| {
            let coincident = input
                .role
                .as_ref()
                .is_some_and(|role| role.relation == Relation::Coincident);
            let same = match &input.reference {
                Some(InputReference::Picks(selection)) => {
                    picks::named(selection).is_some()
                        && picks::named(selection) == picks::named(start)
                }
                _ => false,
            };
            coincident && same
        });
        if restates {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.placed-hole-position-coincident-hole-start",
                    "a placed hole position is Coincident with Hole.start, which states it"
                ),
            );
        }
    }
}

fn check_hole_points_placed_agreement(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    points: &OrderedSelection,
    centers: Option<&BTreeSet<CenterSource>>,
    placed: &[Construction<kinds::Point>],
    findings: &mut Vec<Finding>,
) {
    let Some(picks) = picks::named(points) else {
        return;
    };
    let Some(hole_frame) = frames::values_frame(index, site.feature, None) else {
        return;
    };
    let mut placed_points = Vec::with_capacity(placed.len());
    for construction in placed {
        let Some(resolved) = construction.resolved else {
            return;
        };
        let Some(point) = frames::point(hole_frame, resolved.get()) else {
            return;
        };
        placed_points.push(point);
    }
    let mut selected_points = Vec::new();
    let mut has_whole_sketch = false;
    for pick in picks {
        let Some(resolved) = resolve_pick_points(index, pick, centers, &mut has_whole_sketch)
        else {
            return;
        };
        selected_points.extend(resolved);
    }
    let tol = index.ir.tolerances.linear.get();
    let agrees = if selected_points.len() != placed_points.len() {
        false
    } else if !has_whole_sketch {
        selected_points
            .iter()
            .zip(&placed_points)
            .all(|(selected, placed)| selected.distance(*placed) <= tol)
    } else {
        points_match_bijection(&selected_points, &placed_points, tol)
    };
    if !agrees {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.holepositions-points-and-placed-disagree",
                "HolePositions::PointsAndPlaced selected locations disagree with placed constructions"
            ),
        );
    }
}

fn sketch_point_to_3d(frame: &FrameValue, point: FinitePoint2) -> Point3 {
    let p = point.get();
    let d = Vector3::from(frame.x_axis).scale(p.u) + Vector3::from(frame.y_axis).scale(p.v);
    let o = frame.origin.get();
    Point3::new(o.x + d.x, o.y + d.y, o.z + d.z)
}

fn resolve_pick_points(
    index: &DesignRecords<'_>,
    pick: &Picked,
    centers: Option<&BTreeSet<CenterSource>>,
    has_whole_sketch: &mut bool,
) -> Option<Vec<Point3>> {
    match &pick.target {
        PickTarget::SketchEntity(entity_id) => {
            let entity = index.sketch_entities.get(entity_id.as_str())?;
            let curve = match &entity.definition {
                EntityDefinition::Free(curve) => curve,
                EntityDefinition::Defined {
                    solved: Some(curve),
                    ..
                } => curve,
                EntityDefinition::Defined { solved: None, .. } => return None,
            };
            let sketch = index.sketches.get(entity.sketch.as_str())?;
            let owner_frame = frames::values_frame(index, sketch.owner.as_str(), None)?;
            match curve {
                PlanarCurve::Point(pt2) => {
                    let SketchPlane::Placed(plane) = &sketch.plane else {
                        return None;
                    };
                    let frame = plane.resolved.as_ref()?;
                    let pt3 = frames::point(owner_frame, sketch_point_to_3d(frame, *pt2))?;
                    Some(vec![pt3])
                }
                PlanarCurve::Spatial(SpatialCurve::Point(pt3)) => {
                    Some(vec![frames::point(owner_frame, pt3.get())?])
                }
                _ => None,
            }
        }
        PickTarget::SpatialSketchEntity(entity_id) => {
            let entity = index.spatial_sketch_entities.get(entity_id.as_str())?;
            let curve = match &entity.definition {
                EntityDefinition::Free(curve) => curve,
                EntityDefinition::Defined {
                    solved: Some(curve),
                    ..
                } => curve,
                EntityDefinition::Defined { solved: None, .. } => return None,
            };
            let SpatialCurve::Point(pt3) = curve else {
                return None;
            };
            let sketch = index.spatial_sketches.get(entity.sketch.as_str())?;
            let owner_frame = frames::values_frame(index, sketch.owner.as_str(), None)?;
            Some(vec![frames::point(owner_frame, pt3.get())?])
        }
        PickTarget::Sketch(sketch_id) => {
            *has_whole_sketch = true;
            let sketch = index.sketches.get(sketch_id.as_str())?;
            let SketchPlane::Placed(plane) = &sketch.plane else {
                return None;
            };
            let frame = plane.resolved.as_ref()?;
            let owner_frame = frames::values_frame(index, sketch.owner.as_str(), None)?;
            let want_points = centers.is_none_or(|c| c.contains(&CenterSource::Points));
            let want_circles = centers.is_some_and(|c| c.contains(&CenterSource::Circles));
            let want_arcs = centers.is_some_and(|c| c.contains(&CenterSource::Arcs));
            let mut out = Vec::new();
            for entity in index.sketch_entities_of(sketch_id.as_str()) {
                let curve = match &entity.definition {
                    EntityDefinition::Free(curve) => curve,
                    EntityDefinition::Defined {
                        solved: Some(curve),
                        ..
                    } => curve,
                    EntityDefinition::Defined { solved: None, .. } => return None,
                };
                match curve {
                    PlanarCurve::Point(pt) if want_points => {
                        out.push(frames::point(owner_frame, sketch_point_to_3d(frame, *pt))?);
                    }
                    PlanarCurve::Circle { center, .. } if want_circles => {
                        out.push(frames::point(
                            owner_frame,
                            sketch_point_to_3d(frame, *center),
                        )?);
                    }
                    PlanarCurve::Arc { center, .. } if want_arcs => {
                        out.push(frames::point(
                            owner_frame,
                            sketch_point_to_3d(frame, *center),
                        )?);
                    }
                    PlanarCurve::Spatial(SpatialCurve::Point(pt3)) if want_points => {
                        out.push(frames::point(owner_frame, pt3.get())?);
                    }
                    _ => {}
                }
            }
            Some(out)
        }
        PickTarget::SketchFrame {
            sketch: sketch_id,
            entity: PrincipalEntity::Origin,
        } => {
            let sketch = index.sketches.get(sketch_id.as_str())?;
            let SketchPlane::Placed(plane) = &sketch.plane else {
                return None;
            };
            let frame = plane.resolved.as_ref()?;
            let owner_frame = frames::values_frame(index, sketch.owner.as_str(), None)?;
            Some(vec![frames::point(owner_frame, frame.origin.get())?])
        }
        PickTarget::Datum { feature, part } => {
            let record = index.features.get(feature.as_str())?;
            let FeatureOperation::Datum(datum) = &record.definition.operation else {
                return None;
            };
            let DatumElement::Points(points) = &datum.element else {
                return None;
            };
            let construction = match part {
                None => (points.len() == 1).then(|| &points[0])?,
                Some(DatumPart::Point(idx)) => points.get(usize::try_from(*idx).ok()?)?,
                Some(DatumPart::Principal(_)) => return None,
            };
            let resolved = construction.resolved?;
            let owner_frame = frames::values_frame(index, feature.as_str(), None)?;
            Some(vec![frames::point(owner_frame, resolved.get())?])
        }
        PickTarget::Principal {
            entity: PrincipalEntity::Origin,
            container: None,
        } => Some(vec![Point3::new(0.0, 0.0, 0.0)]),
        _ => None,
    }
}

fn points_match_bijection(selected: &[Point3], placed: &[Point3], tol: f64) -> bool {
    fn augment(
        u: usize,
        selected: &[Point3],
        placed: &[Point3],
        tol: f64,
        visited: &mut [bool],
        matched: &mut [Option<usize>],
    ) -> bool {
        for (v, p) in placed.iter().enumerate() {
            if visited[v] || selected[u].distance(*p) > tol {
                continue;
            }
            visited[v] = true;
            if matched[v].is_none_or(|prev| augment(prev, selected, placed, tol, visited, matched))
            {
                matched[v] = Some(u);
                return true;
            }
        }
        false
    }
    let mut matched = vec![None; placed.len()];
    for u in 0..selected.len() {
        let mut visited = vec![false; placed.len()];
        if !augment(u, selected, placed, tol, &mut visited, &mut matched) {
            return false;
        }
    }
    true
}

/// Whether a pick targets a datum, or a part of one, that its feature's
/// stated element makes no point. A datum feature whose operation is not
/// stated is not refused.
fn picks_no_datum_point(index: &DesignRecords<'_>, target: &PickTarget) -> bool {
    let PickTarget::Datum { feature, part } = target else {
        return false;
    };
    let Some(FeatureOperation::Datum(datum)) = index
        .features
        .get(feature.as_str())
        .map(|feature| &feature.definition.operation)
    else {
        return false;
    };
    !matches!(
        (part, &datum.element),
        (None | Some(DatumPart::Point(_)), DatumElement::Points(_))
            | (
                Some(DatumPart::Principal(PrincipalEntity::Origin)),
                DatumElement::Frame(_)
            )
    )
}

fn check_series(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    hole: &Hole,
    findings: &mut Vec<Finding>,
) {
    if hole.series.is_empty() {
        return;
    }
    if !site.assembly {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.hole-series-definition-states-no-assembly",
                "a Hole with a series is in a definition that states no assembly"
            ),
        );
    }
    for (at, stage) in hole.series.iter().enumerate() {
        if hole.series[..at]
            .iter()
            .any(|other| picks::share_pick(&other.parts, &stage.parts))
        {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.two-series-stages-pick-one-participant",
                    "two series stages pick one participant"
                ),
            );
        }
        match &stage.hole {
            StageHole::PartFeature(feature) => {
                if picks::count(&stage.parts).is_some_and(|count| count != 1) {
                    error(
                        findings,
                        site.entity,
                        crate::rule!(
                            "design.stagehole-partfeature-stage-picks-other-one",
                            "a StageHole::PartFeature stage picks other than one part"
                        ),
                    );
                }
                let is_hole = index
                    .features
                    .get(feature.as_str())
                    .is_some_and(|f| matches!(f.definition.operation, FeatureOperation::Hole(_)));
                if !is_hole {
                    error(
                        findings,
                        site.entity,
                        crate::rule!(
                            "design.stagehole-partfeature-names-no-hole-feature",
                            "StageHole::PartFeature names {}, which is no Hole feature",
                            feature.as_str()
                        ),
                    );
                }
            }
            StageHole::Stated {
                shape,
                extent,
                standard,
                thread,
            } => {
                check_hole_shape(site, shape, extent.as_deref(), findings);
                if let Some(thread) = thread {
                    check_thread_spec(site, thread, findings);
                    if standard.is_some() {
                        error(
                            findings,
                            site.entity,
                            crate::rule!("design.tapped-series-stage-states-stagehole-stated", "a tapped series stage states StageHole::Stated.standard; its designation is only in thread.standard"),
                        );
                    }
                }
            }
        }
    }
}

fn check_hole_shape(
    site: Site<'_, '_>,
    shape: &HoleShape,
    extent: Option<&Limit<crate::scalar::Length>>,
    findings: &mut Vec<Finding>,
) {
    let bore = match shape {
        HoleShape::Bore(bore) => bore,
        HoleShape::Slot {
            bore,
            length,
            measure,
            ..
        } => {
            if let (Some(SlotLength::TangentToTangent), Some(diameter)) = (measure, &bore.diameter)
            {
                site.bound(findings, |values| {
                    (values.get(length.as_ref()?)?.get() <= values.get(diameter)?.get()).then(
                        || {
                            "a TangentToTangent slot's length does not exceed its bore diameter"
                                .to_owned()
                        },
                    )
                });
            }
            bore
        }
        HoleShape::Revolved(profile) => {
            options::check_profile(site, "HoleShape::Revolved", profile, findings);
            return;
        }
    };
    check_bore(site, bore, findings);
    if matches!(bore.bottom, Some(HoleBottom::Trimmed))
        && matches!(extent, Some(Limit::Amount(_) | Limit::AtOrigin))
    {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.holebottom-trimmed-occurs-extent-ends-no",
                "HoleBottom::Trimmed occurs with an extent that ends on no face"
            ),
        );
    }
}

fn check_bore(site: Site<'_, '_>, bore: &Bore, findings: &mut Vec<Finding>) {
    let cones = [&bore.near_chamfer, &bore.neck_chamfer, &bore.far_chamfer];
    let head_cone = match &bore.head {
        Some(HoleHead::Countersink(cone)) => Some(cone),
        _ => None,
    };
    for cone in cones.into_iter().flatten().chain(head_cone) {
        let stated = usize::from(cone.diameter.is_some())
            + usize::from(cone.depth.is_some())
            + usize::from(cone.angle.is_some());
        if stated > 2 {
            error(
                findings,
                site.entity,
                crate::rule!(
                    "design.cone-states-diameter-depth-angle-states",
                    "a Cone states diameter, depth, and angle; it states at most two"
                ),
            );
        }
    }
    let head = match &bore.head {
        Some(
            HoleHead::Counterbore { diameter, .. }
            | HoleHead::Counterdrill { diameter, .. }
            | HoleHead::Spotface { diameter, .. },
        ) => diameter.as_ref(),
        Some(HoleHead::Countersink(cone)) => cone.diameter.as_ref(),
        _ => None,
    };
    if let (Some(bore_diameter), Some(head)) = (&bore.diameter, head) {
        site.bound(findings, |values| {
            (values.get(head)?.get() <= values.get(bore_diameter)?.get())
                .then(|| "a hole head's diameter does not exceed the bore diameter".to_owned())
        });
    }
}

fn check_thread_spec(site: Site<'_, '_>, spec: &ThreadSpec, findings: &mut Vec<Finding>) {
    site.bound(findings, |values| {
        let read = |diameter: Option<&Dimension<PositiveLength>>| {
            diameter
                .and_then(|diameter| values.get(diameter))
                .map(PositiveLength::get)
        };
        let minor = read(spec.minor_diameter.as_ref());
        let pitch = read(spec.pitch_diameter.as_ref());
        let major = read(spec.major_diameter.as_ref());
        let ordered = |low: Option<f64>, high: Option<f64>| match (low, high) {
            (Some(low), Some(high)) => low < high,
            _ => true,
        };
        (!(ordered(minor, pitch) && ordered(pitch, major) && ordered(minor, major)))
            .then(|| "thread diameters are not minor < pitch < major".to_owned())
    });
    if let Some(ThreadLength::ToElement { element, .. }) = &spec.length {
        check_face_edge_or_plane(site, "ThreadLength::ToElement.element", element, findings);
    }
}

fn check_face_edge_or_plane(
    site: Site<'_, '_>,
    field: &str,
    selection: &crate::design::selection::SetSelection,
    findings: &mut Vec<Finding>,
) {
    let allowed = |class| picks::is_edge(class) || picks::is_plane(class);
    if let Some(class) = picks::refused(selection, allowed) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.picks-resolves-faces-edges-planes",
                "{field} picks {class}; it resolves to faces, edges, or planes"
            ),
        );
    }
}

pub(super) fn check_thread(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    thread: &Thread,
    findings: &mut Vec<Finding>,
) {
    check_thread_spec(site, &thread.spec, findings);
    if let Some(start) = &thread.start {
        check_face_edge_or_plane(site, "Thread.start", start, findings);
    }
    let Some(faces) = picks::named(&thread.face) else {
        return;
    };
    let threaded_bore = |name: &TopoName| {
        match name {
        TopoName::Generated {
            feature,
            role: Some(GenerationRole::Hole(HoleFaceRole::BoreWall)),
            ..
        } => index.features.get(feature.as_str()).is_some_and(|f| {
            matches!(&f.definition.operation, FeatureOperation::Hole(hole) if hole.thread.is_some())
        }),
        _ => false,
    }
    };
    let only_bores = !faces.is_empty()
        && faces
            .iter()
            .all(|pick| matches!(&pick.target, PickTarget::Entity(name) if threaded_bore(name)));
    if only_bores {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.thread-selects-only-bore-faces-hole",
                "a Thread selects only bore faces of a hole whose thread is present"
            ),
        );
    }
}

pub(super) fn check_emboss(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    emboss: &Emboss,
    findings: &mut Vec<Finding>,
) {
    options::check_profile(site, "Emboss.profile", &emboss.profile, findings);
    options::check_targets(index, site, emboss.targets.as_ref(), findings);
}

pub(super) fn check_dome(site: Site<'_, '_>, dome: &Dome, findings: &mut Vec<Finding>) {
    if let Some(class) = picks::refused(&dome.faces, picks::is_face) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.dome-faces-picks-not-face",
                "Dome.faces picks {class}, not a face"
            ),
        );
    }
    if dome.points.is_some() && dome.height.is_some() {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.dome-points-states-height",
                "a Dome with points states a height"
            ),
        );
    }
}

pub(super) fn check_decal(site: Site<'_, '_>, decal: &Decal, findings: &mut Vec<Finding>) {
    if let Some(class) = picks::refused(&decal.faces, picks::is_face) {
        error(
            findings,
            site.entity,
            crate::rule!(
                "design.decal-faces-picks-not-face",
                "Decal.faces picks {class}, not a face"
            ),
        );
    }
}
