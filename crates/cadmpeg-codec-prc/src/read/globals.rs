// SPDX-License-Identifier: Apache-2.0
//! ISO 14739-1 `FileStructureGlobals` (`303`) bitstream reader.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::common::expect_tag;
use crate::bits::schema::SchemaEntry;
use crate::bits::schema::SchemaTable;
use crate::bits::{BitError, BitReader};
use crate::model::common::prc_type;
use crate::model::globals::{
    Camera, CoordinateSystemItem, FileStructureGlobals, FillPattern, FontKey, FontKeysSameFont,
    HatchingLine, Light, LinePattern, MaterialEntry, MaterialGeneric, Picture, RgbColor,
    SceneDisplayParameters, Style, TextureApplication, TextureDefinition, TextureTransformation,
};
use crate::model::tess::{ContentBaseTessData, TessMarkup};

use super::common::{
    read_content_prc_base, read_content_prc_ref_base, read_misc_transform, read_plane,
    read_ri_content, read_transform_2d, read_uuid, ReadCtx,
};

/// Reads the leading schema table and complete `FileStructureGlobals` (`303`)
/// section, installing the parsed schema into `ctx.schema`.
pub(crate) fn read_globals(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<(Vec<SchemaEntry>, FileStructureGlobals), BitError> {
    let (entries, table) = SchemaTable::read(reader)?;
    *ctx.schema = table;
    expect_tag(reader, prc_type::ASM_FILE_STRUCTURE_GLOBALS)?;
    let base = read_content_prc_base(reader, ctx)?;

    let ref_count = reader.read_length(4)?;
    let mut referenced_file_structures = ctx.alloc_vec(ref_count, "PRC referenced FS UUID")?;
    for _ in 0..ref_count {
        referenced_file_structures.push(read_uuid(reader)?);
    }

    let tessellation_chord_height_ratio = reader.read_double()?;
    let tessellation_angle_degree = reader.read_double()?;
    let default_font_family_name = reader.read_string(Some(ctx.decode))?;

    let font_count = reader.read_length(1)?;
    let mut font_keys = ctx.alloc_vec(font_count, "PRC font family")?;
    for _ in 0..font_count {
        let font_name = reader.read_string(Some(ctx.decode))?;
        let character_set = reader.read_u32()?;
        let key_count = reader.read_length(9)?;
        let mut keys = ctx.alloc_vec(key_count, "PRC font key")?;
        for _ in 0..key_count {
            keys.push(FontKey {
                font_size: reader.read_u32()?,
                font_attributes: reader.read_i8()?,
            });
        }
        font_keys.push(FontKeysSameFont {
            font_name,
            character_set,
            keys,
        });
    }

    let color_count = reader.read_length(6)?;
    let mut colors = ctx.alloc_vec(color_count, "PRC RGB color")?;
    for _ in 0..color_count {
        colors.push(RgbColor {
            r: reader.read_double()?,
            g: reader.read_double()?,
            b: reader.read_double()?,
        });
    }

    let pic_count = reader.read_length(1)?;
    let mut pictures = ctx.alloc_vec(pic_count, "PRC picture")?;
    for _ in 0..pic_count {
        pictures.push(read_picture(reader, ctx)?);
    }

    let tex_count = reader.read_length(1)?;
    let mut textures = ctx.alloc_vec(tex_count, "PRC texture definition")?;
    for _ in 0..tex_count {
        textures.push(read_texture_definition(reader, ctx)?);
    }

    let mat_count = reader.read_length(1)?;
    let mut materials = ctx.alloc_vec(mat_count, "PRC material")?;
    for _ in 0..mat_count {
        materials.push(read_material(reader, ctx)?);
    }

    let lp_count = reader.read_length(1)?;
    let mut line_patterns = ctx.alloc_vec(lp_count, "PRC line pattern")?;
    for _ in 0..lp_count {
        line_patterns.push(read_line_pattern(reader, ctx)?);
    }

    let style_count = reader.read_length(1)?;
    let mut styles = ctx.alloc_vec(style_count, "PRC style")?;
    for _ in 0..style_count {
        styles.push(read_style(reader, ctx)?);
    }

    let fill_count = reader.read_length(1)?;
    let mut fill_patterns = ctx.alloc_vec(fill_count, "PRC fill pattern")?;
    for _ in 0..fill_count {
        fill_patterns.push(read_fill_pattern(reader, ctx)?);
    }

    let cs_count = reader.read_length(1)?;
    let mut reference_coordinate_systems = ctx.alloc_vec(cs_count, "PRC reference CS")?;
    for _ in 0..cs_count {
        reference_coordinate_systems.push(read_coord_system(reader, ctx)?);
    }

    ctx.eval_schema(reader, prc_type::ASM_FILE_STRUCTURE_GLOBALS)?;
    let user_data_bits = reader.read_user_data()?;

    Ok((
        entries,
        FileStructureGlobals {
            base,
            referenced_file_structures,
            tessellation_chord_height_ratio,
            tessellation_angle_degree,
            default_font_family_name,
            font_keys,
            colors,
            pictures,
            textures,
            materials,
            line_patterns,
            styles,
            fill_patterns,
            reference_coordinate_systems,
            user_data_bits,
        },
    ))
}

fn read_picture(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<Picture, BitError> {
    expect_tag(reader, prc_type::GRAPH_PICTURE)?;
    let base = read_content_prc_base(reader, ctx)?;
    let format = reader.read_u32()?;
    let biased_uncompressed_file_index = reader.read_u32()?;
    let pixel_width = reader.read_u32()?;
    let pixel_height = reader.read_u32()?;
    ctx.eval_schema(reader, prc_type::GRAPH_PICTURE)?;
    Ok(Picture {
        base,
        format,
        biased_uncompressed_file_index,
        pixel_width,
        pixel_height,
    })
}

fn read_texture_definition(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<TextureDefinition, BitError> {
    expect_tag(reader, prc_type::GRAPH_TEXTURE_DEFINITION)?;
    let base = read_content_prc_ref_base(reader, ctx)?;
    let biased_picture_index = reader.read_u32()?;
    let texture_dimension = reader.read_i8()?;
    let mapping_type = reader.read_i32()?;
    let (mapping_operator, mapping_transform) = if mapping_type == 3 {
        let op = reader.read_i32()?;
        let xf = if reader.read_bool()? {
            Some(read_misc_transform(reader, ctx)?)
        } else {
            None
        };
        (Some(op), xf)
    } else {
        (None, None)
    };
    let mapping_attributes = reader.read_u32()?;
    let int_count = reader.read_length(2)?;
    let mut mapping_intensities = ctx.alloc_vec(int_count, "PRC texture intensity")?;
    for _ in 0..int_count {
        mapping_intensities.push(reader.read_double()?);
    }
    let comp_count = reader.read_length(8)?;
    let mut mapping_components = ctx.alloc_vec(comp_count, "PRC texture component")?;
    for _ in 0..comp_count {
        mapping_components.push(reader.read_i8()?);
    }
    let texture_function = reader.read_i32()?;
    let blend_src = if texture_function == 4 {
        Some(reader.read_double()?)
    } else {
        None
    };
    let blend_src_rgb = reader.read_i32()?;
    let blend_dst_rgb = if blend_src_rgb != 0 {
        Some(reader.read_i32()?)
    } else {
        None
    };
    let blend_src_alpha = reader.read_i32()?;
    let blend_dst_alpha = if blend_src_alpha != 0 {
        Some(reader.read_i32()?)
    } else {
        None
    };
    let application_mode = reader.read_i8()?;
    let (alpha_test, alpha_test_reference) = if (application_mode & 0x02) != 0 {
        (Some(reader.read_i32()?), Some(reader.read_double()?))
    } else {
        (None, None)
    };
    let wrapping_mode_s = reader.read_i32()?;
    let wrapping_mode_t = if texture_dimension > 1 {
        Some(reader.read_i32()?)
    } else {
        None
    };
    let wrapping_mode_r = if texture_dimension > 2 {
        Some(reader.read_i32()?)
    } else {
        None
    };
    let texture_transform = if reader.read_bool()? {
        expect_tag(reader, prc_type::GRAPH_TEXTURE_TRANSFORMATION)?;
        let invert_s = reader.read_bool()?;
        let invert_t = reader.read_bool()?;
        let transform = if reader.read_bool()? {
            Some(read_transform_2d(reader)?)
        } else {
            None
        };
        ctx.eval_schema(reader, prc_type::GRAPH_TEXTURE_TRANSFORMATION)?;
        Some(TextureTransformation {
            invert_s,
            invert_t,
            transform,
        })
    } else {
        None
    };
    ctx.eval_schema(reader, prc_type::GRAPH_TEXTURE_DEFINITION)?;
    Ok(TextureDefinition {
        base,
        biased_picture_index,
        texture_dimension,
        mapping_type,
        mapping_operator,
        mapping_transform,
        mapping_attributes,
        mapping_intensities,
        mapping_components,
        texture_function,
        blend_src,
        blend_src_rgb,
        blend_dst_rgb,
        blend_src_alpha,
        blend_dst_alpha,
        application_mode,
        alpha_test,
        alpha_test_reference,
        wrapping_mode_s,
        wrapping_mode_t,
        wrapping_mode_r,
        texture_transform,
    })
}

fn read_material(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<MaterialEntry, BitError> {
    let start = reader.bit_pos();
    let tag = reader.read_u32()?;
    let base = read_content_prc_ref_base(reader, ctx)?;
    match tag {
        prc_type::GRAPH_MATERIAL => {
            let entry = MaterialGeneric {
                base,
                biased_ambient_index: reader.read_u32()?,
                biased_diffuse_index: reader.read_u32()?,
                biased_emissive_index: reader.read_u32()?,
                biased_specular_index: reader.read_u32()?,
                shininess: reader.read_double()?,
                ambient_alpha: reader.read_double()?,
                diffuse_alpha: reader.read_double()?,
                emissive_alpha: reader.read_double()?,
                specular_alpha: reader.read_double()?,
            };
            ctx.eval_schema(reader, prc_type::GRAPH_MATERIAL)?;
            Ok(MaterialEntry::Generic(entry))
        }
        prc_type::GRAPH_TEXTURE_APPLICATION => {
            let entry = TextureApplication {
                base,
                biased_material_generic_index: reader.read_u32()?,
                biased_texture_definition_index: reader.read_u32()?,
                biased_next_texture_index: reader.read_u32()?,
                biased_uv_coordinates_index: reader.read_u32()?,
            };
            ctx.eval_schema(reader, prc_type::GRAPH_TEXTURE_APPLICATION)?;
            Ok(MaterialEntry::TextureApp(entry))
        }
        other => Err(BitError::invalid(
            start,
            format!("expected material 702/711, got {other}"),
        )),
    }
}

fn read_line_pattern(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<LinePattern, BitError> {
    expect_tag(reader, prc_type::GRAPH_LINE_PATTERN)?;
    let base = read_content_prc_ref_base(reader, ctx)?;
    let count = reader.read_length(2)?;
    let mut lengths = ctx.alloc_vec(count, "PRC line pattern length")?;
    for _ in 0..count {
        lengths.push(reader.read_double()?);
    }
    let start_offset = reader.read_double()?;
    let is_real_length = reader.read_bool()?;
    ctx.eval_schema(reader, prc_type::GRAPH_LINE_PATTERN)?;
    Ok(LinePattern {
        base,
        lengths,
        start_offset,
        is_real_length,
    })
}

fn read_style(reader: &mut BitReader<'_>, ctx: &mut ReadCtx<'_, '_>) -> Result<Style, BitError> {
    expect_tag(reader, prc_type::GRAPH_STYLE)?;
    let base = read_content_prc_ref_base(reader, ctx)?;
    let line_width = reader.read_double()?;
    let is_vpicture = reader.read_bool()?;
    let biased_pattern_index = reader.read_u32()?;
    let is_material = reader.read_bool()?;
    let biased_color_index = reader.read_u32()?;
    let transparency = if reader.read_bool()? {
        Some(reader.read_u8()?)
    } else {
        None
    };
    let p1 = if reader.read_bool()? {
        Some(reader.read_u8()?)
    } else {
        None
    };
    let p2 = if reader.read_bool()? {
        Some(reader.read_u8()?)
    } else {
        None
    };
    let p3 = if reader.read_bool()? {
        Some(reader.read_u8()?)
    } else {
        None
    };
    ctx.eval_schema(reader, prc_type::GRAPH_STYLE)?;
    Ok(Style {
        base,
        line_width,
        is_vpicture,
        biased_pattern_index,
        is_material,
        biased_color_index,
        transparency,
        additional_params: [p1, p2, p3],
    })
}

fn read_fill_pattern(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<FillPattern, BitError> {
    let start = reader.bit_pos();
    let tag = reader.read_u32()?;
    let base = read_content_prc_ref_base(reader, ctx)?;
    let biased_next_pattern_index = reader.read_u32()?;
    let pat = match tag {
        prc_type::GRAPH_DOTTING_PATTERN => FillPattern::Dotting {
            base,
            biased_next_pattern_index,
            pitch: reader.read_double()?,
            is_offset: reader.read_bool()?,
            biased_color_index: reader.read_i32()?,
        },
        prc_type::GRAPH_HATCHING_PATTERN => {
            let count = reader.read_length(2)?;
            let mut lines = ctx.alloc_vec(count, "PRC hatch line")?;
            for _ in 0..count {
                lines.push(HatchingLine {
                    start: reader.read_vec2()?,
                    end: reader.read_vec2()?,
                    angle: reader.read_double()?,
                    biased_style_index: reader.read_i32()?,
                });
            }
            FillPattern::Hatching {
                base,
                biased_next_pattern_index,
                lines,
            }
        }
        prc_type::GRAPH_SOLID_PATTERN => FillPattern::Solid {
            base,
            biased_next_pattern_index,
            is_material: reader.read_bool()?,
            biased_index: reader.read_u32()?,
        },
        prc_type::GRAPH_VPICTURE_PATTERN => {
            let size = reader.read_vec2()?;
            let markup = read_tess_markup(reader, ctx)?;
            FillPattern::Vpicture {
                base,
                biased_next_pattern_index,
                size,
                markup,
            }
        }
        other => {
            return Err(BitError::invalid(
                start,
                format!("expected fill pattern 723..=726, got {other}"),
            ));
        }
    };
    ctx.eval_schema(reader, tag)?;
    Ok(pat)
}

/// Reads an inline `PRC_TYPE_TESS_Markup` (`176`) record used inside
/// `PRC_TYPE_GRAPH_VPicturePattern` (`726`).
fn read_tess_markup(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<TessMarkup, BitError> {
    expect_tag(reader, prc_type::TESS_MARKUP)?;
    let is_calculated = reader.read_bool()?;
    let coord_count = reader.read_length(2)?;
    let mut coordinates = ctx.alloc_vec(coord_count, "PRC vpicture markup coord")?;
    for _ in 0..coord_count {
        coordinates.push(reader.read_double()?);
    }
    let code_count = reader.read_length(1)?;
    let mut codes = ctx.alloc_vec(code_count, "PRC vpicture markup code")?;
    for _ in 0..code_count {
        codes.push(reader.read_u32()?);
    }
    let str_count = reader.read_length(1)?;
    let mut text_strings = ctx.alloc_vec(str_count, "PRC vpicture markup string")?;
    for _ in 0..str_count {
        text_strings.push(reader.read_string(Some(ctx.decode))?);
    }
    let label = reader.read_string(Some(ctx.decode))?;
    let behavior = reader.read_i8()?;
    ctx.eval_schema(reader, prc_type::TESS_MARKUP)?;
    Ok(TessMarkup {
        base: ContentBaseTessData {
            is_calculated,
            coordinates,
        },
        codes,
        text_strings,
        label,
        behavior,
    })
}

/// Reads `PRC_TYPE_RI_CoordinateSystem` (`240`).
pub(crate) fn read_coord_system(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<CoordinateSystemItem, BitError> {
    expect_tag(reader, prc_type::RI_COORDINATE_SYSTEM)?;
    let item_content = read_ri_content(reader, ctx)?;
    let transform = read_misc_transform(reader, ctx)?;
    ctx.eval_schema(reader, prc_type::RI_COORDINATE_SYSTEM)?;
    let user_data_bits = reader.read_user_data()?;
    Ok(CoordinateSystemItem {
        item_content,
        transform,
        user_data_bits,
    })
}

fn read_light(reader: &mut BitReader<'_>, ctx: &mut ReadCtx<'_, '_>) -> Result<Light, BitError> {
    let start = reader.bit_pos();
    let tag = reader.read_u32()?;
    let base = read_content_prc_ref_base(reader, ctx)?;
    let biased_ambient_index = reader.read_u32()?;
    let biased_diffuse_index = reader.read_u32()?;
    let biased_specular_index = reader.read_u32()?;
    let light = match tag {
        prc_type::GRAPH_AMBIENT_LIGHT => Light::Ambient {
            base,
            biased_ambient_index,
            biased_diffuse_index,
            biased_specular_index,
        },
        prc_type::GRAPH_POINT_LIGHT => Light::Point {
            base,
            biased_ambient_index,
            biased_diffuse_index,
            biased_specular_index,
            location: reader.read_vec3()?,
            attenuation: [
                reader.read_double()?,
                reader.read_double()?,
                reader.read_double()?,
            ],
        },
        prc_type::GRAPH_DIRECTIONAL_LIGHT => {
            let direction = reader.read_vec3()?;
            let intensity = if ctx.authoring_version >= 8030 {
                Some(reader.read_double()?)
            } else {
                None
            };
            Light::Directional {
                base,
                biased_ambient_index,
                biased_diffuse_index,
                biased_specular_index,
                direction,
                intensity,
            }
        }
        prc_type::GRAPH_SPOT_LIGHT => Light::Spot {
            base,
            biased_ambient_index,
            biased_diffuse_index,
            biased_specular_index,
            location: reader.read_vec3()?,
            attenuation: [
                reader.read_double()?,
                reader.read_double()?,
                reader.read_double()?,
            ],
            direction: reader.read_vec3()?,
            fall_off_angle: reader.read_double()?,
            fall_off_exponent: reader.read_double()?,
        },
        other => {
            return Err(BitError::invalid(
                start,
                format!("expected light 731..=734, got {other}"),
            ));
        }
    };
    ctx.eval_schema(reader, tag)?;
    Ok(light)
}

fn read_camera(reader: &mut BitReader<'_>, ctx: &mut ReadCtx<'_, '_>) -> Result<Camera, BitError> {
    expect_tag(reader, prc_type::GRAPH_CAMERA)?;
    let base = read_content_prc_ref_base(reader, ctx)?;
    let camera = Camera {
        base,
        is_orthographic: reader.read_bool()?,
        position: reader.read_vec3()?,
        look: reader.read_vec3()?,
        up: reader.read_vec3()?,
        x: reader.read_double()?,
        y: reader.read_double()?,
        ratio: reader.read_double()?,
        clip_near: reader.read_double()?,
        clip_far: reader.read_double()?,
        zoom: reader.read_double()?,
    };
    ctx.eval_schema(reader, prc_type::GRAPH_CAMERA)?;
    Ok(camera)
}

/// Reads `PRC_TYPE_GRAPH_SceneDisplayParameters` (`741`).
pub(crate) fn read_scene_display_parameters(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<SceneDisplayParameters, BitError> {
    expect_tag(reader, prc_type::GRAPH_SCENE_DISPLAY_PARAMETERS)?;
    let base = read_content_prc_ref_base(reader, ctx)?;
    let is_active = reader.read_bool()?;
    let light_count = reader.read_length(1)?;
    let mut lights = ctx.alloc_vec(light_count, "PRC light")?;
    for _ in 0..light_count {
        lights.push(read_light(reader, ctx)?);
    }
    let camera = if reader.read_bool()? {
        Some(read_camera(reader, ctx)?)
    } else {
        None
    };
    let rotation_center = if reader.read_bool()? {
        Some(reader.read_vec3()?)
    } else {
        None
    };
    let plane_count = reader.read_length(1)?;
    let mut clipping_planes = ctx.alloc_vec(plane_count, "PRC clipping plane")?;
    for _ in 0..plane_count {
        clipping_planes.push(read_plane(reader, ctx)?);
    }
    let biased_background_style_index = reader.read_u32()?;
    let biased_default_style_index = reader.read_u32()?;
    let style_count = reader.read_length(2)?;
    let mut default_styles_per_type = ctx.alloc_vec(style_count, "PRC default style pair")?;
    for _ in 0..style_count {
        default_styles_per_type.push((reader.read_u32()?, reader.read_u32()?));
    }
    let is_absolute = if ctx.authoring_version >= 8137 {
        Some(reader.read_bool()?)
    } else {
        None
    };
    ctx.eval_schema(reader, prc_type::GRAPH_SCENE_DISPLAY_PARAMETERS)?;
    Ok(SceneDisplayParameters {
        base,
        is_active,
        lights,
        camera,
        rotation_center,
        clipping_planes,
        biased_background_style_index,
        biased_default_style_index,
        default_styles_per_type,
        is_absolute,
    })
}
