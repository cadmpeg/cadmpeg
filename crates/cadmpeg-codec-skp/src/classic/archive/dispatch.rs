// SPDX-License-Identifier: Apache-2.0
//! MFC class instantiation, persistent-id assignment, and slot wiring for classic `CArchive`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use crate::classic::objects::{
    RawBehaviour, RawDrawBase, RawInstanceKind, RawObject, RawSlot, RawTextureBlock,
};

use super::scene::empty_conn;
use super::{Archive, ObjFrame, PreambleNext, SlotTarget, WalkError};

impl Archive<'_, '_> {
    pub(super) fn push_object_start(&mut self, name: &str, slot: u32) -> Result<(), WalkError> {
        match name {
            "CAttributeContainer" => {
                self.replace_obj(
                    slot,
                    RawObject::AttrContainer {
                        attrs: None,
                        pid: 0,
                        children: Vec::new(),
                    },
                );
                self.push_preamble_then(slot, false, PreambleNext::AttrContainer)
            }
            "CAttributeNamed" => {
                self.replace_obj(
                    slot,
                    RawObject::AttrNamed {
                        attrs: None,
                        pid: 0,
                        name: String::new(),
                        entries: Vec::new(),
                    },
                );
                self.push_preamble_then(slot, false, PreambleNext::AttrNamed)
            }
            "CFaceTextureCoords" => {
                self.replace_obj(
                    slot,
                    RawObject::FaceTextureCoords {
                        pid: 0,
                        front_matrix: [0.0; 9],
                        front_plane_vec: [0.0; 3],
                        back_matrix: [0.0; 9],
                        back_plane_vec: [0.0; 3],
                        front_points: Vec::new(),
                        back_points: Vec::new(),
                        front_flags: 0,
                        back_flags: 0,
                    },
                );
                self.push_preamble_then(slot, false, PreambleNext::FaceTextureCoords)
            }
            "CCamera" => {
                let cam = self.read_camera_body()?;
                self.replace_obj(slot, RawObject::Camera(cam));
                Ok(())
            }
            "CDib" => {
                let dib = self.read_dib_body()?;
                self.replace_obj(slot, RawObject::Dib(dib));
                Ok(())
            }
            "CLayer" => {
                self.replace_obj(
                    slot,
                    RawObject::Layer {
                        attrs: None,
                        pid: 0,
                        name: String::new(),
                        hidden: false,
                        color: None,
                        line_style: None,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::Layer)
            }
            "CCustomLineStyle" => {
                self.replace_obj(
                    slot,
                    RawObject::CustomLineStyle {
                        attrs: None,
                        pid: 0,
                        name: String::new(),
                        pattern: String::new(),
                        vals: [0.0; 3],
                    },
                );
                let double = self.major < 20;
                self.push_preamble_then(
                    slot,
                    true,
                    PreambleNext::CustomLineStyle {
                        second_preamble: double,
                    },
                )
            }
            "CMaterial" => {
                self.replace_obj(
                    slot,
                    RawObject::Material {
                        attrs: None,
                        pid: 0,
                        name: String::new(),
                        color: [255, 255, 255, 255],
                        avg_color: None,
                        mat_type: 0,
                        colorize: 0,
                        transparency: 0.0,
                        use_transparency: false,
                        texture: None,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::Material)
            }
            "CVertex" => {
                self.replace_obj(
                    slot,
                    RawObject::Vertex {
                        attrs: None,
                        pid: 0,
                        pos: [0.0; 3],
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::Vertex)
            }
            "CEdge" => {
                self.replace_obj(
                    slot,
                    RawObject::Edge {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        v1: None,
                        v2: None,
                        curve: None,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::Edge)
            }
            "CCurve" => {
                self.replace_obj(
                    slot,
                    RawObject::Curve {
                        attrs: None,
                        pid: 0,
                        declared_segments: 0,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::Curve)
            }
            "CArcCurve" => {
                self.replace_obj(
                    slot,
                    RawObject::ArcCurve {
                        attrs: None,
                        pid: 0,
                        declared_segments: 0,
                        center: [0.0; 3],
                        normal: [0.0; 3],
                        x_axis: [0.0; 3],
                        y_axis: [0.0; 3],
                        start_angle: 0.0,
                        end_angle: 0.0,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::ArcCurve)
            }
            "CEdgeUse" => {
                self.replace_obj(
                    slot,
                    RawObject::EdgeUse {
                        pid: 0,
                        edge: None,
                        reversed: false,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::EdgeUse)
            }
            "CLoop" => {
                self.replace_obj(
                    slot,
                    RawObject::Loop {
                        attrs: None,
                        pid: 0,
                        flags: [0, 0],
                        uses: Vec::new(),
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::Loop)
            }
            "CFace" => {
                self.replace_obj(
                    slot,
                    RawObject::Face {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        plane: [0.0; 4],
                        loops: Vec::new(),
                        back_material: None,
                    },
                );
                self.push_frame(ObjFrame::AfterPreamble {
                    slot,
                    next: PreambleNext::Face,
                })?;
                if self.has_entity_preamble() {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: None,
                        target: SlotTarget::PreambleAttrs(slot),
                    })?;
                }
                Ok(())
            }
            "CThumbnail" => {
                self.add_skipped(|s| &mut s.component_thumbnails, 1)?;
                self.replace_obj(slot, RawObject::Thumbnail);
                if self.major < 4 {
                    self.skip(129)?;
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CDib"),
                        target: SlotTarget::Ignore,
                    })?;
                    Ok(())
                } else {
                    self.push_preamble_then(slot, false, PreambleNext::Thumbnail)
                }
            }
            "CComponentDefinition" => {
                self.replace_obj(
                    slot,
                    RawObject::ComponentDefinition {
                        attrs: None,
                        pid: 0,
                        layers: Vec::new(),
                        active_layer: None,
                        entities: Vec::new(),
                        active_section: None,
                        guid: [0; 16],
                        name: String::new(),
                        description: String::new(),
                        path: String::new(),
                        timestamp: 0,
                        behaviour: RawBehaviour::default(),
                        kind: 0,
                    },
                );
                self.push_preamble_then(slot, false, PreambleNext::ComponentDefinition)
            }
            "CComponentInstance" | "CGroup" | "CImage" => {
                let kind = match name {
                    "CGroup" => RawInstanceKind::Group,
                    "CImage" => RawInstanceKind::Image,
                    _ => RawInstanceKind::Component,
                };
                self.replace_obj(
                    slot,
                    RawObject::Instance {
                        attrs: None,
                        pid: 0,
                        inst_kind: kind,
                        draw: RawDrawBase::default(),
                        definition: None,
                        transform: [0.0; 13],
                        name: None,
                        guid: None,
                    },
                );
                self.push_frame(ObjFrame::AfterPreamble {
                    slot,
                    next: PreambleNext::Instance(kind),
                })?;
                if self.has_entity_preamble() {
                    let expect = if kind == RawInstanceKind::Image {
                        Some("CAttributeContainer")
                    } else {
                        None
                    };
                    self.push_frame(ObjFrame::WaitObject {
                        expect,
                        target: SlotTarget::PreambleAttrs(slot),
                    })?;
                }
                Ok(())
            }
            "CRelationship" => {
                self.add_skipped(|s| &mut s.relationships, 1)?;
                self.replace_obj(slot, RawObject::Relationship);
                self.push_preamble_then(slot, true, PreambleNext::Relationship)
            }
            "CConstructionLine" => {
                self.replace_obj(
                    slot,
                    RawObject::ConstructionLine {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        point: [0.0; 3],
                        direction: [0.0; 3],
                        start_param: 0.0,
                        end_param: 0.0,
                        stipple: None,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::ConstructionLine)
            }
            "CConstructionPoint" => {
                self.replace_obj(
                    slot,
                    RawObject::ConstructionPoint {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        position: [0.0; 3],
                        from_position: [0.0; 3],
                        display_as_line: false,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::ConstructionPoint)
            }
            "CSectionPlane" => {
                self.replace_obj(
                    slot,
                    RawObject::SectionPlane {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        plane: [0.0; 4],
                        name: String::new(),
                        symbol: String::new(),
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::SectionPlane)
            }
            "CSkFont" => {
                self.replace_obj(
                    slot,
                    RawObject::SkFont {
                        face: String::new(),
                        bold: false,
                        italic: false,
                        point_size: None,
                        use_world_size: false,
                        world_size: None,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::SkFont)
            }
            "CDimensionLinear" => {
                self.replace_obj(
                    slot,
                    RawObject::DimensionLinear {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        text: String::new(),
                        font: None,
                        c1: empty_conn(),
                        c2: empty_conn(),
                        normal: [0.0; 3],
                        plane_x: [1.0, 0.0, 0.0],
                        axis: 0,
                        offset: 0.0,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::DimensionLinear)
            }
            "CDimensionRadial" => {
                self.replace_obj(
                    slot,
                    RawObject::DimensionRadial {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        text: String::new(),
                        font: None,
                        curve_slot: None,
                        leader: [0.0; 2],
                        is_diameter: false,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::DimensionRadial)
            }
            "CPolyline3d" => {
                self.add_skipped(|s| &mut s.polylines, 1)?;
                self.replace_obj(slot, RawObject::Polyline3d);
                self.push_preamble_then(slot, true, PreambleNext::Polyline3d)
            }
            "CBackgroundImage" => {
                self.add_skipped(|s| &mut s.background_images, 1)?;
                self.replace_obj(slot, RawObject::BackgroundImage);
                self.push_preamble_then(slot, false, PreambleNext::BackgroundImage)
            }
            "CLayerGroup" => {
                self.replace_obj(
                    slot,
                    RawObject::LayerGroup {
                        pid: 0,
                        name: String::new(),
                        subfolders: Vec::new(),
                        layers: Vec::new(),
                        visible: true,
                    },
                );
                self.push_preamble_then(slot, false, PreambleNext::LayerGroup)
            }
            "CText" => {
                self.replace_obj(
                    slot,
                    RawObject::Text {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        font: None,
                        screen: [0.0; 2],
                        conn: empty_conn(),
                        leader: [0.0; 3],
                        view_normal: [0.0; 3],
                        leader_type: 0,
                        arrow_type: 0,
                        display_leader: false,
                        text: String::new(),
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::Text)
            }
            "CSkpStyle" => {
                self.replace_obj(
                    slot,
                    RawObject::Style {
                        attrs: None,
                        pid: 0,
                        guid: [0; 16],
                        src_path: String::new(),
                        name: String::new(),
                        description: String::new(),
                        properties: BTreeMap::new(),
                        pending_wm_key: None,
                        pending_wms: Vec::new(),
                    },
                );
                self.push_preamble_then(slot, false, PreambleNext::Style)
            }
            "CViewPage" => {
                self.replace_obj(
                    slot,
                    RawObject::ViewPage {
                        attrs: None,
                        pid: 0,
                        name: String::new(),
                        description: String::new(),
                        flags: 0,
                        camera: None,
                        inline_camera: None,
                        rendering_options: None,
                        style: None,
                        shadow_info: None,
                        hidden_entities: Vec::new(),
                        hidden_layers: Vec::new(),
                        active_sections: Vec::new(),
                        include_in_animation: true,
                        transition_time: None,
                        delay_time: None,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::ViewPage)
            }
            "CWatermark" => {
                self.add_skipped(|s| &mut s.watermarks, 1)?;
                self.replace_obj(slot, RawObject::Watermark);
                self.push_preamble_then(slot, false, PreambleNext::Watermark)
            }
            "CSchemaZipFile" => {
                let dir_path = self.cstring()?;
                let schema_name = self.cstring()?;
                let zlen = self.u32()?;
                let len = self.check_count(zlen, 1, "CSchemaZipFile zip payload")?;
                self.skip(len)?;
                self.add_skipped(|s| &mut s.schema_payloads, 1)?;
                self.replace_obj(
                    slot,
                    RawObject::SchemaZipFile {
                        dir_path,
                        schema_name,
                    },
                );
                Ok(())
            }
            other => self.fail(format!("no reader for classic MFC class {other}")),
        }
    }

    pub(super) fn set_obj_pid(&mut self, slot: u32, pid: u64) {
        let Some(obj) = self.obj_mut(slot) else {
            return;
        };
        match obj {
            RawObject::AttrContainer { pid: p, .. }
            | RawObject::AttrNamed { pid: p, .. }
            | RawObject::FaceTextureCoords { pid: p, .. }
            | RawObject::Layer { pid: p, .. }
            | RawObject::CustomLineStyle { pid: p, .. }
            | RawObject::Material { pid: p, .. }
            | RawObject::Vertex { pid: p, .. }
            | RawObject::Edge { pid: p, .. }
            | RawObject::Curve { pid: p, .. }
            | RawObject::ArcCurve { pid: p, .. }
            | RawObject::EdgeUse { pid: p, .. }
            | RawObject::Loop { pid: p, .. }
            | RawObject::Face { pid: p, .. }
            | RawObject::ComponentDefinition { pid: p, .. }
            | RawObject::Instance { pid: p, .. }
            | RawObject::ConstructionLine { pid: p, .. }
            | RawObject::ConstructionPoint { pid: p, .. }
            | RawObject::SectionPlane { pid: p, .. }
            | RawObject::DimensionLinear { pid: p, .. }
            | RawObject::DimensionRadial { pid: p, .. }
            | RawObject::LayerGroup { pid: p, .. }
            | RawObject::Text { pid: p, .. }
            | RawObject::Style { pid: p, .. }
            | RawObject::ViewPage { pid: p, .. } => *p = pid,
            _ => {}
        }
    }

    pub(super) fn assign_slot(
        &mut self,
        target: SlotTarget,
        val: Option<u32>,
    ) -> Result<(), WalkError> {
        match target {
            SlotTarget::Ignore => {}
            SlotTarget::AttrContainerChild(parent) => {
                if let Some(child_id) = val {
                    match self.slot(child_id) {
                        Some(RawSlot::Obj { name, .. })
                            if name == "CAttributeNamed" || name == "CFaceTextureCoords" => {}
                        Some(RawSlot::Obj { name, .. }) => {
                            return self
                                .fail(format!("unexpected child {name} in CAttributeContainer"));
                        }
                        _ => {}
                    }
                    if let Some(RawObject::AttrContainer { children, .. }) = self.obj_mut(parent) {
                        children.push(child_id);
                    }
                }
            }
            SlotTarget::PreambleAttrs(owner) => {
                if let Some(
                    RawObject::AttrContainer { attrs, .. }
                    | RawObject::AttrNamed { attrs, .. }
                    | RawObject::Layer { attrs, .. }
                    | RawObject::CustomLineStyle { attrs, .. }
                    | RawObject::Material { attrs, .. }
                    | RawObject::Vertex { attrs, .. }
                    | RawObject::Edge { attrs, .. }
                    | RawObject::Curve { attrs, .. }
                    | RawObject::ArcCurve { attrs, .. }
                    | RawObject::Loop { attrs, .. }
                    | RawObject::Face { attrs, .. }
                    | RawObject::ComponentDefinition { attrs, .. }
                    | RawObject::Instance { attrs, .. }
                    | RawObject::ConstructionLine { attrs, .. }
                    | RawObject::ConstructionPoint { attrs, .. }
                    | RawObject::SectionPlane { attrs, .. }
                    | RawObject::DimensionLinear { attrs, .. }
                    | RawObject::DimensionRadial { attrs, .. }
                    | RawObject::Text { attrs, .. }
                    | RawObject::Style { attrs, .. }
                    | RawObject::ViewPage { attrs, .. },
                ) = self.obj_mut(owner)
                {
                    *attrs = val;
                }
            }
            SlotTarget::DrawLayer(owner) => {
                if let Some(
                    RawObject::Edge { draw, .. }
                    | RawObject::Face { draw, .. }
                    | RawObject::Instance { draw, .. }
                    | RawObject::ConstructionLine { draw, .. }
                    | RawObject::ConstructionPoint { draw, .. }
                    | RawObject::SectionPlane { draw, .. }
                    | RawObject::DimensionLinear { draw, .. }
                    | RawObject::DimensionRadial { draw, .. }
                    | RawObject::Text { draw, .. },
                ) = self.obj_mut(owner)
                {
                    draw.layer_slot = val;
                }
            }
            SlotTarget::EdgeV1(edge) => {
                if let Some(RawObject::Edge { v1, .. }) = self.obj_mut(edge) {
                    *v1 = val;
                }
            }
            SlotTarget::EdgeV2(edge) => {
                if let Some(RawObject::Edge { v2, .. }) = self.obj_mut(edge) {
                    *v2 = val;
                }
            }
            SlotTarget::EdgeCurve(edge) => {
                if let Some(cid) = val {
                    match self.slot(cid) {
                        Some(RawSlot::Obj { name, .. })
                            if name == "CCurve" || name == "CArcCurve" => {}
                        Some(RawSlot::Obj { name, .. }) => {
                            return self.fail(format!("CEdge curve resolved to {name}"));
                        }
                        _ => {}
                    }
                }
                if let Some(RawObject::Edge { curve, .. }) = self.obj_mut(edge) {
                    *curve = val;
                }
            }
            SlotTarget::EdgeUseEdge(use_slot) => {
                if let Some(RawObject::EdgeUse { edge, .. }) = self.obj_mut(use_slot) {
                    *edge = val;
                }
            }
            SlotTarget::LoopUse(loop_slot) => {
                if let (Some(u), Some(RawObject::Loop { uses, .. })) =
                    (val, self.obj_mut(loop_slot))
                {
                    uses.push(u);
                }
            }
            SlotTarget::FaceLoop(face_slot) => {
                if let (Some(l), Some(RawObject::Face { loops, .. })) =
                    (val, self.obj_mut(face_slot))
                {
                    loops.push(l);
                }
            }
            SlotTarget::LayerLineStyle(layer_slot) => {
                if let Some(RawObject::Layer { line_style, .. }) = self.obj_mut(layer_slot) {
                    *line_style = val;
                }
            }
            SlotTarget::MaterialTexDib(mat_slot) => {
                if let Some(RawObject::Material { texture, .. }) = self.obj_mut(mat_slot) {
                    *texture = Some(RawTextureBlock {
                        dib_slot: val,
                        inline_dib: None,
                        width_inches: 0.0,
                        height_inches: 0.0,
                        filename: String::new(),
                        colorize: 0,
                    });
                }
            }
            SlotTarget::DefLayer(def) => {
                if let (Some(l), Some(RawObject::ComponentDefinition { layers, .. })) =
                    (val, self.obj_mut(def))
                {
                    layers.push(l);
                }
            }
            SlotTarget::DefActiveLayer(def) => {
                if let Some(RawObject::ComponentDefinition { active_layer, .. }) = self.obj_mut(def)
                {
                    *active_layer = val;
                }
            }
            SlotTarget::DefEntity(def) => {
                if let (Some(e), Some(RawObject::ComponentDefinition { entities, .. })) =
                    (val, self.obj_mut(def))
                {
                    entities.push(e);
                }
            }
            SlotTarget::InstDef(inst) => {
                if let Some(RawObject::Instance { definition, .. }) = self.obj_mut(inst) {
                    *definition = val;
                }
            }
            SlotTarget::DimFont(dim) => {
                if let Some(RawObject::DimensionLinear { font, .. }) = self.obj_mut(dim) {
                    *font = val;
                }
            }
            SlotTarget::TextFont(txt) => {
                if let Some(RawObject::Text { font, .. }) = self.obj_mut(txt) {
                    *font = val;
                }
            }
            SlotTarget::ConnTarget(owner, which) => {
                if let Some(conn) = self.conn_mut(owner, which) {
                    conn.target_slot = val;
                }
            }
            SlotTarget::ConnPath1(owner, which) => {
                if let (Some(id), Some(conn)) = (val, self.conn_mut(owner, which)) {
                    conn.path1.push(id);
                }
            }
            SlotTarget::ConnPath2(owner, which) => {
                if let (Some(id), Some(conn)) = (val, self.conn_mut(owner, which)) {
                    conn.path2.push(id);
                }
            }
            SlotTarget::StyleWatermark(style_slot) => {
                if let (Some(id), Some(RawObject::Style { pending_wms, .. })) =
                    (val, self.obj_mut(style_slot))
                {
                    pending_wms.push(id);
                }
            }
            SlotTarget::PageCamera(pg) => {
                if let Some(RawObject::ViewPage { camera, .. }) = self.obj_mut(pg) {
                    *camera = val;
                }
            }
            SlotTarget::PageStyle(pg) => {
                if let Some(RawObject::ViewPage { style, .. }) = self.obj_mut(pg) {
                    *style = val;
                }
            }
            SlotTarget::LayerGroupChild(parent) => {
                if let (Some(id), Some(RawObject::LayerGroup { subfolders, .. })) =
                    (val, self.obj_mut(parent))
                {
                    subfolders.push(id);
                }
            }
            SlotTarget::RootLayerGroupChild => {
                if let Some(id) = val {
                    self.root_layer_folder_slots.push(id);
                }
            }
            SlotTarget::DimRadFont(dim) => {
                if let Some(RawObject::DimensionRadial { font, .. }) = self.obj_mut(dim) {
                    *font = val;
                }
            }
        }
        Ok(())
    }
}
