// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{
    Appearance, AppearanceBinding, AppearancePrecedence, AppearanceTarget, BumpMap, TextureAssetId,
    TextureMap2d, TextureRef,
};

rewrite_record!(Appearance, []; {id, name, asset_guid, library_id, visual_guid, physical_token, schema, category, base_color, properties, textures, native_ref});
rewrite_record!(AppearanceBinding, []; {id, target, appearance, precedence, source_entity_id, object_type, visible, channels, native_ref});
rewrite_enum!(AppearanceTarget, []; {
    Body(field0),
    Occurrence(field0),
    Definition(field0),
    Face(field0),
    Edge(field0),
    Vertex(field0),
    Surface(field0),
    Curve(field0),
    Point(field0),
    Tessellation(field0),
    TriangleGroup {tessellation, group},
    Record {arena, id},
    Unresolved,
});
rewrite_scalar!(AppearancePrecedence);
rewrite_enum!(TextureAssetId, []; {
    Guid(field0),
    Asset(field0),
});
rewrite_record!(BumpMap, []; {normal_map, depth, normal_scale});
rewrite_record!(TextureMap2d, []; {map_channel, uvw_source, u_offset, v_offset, u_scale, v_scale, rotation, repeat_u, repeat_v, real_world_offset_x, real_world_offset_y, real_world_scale_x, real_world_scale_y, coordinates});
rewrite_record!(TextureRef, []; {asset_guid, slot, schema, paths, urn, mapping, bump});
