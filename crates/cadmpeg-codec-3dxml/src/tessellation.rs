// SPDX-License-Identifier: Apache-2.0
//! Reads the tessellated form of a representation: a tree of `<Rep>` nodes, as
//! the `<Root>` of an `<XMLRepresentation>` member or the `<AssociatedXML>` of
//! an inline representation.
//!
//! A bag (`BagRepType`) holds representations. A polygonal representation
//! (`PolygonalRepType`) holds one vertex buffer, faces, levels of detail and
//! edge polylines. The polygonal representations of one bag are the faces and
//! edges of one body, so they become one mesh and one set of lines.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::ops::Range;
use std::rc::Rc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::{fan_indices, strip_indices, StripSwap};
use roxmltree::Node;

use crate::loss::ThreeDxmlLossCode;
use crate::numbers::{self, TupleExactError};
use crate::xml_util::{self, ColorParse, MaterialTargetRef, RgbaColor};

// resource-cap: MAX_REP_TREE_NODES = 4
const MAX_REP_TREE_NODES: usize = 1_048_576;

// resource-cap: MAX_REP_TREE_DEPTH = 1
const MAX_REP_TREE_DEPTH: usize = 128;

// resource-cap: MAX_VERTICES_PER_REP = 4
const MAX_VERTICES_PER_REP: usize = 4_000_000;

// resource-cap: MAX_TRIANGLES_PER_REP = 4
const MAX_TRIANGLES_PER_REP: usize = 8_000_000;

// resource-cap: MAX_POLYLINES_PER_REP = 4
const MAX_POLYLINES_PER_REP: usize = 1_048_576;

// resource-cap: MAX_TEXTURE_CHANNELS = 4
const MAX_TEXTURE_CHANNELS: usize = 8;

/// A material named by `<MaterialApplication>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MaterialUse {
    pub(crate) target: MaterialTargetRef,
    /// The texture coordinate channel the material reads.
    pub(crate) channel: Option<u32>,
}

/// What the file states about the look of a surface, nearest statement first.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Surface {
    pub(crate) color: Option<RgbaColor>,
    pub(crate) material: Option<MaterialUse>,
}

/// What the file states about the look of a line.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LineStyle {
    pub(crate) color: Option<RgbaColor>,
    pub(crate) width: Option<f64>,
}

/// One `<Face>`: its triangles in the mesh of its body.
#[derive(Debug, Clone)]
pub(crate) struct ParsedFace {
    pub(crate) source_id: String,
    pub(crate) triangles: Range<u32>,
    pub(crate) surface: Surface,
}

/// One texture coordinate channel: `dimension` values for each vertex.
#[derive(Debug, Clone)]
pub(crate) struct UvSet {
    pub(crate) channel: u32,
    pub(crate) dimension: u8,
    pub(crate) values: Vec<f64>,
}

/// The faces of one bag that share a vertex layout.
#[derive(Debug, Clone)]
pub(crate) struct ParsedBody {
    pub(crate) key: String,
    pub(crate) name: Option<String>,
    /// The largest deviation of the triangles from the surface, as stated.
    pub(crate) accuracy: Option<f64>,
    pub(crate) positions: Vec<FinitePoint3>,
    pub(crate) normals: Option<Vec<FiniteVector3>>,
    pub(crate) uvs: Vec<UvSet>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) faces: Vec<ParsedFace>,
}

/// One `<Polyline>`.
#[derive(Debug, Clone)]
pub(crate) struct ParsedLine {
    pub(crate) points: Vec<FinitePoint3>,
    pub(crate) style: LineStyle,
}

/// The polylines of one bag.
#[derive(Debug, Clone)]
pub(crate) struct ParsedWire {
    pub(crate) key: String,
    pub(crate) name: Option<String>,
    pub(crate) lines: Vec<ParsedLine>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct ParsedXmlRep {
    pub(crate) bodies: Vec<ParsedBody>,
    pub(crate) wires: Vec<ParsedWire>,
    /// Something the representation holds did not reach the parsed form.
    pub(crate) had_errors: bool,
}

impl ParsedXmlRep {
    pub(crate) fn is_empty(&self) -> bool {
        self.bodies.is_empty() && self.wires.is_empty()
    }
}

/// Parses the bytes of an XML representation member.
pub(crate) fn parse_xml_rep_bytes(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    label: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<ParsedXmlRep>, CodecError> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        losses.push(
            ThreeDxmlLossCode::TessellationInvalid
                .note(format!("`{label}` is not valid UTF-8 XML tessellation")),
        );
        return Ok(None);
    };
    parse_xml_rep_str(ctx, text, label, losses)
}

/// Parses the text of an XML representation.
pub(crate) fn parse_xml_rep_str(
    ctx: &DecodeContext<'_>,
    raw_text: &str,
    label: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<ParsedXmlRep>, CodecError> {
    let text = raw_text.strip_prefix('\u{feff}').unwrap_or(raw_text);
    let doc = match ctx.parse_xml(text, "3DXML XMLRepresentation") {
        Ok(doc) => doc,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(error) => {
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` XML representation could not be parsed: {error}"
            )));
            return Ok(None);
        }
    };
    let root = doc.root_element();
    let tag = root.tag_name().name();
    if !matches!(tag, "XMLRepresentation" | "AssociatedXML" | "Root" | "Rep") {
        losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
            "`{label}` root element `<{tag}>` is not a representation"
        )));
        return Ok(None);
    }
    parse_rep_tree(ctx, root, label, losses).map(Some)
}

/// Parses the representation tree under `root`.
pub(crate) fn parse_rep_tree(
    ctx: &DecodeContext<'_>,
    root: Node<'_, '_>,
    label: &str,
    losses: &mut Vec<LossNote>,
) -> Result<ParsedXmlRep, CodecError> {
    let mut parser = Parser {
        ctx,
        out: ParsedXmlRep::default(),
        tally: Tally::default(),
        vertices: 0,
        triangles: 0,
        lines: 0,
        bags: 0,
    };
    parser.walk(root)?;
    let Parser { mut out, tally, .. } = parser;
    out.had_errors |= tally.report(label, losses);
    Ok(out)
}

/// The problems of one representation, each stated once with its count.
#[derive(Debug, Default)]
struct Tally {
    invalid: std::collections::BTreeMap<String, u64>,
    unread: std::collections::BTreeMap<String, u64>,
    coarser_levels: u64,
}

impl Tally {
    fn report(self, label: &str, losses: &mut Vec<LossNote>) -> bool {
        let damaged = !self.invalid.is_empty() || !self.unread.is_empty();
        for (problem, count) in self.invalid {
            losses.push(
                ThreeDxmlLossCode::TessellationInvalid
                    .note(format!("`{label}`: {problem} ({count} time(s))")),
            );
        }
        for (content, count) in self.unread {
            losses.push(ThreeDxmlLossCode::RepresentationContentUnread.note(format!(
                "`{label}`: {content} is not read ({count} time(s))"
            )));
        }
        if self.coarser_levels > 0 {
            losses.push(ThreeDxmlLossCode::TessellationLodOmitted.note(format!(
                "`{label}`: {} coarser level(s) of detail are omitted",
                self.coarser_levels
            )));
        }
        damaged
    }
}

struct Parser<'c, 'a> {
    ctx: &'c DecodeContext<'a>,
    out: ParsedXmlRep,
    tally: Tally,
    vertices: usize,
    triangles: usize,
    lines: usize,
    bags: u32,
}

/// What a node inherits from the nodes above it.
#[derive(Debug, Clone, Default)]
struct Inherited {
    surface: Surface,
    line: LineStyle,
    accuracy: Option<f64>,
}

/// The parts of one bag while its representations are read.
#[derive(Default)]
struct Bag {
    ordinal: u32,
    name: Option<String>,
    /// Indices into `ParsedXmlRep::bodies`.
    bodies: Vec<usize>,
    lines: Vec<ParsedLine>,
    reps: u32,
}

fn type_is(node: Node<'_, '_>, name: &str) -> bool {
    xml_util::attr_xsi_type(node)
        .is_some_and(|text| text.rsplit(':').next().is_some_and(|local| local == name))
}

fn is_polygonal(node: Node<'_, '_>) -> bool {
    type_is(node, "PolygonalRepType")
        || node
            .children()
            .any(|child| matches!(child.tag_name().name(), "VertexBuffer" | "Faces" | "Edges"))
}

fn positive(node: Node<'_, '_>, name: &str) -> Option<f64> {
    node.attribute(name)
        .and_then(|text| text.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
}

impl Parser<'_, '_> {
    fn invalid(&mut self, problem: impl Into<String>) {
        let count = self.tally.invalid.entry(problem.into()).or_default();
        if let Some(next) = count.checked_add(1) {
            *count = next;
        }
    }

    fn unread(&mut self, content: impl Into<String>) {
        let count = self.tally.unread.entry(content.into()).or_default();
        if let Some(next) = count.checked_add(1) {
            *count = next;
        }
    }

    fn walk(&mut self, root: Node<'_, '_>) -> Result<(), CodecError> {
        // The document element of a member only wraps its `<Root>`.
        let mut stack: Vec<(Node<'_, '_>, Rc<Inherited>, usize)> = Vec::new();
        let default_inherited = Rc::new(Inherited::default());
        if root.tag_name().name() == "XMLRepresentation" {
            for child in root
                .children()
                .filter(Node::is_element)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                stack.push((child, Rc::clone(&default_inherited), 0));
            }
        } else {
            stack.push((root, default_inherited, 0));
        }
        let mut visited = 0_usize;
        while let Some((node, inherited, depth)) = stack.pop() {
            visited = visited.checked_add(1).unwrap_or(MAX_REP_TREE_NODES);
            if visited > MAX_REP_TREE_NODES || depth > MAX_REP_TREE_DEPTH {
                self.invalid("the representation tree exceeds its node or depth limit");
                break;
            }
            if !matches!(node.tag_name().name(), "Root" | "Rep" | "AssociatedXML") {
                self.unread(format!("the element `<{}>`", node.tag_name().name()));
                continue;
            }
            if is_polygonal(node) {
                // A polygonal representation outside a bag is a body of its own.
                let mut bag = self.new_bag(node);
                self.polygonal(node, &inherited, &mut bag)?;
                self.close_bag(bag);
                continue;
            }
            let inherited = self.attributes_of(node, inherited);
            let mut bag = self.new_bag(node);
            let mut nested = Vec::new();
            // A bag of one representation goes by that name when it has none.
            if bag.name.is_none() {
                let mut reps = node
                    .children()
                    .filter(|child| child.tag_name().name() == "Rep" && is_polygonal(*child));
                if let (Some(only), None) = (reps.next(), reps.next()) {
                    bag.name = xml_util::attr_non_empty(only, "name");
                }
            }
            for child in node.children().filter(Node::is_element) {
                match child.tag_name().name() {
                    "SurfaceAttributes" | "LineAttributes" => {}
                    "Rep" if is_polygonal(child) => self.polygonal(child, &inherited, &mut bag)?,
                    "Rep" => nested.push(child),
                    other => self.unread(format!("the element `<{other}>` in a bag")),
                }
            }
            self.close_bag(bag);
            let Some(depth) = depth.checked_add(1) else {
                self.invalid("the representation tree exceeds its node or depth limit");
                break;
            };
            stack.extend(
                nested
                    .into_iter()
                    .rev()
                    .map(|child| (child, Rc::clone(&inherited), depth)),
            );
        }
        Ok(())
    }

    fn new_bag(&mut self, node: Node<'_, '_>) -> Bag {
        let ordinal = self.bags;
        if let Some(next) = self.bags.checked_add(1) {
            self.bags = next;
        }
        Bag {
            ordinal,
            name: xml_util::attr_non_empty(node, "name"),
            ..Bag::default()
        }
    }

    fn close_bag(&mut self, bag: Bag) {
        if !bag.lines.is_empty() {
            self.out.wires.push(ParsedWire {
                key: bag.ordinal.to_string(),
                name: bag.name,
                lines: bag.lines,
            });
        }
    }

    /// The inherited values as `node` restates them, reusing the parent's
    /// allocation when `node` sets none of its own.
    fn attributes_of(&mut self, node: Node<'_, '_>, inherited: Rc<Inherited>) -> Rc<Inherited> {
        let has_accuracy = positive(node, "accuracy").is_some();
        let has_attrs = node.children().any(|child| {
            child.is_element()
                && matches!(
                    child.tag_name().name(),
                    "SurfaceAttributes" | "LineAttributes"
                )
        });
        if !has_accuracy && !has_attrs {
            return inherited;
        }
        let mut next = (*inherited).clone();
        next.accuracy = positive(node, "accuracy").or(next.accuracy);
        for child in node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "SurfaceAttributes" => self.surface(child, &mut next.surface),
                "LineAttributes" => self.line_style(child, &mut next.line),
                _ => {}
            }
        }
        Rc::new(next)
    }

    fn surface(&mut self, node: Node<'_, '_>, surface: &mut Surface) {
        for child in node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "Color" => match xml_util::parse_rgba_color_node(child) {
                    ColorParse::Color(color) => surface.color = Some(color),
                    ColorParse::Invalid | ColorParse::Absent => {
                        self.invalid("a surface colour is invalid");
                    }
                },
                "MaterialApplication" => self.material(child, surface),
                other => self.unread(format!("the surface attribute `<{other}>`")),
            }
        }
    }

    fn material(&mut self, node: Node<'_, '_>, surface: &mut Surface) {
        let channel = match node.attribute("mappingChannel") {
            None => None,
            Some(text) => match text.trim().parse::<u32>() {
                Ok(channel) => Some(channel),
                Err(_) => {
                    self.invalid("a material mapping channel is not a valid index");
                    None
                }
            },
        };
        // `REPLACE` and both sides are what a CADIR binding states.
        if let Some(blend) = node
            .attribute("blendType")
            .filter(|value| *value != "REPLACE")
        {
            self.unread(format!("the material blend type `{blend}`"));
        }
        if let Some(side) = node
            .attribute("mappingSide")
            .filter(|value| *value != "FRONT_AND_BACK")
        {
            self.unread(format!("the material mapping side `{side}`"));
        }
        let mut targets = node
            .children()
            .filter(|child| child.tag_name().name() == "MaterialId")
            .filter_map(|child| child.attribute("id"));
        match targets.next() {
            Some(target) => {
                surface.material = Some(MaterialUse {
                    target: xml_util::parse_urn_reference(target),
                    channel,
                });
            }
            None => self.invalid("a `<MaterialApplication>` names no material"),
        }
        if targets.next().is_some() {
            self.unread("a second material of one `<MaterialApplication>`");
        }
    }

    fn line_style(&mut self, node: Node<'_, '_>, style: &mut LineStyle) {
        if node.attribute("thickness").is_some() {
            match positive(node, "thickness") {
                Some(width) => style.width = Some(width),
                None => self.invalid("a line thickness is invalid"),
            }
        }
        if let Some(line_type) = node.attribute("lineType").filter(|value| *value != "SOLID") {
            self.unread(format!("the line type `{line_type}`"));
        }
        for child in node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "Color" => match xml_util::parse_rgba_color_node(child) {
                    ColorParse::Color(color) => style.color = Some(color),
                    ColorParse::Invalid | ColorParse::Absent => {
                        self.invalid("a line colour is invalid");
                    }
                },
                other => self.unread(format!("the line attribute `<{other}>`")),
            }
        }
    }

    fn polygonal<'n, 'i>(
        &mut self,
        node: Node<'n, 'i>,
        inherited: &Rc<Inherited>,
        bag: &mut Bag,
    ) -> Result<(), CodecError> {
        let rep_ordinal = bag.reps;
        if let Some(next) = bag.reps.checked_add(1) {
            bag.reps = next;
        }
        let inherited = self.attributes_of(node, Rc::clone(inherited));
        let mut buffer = None;
        let mut faces: Vec<Node<'n, 'i>> = Vec::new();
        let mut levels: Vec<Node<'n, 'i>> = Vec::new();
        for child in node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "VertexBuffer" => {
                    if buffer.replace(child).is_some() {
                        self.invalid("a representation holds a second `<VertexBuffer>`");
                    }
                }
                "Faces" => faces.push(child),
                "PolygonalLOD" => levels.push(child),
                "Edges" => self.edges(child, &inherited.line, bag)?,
                "SurfaceAttributes" | "LineAttributes" => {}
                other => self.unread(format!("the element `<{other}>` in a representation")),
            }
        }
        let has_primary = faces.iter().any(|container| {
            container
                .children()
                .any(|face| face.tag_name().name() == "Face")
        });
        let mut accuracy = inherited.accuracy;
        if has_primary {
            if let Some(next) = self
                .tally
                .coarser_levels
                .checked_add(u64_from_index(levels.len()))
            {
                self.tally.coarser_levels = next;
            }
        } else if let Some(finest) = finest_level(&levels) {
            // The levels deviate more the larger their accuracy is.
            let mut omitted = 0_usize;
            if let Some(left) = levels.len().checked_sub(1) {
                omitted = left;
            }
            if let Some(next) = self
                .tally
                .coarser_levels
                .checked_add(u64_from_index(omitted))
            {
                self.tally.coarser_levels = next;
            }
            accuracy = positive(finest, "accuracy").or(accuracy);
            faces.clear();
            for child in finest.children().filter(Node::is_element) {
                match child.tag_name().name() {
                    "Faces" => faces.push(child),
                    "VertexBuffer" => buffer = Some(child),
                    "Edges" => self.edges(child, &inherited.line, bag)?,
                    other => self.unread(format!("the element `<{other}>` in a level of detail")),
                }
            }
            if faces.is_empty() {
                // The faces stand directly in the level.
                faces.push(finest);
            }
        }
        if faces.iter().all(|container| {
            container
                .children()
                .all(|face| face.tag_name().name() != "Face")
        }) {
            for container in &faces {
                for child in container.children().filter(Node::is_element) {
                    let name = child.tag_name().name();
                    if !matches!(
                        name,
                        "Face" | "SurfaceAttributes" | "Faces" | "Edges" | "VertexBuffer"
                    ) {
                        self.unread(format!("the element `<{name}>` among faces"));
                    }
                }
            }
            return Ok(());
        }
        let Some(buffer) = buffer else {
            self.invalid("faces stand without a `<VertexBuffer>`");
            return Ok(());
        };
        let Some(vertices) = self.vertex_buffer(buffer)? else {
            return Ok(());
        };
        self.append(
            vertices,
            &faces,
            &inherited.surface,
            accuracy,
            rep_ordinal,
            bag,
        )
    }

    fn vertex_buffer(&mut self, node: Node<'_, '_>) -> Result<Option<Vertices>, CodecError> {
        let mut positions = None;
        let mut normals = None;
        let mut channels = Vec::new();
        for child in node.children().filter(Node::is_element) {
            let text = child.text().unwrap_or("");
            match child.tag_name().name() {
                "Positions" => positions = Some(text),
                "Normals" => normals = Some(text),
                "TextureCoordinates" => channels.push(child),
                other => self.unread(format!("the vertex attribute `<{other}>`")),
            }
        }
        let Some(text) = positions else {
            self.invalid("a `<VertexBuffer>` has no `<Positions>`");
            return Ok(None);
        };
        let mut remaining = 0_usize;
        if let Some(left) = MAX_VERTICES_PER_REP.checked_sub(self.vertices) {
            remaining = left;
        }
        let positions = match numbers::tuples(
            text,
            remaining,
            |entries| self.charge(entries, std::mem::size_of::<FinitePoint3>()),
            |[x, y, z]| FinitePoint3::new(Point3::new(x, y, z)),
        )? {
            Ok(positions) if positions.is_empty() => {
                self.invalid("`<Positions>` is empty");
                return Ok(None);
            }
            Ok(positions) => positions,
            Err(problem) => {
                self.invalid(format!("`<Positions>` {problem}"));
                return Ok(None);
            }
        };
        let count = positions.len();
        self.vertices = self
            .vertices
            .checked_add(count)
            .unwrap_or(MAX_VERTICES_PER_REP);

        let normals = match normals {
            None => None,
            Some(text) => match numbers::tuples_exact(
                text,
                count,
                |entries| self.charge(entries, std::mem::size_of::<FiniteVector3>()),
                |[x, y, z]| FiniteVector3::new(Vector3::new(x, y, z)),
            )? {
                Ok(normals) => Some(normals),
                Err(TupleExactError::WrongCount(actual)) => {
                    self.invalid(format!(
                        "`<Normals>` holds {actual} normals for {count} positions and is dropped"
                    ));
                    None
                }
                Err(TupleExactError::MoreThan(limit)) => {
                    self.invalid(format!(
                        "`<Normals>` holds more than {limit} normals for {count} positions and is dropped"
                    ));
                    None
                }
                Err(TupleExactError::Problem(problem)) => {
                    self.invalid(format!("`<Normals>` {problem} and is dropped"));
                    None
                }
            },
        };

        let mut uvs: Vec<UvSet> = Vec::new();
        for node in channels {
            let dimension = match node.attribute("dimension").map(str::trim) {
                Some("1D") => 1_u8,
                Some("2D") => 2,
                Some("3D") => 3,
                other => {
                    self.unread(format!(
                        "texture coordinates of dimension `{}`",
                        other.unwrap_or("")
                    ));
                    continue;
                }
            };
            let channel = match node.attribute("channel").map(|text| text.trim().parse()) {
                None => 0,
                Some(Ok(channel)) => channel,
                Some(Err(_)) => {
                    self.invalid("a texture coordinate channel is not a number");
                    continue;
                }
            };
            if uvs.iter().any(|set| set.channel == channel) || uvs.len() >= MAX_TEXTURE_CHANNELS {
                self.unread("a repeated or surplus texture coordinate channel");
                continue;
            }
            let Some(limit) = count.checked_mul(usize::from(dimension)) else {
                self.invalid("`<TextureCoordinates>` size overflows");
                continue;
            };
            match numbers::tuples_exact(
                node.text().unwrap_or(""),
                limit,
                |entries| self.charge(entries, std::mem::size_of::<f64>()),
                |[value]: [f64; 1]| Some(value),
            )? {
                Ok(values) => {
                    uvs.push(UvSet {
                        channel,
                        dimension,
                        values,
                    });
                }
                Err(TupleExactError::WrongCount(actual)) => self.invalid(format!(
                    "`<TextureCoordinates>` holds {actual} values for {count} positions and is dropped"
                )),
                Err(TupleExactError::MoreThan(cap)) => self.invalid(format!(
                    "`<TextureCoordinates>` holds more than {cap} values for {count} positions and is dropped"
                )),
                Err(TupleExactError::Problem(problem)) => {
                    self.invalid(format!("`<TextureCoordinates>` {problem} and is dropped"));
                }
            }
        }
        uvs.sort_by_key(|set| set.channel);
        Ok(Some(Vertices {
            positions,
            normals,
            uvs,
        }))
    }

    fn charge(&self, count: usize, size: usize) -> Result<(), CodecError> {
        let bytes = u64_from_index(count)
            .checked_mul(u64_from_index(size))
            .ok_or_else(|| CodecError::malformed("tessellation byte count overflow"))?;
        self.ctx.retain_bytes(bytes, "retain 3DXML tessellation")
    }

    /// Adds the faces of one representation to the body of its bag that has the
    /// same vertex layout.
    fn append(
        &mut self,
        vertices: Vertices,
        containers: &[Node<'_, '_>],
        surface: &Surface,
        accuracy: Option<f64>,
        rep_ordinal: u32,
        bag: &mut Bag,
    ) -> Result<(), CodecError> {
        let layout = vertices.layout(accuracy);
        let found = bag.bodies.iter().copied().find(|&index| {
            self.out
                .bodies
                .get(index)
                .is_some_and(|body| body_layout(body) == layout)
        });
        let index = match found {
            Some(index) => index,
            None => {
                let variant = bag.bodies.len();
                let key = if variant == 0 {
                    bag.ordinal.to_string()
                } else {
                    format!("{}-{variant}", bag.ordinal)
                };
                let index = self.out.bodies.len();
                self.out.bodies.push(ParsedBody {
                    key,
                    name: bag.name.clone(),
                    accuracy,
                    positions: Vec::new(),
                    normals: vertices.normals.as_ref().map(|_| Vec::new()),
                    uvs: vertices
                        .uvs
                        .iter()
                        .map(|set| UvSet {
                            channel: set.channel,
                            dimension: set.dimension,
                            values: Vec::new(),
                        })
                        .collect(),
                    triangles: Vec::new(),
                    faces: Vec::new(),
                });
                bag.bodies.push(index);
                index
            }
        };
        let Some(body) = self.out.bodies.get_mut(index) else {
            return Ok(());
        };
        let Ok(base) = u32::try_from(body.positions.len()) else {
            return Ok(());
        };
        let count = vertices.positions.len();
        let first_triangle = body.triangles.len();
        let mut faces = Vec::new();
        let mut face_ordinal = 0_u32;
        let mut skipped = Skipped::default();
        let mut surfaces = Vec::new();
        for container in containers {
            for child in container.children().filter(Node::is_element) {
                match child.tag_name().name() {
                    "Face" => surfaces.push((child, *container)),
                    "SurfaceAttributes" | "Faces" | "Edges" | "VertexBuffer" => {}
                    other => {
                        let count = self
                            .tally
                            .unread
                            .entry(format!("the element `<{other}>` among faces"))
                            .or_default();
                        if let Some(next) = count.checked_add(1) {
                            *count = next;
                        }
                    }
                }
            }
        }
        for (face, container) in surfaces {
            let mut look = surface.clone();
            for node in [container, face] {
                for child in node.children().filter(Node::is_element) {
                    if child.tag_name().name() == "SurfaceAttributes" {
                        self.surface(child, &mut look);
                    }
                }
            }
            let Some(body) = self.out.bodies.get_mut(index) else {
                return Ok(());
            };
            let start = body.triangles.len();
            let mut limit = 0_usize;
            if let Some(left) = MAX_TRIANGLES_PER_REP.checked_sub(self.triangles) {
                limit = left;
            }
            let ctx = self.ctx;
            face_triangles(
                face,
                count,
                base,
                limit,
                &mut body.triangles,
                &mut skipped,
                |entries| {
                    let bytes = u64_from_index(entries)
                        .checked_mul(u64_from_index(std::mem::size_of::<[u32; 3]>()))
                        .ok_or_else(|| CodecError::malformed("tessellation byte count overflow"))?;
                    ctx.retain_bytes(bytes, "retain 3DXML tessellation")
                },
            )?;
            let end = body.triangles.len();
            let mut added_here = 0_usize;
            if let Some(left) = end.checked_sub(start) {
                added_here = left;
            }
            self.triangles = self
                .triangles
                .checked_add(added_here)
                .unwrap_or(MAX_TRIANGLES_PER_REP);
            if let (Ok(start), Ok(end)) = (u32::try_from(start), u32::try_from(end)) {
                if end > start {
                    faces.push(ParsedFace {
                        source_id: format!("r{rep_ordinal}f{face_ordinal}"),
                        triangles: start..end,
                        surface: look,
                    });
                }
            }
            if let Some(next) = face_ordinal.checked_add(1) {
                face_ordinal = next;
            }
        }
        if skipped.indices > 0 {
            self.invalid("faces name vertices the buffer does not hold");
        }
        if skipped.runs > 0 {
            self.invalid("faces hold runs that form no triangle");
        }
        if skipped.over_limit {
            self.invalid("the triangle limit is reached");
        }
        let Some(body) = self.out.bodies.get_mut(index) else {
            return Ok(());
        };
        let mut added = 0_usize;
        if let Some(left) = body.triangles.len().checked_sub(first_triangle) {
            added = left;
        }
        if added == 0 {
            return Ok(());
        }
        body.faces.append(&mut faces);
        body.positions.extend(vertices.positions);
        if let (Some(all), Some(new)) = (body.normals.as_mut(), vertices.normals) {
            all.extend(new);
        }
        for (all, new) in body.uvs.iter_mut().zip(vertices.uvs) {
            all.values.extend(new.values);
        }
        Ok(())
    }

    fn edges(
        &mut self,
        node: Node<'_, '_>,
        inherited: &LineStyle,
        bag: &mut Bag,
    ) -> Result<(), CodecError> {
        let mut style = inherited.clone();
        for child in node.children().filter(Node::is_element) {
            if child.tag_name().name() == "LineAttributes" {
                self.line_style(child, &mut style);
            }
        }
        for child in node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "LineAttributes" => {}
                "Polyline" => self.polyline(child, &style, bag)?,
                other => self.unread(format!("the element `<{other}>` among edges")),
            }
        }
        Ok(())
    }

    fn polyline(
        &mut self,
        node: Node<'_, '_>,
        inherited: &LineStyle,
        bag: &mut Bag,
    ) -> Result<(), CodecError> {
        let mut style = inherited.clone();
        for child in node.children().filter(Node::is_element) {
            if child.tag_name().name() == "LineAttributes" {
                self.line_style(child, &mut style);
            }
        }
        if self.lines >= MAX_POLYLINES_PER_REP {
            self.invalid("the polyline limit is reached");
            return Ok(());
        }
        let Some(text) = node.attribute("vertices") else {
            self.invalid("a `<Polyline>` states no vertices");
            return Ok(());
        };
        let mut remaining = 0_usize;
        if let Some(left) = MAX_VERTICES_PER_REP.checked_sub(self.vertices) {
            remaining = left;
        }
        match numbers::tuples(
            text,
            remaining,
            |entries| self.charge(entries, std::mem::size_of::<FinitePoint3>()),
            |[x, y, z]| FinitePoint3::new(Point3::new(x, y, z)),
        )? {
            Ok(points) if points.len() >= 2 => {
                self.vertices = self
                    .vertices
                    .checked_add(points.len())
                    .unwrap_or(MAX_VERTICES_PER_REP);
                if let Some(next) = self.lines.checked_add(1) {
                    self.lines = next;
                }
                bag.lines.push(ParsedLine { points, style });
            }
            Ok(_) => self.invalid("a `<Polyline>` has fewer than two points"),
            Err(problem) => self.invalid(format!("a `<Polyline>` {problem}")),
        }
        Ok(())
    }
}

struct Vertices {
    positions: Vec<FinitePoint3>,
    normals: Option<Vec<FiniteVector3>>,
    uvs: Vec<UvSet>,
}

/// What two vertex buffers must share to stand in one mesh.
type Layout = (bool, Vec<(u32, u8)>, Option<u64>);

impl Vertices {
    fn layout(&self, accuracy: Option<f64>) -> Layout {
        (
            self.normals.is_some(),
            self.uvs
                .iter()
                .map(|set| (set.channel, set.dimension))
                .collect(),
            accuracy.map(f64::to_bits),
        )
    }
}

fn body_layout(body: &ParsedBody) -> Layout {
    (
        body.normals.is_some(),
        body.uvs
            .iter()
            .map(|set| (set.channel, set.dimension))
            .collect(),
        body.accuracy.map(f64::to_bits),
    )
}

/// The level that deviates least from the surface.
fn finest_level<'n, 'i>(levels: &[Node<'n, 'i>]) -> Option<Node<'n, 'i>> {
    levels.iter().copied().min_by(|a, b| {
        let a = positive(*a, "accuracy").unwrap_or(f64::INFINITY);
        let b = positive(*b, "accuracy").unwrap_or(f64::INFINITY);
        a.total_cmp(&b)
    })
}

#[derive(Default)]
struct Skipped {
    indices: u64,
    runs: u64,
    over_limit: bool,
}

/// Appends the triangles of the `triangles`, `strips` and `fans` lists of a
/// face without buffering a whole run. Runs are separated by commas. A triangle
/// that names a missing vertex is skipped alone, so the winding of the rest of
/// its strip stays.
fn face_triangles(
    face: Node<'_, '_>,
    vertex_count: usize,
    base: u32,
    limit: usize,
    out: &mut Vec<[u32; 3]>,
    skipped: &mut Skipped,
    mut charge: impl FnMut(usize) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    const MISSING: u32 = u32::MAX;
    let start = out.len();
    let mut push =
        |corners: [u32; 3], out: &mut Vec<[u32; 3]>, over: &mut bool| -> Result<bool, CodecError> {
            if corners.contains(&MISSING) {
                return Ok(true);
            }
            if out.len().checked_sub(start).is_some_and(|n| n >= limit) {
                *over = true;
                return Ok(false);
            }
            charge(1)?;
            out.push(corners);
            Ok(true)
        };
    let mut over = false;
    let index = |token: &str, skipped: &mut Skipped| -> u32 {
        match token.parse::<u32>() {
            Ok(value) if usize::try_from(value).is_ok_and(|value| value < vertex_count) => {
                base.checked_add(value).unwrap_or(MISSING)
            }
            _ => {
                if let Some(next) = skipped.indices.checked_add(1) {
                    skipped.indices = next;
                }
                MISSING
            }
        }
    };
    for kind in ["triangles", "strips", "fans"] {
        let Some(text) = face.attribute(kind) else {
            continue;
        };
        if kind == "triangles" {
            let mut triple = [0_u32; 3];
            let mut filled = 0_usize;
            for token in numbers::tokens(text) {
                let value = index(token, skipped);
                if let Some(slot) = triple.get_mut(filled) {
                    *slot = value;
                }
                filled = filled.checked_add(1).unwrap_or(filled);
                if filled == 3 {
                    filled = 0;
                    if !push(triple, out, &mut over)? {
                        skipped.over_limit = true;
                        return Ok(());
                    }
                }
            }
            if filled != 0 {
                if let Some(next) = skipped.runs.checked_add(1) {
                    skipped.runs = next;
                }
            }
            continue;
        }
        for part in text.split(',') {
            let mut seen = 0_usize;
            let iter = part.split_ascii_whitespace().map(|token| {
                seen = seen.checked_add(1).unwrap_or(seen);
                index(token, skipped)
            });
            let triangles: Box<dyn Iterator<Item = [u32; 3]>> = if kind == "strips" {
                Box::new(strip_indices(iter, StripSwap::Trailing))
            } else {
                Box::new(fan_indices(iter))
            };
            for triangle in triangles {
                if !push(triangle, out, &mut over)? {
                    break;
                }
            }
            if over {
                skipped.over_limit = true;
                return Ok(());
            }
            if seen > 0 && seen < 3 {
                if let Some(next) = skipped.runs.checked_add(1) {
                    skipped.runs = next;
                }
            }
        }
    }
    skipped.over_limit |= over;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{face_triangles, Skipped};

    #[test]
    fn face_triangles_stops_without_charging_at_zero_limit() {
        let doc = roxmltree::Document::parse(
            r#"<Face triangles="0 1 2 0 1 2" strips="0 1 2 3 4" fans="0 1 2 3"/>"#,
        )
        .expect("xml");
        let mut out = Vec::new();
        let mut skipped = Skipped::default();
        let mut charged = 0_usize;
        face_triangles(
            doc.root_element(),
            5,
            0,
            0,
            &mut out,
            &mut skipped,
            |entries| {
                charged += entries;
                Ok(())
            },
        )
        .expect("ok");
        assert!(out.is_empty());
        assert_eq!(charged, 0);
        assert!(skipped.over_limit);
    }
}
