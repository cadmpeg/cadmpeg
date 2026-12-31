// SPDX-License-Identifier: Apache-2.0
//! VFF geometry, component definitions, instances, guides, and section planes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;
use std::num::NonZeroU64;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::model::{
    ArcParams, Curve, CurveKind, DefBehaviour, DefIdx, Definition, DefinitionKind, DiagnosticKind,
    Edge, EdgeUse, EntityRef, Face, GuideLine, GuidePoint, Instance, InstanceKind, Loop,
    SectionPlane, SectionPlaneIdx, SkpModel, SkpTransform, Span, UvMapping, Vertex, VertexIdx,
};

use super::super::tags::{
    TAG_ACTIVE_SECTION, TAG_ANNOTATION_BASE, TAG_ARC_CURVE, TAG_ARC_CURVES, TAG_ARC_FRAME,
    TAG_BEHAVIOUR_ALWAYS_FACE_CAM, TAG_BEHAVIOUR_CUTS_OPENING, TAG_BEHAVIOUR_IS_2D,
    TAG_BEHAVIOUR_NO_SCALE, TAG_BEHAVIOUR_SHADOWS_FACE_SUN, TAG_BEHAVIOUR_SNAP_TO, TAG_BOUNDS,
    TAG_COMPONENTS, TAG_CURVE, TAG_CURVES, TAG_CURVE_COUNT, TAG_CURVE_FIRST, TAG_CURVE_LAST,
    TAG_DEFINITION, TAG_DEF_BEHAVIOUR, TAG_DEF_CONTAINER, TAG_DEF_DESCRIPTION, TAG_DEF_GUID,
    TAG_DEF_INTERNAL, TAG_DEF_KIND, TAG_DEF_LIST, TAG_DEF_LOAD_TIME, TAG_DEF_NAME, TAG_DEF_PATH,
    TAG_DEF_SECTION, TAG_DEF_THUMBNAIL, TAG_DIMENSION, TAG_DIMENSIONS, TAG_DIM_RADIAL,
    TAG_DIM_RADIALS, TAG_DRAWING, TAG_EDGE, TAG_EDGES, TAG_EDGE_CURVE, TAG_EDGE_END,
    TAG_EDGE_START, TAG_EDGE_USE, TAG_EDGE_USE_ID, TAG_EDGE_USE_REVERSED, TAG_ENTITY_BASE,
    TAG_FACE, TAG_FACES, TAG_FACE_BACK_MATERIAL, TAG_FACE_LOOPS, TAG_FACE_PLANE, TAG_GROUP,
    TAG_GROUPS, TAG_GUIDE_ANCHOR, TAG_GUIDE_BODY, TAG_GUIDE_DISPLAY_LINE, TAG_GUIDE_LINE,
    TAG_GUIDE_LINES, TAG_GUIDE_POINT, TAG_GUIDE_POINTS, TAG_GUIDE_POSITION, TAG_GUIDE_STIPPLE,
    TAG_IMAGE, TAG_IMAGES, TAG_INSTANCE, TAG_INSTANCE_DEF_REF, TAG_INSTANCE_GUID,
    TAG_INSTANCE_NAME, TAG_INSTANCE_TRANSFORM, TAG_LOOP, TAG_LOOP_EDGES, TAG_POLYLINES,
    TAG_POLYLINE_ITEM, TAG_SECTION_NAME, TAG_SECTION_PLANE, TAG_SECTION_PLANES,
    TAG_SECTION_PLANE_EQ, TAG_SECTION_SYMBOL, TAG_TEXT, TAG_TEXTS, TAG_THUMBNAIL_PATH,
    TAG_THUMBNAIL_RECORD, TAG_THUMB_WRAP_A, TAG_THUMB_WRAP_PATH, TAG_VERTEX, TAG_VERTEX_POINT,
    TAG_VERTICES,
};
use super::super::tlv::{
    is_all_zero, read_f64_array, read_guid_16, read_u16_exact, read_u32_exact, read_utf8_charged,
    read_var_le_u64,
};

use super::{
    add_depth, DrawingHeader, PendingCurve, PendingEdge, PendingEdgeUse, PendingFace,
    PendingGuideRefs, PendingInstance, PendingSectionRefs, VffBuilder, ELLIPSE_RADIUS_REL_TOL,
};

impl VffBuilder {
    pub(super) fn parse_entities_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "root entities section") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp root entities")?;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "entities") {
            if tag == TAG_DEF_CONTAINER {
                self.parse_def_container(ctx, DefIdx::ROOT, val, add_depth(depth, 1)?)?;
            }
        }
        Ok(())
    }

    pub(super) fn parse_definitions_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "definitions section") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp definitions section")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "definitions") {
            if tag != TAG_DEF_SECTION {
                continue;
            }
            while let Some((lt, mut list)) = self.next_tlv(&mut val, "definition section") {
                if lt != TAG_DEF_LIST {
                    continue;
                }
                while let Some((dt, dval)) = self.next_tlv(&mut list, "definition list") {
                    if dt == TAG_DEFINITION {
                        self.parse_definition(ctx, dval, add_depth(depth, 3)?)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn parse_definition(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "definition") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp definition")?;
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<Definition>()),
            1,
            "skp definition",
        )?;
        let Some(def_idx) = DefIdx::from_usize(self.model.definitions.len()) else {
            self.model.push_diagnostic(
                DiagnosticKind::ResourceSkipped,
                "definition table exceeded u32 index limit",
                None,
            );
            return Ok(());
        };
        self.model
            .definitions
            .push(Definition::new(0, DefinitionKind::Component, ""));
        self.def_vertices.push(HashMap::new());

        let mut pending_container: Option<View<'_>> = None;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "definition") {
            let bytes = val.window();
            match tag {
                TAG_DEF_GUID => self.model.definitions[def_idx.index()].guid = read_guid_16(bytes),
                TAG_DEF_NAME => {
                    if let Some(s) = read_utf8_charged(ctx, bytes, &mut self.model, "skp def name")
                    {
                        self.model.definitions[def_idx.index()].name = s;
                    }
                }
                TAG_DEF_DESCRIPTION => {
                    if let Some(s) = read_utf8_charged(ctx, bytes, &mut self.model, "skp def desc")
                    {
                        self.model.definitions[def_idx.index()].description = s;
                    }
                }
                TAG_DEF_PATH => {
                    self.model.definitions[def_idx.index()].path =
                        read_utf8_charged(ctx, bytes, &mut self.model, "skp def path")
                            .filter(|s| !s.is_empty());
                }
                TAG_DEF_LOAD_TIME => {
                    self.model.definitions[def_idx.index()].load_time = read_u32_exact(bytes);
                }
                TAG_DEF_INTERNAL => {
                    self.model.definitions[def_idx.index()].internal =
                        bytes.first().is_some_and(|&b| b != 0);
                }
                TAG_DEF_KIND => {
                    if let Some(kind) = read_u32_exact(bytes) {
                        self.model.definitions[def_idx.index()].kind = match kind {
                            1 => DefinitionKind::Group,
                            2 => DefinitionKind::Image,
                            _ => DefinitionKind::Component,
                        };
                    }
                }
                TAG_DEF_BEHAVIOUR => {
                    self.model.definitions[def_idx.index()].behaviour =
                        self.parse_behaviour(ctx, val, add_depth(depth, 1)?)?;
                }
                TAG_DEF_THUMBNAIL => {
                    self.model.definitions[def_idx.index()].thumbnail_path =
                        self.parse_def_thumbnail_path(ctx, val, add_depth(depth, 1)?)?;
                }
                TAG_DEF_CONTAINER => pending_container = Some(val),
                0x1588 => {
                    self.note_unmapped("def", tag);
                }
                other => {
                    self.note_unmapped("def", other);
                }
            }
        }
        if let Some(container) = pending_container {
            self.parse_def_container(ctx, def_idx, container, add_depth(depth, 1)?)?;
        }
        let eid = self.model.definitions[def_idx.index()].entity_id;
        self.model.index_entity(eid, EntityRef::Definition(def_idx));
        Ok(())
    }

    fn parse_behaviour(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<DefBehaviour, CodecError> {
        if !self.enter_tlv_depth(depth, "definition behaviour") {
            return Ok(DefBehaviour::default());
        }
        let _d = ctx.enter_nested("skp definition behaviour")?;
        let mut out = DefBehaviour::default();
        while let Some((tag, val)) = self.next_tlv(&mut payload, "behaviour") {
            let bytes = val.window();
            match tag {
                TAG_BEHAVIOUR_SNAP_TO => out.snap_to = read_u32_exact(bytes).unwrap_or(0),
                TAG_BEHAVIOUR_NO_SCALE => out.no_scale_mask = read_u32_exact(bytes).unwrap_or(0),
                TAG_BEHAVIOUR_CUTS_OPENING => {
                    out.set_cuts_opening(bytes.first().is_some_and(|&b| b != 0));
                }
                TAG_BEHAVIOUR_IS_2D => out.set_is_2d(bytes.first().is_some_and(|&b| b != 0)),
                TAG_BEHAVIOUR_ALWAYS_FACE_CAM => {
                    out.set_always_face_camera(bytes.first().is_some_and(|&b| b != 0));
                }
                TAG_BEHAVIOUR_SHADOWS_FACE_SUN => {
                    out.set_shadows_face_sun(bytes.first().is_some_and(|&b| b != 0));
                }
                _ => {}
            }
        }
        Ok(out)
    }

    fn parse_def_thumbnail_path(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<Option<String>, CodecError> {
        if !self.enter_tlv_depth(depth, "def thumbnail") {
            return Ok(None);
        }
        let _d = ctx.enter_nested("skp def thumbnail")?;
        while let Some((tag, mut wrap)) = self.next_tlv(&mut payload, "def thumbnail") {
            if tag != TAG_THUMB_WRAP_A {
                continue;
            }
            while let Some((wt, mut path_wrap)) = self.next_tlv(&mut wrap, "def thumbnail wrap") {
                if wt != TAG_THUMB_WRAP_PATH {
                    continue;
                }
                while let Some((rt, mut rec)) = self.next_tlv(&mut path_wrap, "def thumbnail ref") {
                    if rt != TAG_THUMBNAIL_RECORD {
                        continue;
                    }
                    while let Some((pt, pval)) = self.next_tlv(&mut rec, "def thumbnail path") {
                        if pt == TAG_THUMBNAIL_PATH {
                            return Ok(read_utf8_charged(
                                ctx,
                                pval.window(),
                                &mut self.model,
                                "skp def thumbnail path",
                            )
                            .filter(|s| !s.is_empty()));
                        }
                    }
                }
            }
        }
        Ok(None)
    }

    fn parse_def_container(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "definition container") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp definition container")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "def container") {
            match tag {
                TAG_DRAWING => {
                    let hdr = self.parse_drawing_header(ctx, val, add_depth(depth, 1)?, None)?;
                    let def = &mut self.model.definitions[def_idx.index()];
                    if def_idx != DefIdx::ROOT && hdr.entity_id != 0 {
                        def.entity_id = hdr.entity_id;
                        def.persistent_id = NonZeroU64::new(hdr.entity_id);
                    }
                    def.attr_dicts = hdr.attr_dicts;
                }
                TAG_BOUNDS => {}
                TAG_ACTIVE_SECTION => {
                    if let Some(sec_id) = read_var_le_u64(val.window()) {
                        if self.pending_active_sections.contains_key(&def_idx)
                            || ctx
                                .admit_optional(
                                    u64_from_index(size_of::<(DefIdx, u64)>()),
                                    0,
                                    "skp active section",
                                )
                                .is_ok()
                        {
                            self.pending_active_sections.insert(def_idx, sec_id);
                        }
                    }
                }
                TAG_VERTICES => {
                    while let Some((vt, vval)) = self.next_tlv(&mut val, "vertices") {
                        if vt == TAG_VERTEX {
                            self.parse_vertex(ctx, def_idx, vval, add_depth(depth, 2)?)?;
                        }
                    }
                }
                TAG_EDGES => {
                    while let Some((et, eval)) = self.next_tlv(&mut val, "edges") {
                        if et == TAG_EDGE {
                            self.parse_edge(ctx, def_idx, eval, add_depth(depth, 2)?)?;
                        }
                    }
                }
                TAG_FACES => {
                    while let Some((ft, fval)) = self.next_tlv(&mut val, "faces") {
                        if ft == TAG_FACE {
                            self.parse_face(ctx, def_idx, fval, add_depth(depth, 2)?)?;
                        }
                    }
                }
                TAG_CURVES => {
                    while let Some((ct, cval)) = self.next_tlv(&mut val, "curves") {
                        if ct == TAG_CURVE {
                            self.parse_curve(
                                ctx,
                                def_idx,
                                cval,
                                CurveKind::Plain,
                                add_depth(depth, 2)?,
                            )?;
                        }
                    }
                }
                TAG_ARC_CURVES => {
                    while let Some((ct, cval)) = self.next_tlv(&mut val, "arc curves") {
                        if ct == TAG_ARC_CURVE {
                            self.parse_arc_curve(ctx, def_idx, cval, add_depth(depth, 2)?)?;
                        }
                    }
                }
                TAG_COMPONENTS => {
                    while let Some((it, ival)) = self.next_tlv(&mut val, "components") {
                        if it == TAG_INSTANCE {
                            self.parse_instance(
                                ctx,
                                def_idx,
                                InstanceKind::Component,
                                ival,
                                add_depth(depth, 2)?,
                            )?;
                        }
                    }
                }
                TAG_GROUPS => {
                    while let Some((gt, mut gval)) = self.next_tlv(&mut val, "groups") {
                        if gt == TAG_GROUP {
                            while let Some((it, ival)) = self.next_tlv(&mut gval, "group") {
                                if it == TAG_INSTANCE {
                                    self.parse_instance(
                                        ctx,
                                        def_idx,
                                        InstanceKind::Group,
                                        ival,
                                        add_depth(depth, 3)?,
                                    )?;
                                }
                            }
                        }
                    }
                }
                TAG_IMAGES => {
                    while let Some((imt, mut imval)) = self.next_tlv(&mut val, "images") {
                        if imt == TAG_IMAGE {
                            while let Some((it, ival)) = self.next_tlv(&mut imval, "image") {
                                if it == TAG_INSTANCE {
                                    self.parse_instance(
                                        ctx,
                                        def_idx,
                                        InstanceKind::Image,
                                        ival,
                                        add_depth(depth, 3)?,
                                    )?;
                                }
                            }
                        }
                    }
                }
                TAG_GUIDE_LINES => {
                    while let Some((gt, gval)) = self.next_tlv(&mut val, "guide lines") {
                        if gt == TAG_GUIDE_LINE {
                            self.parse_guide_line(ctx, def_idx, gval, add_depth(depth, 2)?)?;
                        }
                    }
                }
                TAG_GUIDE_POINTS => {
                    while let Some((gt, gval)) = self.next_tlv(&mut val, "guide points") {
                        if gt == TAG_GUIDE_POINT {
                            self.parse_guide_point(ctx, def_idx, gval, add_depth(depth, 2)?)?;
                        }
                    }
                }
                TAG_SECTION_PLANES => {
                    while let Some((st, sval)) = self.next_tlv(&mut val, "section planes") {
                        if st == TAG_SECTION_PLANE {
                            self.parse_section_plane(ctx, def_idx, sval, add_depth(depth, 2)?)?;
                        }
                    }
                }
                TAG_TEXTS => {
                    while let Some((tt, tval)) = self.next_tlv(&mut val, "texts") {
                        if tt == TAG_TEXT {
                            self.parse_text(ctx, def_idx, tval, add_depth(depth, 2)?)?;
                        }
                    }
                }
                TAG_DIMENSIONS => {
                    while let Some((dt, dval)) = self.next_tlv(&mut val, "dimensions") {
                        if dt == TAG_DIMENSION {
                            self.parse_dimension(ctx, def_idx, dval, add_depth(depth, 2)?)?;
                        }
                    }
                }
                TAG_DIM_RADIALS => {
                    while let Some((dt, dval)) = self.next_tlv(&mut val, "radial dimensions") {
                        if dt == TAG_DIM_RADIAL {
                            self.parse_radial_dimension(ctx, def_idx, dval, add_depth(depth, 2)?)?;
                        }
                    }
                }
                0x138E | 0x139E => {}
                0x139B => {
                    if val.window().len() > 12 {
                        self.note_unmapped("defc", tag);
                    }
                }
                0x139F => {
                    if !is_all_zero(val.window()) {
                        self.note_unmapped("defc", tag);
                    }
                }
                TAG_POLYLINES => {
                    let mut count = 0_u64;
                    let had_bytes = !val.is_empty();
                    let mut poly_list = val;
                    while let Some((pt, _)) = self.next_tlv(&mut poly_list, "polylines") {
                        if pt == TAG_POLYLINE_ITEM {
                            count = count.checked_add(1).ok_or_else(|| {
                                CodecError::malformed("skp polyline count overflow")
                            })?;
                        }
                    }
                    if count > 0 {
                        self.polyline3d_skipped = self
                            .polyline3d_skipped
                            .checked_add(count)
                            .ok_or_else(|| CodecError::malformed("skp polyline total overflow"))?;
                    } else if had_bytes {
                        self.note_unmapped("defc", tag);
                    }
                }
                0x139D | 0x13A4 => {
                    self.note_unmapped("defc", tag);
                }
                other => {
                    self.note_unmapped("defc", other);
                }
            }
        }
        Ok(())
    }

    fn parse_vertex(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "vertex") {
            return Ok(());
        }
        let mut eid = 0_u64;
        let mut pos: Option<[f64; 3]> = None;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "vertex") {
            match tag {
                TAG_ENTITY_BASE => {
                    let (id, _) = self.parse_entity_base(ctx, val, add_depth(depth, 1)?, None)?;
                    eid = id;
                }
                TAG_VERTEX_POINT => pos = read_f64_array::<3>(val.window()),
                _ => {}
            }
        }
        let Some(pos) = pos else {
            self.model.push_diagnostic(
                DiagnosticKind::MalformedRecord,
                "vertex missing position",
                (eid != 0).then_some(eid),
            );
            return Ok(());
        };
        SkpModel::charge_batch(ctx, u64_from_index(size_of::<Vertex>()), 1, "skp vertex")?;
        let def = &mut self.model.definitions[def_idx.index()];
        let Some(idx) = VertexIdx::from_usize(def.vertices.len()) else {
            self.model.push_diagnostic(
                DiagnosticKind::ResourceSkipped,
                "vertex table exceeded u32 index limit",
                (eid != 0).then_some(eid),
            );
            return Ok(());
        };
        def.vertices.push(Vertex {
            entity_id: eid,
            persistent_id: NonZeroU64::new(eid),
            pos,
        });
        if eid != 0 {
            self.def_vertices[def_idx.index()].insert(eid, idx);
            self.model
                .index_entity(eid, EntityRef::Vertex(def_idx, idx));
        }
        Ok(())
    }

    fn parse_edge(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "edge") {
            return Ok(());
        }
        let mut hdr = DrawingHeader::default();
        let mut start_vid: Option<u64> = None;
        let mut end_vid: Option<u64> = None;
        let mut curve_id: Option<u64> = None;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "edge") {
            match tag {
                TAG_DRAWING => {
                    hdr = self.parse_drawing_header(ctx, val, add_depth(depth, 1)?, None)?;
                }
                TAG_EDGE_START => start_vid = read_var_le_u64(val.window()),
                TAG_EDGE_END => end_vid = read_var_le_u64(val.window()),
                TAG_EDGE_CURVE => curve_id = read_var_le_u64(val.window()),
                _ => {}
            }
        }
        SkpModel::charge_batch(ctx, u64_from_index(size_of::<Edge>()), 1, "skp edge")?;
        self.pending_edges.push(PendingEdge {
            def: def_idx,
            entity_id: hdr.entity_id,
            start_vid,
            end_vid,
            curve_id,
            mat_id: hdr.mat_id,
            layer_id: hdr.layer_id,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        Ok(())
    }

    fn parse_face(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "face") {
            return Ok(());
        }
        SkpModel::charge_batch(ctx, u64_from_index(size_of::<Face>()), 1, "skp face")?;
        let mut hdr = DrawingHeader::default();
        let mut plane: Option<[f64; 4]> = None;
        let mut back_mat_id: Option<u64> = None;
        let mut uv_mappings: [Option<UvMapping>; 2] = [None, None];
        let mut loops: Vec<Vec<PendingEdgeUse>> = Vec::new();
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "face") {
            match tag {
                TAG_DRAWING => {
                    hdr = self.parse_drawing_header(
                        ctx,
                        val,
                        add_depth(depth, 1)?,
                        Some(&mut uv_mappings),
                    )?;
                }
                TAG_FACE_PLANE => plane = read_f64_array::<4>(val.window()),
                TAG_FACE_BACK_MATERIAL => back_mat_id = read_var_le_u64(val.window()),
                TAG_FACE_LOOPS => {
                    while let Some((lt, mut lval)) = self.next_tlv(&mut val, "face loops") {
                        if lt != TAG_LOOP {
                            continue;
                        }
                        if ctx
                            .admit_optional(u64_from_index(size_of::<Loop>()), 1, "skp loop")
                            .is_err()
                        {
                            self.model.push_diagnostic(
                                DiagnosticKind::ResourceSkipped,
                                "face loop exceeds decode budget",
                                (hdr.entity_id != 0).then_some(hdr.entity_id),
                            );
                            break;
                        }
                        let mut uses = Vec::new();
                        while let Some((et, mut eval)) = self.next_tlv(&mut lval, "loop") {
                            if et != TAG_LOOP_EDGES {
                                continue;
                            }
                            while let Some((ut, mut uval)) = self.next_tlv(&mut eval, "loop edges")
                            {
                                if ut != TAG_EDGE_USE {
                                    continue;
                                }
                                let mut eid: Option<u64> = None;
                                let mut rev = false;
                                while let Some((ft, fval)) = self.next_tlv(&mut uval, "edge use") {
                                    match ft {
                                        TAG_EDGE_USE_ID => eid = read_var_le_u64(fval.window()),
                                        TAG_EDGE_USE_REVERSED => {
                                            rev = fval.window().first().is_some_and(|&b| b != 0);
                                        }
                                        _ => {}
                                    }
                                }
                                if let Some(edge_id) = eid {
                                    if ctx
                                        .admit_optional(
                                            u64_from_index(size_of::<EdgeUse>()),
                                            1,
                                            "skp edge use",
                                        )
                                        .is_err()
                                    {
                                        self.model.push_diagnostic(
                                            DiagnosticKind::ResourceSkipped,
                                            "face loop edge use exceeds decode budget",
                                            (hdr.entity_id != 0).then_some(hdr.entity_id),
                                        );
                                        break;
                                    }
                                    uses.push(PendingEdgeUse {
                                        edge_id,
                                        reversed: rev,
                                    });
                                }
                            }
                        }
                        loops.push(uses);
                    }
                }
                other => {
                    self.note_unmapped("face", other);
                }
            }
        }
        let Some(plane) = plane else {
            self.model.push_diagnostic(
                DiagnosticKind::MalformedRecord,
                "face missing plane equation",
                (hdr.entity_id != 0).then_some(hdr.entity_id),
            );
            return Ok(());
        };
        self.pending_faces.push(PendingFace {
            def: def_idx,
            entity_id: hdr.entity_id,
            plane,
            loops,
            front_mat_id: hdr.mat_id,
            back_mat_id,
            uv_mappings,
            layer_id: hdr.layer_id,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        Ok(())
    }

    fn parse_curve(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        kind: CurveKind,
        depth: usize,
    ) -> Result<Option<usize>, CodecError> {
        if !self.enter_tlv_depth(depth, "curve") {
            return Ok(None);
        }
        let mut eid = 0_u64;
        let mut attr_dicts = Span::EMPTY;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "curve") {
            match tag {
                TAG_ENTITY_BASE => {
                    let (id, attrs) =
                        self.parse_entity_base(ctx, val, add_depth(depth, 1)?, None)?;
                    eid = id;
                    attr_dicts = attrs;
                }
                TAG_CURVE_COUNT | TAG_CURVE_FIRST | TAG_CURVE_LAST => {}
                0x4A3A => {
                    if !is_all_zero(val.window()) {
                        self.note_unmapped("curve", tag);
                    }
                }
                other => {
                    self.note_unmapped("curve", other);
                }
            }
        }
        SkpModel::charge_batch(ctx, u64_from_index(size_of::<Curve>()), 1, "skp curve")?;
        let idx = self.pending_curves.len();
        self.pending_curves.push(PendingCurve {
            def: def_idx,
            entity_id: eid,
            kind,
            arc: None,
            attr_dicts,
        });
        Ok(Some(idx))
    }

    fn parse_arc_curve(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "arc curve") {
            return Ok(());
        }
        let mut curve_slot: Option<usize> = None;
        let mut arc: Option<ArcParams> = None;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "arc curve") {
            match tag {
                TAG_CURVE => {
                    curve_slot =
                        self.parse_curve(ctx, def_idx, val, CurveKind::Arc, add_depth(depth, 1)?)?;
                }
                TAG_ARC_FRAME => {
                    if let Some(v) = read_f64_array::<16>(val.window()) {
                        let x_vec = [v[7], v[8], v[9]];
                        let y_vec = [v[10], v[11], v[12]];
                        let rx = libm::sqrt(
                            x_vec[0] * x_vec[0] + x_vec[1] * x_vec[1] + x_vec[2] * x_vec[2],
                        );
                        let ry = libm::sqrt(
                            y_vec[0] * y_vec[0] + y_vec[1] * y_vec[1] + y_vec[2] * y_vec[2],
                        );
                        let x_axis = if rx.is_finite() && rx > 0.0 {
                            [x_vec[0] / rx, x_vec[1] / rx, x_vec[2] / rx]
                        } else {
                            x_vec
                        };
                        let y_axis = if ry.is_finite() && ry > 0.0 {
                            [y_vec[0] / ry, y_vec[1] / ry, y_vec[2] / ry]
                        } else {
                            y_vec
                        };
                        let minor_radius = ((rx - ry).abs()
                            > ELLIPSE_RADIUS_REL_TOL * rx.max(ry).max(1.0))
                        .then_some(ry);
                        arc = Some(ArcParams {
                            center: [v[0], v[1], v[2]],
                            normal: [v[3], v[4], v[5]],
                            x_axis,
                            y_axis,
                            radius: v[13],
                            minor_radius,
                            start_angle: v[14],
                            end_angle: v[15],
                        });
                    }
                }
                _ => {}
            }
        }
        if let (Some(slot), Some(arc)) = (curve_slot, arc) {
            if let Some(pending) = self.pending_curves.get_mut(slot) {
                pending.arc = Some(arc);
            }
        }
        Ok(())
    }

    fn parse_instance(
        &mut self,
        ctx: &DecodeContext<'_>,
        owner: DefIdx,
        kind: InstanceKind,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "instance") {
            return Ok(());
        }
        let mut hdr = DrawingHeader::default();
        let mut name: Option<String> = None;
        let mut transform = SkpTransform::identity();
        let mut def_id: Option<u64> = None;
        let mut guid: Option<[u8; 16]> = None;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "instance") {
            let bytes = val.window();
            match tag {
                TAG_DRAWING => {
                    hdr = self.parse_drawing_header(ctx, val, add_depth(depth, 1)?, None)?;
                }
                TAG_INSTANCE_NAME => {
                    name = read_utf8_charged(ctx, bytes, &mut self.model, "skp instance name")
                        .filter(|s| !s.is_empty());
                }
                TAG_INSTANCE_TRANSFORM => {
                    if let Some(arr) = read_f64_array::<13>(bytes) {
                        transform = SkpTransform::from_skp_13(arr);
                    }
                }
                TAG_INSTANCE_DEF_REF => def_id = read_var_le_u64(bytes),
                TAG_INSTANCE_GUID => guid = read_guid_16(bytes),
                0x1969 => {
                    self.note_unmapped("inst", tag);
                }
                other => {
                    self.note_unmapped("inst", other);
                }
            }
        }
        let Some(def_id) = def_id else {
            self.model.push_diagnostic(
                DiagnosticKind::MalformedRecord,
                "instance missing definition reference",
                (hdr.entity_id != 0).then_some(hdr.entity_id),
            );
            return Ok(());
        };
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<Instance>()),
            1,
            "skp instance",
        )?;
        self.pending_instances.push(PendingInstance {
            owner,
            entity_id: hdr.entity_id,
            kind,
            def_id,
            transform,
            name,
            guid,
            mat_id: hdr.mat_id,
            layer_id: hdr.layer_id,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        Ok(())
    }

    pub(super) fn parse_guide_line(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "guide line") {
            return Ok(());
        }
        let mut hdr = DrawingHeader::default();
        let mut body: Option<[f64; 8]> = None;
        let mut stipple: Option<u32> = None;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "guide line") {
            match tag {
                TAG_ANNOTATION_BASE => {
                    while let Some((bt, bval)) = self.next_tlv(&mut val, "guide base") {
                        if bt == TAG_DRAWING {
                            hdr =
                                self.parse_drawing_header(ctx, bval, add_depth(depth, 2)?, None)?;
                        }
                    }
                }
                TAG_GUIDE_BODY => body = read_f64_array::<8>(val.window()),
                TAG_GUIDE_STIPPLE => stipple = read_u16_exact(val.window()).map(u32::from),
                _ => {}
            }
        }
        let Some(b) = body else {
            self.model.push_diagnostic(
                DiagnosticKind::MalformedRecord,
                "guide line missing body",
                (hdr.entity_id != 0).then_some(hdr.entity_id),
            );
            return Ok(());
        };
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<GuideLine>()),
            1,
            "skp guide line",
        )?;
        let def = &mut self.model.definitions[def_idx.index()];
        let idx = def.guide_lines.len();
        def.guide_lines.push(GuideLine {
            entity_id: hdr.entity_id,
            persistent_id: NonZeroU64::new(hdr.entity_id),
            point: [b[0], b[1], b[2]],
            direction: [b[3], b[4], b[5]],
            start_param: b[6],
            end_param: b[7],
            stipple,
            layer: None,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        if let Some(gidx) = crate::model::GuideLineIdx::from_usize(idx) {
            self.model
                .index_entity(hdr.entity_id, EntityRef::GuideLine(def_idx, gidx));
        }
        self.pending_guides.push(PendingGuideRefs {
            def: def_idx,
            is_line: true,
            idx,
            layer_id: hdr.layer_id,
        });
        Ok(())
    }

    pub(super) fn parse_guide_point(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "guide point") {
            return Ok(());
        }
        let mut hdr = DrawingHeader::default();
        let mut position: Option<[f64; 3]> = None;
        let mut from_position: Option<[f64; 3]> = None;
        let mut display_as_line = false;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "guide point") {
            match tag {
                TAG_ANNOTATION_BASE => {
                    while let Some((bt, bval)) = self.next_tlv(&mut val, "guide point base") {
                        if bt == TAG_DRAWING {
                            hdr =
                                self.parse_drawing_header(ctx, bval, add_depth(depth, 2)?, None)?;
                        }
                    }
                }
                TAG_GUIDE_POSITION => position = read_f64_array::<3>(val.window()),
                TAG_GUIDE_ANCHOR => from_position = read_f64_array::<3>(val.window()),
                TAG_GUIDE_DISPLAY_LINE => {
                    display_as_line = val.window().first().is_some_and(|&b| b != 0);
                }
                _ => {}
            }
        }
        let Some(position) = position else {
            self.model.push_diagnostic(
                DiagnosticKind::MalformedRecord,
                "guide point missing position",
                (hdr.entity_id != 0).then_some(hdr.entity_id),
            );
            return Ok(());
        };
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<GuidePoint>()),
            1,
            "skp guide point",
        )?;
        let def = &mut self.model.definitions[def_idx.index()];
        let idx = def.guide_points.len();
        def.guide_points.push(GuidePoint {
            entity_id: hdr.entity_id,
            persistent_id: NonZeroU64::new(hdr.entity_id),
            position,
            from_position,
            display_as_line,
            layer: None,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        if let Some(gidx) = crate::model::GuidePointIdx::from_usize(idx) {
            self.model
                .index_entity(hdr.entity_id, EntityRef::GuidePoint(def_idx, gidx));
        }
        self.pending_guides.push(PendingGuideRefs {
            def: def_idx,
            is_line: false,
            idx,
            layer_id: hdr.layer_id,
        });
        Ok(())
    }

    pub(super) fn parse_section_plane(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "section plane") {
            return Ok(());
        }
        let mut hdr = DrawingHeader::default();
        let mut plane: Option<[f64; 4]> = None;
        let mut name: Option<String> = None;
        let mut symbol: Option<String> = None;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "section plane") {
            match tag {
                TAG_DRAWING => {
                    hdr = self.parse_drawing_header(ctx, val, add_depth(depth, 1)?, None)?;
                }
                TAG_SECTION_PLANE_EQ => plane = read_f64_array::<4>(val.window()),
                TAG_SECTION_NAME => {
                    name =
                        read_utf8_charged(ctx, val.window(), &mut self.model, "skp section name")
                            .filter(|s| !s.is_empty());
                }
                TAG_SECTION_SYMBOL => {
                    symbol =
                        read_utf8_charged(ctx, val.window(), &mut self.model, "skp section symbol")
                            .filter(|s| !s.is_empty());
                }
                0x4460 => {
                    self.note_unmapped("sec", tag);
                }
                other => {
                    self.note_unmapped("sec", other);
                }
            }
        }
        let Some(plane) = plane else {
            self.model.push_diagnostic(
                DiagnosticKind::MalformedRecord,
                "section plane missing equation",
                (hdr.entity_id != 0).then_some(hdr.entity_id),
            );
            return Ok(());
        };
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<SectionPlane>()),
            1,
            "skp section plane",
        )?;
        let def = &mut self.model.definitions[def_idx.index()];
        let idx = def.section_planes.len();
        def.section_planes.push(SectionPlane {
            entity_id: hdr.entity_id,
            persistent_id: NonZeroU64::new(hdr.entity_id),
            plane,
            name,
            symbol,
            active: false,
            layer: None,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        if let Some(sidx) = SectionPlaneIdx::from_usize(idx) {
            self.model
                .index_entity(hdr.entity_id, EntityRef::SectionPlane(def_idx, sidx));
        }
        self.pending_sections.push(PendingSectionRefs {
            def: def_idx,
            idx,
            layer_id: hdr.layer_id,
        });
        Ok(())
    }
}
