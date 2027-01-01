// SPDX-License-Identifier: Apache-2.0
//! ISO 14739-1 `FileStructureTree` (`304`) bitstream reader covering parts,
//! product occurrences, filters, representation items, markups, leaders,
//! annotation sets, and views.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::common::expect_tag;
use crate::bits::{BitError, BitReader};
use crate::model::common::prc_type;
use crate::model::common::MAX_ENTITY_DEPTH;
use crate::model::globals::CoordinateSystemItem;
use crate::model::tree::{
    AnnotationEntity, EntityFilterItems, FileStructureInternal, FileStructureTree, Filter,
    LayerFilterItems, Leader, Markup, MarkupData, PartDefinition, ProductInformation,
    ProductOccurrence, ReferencesOfProductOccurrence, RepresentationItem, View,
};

use super::common::{
    read_base_with_graphics, read_bbox, read_content_prc_base, read_content_prc_ref_base,
    read_entity_reference, read_file_identifier, read_markup_linked_item, read_misc_transform,
    read_plane, read_ref_on_prc_base, read_ri_content, ReadCtx,
};
use super::globals::read_scene_display_parameters;

/// Reads a complete `PRC_TYPE_ASM_FileStructureTree` (`304`) section.
pub(crate) fn read_tree(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<FileStructureTree, BitError> {
    expect_tag(reader, prc_type::ASM_FILE_STRUCTURE_TREE)?;
    let base = read_content_prc_base(reader, ctx)?;

    let part_count = reader.read_length(1)?;
    let mut parts = ctx.alloc_vec(part_count, "PRC part definition")?;
    for _ in 0..part_count {
        parts.push(read_part_definition(reader, ctx)?);
    }

    let prod_count = reader.read_length(1)?;
    let mut products = ctx.alloc_vec(prod_count, "PRC product occurrence")?;
    for _ in 0..prod_count {
        products.push(read_product_occurrence(reader, ctx)?);
    }

    expect_tag(reader, prc_type::ASM_FILE_STRUCTURE)?;
    let fs_base = read_content_prc_base(reader, ctx)?;
    let next_available_index = reader.read_u32()?;
    let index_product_occurrence = reader.read_u32()?;
    ctx.eval_schema(reader, prc_type::ASM_FILE_STRUCTURE)?;
    let internal_data = FileStructureInternal {
        base: fs_base,
        next_available_index,
        index_product_occurrence,
    };

    ctx.eval_schema(reader, prc_type::ASM_FILE_STRUCTURE_TREE)?;
    let user_data_bits = reader.read_user_data()?;

    Ok(FileStructureTree {
        base,
        parts,
        products,
        internal_data,
        user_data_bits,
    })
}

fn read_filter(reader: &mut BitReader<'_>, ctx: &mut ReadCtx<'_, '_>) -> Result<Filter, BitError> {
    expect_tag(reader, prc_type::ASM_FILTER)?;
    let base = read_content_prc_ref_base(reader, ctx)?;
    let is_active = reader.read_bool()?;

    let layer_inc = reader.read_bool()?;
    let layer_count = reader.read_length(1)?;
    let mut layers = ctx.alloc_vec(layer_count, "PRC filter layer")?;
    for _ in 0..layer_count {
        layers.push(reader.read_u32()?);
    }

    let entity_inc = reader.read_bool()?;
    let entity_count = reader.read_length(1)?;
    let mut entities = ctx.alloc_vec(entity_count, "PRC filter entity")?;
    for _ in 0..entity_count {
        entities.push(read_entity_reference(reader, ctx)?);
    }

    ctx.eval_schema(reader, prc_type::ASM_FILTER)?;
    let user_data_bits = reader.read_user_data()?;
    Ok(Filter {
        base,
        is_active,
        layers: LayerFilterItems {
            is_inclusive: layer_inc,
            layers,
        },
        entities: EntityFilterItems {
            is_inclusive: entity_inc,
            entities,
        },
        user_data_bits,
    })
}

fn read_ri(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
    depth: usize,
) -> Result<RepresentationItem, BitError> {
    if depth > MAX_ENTITY_DEPTH {
        return Err(BitError::invalid(
            reader.bit_pos(),
            "representation item nesting depth exceeded",
        ));
    }
    let next_depth = depth
        .checked_add(1)
        .ok_or_else(|| BitError::invalid(reader.bit_pos(), "RI depth overflow"))?;
    let start = reader.bit_pos();
    let tag = reader.read_u32()?;
    let content = read_ri_content(reader, ctx)?;
    let item = match tag {
        prc_type::RI_REPRESENTATIONAL_ITEM => {
            let inner = Box::new(read_ri(reader, ctx, next_depth)?);
            ctx.eval_schema(reader, tag)?;
            let user_data_bits = reader.read_user_data()?;
            RepresentationItem::Wrapper {
                content,
                inner,
                user_data_bits,
            }
        }
        prc_type::RI_BREP_MODEL => {
            let exact_geometry = if reader.read_bool()? {
                Some((reader.read_u32()?, reader.read_u32()?))
            } else {
                None
            };
            let is_closed = reader.read_bool()?;
            ctx.eval_schema(reader, tag)?;
            let user_data_bits = reader.read_user_data()?;
            RepresentationItem::BrepModel {
                content,
                exact_geometry,
                is_closed,
                user_data_bits,
            }
        }
        prc_type::RI_CURVE => {
            let exact_geometry = if reader.read_bool()? {
                Some((reader.read_u32()?, reader.read_u32()?))
            } else {
                None
            };
            ctx.eval_schema(reader, tag)?;
            let user_data_bits = reader.read_user_data()?;
            RepresentationItem::Curve {
                content,
                exact_geometry,
                user_data_bits,
            }
        }
        prc_type::RI_DIRECTION => {
            let origin = if reader.read_bool()? {
                Some(reader.read_vec3()?)
            } else {
                None
            };
            let direction = reader.read_vec3()?;
            ctx.eval_schema(reader, tag)?;
            let user_data_bits = reader.read_user_data()?;
            RepresentationItem::Direction {
                content,
                origin,
                direction,
                user_data_bits,
            }
        }
        prc_type::RI_PLANE => {
            let exact_geometry = if reader.read_bool()? {
                Some((reader.read_u32()?, reader.read_u32()?))
            } else {
                None
            };
            ctx.eval_schema(reader, tag)?;
            let user_data_bits = reader.read_user_data()?;
            RepresentationItem::Plane {
                content,
                exact_geometry,
                user_data_bits,
            }
        }
        prc_type::RI_POINT_SET => {
            let count = reader.read_length(6)?;
            let mut points = ctx.alloc_vec(count, "PRC point-set point")?;
            for _ in 0..count {
                points.push(reader.read_vec3()?);
            }
            ctx.eval_schema(reader, tag)?;
            let user_data_bits = reader.read_user_data()?;
            RepresentationItem::PointSet {
                content,
                points,
                user_data_bits,
            }
        }
        prc_type::RI_POLY_BREP_MODEL => {
            let is_closed = reader.read_bool()?;
            ctx.eval_schema(reader, tag)?;
            let user_data_bits = reader.read_user_data()?;
            RepresentationItem::PolyBrepModel {
                content,
                is_closed,
                user_data_bits,
            }
        }
        prc_type::RI_POLY_WIRE => {
            ctx.eval_schema(reader, tag)?;
            let user_data_bits = reader.read_user_data()?;
            RepresentationItem::PolyWire {
                content,
                user_data_bits,
            }
        }
        prc_type::RI_SET => {
            let count = reader.read_length(1)?;
            let mut items = ctx.alloc_vec(count, "PRC RI set child")?;
            for _ in 0..count {
                items.push(read_ri(reader, ctx, next_depth)?);
            }
            ctx.eval_schema(reader, tag)?;
            let user_data_bits = reader.read_user_data()?;
            RepresentationItem::Set {
                content,
                items,
                user_data_bits,
            }
        }
        prc_type::RI_COORDINATE_SYSTEM => {
            let transform = read_misc_transform(reader, ctx)?;
            ctx.eval_schema(reader, tag)?;
            let user_data_bits = reader.read_user_data()?;
            RepresentationItem::CoordinateSystem(Box::new(CoordinateSystemItem {
                item_content: content,
                transform,
                user_data_bits,
            }))
        }
        other => {
            return Err(BitError::invalid(
                start,
                format!("unknown representation item type {other}"),
            ));
        }
    };
    Ok(item)
}

fn read_leader(reader: &mut BitReader<'_>, ctx: &mut ReadCtx<'_, '_>) -> Result<Leader, BitError> {
    expect_tag(reader, prc_type::MKP_LEADER)?;
    let base = read_base_with_graphics(reader, ctx)?;
    let first_linked_item = if reader.read_bool()? {
        Some(read_ref_on_prc_base(reader, ctx)?)
    } else {
        None
    };
    let second_linked_item = if reader.read_bool()? {
        Some(read_ref_on_prc_base(reader, ctx)?)
    } else {
        None
    };
    let biased_index_tessellation = reader.read_u32()?;
    ctx.eval_schema(reader, prc_type::MKP_LEADER)?;
    let user_data_bits = reader.read_user_data()?;
    Ok(Leader {
        base,
        first_linked_item,
        second_linked_item,
        biased_index_tessellation,
        user_data_bits,
    })
}

fn read_markup(reader: &mut BitReader<'_>, ctx: &mut ReadCtx<'_, '_>) -> Result<Markup, BitError> {
    expect_tag(reader, prc_type::MKP_MARKUP)?;
    let base = read_base_with_graphics(reader, ctx)?;
    let kind = reader.read_u32()?;
    let subtype = reader.read_u32()?;
    let li_count = reader.read_length(1)?;
    let mut linked_items = ctx.alloc_vec(li_count, "PRC markup linked item")?;
    for _ in 0..li_count {
        linked_items.push(read_ref_on_prc_base(reader, ctx)?);
    }
    let ld_count = reader.read_length(1)?;
    let mut leaders = ctx.alloc_vec(ld_count, "PRC markup leader ref")?;
    for _ in 0..ld_count {
        leaders.push(read_ref_on_prc_base(reader, ctx)?);
    }
    let biased_index_tessellation = reader.read_u32()?;
    ctx.eval_schema(reader, prc_type::MKP_MARKUP)?;
    let user_data_bits = reader.read_user_data()?;
    Ok(Markup {
        base,
        kind,
        subtype,
        linked_items,
        leaders,
        biased_index_tessellation,
        user_data_bits,
    })
}

pub(super) fn read_annotation_entity(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
    depth: usize,
) -> Result<AnnotationEntity, BitError> {
    if depth > MAX_ENTITY_DEPTH {
        return Err(BitError::invalid(
            reader.bit_pos(),
            "annotation set nesting depth exceeded",
        ));
    }
    let next_depth = depth
        .checked_add(1)
        .ok_or_else(|| BitError::invalid(reader.bit_pos(), "annotation depth overflow"))?;
    let start = reader.bit_pos();
    let tag = reader.read_u32()?;
    let base = read_base_with_graphics(reader, ctx)?;
    let entity = match tag {
        prc_type::MKP_ANNOTATION_ITEM => {
            let markup_ref = read_ref_on_prc_base(reader, ctx)?;
            ctx.eval_schema(reader, tag)?;
            let user_data_bits = reader.read_user_data()?;
            AnnotationEntity::Item {
                base,
                markup_ref,
                user_data_bits,
            }
        }
        prc_type::MKP_ANNOTATION_SET => {
            let count = reader.read_length(1)?;
            let mut entities = ctx.alloc_vec(count, "PRC annotation set child")?;
            for _ in 0..count {
                entities.push(read_annotation_entity(reader, ctx, next_depth)?);
            }
            ctx.eval_schema(reader, tag)?;
            let user_data_bits = reader.read_user_data()?;
            AnnotationEntity::Set {
                base,
                entities,
                user_data_bits,
            }
        }
        prc_type::MKP_ANNOTATION_REFERENCE => {
            let count = reader.read_length(1)?;
            let mut linked_items = ctx.alloc_vec(count, "PRC annotation ref link")?;
            for _ in 0..count {
                linked_items.push(read_ref_on_prc_base(reader, ctx)?);
            }
            ctx.eval_schema(reader, tag)?;
            let user_data_bits = reader.read_user_data()?;
            AnnotationEntity::Reference {
                base,
                linked_items,
                user_data_bits,
            }
        }
        other => {
            return Err(BitError::invalid(
                start,
                format!("unknown annotation entity type {other}"),
            ));
        }
    };
    Ok(entity)
}

fn read_markup_data(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<MarkupData, BitError> {
    let li_count = reader.read_length(1)?;
    let mut linked_items = ctx.alloc_vec(li_count, "PRC linked item")?;
    for _ in 0..li_count {
        linked_items.push(read_markup_linked_item(reader, ctx)?);
    }
    let ld_count = reader.read_length(1)?;
    let mut leaders = ctx.alloc_vec(ld_count, "PRC leader")?;
    for _ in 0..ld_count {
        leaders.push(read_leader(reader, ctx)?);
    }
    let mk_count = reader.read_length(1)?;
    let mut markups = ctx.alloc_vec(mk_count, "PRC markup")?;
    for _ in 0..mk_count {
        markups.push(read_markup(reader, ctx)?);
    }
    let ae_count = reader.read_length(1)?;
    let mut annotation_entities = ctx.alloc_vec(ae_count, "PRC annotation entity")?;
    for _ in 0..ae_count {
        annotation_entities.push(read_annotation_entity(reader, ctx, 0)?);
    }
    Ok(MarkupData {
        linked_items,
        leaders,
        markups,
        annotation_entities,
    })
}

fn read_view(reader: &mut BitReader<'_>, ctx: &mut ReadCtx<'_, '_>) -> Result<View, BitError> {
    expect_tag(reader, prc_type::MKP_VIEW)?;
    let base = read_base_with_graphics(reader, ctx)?;
    let annot_count = reader.read_length(1)?;
    let mut annotations = ctx.alloc_vec(annot_count, "PRC view annotation ref")?;
    for _ in 0..annot_count {
        annotations.push(read_ref_on_prc_base(reader, ctx)?);
    }
    let annotation_plane = read_plane(reader, ctx)?;
    let scene_display_parameters = if ctx.authoring_version >= 7046 && reader.read_bool()? {
        Some(read_scene_display_parameters(reader, ctx)?)
    } else {
        None
    };
    let for_annotations = if ctx.authoring_version >= 7309 {
        Some(reader.read_bool()?)
    } else {
        None
    };
    let (is_default, is_direction, linked_items, filters) = if ctx.authoring_version >= 8016 {
        let def = reader.read_bool()?;
        let dir = reader.read_bool()?;
        let li_count = reader.read_length(1)?;
        let mut linked = ctx.alloc_vec(li_count, "PRC view linked item")?;
        for _ in 0..li_count {
            linked.push(read_ref_on_prc_base(reader, ctx)?);
        }
        let f_count = reader.read_length(1)?;
        let mut flt = ctx.alloc_vec(f_count, "PRC view filter")?;
        for _ in 0..f_count {
            flt.push(read_filter(reader, ctx)?);
        }
        (Some(def), Some(dir), linked, flt)
    } else {
        (None, None, Vec::new(), Vec::new())
    };
    ctx.eval_schema(reader, prc_type::MKP_VIEW)?;
    let user_data_bits = reader.read_user_data()?;
    Ok(View {
        base,
        annotations,
        annotation_plane,
        scene_display_parameters,
        for_annotations,
        is_default,
        is_direction,
        linked_items,
        filters,
        user_data_bits,
    })
}

fn read_part_definition(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<PartDefinition, BitError> {
    expect_tag(reader, prc_type::ASM_PART_DEFINITION)?;
    let base = read_base_with_graphics(reader, ctx)?;
    let bounding_box = read_bbox(reader)?;
    let ri_count = reader.read_length(1)?;
    let mut representation_items = ctx.alloc_vec(ri_count, "PRC representation item")?;
    for _ in 0..ri_count {
        representation_items.push(read_ri(reader, ctx, 0)?);
    }
    let markups = read_markup_data(reader, ctx)?;
    let view_count = reader.read_length(1)?;
    let mut views = ctx.alloc_vec(view_count, "PRC part view")?;
    for _ in 0..view_count {
        views.push(read_view(reader, ctx)?);
    }
    ctx.eval_schema(reader, prc_type::ASM_PART_DEFINITION)?;
    let user_data_bits = reader.read_user_data()?;
    Ok(PartDefinition {
        base,
        bounding_box,
        representation_items,
        markups,
        views,
        user_data_bits,
    })
}

fn read_product_occurrence(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<ProductOccurrence, BitError> {
    expect_tag(reader, prc_type::ASM_PRODUCT_OCCURRENCE)?;
    let base = read_base_with_graphics(reader, ctx)?;

    let biased_index_part = reader.read_u32()?;
    let biased_index_prototype = reader.read_u32()?;
    let prototype_file_id = if biased_index_prototype != 0 {
        Some(read_file_identifier(reader)?)
    } else {
        None
    };
    let biased_index_external_data = reader.read_u32()?;
    let external_data_file_id = if biased_index_external_data != 0 {
        Some(read_file_identifier(reader)?)
    } else {
        None
    };
    let child_count = reader.read_length(1)?;
    let mut child_occurrence_indices = ctx.alloc_vec(child_count, "PRC child occurrence")?;
    for _ in 0..child_count {
        child_occurrence_indices.push(reader.read_u32()?);
    }
    let references = ReferencesOfProductOccurrence {
        biased_index_part,
        biased_index_prototype,
        prototype_file_id,
        biased_index_external_data,
        external_data_file_id,
        child_occurrence_indices,
    };

    let product_behavior = reader.read_i8()?;
    let product_information = ProductInformation {
        unit_from_cad_file: reader.read_bool()?,
        unit: reader.read_double()?,
        flags: reader.read_i8()?,
        product_load_status: reader.read_i32()?,
    };
    let location = if reader.read_bool()? {
        Some(read_misc_transform(reader, ctx)?)
    } else {
        None
    };
    let er_count = reader.read_length(1)?;
    let mut entity_references = ctx.alloc_vec(er_count, "PRC entity reference")?;
    for _ in 0..er_count {
        entity_references.push(read_entity_reference(reader, ctx)?);
    }
    let markups = read_markup_data(reader, ctx)?;
    let view_count = reader.read_length(1)?;
    let mut views = ctx.alloc_vec(view_count, "PRC occurrence view")?;
    for _ in 0..view_count {
        views.push(read_view(reader, ctx)?);
    }
    let entity_filter = if reader.read_bool()? {
        Some(read_filter(reader, ctx)?)
    } else {
        None
    };
    let df_count = reader.read_length(1)?;
    let mut display_filters = ctx.alloc_vec(df_count, "PRC display filter")?;
    for _ in 0..df_count {
        display_filters.push(read_filter(reader, ctx)?);
    }
    let sdp_count = reader.read_length(1)?;
    let mut scene_display_parameters = ctx.alloc_vec(sdp_count, "PRC scene display params")?;
    for _ in 0..sdp_count {
        scene_display_parameters.push(read_scene_display_parameters(reader, ctx)?);
    }
    ctx.eval_schema(reader, prc_type::ASM_PRODUCT_OCCURRENCE)?;
    let user_data_bits = reader.read_user_data()?;

    Ok(ProductOccurrence {
        base,
        references,
        product_behavior,
        product_information,
        location,
        entity_references,
        markups,
        views,
        entity_filter,
        display_filters,
        scene_display_parameters,
        user_data_bits,
    })
}
