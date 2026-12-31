// SPDX-License-Identifier: Apache-2.0
//! COLLADA 1.4 and 1.5 geometry.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::roxmltree::Node;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::transform::Transform;

use crate::dialect::registry_ids::DAE_COLLADA_1;
use cadmpeg_mesh::{malformed, probe, stated_name, Mesh, ReadFile, MAX_NESTING};

type Ids<'a, 'i> = BTreeMap<&'a str, Node<'a, 'i>>;

fn children<'a, 'i: 'a>(
    node: Node<'a, 'i>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children()
        .filter(move |child| child.is_element() && child.tag_name().name() == name)
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children()
        .find(|child| child.is_element() && child.tag_name().name() == name)
}

fn list<T: std::str::FromStr>(node: Node<'_, '_>) -> Result<Vec<T>, CodecError> {
    node.text()
        .unwrap_or_default()
        .split_ascii_whitespace()
        .map(|word| {
            word.parse()
                .map_err(|_| malformed(format_args!("{word} is no COLLADA number")))
        })
        .collect()
}

fn target<'a, 'i>(ids: &Ids<'a, 'i>, node: Node<'a, 'i>, key: &str) -> Option<Node<'a, 'i>> {
    ids.get(node.attribute(key)?.strip_prefix('#')?).copied()
}

fn offset(node: Node<'_, '_>) -> usize {
    node.attribute("offset")
        .and_then(|text| text.parse().ok())
        .unwrap_or(0)
}

fn positions(ids: &Ids<'_, '_>, input: Node<'_, '_>) -> Result<Vec<Point3>, CodecError> {
    let source = target(ids, input, "source")
        .and_then(|vertices| {
            children(vertices, "input")
                .find(|input| input.attribute("semantic") == Some("POSITION"))
        })
        .and_then(|input| target(ids, input, "source"))
        .ok_or_else(|| malformed("a COLLADA primitive names no positions"))?;
    let array = child(source, "float_array")
        .ok_or_else(|| malformed("a COLLADA position source holds no numbers"))?;
    let accessor = child(source, "technique_common").and_then(|node| child(node, "accessor"));
    let stated = |key: &str, default: usize| {
        accessor
            .and_then(|node| node.attribute(key))
            .and_then(|text| text.parse().ok())
            .unwrap_or(default)
    };
    let stride = stated("stride", 3).max(3);
    let numbers: Vec<f64> = list(array)?;
    Ok(numbers
        .get(stated("offset", 0)..)
        .unwrap_or_default()
        .chunks(stride)
        .filter(|row| row.len() >= 3)
        .map(|row| Point3::new(row[0], row[1], row[2]))
        .collect())
}

fn geometry(ids: &Ids<'_, '_>, node: Node<'_, '_>) -> Result<Mesh, CodecError> {
    let mut whole = Mesh::named(node.attribute("name").and_then(stated_name));
    let Some(mesh) = child(node, "mesh") else {
        return Ok(whole);
    };
    for primitive in mesh.children().filter(Node::is_element) {
        let kind = primitive.tag_name().name();
        if !matches!(
            kind,
            "triangles" | "polylist" | "polygons" | "tristrips" | "trifans"
        ) {
            continue;
        }
        let Some(input) = children(primitive, "input")
            .find(|input| input.attribute("semantic") == Some("VERTEX"))
        else {
            continue;
        };
        let stride = children(primitive, "input")
            .map(offset)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| malformed("a COLLADA input states no valid offset"))?;
        let at = offset(input);
        let mut part = Mesh::default();
        for position in positions(ids, input)? {
            part.push_vertex(position)?;
        }
        let mut lanes: Vec<Vec<u32>> = Vec::new();
        for node in primitive
            .descendants()
            .filter(|node| node.has_tag_name("p") || node.tag_name().name() == "p")
        {
            lanes.push(
                list::<u32>(node)?
                    .chunks(stride)
                    .filter_map(|row| row.get(at).copied())
                    .collect(),
            );
        }
        match kind {
            "triangles" => {
                for ring in lanes.iter().flat_map(|lane| lane.chunks_exact(3)) {
                    part.push_polygon(ring);
                }
            }
            "polylist" => {
                let counts: Vec<usize> = child(primitive, "vcount").map_or(Ok(Vec::new()), list)?;
                let lane = lanes.concat();
                let mut rest = lane.as_slice();
                for count in counts {
                    let (ring, after) = rest
                        .split_at_checked(count)
                        .ok_or_else(|| malformed("a COLLADA polylist ends inside a polygon"))?;
                    if count >= 3 {
                        part.push_polygon(ring);
                    }
                    rest = after;
                }
            }
            "polygons" => {
                for ring in lanes.iter().filter(|ring| ring.len() >= 3) {
                    part.push_polygon(ring);
                }
            }
            "tristrips" => {
                for lane in &lanes {
                    for (at, ring) in lane.windows(3).enumerate() {
                        part.triangles.push(if at % 2 == 0 {
                            [ring[0], ring[1], ring[2]]
                        } else {
                            [ring[1], ring[0], ring[2]]
                        });
                    }
                }
            }
            _ => {
                for lane in &lanes {
                    if let [first, rim @ ..] = lane.as_slice() {
                        part.triangles
                            .extend(rim.windows(2).map(|side| [*first, side[0], side[1]]));
                    }
                }
            }
        }
        whole.append(&part)?;
    }
    Ok(whole)
}

fn rotation(axis: [f64; 3], degrees: f64) -> [[f64; 4]; 3] {
    let norm = axis.iter().map(|part| part * part).sum::<f64>().sqrt();
    let [x, y, z] = axis.map(|part| if norm > 0.0 { part / norm } else { 0.0 });
    let (sin, cos) = degrees.to_radians().sin_cos();
    let rest = 1.0 - cos;
    [
        [
            cos + x * x * rest,
            x * y * rest - z * sin,
            x * z * rest + y * sin,
            0.0,
        ],
        [
            y * x * rest + z * sin,
            cos + y * y * rest,
            y * z * rest - x * sin,
            0.0,
        ],
        [
            z * x * rest - y * sin,
            z * y * rest + x * sin,
            cos + z * z * rest,
            0.0,
        ],
    ]
}

fn placement(node: Node<'_, '_>, above: Transform) -> Result<Transform, CodecError> {
    let mut placed = above;
    for step in node.children().filter(Node::is_element) {
        let kind = step.tag_name().name();
        if !matches!(kind, "matrix" | "translate" | "rotate" | "scale") {
            continue;
        }
        let values: Vec<f64> = list(step)?;
        let rows = match (kind, values.as_slice()) {
            ("matrix", m) if m.len() == 16 => {
                let (rows, _) = m.as_chunks::<4>();
                [rows[0], rows[1], rows[2]]
            }
            ("translate", [x, y, z]) => [
                [1.0, 0.0, 0.0, *x],
                [0.0, 1.0, 0.0, *y],
                [0.0, 0.0, 1.0, *z],
            ],
            ("scale", [x, y, z]) => [
                [*x, 0.0, 0.0, 0.0],
                [0.0, *y, 0.0, 0.0],
                [0.0, 0.0, *z, 0.0],
            ],
            ("rotate", [x, y, z, degrees]) => rotation([*x, *y, *z], *degrees),
            _ => return Err(malformed(format_args!("a COLLADA {kind} is incomplete"))),
        };
        let step =
            Transform::affine(rows).ok_or_else(|| malformed("a COLLADA step is not finite"))?;
        placed = placed.compose(step).map_err(malformed)?;
    }
    Ok(placed)
}

pub(crate) fn read(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<ReadFile, CodecError> {
    let text = std::str::from_utf8(bytes).map_err(malformed)?;
    let document = ctx.parse_xml(text.trim_start_matches('\u{feff}'), "COLLADA document")?;
    let root = document.tree().root_element();
    if root.tag_name().name() != "COLLADA" {
        return Err(CodecError::WrongFormat(
            "the document is not COLLADA".to_owned(),
        ));
    }
    let ids: Ids<'_, '_> = root
        .descendants()
        .filter_map(|node| Some((node.attribute("id")?, node)))
        .collect();
    let asset = child(root, "asset");
    let scale = 1000.0
        * asset
            .and_then(|asset| child(asset, "unit"))
            .and_then(|unit| unit.attribute("meter"))
            .and_then(|text| text.trim().parse::<f64>().ok())
            .unwrap_or(1.0);
    let up = asset
        .and_then(|asset| child(asset, "up_axis"))
        .and_then(|node| node.text())
        .map_or("Y_UP", str::trim);
    let rows = match up {
        "Z_UP" => [
            [scale, 0.0, 0.0, 0.0],
            [0.0, scale, 0.0, 0.0],
            [0.0, 0.0, scale, 0.0],
        ],
        "X_UP" => [
            [0.0, -scale, 0.0, 0.0],
            [0.0, 0.0, -scale, 0.0],
            [scale, 0.0, 0.0, 0.0],
        ],
        _ => [
            [scale, 0.0, 0.0, 0.0],
            [0.0, 0.0, -scale, 0.0],
            [0.0, scale, 0.0, 0.0],
        ],
    };
    let base =
        Transform::affine(rows).ok_or_else(|| malformed("the COLLADA unit is not finite"))?;
    let mut file = ReadFile::new(DAE_COLLADA_1);
    let mut place = |node: Node<'_, '_>, placement: Transform, name: Option<String>| {
        let mut mesh = geometry(&ids, node)?
            .placed(placement)
            .ok_or_else(|| malformed("a COLLADA placement leaves the finite range"))?;
        mesh.name = name.or(mesh.name);
        file.meshes.push(mesh);
        Ok::<(), CodecError>(())
    };
    let scene = child(root, "scene")
        .and_then(|scene| child(scene, "instance_visual_scene"))
        .and_then(|instance| target(&ids, instance, "url"));
    let Some(scene) = scene else {
        for node in root
            .descendants()
            .filter(|node| node.is_element() && node.tag_name().name() == "geometry")
        {
            place(node, base, None)?;
        }
        return Ok(file);
    };
    let mut pending: Vec<(Node<'_, '_>, Transform, usize)> = children(scene, "node")
        .map(|node| (node, base, 0))
        .collect();
    let deep = || malformed("the COLLADA nodes nest too deeply");
    pending.reverse();
    while let Some((node, above, depth)) = pending.pop() {
        if depth > MAX_NESTING {
            return Err(deep());
        }
        ctx.charge_entities(1, "COLLADA node")?;
        let placed = placement(node, above)?;
        for instance in children(node, "instance_geometry") {
            let Some(geometry) = target(&ids, instance, "url") else {
                continue;
            };
            place(
                geometry,
                placed,
                node.attribute("name").and_then(stated_name),
            )?;
        }
        let below = depth.checked_add(1).ok_or_else(deep)?;
        let first = pending.len();
        pending.extend(children(node, "node").map(|child| (child, placed, below)));
        pending.extend(
            children(node, "instance_node")
                .filter_map(|instance| target(&ids, instance, "url"))
                .map(|child| (child, placed, below)),
        );
        pending[first..].reverse();
    }
    Ok(file)
}

pub(crate) fn confidence(bytes: &[u8]) -> Confidence {
    let start = probe(bytes);
    if start.windows(8).any(|window| window == b"<COLLADA") {
        Confidence::High
    } else {
        Confidence::No
    }
}
