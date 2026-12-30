// SPDX-License-Identifier: Apache-2.0
//! Parser for ISO 14739-1 `FileStructureTessellation` (entity type `305`):
//! `PRC_TYPE_TESS_3D` (`172`), `PRC_TYPE_TESS_Face` (`176`), and
//! `PRC_TYPE_TESS_3DWire` (`173`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;

use crate::bitstream::BitReader;

/// Entity type identifier for `PRC_TYPE_ASM_FileStructureTessellation`.
pub(crate) const PRC_TYPE_ASM_FILE_STRUCTURE_TESSELLATION: u32 = 305;
/// Entity type identifier for `PRC_TYPE_TESS_3D`.
pub(crate) const PRC_TYPE_TESS_3D: u32 = 172;
/// Entity type identifier for `PRC_TYPE_TESS_3DWire`.
pub(crate) const PRC_TYPE_TESS_3D_WIRE: u32 = 173;
/// Entity type identifier for `PRC_TYPE_TESS_Face`.
pub(crate) const PRC_TYPE_TESS_FACE: u32 = 176;

/// Maximum tessellation records decoded from one tessellation section.
// resource-cap: MAX_TESS_ENTRIES = 2
const MAX_TESS_ENTRIES: usize = 65_536;

/// Maximum vertex coordinates decoded inside one tessellation mesh.
// resource-cap: MAX_TESS_COORDS = 2
const MAX_TESS_COORDS: usize = 1_048_576;

/// Maximum face groups decoded inside one `PRC_TYPE_TESS_3D`.
// resource-cap: MAX_TESS_FACES = 2
const MAX_TESS_FACES: usize = 65_536;

/// Maximum primitive elements (triangles, strips, fans, or polylines) in one group.
// resource-cap: MAX_TESS_PRIMITIVES = 2
const MAX_TESS_PRIMITIVES: usize = 1_048_576;

/// Face primitive encoding modes within `PRC_TYPE_TESS_Face`.
const FACE_MODE_TRIANGLES: u32 = 0;
const FACE_MODE_STRIPS: u32 = 1;
const FACE_MODE_FANS: u32 = 2;

/// Parsed ISO 14739-1 `FileStructureTessellation` (`305`) section.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct PrcTessellationSection {
    pub(crate) entries: Vec<PrcTessellationEntry>,
    pub(crate) unsupported_variant_count: usize,
}

/// One decoded entry in `FileStructureTessellation`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PrcTessellationEntry {
    Mesh(PrcTess3d),
    Wire(PrcTess3dWire),
}

/// Parsed `PRC_TYPE_TESS_3D` (`172`) triangulated surface mesh.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcTess3d {
    pub(crate) name: Option<String>,
    pub(crate) chordal_deflection: Option<f64>,
    pub(crate) coordinates: Vec<[f64; 3]>,
    pub(crate) normals: Vec<[f64; 3]>,
    pub(crate) faces: Vec<PrcTessFace>,
}

/// Parsed `PRC_TYPE_TESS_Face` (`176`) triangle group inside `PRC_TYPE_TESS_3D`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcTessFace {
    pub(crate) style_index: Option<u32>,
    pub(crate) primitive: PrcFacePrimitive,
}

/// Primitive layout of one `PRC_TYPE_TESS_Face`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PrcFacePrimitive {
    Triangles {
        indices: Vec<[u32; 3]>,
        normal_indices: Option<Vec<[u32; 3]>>,
    },
    Strips {
        strips: Vec<Vec<u32>>,
        normal_strips: Option<Vec<Vec<u32>>>,
    },
    Fans {
        fans: Vec<Vec<u32>>,
        normal_fans: Option<Vec<Vec<u32>>>,
    },
}

/// Parsed `PRC_TYPE_TESS_3DWire` (`173`) wireframe polyline set.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcTess3dWire {
    pub(crate) polylines: Vec<Vec<[f64; 3]>>,
}

/// Parses an inflated `FileStructureTessellation` bitstream (ISO 14739-1 `305`).
pub(crate) fn parse_tessellation_section(
    bytes: &[u8],
) -> Result<PrcTessellationSection, CodecError> {
    let mut reader = BitReader::new(bytes);
    let entity_type = reader.read_u32()?;
    if entity_type != PRC_TYPE_ASM_FILE_STRUCTURE_TESSELLATION {
        return Err(CodecError::Malformed(format!(
            "PRC FileStructureTessellation starts with entity type {entity_type}, expected {PRC_TYPE_ASM_FILE_STRUCTURE_TESSELLATION}"
        )));
    }

    if reader.is_only_zero_padding() {
        return Ok(PrcTessellationSection::default());
    }

    let mut section = PrcTessellationSection::default();
    let entry_count = bounded_count(reader.read_u32()?, MAX_TESS_ENTRIES, "tessellations")?;
    for _ in 0..entry_count {
        let tag = reader.read_u32()?;
        match tag {
            PRC_TYPE_TESS_3D => match read_tess_3d(&mut reader)? {
                Some(mesh) => section.entries.push(PrcTessellationEntry::Mesh(mesh)),
                None => {
                    section.unsupported_variant_count = section
                        .unsupported_variant_count
                        .checked_add(1)
                        .ok_or_else(|| {
                            CodecError::malformed("PRC unsupported tessellation count overflow")
                        })?;
                    break;
                }
            },
            PRC_TYPE_TESS_3D_WIRE => {
                section
                    .entries
                    .push(PrcTessellationEntry::Wire(read_tess_3d_wire(&mut reader)?));
            }
            _ => {
                section.unsupported_variant_count = section
                    .unsupported_variant_count
                    .checked_add(1)
                    .ok_or_else(|| {
                        CodecError::malformed("PRC unsupported tessellation count overflow")
                    })?;
                break;
            }
        }
    }

    Ok(section)
}

fn read_tess_3d(reader: &mut BitReader<'_>) -> Result<Option<PrcTess3d>, CodecError> {
    let name = reader.read_optional_string()?;
    let chordal_deflection = if reader.read_bit()? {
        let d = reader.read_double()?;
        if !d.is_finite() || d < 0.0 {
            return Err(CodecError::Malformed(format!(
                "PRC tessellation chordal deflection {d} must be finite and non-negative"
            )));
        }
        Some(d)
    } else {
        None
    };

    let coord_count = bounded_count(reader.read_u32()?, MAX_TESS_COORDS, "tess coordinates")?;
    let mut coordinates = Vec::with_capacity(coord_count);
    for _ in 0..coord_count {
        coordinates.push(reader.read_vec3()?);
    }

    let normal_count = bounded_count(reader.read_u32()?, MAX_TESS_COORDS, "tess normals")?;
    let mut normals = Vec::with_capacity(normal_count);
    for _ in 0..normal_count {
        normals.push(reader.read_vec3()?);
    }

    let face_count = bounded_count(reader.read_u32()?, MAX_TESS_FACES, "tess faces")?;
    let mut faces = Vec::with_capacity(face_count);
    for _ in 0..face_count {
        let face_tag = reader.read_u32()?;
        if face_tag != PRC_TYPE_TESS_FACE {
            return Ok(None);
        }
        let style_index = reader.read_optional_u32()?;
        let mode = reader.read_u32()?;
        let primitive = match mode {
            FACE_MODE_TRIANGLES => {
                let tri_count =
                    bounded_count(reader.read_u32()?, MAX_TESS_PRIMITIVES, "triangles")?;
                let has_normals = reader.read_bit()?;
                let mut indices = Vec::with_capacity(tri_count);
                let mut normal_indices = has_normals.then(|| Vec::with_capacity(tri_count));
                for _ in 0..tri_count {
                    let a = reader.read_u32()?;
                    let b = reader.read_u32()?;
                    let c = reader.read_u32()?;
                    indices.push([a, b, c]);
                    if let Some(norms) = &mut normal_indices {
                        norms.push([reader.read_u32()?, reader.read_u32()?, reader.read_u32()?]);
                    }
                }
                PrcFacePrimitive::Triangles {
                    indices,
                    normal_indices,
                }
            }
            FACE_MODE_STRIPS => {
                let (strips, normal_strips) = read_index_runs(reader, "triangle strips")?;
                PrcFacePrimitive::Strips {
                    strips,
                    normal_strips,
                }
            }
            FACE_MODE_FANS => {
                let (fans, normal_fans) = read_index_runs(reader, "triangle fans")?;
                PrcFacePrimitive::Fans { fans, normal_fans }
            }
            _ => return Ok(None),
        };
        faces.push(PrcTessFace {
            style_index,
            primitive,
        });
    }

    Ok(Some(PrcTess3d {
        name,
        chordal_deflection,
        coordinates,
        normals,
        faces,
    }))
}

type IndexRunPair = (Vec<Vec<u32>>, Option<Vec<Vec<u32>>>);

fn read_index_runs(reader: &mut BitReader<'_>, label: &str) -> Result<IndexRunPair, CodecError> {
    let run_count = bounded_count(reader.read_u32()?, MAX_TESS_PRIMITIVES, label)?;
    let has_normals = reader.read_bit()?;
    let mut runs = Vec::with_capacity(run_count);
    let mut normal_runs = has_normals.then(|| Vec::with_capacity(run_count));
    for _ in 0..run_count {
        let len = bounded_count(reader.read_u32()?, MAX_TESS_COORDS, label)?;
        if len < 3 {
            return Err(CodecError::Malformed(format!(
                "PRC {label} run length {len} must be at least 3"
            )));
        }
        let mut run = Vec::with_capacity(len);
        let mut norm_run = has_normals.then(|| Vec::with_capacity(len));
        for _ in 0..len {
            run.push(reader.read_u32()?);
            if let Some(nr) = &mut norm_run {
                nr.push(reader.read_u32()?);
            }
        }
        runs.push(run);
        if let (Some(all_norms), Some(nr)) = (&mut normal_runs, norm_run) {
            all_norms.push(nr);
        }
    }
    Ok((runs, normal_runs))
}

fn read_tess_3d_wire(reader: &mut BitReader<'_>) -> Result<PrcTess3dWire, CodecError> {
    let _name = reader.read_optional_string()?;
    let poly_count = bounded_count(reader.read_u32()?, MAX_TESS_PRIMITIVES, "wire polylines")?;
    let mut polylines = Vec::with_capacity(poly_count);
    for _ in 0..poly_count {
        let point_count = bounded_count(reader.read_u32()?, MAX_TESS_COORDS, "wire points")?;
        let mut pts = Vec::with_capacity(point_count);
        for _ in 0..point_count {
            pts.push(reader.read_vec3()?);
        }
        polylines.push(pts);
    }
    Ok(PrcTess3dWire { polylines })
}

fn bounded_count(raw: u32, limit: usize, label: &str) -> Result<usize, CodecError> {
    let count = usize::try_from(raw)
        .map_err(|_| CodecError::Malformed(format!("PRC {label} count overflows usize")))?;
    if count > limit {
        return Err(CodecError::Malformed(format!(
            "PRC declares {count} {label}, exceeding {limit}"
        )));
    }
    Ok(count)
}
