// SPDX-License-Identifier: Apache-2.0
//! Shared ISO 14739-1 bitstream readers for common headers, attributes,
//! graphics state, references, transforms, and planes.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext};

use crate::bits::schema::SchemaTable;
use crate::bits::{BitError, BitReader};
use crate::model::common::{
    prc_type, AdditionalTargetData, AttributeEntry, AttributePair, AttributeTitle, AttributeValue,
    BoundingBox, ContentPrcBase, ContentPrcRefBase, ContentSurface, Domain, EntityReference,
    FileIdentifier, GraphicsContent, MarkupLinkedItem, MiscTransformation, PrcBaseWithGraphics,
    ReferenceData, ReferenceOnPrcBase, ReferenceOnTopology, RepresentationItemContent,
    SurfacePlane, Transform2d, Transform3d, Uuid128, TRANS_HOMOGENEOUS, TRANS_NON_ORTHO,
    TRANS_NON_UNIFORM_SCALE, TRANS_ROTATE, TRANS_SCALE, TRANS_TRANSLATE,
};

/// Verifies that the next `u32` tag equals `expected`.
pub(crate) fn expect_tag(reader: &mut BitReader<'_>, expected: u32) -> Result<(), BitError> {
    let start = reader.bit_pos();
    let got = reader.read_u32()?;
    if got != expected {
        return Err(BitError::invalid(
            start,
            format!(
                "expected entity type {expected} ({}), got {got} ({})",
                prc_type::name(expected),
                prc_type::name(got),
            ),
        ));
    }
    Ok(())
}

/// Mutable section state carried while reading one compressed PRC section.
pub(crate) struct ReadCtx<'s, 'c> {
    pub(crate) authoring_version: u32,
    pub(crate) schema: &'s mut SchemaTable,
    pub(crate) decode: &'c DecodeContext<'c>,
    pub(crate) current_name: String,
    pub(crate) current_graphics: GraphicsContent,
}

impl<'s, 'c> ReadCtx<'s, 'c> {
    /// Initializes section state with an empty current name and default
    /// graphics state (visible, no layer, no style).
    pub(crate) fn new(
        authoring_version: u32,
        schema: &'s mut SchemaTable,
        decode: &'c DecodeContext<'c>,
    ) -> Self {
        Self {
            authoring_version,
            schema,
            decode,
            current_name: String::new(),
            current_graphics: GraphicsContent::default(),
        }
    }

    /// Evaluates any schema extension attached to `entity_type`.
    pub(crate) fn eval_schema(
        &mut self,
        reader: &mut BitReader<'_>,
        entity_type: u32,
    ) -> Result<(), BitError> {
        self.schema.evaluate(reader, entity_type, None)?;
        Ok(())
    }

    /// Reserves a bounded `Vec` after charging the decode entity budget.
    pub(crate) fn alloc_vec<T>(
        &self,
        count: usize,
        label: &'static str,
    ) -> Result<Vec<T>, BitError> {
        if count == 0 {
            return Ok(Vec::new());
        }
        self.decode.charge_entities(u64_from_index(count), label)?;
        let mut out = Vec::new();
        out.try_reserve_exact(count)
            .map_err(|_| BitError::invalid(0, format!("{label}: allocation failed")))?;
        Ok(out)
    }
}

/// Reads a compressed 128-bit UUID.
pub(crate) fn read_uuid(reader: &mut BitReader<'_>) -> Result<Uuid128, BitError> {
    reader.read_uuid_compressed()
}

/// Reads a [`FileIdentifier`].
pub(crate) fn read_file_identifier(reader: &mut BitReader<'_>) -> Result<FileIdentifier, BitError> {
    let same = reader.read_bool()?;
    Ok(FileIdentifier {
        file_structure_uuid: if same { None } else { Some(read_uuid(reader)?) },
    })
}

/// Reads a name with the section-local "same as previous" bit.
pub(crate) fn read_name(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<String, BitError> {
    if reader.read_bool()? {
        return Ok(ctx.current_name.clone());
    }
    let name = reader.read_string(Some(ctx.decode))?;
    ctx.current_name.clone_from(&name);
    Ok(name)
}

fn read_attr_title(
    reader: &mut BitReader<'_>,
    ctx: &ReadCtx<'_, '_>,
) -> Result<AttributeTitle, BitError> {
    if reader.read_bool()? {
        Ok(AttributeTitle::Integer(reader.read_u32()?))
    } else {
        Ok(AttributeTitle::Text(reader.read_string(Some(ctx.decode))?))
    }
}

/// Reads one `PRC_TYPE_MISC_Attribute` (`201`).
pub(crate) fn read_attribute(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<AttributeEntry, BitError> {
    expect_tag(reader, prc_type::MISC_ATTRIBUTE)?;
    let title = read_attr_title(reader, ctx)?;
    let count = reader.read_length(2)?;
    let mut pairs = ctx.alloc_vec(count, "PRC attribute pair")?;
    for _ in 0..count {
        let pair_title = read_attr_title(reader, ctx)?;
        let kind = reader.read_u32()?;
        let value = match kind {
            0 => AttributeValue::None,
            1 => AttributeValue::Int(reader.read_i32()?),
            2 => AttributeValue::Double(reader.read_double()?),
            3 => AttributeValue::Time32(reader.read_i32()?),
            4 => AttributeValue::Text(reader.read_string(Some(ctx.decode))?),
            5 => AttributeValue::Time64 {
                high: reader.read_i32()?,
                low: reader.read_u32()?,
            },
            other => {
                return Err(BitError::invalid(
                    reader.bit_pos(),
                    format!("unknown attribute pair type {other}"),
                ));
            }
        };
        pairs.push(AttributePair {
            title: pair_title,
            value,
        });
    }
    ctx.eval_schema(reader, prc_type::MISC_ATTRIBUTE)?;
    Ok(AttributeEntry { title, pairs })
}

/// Reads `ContentPRCBase` (attributes plus cached name).
pub(crate) fn read_content_prc_base(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<ContentPrcBase, BitError> {
    let count = reader.read_length(1)?;
    let mut attributes = ctx.alloc_vec(count, "PRC attribute")?;
    for _ in 0..count {
        attributes.push(read_attribute(reader, ctx)?);
    }
    let name = read_name(reader, ctx)?;
    Ok(ContentPrcBase { attributes, name })
}

/// Reads `ContentPRCRefBase` (`ContentPRCBase` plus three IDs).
pub(crate) fn read_content_prc_ref_base(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<ContentPrcRefBase, BitError> {
    let base = read_content_prc_base(reader, ctx)?;
    let nonpersistent_id = reader.read_u32()?;
    let unique_id_cad = reader.read_u32()?;
    let unique_id = reader.read_u32()?;
    Ok(ContentPrcRefBase {
        base,
        nonpersistent_id,
        unique_id_cad,
        unique_id,
    })
}

/// Reads [`GraphicsContent`] with the section-local "same as previous" bit.
pub(crate) fn read_graphics_content(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<GraphicsContent, BitError> {
    if reader.read_bool()? {
        return Ok(ctx.current_graphics);
    }
    let graphics = GraphicsContent {
        biased_layer_index: reader.read_u32()?,
        biased_index_of_line_style: reader.read_u32()?,
        behavior_bit_field: reader.read_u16_le()?,
    };
    ctx.current_graphics = graphics;
    Ok(graphics)
}

/// Reads `PRC_TYPE_ROOT_PRCBaseWithGraphics` (`2`).
pub(crate) fn read_base_with_graphics(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<PrcBaseWithGraphics, BitError> {
    let ref_base = read_content_prc_ref_base(reader, ctx)?;
    let same_graphics = reader.read_bool()?;
    let graphics = if same_graphics {
        ctx.current_graphics
    } else {
        let g = GraphicsContent {
            biased_layer_index: reader.read_u32()?,
            biased_index_of_line_style: reader.read_u32()?,
            behavior_bit_field: reader.read_u16_le()?,
        };
        ctx.current_graphics = g;
        g
    };
    ctx.eval_schema(reader, prc_type::ROOT_BASE_WITH_GRAPHICS)?;
    Ok(PrcBaseWithGraphics {
        ref_base,
        same_graphics,
        graphics,
    })
}

/// Reads `RepresentationItemContent`.
pub(crate) fn read_ri_content(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<RepresentationItemContent, BitError> {
    let base = read_base_with_graphics(reader, ctx)?;
    let biased_index_local_coordinate_system = reader.read_u32()?;
    let biased_index_tessellation = reader.read_u32()?;
    Ok(RepresentationItemContent {
        base,
        biased_index_local_coordinate_system,
        biased_index_tessellation,
    })
}

/// Reads an axis-aligned [`BoundingBox`].
pub(crate) fn read_bbox(reader: &mut BitReader<'_>) -> Result<BoundingBox, BitError> {
    Ok(BoundingBox {
        min: reader.read_vec3()?,
        max: reader.read_vec3()?,
    })
}

/// Reads a 2D [`Domain`].
pub(crate) fn read_domain(reader: &mut BitReader<'_>) -> Result<Domain, BitError> {
    Ok(Domain {
        min: reader.read_vec2()?,
        max: reader.read_vec2()?,
    })
}

/// Reads `Transformation3D`.
pub(crate) fn read_transform_3d(reader: &mut BitReader<'_>) -> Result<Transform3d, BitError> {
    let behavior = reader.read_u8()?;
    let translation = if (behavior & TRANS_TRANSLATE) != 0 {
        Some(reader.read_vec3()?)
    } else {
        None
    };
    let non_ortho = if (behavior & TRANS_NON_ORTHO) != 0 {
        Some([
            reader.read_vec3()?,
            reader.read_vec3()?,
            reader.read_vec3()?,
        ])
    } else {
        None
    };
    let rotation = if (behavior & TRANS_ROTATE) != 0 && (behavior & TRANS_NON_ORTHO) == 0 {
        Some([reader.read_vec3()?, reader.read_vec3()?])
    } else {
        None
    };
    let non_uniform_scale = if (behavior & TRANS_NON_UNIFORM_SCALE) != 0 {
        Some(reader.read_vec3()?)
    } else {
        None
    };
    let scale = if (behavior & TRANS_SCALE) != 0 {
        Some(reader.read_double()?)
    } else {
        None
    };
    let homogeneous = if (behavior & TRANS_HOMOGENEOUS) != 0 {
        Some([
            reader.read_double()?,
            reader.read_double()?,
            reader.read_double()?,
            reader.read_double()?,
        ])
    } else {
        None
    };
    Ok(Transform3d {
        behavior,
        translation,
        non_ortho,
        rotation,
        non_uniform_scale,
        scale,
        homogeneous,
    })
}

/// Reads `Transformation2D`.
pub(crate) fn read_transform_2d(reader: &mut BitReader<'_>) -> Result<Transform2d, BitError> {
    let behavior = reader.read_u8()?;
    let translation = if (behavior & TRANS_TRANSLATE) != 0 {
        Some(reader.read_vec2()?)
    } else {
        None
    };
    let non_ortho = if (behavior & TRANS_NON_ORTHO) != 0 {
        Some([reader.read_vec2()?, reader.read_vec2()?])
    } else {
        None
    };
    let rotation = if (behavior & TRANS_ROTATE) != 0 && (behavior & TRANS_NON_ORTHO) == 0 {
        Some([reader.read_vec2()?, reader.read_vec2()?])
    } else {
        None
    };
    let non_uniform_scale = if (behavior & TRANS_NON_UNIFORM_SCALE) != 0 {
        Some(reader.read_vec2()?)
    } else {
        None
    };
    let scale = if (behavior & TRANS_SCALE) != 0 {
        Some(reader.read_double()?)
    } else {
        None
    };
    let homogeneous = if (behavior & TRANS_HOMOGENEOUS) != 0 {
        Some([
            reader.read_double()?,
            reader.read_double()?,
            reader.read_double()?,
            reader.read_double()?,
        ])
    } else {
        None
    };
    Ok(Transform2d {
        behavior,
        translation,
        non_ortho,
        rotation,
        non_uniform_scale,
        scale,
        homogeneous,
    })
}

/// Reads a tagged [`MiscTransformation`] (`202` or `207`).
pub(crate) fn read_misc_transform(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<MiscTransformation, BitError> {
    let start = reader.bit_pos();
    let tag = reader.read_u32()?;
    match tag {
        prc_type::MISC_CARTESIAN_TRANSFORMATION => {
            let t = read_transform_3d(reader)?;
            ctx.eval_schema(reader, prc_type::MISC_CARTESIAN_TRANSFORMATION)?;
            Ok(MiscTransformation::Cartesian(t))
        }
        prc_type::MISC_GENERAL_TRANSFORMATION => {
            let mut m = [0.0; 16];
            for slot in &mut m {
                *slot = reader.read_double()?;
            }
            ctx.eval_schema(reader, prc_type::MISC_GENERAL_TRANSFORMATION)?;
            Ok(MiscTransformation::General(m))
        }
        other => Err(BitError::invalid(
            start,
            format!("expected transformation 202/207, got {other}"),
        )),
    }
}

/// Reads `ContentSurface`.
pub(crate) fn read_content_surface(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<ContentSurface, BitError> {
    let has_base = reader.read_bool()?;
    let (base, cad_id) = if has_base {
        (
            Some(read_content_prc_base(reader, ctx)?),
            Some(reader.read_u32()?),
        )
    } else {
        (None, None)
    };
    let extend_type = reader.read_u32()?;
    Ok(ContentSurface {
        base,
        cad_id,
        extend_type,
    })
}

/// Reads `PRC_TYPE_SURF_Plane` (`86`).
pub(crate) fn read_plane(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<SurfacePlane, BitError> {
    expect_tag(reader, prc_type::SURF_PLANE)?;
    let content = read_content_surface(reader, ctx)?;
    let transform = read_transform_3d(reader)?;
    let domain = read_domain(reader)?;
    let u_coeff_a = reader.read_double()?;
    let v_coeff_a = reader.read_double()?;
    let u_coeff_b = reader.read_double()?;
    let v_coeff_b = reader.read_double()?;
    ctx.eval_schema(reader, prc_type::SURF_PLANE)?;
    Ok(SurfacePlane {
        content,
        transform,
        domain,
        u_coeff_a,
        v_coeff_a,
        u_coeff_b,
        v_coeff_b,
    })
}

/// Reads `PRC_TYPE_MISC_ReferenceOnPRCBase` (`205`).
pub(crate) fn read_ref_on_prc_base(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<ReferenceOnPrcBase, BitError> {
    expect_tag(reader, prc_type::MISC_REFERENCE_ON_PRC_BASE)?;
    let target_type = reader.read_u32()?;
    let same_fs = reader.read_bool()?;
    let file_structure_uuid = if same_fs {
        None
    } else {
        Some(read_uuid(reader)?)
    };
    let unique_id = reader.read_u32()?;
    ctx.eval_schema(reader, prc_type::MISC_REFERENCE_ON_PRC_BASE)?;
    Ok(ReferenceOnPrcBase {
        target_type,
        file_structure_uuid,
        unique_id,
    })
}

/// Reads `PRC_TYPE_MISC_ReferenceOnTopology` (`206`).
pub(crate) fn read_ref_on_topology(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<ReferenceOnTopology, BitError> {
    expect_tag(reader, prc_type::MISC_REFERENCE_ON_TOPOLOGY)?;
    let target_type = reader.read_u32()?;
    let has_data = reader.read_bool()?;
    let target = if has_data {
        let same_fs = reader.read_bool()?;
        let file_structure_uuid = if same_fs {
            None
        } else {
            Some(read_uuid(reader)?)
        };
        let topo_context_index = reader.read_u32()?;
        let body_index = reader.read_u32()?;
        let count = reader.read_length(1)?;
        let mut indices = ctx.alloc_vec(count, "PRC topology ref index")?;
        for _ in 0..count {
            indices.push(reader.read_u32()?);
        }
        Some(AdditionalTargetData {
            file_structure_uuid,
            topo_context_index,
            body_index,
            indices,
        })
    } else {
        None
    };
    ctx.eval_schema(reader, prc_type::MISC_REFERENCE_ON_TOPOLOGY)?;
    Ok(ReferenceOnTopology {
        target_type,
        target,
    })
}

/// Reads a tagged [`ReferenceData`] (`205` or `206`).
pub(crate) fn read_reference_data(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<ReferenceData, BitError> {
    let start = reader.bit_pos();
    let tag = reader.peek_u32()?;
    match tag {
        prc_type::MISC_REFERENCE_ON_PRC_BASE => {
            Ok(ReferenceData::PrcBase(read_ref_on_prc_base(reader, ctx)?))
        }
        prc_type::MISC_REFERENCE_ON_TOPOLOGY => {
            Ok(ReferenceData::Topology(read_ref_on_topology(reader, ctx)?))
        }
        other => Err(BitError::invalid(
            start,
            format!("expected reference 205/206, got {other}"),
        )),
    }
}

/// Reads `PRC_TYPE_MISC_EntityReference` (`203`).
pub(crate) fn read_entity_reference(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<EntityReference, BitError> {
    expect_tag(reader, prc_type::MISC_ENTITY_REFERENCE)?;
    let base = read_base_with_graphics(reader, ctx)?;
    let biased_index_local_coordinate_system = reader.read_u32()?;
    let reference = if reader.read_bool()? {
        Some(read_reference_data(reader, ctx)?)
    } else {
        None
    };
    ctx.eval_schema(reader, prc_type::MISC_ENTITY_REFERENCE)?;
    let user_data_bits = reader.read_user_data()?;
    Ok(EntityReference {
        base,
        biased_index_local_coordinate_system,
        reference,
        user_data_bits,
    })
}

/// Reads `PRC_TYPE_MISC_MarkupLinkedItem` (`204`).
pub(crate) fn read_markup_linked_item(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<MarkupLinkedItem, BitError> {
    expect_tag(reader, prc_type::MISC_MARKUP_LINKED_ITEM)?;
    let base = read_base_with_graphics(reader, ctx)?;
    let biased_index_local_coordinate_system = reader.read_u32()?;
    let reference = if reader.read_bool()? {
        Some(read_reference_data(reader, ctx)?)
    } else {
        None
    };
    let extended_reference = if reader.read_bool()? {
        Some(read_reference_data(reader, ctx)?)
    } else {
        None
    };
    let markup_shows_with_target = reader.read_bool()?;
    let markup_deletes_with_target = reader.read_bool()?;
    let leader_shows_with_target = reader.read_bool()?;
    let leader_deletes_with_target = reader.read_bool()?;
    ctx.eval_schema(reader, prc_type::MISC_MARKUP_LINKED_ITEM)?;
    let user_data_bits = reader.read_user_data()?;
    Ok(MarkupLinkedItem {
        base,
        biased_index_local_coordinate_system,
        reference,
        extended_reference,
        markup_follows_target: markup_shows_with_target || markup_deletes_with_target,
        leader_follows_target: leader_shows_with_target || leader_deletes_with_target,
        user_data_bits,
    })
}
