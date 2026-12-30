// SPDX-License-Identifier: Apache-2.0
//! Single dispatch table mapping fixed DWG object types and class DXF names to
//! slice-owned parsers.
//!
//! Each handled object type appears once in [`TABLE`]. Any record without a
//! registered parser is counted by type name in [`DwgDatabase::unparsed_types`]
//! and reported via [`crate::loss::DwgLossCode::ObjectTypeUnparsed`].

use crate::bits::BitError;
use crate::model::{ControlKind, ControlTable, DictionaryEntry, ObjectPayload};
use crate::record::{is_control_fixed_type, CommonData, RecordStreams};

/// Parser callback returning an [`ObjectPayload`] for one framed record.
pub(crate) type RecordParser = fn(&mut RecordStreams<'_>) -> Result<ObjectPayload, BitError>;

/// One registration entry in the shared object dispatch table.
pub(crate) struct DispatchEntry {
    pub(crate) fixed_type: Option<u16>,
    pub(crate) dxf_name: Option<&'static str>,
    pub(crate) parse: RecordParser,
}

/// Complete deduplicated dispatch table for all object types decoded in this crate.
pub(crate) const TABLE: &[DispatchEntry] = &[
    // Base control tables and core database objects.
    DispatchEntry {
        fixed_type: Some(0x30),
        dxf_name: Some("BLOCK_CONTROL"),
        parse: parse_control,
    },
    DispatchEntry {
        fixed_type: Some(0x32),
        dxf_name: Some("LAYER_CONTROL"),
        parse: parse_control,
    },
    DispatchEntry {
        fixed_type: Some(0x34),
        dxf_name: Some("STYLE_CONTROL"),
        parse: parse_control,
    },
    DispatchEntry {
        fixed_type: Some(0x38),
        dxf_name: Some("LTYPE_CONTROL"),
        parse: parse_control,
    },
    DispatchEntry {
        fixed_type: Some(0x3C),
        dxf_name: Some("VIEW_CONTROL"),
        parse: parse_control,
    },
    DispatchEntry {
        fixed_type: Some(0x3E),
        dxf_name: Some("UCS_CONTROL"),
        parse: parse_control,
    },
    DispatchEntry {
        fixed_type: Some(0x40),
        dxf_name: Some("VPORT_CONTROL"),
        parse: parse_control,
    },
    DispatchEntry {
        fixed_type: Some(0x42),
        dxf_name: Some("APPID_CONTROL"),
        parse: parse_control,
    },
    DispatchEntry {
        fixed_type: Some(0x44),
        dxf_name: Some("DIMSTYLE_CONTROL"),
        parse: parse_control,
    },
    DispatchEntry {
        fixed_type: Some(0x46),
        dxf_name: Some("VX_CONTROL"),
        parse: parse_control,
    },
    DispatchEntry {
        fixed_type: Some(0x2A),
        dxf_name: Some("DICTIONARY"),
        parse: parse_dictionary,
    },
    DispatchEntry {
        fixed_type: Some(0x43),
        dxf_name: Some("APPID"),
        parse: crate::structure::metadata_objs::parse_appid,
    },
    DispatchEntry {
        fixed_type: Some(0x50),
        dxf_name: Some("PLACEHOLDER"),
        parse: parse_placeholder,
    },
    DispatchEntry {
        fixed_type: Some(0x4F),
        dxf_name: Some("XRECORD"),
        parse: crate::structure::metadata_objs::parse_xrecord,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("DICTIONARYVAR"),
        parse: parse_dictionaryvar,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDBDICTIONARYWDFLT"),
        parse: parse_dictionary_wdflt,
    },
    // Curves, polylines, helices, multilines, wipeouts, meshes, and hatches.
    DispatchEntry {
        fixed_type: Some(0x13),
        dxf_name: Some("LINE"),
        parse: crate::entities::curves::parse::parse_line,
    },
    DispatchEntry {
        fixed_type: Some(0x1B),
        dxf_name: Some("POINT"),
        parse: crate::entities::curves::parse::parse_point,
    },
    DispatchEntry {
        fixed_type: Some(0x28),
        dxf_name: Some("RAY"),
        parse: crate::entities::curves::parse::parse_ray,
    },
    DispatchEntry {
        fixed_type: Some(0x29),
        dxf_name: Some("XLINE"),
        parse: crate::entities::curves::parse::parse_xline,
    },
    DispatchEntry {
        fixed_type: Some(0x12),
        dxf_name: Some("CIRCLE"),
        parse: crate::entities::curves::parse::parse_circle,
    },
    DispatchEntry {
        fixed_type: Some(0x11),
        dxf_name: Some("ARC"),
        parse: crate::entities::curves::parse::parse_arc,
    },
    DispatchEntry {
        fixed_type: Some(0x23),
        dxf_name: Some("ELLIPSE"),
        parse: crate::entities::curves::parse::parse_ellipse,
    },
    DispatchEntry {
        fixed_type: Some(0x24),
        dxf_name: Some("SPLINE"),
        parse: crate::entities::curves::parse::parse_spline,
    },
    DispatchEntry {
        fixed_type: Some(0x4D),
        dxf_name: Some("LWPOLYLINE"),
        parse: crate::entities::curves::parse::parse_lwpolyline,
    },
    DispatchEntry {
        fixed_type: Some(0x0F),
        dxf_name: Some("POLYLINE_2D"),
        parse: crate::entities::curves::parse::parse_polyline_2d,
    },
    DispatchEntry {
        fixed_type: Some(0x10),
        dxf_name: Some("POLYLINE_3D"),
        parse: crate::entities::curves::parse::parse_polyline_3d,
    },
    DispatchEntry {
        fixed_type: Some(0x0A),
        dxf_name: Some("VERTEX_2D"),
        parse: crate::entities::curves::parse::parse_vertex_2d,
    },
    DispatchEntry {
        fixed_type: Some(0x0B),
        dxf_name: Some("VERTEX_3D"),
        parse: crate::entities::curves::parse::parse_vertex_3d,
    },
    DispatchEntry {
        fixed_type: Some(0x2F),
        dxf_name: Some("MLINE"),
        parse: crate::entities::curves::parse::parse_mline,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("HELIX"),
        parse: crate::entities::curves::parse::parse_helix,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("WIPEOUT"),
        parse: crate::entities::curves::parse::parse_wipeout,
    },
    DispatchEntry {
        fixed_type: Some(0x1C),
        dxf_name: Some("3DFACE"),
        parse: crate::entities::mesh::parse::parse_3dface,
    },
    DispatchEntry {
        fixed_type: Some(0x1F),
        dxf_name: Some("SOLID"),
        parse: crate::entities::mesh::parse::parse_solid,
    },
    DispatchEntry {
        fixed_type: Some(0x20),
        dxf_name: Some("TRACE"),
        parse: crate::entities::mesh::parse::parse_trace,
    },
    DispatchEntry {
        fixed_type: Some(0x1E),
        dxf_name: Some("POLYLINE_MESH"),
        parse: crate::entities::mesh::parse::parse_polyline_mesh,
    },
    DispatchEntry {
        fixed_type: Some(0x0C),
        dxf_name: Some("VERTEX_MESH"),
        parse: crate::entities::mesh::parse::parse_vertex_mesh,
    },
    DispatchEntry {
        fixed_type: Some(0x1D),
        dxf_name: Some("POLYLINE_PFACE"),
        parse: crate::entities::mesh::parse::parse_polyline_pface,
    },
    DispatchEntry {
        fixed_type: Some(0x0D),
        dxf_name: Some("VERTEX_PFACE"),
        parse: crate::entities::mesh::parse::parse_vertex_pface,
    },
    DispatchEntry {
        fixed_type: Some(0x0E),
        dxf_name: Some("VERTEX_PFACE_FACE"),
        parse: crate::entities::mesh::parse::parse_vertex_pface_face,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("MESH"),
        parse: crate::entities::mesh::parse::parse_mesh,
    },
    DispatchEntry {
        fixed_type: Some(0x4E),
        dxf_name: Some("HATCH"),
        parse: crate::entities::hatch::parse::parse_hatch,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("MPOLYGON"),
        parse: crate::entities::hatch::parse::parse_mpolygon,
    },
    // ACIS solids, regions, bodies, surfaces, history, and associative actions.
    DispatchEntry {
        fixed_type: Some(0x25),
        dxf_name: Some("REGION"),
        parse: crate::entities::solids::parser::parse_region,
    },
    DispatchEntry {
        fixed_type: Some(0x26),
        dxf_name: Some("3DSOLID"),
        parse: crate::entities::solids::parser::parse_3dsolid,
    },
    DispatchEntry {
        fixed_type: Some(0x27),
        dxf_name: Some("BODY"),
        parse: crate::entities::solids::parser::parse_body,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("SURFACE"),
        parse: crate::entities::solids::parser::parse_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("PLANESURFACE"),
        parse: crate::entities::solids::parser::parse_plane_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("EXTRUDEDSURFACE"),
        parse: crate::entities::solids::parser::parse_extruded_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("REVOLVEDSURFACE"),
        parse: crate::entities::solids::parser::parse_revolved_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("LOFTEDSURFACE"),
        parse: crate::entities::solids::parser::parse_lofted_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("SWEPTSURFACE"),
        parse: crate::entities::solids::parser::parse_swept_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("NURBSURFACE"),
        parse: crate::entities::solids::parser::parse_nurb_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_HISTORY_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_history,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_BOX_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_box,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_WEDGE_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_wedge,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_SPHERE_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_sphere,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_CYLINDER_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_cylinder,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_CONE_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_cone,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_PYRAMID_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_pyramid,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_TORUS_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_torus,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_BOOLEAN_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_boolean,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_FILLET_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_fillet,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_CHAMFER_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_chamfer,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_BREP_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_brep,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_EXTRUSION_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_extrusion,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_SWEEP_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_sweep,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_REVOLVE_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_revolve,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_LOFT_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_loft,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_SUBENT_COLOR_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_subent_color,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACSH_SUBENT_MATERIAL_CLASS"),
        parse: crate::entities::solids::history::parse_acsh_subent_material,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDBASSOCPLANESURFACEACTIONBODY"),
        parse: crate::entities::solids::history::parse_assoc_plane_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDBASSOCEXTRUDEDSURFACEACTIONBODY"),
        parse: crate::entities::solids::history::parse_assoc_extruded_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDBASSOCREVOLVEDSURFACEACTIONBODY"),
        parse: crate::entities::solids::history::parse_assoc_revolved_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDBASSOCLOFTEDSURFACEACTIONBODY"),
        parse: crate::entities::solids::history::parse_assoc_lofted_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDBASSOCSWEPTSURFACEACTIONBODY"),
        parse: crate::entities::solids::history::parse_assoc_swept_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDBASSOCNETWORKSURFACEACTIONBODY"),
        parse: crate::entities::solids::history::parse_assoc_network_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDBASSOCPATCHSURFACEACTIONBODY"),
        parse: crate::entities::solids::history::parse_assoc_patch_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDBASSOCOFFSETSURFACEACTIONBODY"),
        parse: crate::entities::solids::history::parse_assoc_offset_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDBASSOCFILLETSURFACEACTIONBODY"),
        parse: crate::entities::solids::history::parse_assoc_fillet_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDBASSOCBLENDSURFACEACTIONBODY"),
        parse: crate::entities::solids::history::parse_assoc_blend_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDBASSOCTRIMSURFACEACTIONBODY"),
        parse: crate::entities::solids::history::parse_assoc_trim_surface,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDBASSOCEXTENDSURFACEACTIONBODY"),
        parse: crate::entities::solids::history::parse_assoc_extend_surface,
    },
    // Structure: blocks, inserts, layers, groups, layouts, views, UCS, geo.
    DispatchEntry {
        fixed_type: Some(0x31),
        dxf_name: Some("BLOCK_HEADER"),
        parse: crate::structure::blocks::parse_block_header,
    },
    DispatchEntry {
        fixed_type: Some(0x04),
        dxf_name: Some("BLOCK"),
        parse: crate::structure::blocks::parse_block,
    },
    DispatchEntry {
        fixed_type: Some(0x05),
        dxf_name: Some("ENDBLK"),
        parse: |rec| Ok(crate::structure::blocks::parse_endblk(rec)),
    },
    DispatchEntry {
        fixed_type: Some(0x06),
        dxf_name: Some("SEQEND"),
        parse: |rec| Ok(crate::structure::blocks::parse_seqend(rec)),
    },
    DispatchEntry {
        fixed_type: Some(0x07),
        dxf_name: Some("INSERT"),
        parse: crate::structure::blocks::parse_insert,
    },
    DispatchEntry {
        fixed_type: Some(0x08),
        dxf_name: Some("MINSERT"),
        parse: crate::structure::blocks::parse_minsert,
    },
    DispatchEntry {
        fixed_type: Some(0x03),
        dxf_name: Some("ATTDEF"),
        parse: crate::structure::blocks::parse_attdef,
    },
    DispatchEntry {
        fixed_type: Some(0x02),
        dxf_name: Some("ATTRIB"),
        parse: crate::structure::blocks::parse_attrib,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDB_BLOCKREPRESENTATION_DATA"),
        parse: crate::structure::blocks::parse_block_representation,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDB_DYNAMICBLOCKPURGEPREVENTER_VERSION"),
        parse: crate::structure::blocks::parse_dynamic_block_purge_preventer,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACAD_EVALUATION_GRAPH"),
        parse: crate::structure::blocks::parse_evaluation_graph,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("EVALUATION_GRAPH"),
        parse: crate::structure::blocks::parse_evaluation_graph,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACDB_DYNAMICBLOCKPROXYNODE"),
        parse: crate::structure::blocks::parse_dynamic_block_proxy_node,
    },
    DispatchEntry {
        fixed_type: Some(0x33),
        dxf_name: Some("LAYER"),
        parse: crate::structure::layers::parse_layer,
    },
    DispatchEntry {
        fixed_type: Some(0x48),
        dxf_name: Some("GROUP"),
        parse: crate::structure::layers::parse_group,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("SORTENTSTABLE"),
        parse: crate::structure::layers::parse_sortents_table,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("IDBUFFER"),
        parse: crate::structure::layers::parse_id_buffer,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("LAYER_INDEX"),
        parse: crate::structure::layers::parse_layer_index,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("LAYER_FILTER"),
        parse: crate::structure::layers::parse_layer_filter,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("SPATIAL_FILTER"),
        parse: crate::structure::layers::parse_spatial_filter,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("SPATIAL_INDEX"),
        parse: crate::structure::layers::parse_spatial_index,
    },
    DispatchEntry {
        fixed_type: Some(0x22),
        dxf_name: Some("VIEWPORT"),
        parse: crate::structure::layouts::parse_viewport,
    },
    DispatchEntry {
        fixed_type: Some(0x3D),
        dxf_name: Some("VIEW"),
        parse: crate::structure::layouts::parse_view,
    },
    DispatchEntry {
        fixed_type: Some(0x3F),
        dxf_name: Some("UCS"),
        parse: crate::structure::layouts::parse_ucs,
    },
    DispatchEntry {
        fixed_type: Some(0x41),
        dxf_name: Some("VPORT"),
        parse: crate::structure::layouts::parse_vport,
    },
    DispatchEntry {
        fixed_type: Some(0x47),
        dxf_name: Some("VX_TABLE_RECORD"),
        parse: crate::structure::layouts::parse_vx,
    },
    DispatchEntry {
        fixed_type: Some(0x52),
        dxf_name: Some("LAYOUT"),
        parse: crate::structure::layouts::parse_layout,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("PLOTSETTINGS"),
        parse: crate::structure::layouts::parse_plotsettings,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("GEODATA"),
        parse: crate::structure::layouts::parse_geodata,
    },
    // Annotations: texts, styles, dimensions, leaders, tolerances, tables.
    DispatchEntry {
        fixed_type: Some(0x01),
        dxf_name: Some("TEXT"),
        parse: crate::entities::notes::text::parse_text,
    },
    DispatchEntry {
        fixed_type: Some(0x2C),
        dxf_name: Some("MTEXT"),
        parse: crate::entities::notes::text::parse_mtext,
    },
    DispatchEntry {
        fixed_type: Some(0x35),
        dxf_name: Some("STYLE"),
        parse: crate::entities::notes::text::parse_style,
    },
    DispatchEntry {
        fixed_type: Some(0x45),
        dxf_name: Some("DIMSTYLE"),
        parse: crate::entities::notes::dimensions::parse_dimstyle,
    },
    DispatchEntry {
        fixed_type: Some(0x14),
        dxf_name: Some("DIMENSION_ORDINATE"),
        parse: crate::entities::notes::dimensions::parse_dimension_ordinate,
    },
    DispatchEntry {
        fixed_type: Some(0x15),
        dxf_name: Some("DIMENSION_LINEAR"),
        parse: crate::entities::notes::dimensions::parse_dimension_linear,
    },
    DispatchEntry {
        fixed_type: Some(0x16),
        dxf_name: Some("DIMENSION_ALIGNED"),
        parse: crate::entities::notes::dimensions::parse_dimension_aligned,
    },
    DispatchEntry {
        fixed_type: Some(0x17),
        dxf_name: Some("DIMENSION_ANG3PT"),
        parse: crate::entities::notes::dimensions::parse_dimension_ang3pt,
    },
    DispatchEntry {
        fixed_type: Some(0x18),
        dxf_name: Some("DIMENSION_ANG2LN"),
        parse: crate::entities::notes::dimensions::parse_dimension_ang2ln,
    },
    DispatchEntry {
        fixed_type: Some(0x19),
        dxf_name: Some("DIMENSION_RADIUS"),
        parse: crate::entities::notes::dimensions::parse_dimension_radius,
    },
    DispatchEntry {
        fixed_type: Some(0x1A),
        dxf_name: Some("DIMENSION_DIAMETER"),
        parse: crate::entities::notes::dimensions::parse_dimension_diameter,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("LARGE_RADIAL_DIMENSION"),
        parse: crate::entities::notes::dimensions::parse_large_radial_dimension,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ARC_DIMENSION"),
        parse: crate::entities::notes::dimensions::parse_arc_dimension,
    },
    DispatchEntry {
        fixed_type: Some(0x2D),
        dxf_name: Some("LEADER"),
        parse: crate::entities::notes::leaders::parse_leader,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("MULTILEADER"),
        parse: crate::entities::notes::leaders::parse_multileader,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("MLEADERSTYLE"),
        parse: crate::entities::notes::leaders::parse_mleaderstyle,
    },
    DispatchEntry {
        fixed_type: Some(0x2E),
        dxf_name: Some("TOLERANCE"),
        parse: crate::entities::notes::leaders::parse_tolerance,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ACAD_TABLE"),
        parse: crate::entities::notes::tables::parse_table,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("TABLECONTENT"),
        parse: crate::entities::notes::tables::parse_tablecontent,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("TABLEGEOMETRY"),
        parse: crate::entities::notes::tables::parse_tablegeometry,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("TABLESTYLE"),
        parse: crate::entities::notes::tables::parse_tablestyle,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("CELLSTYLEMAP"),
        parse: crate::entities::notes::tables::parse_cellstylemap,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("DIMASSOC"),
        parse: crate::entities::notes::dimensions::parse_dimassoc,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("FIELD"),
        parse: crate::entities::notes::text::parse_field,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("FIELDLIST"),
        parse: crate::entities::notes::text::parse_fieldlist,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("RTEXT"),
        parse: crate::entities::notes::text::parse_rtext,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("ARCALIGNEDTEXT"),
        parse: crate::entities::notes::text::parse_arcalignedtext,
    },
    // Looks: linetypes, colors, materials, styles, lights, images, underlays, clouds.
    DispatchEntry {
        fixed_type: Some(0x39),
        dxf_name: Some("LTYPE"),
        parse: crate::looks::parse::parse_ltype,
    },
    DispatchEntry {
        fixed_type: Some(0x21),
        dxf_name: Some("SHAPE"),
        parse: crate::looks::parse::parse_shape,
    },
    DispatchEntry {
        fixed_type: Some(0x2B),
        dxf_name: Some("OLEFRAME"),
        parse: crate::looks::parse::parse_oleframe,
    },
    DispatchEntry {
        fixed_type: Some(0x4A),
        dxf_name: Some("OLE2FRAME"),
        parse: crate::looks::parse::parse_ole2frame,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("CAMERA"),
        parse: crate::looks::parse::parse_camera,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("DBCOLOR"),
        parse: crate::looks::parse::parse_dbcolor,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("MATERIAL"),
        parse: crate::looks::parse::parse_material,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("VISUALSTYLE"),
        parse: crate::looks::parse::parse_visualstyle,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("LIGHT"),
        parse: crate::looks::parse::parse_light,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("LIGHTLIST"),
        parse: crate::looks::parse::parse_lightlist,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("SUN"),
        parse: crate::looks::parse::parse_sun,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("SUNSTUDY"),
        parse: crate::looks::parse::parse_sunstudy,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("IMAGE"),
        parse: crate::looks::parse::parse_image,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("IMAGEDEF"),
        parse: crate::looks::parse::parse_imagedef,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("IMAGEDEF_REACTOR"),
        parse: crate::looks::parse::parse_imagedef_reactor,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("RASTERVARIABLES"),
        parse: crate::looks::parse::parse_rastervariables,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("WIPEOUTVARIABLES"),
        parse: crate::looks::parse::parse_wipeoutvariables,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("PDFDEFINITION"),
        parse: crate::looks::parse::parse_pdfdefinition,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("DWFDEFINITION"),
        parse: crate::looks::parse::parse_dwfdefinition,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("DGNDEFINITION"),
        parse: crate::looks::parse::parse_dgndefinition,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("PDFUNDERLAY"),
        parse: crate::looks::parse::parse_pdfunderlay,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("DWFUNDERLAY"),
        parse: crate::looks::parse::parse_dwfunderlay,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("DGNUNDERLAY"),
        parse: crate::looks::parse::parse_dgnunderlay,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("RENDERSETTINGS"),
        parse: crate::looks::parse::parse_rendersettings,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("MENTALRAYRENDERSETTINGS"),
        parse: crate::looks::parse::parse_mentalray_rendersettings,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("RAPIDRTRENDERSETTINGS"),
        parse: crate::looks::parse::parse_rapidrt_rendersettings,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("RENDERENVIRONMENT"),
        parse: crate::looks::parse::parse_renderenvironment,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("RENDERGLOBAL"),
        parse: crate::looks::parse::parse_renderglobal,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("RENDERENTRY"),
        parse: crate::looks::parse::parse_renderentry,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("SOLID_BACKGROUND"),
        parse: crate::looks::parse::parse_solid_background,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("GRADIENT_BACKGROUND"),
        parse: crate::looks::parse::parse_gradient_background,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("IMAGE_BACKGROUND"),
        parse: crate::looks::parse::parse_image_background,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("GROUND_PLANE_BACKGROUND"),
        parse: crate::looks::parse::parse_ground_plane_background,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("SKYLIGHT_BACKGROUND"),
        parse: crate::looks::parse::parse_skylight_background,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("IBL_BACKGROUND"),
        parse: crate::looks::parse::parse_ibl_background,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("POINTCLOUD"),
        parse: crate::looks::parse::parse_pointcloud,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("POINTCLOUDEX"),
        parse: crate::looks::parse::parse_pointcloudex,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("POINTCLOUDDEF"),
        parse: crate::looks::parse::parse_pointclouddef,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("POINTCLOUDDEFEX"),
        parse: crate::looks::parse::parse_pointclouddefex,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("POINTCLOUDDEF_REACTOR"),
        parse: crate::looks::parse::parse_pointcloud_reactor,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("POINTCLOUDDEF_REACTOR_EX"),
        parse: crate::looks::parse::parse_pointcloud_reactor,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("POINTCLOUDCOLORMAP"),
        parse: crate::looks::parse::parse_pointcloud_colormap,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("GEOMAPIMAGE"),
        parse: crate::looks::parse::parse_geomapimage,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("NAVISWORKSMODEL"),
        parse: crate::looks::parse::parse_navisworksmodel,
    },
    DispatchEntry {
        fixed_type: None,
        dxf_name: Some("NAVISWORKSMODELDEF"),
        parse: crate::looks::parse::parse_navisworksmodeldef,
    },
    // Proxies.
    DispatchEntry {
        fixed_type: Some(0x1F2),
        dxf_name: Some("PROXY_ENTITY"),
        parse: crate::proxy::parse_proxy_entity,
    },
    DispatchEntry {
        fixed_type: Some(0x1F3),
        dxf_name: Some("PROXY_OBJECT"),
        parse: crate::proxy::parse_proxy_object,
    },
];

/// Looks up a parser by fixed type code first, then by DXF class name.
pub(crate) fn lookup(type_code: u16, type_name: &str) -> Option<RecordParser> {
    if type_code < 500 {
        if let Some(entry) = TABLE.iter().find(|e| e.fixed_type == Some(type_code)) {
            return Some(entry.parse);
        }
    }
    TABLE
        .iter()
        .find(|e| e.dxf_name == Some(type_name))
        .map(|e| e.parse)
}

fn control_kind(type_code: u16) -> ControlKind {
    match type_code {
        0x30 => ControlKind::Block,
        0x32 => ControlKind::Layer,
        0x34 => ControlKind::Style,
        0x38 => ControlKind::Ltype,
        0x3C => ControlKind::View,
        0x3E => ControlKind::Ucs,
        0x40 => ControlKind::Vport,
        0x42 => ControlKind::AppId,
        0x44 => ControlKind::DimStyle,
        _ => ControlKind::Vx,
    }
}

fn parse_control(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let type_code = rec.type_code;
    if !is_control_fixed_type(type_code) {
        return Err(BitError::InvalidCode);
    }
    let uses_bs = matches!(type_code, 0x38 | 0x3E | 0x40 | 0x44 | 0x46);
    let num_entries = if uses_bs {
        u32::from(rec.data.read_bs()?)
    } else {
        rec.data.read_bl()?
    };
    let num_morehandles = if type_code == 0x44 && rec.version.is_at_least_r2000() {
        usize::from(rec.data.read_rc()?)
    } else {
        0
    };
    let count = cadmpeg_core::decode::index_from_u32(num_entries);
    if count > 262_144 {
        return Err(BitError::InvalidLength);
    }

    // Some minimal R13/R14 files leave control handle streams completely empty
    // (`bitsize == total_bits`) when no entries are stored.
    if count == 0 && rec.handles.remaining() == 0 && !rec.version.is_at_least_r2000() {
        return Ok(ObjectPayload::Control(ControlTable {
            handle: rec.common.handle(),
            kind: control_kind(type_code),
            entries: Vec::new(),
            extra_handles: Vec::new(),
        }));
    }

    // Control objects place owner, reactors, and xdic after num_entries.
    let owner_raw = rec.read_handle()?;
    let (reactors_len, is_xdic_missing) = match &rec.common {
        CommonData::Object(o) => (
            cadmpeg_core::decode::index_from_u32(o.num_reactors),
            o.is_xdic_missing,
        ),
        CommonData::Entity(e) => (
            cadmpeg_core::decode::index_from_u32(e.num_reactors),
            e.is_xdic_missing,
        ),
    };
    let mut reactors = Vec::with_capacity(reactors_len.min(16));
    for _ in 0..reactors_len {
        reactors.push(rec.read_handle()?);
    }
    let xdic = if is_xdic_missing {
        None
    } else {
        let h = rec.read_handle()?;
        (h != 0).then_some(h)
    };
    if let CommonData::Object(ref mut o) = rec.common {
        o.owner = (owner_raw != 0).then_some(owner_raw);
        o.reactors = reactors;
        o.xdic = xdic;
    }

    let mut entries = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        entries.push(rec.read_handle()?);
    }
    let mut extra_handles = Vec::new();
    match type_code {
        0x30 => {
            // BLOCK_CONTROL: model_space, paper_space
            extra_handles.push(rec.read_handle()?);
            extra_handles.push(rec.read_handle()?);
        }
        0x38 => {
            // LTYPE_CONTROL: byblock, bylayer
            extra_handles.push(rec.read_handle()?);
            extra_handles.push(rec.read_handle()?);
        }
        0x44 => {
            for _ in 0..num_morehandles {
                extra_handles.push(rec.read_handle()?);
            }
        }
        _ => {}
    }

    Ok(ObjectPayload::Control(ControlTable {
        handle: rec.common.handle(),
        kind: control_kind(type_code),
        entries,
        extra_handles,
    }))
}

pub(crate) fn parse_dictionary(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_dictionary_inner(rec, false)
}

fn parse_dictionary_wdflt(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_dictionary_inner(rec, true)
}

fn parse_dictionary_inner(
    rec: &mut RecordStreams<'_>,
    has_default: bool,
) -> Result<ObjectPayload, BitError> {
    let num_items = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if num_items > 262_144 {
        return Err(BitError::InvalidLength);
    }
    let (cloning, is_hard_owner) = if has_default || rec.version.is_at_least_r2000() {
        (rec.data.read_bs()?, rec.data.read_rc()? != 0)
    } else if rec.version == crate::dialect::DwgVersion::Ac1014 {
        (0, rec.data.read_rc()? != 0)
    } else {
        (0, false)
    };
    let mut entries = Vec::with_capacity(num_items.min(32));
    for _ in 0..num_items {
        let name = rec.read_string()?;
        let handle = rec.read_handle()?;
        entries.push((name, handle));
    }
    let default_handle = if has_default {
        Some(rec.read_handle()?)
    } else {
        None
    };
    Ok(ObjectPayload::Dictionary(Box::new(DictionaryEntry {
        handle: rec.common.handle(),
        is_hard_owner,
        cloning,
        entries,
        default_handle,
    })))
}

fn parse_placeholder(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    if rec.is_entity {
        return Err(BitError::InvalidCode);
    }
    Ok(ObjectPayload::Placeholder)
}

fn parse_dictionaryvar(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let schema = rec.data.read_rc()?;
    let value = rec.read_string()?;
    Ok(ObjectPayload::DictionaryVar { schema, value })
}

/// Estimates retained payload bytes for `ObjectPayload::Slice` variants so
/// `model` avoids importing `entities` or `proxy` directly.
pub(crate) fn estimate_slice_bytes(
    any: &dyn std::any::Any,
) -> Result<u64, cadmpeg_core::CodecError> {
    let overflow =
        || cadmpeg_core::CodecError::Malformed("DWG slice byte estimate overflow".into());
    let mul = |n: usize, w: u64| {
        cadmpeg_core::decode::u64_from_index(n)
            .checked_mul(w)
            .ok_or_else(overflow)
    };
    let add = |a: u64, b: u64| a.checked_add(b).ok_or_else(overflow);
    if let Some(s) = any.downcast_ref::<crate::entities::solids::parser::SolidEntityData>() {
        let len = match &s.acis {
            crate::entities::solids::parser::AcisPayload::SatV1(b)
            | crate::entities::solids::parser::AcisPayload::SabV2(b) => b.len(),
            crate::entities::solids::parser::AcisPayload::Empty
            | crate::entities::solids::parser::AcisPayload::ExternalAcDs => 0,
        };
        Ok(cadmpeg_core::decode::u64_from_index(len))
    } else if let Some(p) = any.downcast_ref::<crate::proxy::ProxyRecord>() {
        add(mul(p.objids.len(), 8)?, mul(p.dxf_groups.len(), 32)?)
    } else if let Some(lw) = any.downcast_ref::<crate::entities::curves::LwPolylineEntity>() {
        let a = add(mul(lw.points.len(), 16)?, mul(lw.bulges.len(), 8)?)?;
        add(a, mul(lw.widths.len(), 16)?)
    } else if let Some(sp) = any.downcast_ref::<crate::entities::curves::SplineEntity>() {
        match &sp.data {
            crate::entities::curves::SplineData::Control {
                knots,
                ctrl_pts,
                weights,
                ..
            } => {
                let a = add(mul(knots.len(), 8)?, mul(ctrl_pts.len(), 24)?)?;
                let w = weights.as_ref().map_or(0, Vec::len);
                add(a, mul(w, 8)?)
            }
            crate::entities::curves::SplineData::Fit { fit_pts, .. } => mul(fit_pts.len(), 24),
        }
    } else if let Some(m) = any.downcast_ref::<crate::entities::mesh::SubdMeshEntity>() {
        let a = add(mul(m.vertices.len(), 24)?, mul(m.faces.len(), 4)?)?;
        let b = add(mul(m.edges.len(), 8)?, mul(m.creases.len(), 8)?)?;
        add(a, b)
    } else if let Some(h) = any.downcast_ref::<crate::entities::hatch::HatchEntity>() {
        let mut total = 0_u64;
        for path in &h.paths {
            let kind_bytes = match &path.kind {
                crate::entities::hatch::HatchPathKind::Edges(edges) => mul(edges.len(), 48)?,
                crate::entities::hatch::HatchPathKind::Polyline { vertices, .. } => {
                    mul(vertices.len(), 24)?
                }
            };
            let p_bytes = add(add(64, mul(path.boundary_handles.len(), 8)?)?, kind_bytes)?;
            total = add(total, p_bytes)?;
        }
        Ok(total)
    } else if let Some(t) = any.downcast_ref::<crate::entities::notes::tables::TableData>() {
        mul(t.content.cells.len(), 64)
    } else if let Some(mt) = any.downcast_ref::<crate::entities::notes::text::MtextData>() {
        Ok(cadmpeg_core::decode::u64_from_index(mt.text.len()))
    } else if let Some(tx) = any.downcast_ref::<crate::entities::notes::text::TextData>() {
        Ok(cadmpeg_core::decode::u64_from_index(tx.text.len()))
    } else {
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{lookup, TABLE};

    #[test]
    fn dispatch_table_has_no_duplicate_keys() {
        let mut seen_fixed = BTreeSet::new();
        let mut seen_names = BTreeSet::new();
        for entry in TABLE {
            if let Some(code) = entry.fixed_type {
                assert!(
                    seen_fixed.insert(code),
                    "duplicate fixed type code 0x{code:x}"
                );
            }
            if let Some(name) = entry.dxf_name {
                assert!(seen_names.insert(name), "duplicate DXF name {name}");
            }
        }
        assert!(lookup(0x13, "LINE").is_some());
        assert!(lookup(0x26, "3DSOLID").is_some());
        assert!(lookup(0x31, "BLOCK_HEADER").is_some());
        assert!(lookup(0x01, "TEXT").is_some());
        assert!(lookup(0x39, "LTYPE").is_some());
        assert!(lookup(0x1F2, "PROXY_ENTITY").is_some());
        assert!(lookup(500, "WIPEOUT").is_some());
    }
}
