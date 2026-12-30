// SPDX-License-Identifier: Apache-2.0
//! Typed geometry arrays from expanded `SolidPrimdata` sections.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::{psb, scalar};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::FiniteVector;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrimitiveArrayField {
    P1,
    P2,
    Points,
    VertexPositions,
    VertexNormalsAndPositions,
}

impl PrimitiveArrayField {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::P1 => "p1",
            Self::P2 => "p2",
            Self::Points => "pts",
            Self::VertexPositions => "mv_p_xyz",
            Self::VertexNormalsAndPositions => "mv_p_NxNyNzxyz",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrimitiveScalarArray {
    pub(crate) field: PrimitiveArrayField,
    pub(crate) offset: usize,
    pub(crate) values: Vec<FiniteReal>,
}

#[derive(Debug, Clone, PartialEq)]
struct PrimitiveShadedVertex {
    position: FiniteVector<3>,
    normal: FiniteVector<3>,
}
#[derive(Debug, Clone, PartialEq)]
enum PrimitiveVertices {
    Unshaded(Vec<FiniteVector<3>>),
    Shaded(Vec<PrimitiveShadedVertex>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrimitiveTriangleStrip {
    pub(crate) offset: usize,
    vertices: PrimitiveVertices,
    strip_lengths: Vec<u32>,
}
impl PrimitiveTriangleStrip {
    pub(crate) fn new(
        offset: usize,
        positions: Vec<FiniteVector<3>>,
        normals: Option<Vec<FiniteVector<3>>>,
        strip_lengths: Vec<u32>,
    ) -> Option<Self> {
        let total = strip_lengths.iter().try_fold(0usize, |total, length| {
            if *length < 3 {
                return None;
            }
            total.checked_add(usize::try_from(*length).ok()?)
        })?;
        if strip_lengths.is_empty()
            || total != positions.len()
            || normals
                .as_ref()
                .is_some_and(|normals| normals.len() != positions.len())
        {
            return None;
        }
        let vertices = match normals {
            None => PrimitiveVertices::Unshaded(positions),
            Some(normals) => PrimitiveVertices::Shaded(
                positions
                    .into_iter()
                    .zip(normals)
                    .map(|(position, normal)| PrimitiveShadedVertex { position, normal })
                    .collect(),
            ),
        };
        Some(Self {
            offset,
            vertices,
            strip_lengths,
        })
    }
    pub(crate) fn positions(&self) -> impl ExactSizeIterator<Item = &FiniteVector<3>> {
        let count = match &self.vertices {
            PrimitiveVertices::Unshaded(rows) => rows.len(),
            PrimitiveVertices::Shaded(rows) => rows.len(),
        };
        (0..count).map(|index| match &self.vertices {
            PrimitiveVertices::Unshaded(rows) => &rows[index],
            PrimitiveVertices::Shaded(rows) => &rows[index].position,
        })
    }
    pub(crate) fn normals(&self) -> Option<impl ExactSizeIterator<Item = &FiniteVector<3>>> {
        match &self.vertices {
            PrimitiveVertices::Unshaded(_) => None,
            PrimitiveVertices::Shaded(rows) => Some(rows.iter().map(|row| &row.normal)),
        }
    }
    pub(crate) fn strip_lengths(&self) -> &[u32] {
        &self.strip_lengths
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct PrimitiveTriangleStripScan {
    pub(crate) strips: Vec<PrimitiveTriangleStrip>,
    /// The offsets of the records whose complete position representations disagree.
    pub(crate) conflicting: Vec<usize>,
    /// The offsets of the records whose strip lengths or positions do not read.
    pub(crate) unread: Vec<usize>,
}

#[derive(Debug)]
enum TriangleStripError {
    Unread,
    Conflicting,
}

#[derive(Debug, Clone, PartialEq)]
struct TriangleStripGeometry {
    positions: Vec<FiniteVector<3>>,
    normals: Option<Vec<FiniteVector<3>>>,
}

fn triangle_strip_geometry(
    arrays: &[PrimitiveScalarArray],
    vertex_count: u32,
) -> Result<TriangleStripGeometry, TriangleStripError> {
    let vertex_count = usize::try_from(vertex_count).map_err(|_| TriangleStripError::Unread)?;
    let mut positions = None::<Vec<FiniteVector<3>>>;
    let mut normals = None::<Vec<FiniteVector<3>>>;
    for array in arrays {
        let (candidate_positions, candidate_normals) =
            match array.field {
                PrimitiveArrayField::VertexPositions => {
                    if array.values.len()
                        != vertex_count
                            .checked_mul(3)
                            .ok_or(TriangleStripError::Unread)?
                    {
                        continue;
                    }
                    (
                        {
                            let mut points = Vec::new();
                            points.extend(
                                array.values.chunks_exact(3).map(|point| {
                                    FiniteVector::from([point[0], point[1], point[2]])
                                }),
                            );
                            points
                        },
                        None,
                    )
                }
                PrimitiveArrayField::VertexNormalsAndPositions => {
                    if array.values.len()
                        != vertex_count
                            .checked_mul(6)
                            .ok_or(TriangleStripError::Unread)?
                    {
                        continue;
                    }
                    (
                        {
                            let mut points = Vec::new();
                            points.extend(
                                array.values.chunks_exact(6).map(|tuple| {
                                    FiniteVector::from([tuple[3], tuple[4], tuple[5]])
                                }),
                            );
                            points
                        },
                        Some({
                            let mut normals = Vec::new();
                            normals.extend(
                                array.values.chunks_exact(6).map(|tuple| {
                                    FiniteVector::from([tuple[0], tuple[1], tuple[2]])
                                }),
                            );
                            normals
                        }),
                    )
                }
                PrimitiveArrayField::P1 | PrimitiveArrayField::P2 | PrimitiveArrayField::Points => {
                    continue
                }
            };
        if positions
            .as_ref()
            .is_some_and(|selected| *selected != candidate_positions)
        {
            return Err(TriangleStripError::Conflicting);
        }
        positions.get_or_insert(candidate_positions);
        if let Some(candidate_normals) = candidate_normals {
            if normals
                .as_ref()
                .is_some_and(|selected| *selected != candidate_normals)
            {
                return Err(TriangleStripError::Conflicting);
            }
            normals.get_or_insert(candidate_normals);
        }
    }
    Ok(TriangleStripGeometry {
        positions: positions.ok_or(TriangleStripError::Unread)?,
        normals,
    })
}

/// Read one triangle-strip record, or `None` when it declares no strip.
fn triangle_strip(
    record: &[u8],
    offset: usize,
) -> Result<Option<PrimitiveTriangleStrip>, TriangleStripError> {
    const ACCUM: &[u8] = b"\xe0\x01p_accum_set_size\0";
    let strip_lengths = || {
        let opener = cadmpeg_core::bytes::find(record, ACCUM)?.checked_add(ACCUM.len())?;
        (record.get(opener) == Some(&psb::token::ARRAY_OPEN)).then_some(())?;
        let (count, start) = psb::compact_int(record, opener.checked_add(1)?)?;
        let mut cursor = psb::Cursor::at(record, start);
        let mut previous = 0;
        (0..count)
            .map(|_| {
                let end = cursor.take_with(psb::compact_int)?;
                let length = end.checked_sub(previous).filter(|length| *length >= 3)?;
                previous = end;
                Some(length)
            })
            .collect::<Option<Vec<_>>>()
            .map(|lengths| (lengths, previous))
    };
    let (strip_lengths, vertex_count) = strip_lengths().ok_or(TriangleStripError::Unread)?;
    if strip_lengths.is_empty() {
        return Ok(None);
    }
    let geometry = triangle_strip_geometry(&scalar_arrays(record), vertex_count)?;
    PrimitiveTriangleStrip::new(offset, geometry.positions, geometry.normals, strip_lengths)
        .map(Some)
        .ok_or(TriangleStripError::Unread)
}

pub(crate) fn triangle_strips(data: &[u8]) -> PrimitiveTriangleStripScan {
    const RECORD: &[u8] = b"value(prim_tristripsetwithatt)\0";
    let mut scan = PrimitiveTriangleStripScan::default();
    for offset in cadmpeg_core::bytes::find_iter(data, RECORD) {
        let end = offset
            .checked_add(RECORD.len())
            .and_then(|start| cadmpeg_core::bytes::find_from(data, b"\xe0\x00value(", start))
            .unwrap_or(data.len());
        match triangle_strip(&data[offset..end], offset) {
            Ok(strip) => scan.strips.extend(strip),
            Err(TriangleStripError::Unread) => scan.unread.push(offset),
            Err(TriangleStripError::Conflicting) => scan.conflicting.push(offset),
        }
    }
    scan
}

/// Decode model-space scalar arrays from an expanded primitive-data section.
///
/// Primitive coordinates use a float32 lane distinct from the float64 lanes
/// in analytic geometry records. `00` is zero, `00 28 00` is a three-slot
/// positive-Y unit vector, and signed four-byte values replace the IEEE-754
/// high byte with a compact exponent byte. Only complete arrays whose declared
/// count is satisfied are returned.
pub(crate) fn scalar_arrays(data: &[u8]) -> Vec<PrimitiveScalarArray> {
    const FIELDS: [PrimitiveArrayField; 5] = [
        PrimitiveArrayField::P1,
        PrimitiveArrayField::P2,
        PrimitiveArrayField::Points,
        PrimitiveArrayField::VertexPositions,
        PrimitiveArrayField::VertexNormalsAndPositions,
    ];
    let mut arrays = Vec::new();
    for field in FIELDS {
        let name = field.as_str().as_bytes();
        let Some(marker_len) = name.len().checked_add(3) else {
            continue;
        };
        let Some(name_end) = 2_usize.checked_add(name.len()) else {
            continue;
        };
        let Some(last) = marker_len.checked_sub(1) else {
            continue;
        };
        let mut marker = [0u8; 40];
        let Some(marker_slice) = marker.get_mut(..marker_len) else {
            continue;
        };
        let Some(name_dst) = marker_slice.get_mut(2..name_end) else {
            continue;
        };
        name_dst.copy_from_slice(name);
        marker_slice[0] = psb::token::NAMED_RECORD;
        marker_slice[1] = 0x06;
        let Some(last_dst) = marker_slice.get_mut(last) else {
            continue;
        };
        *last_dst = 0;
        for offset in cadmpeg_core::bytes::find_iter(data, marker_slice) {
            let Some(opener) = offset.checked_add(marker_len) else {
                continue;
            };
            if data.get(opener) != Some(&psb::token::ARRAY_OPEN) {
                continue;
            }
            let Some((count, start)) = opener
                .checked_add(1)
                .and_then(|at| psb::compact_int(data, at))
            else {
                continue;
            };
            let Some(remaining) = data.len().checked_sub(start) else {
                continue;
            };
            let Some(capacity) = cadmpeg_core::decode::bounded_len(u64::from(count), 1, remaining)
            else {
                continue;
            };
            let mut values = Vec::new();
            let mut cursor = psb::Cursor::at(data, start);
            while values.len() < capacity {
                if capacity
                    .checked_sub(values.len())
                    .is_some_and(|left| left >= 3)
                    && cursor.take_slice_if(&[0x00, 0x28, 0x00])
                {
                    values.extend([FiniteReal::ZERO, FiniteReal::ONE, FiniteReal::ZERO]);
                    continue;
                }
                let Some(value) = cursor.take_with(primitive_scalar) else {
                    break;
                };
                let Some(value) = FiniteReal::new(value) else {
                    break;
                };
                values.push(value);
            }
            if values.len() == capacity {
                arrays.push(PrimitiveScalarArray {
                    field,
                    offset,
                    values,
                });
            }
        }
    }
    arrays.sort_by_key(|left| left.offset);
    arrays
}

fn primitive_scalar(data: &[u8], offset: usize) -> Option<(f64, usize)> {
    match data.get(offset..)? {
        [0x00, ..] => Some((0.0, offset.checked_add(1)?)),
        [head @ (0x36..=0x3d | 0x46..=0x4d), b1, b2, b3, ..] => {
            let ieee_high = if *head >= 0x46 {
                head.checked_sub(7)?
            } else {
                head.checked_add(0x89)?
            };
            // Compact exponent byte is remapped into the IEEE high byte; the
            // four-byte argument is assembled, not a contiguous in-order window.
            let value = f64::from(scalar::be_f32([ieee_high, *b1, *b2, *b3]));
            Some((value, offset.checked_add(4)?))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        scalar_arrays, triangle_strip_geometry, triangle_strips, PrimitiveArrayField,
        PrimitiveScalarArray, TriangleStripError, TriangleStripGeometry,
    };
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::scalar::FiniteVector;

    fn finite_values(values: Vec<f64>) -> Vec<FiniteReal> {
        values
            .into_iter()
            .map(|value| FiniteReal::new(value).expect("finite test scalar"))
            .collect()
    }

    fn finite_points(points: Vec<[f64; 3]>) -> Vec<FiniteVector<3>> {
        points
            .into_iter()
            .map(|point| FiniteVector::new(point).expect("finite test point"))
            .collect()
    }

    fn named(name: &str, values: &[u8], count: u8) -> Vec<u8> {
        let mut bytes = vec![0xe0, 0x06];
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(&[0, 0xf8, count]);
        bytes.extend_from_slice(values);
        bytes
    }

    #[test]
    fn decodes_interleaved_triangle_strip_positions_and_normals() {
        let mut bytes =
            b"value(prim_tristripsetwithatt)\0\xe0\x01p_accum_set_size\0\xf8\x01\x03".to_vec();
        let tuple = [
            0x00, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x28, 0x00, 0x46, 0x80, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x28, 0x00, 0x00, 0x46, 0x80, 0x00, 0x00, 0x00,
        ];
        bytes.extend(named("mv_p_NxNyNzxyz", &tuple, 18));

        let scan = triangle_strips(&bytes);
        assert!(scan.conflicting.is_empty());
        let strips = scan.strips;
        assert_eq!(strips.len(), 1);
        assert_eq!(
            strips[0]
                .positions()
                .map(|position| position.get())
                .collect::<Vec<_>>(),
            [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        );
        assert_eq!(
            strips[0]
                .normals()
                .map(|normals| normals.copied().collect::<Vec<_>>()),
            Some(finite_points(vec![[0.0, 1.0, 0.0]; 3]))
        );
        assert_eq!(strips[0].strip_lengths, [3]);
    }

    #[test]
    fn agreeing_triangle_strip_representations_select_normals_independent_of_order() {
        let xyz = PrimitiveScalarArray {
            field: PrimitiveArrayField::VertexPositions,
            offset: 10,
            values: finite_values(vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
        };
        let normal_xyz = PrimitiveScalarArray {
            field: PrimitiveArrayField::VertexNormalsAndPositions,
            offset: 20,
            values: finite_values(vec![
                0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0,
                1.0, 0.0,
            ]),
        };

        let expected = TriangleStripGeometry {
            positions: finite_points(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
            normals: Some(finite_points(vec![[0.0, 0.0, 1.0]; 3])),
        };
        assert_eq!(
            triangle_strip_geometry(&[xyz.clone(), normal_xyz.clone()], 3)
                .expect("the primitive fixture decodes"),
            expected.clone()
        );
        assert_eq!(
            triangle_strip_geometry(&[normal_xyz, xyz], 3).expect("the primitive fixture decodes"),
            expected
        );
    }

    #[test]
    fn conflicting_triangle_strip_representations_are_withheld() {
        let xyz = PrimitiveScalarArray {
            field: PrimitiveArrayField::VertexPositions,
            offset: 10,
            values: finite_values(vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
        };
        let conflicting_xyz = PrimitiveScalarArray {
            field: PrimitiveArrayField::VertexNormalsAndPositions,
            offset: 20,
            values: finite_values(vec![
                0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0,
                1.0, 0.0,
            ]),
        };

        assert!(matches!(
            triangle_strip_geometry(&[xyz, conflicting_xyz], 3),
            Err(TriangleStripError::Conflicting)
        ));

        let mut bytes =
            b"value(prim_tristripsetwithatt)\0\xe0\x01p_accum_set_size\0\xf8\x01\x03".to_vec();
        bytes.extend(named(
            "mv_p_xyz",
            &[
                0x00, 0x00, 0x00, 0x46, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46, 0x80, 0x00, 0x00,
                0x00,
            ],
            9,
        ));
        bytes.extend(named(
            "mv_p_NxNyNzxyz",
            &[
                0x00, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x28, 0x00, 0x47, 0x00, 0x00, 0x00, 0x00,
                0x00, // normal, position x = 2
                0x00, 0x28, 0x00, 0x00, 0x46, 0x80, 0x00, 0x00, 0x00,
            ],
            18,
        ));
        let arrays = scalar_arrays(&bytes);
        assert_eq!(
            arrays
                .iter()
                .map(|array| array.field.as_str())
                .collect::<Vec<_>>(),
            ["mv_p_xyz", "mv_p_NxNyNzxyz"]
        );
        assert!(matches!(
            triangle_strip_geometry(&arrays, 3),
            Err(TriangleStripError::Conflicting)
        ));
        let scan = triangle_strips(&bytes);
        assert!(scan.strips.is_empty());
        assert_eq!(scan.conflicting, [0]);
    }

    #[test]
    fn a_triangle_strip_record_that_does_not_read_is_named() {
        const HEAD: &[u8] = b"value(prim_tristripsetwithatt)\0\xe0\x01p_accum_set_size\0";
        // No positions, a strip of two vertices, and a control byte in place of a count.
        for accum in [&b"\xf8\x01\x03"[..], b"\xf8\x01\x02", b"\xf8\x01\xe2"] {
            let scan = triangle_strips(&[HEAD, accum].concat());
            assert!(scan.strips.is_empty());
            assert_eq!(scan.unread, [0]);
        }
        let empty = triangle_strips(&[HEAD, b"\xf8\x00"].concat());
        assert!(empty.strips.is_empty() && empty.unread.is_empty());
    }

    #[test]
    fn checked_primitive_strips_reject_invalid_lanes_and_spans() {
        {
            let positions = || finite_points(vec![[0.0; 3]; 3]);
            for spans in [vec![], vec![2], vec![4], vec![3, 3]] {
                assert!(super::PrimitiveTriangleStrip::new(0, positions(), None, spans).is_none());
            }
            assert!(super::PrimitiveTriangleStrip::new(
                0,
                positions(),
                Some(finite_points(vec![[0.0; 3]; 2])),
                vec![3]
            )
            .is_none());
            let shaded = super::PrimitiveTriangleStrip::new(
                0,
                positions(),
                Some(finite_points(vec![[0.0, 1.0, 0.0]; 3])),
                vec![3],
            )
            .expect("service");
            assert_eq!(shaded.positions().len(), 3);
            assert_eq!(shaded.normals().expect("shaded").len(), 3);
        };
    }
}
