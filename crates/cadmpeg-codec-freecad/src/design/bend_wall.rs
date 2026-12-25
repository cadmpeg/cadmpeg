// SPDX-License-Identifier: Apache-2.0
//! The wall of the `SheetMetal` add-on: a Python feature of class
//! `SMBendWall` that bends a wall up from edges of a plate
//! (`docs/formats/freecad_fcstd.md` §8).

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sheet_metal::{BendPosition, HeightDatum};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, FiniteReal, NonNegativeLength, PositiveLength};
use cadmpeg_ir::topology::Sense;

use super::body::ReadBody;
use super::feature::ReadFeature;
use super::operand::{Links, ReadSelection};
use super::operation::ReadOperation;
use super::v11::sketches::StoredSketch;
use super::{property, ObjectRecord, PropertyRecord};
use crate::topology_transfer::TopologyOccurrence;

use self::flat::FlatState;

pub(super) mod flat;

/// The scalar properties that a wall states as dimensions.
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

/// The distance, in millimetres, below which a stored vertex is a predicted
/// one. A stored coordinate is a decimal of 15 significant digits.
pub(super) const EPS_VERTEX_MM: f64 = 1.0e-6;
/// The sine or cosine below which two directions are perpendicular.
pub(super) const EPS_PERPENDICULAR: f64 = 1.0e-9;

/// A wall, or why it stays native.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadBendWall {
    /// The scalar properties of the object, by name.
    pub(super) parameters: BTreeMap<NonBlankString, String>,
    pub(super) wall: Result<ReadWall, &'static str>,
    /// The sketch that shapes the wall.
    contour: Option<Contour>,
}

/// A sketch that shapes a wall, and the edges the wall is on.
#[derive(Debug, Clone, PartialEq)]
struct Contour {
    /// The sketch object.
    sketch: String,
    edges: ReadSelection,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadWall {
    /// The `baseObject` property.
    pub(super) edges: ReadSelection,
    pub(super) length: PositiveLength,
    pub(super) datum: HeightDatum,
    pub(super) angle: Angle,
    /// The inside bend radius.
    pub(super) radius: PositiveLength,
    pub(super) position: BendPosition,
    pub(super) gaps: Gaps,
    pub(super) relief: Option<ReadRelief>,
    pub(super) k_factor: Option<FiniteReal>,
    /// How walls on edges with a common vertex meet.
    pub(super) corner: Option<ReadCorner>,
    /// The object stores its unfolded shape.
    unfold: bool,
    /// The flat state that the unfolded shape shows.
    pub(super) flat: Option<FlatState>,
}

/// The setbacks of a wall from the ends of its edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Gaps {
    pub(super) gap1: NonNegativeLength,
    pub(super) gap2: NonNegativeLength,
    /// Whether `gap1` is at the end of the edge, not at its start.
    pub(super) swapped: bool,
}

impl Gaps {
    pub(super) fn is_zero(self) -> bool {
        self.gap1.get() <= 0.0 && self.gap2.get() <= 0.0
    }

    /// The setbacks at the start and at the end of the edge.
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
    /// `min_gap`, where at each common corner the stored walls end square to
    /// their edges, each that far short of the other wall's inner face.
    pub(super) open: Option<NonNegativeLength>,
}

/// Whether `object` is a wall of the `SheetMetal` add-on.
pub(super) fn is_bend_wall(object: &ObjectRecord, properties: &[&PropertyRecord]) -> bool {
    is_command(object, properties, "SheetMetalCmd", "SMBendWall")
}

/// Whether `object` is a Python feature of class `class` of the `SheetMetal`
/// module `module`.
pub(super) fn is_command(
    object: &ObjectRecord,
    properties: &[&PropertyRecord],
    module: &str,
    class: &str,
) -> bool {
    matches!(
        object.type_name.as_str(),
        "PartDesign::FeaturePython" | "Part::FeaturePython"
    ) && property(properties, "Proxy").is_some_and(|proxy| {
        proxy.type_name == "App::PropertyPythonObject"
            && proxy.values().iter().any(|value| {
                value.attributes.get("class").map(String::as_str) == Some(class)
                    && value.attributes.get("module").map(String::as_str) == Some(module)
            })
    })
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
        super::scalar_named(ctx, owned, "length")?.and_then(PositiveLength::from_assigned_real),
        "its length is not a positive number"
    );
    let radius = stated!(
        super::scalar_named(ctx, owned, "radius")?.and_then(PositiveLength::from_assigned_real),
        "its bend radius is not a positive number"
    );
    let degrees = stated!(
        super::scalar_named(ctx, owned, "angle")?,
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
    let datum = match super::enumeration_label(ctx, owned, "LengthSpec")?.as_deref() {
        Some("Outer Sharp") => HeightDatum::OuterSharp,
        Some("Inner Sharp") => HeightDatum::InnerSharp,
        Some("Leg") => return Ok(Err("its length is of the kind Leg")),
        Some("Tangential") => return Ok(Err("its length is of the kind Tangential")),
        _ => return Ok(Err("its kind of length is not known")),
    };
    let position = match (
        super::enumeration_label(ctx, owned, "BendType")?.as_deref(),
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

/// The value of scalar property `name`, and zero where the object has none.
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
    let shape = match super::enumeration_label(ctx, owned, "reliefType")?.as_deref() {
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

/// The object whose edges `selection` names, and their numbers.
fn edge_numbers(selection: &ReadSelection) -> Option<(&str, Vec<usize>)> {
    element_numbers(selection, "Edge")
}

/// The object whose elements of kind `kind` `selection` names, and their
/// numbers.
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

/// Compares each sheet-metal object with the shape it stores. An object whose
/// shape does not have the vertices its properties give stays native. A wall
/// that a sketch shapes stays native too, and the direction of its edge tells
/// why.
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

/// The object whose result each member of a Body starts from: the last member
/// before it that can change the state of the Body.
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
            // A flat pattern is a result beside the history of its Body.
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

/// A sketch shapes the wall.
const CONTOUR: &str = "a sketch shapes it, and that sketch is not known to be its outline";
/// The sketch that shapes the wall lies in a plane that its edge is normal to.
const CONTOUR_ACROSS: &str =
    "its sketch is a section across the edge, and the outline of a flange lies in the plane of the wall";
const NO_SHAPE: &str = "its shape or that of its plate is not decoded";
const NO_PLATE_EDGE: &str =
    "its edge is not a straight edge between two perpendicular planar faces";
const NO_MATCH: &str = "its stored shape does not agree with its properties";

/// The decoded shapes of the document, by the property that stores each.
pub(super) struct StoredShapes<'a> {
    shapes: HashMap<&'a str, &'a str>,
    occurrences: HashMap<(&'a str, &'a str, usize), Option<&'a str>>,
    vertices: HashMap<&'a str, Vec<Point3>>,
    /// The faces of the shape a property stores.
    pub(super) shape_faces: HashMap<&'a str, Vec<&'a str>>,
    points: HashMap<&'a str, Point3>,
    edges: HashMap<&'a str, &'a cadmpeg_ir::topology::Edge>,
    faces: HashMap<&'a str, &'a cadmpeg_ir::topology::Face>,
    surfaces: HashMap<&'a str, &'a cadmpeg_ir::geometry::Surface>,
    curves: HashMap<&'a str, &'a cadmpeg_ir::geometry::Curve>,
    /// The edges that bound a face.
    pub(super) face_edges: HashMap<&'a str, Vec<&'a str>>,
    /// The faces that an edge bounds.
    pub(super) edge_faces: HashMap<&'a str, Vec<&'a str>>,
}

/// One picked edge. An offset from its start is a distance along the edge, one
/// out of the plate, and one towards the side of the edge.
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

/// The corners of the section of a wall, out of the plate and towards the side
/// of the edge.
struct Section {
    /// The distance from the edge back to the line the bend starts at.
    setback: f64,
    /// The length of the wall beyond the bend.
    wall: f64,
    corners: [[f64; 2]; 6],
}

/// The section of `wall` on a plate of `thickness`. `None` where the bend
/// takes the whole length.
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
    // `across` points from the outer face of the wall to its inner face, and
    // `up` from the bend to the free end.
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

/// The corners that a rectangular relief of `relief` leaves at an end `at` of a
/// wall, where `out` is 1 at the end of the edge and -1 at its
/// start: the corners it cuts, then those it leaves on the start line of the
/// bend and on the edge.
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

/// Whether the vertices of the wall's shape are those that `wall` gives on
/// `edge`. `shared` states which ends of the edge another picked edge has too:
/// the wall is mitred there, so only the lines of its corners are compared.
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

impl<'a> StoredShapes<'a> {
    pub(super) fn new(
        ir: &'a CadIr,
        properties: &'a [PropertyRecord],
        occurrences: &'a [TopologyOccurrence],
    ) -> Self {
        let topology = &ir.geometry;
        let positions = topology
            .points
            .iter()
            .map(|point| (point.id.as_str(), point.position().get()))
            .collect::<HashMap<_, _>>();
        let points = topology
            .vertices
            .iter()
            .filter_map(|vertex| Some((vertex.id.as_str(), *positions.get(vertex.point.as_str())?)))
            .collect::<HashMap<_, _>>();
        let mut vertices = HashMap::<_, Vec<_>>::new();
        let mut shape_faces = HashMap::<_, Vec<_>>::new();
        for occurrence in occurrences {
            if occurrence.indexed_name == "Face" {
                shape_faces
                    .entry(occurrence.property.as_str())
                    .or_default()
                    .push(occurrence.topology_id.as_str());
            }
            if occurrence.indexed_name == "Vertex" {
                if let Some(point) = points.get(occurrence.topology_id.as_str()) {
                    vertices
                        .entry(occurrence.property.as_str())
                        .or_default()
                        .push(*point);
                }
            }
        }
        let loops = topology
            .loops
            .iter()
            .map(|face_loop| (face_loop.id.as_str(), face_loop.face.as_str()))
            .collect::<HashMap<_, _>>();
        let mut face_edges = HashMap::<_, Vec<_>>::new();
        let mut edge_faces = HashMap::<_, Vec<_>>::new();
        for coedge in &topology.coedges {
            if let Some(face) = loops.get(coedge.owner_loop.as_str()) {
                let edge = coedge.edge.as_str();
                face_edges.entry(*face).or_default().push(edge);
                edge_faces.entry(edge).or_default().push(*face);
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
            points,
            edges: topology
                .edges
                .iter()
                .map(|edge| (edge.id.as_str(), edge))
                .collect(),
            faces: topology
                .faces
                .iter()
                .map(|face| (face.id.as_str(), face))
                .collect(),
            surfaces: topology
                .surfaces
                .iter()
                .map(|surface| (surface.id.as_str(), surface))
                .collect(),
            curves: topology
                .curves
                .iter()
                .map(|curve| (curve.id.as_str(), curve))
                .collect(),
            face_edges,
            edge_faces,
        }
    }

    /// The property that stores the shape of object `owner`, and the shape's
    /// vertices.
    pub(super) fn shape(&self, owner: &str) -> Option<(&'a str, &[Point3])> {
        let property = *self.shapes.get(owner)?;
        Some((property, self.vertices.get(property)?.as_slice()))
    }

    /// The element `kind` number `number` of the shape that `property` stores.
    pub(super) fn element(&self, property: &str, kind: &str, number: usize) -> Option<&'a str> {
        self.occurrences
            .get(&(property, kind, number))
            .copied()
            .flatten()
    }

    /// The start and the end of edge `id`.
    pub(super) fn ends(&self, id: &str) -> Option<[Point3; 2]> {
        let ends = self.edges.get(id)?.ends.as_ref()?;
        Some([
            *self.points.get(ends.start.as_str())?,
            *self.points.get(ends.end.as_str())?,
        ])
    }

    /// The curve of edge `id`, in model coordinates.
    pub(super) fn curve(&self, id: &str) -> Option<Cow<'a, SolvedCurveGeometry>> {
        let edge = self.edges.get(id)?;
        let curve = self.curves.get(edge.curve()?.as_str())?;
        curve.geometry.solved()?.flattened()
    }

    /// The parameters of the curve at the start and the end of edge `id`.
    pub(super) fn range(&self, id: &str) -> Option<[f64; 2]> {
        Some(self.edges.get(id)?.param_range()?.get())
    }

    /// The surface of face `id`, in model coordinates.
    pub(super) fn surface(&self, id: &str) -> Option<Cow<'a, SolvedSurfaceGeometry>> {
        let face = self.faces.get(id)?;
        let surface = self.surfaces.get(face.surface.as_str())?;
        surface.geometry.solved()?.flattened()
    }

    /// Compares `wall` with the shape of `object`, and states which end of its
    /// edges `gap1` is at.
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

        // The wall turns towards the face the edge lies on that is not the side
        // of the plate. The shape tells which of the two that is.
        let matches = |wall: &ReadWall| {
            let mut explained = plate_vertices.to_vec();
            let each = edges.iter().zip(&shared).all(|(sides, shared)| {
                let mut found = 0;
                for edge in sides {
                    let mut own = Vec::new();
                    if agrees(wall, edge, *shared, vertices, &mut own) {
                        found += 1;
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

    /// The gap that `wall` sets at its common corners, where the planes of
    /// `shape` show it: the end face of each of the two walls at a corner is
    /// square to the edge of its wall, parallel to the inner face of the other
    /// wall, and the gap short of it. `sides` holds the edges of the wall.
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

    /// How far along `side` the plane of the end face of its wall is, at the
    /// end of the edge where `out` is 1 and at its start where `out` is -1.
    /// `None` where the wall does not end in one face square to the edge.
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

    /// The normal and a point of the inner face of the wall on `side`: the
    /// planar face along the edge that runs from the end of the bend to the
    /// free end of the wall.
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

    /// Whether each edge of `contour` is a plate edge normal to the plane of its
    /// sketch.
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
        let Some(shape) = self.shapes.get(plate).copied() else {
            return false;
        };
        let Some(vertices) = self.vertices.get(shape) else {
            return false;
        };
        numbers.into_iter().all(|number| {
            self.occurrences
                .get(&(shape, "Edge", number))
                .copied()
                .flatten()
                .and_then(|id| self.plate_edge(id, vertices))
                .is_some_and(|[edge, _]| edge.along.cross(normal).norm() <= EPS_PERPENDICULAR)
        })
    }

    /// The edge `id` of a plate with `vertices`, with each of its two faces as
    /// the side of the plate.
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
        // Two planes that meet at an angle meet in a line, so the edge is
        // straight.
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

    /// The normal of planar face `id`, out of its body.
    fn outward_normal(&self, id: &str) -> Option<Vector3> {
        let face = self.faces.get(id)?;
        let shown = self.surface(id)?;
        let SolvedSurfaceGeometry::Plane(plane) = shown.as_ref() else {
            return None;
        };
        let normal = *plane.frame().axis().as_raw();
        Some(match face.sense {
            Sense::Forward => normal,
            Sense::Reversed => normal.scale(-1.0),
        })
    }
}

#[cfg(test)]
mod tests;
