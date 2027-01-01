// SPDX-License-Identifier: Apache-2.0
//! Stanford PLY, ASCII and binary.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::{assemble_f32_le, assemble_f64_le, assemble_u16_le, assemble_u32_le};
use cadmpeg_core::convert::{truncate_f64_to_u32, truncate_f64_to_usize};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::math::Point3;

use crate::dialect::registry_ids::{PLY_ASCII, PLY_BINARY_BIG_ENDIAN, PLY_BINARY_LITTLE_ENDIAN};
use cadmpeg_mesh::{malformed, Mesh, ReadFile};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Ascii,
    Little,
    Big,
}

#[derive(Debug, Clone, Copy)]
enum Scalar {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Scalar {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "char" | "int8" => Self::I8,
            "uchar" | "uint8" => Self::U8,
            "short" | "int16" => Self::I16,
            "ushort" | "uint16" => Self::U16,
            "int" | "int32" => Self::I32,
            "uint" | "uint32" => Self::U32,
            "float" | "float32" => Self::F32,
            "double" | "float64" => Self::F64,
            _ => return None,
        })
    }
}

enum Property {
    Scalar(String, Scalar),
    List(String, Scalar, Scalar),
}

struct Element {
    name: String,
    count: usize,
    properties: Vec<Property>,
}

struct Values<'a> {
    rest: &'a [u8],
    encoding: Encoding,
}

impl Values<'_> {
    fn array<const N: usize>(&mut self) -> Result<[u8; N], CodecError> {
        let (head, rest) = self
            .rest
            .split_first_chunk::<N>()
            .ok_or_else(|| malformed("the PLY data ends inside an element"))?;
        self.rest = rest;
        let mut bytes = *head;
        if self.encoding == Encoding::Big {
            bytes.reverse();
        }
        Ok(bytes)
    }

    fn next(&mut self, scalar: Scalar) -> Result<f64, CodecError> {
        if self.encoding == Encoding::Ascii {
            self.rest = self.rest.trim_ascii_start();
            let end = self
                .rest
                .iter()
                .position(u8::is_ascii_whitespace)
                .unwrap_or(self.rest.len());
            let (word, rest) = self.rest.split_at(end);
            self.rest = rest;
            return std::str::from_utf8(word)
                .ok()
                .and_then(|word| word.parse().ok())
                .ok_or_else(|| malformed("the PLY data holds a value that is no number"));
        }
        Ok(match scalar {
            Scalar::I8 => f64::from(self.array::<1>()?[0].cast_signed()),
            Scalar::U8 => f64::from(self.array::<1>()?[0]),
            Scalar::I16 => f64::from(assemble_u16_le(self.array()?).cast_signed()),
            Scalar::U16 => f64::from(assemble_u16_le(self.array()?)),
            Scalar::I32 => f64::from(assemble_u32_le(self.array()?).cast_signed()),
            Scalar::U32 => f64::from(assemble_u32_le(self.array()?)),
            Scalar::F32 => f64::from(assemble_f32_le(self.array()?)),
            Scalar::F64 => assemble_f64_le(self.array()?),
        })
    }
}

fn header(bytes: &[u8]) -> Result<(Encoding, Vec<Element>, &[u8]), CodecError> {
    let mut encoding = None;
    let mut elements: Vec<Element> = Vec::new();
    let mut rest = bytes;
    loop {
        let end = rest
            .iter()
            .position(|byte| *byte == b'\n')
            .or_else(|| rest.iter().position(|byte| *byte == b'\r'))
            .ok_or_else(|| malformed("the PLY header does not end"))?;
        let (line, after) = rest.split_at(end);
        let line = String::from_utf8_lossy(line).into_owned();
        rest = after.get(1..).unwrap_or_default();
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        match words.as_slice() {
            ["format", name, ..] => {
                encoding = Some(match *name {
                    "ascii" => Encoding::Ascii,
                    "binary_little_endian" => Encoding::Little,
                    "binary_big_endian" => Encoding::Big,
                    other => return Err(malformed(format_args!("unknown PLY format {other}"))),
                });
            }
            ["element", name, count] => elements.push(Element {
                name: (*name).to_owned(),
                count: count.parse().map_err(malformed)?,
                properties: Vec::new(),
            }),
            ["property", stated @ ..] => {
                let scalar = |name: &str| {
                    Scalar::named(name)
                        .ok_or_else(|| malformed(format_args!("unknown PLY type {name}")))
                };
                let property = match stated {
                    ["list", length, item, name] => {
                        Property::List((*name).to_owned(), scalar(length)?, scalar(item)?)
                    }
                    [kind, name] => Property::Scalar((*name).to_owned(), scalar(kind)?),
                    _ => return Err(malformed("a PLY property is incomplete")),
                };
                elements
                    .last_mut()
                    .ok_or_else(|| malformed("a PLY property precedes every element"))?
                    .properties
                    .push(property);
            }
            ["end_header"] => break,
            _ => {}
        }
    }
    Ok((
        encoding.ok_or_else(|| malformed("the PLY header states no format"))?,
        elements,
        rest,
    ))
}

pub(crate) fn read(bytes: &[u8]) -> Result<ReadFile, CodecError> {
    if !bytes.starts_with(b"ply") {
        return Err(CodecError::WrongFormat(
            "the file does not start with a PLY header".to_owned(),
        ));
    }
    let (encoding, elements, rest) = header(bytes)?;
    let mut values = Values { rest, encoding };
    let mut mesh = Mesh::default();
    let mut rings: Vec<Vec<u32>> = Vec::new();
    for element in &elements {
        for _ in 0..element.count {
            let mut position = [f64::NAN; 3];
            for property in &element.properties {
                match property {
                    Property::Scalar(name, scalar) => {
                        let value = values.next(*scalar)?;
                        match name.as_str() {
                            "x" => position[0] = value,
                            "y" => position[1] = value,
                            "z" => position[2] = value,
                            _ => {}
                        }
                    }
                    Property::List(name, length, item) => {
                        let length = truncate_f64_to_usize(values.next(*length)?)
                            .ok_or_else(|| malformed("a PLY list has no valid length"))?;
                        let ring = (0..length)
                            .map(|_| values.next(*item).map(truncate_f64_to_u32))
                            .collect::<Result<Vec<_>, _>>()?;
                        if element.name == "face" && name.starts_with("vert") {
                            rings.push(ring.into_iter().collect::<Option<_>>().ok_or_else(
                                || malformed("a PLY face names a vertex by no valid index"),
                            )?);
                        } else if element.name == "tristrips" {
                            strips(&ring, &mut rings);
                        }
                    }
                }
            }
            if element.name == "vertex" {
                let [x, y, z] = position;
                mesh.push_vertex(Point3::new(x, y, z))?;
            }
            if element.properties.is_empty() {
                break;
            }
        }
    }
    for ring in rings.iter().filter(|ring| ring.len() >= 3) {
        mesh.push_polygon(ring);
    }
    let mut file = ReadFile::new(match encoding {
        Encoding::Ascii => PLY_ASCII,
        Encoding::Little => PLY_BINARY_LITTLE_ENDIAN,
        Encoding::Big => PLY_BINARY_BIG_ENDIAN,
    });
    file.assume_millimetres("PLY");
    file.meshes.push(mesh);
    Ok(file)
}

/// Splits the strips at the entries that name no vertex, which end a strip.
fn strips(stored: &[Option<u32>], rings: &mut Vec<Vec<u32>>) {
    for strip in stored.split(Option::is_none) {
        for (at, window) in strip.windows(3).enumerate() {
            let mut ring: Vec<u32> = window.iter().copied().flatten().collect();
            if at % 2 == 1 {
                ring.swap(0, 1);
            }
            rings.push(ring);
        }
    }
}

pub(crate) fn confidence(bytes: &[u8]) -> Confidence {
    if bytes.starts_with(b"ply\n") || bytes.starts_with(b"ply\r") {
        Confidence::High
    } else {
        Confidence::No
    }
}
