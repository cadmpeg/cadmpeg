// SPDX-License-Identifier: Apache-2.0
//! Fillets, chamfers, thicknesses, and drafts stated from the records their
//! properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{InputRole, PlaneValue, PostStep, Relation, Subject};
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Chamfer, ChamferSet, ChamferSize, Draft, DraftAngle, DraftSet, FaceMeeting,
    Fillet, FilletSection, FilletSet, FilletSize, ShellFeature,
};
use cadmpeg_ir::design::ops::shared::OffsetJoin;
use cadmpeg_ir::design::options::{NativeOptions, Thickness, WallSide};
use cadmpeg_ir::design::selection::SetSelection;
use cadmpeg_ir::scalar::PositiveLength;

use crate::design::dressup::{
    ReadChamfer, ReadChamferSize, ReadDraft, ReadFillet, ReadOffsetJoin, ReadOffsetMode,
    ReadPullSource, ReadThickness, ThicknessClass,
};
use crate::design::operand::{ReadEdges, ReadFaces, ReadSelection};

use super::{
    kinds, name_pick, named_pick, pick, unread, Construction, ConstructionInput, Dimension,
    EntityRef, FeatureOperation, InputReference, LossNote, MemberOrder, Members, NameKind,
    NativeOption, Picked, Picks, RuleTerm, Selection, SelectionRule, Stating,
};

/// The design fillet of `read`, and whether a stored operand is not in it.
pub(super) fn fillet(
    read: &ReadFillet,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut dropped = Vec::new();
    let set = FilletSet::Edges {
        edges: edges(&read.edges, stating, &mut dropped),
        section: FilletSection {
            size: Some(FilletSize::Radius(stating.dimension(
                "Radius",
                read.radius,
                read.radius.get(),
            ))),
            profile: None,
            weight: None,
        },
        spine: None,
        hold: [None, None],
    };
    stating.note(&dropped, losses);
    let operation = FeatureOperation::Fillet(Box::new(Fillet {
        sets: vec![set],
        controls: BlendControls::default(),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    (operation, false)
}

/// The design chamfer of `read`, and whether a stored operand is not in it.
pub(super) fn chamfer(
    read: &ReadChamfer,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut dropped = Vec::new();
    let length = |name: &str, v: PositiveLength| stating.dimension(name, v, v.get());
    let size = match read.size {
        ReadChamferSize::Distance(distance) => ChamferSize::Distance(length("Size", distance)),
        ReadChamferSize::Distances { first, second } => ChamferSize::Distances {
            first: Some(length("Size", first)),
            second: Some(length("Size2", second)),
        },
        ReadChamferSize::DistanceAngle { distance, angle } => ChamferSize::DistanceAngle {
            distance: Some(length("Size", distance)),
            angle: Some(stating.dimension("Angle", angle, angle.get())),
        },
    };
    let sets = chamfer_sets(
        &read.edges,
        read.against.as_deref(),
        &size,
        read.flip,
        stating,
        &mut dropped,
    );
    let mut native_options = NativeOptions::new();
    if read.flip && sets.iter().any(|set| set.flip.is_none()) {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:FlipDirection"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
    }
    stating.note(&dropped, losses);
    let operation = FeatureOperation::Chamfer(Box::new(Chamfer {
        sets,
        controls: BlendControls::default(),
        native_options,
        source_settings: BTreeMap::new(),
    }));
    (operation, false)
}

/// The sets of a chamfer of `size` on the edges of `read`: one set, or, where
/// its two sizes differ, one for each direction that the first face goes along
/// its edges in. `flip` exchanges the two faces. The set states no side where
/// `against`, the direction at each edge, is not known.
pub(super) fn chamfer_sets(
    read: &ReadEdges,
    against: Option<&[bool]>,
    size: &ChamferSize,
    flip: bool,
    stating: &Stating<'_>,
    dropped: &mut Vec<&'static str>,
) -> Vec<ChamferSet> {
    let set = |edges, flip: Option<bool>| ChamferSet {
        edges,
        size: Some(size.clone()),
        reference: None,
        flip: flip.map(Dimension::Literal),
        measure: None,
    };
    if matches!(size, ChamferSize::Distance(_)) {
        return vec![set(edges(read, stating, dropped), Some(flip))];
    }
    let sides = against.and_then(|against| Some((against, *against.first()?)));
    let Some((against, first)) = sides else {
        dropped.push("face that the first size of the chamfer is on");
        return vec![set(edges(read, stating, dropped), None)];
    };
    [first, !first]
        .into_iter()
        .filter(|side| against.contains(side))
        .filter_map(|side| {
            let part = read.filtered(|place| against.get(place) == Some(&side))?;
            Some(set(edges(&part, stating, dropped), Some(flip != side)))
        })
        .collect()
}

/// The design shell of `read`, and whether a stored operand is not in it. A
/// `PartDesign` thickness shells its base feature. A Part thickness shells the
/// object its faces are in.
pub(super) fn thickness(
    read: &ReadThickness,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut dropped = Vec::new();
    let selection = &read.faces.selection;
    let bodies = match (read.class, selection.links.as_slice()) {
        (ThicknessClass::Part, [Some(link)]) => stating
            .target(link)
            .and_then(|target| Members::new(vec![pick(target, None)]).ok())
            .map(|picks| stating.selection(Some(picks), selection)),
        _ => None,
    };
    // A positive length is not bound to the negation of a parameter.
    let value = read.wall().map(|wall| {
        if read.value.get() > 0.0 {
            stating.dimension("Value", wall, wall.get())
        } else {
            dropped.push("thickness parameter relationship");
            Dimension::Literal(wall)
        }
    });
    let operation = FeatureOperation::Shell(Box::new(ShellFeature {
        bodies,
        removed: faces(&read.faces, stating, &mut dropped),
        thickness: Some(Thickness::OneSide {
            value,
            side: Some(if read.outward() {
                WallSide::Outside
            } else {
                WallSide::Inside
            }),
        }),
        faces: Vec::new(),
        join: Some(offset_join(read.join)),
        face_meeting: read.intersection.map(face_meeting),
        native_options: BTreeMap::new(),
        source_settings: offset_settings(read.mode, read.self_intersection, stating),
    }));
    stating.note(&dropped, losses);
    (operation, false)
}

/// The corner law of an offset. Open CASCADE runs a tangent join on to the
/// intersection of the neighbours.
pub(super) fn offset_join(join: ReadOffsetJoin) -> OffsetJoin {
    match join {
        ReadOffsetJoin::Arc => OffsetJoin::Round,
        ReadOffsetJoin::Tangent | ReadOffsetJoin::Intersection => OffsetJoin::Sharp,
    }
}

pub(super) fn face_meeting(intersection: bool) -> FaceMeeting {
    if intersection {
        FaceMeeting::All
    } else {
        FaceMeeting::Neighbours
    }
}

/// The settings of an offset that its modeler stores and never reads.
pub(super) fn offset_settings(
    mode: Option<ReadOffsetMode>,
    self_intersection: Option<bool>,
    stating: &Stating<'_>,
) -> NativeOptions {
    let mode = mode.map(|mode| {
        let mode = match mode {
            ReadOffsetMode::Skin => 0,
            ReadOffsetMode::Pipe => 1,
            ReadOffsetMode::RectoVerso => 2,
        };
        (
            cadmpeg_ir::codec_name!("fcstd:Mode"),
            NativeOption::Integer(Dimension::Literal(mode)),
        )
    });
    let self_intersection = self_intersection.map(|allowed| {
        (
            cadmpeg_ir::codec_name!("fcstd:SelfIntersection"),
            NativeOption::Bool(stating.flag("SelfIntersection", allowed)),
        )
    });
    mode.into_iter().chain(self_intersection).collect()
}

/// The design draft of `read`, and whether a stored operand is not in it.
pub(super) fn draft(
    read: &ReadDraft,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let input = |relation, selection: &ReadSelection| ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation,
        }),
        reference: Some(InputReference::Picks(stating.ordered_selection(selection))),
        value: None,
        reversed: None,
    };
    let neutral_resolved = read.neutral_plane.and_then(|(origin, normal)| {
        Some(PlaneValue {
            origin,
            normal,
            x_axis: super::across(normal)?,
        })
    });
    let neutral = Construction::<kinds::Plane> {
        inputs: vec![input(Relation::Coincident, &read.neutral)],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: neutral_resolved,
        resolved_in: BTreeMap::new(),
    };
    let (relation, source) = match &read.pull_source {
        ReadPullSource::NeutralPlane => (Relation::Perpendicular, &read.neutral),
        ReadPullSource::Link(selection) => (Relation::Parallel, selection),
    };
    let pull = Construction::<kinds::Direction> {
        inputs: vec![input(relation, source)],
        after: if read.reversed {
            vec![PostStep::Flip(stating.flag("Reversed", true))]
        } else {
            Vec::new()
        },
        solution: None,
        mode: None,
        resolved: read.pull.map(|direction| {
            if read.reversed {
                direction.reversed()
            } else {
                direction
            }
        }),
        resolved_in: BTreeMap::new(),
    };
    let mut dropped = Vec::new();
    let faces = faces(&read.faces, stating, &mut dropped);
    stating.note(&dropped, losses);
    let operation = FeatureOperation::Draft(Box::new(Draft {
        sets: vec![DraftSet {
            faces: Some(faces),
            fixed: None,
            angle: Some(DraftAngle::One(stating.dimension(
                "Angle",
                read.angle,
                read.angle.get(),
            ))),
        }],
        pull: Some(pull),
        neutral: Some(neutral),
        parting: None,
        steps: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    (operation, false)
}

/// The faces a selection names. A link that names an object and no face of it
/// selects no face, so the selection is unread.
fn faces(read: &ReadFaces, stating: &Stating<'_>, dropped: &mut Vec<&'static str>) -> SetSelection {
    let selection = &read.selection;
    let whole = selection
        .links
        .iter()
        .flatten()
        .any(|link| link.subelements.is_empty());
    let picks = if whole {
        None
    } else {
        stating.named(selection).and_then(|mut picks| {
            let faces = read.resolved.iter().cloned().map(EntityRef::Face);
            stating.resolve(selection, &mut picks, faces.collect());
            Members::new(picks).ok()
        })
    };
    if picks.is_none() {
        dropped.push("selected faces");
    }
    stating.selection(picks, selection)
}

pub(super) fn edges<O: MemberOrder>(
    read: &ReadEdges,
    stating: &Stating<'_>,
    dropped: &mut Vec<&'static str>,
) -> Selection<O> {
    match read {
        ReadEdges::All(base) => {
            let held = base.as_ref().and_then(|base| {
                Some((
                    stating.place_of(&stating.anchor, base),
                    all_edges(base, stating)?,
                ))
            });
            let Some((at, picks)) = held else {
                dropped.push("all edges of base");
                return unread(None, &stating.anchor);
            };
            Selection {
                at,
                picks,
                native: None,
            }
        }
        ReadEdges::Named {
            base,
            numbers,
            resolved,
        } => {
            let numbers = numbers.as_ref();
            let picks = named_edges(base, numbers.map(|(_, numbers)| &numbers[..]), stating);
            let entities = resolved.iter().cloned().map(EntityRef::Edge).collect();
            let held = picks.and_then(|mut picks| {
                let held = stating.resolve(base, &mut picks, entities);
                Some((Members::new(picks).ok()?, held))
            });
            let Some((picks, held)) = held else {
                dropped.push("selected edges");
                return unread(Some(&base.property), &stating.anchor);
            };
            if !held && !resolved.is_empty() {
                dropped.push("resolved edge identities");
            }
            let mut names = vec![base.property.clone()];
            names.extend(numbers.map(|(property, _)| property.clone()));
            Selection {
                at: stating.place_of(&stating.anchor, base),
                picks: Picks::Named(picks),
                native: names.try_into().ok(),
            }
        }
    }
}

/// Every edge of the one object `base` links.
fn all_edges<O: MemberOrder>(base: &ReadSelection, stating: &Stating<'_>) -> Option<Picks<O>> {
    let [Some(link)] = base.links.as_slice() else {
        return None;
    };
    let target = link.target.as_ref()?.feature();
    let at = stating.place_of(&stating.anchor, base);
    let seed = if stating.is_unheld(&at, target) {
        stating.name_of(target)?
    } else {
        pick(stating.result(target)?, None)
    };
    Some(Picks::Rule {
        terms: vec![RuleTerm {
            rule: SelectionRule::Of {
                kind: NameKind::Edge,
            },
            seeds: Members::new(vec![seed]).unwrap_or_default(),
            propagation: None,
        }],
        excluded: Vec::new(),
        resolved: None,
    })
}

/// The edges that the sub-elements of `base` name, or that `numbers` counts
/// on the object it links.
fn named_edges(
    base: &ReadSelection,
    numbers: Option<&[i32]>,
    stating: &Stating<'_>,
) -> Option<Vec<Picked>> {
    let at = stating.place_of(&stating.anchor, base);
    let mut picks = Vec::new();
    for link in &base.links {
        let link = link.as_ref()?;
        let owner = stating.owner(link)?;
        let unheld = stating.is_unheld(&at, link.target.as_ref()?.feature());
        if unheld {
            stating.named_only.set(true);
        }
        let named = |name: &str| {
            if unheld {
                name_pick(&link.object, Some(name))
            } else {
                named_pick(owner.clone(), name)
            }
        };
        match numbers {
            Some(numbers) => {
                if !link.subelements.is_empty() {
                    return None;
                }
                for number in numbers {
                    if *number <= 0 {
                        return None;
                    }
                    picks.push(named(&format!("Edge{number}"))?);
                }
            }
            None => {
                for name in &link.subelements {
                    picks.push(named(name)?);
                }
            }
        }
    }
    (!picks.is_empty()).then_some(picks)
}
