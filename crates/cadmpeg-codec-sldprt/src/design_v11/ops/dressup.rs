// SPDX-License-Identifier: Apache-2.0
//! Fillets, chamfers, shells, drafts, domes and wraps.
//!
//! The dimensions of the record are the sizes: the radius of a fillet, and
//! the setbacks or the setback and the angle of a chamfer, told apart by
//! their text. The edges and the faces are the vectors its lane stores.

use std::collections::BTreeMap;

use cadmpeg_core::text::decimal_number;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Chamfer, ChamferSet, ChamferSize, ConicShape, Dome, Draft, DraftAngle,
    DraftSet, Emboss, EmbossEffect, EmbossMapping, FaceSide, Fillet, FilletProfile, FilletSection,
    FilletSet, FilletSize, RoundSide, ShellFeature, StationAt, Stations, ValueStation,
};
use cadmpeg_ir::design::options::Thickness;
use cadmpeg_ir::design::selection::{
    MemberOrder, Members, OrderedSelection, Picked, Picks, RuleTerm, Selection, SelectionRule,
    SetSelection,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{
    Angle, Fraction, InteriorAngle, NonNegativeLength, PositiveLength, SlopeAngle,
};

use super::super::break_corner;
use super::super::read::selections::{Stored, StoredEdges};
use super::sizes::{Value, ANGLE, LENGTH, REAL};
use super::{picks, Reader};
use crate::carchive::reader::WalkedEntity;
use crate::history::literals::parse_angle_rad;
use crate::history::project::modify::variable_fillet;
use crate::resolved_features::drafts::DraftAnchor;
use crate::resolved_features::projections::RadiusStation;
use crate::sole;

pub(super) fn fillet(mut reader: Reader<'_>) -> FeatureOperation {
    let context = reader.context;
    let stored = context.read.edges(reader.record);
    let faces = context.read.faces(reader.record);
    let radii = radius_sets(&mut reader);
    let sets = match (&stored, &faces[..]) {
        _ if radii.is_some() => radii.unwrap_or_default(),
        (None, [center, first, second]) if reader.record.parameters.is_empty() => {
            vec![FilletSet::FullRound {
                center: round(&mut reader, center),
                first: RoundSide::Faces(round(&mut reader, first)),
                second: RoundSide::Faces(round(&mut reader, second)),
            }]
        }
        (Some(stored), _) if !stored.radii.is_empty() => variable_sets(&mut reader, stored),
        (stored, _) => vec![walked_faces(&mut reader).unwrap_or_else(|| {
            // The scan of the lane reads the edges alone, and can read one edge
            // twice, once without its faces.
            let unnamed = stored.as_ref().is_some_and(|stored| {
                let mut edges = stored.edges.iter();
                edges.any(|edge| reader.bounded(edge).is_none())
            });
            let walked = (unnamed || rounds_faces(&reader)).then(|| walked_edges(&mut reader));
            let edges = walked
                .flatten()
                .or_else(|| {
                    let stored = stored.as_ref()?;
                    reader.edges(&stored.edges, &stored.native)
                })
                .or_else(|| walked_edges(&mut reader))
                .unwrap_or_else(|| reader.unread_picks("the edges"));
            let (size, profile) = fillet_section(&mut reader);
            edge_set(edges, size, profile)
        })],
    };
    FeatureOperation::Fillet(Box::new(Fillet {
        sets,
        controls: BlendControls::default(),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

/// The size and the profile of a fillet of one radius.
fn fillet_section(reader: &mut Reader<'_>) -> (Option<FilletSize>, Option<FilletProfile>) {
    let (radius, ratio) = fillet_dimensions(reader);
    let size = radius_size(reader, radius);
    let profile = ratio.and_then(|name| conic_profile(reader, name));
    (size, profile)
}

/// The set of a face fillet or of a full round. Its object has three lists: the
/// faces of the two sides and the hold lines, or the center faces and the faces
/// of the two sides. A fillet of edges has more lists.
fn walked_faces(reader: &mut Reader<'_>) -> Option<FilletSet> {
    let lists = reader.context.read.fillet_lists(reader.record)?;
    let [first, second, third] = lists[..] else {
        return None;
    };
    let face = |member: &Option<WalkedEntity>| matches!(member, Some(WalkedEntity::Face(_)));
    if !first.iter().any(face) || !second.iter().any(face) {
        return None;
    }
    let mut side = |members: &[Option<WalkedEntity>], clause: &'static str| {
        let faces = members.iter().map(|member| match member {
            Some(face @ WalkedEntity::Face(_)) => reader.entity(face),
            _ => None,
        });
        match picks::named(faces.collect::<Vec<_>>().into_iter()) {
            Some(faces) => reader.selection(faces),
            None => reader.unread_picks(clause),
        }
    };
    if third.iter().any(face) {
        let [center, first, second] =
            [first, second, third].map(|members| side(members, "a face of a full round"));
        return Some(FilletSet::FullRound {
            center,
            first: RoundSide::Faces(first),
            second: RoundSide::Faces(second),
        });
    }
    let [first, second] =
        [first, second].map(|members| side(members, "the faces of a face fillet"));
    if !third.is_empty() {
        reader.unread("the hold lines of a face fillet");
    }
    let (size, profile) = fillet_section(reader);
    let side = |faces| FaceSide { faces, hold: None };
    Some(FilletSet::Faces {
        first: side(first),
        second: Box::new(side(second)),
        section: FilletSection {
            size,
            profile,
            weight: None,
        },
        spine: None,
        near: None,
        trim: None,
    })
}

/// The edges that the first object list of a fillet names, and the edges of the
/// faces that its second list names. The last list holds the radii;
/// the lists between them are empty.
fn walked_edges(reader: &mut Reader<'_>) -> Option<OrderedSelection> {
    let lists = reader.context.read.fillet_lists(reader.record)?;
    let [edges, faces, others @ .., _] = &lists[..] else {
        return None;
    };
    if others.len() < 2 || others.iter().any(|list| !list.is_empty()) {
        return None;
    }
    listed_edges(reader, edges, faces)
}

/// The selection of the `edges` and of the edges of the `faces` that the object
/// lists of a feature name.
fn listed_edges<O: MemberOrder>(
    reader: &mut Reader<'_>,
    edges: &[Option<WalkedEntity>],
    faces: &[Option<WalkedEntity>],
) -> Option<Selection<O>> {
    let edges = edges.iter().map(|member| match member {
        Some(edge) if edge.is_edge() => reader.entity(edge),
        _ => None,
    });
    let faces = faces.iter().map(|member| match member {
        Some(face @ WalkedEntity::Face(_)) => reader.entity(face),
        _ => None,
    });
    let edges = edges.collect::<Option<Vec<_>>>()?;
    let faces = faces.collect::<Option<Vec<_>>>()?;
    if faces.is_empty() {
        let edges = picks::named(edges.into_iter().map(Some))?;
        return Some(reader.selection(edges));
    }
    let of = SelectionRule::Of {
        kind: NameKind::Edge,
    };
    let mut terms = Vec::new();
    for (rule, picks) in [(SelectionRule::Explicit, edges), (of, faces)] {
        if !picks.is_empty() {
            terms.push(RuleTerm {
                rule,
                seeds: Members::new(picks).ok()?,
                propagation: None,
            });
        }
    }
    Some(reader.selection(Picks::Rule {
        terms,
        excluded: Vec::new(),
        resolved: None,
    }))
}

/// The sets of a fillet of edges that gives each edge its own radius object,
/// one set for each radius dimension, in stream order. `None` where the edges
/// share one dimension, or where an edge of the fillet has no name or no
/// radius object.
fn radius_sets(reader: &mut Reader<'_>) -> Option<Vec<FilletSet>> {
    let radii = reader.context.read.edge_radii(reader.record);
    let lists = reader.context.read.fillet_lists(reader.record)?;
    let [edges, others @ .., last] = &lists[..] else {
        return None;
    };
    if others.len() < 3 || others.iter().any(|list| !list.is_empty()) {
        return None;
    }
    if [edges.len(), last.len()] != [radii.len(); 2] {
        return None;
    }
    let mut groups: Vec<(&str, Vec<Picked>)> = Vec::new();
    for radius in radii {
        let edge = radius.edge.as_ref();
        let edge = edge.filter(|edge| edge.is_edge())?;
        let picked = reader.entity(edge)?;
        let name = radius.name.as_str();
        match groups.iter_mut().find(|(group, _)| *group == name) {
            Some((_, picks)) => picks.push(picked),
            None => groups.push((name, vec![picked])),
        }
    }
    let known = |(name, _): &(&str, Vec<Picked>)| reader.holds(name, &LENGTH);
    if groups.len() < 2 || !groups.iter().all(known) {
        return None;
    }
    let mut picks = Vec::new();
    for (name, group) in groups {
        picks.push((name, picks::named(group.into_iter().map(Some))?));
    }
    // One conic ratio shapes the section of every set.
    let ratio = reader.dimensions().into_iter().find(|name| {
        picks.iter().all(|(radius, _)| radius != name) && conic_rho(reader, name).is_some()
    });
    let profile = ratio.and_then(|name| conic_profile(reader, name));
    let sets = picks.into_iter().map(|(name, picks)| {
        let edges = reader.selection(picks);
        let size = radius_size(reader, Some(name));
        edge_set(edges, size, profile.clone())
    });
    Some(sets.collect())
}

/// Whether the second object list of a fillet of edges selects faces.
fn rounds_faces(reader: &Reader<'_>) -> bool {
    let lists = reader.context.read.fillet_lists(reader.record);
    lists.is_some_and(|lists| matches!(&lists[..], [_, faces, _, _, ..] if !faces.is_empty()))
}

/// The face `stored` of a full round.
fn round(reader: &mut Reader<'_>, stored: &Stored<'_>) -> SetSelection {
    reader
        .faces([stored])
        .unwrap_or_else(|| reader.unread_picks("a face of a full round"))
}

fn edges<O: MemberOrder>(
    reader: &mut Reader<'_>,
    stored: Option<&StoredEdges<'_>>,
) -> Selection<O> {
    stored
        .and_then(|stored| reader.edges(&stored.edges, &stored.native))
        .unwrap_or_else(|| reader.unread_picks("the edges"))
}

fn edge_set(
    edges: OrderedSelection,
    size: Option<FilletSize>,
    profile: Option<FilletProfile>,
) -> FilletSet {
    FilletSet::Edges {
        edges,
        section: FilletSection {
            size,
            profile,
            weight: None,
        },
        spine: None,
        hold: [None, None],
    }
}

/// The size that a fillet of one radius states and the decoder does not read.
const FILLET_RADIUS: &str = "the radius of a fillet";

/// The size that a variable-radius fillet states and the decoder does not
/// read: a radius and a place for each of its controls.
const VARIABLE_FILLET_LAW: &str = "the radius at each control of a variable-radius fillet";

/// Charge the size of `reader`'s fillet that the decoder does not read.
fn unread_size(reader: &mut Reader<'_>) {
    let operand = if variable_fillet(reader.record) {
        VARIABLE_FILLET_LAW
    } else {
        FILLET_RADIUS
    };
    reader.unread(operand);
}

/// The radius of a fillet of one radius, from the dimension `name`.
fn radius_size(reader: &mut Reader<'_>, name: Option<&str>) -> Option<FilletSize> {
    let radius = name
        .and_then(|name| reader.named_size(name, &LENGTH, PositiveLength::new))
        .map(FilletSize::Radius);
    if radius.is_none() {
        unread_size(reader);
    }
    radius
}

/// The sets of a variable fillet, one for each group of edges that share the
/// dimensions of their radii.
fn variable_sets(reader: &mut Reader<'_>, stored: &StoredEdges<'_>) -> Vec<FilletSet> {
    let sets = stored.radii.iter().map(|group| {
        let radii = &group.stations;
        let edges = group.edges.iter().map(|&edge| &stored.edges[edge]);
        let edges = reader
            .edges(edges, &stored.native)
            .unwrap_or_else(|| reader.unread_picks("the edges"));
        let points = radii
            .iter()
            .map(|station| value_station(reader, station))
            .collect::<Option<Vec<_>>>();
        if points.is_none() {
            unread_size(reader);
        }
        let faces = group.start.as_ref();
        let meeting = faces.and_then(|faces| reader.meeting(faces));
        let chain_start = meeting.or_else(|| {
            let station = radii.first()?;
            let vertex = station.vertex.as_ref()?;
            let identity = serde_json::to_string(vertex).ok()?;
            let name = format!("sldprt:feature-input:vertex-reference:{identity}");
            let picked = picks::text(&name, None)?;
            let named = picks::named(std::iter::once(Some(picked)))?;
            Some(reader.selection(named))
        });
        let size = points.map(|points| {
            FilletSize::Variable(Stations {
                points,
                law: None,
                chain_start,
            })
        });
        edge_set(edges, size, None)
    });
    sets.collect()
}

/// The dimension that states the radius of a fillet of one radius and the
/// dimension that states the conic ratio of its section. The radius is `D1`
/// among several dimensions, and the fillet's only dimension otherwise. A
/// fillet that names no `D1` states its radius in its one dimension that is
/// not the ratio. The ratio is never the radius: a radius keeps its length
/// when its text is the radius display.
fn fillet_dimensions<'a>(reader: &mut Reader<'a>) -> (Option<&'a str>, Option<&'a str>) {
    let dimensions = reader.dimensions();
    let mut radius = match dimensions[..] {
        [name] => Some(name),
        _ if variable_fillet(reader.record) => None,
        _ => dimensions.iter().copied().find(|name| *name == "D1"),
    };
    if radius.is_none() {
        let remaining = dimensions
            .iter()
            .copied()
            .filter(|name| conic_rho(reader, name).is_none())
            .collect::<Vec<_>>();
        if let [name] = remaining[..] {
            radius = Some(name);
            reader.radius_from_remaining();
        }
    }
    let ratio = dimensions
        .iter()
        .copied()
        .find(|name| Some(*name) != radius && conic_rho(reader, name).is_some());
    (radius, ratio)
}

/// The conic ratio that the dimension `name` states.
fn conic_profile(reader: &mut Reader<'_>, name: &str) -> Option<FilletProfile> {
    let number = conic_rho(reader, name)?;
    let rho = reader.bind(name, &REAL, Fraction::new(number));
    if let Some(Dimension::Parameter(parameter)) = &rho {
        reader.out.conic_ratio.push(parameter.clone());
    }
    Some(FilletProfile::Conic(ConicShape::Rho { rho }))
}

fn conic_rho(reader: &Reader<'_>, name: &str) -> Option<f64> {
    reader
        .record
        .parameters
        .get(name)
        .and_then(|text| crate::history::literals::conic_rho_number(text))
}

fn value_station(
    reader: &mut Reader<'_>,
    station: &RadiusStation,
) -> Option<ValueStation<NonNegativeLength>> {
    let radius = NonNegativeLength::from(station.radius);
    Some(ValueStation {
        at: StationAt::Parameter {
            along: Along::Chain {},
            fraction: Some(Dimension::Literal(Fraction::new(station.position)?)),
        },
        value: reader.bind(&station.dimension, &LENGTH, Some(radius)),
    })
}

/// The faces that a shell removes. The scan of the lane does not read the list
/// of a face that wraps the list of another face; the archive walk does.
fn removed_faces(reader: &mut Reader<'_>) -> SetSelection {
    let walked = match &reader.context.read.faces(reader.record)[..] {
        [face] if face.hops.len() != 1 => reader.context.read.object_face(reader.record),
        _ => None,
    };
    let named = walked.and_then(|list| reader.named_face(&list));
    match named.and_then(|face| picks::named(std::iter::once(Some(face)))) {
        Some(face) => reader.selection(face),
        None => reader.stored_faces("the faces a shell removes"),
    }
}

pub(super) fn shell(mut reader: Reader<'_>) -> FeatureOperation {
    reader.unread("the side of a shell");
    FeatureOperation::Shell(Box::new(ShellFeature {
        bodies: None,
        removed: removed_faces(&mut reader),
        thickness: Some(Thickness::OneSide {
            value: reader.size(&LENGTH, PositiveLength::new, "the thickness of a shell"),
            side: None,
        }),
        faces: Vec::new(),
        join: None,
        face_meeting: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

/// A draft: its angle, and the drafted faces, the neutral plane or the
/// parting element and the pull direction that its lane stores.
pub(super) fn draft(mut reader: Reader<'_>) -> FeatureOperation {
    let outward = reader.record.properties.get("Outward");
    let unread_outward = outward.is_some_and(|value| {
        let value = value.trim();
        value != "0" && !value.eq_ignore_ascii_case("false")
    });
    if unread_outward {
        reader.unread("the outward direction of a draft");
    }
    let context = reader.context;
    let stored = context.read.objects.drafts.get(&reader.record.id);
    if stored.is_some_and(|stored| stored.roles_assumed) {
        reader.out.draft_roles.push(reader.feature.id.clone());
    }
    // A pull-normal alignment stores no face records. An empty path list
    // would become a named selection and drop the unread loss.
    let faces = stored
        .filter(|stored| !stored.faces.is_empty())
        .and_then(|stored| reader.faces(&context.read.paths(&stored.faces)))
        .unwrap_or_else(|| reader.unread_picks("the faces of a draft"));
    let mut neutral = None;
    let mut parting = None;
    match stored.and_then(|stored| stored.anchor.as_ref()) {
        Some(DraftAnchor::NeutralPlane(path)) => {
            let plane = reader.faces(&context.read.paths(std::slice::from_ref(path)));
            neutral = plane.map(picks::coincident);
        }
        Some(DraftAnchor::PartingTool(paths)) => {
            parting = reader.faces(&context.read.paths(paths));
        }
        None => {}
    }
    if neutral.is_none() && parting.is_none() {
        reader.unread("the neutral plane or the parting element of a draft");
    }
    let pull = stored.map(|stored| {
        let mut pull = reader.unread_construction("the pull reference of a draft");
        pull.resolved = Some(stored.pull_direction);
        pull
    });
    let angle = if unread_outward {
        None
    } else {
        reader.size(&ANGLE, SlopeAngle::new, "the angle of a draft")
    };
    FeatureOperation::Draft(Box::new(Draft {
        sets: vec![DraftSet {
            faces: Some(faces),
            fixed: None,
            angle: angle.map(DraftAngle::One),
        }],
        pull,
        neutral,
        parting,
        steps: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

pub(super) fn dome(mut reader: Reader<'_>) -> FeatureOperation {
    reader.unread("the side and the form of a dome");
    FeatureOperation::Dome(Box::new(Dome {
        faces: reader.stored_faces("the faces of a dome"),
        height: reader.size(&LENGTH, NonNegativeLength::new, "the height of a dome"),
        concave: None,
        shape: None,
        direction: None,
        points: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

pub(super) fn wrap(mut reader: Reader<'_>) -> FeatureOperation {
    reader.unread("the effect and the depth of a wrap");
    FeatureOperation::Emboss(Box::new(Emboss {
        profile: reader.unread_picks("the sketch of a wrap"),
        effect: EmbossEffect::Native(cadmpeg_core::nonblank_literal!("sldprt:wrap")),
        face: Some(reader.stored_faces("the face of a wrap")),
        mapping: Some(EmbossMapping::Wrap),
        direction: None,
        targets: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

/// The edges that a chamfer selects: those that the scan of the lane reads, and
/// where one of them has no name, those of the first object list of the chamfer
/// and of the faces of the second. An edge of that list can be the one that a
/// distance is measured on, so the listed edges come with the faces beside them;
/// `None` where the scan gives the edges.
fn chamfered_edges<'a>(
    reader: &mut Reader<'a>,
    stored: Option<&(StoredEdges<'_>, bool)>,
) -> (SetSelection, Option<Vec<Stored<'a>>>) {
    let named = stored.is_some_and(|(stored, _)| {
        let mut edges = stored.edges.iter();
        edges.all(|edge| reader.bounded(edge).is_some())
    });
    if !named {
        let lists = reader.context.read.fillet_lists(reader.record);
        if let Some([edges, faces, []]) = lists.as_deref() {
            if let Some(picks) = listed_edges(reader, edges, faces) {
                let beside = edges.iter().map(|edge| match edge {
                    Some(WalkedEntity::Edge(hops)) => Some(Stored {
                        hops,
                        path: String::new(),
                        owner: None,
                        producers: &[],
                    }),
                    _ => None,
                });
                // The edges of a listed face are not listed.
                let beside = beside.collect::<Option<Vec<_>>>();
                let beside = beside.filter(|_| faces.is_empty());
                return (picks, Some(beside.unwrap_or_default()));
            }
        }
    }
    if stored.is_some_and(|(_, record_edges)| *record_edges) {
        let chamfer = reader.feature.id.clone();
        reader.out.chamfer_record_edges.push(chamfer);
    }
    (edges(reader, stored.map(|(stored, _)| stored)), None)
}

pub(super) fn chamfer(mut reader: Reader<'_>) -> FeatureOperation {
    let stored = reader.context.read.chamfer_edges(reader.record);
    let (edges, listed) = chamfered_edges(&mut reader, stored.as_ref());
    let (size, setback) = chamfer_size(&mut reader);
    let reference = setback.and_then(|setback| {
        let stored = stored.as_ref().map(|(stored, _)| &stored.edges[..]);
        let stored = listed.as_deref().or(stored).unwrap_or_default();
        let reference = (!stored.is_empty()).then(|| {
            chamfer_reference(&mut reader, &setback, stored)
                .or_else(|| shown_reference(&mut reader, size.as_ref(), stored))
        });
        let reference = reference.flatten();
        if reference.is_none() {
            reader.unread("the reference face and the flip of a chamfer");
        }
        reference
    });
    FeatureOperation::Chamfer(Box::new(Chamfer {
        sets: vec![ChamferSet {
            edges,
            size,
            flip: reference.is_some().then_some(Dimension::Literal(false)),
            reference,
            measure: None,
        }],
        controls: BlendControls::default(),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

/// A break corner, or what its record does not state: the edges that its edge
/// objects name by two bounding faces, and its one length.
pub(super) fn break_corner(mut reader: Reader<'_>) -> Result<FeatureOperation, &'static str> {
    let context = reader.context;
    let stored = context
        .read
        .edges(reader.record)
        .ok_or("its records name no corner edge")?;
    let corners = reader
        .bounded_edges(&stored.edges, &stored.native)
        .ok_or("a corner edge names no two bounding faces")?;
    let dimensions = reader.dimensions();
    let [name] = dimensions[..] else {
        return Err("it has no single size");
    };
    let size = reader
        .named_size(name, &LENGTH, PositiveLength::new)
        .ok_or("its size is not a positive length")?;
    Ok(break_corner::operation(corners, size))
}

/// The size of a chamfer by the kinds of its dimensions: one length is the
/// distance on both faces, a length and an angle a distance and an angle, two
/// lengths the first and the second distance, `D<n>` with the lower `n`
/// first, else in record order. A size of two dimensions comes with the name of the distance on
/// the reference face.
fn chamfer_size(reader: &mut Reader<'_>) -> (Option<ChamferSize>, Option<String>) {
    let dimensions = reader.dimensions();
    let held = |kind| {
        let names = dimensions.iter().copied();
        names
            .filter(|name| reader.holds(name, kind))
            .collect::<Vec<_>>()
    };
    let (angles, lengths) = (held(&ANGLE), held(&LENGTH));
    let mut setback = None;
    let size = match (&dimensions[..], &angles[..], &lengths[..]) {
        ([name], [], _) => reader
            .named_size(name, &LENGTH, PositiveLength::new)
            .map(ChamferSize::Distance),
        ([first, second], [angle], _) => {
            let distance = if first == angle { second } else { first };
            setback = Some((*distance).to_owned());
            let distance = reader.named_size(distance, &LENGTH, PositiveLength::new);
            let angle = reader.named_size(angle, &ANGLE, InteriorAngle::new);
            (distance.is_some() && angle.is_some())
                .then_some(ChamferSize::DistanceAngle { distance, angle })
        }
        ([_, _], [], [first, second]) => {
            let (order, stored) = match [first, second].map(|name| numbered(name)) {
                [Some(one), Some(other)] if one > other => ([second, first], false),
                [Some(one), Some(other)] if one < other => ([first, second], false),
                _ => ([first, second], true),
            };
            setback = Some((*order[0]).to_owned());
            let [first, second] =
                order.map(|name| reader.named_size(name, &LENGTH, PositiveLength::new));
            let size = (first.is_some() && second.is_some())
                .then_some(ChamferSize::Distances { first, second });
            if stored && size.is_some() {
                reader.out.chamfer_orders.push(reader.feature.id.clone());
            }
            size
        }
        _ => None,
    };
    if size.is_none() {
        reader.unread("the size of a chamfer");
    }
    let setback = setback.filter(|_| size.is_some());
    (size, setback)
}

/// Which of the two faces of a chamfered edge is the reference face, where each entry of `holds`
/// says whether the face that carries the edge holds the setback point too. One face holds it. A
/// face that the solid does not show is told by the other.
fn reference_side(holds: [Option<bool>; 2]) -> Option<usize> {
    match holds {
        [Some(true), Some(false) | None] | [None, Some(false)] => Some(0),
        [Some(false) | None, Some(true)] | [Some(false), None] => Some(1),
        [Some(true), Some(true)] | [Some(false), Some(false)] | [None, None] => None,
    }
}

/// How far a stored point can lie from the face that holds it, in millimetres.
const EPS_SETBACK: f64 = 1.0e-5;

/// Which of the first two faces `hops` of an edge the distance `setback` of the chamfer runs
/// along. The dimension is measured along the reference face, from the setback to the edge: of
/// the two faces, the reference face holds both points, and the other holds the end on the edge
/// only. Every lane that writes the points and every face of the solid that carries a stored
/// identity has to agree.
fn measured_side(reader: &Reader<'_>, setback: &str, hops: &[Vec<u32>]) -> Option<usize> {
    let [first, second, ..] = hops else {
        return None;
    };
    let context = reader.context;
    // Whether each face of the solid of this identity holds the setback; None where the solid
    // holds none that carries the edge.
    let holds = |list: &Vec<u32>, start: [f64; 3], end: [f64; 3]| {
        let mut held = context
            .names
            .identities()
            .iter()
            .filter(|identity| identity.values.as_slice() == list.as_slice())
            .filter_map(|identity| {
                let face = context
                    .faces
                    .iter()
                    .find(|face| face.id == identity.target)?;
                let surface = context.surfaces.iter().find(|row| row.id == face.surface)?;
                let geometry = surface.geometry.solved()?;
                let near = |point: [f64; 3]| {
                    let point = Point3::from(point.map(|metres| metres * 1000.0));
                    Some(geometry.signed_distance(point)?.abs() <= EPS_SETBACK)
                };
                near(end)?.then(|| near(start)).flatten()
            });
        let first = held.next()?;
        held.all(|other| other == first).then_some(first)
    };
    let measured = context.read.measured(reader.record, setback);
    let mut sides = measured
        .iter()
        .map(|&(start, end)| reference_side([holds(first, start, end), holds(second, start, end)]));
    let side = sides.next()??;
    sides.all(|other| other == Some(side)).then_some(side)
}

/// The reference faces of a chamfer of the edges `edges`, whose dimension `setback` is the
/// distance on them. The dimension is measured on the edge that the object of the chamfer writes
/// after its dimensions, and the points of the dimension, else the flag byte before that edge,
/// give the reference face there. Where that edge bounds a selected face, each edge of a selected
/// face takes the same side: the selected face, or the other face of the edge. A chamfer that
/// lists no selection takes the one face that all of its edges share, where the points of the
/// dimension give the side. The edges of any other chamfer take their second face, where the
/// measured edge does by its flag.
fn chamfer_reference(
    reader: &mut Reader<'_>,
    setback: &str,
    edges: &[Stored<'_>],
) -> Option<SetSelection> {
    let walked = reader.context.read.walked_chamfer(reader.record);
    let bounds = edges
        .iter()
        .map(|edge| match edge.hops.get(..2)? {
            [one, other] => Some([one, other]),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let none = Vec::new();
    let flagged;
    let selected = walked.map_or(&none, |walked| &walked.selected);
    let faces = match (&bounds[..], selected.is_empty()) {
        ([edge], true) => {
            let measured = measured_side(reader, setback, edges[0].hops);
            flagged = measured.is_none();
            let side = measured.or_else(|| {
                let walked = walked?;
                (walked.edge.get(..2)? == edges[0].hops.get(..2)?).then_some(walked.reference?)
            })?;
            vec![edge[side]]
        }
        (bounds, _) => {
            // The measured edge: the walked one, else the one that the points give a side.
            let (sides, measured) = match walked {
                Some(walked) => {
                    let sides = walked.edge.get(..2)?;
                    (sides, measured_side(reader, setback, sides))
                }
                None => edges.iter().find_map(|edge| {
                    let sides = edge.hops.get(..2)?;
                    Some((sides, Some(measured_side(reader, setback, sides)?)))
                })?,
            };
            flagged = measured.is_none();
            let flag = walked.and_then(|walked| walked.reference);
            edge_references(bounds, selected, [&sides[0], &sides[1]], measured, flag)?
        }
    };
    let picks = faces.into_iter().map(|list| reader.named_face(list));
    let picks = super::picks::named(picks)?;
    let chamfer = &reader.feature.id;
    if flagged {
        reader.out.chamfer_flags.push(chamfer.clone());
    }
    if edges.len() > 1 {
        reader.out.chamfer_references.push(chamfer.clone());
        reader.inferred("definition.operation.value.sets");
    }
    Some(reader.selection(picks))
}

/// The reference face of each edge of a distance-angle chamfer, as the solid shows it: the angle
/// stands between the chamfer and that one of the two faces beside the edge alone.
fn shown_reference(
    reader: &mut Reader<'_>,
    size: Option<&ChamferSize>,
    edges: &[Stored<'_>],
) -> Option<SetSelection> {
    let Some(ChamferSize::DistanceAngle { .. }) = size else {
        return None;
    };
    let names = reader.dimensions().into_iter();
    let names = names.filter(|name| reader.holds(name, &ANGLE));
    let angles = names.filter_map(|name| {
        let Value(read) = reader.value(name, &ANGLE, Angle::new)?;
        read.or_else(|| parse_angle_rad(reader.record.parameters.get(name)?))
    });
    let angle = sole::sole(angles)?.get();
    let faces = edges.iter().map(|edge| {
        let faces = edge.hops.get(..2)?;
        Some(&faces[super::chamfer_witness::reference(reader, faces, angle)?])
    });
    let faces = faces.collect::<Option<Vec<_>>>()?;
    let picks = faces.into_iter().map(|list| reader.named_face(list));
    let picks = super::picks::named(picks)?;
    reader.inferred("definition.operation.value.sets");
    Some(reader.selection(picks))
}

/// The reference face of each edge between the faces `bounds` of a chamfer that selects the
/// entries `selected`. The dimension is measured on the edge between `sides`; `measured` is the
/// side that its points give, and `flag` the one that the flag byte before that edge gives.
/// Edges that share no selected face take their second face, where that is the reference face of
/// the measured edge by its flag: a chamfer whose flag turns that edge can turn some edges only.
fn edge_references<'a>(
    bounds: &[[&'a Vec<u32>; 2]],
    selected: &'a [Option<WalkedEntity>],
    sides: [&Vec<u32>; 2],
    measured: Option<usize>,
    flag: Option<usize>,
) -> Option<Vec<&'a Vec<u32>>> {
    let shared = selected.is_empty().then(|| shared_face(bounds)).flatten();
    let selected = match shared {
        Some(face) => Some((vec![face], measured?)),
        None => selected_faces(selected, bounds).zip(measured.or(flag)),
    };
    let chosen =
        selected.and_then(|(selected, side)| selected_sides(bounds, &selected, sides[side], sides));
    chosen.or_else(|| {
        let plain = flag == Some(1) && measured != Some(0);
        plain.then(|| bounds.iter().map(|edge| edge[1]).collect())
    })
}

/// The face of each edge between the faces `bounds` on the side of the `selected` faces that
/// `reference`, the reference face of the edge between `sides`, takes.
fn selected_sides<'a>(
    bounds: &[[&'a Vec<u32>; 2]],
    selected: &[&'a Vec<u32>],
    reference: &Vec<u32>,
    sides: [&Vec<u32>; 2],
) -> Option<Vec<&'a Vec<u32>>> {
    let of = |edge: [&Vec<u32>; 2]| {
        let mut faces = selected.iter().copied();
        faces.find(|face| edge.contains(face))
    };
    let on_selected = of(sides)? == reference;
    let faces = bounds.iter().map(|&edge| {
        let face = of(edge)?;
        let other = if edge[0] == face { edge[1] } else { edge[0] };
        Some(if on_selected { face } else { other })
    });
    faces.collect()
}

/// The one face that every edge between the faces `bounds` bounds.
fn shared_face<'a>(bounds: &[[&'a Vec<u32>; 2]]) -> Option<&'a Vec<u32>> {
    let (first, others) = bounds.split_first()?;
    let mut shared = first
        .iter()
        .filter(|face| others.iter().all(|edge| edge.contains(face)));
    let face = shared.next()?;
    shared.next().is_none().then_some(*face)
}

/// The faces that a chamfer of the edges between the faces `bounds` selects by the entries
/// `selected`. One entry that names no face is the one face that all edges of no other selected
/// face share.
fn selected_faces<'a>(
    selected: &'a [Option<WalkedEntity>],
    bounds: &[[&'a Vec<u32>; 2]],
) -> Option<Vec<&'a Vec<u32>>> {
    let mut faces = Vec::new();
    let mut unnamed = 0_usize;
    for entry in selected {
        match entry {
            Some(WalkedEntity::Face(list)) => faces.push(list),
            Some(_) => return None,
            None => unnamed += 1,
        }
    }
    let rest = bounds
        .iter()
        .filter(|edge| !edge.iter().any(|face| faces.contains(face)))
        .collect::<Vec<_>>();
    match (unnamed, rest.split_first()) {
        (_, None) if !faces.is_empty() => Some(faces),
        (1, Some(_)) => {
            let rest = rest.into_iter().copied().collect::<Vec<_>>();
            let face = shared_face(&rest)?;
            faces.push(face);
            Some(faces)
        }
        _ => None,
    }
}

/// The number `n` of a dimension named `D<n>`.
fn numbered(name: &str) -> Option<u32> {
    decimal_number(name.strip_prefix('D')?)
}

#[cfg(test)]
mod tests {
    use super::{edge_references, reference_side, selected_faces, shared_face};
    use crate::carchive::reader::WalkedEntity;

    /// The points go before the flag. A selected face needs one of them, and a face that all
    /// edges share needs the points.
    #[test]
    fn each_edge_takes_the_side_of_the_measured_one() {
        let [a, b, c] = [1, 2, 3].map(|face| vec![face]);
        let ring = [[&a, &b], [&c, &a]];
        let selected = [Some(WalkedEntity::Face(vec![1]))];
        let of =
            |selected, measured, flag| edge_references(&ring, selected, [&a, &b], measured, flag);
        assert_eq!(of(&selected, None, Some(0)), Some(vec![&a, &a]));
        assert_eq!(of(&selected, Some(1), Some(0)), Some(vec![&b, &c]));
        assert_eq!(of(&selected, None, None), None);
        assert_eq!(of(&[], Some(1), None), Some(vec![&b, &c]));
        assert_eq!(of(&[], None, Some(1)), None);

        // Edges of no common face.
        let d = vec![4];
        let apart = [[&a, &b], [&c, &d]];
        let of = |measured, flag| edge_references(&apart, &[], [&a, &b], measured, flag);
        assert_eq!(of(None, Some(1)), Some(vec![&b, &d]));
        assert_eq!(of(Some(1), Some(1)), Some(vec![&b, &d]));
        assert_eq!(of(Some(0), Some(1)), None);
        assert_eq!(of(Some(0), Some(0)), None);
        assert_eq!(of(Some(1), None), None);
    }

    #[test]
    fn an_unnamed_selected_face_is_the_one_that_the_other_edges_share() {
        let list = |face: u32| vec![74, 5, 9, 0, face];
        let lists = [list(3), list(5), list(6), list(7)];
        let [side, back, near, far] = &lists;
        let named = Some(WalkedEntity::Face(near.clone()));
        let ring = [[far, side], [back, far], [near, back], [side, near]];
        let both = [named.clone(), None];
        assert_eq!(selected_faces(&both, &ring), Some(vec![near, far]));
        // With no unnamed entry, each edge has to bound a named face.
        let one = [named];
        assert_eq!(selected_faces(&one, &ring[2..]), Some(vec![near]));
        assert_eq!(selected_faces(&one, &ring), None);
        // Edges that share no face, and one edge whose two faces they share, give none.
        assert_eq!(shared_face(&ring), None);
        assert_eq!(shared_face(&ring[..1]), None);
        assert_eq!(shared_face(&ring[..2]), Some(far));
    }

    #[test]
    fn the_face_that_holds_the_setback_is_the_reference_face() {
        for (holds, side) in [
            ([Some(true), Some(false)], Some(0)),
            ([Some(false), Some(true)], Some(1)),
            ([None, Some(true)], Some(1)),
            ([None, Some(false)], Some(0)),
            ([Some(true), None], Some(0)),
            ([Some(false), None], Some(1)),
            ([Some(true), Some(true)], None),
            ([Some(false), Some(false)], None),
            ([None, None], None),
        ] {
            assert_eq!(reference_side(holds), side, "{holds:?}");
        }
    }
}
