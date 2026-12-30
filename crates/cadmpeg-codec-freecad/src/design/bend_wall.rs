// SPDX-License-Identifier: Apache-2.0
//! The wall of the `SheetMetal` add-on: a Python feature of class
//! `SMBendWall` that bends a wall up from edges of a plate
//! (`docs/formats/freecad_fcstd.md` §8).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sheet_metal::{BendPosition, HeightDatum};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::placement::{placed_curve, placed_surface};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, FiniteReal, NonNegativeLength, PositiveLength};
use cadmpeg_ir::transform::Transform;

use super::body::ReadBody;
use super::feature::ReadFeature;
use super::operand::{Links, ReadSelection};
use super::operation::ReadOperation;
use super::stored_shape::{outward_plane, vertex_position as position};
use super::v11::sketches::StoredSketch;
use super::{ObjectRecord, PropertyRecord};
use crate::native::{
    property, COINCIDENT_MM as EPS_VERTEX_MM, PERPENDICULAR_TOLERANCE as EPS_PERPENDICULAR,
};
use cadmpeg_brep::topology_transfer::TopologyOccurrence;

use self::flat::FlatState;

pub(super) mod flat;

pub(super) const DIMENSIONS: [&str; 9] = [
    "length",
    "angle",
    "radius",
    "gap1",
    "gap2",
    "reliefw",
    "reliefd",
    "minGap",
    "maxExtendDist",
];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadBendWall {
    pub(super) parameters: BTreeMap<NonBlankString, String>,
    pub(super) wall: Result<ReadWall, &'static str>,
    contour: Option<Contour>,
}

#[derive(Debug, Clone, PartialEq)]
struct Contour {
    sketch: String,
    edges: ReadSelection,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadWall {
    pub(super) edges: ReadSelection,
    pub(super) length: PositiveLength,
    pub(super) datum: HeightDatum,
    pub(super) angle: Angle,
    pub(super) radius: PositiveLength,
    pub(super) position: BendPosition,
    pub(super) gaps: Gaps,
    pub(super) relief: Option<ReadRelief>,
    pub(super) k_factor: Option<FiniteReal>,
    pub(super) corner: Option<ReadCorner>,
    unfold: bool,
    pub(super) flat: Option<FlatState>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Gaps {
    pub(super) gap1: NonNegativeLength,
    pub(super) gap2: NonNegativeLength,
    pub(super) swapped: bool,
}

impl Gaps {
    pub(super) fn is_zero(self) -> bool {
        self.gap1.get() <= 0.0 && self.gap2.get() <= 0.0
    }

    fn at_ends(self) -> [f64; 2] {
        let [first, second] = [self.gap1.get(), self.gap2.get()];
        if self.swapped {
            [second, first]
        } else {
            [first, second]
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ReadRelief {
    pub(super) shape: ReliefLabel,
    pub(super) width: PositiveLength,
    pub(super) depth: PositiveLength,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReliefLabel {
    Rectangle,
    Round,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ReadCorner {
    pub(super) min_gap: FiniteReal,
    pub(super) max_extend: FiniteReal,
    pub(super) open: Option<NonNegativeLength>,
}

pub(super) fn is_bend_wall(object: &ObjectRecord, properties: &[&PropertyRecord]) -> bool {
    is_command(object, properties, "SheetMetalCmd", "SMBendWall")
}

pub(super) fn is_command(
    object: &ObjectRecord,
    properties: &[&PropertyRecord],
    module: &str,
    class: &str,
) -> bool {
    crate::native::is_python_proxy(
        object,
        properties,
        &["PartDesign::FeaturePython", "Part::FeaturePython"],
        module,
        class,
    )
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    owned: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<ReadBendWall, CodecError> {
    Ok(ReadBendWall {
        parameters: super::native_parameters(ctx, owned)?,
        wall: read_wall(ctx, owned, links)?,
        contour: read_contour(owned, links),
    })
}

fn read_contour(owned: &[&PropertyRecord], links: &Links<'_>) -> Option<Contour> {
    let sketch = links.selection(property(owned, "Sketch")?);
    let [Some(link)] = sketch.links.as_slice() else {
        return None;
    };
    Some(Contour {
        sketch: link.object.clone(),
        edges: links.selection(property(owned, "baseObject")?),
    })
}

fn read_wall(
    ctx: &DecodeContext<'_>,
    owned: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Result<ReadWall, &'static str>, CodecError> {
    for (name, reason) in [
        ("invert", "Invert Bend Direction is on"),
        ("Perforate", "its bend is perforated"),
        ("UseReliefFactor", "a factor sizes its bend relief"),
        ("SupplAngleRef", "its angle is measured from a reference"),
    ] {
        let set = stated!(
            super::bool_selector(ctx, owned, name, false)?,
            "a flag it stores is not readable"
        );
        if set {
            return Ok(Err(reason));
        }
    }
    let unfold = stated!(
        super::bool_selector(ctx, owned, "unfold", false)?,
        "a flag it stores is not readable"
    );
    for (name, reason) in [
        ("Sketch", CONTOUR),
        ("AngleFaceReference", "a face gives its angle"),
        ("OffsetFaceReference", "a face gives its offset"),
    ] {
        if property(owned, name).is_some_and(|link| {
            link.links()
                .iter()
                .any(|link| super::nonempty_link(link.as_ref()))
        }) {
            return Ok(Err(reason));
        }
    }
    for (name, reason) in [
        ("extend1", "it runs past an end of its edge"),
        ("extend2", "it runs past an end of its edge"),
        ("miterangle1", "an end of it has a miter angle"),
        ("miterangle2", "an end of it has a miter angle"),
    ] {
        let value = stated!(
            absent_zero(ctx, owned, name)?,
            "a dimension it stores is not readable"
        );
        if value.get() != 0.0 {
            return Ok(Err(reason));
        }
    }

    let selection = stated!(property(owned, "baseObject"), "it names no edge");
    let edges = links.selection(selection);
    if edge_numbers(&edges).is_none() {
        return Ok(Err("it is not on edges of one plate"));
    }
    let length = stated!(
        super::component_parameters::dynamic_scalar_named(owned, "length")
            .and_then(PositiveLength::from_assigned_real),
        "its length is not a positive number"
    );
    let radius = stated!(
        super::component_parameters::dynamic_scalar_named(owned, "radius")
            .and_then(PositiveLength::from_assigned_real),
        "its bend radius is not a positive number"
    );
    let degrees = stated!(
        super::component_parameters::dynamic_scalar_named(owned, "angle"),
        "its angle is not a number"
    )
    .get();
    if degrees <= 0.0 || degrees >= 180.0 {
        return Ok(Err("its angle is not between 0 and 180 degrees"));
    }
    let angle = stated!(
        Angle::new(degrees.to_radians()),
        "its angle is not a number"
    );
    let datum = match super::enumeration_label(owned, "LengthSpec") {
        Some("Outer Sharp") => HeightDatum::OuterSharp,
        Some("Inner Sharp") => HeightDatum::InnerSharp,
        Some("Leg") => return Ok(Err("its length is of the kind Leg")),
        Some("Tangential") => return Ok(Err("its length is of the kind Tangential")),
        _ => return Ok(Err("its kind of length is not known")),
    };
    let position = match (
        super::enumeration_label(owned, "BendType"),
        degrees.total_cmp(&90.0),
    ) {
        (Some("Material Outside"), _) => BendPosition::AtEdge,
        (Some("Material Inside"), std::cmp::Ordering::Equal) => BendPosition::MaterialInside,
        (Some("Material Inside"), std::cmp::Ordering::Greater) => BendPosition::TangentToSide,
        (Some("Material Inside"), std::cmp::Ordering::Less) => BendPosition::OuterRadiusInside,
        (Some("Thickness Outside"), _) => {
            return Ok(Err("its bend position is Thickness Outside"));
        }
        (Some("Offset"), _) => return Ok(Err("its bend position is Offset")),
        _ => return Ok(Err("its bend position is not known")),
    };

    let mut setbacks = [None, None];
    for (setback, name) in setbacks.iter_mut().zip(["gap1", "gap2"]) {
        *setback = NonNegativeLength::from_finite_assigned_real(stated!(
            absent_zero(ctx, owned, name)?,
            "a dimension it stores is not readable"
        ));
    }
    let [Some(gap1), Some(gap2)] = setbacks else {
        return Ok(Err("a gap at an end of it is negative"));
    };
    let gaps = Gaps {
        gap1,
        gap2,
        swapped: false,
    };
    let relief = read_relief(ctx, owned)?;
    if !gaps.is_zero() {
        match relief.map(|relief| relief.shape) {
            Some(ReliefLabel::Rectangle) => {}
            Some(ReliefLabel::Round) => return Ok(Err("it cuts a round bend relief")),
            None => return Ok(Err("its bend relief is not known")),
        }
    }
    let auto_miter = stated!(
        super::bool_selector(ctx, owned, "AutoMiter", false)?,
        "a flag it stores is not readable"
    );
    let corner = match (
        auto_miter,
        super::scalar_named(ctx, owned, "minGap")?,
        super::scalar_named(ctx, owned, "maxExtendDist")?,
    ) {
        (true, Some(min_gap), Some(max_extend)) => Some(ReadCorner {
            min_gap,
            max_extend,
            open: None,
        }),
        _ => None,
    };
    Ok(Ok(ReadWall {
        edges,
        length,
        datum,
        angle,
        radius,
        position,
        gaps,
        relief,
        k_factor: super::scalar_named(ctx, owned, "kfactor")?,
        corner,
        unfold,
        flat: None,
    }))
}

pub(super) fn absent_zero(
    ctx: &DecodeContext<'_>,
    owned: &[&PropertyRecord],
    name: &str,
) -> Result<Option<FiniteReal>, CodecError> {
    match property(owned, name) {
        Some(property) => super::scalar_value(ctx, property),
        None => Ok(FiniteReal::new(0.0)),
    }
}

fn read_relief(
    ctx: &DecodeContext<'_>,
    owned: &[&PropertyRecord],
) -> Result<Option<ReadRelief>, CodecError> {
    let shape = match super::enumeration_label(owned, "reliefType") {
        Some("Rectangle") => ReliefLabel::Rectangle,
        Some("Round") => ReliefLabel::Round,
        _ => return Ok(None),
    };
    let width = required!(super::scalar_named(ctx, owned, "reliefw")?);
    let depth = required!(super::scalar_named(ctx, owned, "reliefd")?);
    Ok(Some(ReadRelief {
        shape,
        width: required!(PositiveLength::from_assigned_real(width)),
        depth: required!(PositiveLength::from_assigned_real(depth)),
    }))
}

fn edge_numbers(selection: &ReadSelection) -> Option<(&str, Vec<usize>)> {
    element_numbers(selection, "Edge")
}

pub(super) fn element_numbers<'a>(
    selection: &'a ReadSelection,
    kind: &str,
) -> Option<(&'a str, Vec<usize>)> {
    let [Some(link)] = selection.links.as_slice() else {
        return None;
    };
    let numbers = link
        .subelements
        .iter()
        .map(|name| {
            name.rsplit('.')
                .next()?
                .strip_prefix(kind)?
                .parse::<usize>()
                .ok()
        })
        .collect::<Option<Vec<_>>>()?;
    let distinct = numbers.iter().collect::<HashSet<_>>().len() == numbers.len();
    (distinct && !numbers.is_empty()).then_some((link.object.as_str(), numbers))
}

pub(super) fn settle(
    ir: &CadIr,
    properties: &[PropertyRecord],
    occurrences: &[TopologyOccurrence],
    sketches: &[StoredSketch],
    features: &mut [ReadFeature],
) {
    let is_read = |feature: &ReadFeature| match &feature.operation {
        ReadOperation::BendWall(read) => read.wall.is_ok() || read.wall == Err(CONTOUR),
        ReadOperation::CornerRelief(read) => read.cut.is_ok(),
        ReadOperation::Unfold(read) => read.flat.is_ok(),
        _ => false,
    };
    if !features.iter().any(is_read) {
        return;
    }
    let stored = StoredShapes::new(ir, properties, occurrences);
    let bodies = features
        .iter()
        .filter_map(|feature| match &feature.operation {
            ReadOperation::Body(body) => Some(body.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let bases = super::unfold::bases(properties, features);
    let entering = entering(&bodies, features);
    for feature in features.iter_mut() {
        match &mut feature.operation {
            ReadOperation::BendWall(read) => {
                if read.wall == Err(CONTOUR) {
                    let across = read
                        .contour
                        .as_ref()
                        .is_some_and(|contour| stored.is_across(contour, sketches));
                    if across {
                        read.wall = Err(CONTOUR_ACROSS);
                    }
                    continue;
                }
                let Ok(wall) = &mut read.wall else { continue };
                let held = || {
                    bodies
                        .iter()
                        .any(|body| body.children.contains(&feature.id))
                };
                let follows = || {
                    let plate = edge_numbers(&wall.edges).map(|(plate, _)| plate);
                    plate.is_some() && entering.get(&feature.id).map(String::as_str) == plate
                };
                let settled = if !wall.unfold {
                    stored.settle(&feature.object, wall)
                } else if held() && !follows() {
                    Err("it is stored in its unfolded state, and its plate is not the state that the member before it leaves")
                } else if held() {
                    stored.settle_unfolded(&feature.object, wall).map(|flat| {
                        wall.corner = None;
                        wall.flat = Some(flat);
                    })
                } else {
                    Err("it is stored in its unfolded state and no Body holds it")
                };
                if let Err(reason) = settled {
                    read.wall = Err(reason);
                }
            }
            ReadOperation::CornerRelief(read) => {
                let Ok(cut) = &read.cut else { continue };
                if let Err(reason) = stored.settle_relief(&feature.object, cut) {
                    read.cut = Err(reason);
                }
            }
            ReadOperation::Unfold(read) => {
                let Ok(flat) = &read.flat else { continue };
                let settled =
                    super::unfold::placed(&feature.id, &feature.object, flat, &bodies, &bases)
                        .and_then(|()| stored.settle_flat(&feature.object, flat));
                if let Err(reason) = settled {
                    read.flat = Err(reason);
                }
            }
            _ => {}
        }
    }
    super::refold::settle(&stored, &bodies, &entering, sketches, features);
}

fn entering(bodies: &[ReadBody], features: &[ReadFeature]) -> HashMap<FeatureId, String> {
    let by_id = features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect::<HashMap<_, _>>();
    let mut entering = HashMap::new();
    for body in bodies {
        let mut last: Option<&str> = None;
        for child in &body.children {
            if let Some(object) = last {
                entering.insert(child.clone(), object.to_owned());
            }
            let Some(feature) = by_id.get(child) else {
                continue;
            };
            if !matches!(
                feature.operation,
                ReadOperation::Sketch(_)
                    | ReadOperation::Spreadsheet
                    | ReadOperation::Datum(_)
                    | ReadOperation::Binder(_)
                    | ReadOperation::Unfold(_)
            ) {
                last = Some(feature.object.as_str());
            }
        }
    }
    entering
}

const CONTOUR: &str = "a sketch shapes it, and that sketch is not known to be its outline";
const CONTOUR_ACROSS: &str =
    "its sketch is a section across the edge, and the outline of a flange lies in the plane of the wall";
const NO_SHAPE: &str = "its shape or that of its plate is not decoded";
const NO_PLATE_EDGE: &str =
    "its edge is not a straight edge between two perpendicular planar faces";
const NO_MATCH: &str = "its stored shape does not agree with its properties";

pub(super) struct StoredShapes<'a> {
    shapes: HashMap<&'a str, &'a str>,
    occurrences: HashMap<(&'a str, &'a str, usize), Option<&'a str>>,
    vertices: HashMap<&'a str, Vec<Point3>>,
    pub(super) shape_faces: HashMap<&'a str, Vec<&'a str>>,
    records: TopologyRecords<'a>,
    placements: HashMap<&'a str, Transform>,
    pub(super) face_edges: HashMap<&'a str, Vec<&'a str>>,
    pub(super) edge_faces: HashMap<&'a str, Vec<&'a str>>,
}

#[derive(Clone, Copy)]
struct PlateEdge {
    start: Point3,
    length: f64,
    along: Vector3,
    outward: Vector3,
    towards: Vector3,
    thickness: f64,
}

impl PlateEdge {
    fn at(&self, along: f64, [outward, towards]: [f64; 2]) -> Point3 {
        self.start
            .translated(self.along, along)
            .translated(self.outward, outward)
            .translated(self.towards, towards)
    }

    fn end(&self) -> Point3 {
        self.start.translated(self.along, self.length)
    }
}

struct Section {
    setback: f64,
    wall: f64,
    corners: [[f64; 2]; 6],
}

fn section(wall: &ReadWall, thickness: f64) -> Option<Section> {
    let (radius, length) = (wall.radius.get(), wall.length.get());
    let outer = radius + thickness;
    let setback = match wall.position {
        BendPosition::AtEdge => 0.0,
        BendPosition::MaterialOutside => radius,
        BendPosition::MaterialInside
        | BendPosition::TangentToSide
        | BendPosition::OuterRadiusInside => outer,
    };
    let (sin, cos) = wall.angle.get().sin_cos();
    let run = (0.5 * wall.angle.get()).tan();
    let (across, up) = ([-sin, cos], [cos, sin]);
    let add = |[x, y]: [f64; 2], [u, v]: [f64; 2], scale: f64| [x + u * scale, y + v * scale];
    let inner_start = [-setback, 0.0];
    let outer_start = [-setback, -thickness];
    let axis = [-setback, radius];
    let (inner_tip, outer_tip, flat) = match wall.datum {
        HeightDatum::OuterSharp => {
            let tip = add([outer.mul_add(run, -setback), -thickness], up, length);
            (add(tip, across, thickness), tip, length - outer * run)
        }
        HeightDatum::InnerSharp => {
            let tip = add([radius.mul_add(run, -setback), 0.0], up, length);
            (tip, add(tip, across, -thickness), length - radius * run)
        }
        HeightDatum::TangentToBend => return None,
    };
    (flat > EPS_VERTEX_MM).then_some(Section {
        setback,
        wall: flat,
        corners: [
            inner_start,
            outer_start,
            add(axis, across, -radius),
            add(axis, across, -outer),
            inner_tip,
            outer_tip,
        ],
    })
}

pub(super) fn holds(vertices: &[Point3], point: Point3) -> bool {
    vertices
        .iter()
        .any(|vertex| vertex.distance(point) <= EPS_VERTEX_MM)
}

fn relief_corners(
    edge: &PlateEdge,
    section: &Section,
    relief: ReadRelief,
    at: f64,
    out: f64,
) -> ([Point3; 4], [Point3; 8]) {
    let ends = [at, relief.width.get().mul_add(out, at)];
    let sides = [0.0, -edge.thickness];
    let point =
        |index: usize, back: f64| edge.at(ends[index & 1], [-back, sides[(index >> 1) & 1]]);
    let bottom = section.setback + relief.depth.get();
    (
        std::array::from_fn(|index| point(index, bottom)),
        std::array::from_fn(|index| point(index, if index < 4 { section.setback } else { 0.0 })),
    )
}

fn agrees(
    wall: &ReadWall,
    edge: &PlateEdge,
    shared: [bool; 2],
    vertices: &[Point3],
    explained: &mut Vec<Point3>,
) -> bool {
    let Some(section) = section(wall, edge.thickness) else {
        return false;
    };
    let gaps = wall.gaps.at_ends();
    let ends = [gaps[0], edge.length - gaps[1]];
    if ends[1] - ends[0] <= EPS_VERTEX_MM {
        return false;
    }
    let middle = 0.5 * (ends[0] + ends[1]);
    for (index, out) in [-1.0, 1.0].into_iter().enumerate() {
        let end = ends[index];
        for corner in section.corners {
            let expected = edge.at(end, corner);
            explained.push(expected);
            let found = if shared[index] {
                vertices.iter().any(|vertex| {
                    let along = vertex.vector_from(edge.start).dot(edge.along);
                    (along - middle) * out > 0.0
                        && vertex.distance(edge.at(along, corner)) <= EPS_VERTEX_MM
                })
            } else {
                holds(vertices, expected)
            };
            if !found {
                return false;
            }
        }
        if gaps[index] > 0.0 {
            let Some(relief) = wall.relief else {
                return false;
            };
            let (cut, left) = relief_corners(edge, &section, relief, end, out);
            if !cut.iter().all(|corner| holds(vertices, *corner)) {
                return false;
            }
            explained.extend(cut);
            explained.extend(left);
        }
    }
    true
}

fn place_point(placements: &HashMap<&str, Transform>, id: &str, point: Point3) -> Option<Point3> {
    match placements.get(id) {
        Some(transform) => transform
            .apply_point(point)
            .map(cadmpeg_ir::scalar::FinitePoint3::get),
        None => Some(point),
    }
}

impl<'a> StoredShapes<'a> {
    pub(super) fn new(
        ir: &'a CadIr,
        properties: &'a [PropertyRecord],
        occurrences: &'a [TopologyOccurrence],
    ) -> Self {
        let topology = &ir.geometry;
        let records = TopologyRecords::new(topology);
        let mut face_edges = HashMap::<_, Vec<_>>::new();
        let mut edge_faces = HashMap::<_, Vec<_>>::new();
        for coedge in &topology.coedges {
            if let Some(face) = records
                .loops(coedge.owner_loop.as_str())
                .map(|face_loop| face_loop.face.as_str())
            {
                let edge = coedge.edge.as_str();
                face_edges.entry(face).or_default().push(edge);
                edge_faces.entry(edge).or_default().push(face);
            }
        }
        let mut placements = HashMap::<&'a str, Transform>::new();
        let transformed: HashMap<_, _> = topology
            .bodies
            .iter()
            .filter_map(|body| {
                Some((
                    &body.id,
                    body.transform.filter(|t| *t != Transform::identity())?,
                ))
            })
            .collect();
        if !transformed.is_empty() {
            let owners = topology.body_owners();
            let place_edge = |placements: &mut HashMap<&'a str, Transform>, edge_id: &'a str, t| {
                placements.insert(edge_id, t);
                if let Some(ends) = records.edges(edge_id).and_then(|e| e.ends.as_ref()) {
                    placements.insert(ends.start.as_str(), t);
                    placements.insert(ends.end.as_str(), t);
                }
            };
            for face in &topology.faces {
                let Some(t) = owners
                    .of_shell(&face.shell)
                    .and_then(|b| transformed.get(b))
                    .copied()
                else {
                    continue;
                };
                placements.insert(face.id.as_str(), t);
                for edge_id in face_edges.get(face.id.as_str()).into_iter().flatten() {
                    place_edge(&mut placements, edge_id, t);
                }
            }
            for shell in &topology.shells {
                let Some(t) = owners
                    .of_shell(&shell.id)
                    .and_then(|b| transformed.get(b))
                    .copied()
                else {
                    continue;
                };
                for member in &shell.members {
                    match member {
                        cadmpeg_ir::topology::ShellMember::WireEdge { id } => {
                            place_edge(&mut placements, id.as_str(), t);
                        }
                        cadmpeg_ir::topology::ShellMember::FreeVertex { id } => {
                            placements.insert(id.as_str(), t);
                        }
                        cadmpeg_ir::topology::ShellMember::Subd { .. } => {}
                    }
                }
            }
        }
        let mut vertices = HashMap::<_, Vec<_>>::new();
        let mut shape_faces = HashMap::<_, Vec<_>>::new();
        for occurrence in occurrences {
            let id = occurrence.topology_id.as_str();
            if occurrence.indexed_name == "Face" {
                shape_faces
                    .entry(occurrence.property.as_str())
                    .or_default()
                    .push(id);
            } else if occurrence.indexed_name == "Vertex" {
                if let Some(point) =
                    position(&records, id).and_then(|p| place_point(&placements, id, p))
                {
                    vertices
                        .entry(occurrence.property.as_str())
                        .or_default()
                        .push(point);
                }
            }
        }
        Self {
            shapes: properties
                .iter()
                .rev()
                .filter(|property| property.name == "Shape")
                .map(|property| (property.owner.as_str(), property.id.as_str()))
                .collect(),
            occurrences: super::resolve::index_occurrences(occurrences),
            vertices,
            shape_faces,
            records,
            placements,
            face_edges,
            edge_faces,
        }
    }

    pub(super) fn shape(&self, owner: &str) -> Option<(&'a str, &[Point3])> {
        let property = *self.shapes.get(owner)?;
        Some((property, self.vertices.get(property)?.as_slice()))
    }

    pub(super) fn element(&self, property: &str, kind: &str, number: usize) -> Option<&'a str> {
        self.occurrences
            .get(&(property, kind, number))
            .copied()
            .flatten()
    }

    pub(super) fn ends(&self, id: &str) -> Option<[Point3; 2]> {
        let ends = self.records.edges(id)?.ends.as_ref()?;
        let [start, end] = [ends.start.as_str(), ends.end.as_str()];
        Some([
            place_point(&self.placements, start, position(&self.records, start)?)?,
            place_point(&self.placements, end, position(&self.records, end)?)?,
        ])
    }

    /// The curve of edge `id`, in model coordinates.
    pub(super) fn curve(&self, id: &str) -> Option<Cow<'a, SolvedCurveGeometry>> {
        let edge = self.records.edges(id)?;
        let curve = self.records.curves(edge.curve()?.as_str())?;
        let solved = curve.geometry.solved()?.flattened()?;
        match self.placements.get(id) {
            Some(transform) => placed_curve(*transform, solved.as_ref()).map(Cow::Owned),
            None => Some(solved),
        }
    }

    pub(super) fn range(&self, id: &str) -> Option<[f64; 2]> {
        Some(self.records.edges(id)?.param_range()?.get())
    }

    /// The surface of face `id`, in model coordinates.
    pub(super) fn surface(&self, id: &str) -> Option<Cow<'a, SolvedSurfaceGeometry>> {
        let face = self.records.faces(id)?;
        let surface = self.records.surfaces(face.surface.as_str())?;
        let solved = surface.geometry.solved()?.flattened()?;
        match self.placements.get(id) {
            Some(transform) => placed_surface(*transform, solved.as_ref()).map(Cow::Owned),
            None => Some(solved),
        }
    }

    fn settle(&self, object: &str, wall: &mut ReadWall) -> Result<(), &'static str> {
        let (plate, numbers) = edge_numbers(&wall.edges).ok_or(NO_PLATE_EDGE)?;
        let (plate_shape, plate_vertices) = self.shape(plate).ok_or(NO_SHAPE)?;
        let (shape, vertices) = self.shape(object).ok_or(NO_SHAPE)?;
        let mut edges = Vec::new();
        for number in numbers {
            let id = self.element(plate_shape, "Edge", number).ok_or(NO_SHAPE)?;
            edges.push(self.plate_edge(id, plate_vertices).ok_or(NO_PLATE_EDGE)?);
        }
        let shared = edges
            .iter()
            .enumerate()
            .map(|(index, [edge, _])| {
                [edge.start, edge.end()].map(|end| {
                    edges.iter().enumerate().any(|(other, [edge, _])| {
                        other != index && holds(&[edge.start, edge.end()], end)
                    })
                })
            })
            .collect::<Vec<_>>();
        let meets = shared.iter().flatten().any(|shared| *shared);
        if meets && wall.corner.is_none() {
            return Err("its edges meet without Auto Miter");
        }
        if meets && !wall.gaps.is_zero() {
            return Err("it has a gap and its edges meet");
        }
        if !meets {
            wall.corner = None;
        }

        let matches = |wall: &ReadWall| {
            let mut explained = plate_vertices.to_vec();
            let each = edges.iter().zip(&shared).all(|(sides, shared)| {
                let mut found = 0_usize;
                for edge in sides {
                    let mut own = Vec::new();
                    if agrees(wall, edge, *shared, vertices, &mut own) {
                        found = found.checked_add(1).unwrap_or(2);
                        explained.extend(own);
                    }
                }
                found == 1
            });
            each && (meets || vertices.iter().all(|vertex| holds(&explained, *vertex)))
        };
        let as_stored = matches(wall);
        let even = wall.gaps.gap1 == wall.gaps.gap2;
        let mut swapped = wall.clone();
        swapped.gaps.swapped = true;
        match (as_stored, !even && matches(&swapped)) {
            (true, false) => {}
            (false, true) => *wall = swapped,
            _ => return Err(NO_MATCH),
        }
        if meets {
            let settled: &ReadWall = wall;
            let sides = edges
                .iter()
                .zip(&shared)
                .filter_map(|(sides, shared)| {
                    sides
                        .iter()
                        .find(|edge| agrees(settled, edge, *shared, vertices, &mut Vec::new()))
                        .copied()
                })
                .collect::<Vec<_>>();
            let open = (sides.len() == edges.len())
                .then(|| self.open_gap(shape, settled, &sides))
                .flatten();
            if let Some(corner) = &mut wall.corner {
                corner.open = open;
            }
        }
        Ok(())
    }

    fn open_gap(
        &self,
        shape: &str,
        wall: &ReadWall,
        sides: &[PlateEdge],
    ) -> Option<NonNegativeLength> {
        let gap = NonNegativeLength::from_finite_assigned_real(wall.corner?.min_gap)?;
        for (index, side) in sides.iter().enumerate() {
            for (other_index, other) in sides.iter().enumerate() {
                if index == other_index {
                    continue;
                }
                for (corner, out) in [(side.start, -1.0), (side.end(), 1.0)] {
                    if !holds(&[other.start, other.end()], corner) {
                        continue;
                    }
                    let end = self.end_face(shape, side, &section(wall, side.thickness)?, out)?;
                    let (normal, inner) =
                        self.inner_face(shape, other, &section(wall, other.thickness)?)?;
                    if normal.cross(side.along).norm() > EPS_PERPENDICULAR {
                        return None;
                    }
                    let found = out * (inner.vector_from(side.start).dot(side.along) - end);
                    if (found - gap.get()).abs() > EPS_VERTEX_MM {
                        return None;
                    }
                }
            }
        }
        Some(gap)
    }

    fn end_face(&self, shape: &str, side: &PlateEdge, section: &Section, out: f64) -> Option<f64> {
        let [_, _, _, _, inner_tip, outer_tip] = section.corners;
        let mut found = None;
        for face in self.shape_faces.get(shape)? {
            if self
                .plane_normal(face)
                .is_none_or(|normal| normal.cross(side.along).norm() > EPS_PERPENDICULAR)
            {
                continue;
            }
            let vertices = self.face_vertices(face);
            let Some(vertex) = vertices.first() else {
                continue;
            };
            let along = vertex.vector_from(side.start).dot(side.along);
            if (along - 0.5 * side.length) * out <= 0.0
                || ![inner_tip, outer_tip]
                    .iter()
                    .all(|corner| holds(&vertices, side.at(along, *corner)))
            {
                continue;
            }
            if found.is_some_and(|found: f64| (found - along).abs() > EPS_VERTEX_MM) {
                return None;
            }
            found = Some(along);
        }
        found
    }

    fn inner_face(
        &self,
        shape: &str,
        side: &PlateEdge,
        section: &Section,
    ) -> Option<(Vector3, Point3)> {
        let [_, _, bend_end, _, inner_tip, _] = section.corners;
        self.shape_faces.get(shape)?.iter().find_map(|face| {
            let normal = self
                .plane_normal(face)
                .filter(|normal| normal.dot(side.along).abs() <= EPS_PERPENDICULAR)?;
            let vertices = self.face_vertices(face);
            let on_line = |corner: [f64; 2]| {
                vertices.iter().copied().find(|vertex| {
                    let along = vertex.vector_from(side.start).dot(side.along);
                    vertex.distance(side.at(along, corner)) <= EPS_VERTEX_MM
                })
            };
            on_line(bend_end)?;
            Some((normal, on_line(inner_tip)?))
        })
    }

    fn is_across(&self, contour: &Contour, sketches: &[StoredSketch]) -> bool {
        let normal = sketches
            .iter()
            .find(|sketch| sketch.native_ref.as_deref() == Some(contour.sketch.as_str()))
            .and_then(|sketch| sketch.frame.as_ref())
            .map(|frame| Vector3::from(frame.z_axis));
        let Some(normal) = normal else { return false };
        let Some((plate, numbers)) = edge_numbers(&contour.edges) else {
            return false;
        };
        let Some((shape, vertices)) = self.shape(plate) else {
            return false;
        };
        numbers.into_iter().all(|number| {
            self.element(shape, "Edge", number)
                .and_then(|id| self.plate_edge(id, vertices))
                .is_some_and(|[edge, _]| edge.along.cross(normal).norm() <= EPS_PERPENDICULAR)
        })
    }

    fn plate_edge(&self, id: &str, vertices: &[Point3]) -> Option<[PlateEdge; 2]> {
        let [start, end] = self.ends(id)?;
        let along = end.vector_from(start).unit()?;
        let mut normals = Vec::new();
        for face in self.edge_faces.get(id)? {
            normals.push(self.outward_normal(face)?);
        }
        let [first, second] = normals.as_slice() else {
            return None;
        };
        if [first.dot(*second), first.dot(along), second.dot(along)]
            .iter()
            .any(|cosine| cosine.abs() > EPS_PERPENDICULAR)
        {
            return None;
        }
        let sided = |outward: Vector3, towards: Vector3| {
            let thickness = vertices
                .iter()
                .filter_map(|vertex| {
                    let depth = -vertex.vector_from(start).dot(towards);
                    (depth > EPS_VERTEX_MM
                        && vertex.distance(start.translated(towards, -depth)) <= EPS_VERTEX_MM)
                        .then_some(depth)
                })
                .min_by(f64::total_cmp)?;
            Some(PlateEdge {
                start,
                length: end.distance(start),
                along,
                outward,
                towards,
                thickness,
            })
        };
        Some([sided(*first, *second)?, sided(*second, *first)?])
    }

    fn outward_normal(&self, id: &str) -> Option<Vector3> {
        let face = self.records.faces(id)?;
        let surface = self.surface(id)?;
        outward_plane(face, surface.as_ref()).map(|(_, normal)| Vector3::from(normal))
    }
}

#[cfg(test)]
mod tests;
