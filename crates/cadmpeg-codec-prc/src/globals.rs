// SPDX-License-Identifier: Apache-2.0
//! Parser for ISO 14739-1 `FileStructureGlobals` (entity type `303`):
//! referenced file structures, tessellation parameters, unit scale, RGB color
//! table, materials (`14`), styles (`15`), and 3D coordinate transformations
//! (`204`, `205`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;

use crate::bitstream::BitReader;

/// Entity type identifier for `PRC_TYPE_ASM_FileStructureGlobals`.
pub(crate) const PRC_TYPE_ASM_FILE_STRUCTURE_GLOBALS: u32 = 303;
/// Entity type identifier for `PRC_TYPE_GRAPH_Material`.
pub(crate) const PRC_TYPE_GRAPH_MATERIAL: u32 = 14;
/// Entity type identifier for `PRC_TYPE_GRAPH_Style`.
pub(crate) const PRC_TYPE_GRAPH_STYLE: u32 = 15;
/// Entity type identifier for `PRC_TYPE_MISC_CartesianTransformation3d`.
pub(crate) const PRC_TYPE_MISC_CARTESIAN_TRANSFORMATION_3D: u32 = 204;
/// Entity type identifier for `PRC_TYPE_MISC_GeneralTransformation3d`.
pub(crate) const PRC_TYPE_MISC_GENERAL_TRANSFORMATION_3D: u32 = 205;

/// Maximum referenced file structures declared in one globals section.
// resource-cap: MAX_GLOBALS_REFS = 2
const MAX_GLOBALS_REFS: usize = 4_096;

/// Maximum RGB color entries declared in one globals section.
// resource-cap: MAX_GLOBALS_COLORS = 2
const MAX_GLOBALS_COLORS: usize = 65_536;

/// Maximum material entries declared in one globals section.
// resource-cap: MAX_GLOBALS_MATERIALS = 2
const MAX_GLOBALS_MATERIALS: usize = 16_384;

/// Maximum style entries declared in one globals section.
// resource-cap: MAX_GLOBALS_STYLES = 2
const MAX_GLOBALS_STYLES: usize = 65_536;

/// Maximum coordinate transformations declared in one globals section.
// resource-cap: MAX_GLOBALS_TRANSFORMS = 2
const MAX_GLOBALS_TRANSFORMS: usize = 65_536;

/// Parsed ISO 14739-1 `PRC_TYPE_GRAPH_Material` (`14`) record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcMaterial {
    pub(crate) name: Option<String>,
    pub(crate) ambient: [f64; 3],
    pub(crate) diffuse: [f64; 3],
    pub(crate) emissive: [f64; 3],
    pub(crate) specular: [f64; 3],
    pub(crate) shininess: f64,
    /// ISO 14739-1 transparency in `[0.0, 1.0]` (`0.0` = opaque, `1.0` = invisible).
    pub(crate) transparency: f64,
}

/// Parsed ISO 14739-1 `PRC_TYPE_GRAPH_Style` (`15`) record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcStyle {
    pub(crate) is_material: bool,
    pub(crate) color_index: Option<u32>,
    pub(crate) material_index: Option<u32>,
    pub(crate) line_width: Option<f64>,
    pub(crate) transparency: Option<f64>,
}

/// Parsed ISO 14739-1 3D transformation (`204` or `205`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PrcTransform3d {
    /// Rigid + optional scale transform (`PRC_TYPE_MISC_CartesianTransformation3d`).
    Cartesian {
        origin: [f64; 3],
        x_axis: [f64; 3],
        y_axis: [f64; 3],
        scale: [f64; 3],
    },
    /// General row-major 3x4 affine transform (`PRC_TYPE_MISC_GeneralTransformation3d`).
    General { rows: [[f64; 4]; 3] },
}

impl PrcTransform3d {
    /// Reads one tagged transform (`204` or `205`) from `reader`.
    pub(crate) fn read(reader: &mut BitReader<'_>) -> Result<Self, CodecError> {
        let entity_type = reader.read_u32()?;
        match entity_type {
            PRC_TYPE_MISC_CARTESIAN_TRANSFORMATION_3D => {
                let _behaviour = reader.read_u32()?;
                let origin = reader.read_vec3()?;
                let x_axis = reader.read_vec3()?;
                let y_axis = reader.read_vec3()?;
                let scale = reader.read_vec3()?;
                Ok(Self::Cartesian {
                    origin,
                    x_axis,
                    y_axis,
                    scale,
                })
            }
            PRC_TYPE_MISC_GENERAL_TRANSFORMATION_3D => {
                let mut rows = [[0.0_f64; 4]; 3];
                for row in &mut rows {
                    for cell in row.iter_mut() {
                        *cell = reader.read_double()?;
                    }
                }
                Ok(Self::General { rows })
            }
            other => Err(CodecError::Malformed(format!(
                "unsupported PRC transform entity type {other}"
            ))),
        }
    }

    /// Converts this PRC transform into a neutral `cadmpeg-ir` [`Transform`]
    /// with its translation column scaled by `mm_per_unit`.
    pub(crate) fn to_cadir_transform(&self, mm_per_unit: f64) -> Result<Transform, CodecError> {
        if !mm_per_unit.is_finite() || mm_per_unit <= 0.0 {
            return Err(CodecError::Malformed(format!(
                "invalid PRC unit scale {mm_per_unit}"
            )));
        }
        let rows = match self {
            Self::Cartesian {
                origin,
                x_axis,
                y_axis,
                scale,
                ..
            } => {
                let z_axis = cross(*x_axis, *y_axis);
                [
                    [
                        x_axis[0] * scale[0],
                        y_axis[0] * scale[1],
                        z_axis[0] * scale[2],
                        origin[0] * mm_per_unit,
                    ],
                    [
                        x_axis[1] * scale[0],
                        y_axis[1] * scale[1],
                        z_axis[1] * scale[2],
                        origin[1] * mm_per_unit,
                    ],
                    [
                        x_axis[2] * scale[0],
                        y_axis[2] * scale[1],
                        z_axis[2] * scale[2],
                        origin[2] * mm_per_unit,
                    ],
                ]
            }
            Self::General { rows } => [
                [rows[0][0], rows[0][1], rows[0][2], rows[0][3] * mm_per_unit],
                [rows[1][0], rows[1][1], rows[1][2], rows[1][3] * mm_per_unit],
                [rows[2][0], rows[2][1], rows[2][2], rows[2][3] * mm_per_unit],
            ],
        };
        Transform::affine(rows).ok_or_else(|| {
            CodecError::Malformed("PRC transform contains non-finite coefficients".into())
        })
    }
}

/// Parsed ISO 14739-1 `FileStructureGlobals` (`303`) section.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct PrcGlobals {
    pub(crate) schema_entry_count: u32,
    pub(crate) referenced_file_structures: Vec<[u32; 4]>,
    pub(crate) tessellation_chord_height_ratio: Option<f64>,
    pub(crate) tessellation_angle_degree: Option<f64>,
    pub(crate) unit_from_cad_file: Option<bool>,
    pub(crate) unit_mm: Option<f64>,
    pub(crate) colors: Vec<[f64; 3]>,
    pub(crate) materials: Vec<PrcMaterial>,
    pub(crate) styles: Vec<PrcStyle>,
    pub(crate) transforms: Vec<PrcTransform3d>,
}

impl PrcGlobals {
    /// Resolves `style_index` into a display [`Color`] (combining style or
    /// material transparency into alpha) when present and valid.
    pub(crate) fn resolve_style_color(&self, style_index: u32) -> Option<Color> {
        let idx = usize::try_from(style_index).ok()?;
        let style = self.styles.get(idx)?;
        let style_opacity = style.transparency.map(|t| (1.0 - t).clamp(0.0, 1.0));
        if style.is_material {
            let mat_idx = usize::try_from(style.material_index?).ok()?;
            let mat = self.materials.get(mat_idx)?;
            let alpha = style_opacity.unwrap_or_else(|| (1.0 - mat.transparency).clamp(0.0, 1.0));
            Color::new(mat.diffuse[0], mat.diffuse[1], mat.diffuse[2], alpha)
        } else {
            let col_idx = usize::try_from(style.color_index?).ok()?;
            let rgb = self.colors.get(col_idx)?;
            Color::new(rgb[0], rgb[1], rgb[2], style_opacity.unwrap_or(1.0))
        }
    }
}

/// Parses an inflated `FileStructureGlobals` bitstream (ISO 14739-1 `303`).
pub(crate) fn parse_globals(bytes: &[u8]) -> Result<PrcGlobals, CodecError> {
    let mut reader = BitReader::new(bytes);
    let schema_entry_count = reader.read_u32()?;
    if schema_entry_count > 0 {
        reader.skip_schema_entries(schema_entry_count)?;
    }

    let entity_type = reader.read_u32()?;
    if entity_type != PRC_TYPE_ASM_FILE_STRUCTURE_GLOBALS {
        return Err(CodecError::Malformed(format!(
            "PRC FileStructureGlobals starts with entity type {entity_type}, expected {PRC_TYPE_ASM_FILE_STRUCTURE_GLOBALS}"
        )));
    }

    if reader.is_only_zero_padding() {
        return Ok(PrcGlobals {
            schema_entry_count,
            ..PrcGlobals::default()
        });
    }

    let ref_count = bounded_count(
        reader.read_u32()?,
        MAX_GLOBALS_REFS,
        "referenced structures",
    )?;
    let mut referenced_file_structures = Vec::with_capacity(ref_count);
    for _ in 0..ref_count {
        referenced_file_structures.push(reader.read_uuid()?);
    }

    let (tessellation_chord_height_ratio, tessellation_angle_degree) = if reader.read_bit()? {
        (Some(reader.read_double()?), Some(reader.read_double()?))
    } else {
        (None, None)
    };

    let (unit_from_cad_file, unit_mm) = if reader.read_bit()? {
        let from_cad = reader.read_bit()?;
        let unit = reader.read_double()?;
        if !unit.is_finite() || unit <= 0.0 {
            return Err(CodecError::Malformed(format!(
                "PRC FileStructureGlobals unit scale {unit} must be finite and positive"
            )));
        }
        (Some(from_cad), Some(unit))
    } else {
        (None, None)
    };

    let color_count = bounded_count(reader.read_u32()?, MAX_GLOBALS_COLORS, "colors")?;
    let mut colors = Vec::with_capacity(color_count);
    for _ in 0..color_count {
        colors.push(reader.read_rgb()?);
    }

    let material_count = bounded_count(reader.read_u32()?, MAX_GLOBALS_MATERIALS, "materials")?;
    let mut materials = Vec::with_capacity(material_count);
    for _ in 0..material_count {
        let mat_type = reader.read_u32()?;
        if mat_type != PRC_TYPE_GRAPH_MATERIAL {
            return Err(CodecError::Malformed(format!(
                "unexpected PRC material entity type {mat_type}, expected {PRC_TYPE_GRAPH_MATERIAL}"
            )));
        }
        let name = reader.read_optional_string()?;
        let ambient = reader.read_rgb()?;
        let diffuse = reader.read_rgb()?;
        let emissive = reader.read_rgb()?;
        let specular = reader.read_rgb()?;
        let shininess = reader.read_double()?;
        let transparency = reader.read_double()?;
        if !shininess.is_finite() || shininess < 0.0 {
            return Err(CodecError::Malformed(format!(
                "PRC material shininess {shininess} must be finite and non-negative"
            )));
        }
        if !transparency.is_finite() || !(0.0..=1.0).contains(&transparency) {
            return Err(CodecError::Malformed(format!(
                "PRC material transparency {transparency} outside [0.0, 1.0]"
            )));
        }
        materials.push(PrcMaterial {
            name,
            ambient,
            diffuse,
            emissive,
            specular,
            shininess,
            transparency,
        });
    }

    let style_count = bounded_count(reader.read_u32()?, MAX_GLOBALS_STYLES, "styles")?;
    let mut styles = Vec::with_capacity(style_count);
    for _ in 0..style_count {
        let style_type = reader.read_u32()?;
        if style_type != PRC_TYPE_GRAPH_STYLE {
            return Err(CodecError::Malformed(format!(
                "unexpected PRC style entity type {style_type}, expected {PRC_TYPE_GRAPH_STYLE}"
            )));
        }
        let is_material = reader.read_bit()?;
        let index = reader.read_u32()?;
        let (color_index, material_index) = if is_material {
            (None, Some(index))
        } else {
            (Some(index), None)
        };
        let line_width = if reader.read_bit()? {
            let w = reader.read_double()?;
            if !w.is_finite() || w < 0.0 {
                return Err(CodecError::Malformed(format!(
                    "PRC style line width {w} must be finite and non-negative"
                )));
            }
            Some(w)
        } else {
            None
        };
        let transparency = if reader.read_bit()? {
            let t = reader.read_double()?;
            if !t.is_finite() || !(0.0..=1.0).contains(&t) {
                return Err(CodecError::Malformed(format!(
                    "PRC style transparency {t} outside [0.0, 1.0]"
                )));
            }
            Some(t)
        } else {
            None
        };
        styles.push(PrcStyle {
            is_material,
            color_index,
            material_index,
            line_width,
            transparency,
        });
    }

    let transform_count = if reader.is_only_zero_padding() {
        0
    } else {
        bounded_count(reader.read_u32()?, MAX_GLOBALS_TRANSFORMS, "transforms")?
    };
    let mut transforms = Vec::with_capacity(transform_count);
    for _ in 0..transform_count {
        transforms.push(PrcTransform3d::read(&mut reader)?);
    }

    Ok(PrcGlobals {
        schema_entry_count,
        referenced_file_structures,
        tessellation_chord_height_ratio,
        tessellation_angle_degree,
        unit_from_cad_file,
        unit_mm,
        colors,
        materials,
        styles,
        transforms,
    })
}

fn bounded_count(raw: u32, limit: usize, label: &str) -> Result<usize, CodecError> {
    let count = usize::try_from(raw)
        .map_err(|_| CodecError::Malformed(format!("PRC globals {label} count overflows usize")))?;
    if count > limit {
        return Err(CodecError::Malformed(format!(
            "PRC globals declares {count} {label}, exceeding {limit}"
        )));
    }
    Ok(count)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
