// SPDX-License-Identifier: Apache-2.0
//! Stanford PLY, ASCII and binary.

use cadmpeg_core::convert::{f64_from_i64, truncate_f64_to_u32, truncate_f64_to_usize};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;

use super::{malformed, ReadFile};
use crate::dialect::ply_ids::{PLY_ASCII, PLY_BINARY_BIG_ENDIAN, PLY_BINARY_LITTLE_ENDIAN};
use crate::mesh::Mesh;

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
            Scalar::I8 => f64::from(i8::from_le_bytes(self.array()?)),
            Scalar::U8 => f64::from(u8::from_le_bytes(self.array()?)),
            Scalar::I16 => f64::from(i16::from_le_bytes(self.array()?)),
            Scalar::U16 => f64::from(u16::from_le_bytes(self.array()?)),
            Scalar::I32 => f64::from(i32::from_le_bytes(self.array()?)),
            Scalar::U32 => {
                f64_from_i64(i64::from(u32::from_le_bytes(self.array()?))).unwrap_or(f64::NAN)
            }
            Scalar::F32 => f64::from(f32::from_le_bytes(self.array()?)),
            Scalar::F64 => f64::from_le_bytes(self.array()?),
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
        let line = String::from_utf8_lossy(&rest[..end]).into_owned();
        rest = &rest[end + 1..];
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

pub(super) fn read(bytes: &[u8]) -> Result<ReadFile, CodecError> {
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
                            .map(|_| {
                                values
                                    .next(*item)
                                    .map(|value| truncate_f64_to_u32(value).unwrap_or(u32::MAX))
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        if element.name == "face" && name.starts_with("vert") {
                            rings.push(ring);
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

fn strips(stored: &[u32], rings: &mut Vec<Vec<u32>>) {
    for strip in stored.split(|index| *index == u32::MAX) {
        for (at, window) in strip.windows(3).enumerate() {
            let mut ring = window.to_vec();
            if at % 2 == 1 {
                ring.swap(0, 1);
            }
            rings.push(ring);
        }
    }
}
