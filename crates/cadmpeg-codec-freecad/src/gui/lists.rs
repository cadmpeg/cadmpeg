// SPDX-License-Identifier: Apache-2.0
//! Color, material, and scalar lists in the side entries of view providers.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteBinary32;

use super::color::convert_packed_alpha;
use crate::native::GuiPropertyRecord;

#[derive(Clone)]
pub(super) struct GuiMaterial {
    pub(super) ambient: u32,
    pub(super) diffuse: u32,
    pub(super) specular: u32,
    pub(super) emissive: u32,
    pub(super) shininess: FiniteBinary32,
    pub(super) transparency: FiniteBinary32,
    pub(super) image: String,
    pub(super) image_path: String,
    pub(super) uuid: String,
}

pub(super) fn validate_gui_list_payloads(
    properties: &[GuiPropertyRecord],
    entries: &BTreeMap<String, View<'_>>,
    requires_alpha_conversion: bool,
) -> Result<HashMap<String, Vec<GuiMaterial>>, CodecError> {
    let mut material_lists = HashMap::new();
    for property in properties {
        if property.side_entries.is_empty() {
            continue;
        }
        if property.type_name == "Part::PropertyTopoShapeList" {
            for entry_name in &property.side_entries {
                entries.get(entry_name).ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "GUI property {} references missing side entry {entry_name}",
                        property.id
                    ))
                })?;
            }
            continue;
        }
        let entry_name = property.side_entries.first().ok_or_else(|| {
            CodecError::malformed(format_args!(
                "GUI property {} has no side entry",
                property.id
            ))
        })?;
        if property.side_entries.len() != 1 {
            return Err(CodecError::malformed(format_args!(
                "GUI property {} references more than one side entry",
                property.id
            )));
        }
        let view = *entries.get(entry_name).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "GUI property {} references missing side entry {entry_name}",
                property.id
            ))
        })?;
        match property.type_name.as_str() {
            "App::PropertyColorList" => {
                parse_color_list(view, entry_name, requires_alpha_conversion)?;
            }
            "App::PropertyFloatList" => {
                validate_finite_list(view, entry_name, "float-list", "value", 8, |view| {
                    Some(view.f64_le()?.is_finite())
                })?;
            }
            "Part::PropertyFilletEdges" => {
                validate_finite_list(view, entry_name, "fillet-edges", "radius", 20, |view| {
                    view.i32_le()?;
                    let [first, second] = [view.f64_le()?, view.f64_le()?];
                    Some(first.is_finite() && second.is_finite())
                })?;
            }
            "App::PropertyMaterialList" => {
                let version = property
                    .values
                    .iter()
                    .find(|value| value.tag == "MaterialList")
                    .and_then(|value| value.attributes.get("version"))
                    .map(|value| {
                        value.parse::<u32>().map_err(|_| {
                            CodecError::malformed(format_args!(
                                "GUI material list {} has an invalid version",
                                property.id
                            ))
                        })
                    })
                    .transpose()?
                    .unwrap_or(0);
                material_lists.insert(
                    property.id.clone(),
                    parse_material_list(view, version, &property.id, requires_alpha_conversion)?,
                );
            }
            "App::PropertyPlacementList" => {
                validate_finite_list(view, entry_name, "placement-list", "value", 56, |view| {
                    finite_scalars::<7>(view)
                })?;
            }
            "App::PropertyVectorList" => {
                validate_finite_list(view, entry_name, "vector-list", "value", 24, |view| {
                    finite_scalars::<3>(view)
                })?;
            }
            _ => {}
        }
    }
    Ok(material_lists)
}

pub(super) fn parse_color_list(
    mut view: View<'_>,
    entry_name: &str,
    requires_alpha_conversion: bool,
) -> Result<Vec<u32>, CodecError> {
    let count = view.req_u32_le()?;
    let count = view
        .counted(count.into(), 4)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "color-list entry {entry_name} count exceeds its payload"
            ))
        })?
        .get();
    let mut colors = Vec::new();
    for _ in 0..count {
        colors.push(convert_packed_alpha(
            view.req_u32_le()?,
            requires_alpha_conversion,
        ));
    }
    if !view.is_empty() {
        return Err(CodecError::malformed(format_args!(
            "color-list entry {entry_name} has trailing bytes"
        )));
    }
    Ok(colors)
}

fn read_gui_counted<'a, T>(
    view: &mut View<'a>,
    count: u32,
    element_size: usize,
    mut read: impl FnMut(&mut View<'a>) -> Option<T>,
) -> Option<Vec<T>> {
    let count = view.counted(count.into(), element_size)?;
    let mut values = Vec::new();
    for _ in 0..count.get() {
        values.push(read(view)?);
    }
    Some(values)
}

/// Refuses a `kind` side entry whose counted `stride`-byte records do not fill
/// it, or hold a `quantity` that `finite` reads as not finite.
fn validate_finite_list<'a>(
    mut view: View<'a>,
    entry_name: &str,
    kind: &str,
    quantity: &str,
    stride: usize,
    finite: impl FnMut(&mut View<'a>) -> Option<bool>,
) -> Result<(), CodecError> {
    let count = view.req_u32_le()?;
    let records = read_gui_counted(&mut view, count, stride, finite).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "{kind} entry {entry_name} count exceeds its payload"
        ))
    })?;
    if records.contains(&false) {
        return Err(CodecError::malformed(format_args!(
            "{kind} entry {entry_name} has a non-finite {quantity}"
        )));
    }
    if !view.is_empty() {
        return Err(CodecError::malformed(format_args!(
            "{kind} entry {entry_name} has trailing bytes"
        )));
    }
    Ok(())
}

/// Whether the next `N` scalars are all finite.
fn finite_scalars<const N: usize>(view: &mut View<'_>) -> Option<bool> {
    let mut finite = true;
    for _ in 0..N {
        finite &= view.f64_le()?.is_finite();
    }
    Some(finite)
}

fn parse_material_list(
    mut view: View<'_>,
    version: u32,
    property_id: &str,
    requires_alpha_conversion: bool,
) -> Result<Vec<GuiMaterial>, CodecError> {
    let (count, has_strings) = match version {
        0 | 1 => {
            let header = view.i32_le().ok_or_else(|| {
                CodecError::malformed(format_args!("GUI material list {property_id} is truncated"))
            })?;
            let count = if header < 0 {
                view.u32_le().ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "GUI material list {property_id} is truncated"
                    ))
                })?
            } else {
                u32::try_from(header).map_err(|_| {
                    CodecError::malformed(format_args!(
                        "GUI material list {property_id} has a negative count"
                    ))
                })?
            };
            (count, false)
        }
        2 => (
            view.u32_le().ok_or_else(|| {
                CodecError::malformed(format_args!("GUI material list {property_id} is truncated"))
            })?,
            false,
        ),
        3 => (
            view.u32_le().ok_or_else(|| {
                CodecError::malformed(format_args!("GUI material list {property_id} is truncated"))
            })?,
            true,
        ),
        _ => {
            return Err(CodecError::NotImplemented(format!(
                "FCStd GUI material-list version {version}"
            )));
        }
    };
    let raw_materials = read_gui_counted(&mut view, count, 24, |view| {
        Some((
            [
                view.u32_le()?,
                view.u32_le()?,
                view.u32_le()?,
                view.u32_le()?,
            ],
            [view.f32_le()?, view.f32_le()?],
        ))
    })
    .ok_or_else(|| {
        CodecError::malformed(format_args!(
            "GUI material list {property_id} count exceeds its payload"
        ))
    })?;
    let mut materials = Vec::new();
    for ([ambient, diffuse, specular, emissive], [shininess, transparency]) in raw_materials {
        let invalid = || {
            CodecError::malformed(format_args!(
                "GUI material list {property_id} has non-finite scalars"
            ))
        };
        materials.push(GuiMaterial {
            ambient,
            diffuse,
            specular,
            emissive,
            shininess: FiniteBinary32::new(shininess).ok_or_else(invalid)?,
            transparency: FiniteBinary32::new(transparency).ok_or_else(invalid)?,
            image: String::new(),
            image_path: String::new(),
            uuid: String::new(),
        });
    }
    if requires_alpha_conversion {
        for material in &mut materials {
            material.ambient = convert_packed_alpha(material.ambient, true);
            material.diffuse = convert_packed_alpha(material.diffuse, true);
            material.specular = convert_packed_alpha(material.specular, true);
            material.emissive = convert_packed_alpha(material.emissive, true);
        }
    }
    if has_strings {
        for material in &mut materials {
            material.image = read_material_string(&mut view, property_id)?;
            material.image_path = read_material_string(&mut view, property_id)?;
            material.uuid = read_material_string(&mut view, property_id)?;
        }
    }
    if !view.is_empty() {
        return Err(CodecError::malformed(format_args!(
            "GUI material list {property_id} has trailing bytes"
        )));
    }
    Ok(materials)
}

fn read_material_string(view: &mut View<'_>, property_id: &str) -> Result<String, CodecError> {
    let length = view.u32_le().ok_or_else(|| {
        CodecError::malformed(format_args!(
            "GUI material list {property_id} string is truncated"
        ))
    })?;
    let length = view
        .counted(length.into(), 1)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "GUI material list {property_id} string exceeds its payload"
            ))
        })?
        .get();
    let bytes = view.take(length).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "GUI material list {property_id} string exceeds its payload"
        ))
    })?;
    String::from_utf8(bytes.to_vec()).map_err(|_| {
        CodecError::malformed(format_args!(
            "GUI material list {property_id} string is not UTF-8"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::parse_material_list;

    #[test]
    fn legacy_material_list_accepts_the_negative_version_marker() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(-1_i32).to_le_bytes());
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        for color in [0x1122_3300_u32, 0x4455_6640, 0x7788_9980, 0xaabb_ccff] {
            bytes.extend_from_slice(&color.to_le_bytes());
        }
        bytes.extend_from_slice(&0.5_f32.to_le_bytes());
        bytes.extend_from_slice(&0.25_f32.to_le_bytes());

        let materials = {
            parse_material_list(
                cadmpeg_core::decode::View::over_retained(&bytes),
                0,
                "property",
                true,
            )
        }
        .expect("material list");
        assert_eq!(materials.len(), 1);
        assert_eq!(materials[0].ambient, 0x1122_33ff);
        assert_eq!(materials[0].diffuse, 0x4455_66bf);
        assert_eq!(materials[0].specular, 0x7788_997f);
        assert_eq!(materials[0].emissive, 0xaabb_cc00);
    }

    #[test]
    fn material_list_rejects_nonfinite_source_scalars() {
        for [shininess, transparency] in [[f32::NAN, 0.25], [0.5, f32::INFINITY]] {
            let mut bytes = 1_u32.to_le_bytes().to_vec();
            for color in [0_u32; 4] {
                bytes.extend_from_slice(&color.to_le_bytes());
            }
            bytes.extend_from_slice(&shininess.to_le_bytes());
            bytes.extend_from_slice(&transparency.to_le_bytes());
            let error = {
                parse_material_list(
                    cadmpeg_core::decode::View::over_retained(&bytes),
                    0,
                    "property",
                    false,
                )
            }
            .err()
            .expect("nonfinite material scalar");
            assert!(error.to_string().contains("has non-finite scalars"));
        }
    }
}
