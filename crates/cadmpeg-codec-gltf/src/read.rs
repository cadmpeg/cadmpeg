// SPDX-License-Identifier: Apache-2.0
//! glTF 2.0, JSON and binary.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use base64::Engine as _;
use cadmpeg_core::bytes::{assemble_f32_le, assemble_u16_le, assemble_u32_le};
use cadmpeg_core::decode::{index_from_u32, CompanionLoad, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::transform::Transform;
use serde_json::Value;

use crate::dialect::registry_ids::{GLTF_GLB_2_0, GLTF_JSON_2_0};
use cadmpeg_mesh::{malformed, probe, stated_name, Mesh, MeshLossCode, ReadFile, MAX_NESTING};

const MAGIC: &[u8] = b"glTF";
const JSON_CHUNK: u32 = 0x4e4f_534a;
const BINARY_CHUNK: u32 = 0x004e_4942;
const MILLIMETRES: f64 = 1000.0;

pub(crate) fn confidence(bytes: &[u8]) -> Confidence {
    if bytes.starts_with(MAGIC) {
        return Confidence::High;
    }
    let start = probe(bytes).trim_ascii_start();
    let holds = |word: &[u8]| bytes.windows(word.len()).any(|window| window == word);
    if start.starts_with(b"{")
        && holds(b"\"asset\"")
        && (holds(b"\"accessors\"") || holds(b"\"bufferViews\"") || holds(b"\"meshes\""))
    {
        Confidence::Medium
    } else {
        Confidence::No
    }
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    Some(assemble_u32_le(*bytes.get(at..)?.first_chunk()?))
}

fn chunks(bytes: &[u8]) -> Result<(&[u8], Option<&[u8]>), CodecError> {
    let mut rest = bytes.get(12..).unwrap_or_default();
    let mut json = None;
    let mut binary = None;
    while let (Some(length), Some(kind)) = (word(rest, 0), word(rest, 4)) {
        let (chunk, after) = rest
            .get(8..)
            .and_then(|content| content.split_at_checked(index_from_u32(length)))
            .ok_or_else(|| malformed("a glTF chunk ends after the file"))?;
        match kind {
            JSON_CHUNK => json = json.or(Some(chunk)),
            BINARY_CHUNK => binary = binary.or(Some(chunk)),
            _ => {}
        }
        rest = after;
    }
    Ok((
        json.ok_or_else(|| malformed("the binary glTF holds no JSON chunk"))?,
        binary,
    ))
}

fn index(value: &Value, key: &str) -> Option<usize> {
    usize::try_from(value.get(key)?.as_u64()?).ok()
}

fn item<'v>(root: &'v Value, list: &str, at: usize) -> Result<&'v Value, CodecError> {
    root.get(list)
        .and_then(|list| list.get(at))
        .ok_or_else(|| malformed(format_args!("the glTF names an absent record {list}[{at}]")))
}

fn numbers<const N: usize>(value: Option<&Value>) -> Option<[f64; N]> {
    let list = value?.as_array()?;
    let numbers: Vec<f64> = list.iter().filter_map(Value::as_f64).collect();
    numbers.try_into().ok()
}

fn percent_decoded(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((first, tail)) = rest.split_first() {
        let code = (*first == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        if let Some(code) = code {
            bytes.push(code);
            rest = &tail[2..];
        } else {
            bytes.push(*first);
            rest = tail;
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn buffer(
    ctx: &DecodeContext<'_>,
    record: &Value,
    binary: Option<&[u8]>,
) -> Result<Vec<u8>, CodecError> {
    let Some(uri) = record.get("uri").and_then(Value::as_str) else {
        return binary
            .map(<[u8]>::to_vec)
            .ok_or_else(|| malformed("a glTF buffer states no data"));
    };
    if let Some(data) = uri.strip_prefix("data:") {
        let text = data
            .split_once(";base64,")
            .map(|(_, text)| text)
            .ok_or_else(|| malformed("a glTF data URI is not base64"))?;
        return base64::engine::general_purpose::STANDARD
            .decode(text)
            .map_err(malformed);
    }
    match ctx.open_companion(None, &percent_decoded(uri))? {
        CompanionLoad::Loaded { view, .. } => Ok(view.window().to_vec()),
        CompanionLoad::Unavailable(reason) => Err(malformed(format_args!(
            "the glTF buffer {uri} is not available: {reason}"
        ))),
    }
}

struct Scene<'v> {
    root: &'v Value,
    buffers: Vec<Vec<u8>>,
}

impl Scene<'_> {
    fn accessor(&self, at: usize, width: usize) -> Result<Vec<f64>, CodecError> {
        let accessor = item(self.root, "accessors", at)?;
        if accessor.get("sparse").is_some() {
            return Err(CodecError::NotImplemented(
                "sparse glTF accessors are not read".to_owned(),
            ));
        }
        let count = index(accessor, "count").unwrap_or(0);
        let kind = index(accessor, "componentType").unwrap_or(0);
        let size: usize = match kind {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(malformed("a glTF accessor states no component type")),
        };
        let normalized = accessor.get("normalized").and_then(Value::as_bool) == Some(true);
        let view = item(
            self.root,
            "bufferViews",
            index(accessor, "bufferView").ok_or_else(|| {
                CodecError::NotImplemented(
                    "a glTF accessor states no buffer view; compressed meshes are not read"
                        .to_owned(),
                )
            })?,
        )?;
        let absent = || malformed("a glTF buffer view names an absent buffer");
        let bytes = self
            .buffers
            .get(index(view, "buffer").ok_or_else(absent)?)
            .ok_or_else(absent)?;
        let short = || malformed("a glTF accessor ends after its buffer");
        let row_bytes = size.checked_mul(width).ok_or_else(short)?;
        let stride = index(view, "byteStride")
            .filter(|stride| *stride > 0)
            .unwrap_or(row_bytes);
        if stride < row_bytes || row_bytes == 0 {
            return Err(malformed("the rows of a glTF buffer view overlap"));
        }
        let start = index(view, "byteOffset")
            .unwrap_or(0)
            .checked_add(index(accessor, "byteOffset").unwrap_or(0))
            .ok_or_else(short)?;
        if count == 0 {
            return Ok(Vec::new());
        }
        // The last row can end before a whole stride.
        let rows = bytes.get(start..).ok_or_else(short)?.chunks(stride);
        if rows.len() < count {
            return Err(short());
        }
        let mut values = Vec::with_capacity(count.checked_mul(width).ok_or_else(short)?);
        for row in rows.take(count) {
            let row = row.get(..row_bytes).ok_or_else(short)?;
            for raw in row.chunks_exact(size) {
                let (value, limit) = match (kind, raw) {
                    (5120, [a]) => (f64::from(a.cast_signed()), 127.0),
                    (5121, [a]) => (f64::from(*a), 255.0),
                    (5122, [a, b]) => (f64::from(assemble_u16_le([*a, *b]).cast_signed()), 32767.0),
                    (5123, [a, b]) => (f64::from(assemble_u16_le([*a, *b])), 65535.0),
                    (5125, [a, b, c, d]) => (
                        f64::from(assemble_u32_le([*a, *b, *c, *d])),
                        4_294_967_295.0,
                    ),
                    (_, [a, b, c, d]) => (f64::from(assemble_f32_le([*a, *b, *c, *d])), 1.0),
                    _ => return Err(short()),
                };
                values.push(if normalized {
                    (value / limit).max(-1.0)
                } else {
                    value
                });
            }
        }
        Ok(values)
    }

    fn mesh(&self, at: usize) -> Result<Mesh, CodecError> {
        let record = item(self.root, "meshes", at)?;
        let mut mesh = Mesh::named(
            record
                .get("name")
                .and_then(Value::as_str)
                .and_then(stated_name),
        );
        for primitive in record
            .get("primitives")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let mode = index(primitive, "mode").unwrap_or(4);
            if !(4..=6).contains(&mode) {
                continue;
            }
            let Some(position) = primitive
                .get("attributes")
                .and_then(|attributes| index(attributes, "POSITION"))
            else {
                continue;
            };
            let mut part = Mesh::default();
            for row in self.accessor(position, 3)?.chunks_exact(3) {
                part.push_vertex(Point3::new(row[0], row[1], row[2]))?;
            }
            let order: Vec<u32> = match index(primitive, "indices") {
                Some(at) => self
                    .accessor(at, 1)?
                    .into_iter()
                    .map(|value| {
                        cadmpeg_core::convert::truncate_f64_to_u32(value)
                            .ok_or_else(|| malformed("a glTF index is no whole number"))
                    })
                    .collect::<Result<_, _>>()?,
                None => (0_u32..).take(part.positions.len()).collect(),
            };
            match (mode, order.as_slice()) {
                (4, order) => part.triangles.extend(
                    order
                        .chunks_exact(3)
                        .map(|ring| [ring[0], ring[1], ring[2]]),
                ),
                (5, order) => {
                    part.triangles
                        .extend(order.windows(3).enumerate().map(|(at, ring)| {
                            if at % 2 == 0 {
                                [ring[0], ring[1], ring[2]]
                            } else {
                                [ring[1], ring[0], ring[2]]
                            }
                        }));
                }
                (_, [first, rim @ ..]) => part
                    .triangles
                    .extend(rim.windows(2).map(|side| [*first, side[0], side[1]])),
                _ => {}
            }
            mesh.append(&part)?;
        }
        Ok(mesh)
    }
}

fn quaternion([x, y, z, w]: [f64; 4]) -> [[f64; 3]; 3] {
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (x * z + y * w),
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - x * w),
        ],
        [
            2.0 * (x * z - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

fn local(node: &Value) -> Result<Transform, CodecError> {
    let rows = if let Some(m) = numbers::<16>(node.get("matrix")) {
        let (columns, _) = m.as_chunks::<4>();
        [0, 1, 2].map(|row| {
            [
                columns[0][row],
                columns[1][row],
                columns[2][row],
                columns[3][row],
            ]
        })
    } else {
        let t = numbers::<3>(node.get("translation")).unwrap_or([0.0; 3]);
        let r = quaternion(numbers::<4>(node.get("rotation")).unwrap_or([0.0, 0.0, 0.0, 1.0]));
        let s = numbers::<3>(node.get("scale")).unwrap_or([1.0; 3]);
        [0, 1, 2].map(|row| [r[row][0] * s[0], r[row][1] * s[1], r[row][2] * s[2], t[row]])
    };
    Transform::affine(rows).ok_or_else(|| malformed("a glTF node placement is not finite"))
}

pub(crate) fn read(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<ReadFile, CodecError> {
    let (dialect, json, binary) = if bytes.starts_with(MAGIC) {
        if word(bytes, 4) != Some(2) {
            return Err(CodecError::NotImplemented(
                "only glTF version 2 is read".to_owned(),
            ));
        }
        let (json, binary) = chunks(bytes)?;
        (GLTF_GLB_2_0, json, binary)
    } else {
        (GLTF_JSON_2_0, bytes, None)
    };
    let root: Value = cadmpeg_core::serde_erase::json::from_slice(json).map_err(|error| {
        CodecError::WrongFormat(format!("the glTF JSON does not parse: {error}"))
    })?;
    let version = root
        .get("asset")
        .and_then(|asset| asset.get("version"))
        .and_then(Value::as_str);
    if !version.is_some_and(|version| version.starts_with('2')) {
        return Err(CodecError::NotImplemented(
            "only glTF version 2 is read".to_owned(),
        ));
    }
    let buffers = root
        .get("buffers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|record| buffer(ctx, record, binary))
        .collect::<Result<Vec<_>, _>>()?;
    let scene = Scene {
        root: &root,
        buffers,
    };
    let mut file = ReadFile::new(dialect);
    if root.get("materials").is_some() {
        file.losses.push(
            MeshLossCode::SourceMaterialOmitted.note("the glTF materials are not transferred"),
        );
    }
    let nodes = root.get("nodes").and_then(Value::as_array);
    let roots: Vec<usize> = match root.get("scenes").and_then(Value::as_array) {
        Some(_) => item(&root, "scenes", index(&root, "scene").unwrap_or(0))?
            .get("nodes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|at| usize::try_from(at.as_u64()?).ok())
            .collect(),
        None => (0..nodes.map_or(0, Vec::len)).collect(),
    };
    let up = Transform::affine([
        [MILLIMETRES, 0.0, 0.0, 0.0],
        [0.0, 0.0, -MILLIMETRES, 0.0],
        [0.0, MILLIMETRES, 0.0, 0.0],
    ])
    .ok_or_else(|| malformed("the glTF unit is not finite"))?;
    let mut pending: Vec<(usize, Transform, usize)> =
        roots.into_iter().rev().map(|at| (at, up, 0)).collect();
    while let Some((at, above, depth)) = pending.pop() {
        if depth > MAX_NESTING {
            return Err(malformed("the glTF nodes nest too deeply"));
        }
        ctx.charge_entities(1, "glTF node")?;
        let node = item(&root, "nodes", at)?;
        let placement = above.compose(local(node)?).map_err(malformed)?;
        if let Some(mesh) = index(node, "mesh") {
            let mut mesh = scene
                .mesh(mesh)?
                .placed(placement)
                .ok_or_else(|| malformed("a glTF placement leaves the finite range"))?;
            if let Some(name) = node
                .get("name")
                .and_then(Value::as_str)
                .and_then(stated_name)
            {
                mesh.name = Some(name);
            }
            file.meshes.push(mesh);
        }
        for child in node
            .get("children")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .rev()
        {
            let child = child.as_u64().and_then(|at| usize::try_from(at).ok());
            pending.push((
                child.ok_or_else(|| malformed("a glTF node names no valid child"))?,
                placement,
                depth
                    .checked_add(1)
                    .ok_or_else(|| malformed("the glTF nodes nest too deeply"))?,
            ));
        }
    }
    Ok(file)
}
