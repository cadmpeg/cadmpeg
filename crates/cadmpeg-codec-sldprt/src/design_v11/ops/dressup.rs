// SPDX-License-Identifier: Apache-2.0
//! Fillets, chamfers, shells, drafts, domes and wraps.
//!
//! The dimensions of the record are the sizes: the radius of a fillet, and
//! the setbacks or the setback and the angle of a chamfer, told apart by
//! their text. The edges and the faces are the vectors its lane stores.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::decimal_number;
use cadmpeg_ir::design::construction::{kinds, Construction, Relation};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{CodecName, NameKind};
use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Chamfer, ChamferSet, ChamferSize, ConicShape, Dome, DomeShape, Draft,
    DraftAngle, DraftSet, Emboss, EmbossEffect, EmbossMapping, FaceSide, Fillet, FilletProfile,
    FilletSection, FilletSet, FilletSize, RoundSide, ShellFeature, StationAt, Stations,
    ValueStation,
};
use cadmpeg_ir::design::options::{NativeOption, Targets, Thickness, WallSide};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, OrderedSelection, Picked, Picks, RuleTerm, Selection,
    SelectionRule, SetSelection,
};
use cadmpeg_ir::scalar::{
    Angle, Fraction, InteriorAngle, NonNegativeLength, PositiveLength, SlopeAngle,
};

use super::super::break_corner;
use super::super::read::selections::{Stored, StoredEdges};
use super::sizes::{Value, ANGLE, LENGTH, REAL};
use super::{picks, Reader};
use crate::carchive::reader::{RadiusForm, WalkedEntity, WalkedRadius, WalkedWrap};
use crate::carchive::surface_words::SurfaceWords;
use crate::history::literals::parse_angle_rad;
use crate::history::project::modify::variable_fillet;
use crate::resolved_features::drafts::{DraftAnchor, DraftOperands};
use crate::resolved_features::profiles::ExactProfiles;
use crate::resolved_features::projections::RadiusStation;
use crate::sole;
use crate::stored::{millimetres, NATIVE_TO_IR};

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
            let unnamed = stored.as_ref().is_some_and(|stored| {
                let mut edges = stored.edges.iter();
                edges.any(|edge| reader.bounded(edge).is_none())
            });
            let walked = (unnamed || rounds_more(&reader)).then(|| walked_edges(&mut reader));
            let scanned = stored.as_ref().map(|_| unnamed);
            let sized = takes_sized(scanned, 1).then(|| sized_edges(&reader));
            let sized = sized.flatten();
            let sized = sized.and_then(|edges| picks::named(edges.into_iter().map(Some)));
            let sized = sized.map(|edges| reader.selection(edges));
            let edges = sized
                .or_else(|| walked.flatten())
                .or_else(|| {
                    let stored = stored.as_ref()?;
                    reader.edges(&stored.edges, &stored.native)
                })
                .or_else(|| walked_edges(&mut reader))
                .unwrap_or_else(|| reader.unread_picks("the edges"));
            let (size, profile) = match walked_size(&mut reader) {
                Some((size, names)) => (Some(size), conic_beside(&mut reader, &names)),
                None => fillet_section(&mut reader),
            };
            edge_set(edges, size, profile)
        })],
    };
    FeatureOperation::Fillet(Box::new(Fillet {
        sets,
        ..Fillet::new(BlendControls::default())
    }))
}

fn fillet_section(reader: &mut Reader<'_>) -> (Option<FilletSize>, Option<FilletProfile>) {
    let (radius, ratio) = fillet_dimensions(reader);
    let size = radius_size(reader, radius);
    let profile = ratio.and_then(|name| conic_profile(reader, name));
    (size, profile)
}

fn fillet_lists<'a>(reader: &Reader<'a>) -> Option<Vec<&'a [Option<WalkedEntity>]>> {
    reader
        .context
        .read
        .held_list(reader.record, ExactProfiles::fillet_lists)
}

fn walked_faces(reader: &mut Reader<'_>) -> Option<FilletSet> {
    let lists = fillet_lists(reader)?;
    let [first, second, third] = lists[..] else {
        return None;
    };
    let face =
        |member: &Option<WalkedEntity>| member.as_ref().is_some_and(WalkedEntity::names_face);
    if !first.iter().any(face) || !second.iter().any(face) {
        return None;
    }
    let mut side = |members: &[Option<WalkedEntity>], clause: &'static str| {
        let faces = members.iter().map(|member| match member {
            Some(face) if face.names_face() => reader.entity(face),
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
    let (size, profile) = match face_distances(reader) {
        Some((size, names)) => (Some(size), conic_beside(reader, &names)),
        None => fillet_section(reader),
    };
    let side = |faces| FaceSide::new(faces);
    Some(FilletSet::Faces {
        first: side(first),
        second: Box::new(side(second)),
        section: FilletSection {
            size,
            profile,
            ..FilletSection::new()
        },
        spine: None,
        near: None,
        trim: None,
    })
}

/// The lists of a fillet of edges in most files: the edges, the faces, two others and the one that
/// closes them.
const FILLET_LISTS: usize = 5;

/// Whether the edges that the size objects of a fillet hold take the place of those that the scan of
/// the lane found. The scan can take other edge references of the object for edges of the fillet, so
/// `unnamed` tells whether it found one that no feature explains, where it found any. The sizes do
/// not tell which of several `radii` an edge has.
fn takes_sized(unnamed: Option<bool>, radii: usize) -> bool {
    radii == 1 && unnamed.unwrap_or(true)
}

/// The edges of a variable fillet: its first list holds a size for each.
fn sized_edges(reader: &Reader<'_>) -> Option<Vec<Picked>> {
    if !variable_fillet(reader.record) {
        return None;
    }
    let lists = fillet_lists(reader)?;
    let edges = lists.first().filter(|edges| !edges.is_empty())?;
    let edges = edges.iter().map(|edge| match edge {
        Some(edge) if edge.is_edge() => reader.entity(edge),
        _ => None,
    });
    edges.collect()
}

fn walked_edges(reader: &mut Reader<'_>) -> Option<OrderedSelection> {
    let lists = fillet_lists(reader)?;
    // The last list with members closes the lists; empty ones can follow it.
    let closing = lists.iter().rposition(|list| !list.is_empty());
    let end = closing.filter(|_| lists.len() > FILLET_LISTS);
    let end = end
        .and_then(|closing| closing.checked_add(1_usize))
        .map_or(lists.len(), |end| end.max(FILLET_LISTS));
    let [edges, faces, others @ .., _] = &lists[..end] else {
        return None;
    };
    let (loops, others) = match others {
        [loops, rest @ ..] if names_loops(loops) => (*loops, rest),
        _ => (&[][..], others),
    };
    // Three lists and the last one can also be those of a face fillet, which name no edge.
    let of_edges = edges.iter().flatten().any(WalkedEntity::is_edge);
    let enough = !loops.is_empty() || others.len() >= 2 || (of_edges && !others.is_empty());
    if !enough || others.iter().any(|list| !list.is_empty()) {
        return None;
    }
    listed_edges(reader, edges, faces, loops)
}

/// Whether `members` is a list of loops.
fn names_loops(members: &[Option<WalkedEntity>]) -> bool {
    let a_loop = |member: &Option<WalkedEntity>| matches!(member, Some(WalkedEntity::Loop(_)));
    !members.is_empty() && members.iter().all(a_loop)
}

/// The picks without repeats: a list can name one entity twice.
fn distinct(picks: Vec<Picked>) -> Vec<Picked> {
    let mut kept = Vec::new();
    for pick in picks {
        if !kept.contains(&pick) {
            kept.push(pick);
        }
    }
    kept
}

fn listed_edges<O: MemberOrder>(
    reader: &mut Reader<'_>,
    edges: &[Option<WalkedEntity>],
    faces: &[Option<WalkedEntity>],
    loops: &[Option<WalkedEntity>],
) -> Option<Selection<O>> {
    let loops = loops.iter().map(|member| match member {
        Some(WalkedEntity::Loop(hops)) => reader.loop_seeds(hops),
        _ => None,
    });
    let loops = loops.collect::<Option<Vec<_>>>()?;
    let edges = edges.iter().map(|member| match member {
        Some(edge) if edge.is_edge() => reader.entity(edge),
        _ => None,
    });
    let faces = faces.iter().map(|member| match member {
        Some(face) if face.names_face() => reader.entity(face),
        _ => None,
    });
    let edges = distinct(edges.collect::<Option<Vec<_>>>()?);
    let faces = distinct(faces.collect::<Option<Vec<_>>>()?);
    if faces.is_empty() && loops.is_empty() {
        let edges = picks::named(edges.into_iter().map(Some))?;
        return Some(reader.selection(edges));
    }
    let of = SelectionRule::Of {
        kind: NameKind::Edge,
    };
    let mut terms = Vec::new();
    for (rule, picks) in [(SelectionRule::Explicit, edges), (of, faces)] {
        if !picks.is_empty() {
            terms.push(RuleTerm::new(rule, Members::new(picks).ok()?));
        }
    }
    if !loops.is_empty() {
        let feature = reader.feature.id.clone();
        reader.out.loop_edges.push(feature);
    }
    for seeds in loops {
        let seeds = Members::new(seeds.to_vec()).ok()?;
        terms.push(RuleTerm::new(SelectionRule::LoopEdges, seeds));
    }
    Some(reader.selection(Picks::Rule {
        terms,
        excluded: Vec::new(),
        resolved: None,
    }))
}

fn radius_sets(reader: &mut Reader<'_>) -> Option<Vec<FilletSet>> {
    let radii = sizes_of(reader, RadiusForm::Edge);
    let lists = fillet_lists(reader)?;
    let [edges, others @ .., last] = &lists[..] else {
        return None;
    };
    if others.len() < 3 || others.iter().any(|list| !list.is_empty()) {
        return None;
    }
    if [edges.len(), last.len()] != [radii.len(); 2] {
        return None;
    }
    let mut entries = Vec::new();
    for radius in radii {
        let edge = radius.edge.as_ref();
        let edge = edge.filter(|edge| edge.is_edge())?;
        let picked = reader.entity(edge)?;
        entries.push((radius.name.as_str(), picked));
    }
    let groups = super::by_group(entries);
    let known = |(name, _): &(&str, Vec<Picked>)| reader.holds(name, &LENGTH);
    if groups.len() < 2 || !groups.iter().all(known) {
        return None;
    }
    let mut picks = Vec::new();
    for (name, group) in groups {
        picks.push((name, picks::named(group.into_iter().map(Some))?));
    }
    let radii = picks.iter().map(|(radius, _)| *radius).collect::<Vec<_>>();
    let profile = conic_beside(reader, &radii);
    let sets = picks.into_iter().map(|(name, picks)| {
        let edges = reader.selection(picks);
        let size = radius_size(reader, Some(name));
        edge_set(edges, size, profile.clone())
    });
    Some(sets.collect())
}

/// The sizes of `form` in the object of the fillet, in stream order.
fn sizes_of<'a>(reader: &Reader<'a>, form: RadiusForm) -> Vec<&'a WalkedRadius> {
    let sizes = reader
        .context
        .read
        .listed(reader.record, ExactProfiles::edge_radii)
        .iter();
    sizes.filter(|size| size.form == form).collect()
}

/// The size of a fillet that writes a radius at each of its vertices, or two
/// distances for each of its edges. The object writes the dimension of the
/// first distance and then that of the second. It does not tell which face each
/// belongs to: the first is taken for the face that the edge's own direction
/// goes with.
///
/// The dimensions that state the size come with it.
fn walked_size<'a>(reader: &mut Reader<'a>) -> Option<(FilletSize, Vec<&'a str>)> {
    let vertices = sizes_of(reader, RadiusForm::Vertex);
    if !vertices.is_empty() {
        if vertices.len() < MIN_STATIONS {
            return None;
        }
        let names = vertices.iter().map(|size| size.name.as_str()).collect();
        let points = vertices.iter().map(|size| {
            let vertex = picks::named(std::iter::once(reader.entity(size.edge.as_ref()?)))?;
            Some((size.name.as_str(), vertex))
        });
        let points = points.collect::<Option<Vec<_>>>()?;
        if !points.iter().all(|(name, _)| reader.holds(name, &LENGTH)) {
            return None;
        }
        let points = points.into_iter().map(|(name, vertex)| {
            let vertex = reader.selection(vertex);
            Some(ValueStation {
                value: reader.named_size(name, &LENGTH, NonNegativeLength::new),
                ..ValueStation::new(StationAt::Point(picks::coincident(vertex)))
            })
        });
        let stations = Stations {
            points: points.collect::<Option<Vec<_>>>()?,
            ..Stations::new()
        };
        return Some((FilletSize::Variable(stations), names));
    }
    let distances = sizes_of(reader, RadiusForm::Distance);
    let mut named = reader.dimensions();
    named.retain(|name| conic_rho(reader, name).is_none());
    let first = distances.first()?.name.as_str();
    let second = match named[..] {
        [one, other] if one == first => other,
        [other, one] if one == first => other,
        _ => return None,
    };
    if distances.iter().any(|size| size.name != first) {
        return None;
    }
    let names = vec![first, second];
    let [first, second] =
        [first, second].map(|name| reader.named_size(name, &LENGTH, PositiveLength::new));
    let feature = reader.feature.id.clone();
    reader.out.fillet_distances.push(feature);
    Some((FilletSize::Offsets { first, second }, names))
}

/// The size of a face fillet of two lengths: a distance on the faces of each
/// side. The object does not tell which side each belongs to: `D1` is taken for
/// the first one. The dimensions that state the size come with it.
fn face_distances<'a>(reader: &mut Reader<'a>) -> Option<(FilletSize, Vec<&'a str>)> {
    let mut names = reader.dimensions();
    names.retain(|name| conic_rho(reader, name).is_none());
    names.sort_unstable();
    let [first, second] = names[..] else {
        return None;
    };
    if !names.iter().all(|name| reader.holds(name, &LENGTH)) {
        return None;
    }
    let [first, second] =
        [first, second].map(|name| reader.named_size(name, &LENGTH, PositiveLength::new));
    let feature = reader.feature.id.clone();
    reader.out.fillet_distances.push(feature);
    Some((FilletSize::Offsets { first, second }, names))
}

/// Whether a fillet takes the edges of faces or of loops.
fn rounds_more(reader: &Reader<'_>) -> bool {
    fillet_lists(reader).is_some_and(|lists| {
        matches!(&lists[..], [_, faces, loops, _, ..]
            if !faces.is_empty() || names_loops(loops))
    })
}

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
            ..FilletSection::new()
        },
        spine: None,
        hold: [None, None],
    }
}

const FILLET_RADIUS: &str = "the radius of a fillet";

const VARIABLE_FILLET_LAW: &str = "the radius at each control of a variable-radius fillet";

fn unread_size(reader: &mut Reader<'_>) {
    let operand = if variable_fillet(reader.record) {
        VARIABLE_FILLET_LAW
    } else {
        FILLET_RADIUS
    };
    reader.unread(operand);
}

fn radius_size(reader: &mut Reader<'_>, name: Option<&str>) -> Option<FilletSize> {
    let radius = name
        .and_then(|name| reader.named_size(name, &LENGTH, PositiveLength::new))
        .map(FilletSize::Radius);
    if radius.is_none() {
        unread_size(reader);
    }
    radius
}

fn variable_sets(reader: &mut Reader<'_>, stored: &StoredEdges<'_>) -> Vec<FilletSet> {
    let mut scanned = stored.edges.iter();
    let unnamed = scanned.any(|edge| reader.bounded(edge).is_none());
    let sized = takes_sized(Some(unnamed), stored.radii.len()).then(|| sized_edges(reader));
    let sized = sized.flatten();
    let sets = stored.radii.iter().map(|group| {
        let radii = &group.stations;
        let edges = group.edges.iter().map(|&edge| &stored.edges[edge]);
        let sized = sized.as_ref();
        let sized = sized.and_then(|own| picks::named(own.iter().cloned().map(Some)));
        let sized = sized.map(|edges| reader.selection(edges));
        let edges = sized
            .or_else(|| reader.edges(edges, &stored.native))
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
                chain_start,
                ..Stations::new()
            })
        });
        edge_set(edges, size, None)
    });
    sets.collect()
}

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
            .filter(|name| conic_rho(reader, name).is_none());
        if let Some(name) = sole::sole(remaining) {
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

/// The fewest stations of a variable radius.
const MIN_STATIONS: usize = 2;

/// The conic profile that a dimension of the fillet beside its `sizes` states.
fn conic_beside(reader: &mut Reader<'_>, sizes: &[&str]) -> Option<FilletProfile> {
    let mut names = reader.dimensions().into_iter();
    let ratio = names.find(|name| !sizes.contains(name) && conic_rho(reader, name).is_some());
    conic_profile(reader, ratio?)
}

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
    let value = match &station.dimension {
        Some(dimension) => reader.bind(dimension, &LENGTH, Some(radius)),
        None => {
            reader.unread("the dimensions of variable fillet edges whose ends name none");
            Some(Dimension::Literal(radius))
        }
    };
    let fraction = Dimension::Literal(Fraction::new(station.position)?);
    Some(ValueStation::at_fraction(Along::Chain {}, fraction, value))
}

/// The faces that the scan of the lane reads for `operand`. The scan does not read the list
fn scanned_faces(reader: &mut Reader<'_>, operand: &'static str) -> SetSelection {
    let walked = match &reader.context.read.faces(reader.record)[..] {
        [face] if face.hops.len() != 1 => reader.context.read.object_face(reader.record),
        _ => None,
    };
    let named = walked.and_then(|list| reader.named_face(&list));
    match named.and_then(|face| picks::named(std::iter::once(Some(face)))) {
        Some(face) => reader.selection(face),
        None => reader.stored_faces(operand),
    }
}

/// The faces that a shell removes, or that a dome rises from: the members of
/// the first object list of its object.
fn listed_faces(reader: &mut Reader<'_>, operand: &'static str) -> SetSelection {
    let lists = fillet_lists(reader);
    let faces = lists.as_ref().and_then(|lists| lists.first());
    let faces = faces.filter(|faces| !faces.is_empty()).map(|faces| {
        faces.iter().map(|member| match member {
            Some(face) if face.names_face() => reader.entity(face),
            _ => None,
        })
    });
    match faces.and_then(picks::named) {
        Some(faces) => reader.selection(faces),
        None => scanned_faces(reader, operand),
    }
}

pub(super) fn shell(mut reader: Reader<'_>) -> FeatureOperation {
    let words = reader.context.read.surface_words(reader.record);
    let side = (words == Some(SurfaceWords::Shell)).then_some(WallSide::Inside);
    if side.is_some() {
        reader.out.shell_sides.push(reader.feature.id.clone());
    } else {
        reader.unread("the side of a shell");
    }
    FeatureOperation::Shell(Box::new(ShellFeature {
        thickness: Some(Thickness::OneSide {
            value: reader.size(&LENGTH, PositiveLength::new, "the thickness of a shell"),
            side,
        }),
        ..ShellFeature::new(listed_faces(&mut reader, "the faces a shell removes"))
    }))
}

/// What a draft fixes and drafts.
struct DraftParts {
    faces: Option<SetSelection>,
    neutral: Option<Construction<kinds::Plane>>,
    parting: Option<SetSelection>,
    pull: Option<Construction<kinds::Direction>>,
    /// The parting edges, where the faces beside them are not stated.
    fixed: Option<SetSelection>,
    /// The word of each parting edge.
    sides: Vec<u16>,
}

/// The parts of a draft whose object the archive walk read. The plane or the
/// face of the direction gives the pull. It is also the neutral plane of a
/// draft of faces. A draft of edges has them as its parting line, and the faces
/// beside them that it drafts are those that the scan of the lane reads.
fn walked_draft(reader: &mut Reader<'_>, stored: Option<&DraftOperands>) -> Option<DraftParts> {
    let walked = reader.context.read.draft(reader.record)?;
    let plane = reader.entity(walked.direction.as_ref()?)?;
    let members = walked.members.iter().map(|member| member.as_ref());
    let members = members.collect::<Option<Vec<_>>>()?;
    let faces = members.iter().filter(|member| member.names_face()).count();
    if faces != 0 && faces != members.len() {
        return None;
    }
    let members = picks::named(members.into_iter().map(|member| reader.entity(member)))?;
    let mut plane = || {
        let plane = picks::named(std::iter::once(Some(plane.clone())))?;
        Some(reader.selection(plane))
    };
    let (neutral, normal) = (plane()?, plane()?);
    let members = reader.selection(members);
    let mut pull = picks::whole_through(Relation::Perpendicular, normal);
    pull.resolved = stored.map(|stored| stored.pull_direction);
    if pull.resolved.is_none() {
        reader.out.draft_pulls.push(reader.feature.id.clone());
    }
    // The scan gives the sense of the pull, and the faces beside the parting edges.
    if stored.is_some_and(|stored| stored.roles_assumed) {
        reader.out.draft_roles.push(reader.feature.id.clone());
    }
    let mut parts = DraftParts {
        faces: None,
        neutral: None,
        parting: None,
        pull: Some(pull),
        fixed: None,
        sides: Vec::new(),
    };
    if faces == 0 {
        // The object states no face: the draft takes those beside its edges.
        if stored.is_some_and(|stored| !stored.faces.is_empty()) {
            parts.faces = Some(stored_faces(reader, stored));
        } else {
            parts.fixed = Some(members.clone());
            parts.sides.clone_from(&walked.sides);
            reader.out.draft_edges.push(reader.feature.id.clone());
        }
        parts.parting = Some(members);
    } else {
        parts.faces = Some(members);
        parts.neutral = Some(picks::coincident(neutral));
    }
    Some(parts)
}

/// The drafted faces that the scan of the lane reads.
fn stored_faces(reader: &mut Reader<'_>, stored: Option<&DraftOperands>) -> SetSelection {
    stored
        .filter(|stored| !stored.faces.is_empty())
        .and_then(|stored| reader.faces(&reader.context.read.paths(&stored.faces)))
        .unwrap_or_else(|| reader.unread_picks("the faces of a draft"))
}

/// The parts of a draft that the scan of the lane reads.
fn stored_draft(reader: &mut Reader<'_>, stored: Option<&DraftOperands>) -> DraftParts {
    let context = reader.context;
    if stored.is_some_and(|stored| stored.roles_assumed) {
        reader.out.draft_roles.push(reader.feature.id.clone());
    }
    let faces = stored_faces(reader, stored);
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
    DraftParts {
        faces: Some(faces),
        neutral,
        parting,
        pull,
        fixed: None,
        sides: Vec::new(),
    }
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
    let walked = walked_draft(&mut reader, stored);
    let DraftParts {
        faces,
        neutral,
        parting,
        pull,
        fixed,
        sides,
    } = walked.unwrap_or_else(|| stored_draft(&mut reader, stored));
    let angle = if unread_outward {
        None
    } else {
        reader.size(&ANGLE, SlopeAngle::new, "the angle of a draft")
    };
    let sides = sides.into_iter().map(|side| {
        let side = i64::from(side);
        NativeOption::Integer(Dimension::Literal(side))
    });
    let sides = Some(sides.collect::<Vec<_>>()).filter(|sides| !sides.is_empty());
    let name = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), "edge_sides");
    let native_options = name
        .zip(sides.map(NativeOption::List))
        .into_iter()
        .collect();
    FeatureOperation::Draft(Box::new(Draft {
        sets: vec![DraftSet {
            faces,
            angle: angle.map(DraftAngle::One),
            fixed,
            ..DraftSet::new()
        }],
        pull,
        neutral,
        parting,
        native_options,
        ..Draft::new()
    }))
}

pub(super) fn dome(mut reader: Reader<'_>) -> FeatureOperation {
    let plain = reader.context.read.plain_dome(reader.record);
    if plain {
        reader.out.plain_domes.push(reader.feature.id.clone());
    } else {
        reader.unread("the side and the form of a dome");
    }
    FeatureOperation::Dome(Box::new(Dome {
        height: reader.size(&LENGTH, NonNegativeLength::new, "the height of a dome"),
        concave: plain.then_some(Dimension::Literal(false)),
        shape: plain.then_some(DomeShape::Default),
        ..Dome::new(listed_faces(&mut reader, "the faces of a dome"))
    }))
}

/// How a wrap maps its sketch onto the face, by the byte of its kind: `1` sinks
/// it and `2` imprints it. The one other kind, `0`, raises it.
fn wrap_effect(reader: &mut Reader<'_>, walked: &WalkedWrap) -> Option<EmbossEffect> {
    if walked.kind == 2 {
        return Some(EmbossEffect::Scribe);
    }
    // The record of a wrap can list the dimensions of its sketch in place of its own.
    let depth = PositiveLength::new(walked.depth_m * NATIVE_TO_IR)?;
    let own = reader.value("D1", &LENGTH, PositiveLength::new);
    let own = own.and_then(|Value(own)| own);
    let own = own.is_some_and(|own| (own.get() - depth.get()).abs() < EPS_WRAP_DEPTH);
    let depth = if own {
        reader.bind("D1", &LENGTH, Some(depth))
    } else {
        Some(Dimension::Literal(depth))
    };
    match walked.kind {
        0 => {
            reader.out.raised_wraps.push(reader.feature.id.clone());
            Some(EmbossEffect::Emboss { depth })
        }
        1 => Some(EmbossEffect::Engrave { depth }),
        _ => None,
    }
}

/// How far the stored depth of a wrap can lie from that of its dimension, in
/// millimetres.
const EPS_WRAP_DEPTH: f64 = 1.0e-6;

pub(super) fn wrap(mut reader: Reader<'_>) -> FeatureOperation {
    let walked = reader
        .context
        .read
        .by_source(reader.record, ExactProfiles::wrap);
    let effect = walked.and_then(|walked| wrap_effect(&mut reader, walked));
    if effect.is_none() {
        reader.unread("the effect and the depth of a wrap");
    }
    let native = || EmbossEffect::Native(cadmpeg_core::nonblank_literal!("sldprt:wrap"));
    let profile = match reader.context.read.children(reader.record)[..] {
        [sketch] => reader.sketch(&sketch.id),
        _ => None,
    };
    let face = walked.and_then(|walked| reader.entity(walked.face.as_ref()?));
    let face = match picks::named(std::iter::once(face)) {
        Some(face) => reader.selection(face),
        None => reader.stored_faces("the face of a wrap"),
    };
    FeatureOperation::Emboss(Box::new(Emboss {
        face: Some(face),
        mapping: Some(EmbossMapping::Wrap),
        targets: Some(Targets::unread(Anchor::Input)),
        ..Emboss::new(
            profile.unwrap_or_else(|| reader.unread_picks("the sketch of a wrap")),
            effect.unwrap_or_else(native),
        )
    }))
}

fn chamfered_edges<'a>(
    reader: &mut Reader<'a>,
    stored: Option<&(StoredEdges<'_>, bool)>,
) -> (SetSelection, Option<Vec<Stored<'a>>>) {
    let named = stored.is_some_and(|(stored, _)| {
        let mut edges = stored.edges.iter();
        let context = reader.context;
        context.holds_named(|| edges.all(|edge| reader.bounded(edge).is_some()))
    });
    if !named {
        let lists = fillet_lists(reader);
        let lists = lists.as_deref().and_then(|lists| match lists {
            [edges, faces, loops] if loops.is_empty() || names_loops(loops) => {
                Some((edges, faces, loops))
            }
            _ => None,
        });
        if let Some((edges, faces, loops)) = lists {
            if let Some(picks) = listed_edges(reader, edges, faces, loops) {
                let read = reader.context.read;
                let beside = edges.iter().map(|edge| {
                    let hops = match edge.as_ref()? {
                        WalkedEntity::Edge(hops) => hops.as_slice(),
                        edge if edge.is_unlisted_edge() => {
                            let faces =
                                |exact: &'a ExactProfiles,
                                 lane: &str,
                                 _: &std::ops::Range<usize>| {
                                    exact.unlisted_edge_faces(lane, edge)
                                };
                            read.held(reader.record, faces)?
                        }
                        _ => return None,
                    };
                    Some(Stored {
                        hops,
                        path: String::new(),
                        owner: None,
                        producers: &[],
                    })
                });
                let beside = beside.collect::<Option<Vec<_>>>();
                let beside = beside.filter(|_| faces.is_empty() && loops.is_empty());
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
        let reference = reference.flatten().or_else(|| {
            let whole = stored.is_empty();
            whole.then(|| selected_reference(&mut reader, &setback))?
        });
        if reference.is_none() {
            reader.unread("the reference face and the flip of a chamfer");
        }
        reference
    });
    FeatureOperation::Chamfer(Box::new(Chamfer {
        sets: vec![ChamferSet {
            size,
            flip: reference.is_some().then_some(Dimension::Literal(false)),
            reference,
            ..ChamferSet::new(edges)
        }],
        ..Chamfer::new(BlendControls::default())
    }))
}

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

fn reference_side(holds: [Option<bool>; 2]) -> Option<usize> {
    match holds {
        [Some(true), Some(false) | None] | [None, Some(false)] => Some(0),
        [Some(false) | None, Some(true)] | [Some(false), None] => Some(1),
        [Some(true), Some(true)] | [Some(false), Some(false)] | [None, None] => None,
    }
}

const EPS_SETBACK: f64 = 1.0e-5;

fn measured_side(reader: &Reader<'_>, setback: &str, hops: &[Vec<u32>]) -> Option<usize> {
    let [first, second, ..] = hops else {
        return None;
    };
    let context = reader.context;
    let holds = |list: &Vec<u32>, start: [f64; 3], end: [f64; 3]| {
        let held = context.names.faces_of(list).filter_map(|face| {
            let geometry = context.surface_of(face)?.geometry.solved()?;
            let near = |point: [f64; 3]| {
                let point = millimetres(point)?.get();
                Some(geometry.signed_distance(point)?.abs() <= EPS_SETBACK)
            };
            near(end)?.then(|| near(start)).flatten()
        });
        sole::unanimous(held)
    };
    let measured = context.read.measured(reader.record, setback);
    let sides = measured
        .iter()
        .filter(|length| length.spans_value())
        .map(|length| {
            let holds = |list| holds(list, length.start, length.end);
            reference_side([holds(first), holds(second)])
        });
    sole::unanimous(sides).flatten()
}

fn chamfer_reference(
    reader: &mut Reader<'_>,
    setback: &str,
    edges: &[Stored<'_>],
) -> Option<SetSelection> {
    let walked = reader
        .context
        .read
        .named(reader.record, ExactProfiles::chamfer);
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

/// The reference faces of a chamfer that selects whole faces and no edge: the selected faces, where
/// the measured edge has its reference on one of them.
fn selected_reference(reader: &mut Reader<'_>, setback: &str) -> Option<SetSelection> {
    let read = reader.context.read;
    let walked = read.named(reader.record, ExactProfiles::chamfer)?;
    let faces = walked.selected.iter().map(|entry| match entry {
        Some(WalkedEntity::Face(list)) => Some(list),
        _ => None,
    });
    let faces = faces.collect::<Option<Vec<_>>>()?;
    let sides = walked.edge.get(..2)?;
    let measured = measured_side(reader, setback, sides);
    let reference = &sides[measured.or(walked.reference)?];
    if !faces.contains(&reference) {
        return None;
    }
    let picks = faces.into_iter().map(|list| reader.named_face(list));
    let picks = picks::named(picks)?;
    let chamfer = reader.feature.id.clone();
    if measured.is_none() {
        reader.out.chamfer_flags.push(chamfer.clone());
    }
    reader.out.chamfer_references.push(chamfer);
    reader.inferred("definition.operation.value.sets");
    Some(reader.selection(picks))
}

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

fn shared_face<'a>(bounds: &[[&'a Vec<u32>; 2]]) -> Option<&'a Vec<u32>> {
    let (first, others) = bounds.split_first()?;
    sole::sole(
        first
            .iter()
            .filter(|face| others.iter().all(|edge| edge.contains(face))),
    )
    .copied()
}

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
            None => unnamed = unnamed.checked_add(1_usize)?,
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

fn numbered(name: &str) -> Option<u32> {
    decimal_number(name.strip_prefix('D')?)
}

#[cfg(test)]
mod tests {
    #[test]
    fn sized_edges_replace_only_edges_that_no_feature_explains() {
        for (unnamed, radii, takes) in [
            (Some(true), 1, true),
            (Some(false), 1, false),
            (None, 1, true),
            (Some(true), 2, false),
            (Some(false), 2, false),
        ] {
            assert_eq!(super::takes_sized(unnamed, radii), takes);
        }
    }

    use super::{edge_references, selected_faces, shared_face};
    use crate::carchive::reader::WalkedEntity;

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
        let one = [named];
        assert_eq!(selected_faces(&one, &ring[2..]), Some(vec![near]));
        assert_eq!(selected_faces(&one, &ring), None);
        assert_eq!(shared_face(&ring), None);
        assert_eq!(shared_face(&ring[..1]), None);
        assert_eq!(shared_face(&ring[..2]), Some(far));
    }
}
