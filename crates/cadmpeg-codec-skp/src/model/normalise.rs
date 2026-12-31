// SPDX-License-Identifier: Apache-2.0
//! Single linear pass ensuring every non-root entity in [`SkpModel`] carries a
//! unique, non-zero `entity_id` before any neutral IR conversion stage runs.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use super::{
    CurveIdx, DefIdx, DimIdx, EdgeIdx, EntityRef, FaceIdx, FontIdx, GuideLineIdx, GuidePointIdx,
    InstanceIdx, LayerFolderIdx, LayerIdx, LineStyleIdx, MaterialIdx, SceneIdx, SectionPlaneIdx,
    SkpModel, StyleIdx, TextIdx, VertexIdx,
};
use crate::loss::SkpLossCode;

/// Bytes charged per entity for the temporary ID reservation table.
const BYTES_PER_ID_ENTRY: u64 = 24;

/// Assigns unique non-zero `entity_id` values across all non-root objects in
/// `model`, rebuilds `model.entity_index` when needed, updates
/// `Instance::raw_def_entity_id` for renumbered definitions, and emits one
/// summed [`SkpLossCode::EntityIdRenumbered`] note when any ID changes.
///
/// Files whose non-root entities already carry distinct non-zero IDs keep
/// every identifier unchanged and emit no loss.
pub(crate) fn normalise_entity_ids(
    ctx: &DecodeContext<'_>,
    model: &mut SkpModel,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let total = count_entities(model)?;
    if total == 0 {
        return Ok(());
    }
    let table_bytes = u64_from_index(total)
        .checked_mul(BYTES_PER_ID_ENTRY)
        .ok_or_else(|| CodecError::Malformed("entity id table byte count overflow".to_owned()))?;
    ctx.retain_bytes(table_bytes, "skp entity id normalisation")?;

    // Pass 1: reserve every existing non-zero ID so freshly assigned IDs never
    // steal an ID belonging to a later object. Value `false` means reserved but
    // not yet claimed by its first owner; `true` means already claimed.
    let mut state: HashMap<u64, bool> = HashMap::with_capacity(total);
    let mut saw_zero = false;
    let mut saw_dup = false;

    for_each_entity_id_ref(model, |eid| {
        if eid == 0 {
            saw_zero = true;
        } else if state.insert(eid, false).is_some() {
            saw_dup = true;
        }
    });

    if !saw_zero && !saw_dup && model.entity_index.len() == state.len() {
        return Ok(());
    }

    // Pass 2: keep the first owner of each non-zero ID, assign fresh unused
    // non-zero IDs to zero and duplicate entries, and rebuild `entity_index`.
    let mut renamer = IdRenamer {
        state,
        next_id: 1,
        duplicates: 0,
        zeros: 0,
    };
    let mut new_index: HashMap<u64, EntityRef> = HashMap::with_capacity(total);
    let mut renumbered_defs: HashMap<DefIdx, u64> = HashMap::new();

    for (raw_idx, def) in model.definitions.iter_mut().enumerate().skip(1) {
        let old = def.entity_id;
        let new_id = renamer.claim_or_assign(old)?;
        def.entity_id = new_id;
        if let Some(def_idx) = DefIdx::from_usize(raw_idx) {
            new_index.insert(new_id, EntityRef::Definition(def_idx));
            if new_id != old {
                renumbered_defs.insert(def_idx, new_id);
            }
        }
    }
    for (raw_idx, folder) in model.layer_folders.iter_mut().enumerate() {
        folder.entity_id = renamer.claim_or_assign(folder.entity_id)?;
        if let Some(idx) = LayerFolderIdx::from_usize(raw_idx) {
            new_index.insert(folder.entity_id, EntityRef::LayerFolder(idx));
        }
    }
    for (raw_idx, layer) in model.layers.iter_mut().enumerate() {
        layer.entity_id = renamer.claim_or_assign(layer.entity_id)?;
        if let Some(idx) = LayerIdx::from_usize(raw_idx) {
            new_index.insert(layer.entity_id, EntityRef::Layer(idx));
        }
    }
    for (raw_idx, ls) in model.line_styles.iter_mut().enumerate() {
        ls.entity_id = renamer.claim_or_assign(ls.entity_id)?;
        if let Some(idx) = LineStyleIdx::from_usize(raw_idx) {
            new_index.insert(ls.entity_id, EntityRef::LineStyle(idx));
        }
    }
    for (raw_idx, mat) in model.materials.iter_mut().enumerate() {
        mat.entity_id = renamer.claim_or_assign(mat.entity_id)?;
        if let Some(idx) = MaterialIdx::from_usize(raw_idx) {
            new_index.insert(mat.entity_id, EntityRef::Material(idx));
        }
    }
    for (raw_idx, style) in model.styles.iter_mut().enumerate() {
        style.entity_id = renamer.claim_or_assign(style.entity_id)?;
        if let Some(idx) = StyleIdx::from_usize(raw_idx) {
            new_index.insert(style.entity_id, EntityRef::Style(idx));
        }
    }
    for (raw_idx, scene) in model.scenes.iter_mut().enumerate() {
        scene.entity_id = renamer.claim_or_assign(scene.entity_id)?;
        if let Some(idx) = SceneIdx::from_usize(raw_idx) {
            new_index.insert(scene.entity_id, EntityRef::Scene(idx));
        }
    }
    for (raw_idx, font) in model.fonts.iter_mut().enumerate() {
        font.entity_id = renamer.claim_or_assign(font.entity_id)?;
        if let Some(idx) = FontIdx::from_usize(raw_idx) {
            new_index.insert(font.entity_id, EntityRef::Font(idx));
        }
    }

    for (raw_def, def) in model.definitions.iter_mut().enumerate() {
        let def_idx = DefIdx::from_usize(raw_def);
        for (raw_idx, vertex) in def.vertices.iter_mut().enumerate() {
            vertex.entity_id = renamer.claim_or_assign(vertex.entity_id)?;
            if let (Some(di), Some(idx)) = (def_idx, VertexIdx::from_usize(raw_idx)) {
                new_index.insert(vertex.entity_id, EntityRef::Vertex(di, idx));
            }
        }
        for (raw_idx, edge) in def.edges.iter_mut().enumerate() {
            edge.entity_id = renamer.claim_or_assign(edge.entity_id)?;
            if let (Some(di), Some(idx)) = (def_idx, EdgeIdx::from_usize(raw_idx)) {
                new_index.insert(edge.entity_id, EntityRef::Edge(di, idx));
            }
        }
        for (raw_idx, face) in def.faces.iter_mut().enumerate() {
            face.entity_id = renamer.claim_or_assign(face.entity_id)?;
            if let (Some(di), Some(idx)) = (def_idx, FaceIdx::from_usize(raw_idx)) {
                new_index.insert(face.entity_id, EntityRef::Face(di, idx));
            }
        }
        for (raw_idx, curve) in def.curves.iter_mut().enumerate() {
            curve.entity_id = renamer.claim_or_assign(curve.entity_id)?;
            if let (Some(di), Some(idx)) = (def_idx, CurveIdx::from_usize(raw_idx)) {
                new_index.insert(curve.entity_id, EntityRef::Curve(di, idx));
            }
        }
        for (raw_idx, inst) in def.instances.iter_mut().enumerate() {
            inst.entity_id = renamer.claim_or_assign(inst.entity_id)?;
            if let Some(&new_def_id) = renumbered_defs.get(&inst.definition) {
                inst.raw_def_entity_id = Some(new_def_id);
            }
            if let (Some(di), Some(idx)) = (def_idx, InstanceIdx::from_usize(raw_idx)) {
                new_index.insert(inst.entity_id, EntityRef::Instance(di, idx));
            }
        }
        for (raw_idx, text) in def.texts.iter_mut().enumerate() {
            text.entity_id = renamer.claim_or_assign(text.entity_id)?;
            if let (Some(di), Some(idx)) = (def_idx, TextIdx::from_usize(raw_idx)) {
                new_index.insert(text.entity_id, EntityRef::Text(di, idx));
            }
        }
        for (raw_idx, dim) in def.dimensions.iter_mut().enumerate() {
            dim.entity_id = renamer.claim_or_assign(dim.entity_id)?;
            if let (Some(di), Some(idx)) = (def_idx, DimIdx::from_usize(raw_idx)) {
                new_index.insert(dim.entity_id, EntityRef::Dimension(di, idx));
            }
        }
        for (raw_idx, guide) in def.guide_lines.iter_mut().enumerate() {
            guide.entity_id = renamer.claim_or_assign(guide.entity_id)?;
            if let (Some(di), Some(idx)) = (def_idx, GuideLineIdx::from_usize(raw_idx)) {
                new_index.insert(guide.entity_id, EntityRef::GuideLine(di, idx));
            }
        }
        for (raw_idx, point) in def.guide_points.iter_mut().enumerate() {
            point.entity_id = renamer.claim_or_assign(point.entity_id)?;
            if let (Some(di), Some(idx)) = (def_idx, GuidePointIdx::from_usize(raw_idx)) {
                new_index.insert(point.entity_id, EntityRef::GuidePoint(di, idx));
            }
        }
        for (raw_idx, plane) in def.section_planes.iter_mut().enumerate() {
            plane.entity_id = renamer.claim_or_assign(plane.entity_id)?;
            if let (Some(di), Some(idx)) = (def_idx, SectionPlaneIdx::from_usize(raw_idx)) {
                new_index.insert(plane.entity_id, EntityRef::SectionPlane(di, idx));
            }
        }
    }

    model.entity_index = new_index;

    if renamer.duplicates > 0 {
        losses.push(
            SkpLossCode::EntityIdRenumbered
                .note(format!(
                    "assigned unique non-zero entity IDs for {} duplicate ID(s)",
                    renamer.duplicates
                ))
                .with_count(renamer.duplicates),
        );
    }
    Ok(())
}

struct IdRenamer {
    state: HashMap<u64, bool>,
    next_id: u64,
    duplicates: u64,
    zeros: u64,
}

impl IdRenamer {
    fn claim_or_assign(&mut self, eid: u64) -> Result<u64, CodecError> {
        if eid == 0 {
            self.zeros = self
                .zeros
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("skp zero id count overflow".to_owned()))?;
            return self.alloc_fresh();
        }
        if let Some(claimed) = self.state.get_mut(&eid) {
            if !*claimed {
                *claimed = true;
                return Ok(eid);
            }
        }
        self.duplicates = self
            .duplicates
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("skp duplicate id count overflow".to_owned()))?;
        self.alloc_fresh()
    }

    fn alloc_fresh(&mut self) -> Result<u64, CodecError> {
        loop {
            let cand = self.next_id;
            self.next_id = self
                .next_id
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("skp entity id space exhausted".to_owned()))?;
            if cand != 0 && !self.state.contains_key(&cand) {
                self.state.insert(cand, true);
                return Ok(cand);
            }
        }
    }
}

fn count_entities(model: &SkpModel) -> Result<usize, CodecError> {
    let mut total = model
        .definitions
        .split_first()
        .map_or(0, |(_, rest)| rest.len());
    let add = |acc: usize, n: usize| -> Result<usize, CodecError> {
        acc.checked_add(n)
            .ok_or_else(|| CodecError::Malformed("skp entity count overflow".to_owned()))
    };
    total = add(total, model.layer_folders.len())?;
    total = add(total, model.layers.len())?;
    total = add(total, model.line_styles.len())?;
    total = add(total, model.materials.len())?;
    total = add(total, model.styles.len())?;
    total = add(total, model.scenes.len())?;
    total = add(total, model.fonts.len())?;
    for def in &model.definitions {
        total = add(total, def.vertices.len())?;
        total = add(total, def.edges.len())?;
        total = add(total, def.faces.len())?;
        total = add(total, def.curves.len())?;
        total = add(total, def.instances.len())?;
        total = add(total, def.texts.len())?;
        total = add(total, def.dimensions.len())?;
        total = add(total, def.guide_lines.len())?;
        total = add(total, def.guide_points.len())?;
        total = add(total, def.section_planes.len())?;
    }
    Ok(total)
}

fn for_each_entity_id_ref(model: &SkpModel, mut f: impl FnMut(u64)) {
    for def in model.definitions.iter().skip(1) {
        f(def.entity_id);
    }
    for folder in &model.layer_folders {
        f(folder.entity_id);
    }
    for layer in &model.layers {
        f(layer.entity_id);
    }
    for ls in &model.line_styles {
        f(ls.entity_id);
    }
    for mat in &model.materials {
        f(mat.entity_id);
    }
    for style in &model.styles {
        f(style.entity_id);
    }
    for scene in &model.scenes {
        f(scene.entity_id);
    }
    for font in &model.fonts {
        f(font.entity_id);
    }
    for def in &model.definitions {
        for vertex in &def.vertices {
            f(vertex.entity_id);
        }
        for edge in &def.edges {
            f(edge.entity_id);
        }
        for face in &def.faces {
            f(face.entity_id);
        }
        for curve in &def.curves {
            f(curve.entity_id);
        }
        for inst in &def.instances {
            f(inst.entity_id);
        }
        for text in &def.texts {
            f(text.entity_id);
        }
        for dim in &def.dimensions {
            f(dim.entity_id);
        }
        for guide in &def.guide_lines {
            f(guide.entity_id);
        }
        for point in &def.guide_points {
            f(point.entity_id);
        }
        for plane in &def.section_planes {
            f(plane.entity_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_check::validate::validate_neutral;
    use cadmpeg_core::decode::test_support::service_decode_context;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    use super::normalise_entity_ids;
    use crate::loss::SkpLossCode;
    use crate::model::builder::ModelBuilder;
    use crate::model::{DefIdx, DefinitionKind, DrawFlags, InstanceKind, SkpFamily, SkpTransform};
    use crate::test_support::{build_meta_dat, build_model_dat, build_vff_skp, push_tlv};
    use crate::SkpCodec;

    fn tlv(tag: u16, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(6 + payload.len());
        push_tlv(&mut out, tag, payload);
        out
    }

    fn tlv_many(items: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (tag, payload) in items {
            push_tlv(&mut out, *tag, payload);
        }
        out
    }

    fn f64s(vals: &[f64]) -> Vec<u8> {
        let mut out = Vec::with_capacity(vals.len() * 8);
        for v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    fn var_id(id: u64) -> Vec<u8> {
        let raw = id.to_le_bytes();
        let end = raw.iter().rposition(|&b| b != 0).map_or(1, |i| i + 1);
        raw[..end].to_vec()
    }

    #[test]
    fn public_decode_handles_duplicate_and_zero_face_ids_without_dropping_arenas() {
        let meta = build_meta_dat("25.0.0", 25, 0, 1, 17, "Inches", None, None);
        let mat_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<materialDocument xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material">
  <mat:material name="Red" type="0" workflow="0" colorRed="200" colorGreen="40" colorBlue="40" colorizeType="0" trans="0" useTrans="0" hasTexture="0"/>
</materialDocument>"#;
        let mats_sec = tlv(
            0x30D4,
            &tlv(
                0x30D5,
                &tlv(
                    0x32C8,
                    &tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(50))),
                        (0x32CC, b"Red".to_vec()),
                    ]),
                ),
            ),
        );
        let verts = tlv_many(&[
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(1))),
                    (0x09C5, f64s(&[0.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(2))),
                    (0x09C5, f64s(&[10.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(3))),
                    (0x09C5, f64s(&[0.0, 10.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(4))),
                    (0x09C5, f64s(&[20.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(5))),
                    (0x09C5, f64s(&[30.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(6))),
                    (0x09C5, f64s(&[20.0, 10.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(7))),
                    (0x09C5, f64s(&[40.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(8))),
                    (0x09C5, f64s(&[50.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(9))),
                    (0x09C5, f64s(&[40.0, 10.0, 0.0])),
                ]),
            ),
        ]);
        let edges = tlv_many(&[
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(10)))),
                    (0x0BB9, var_id(1)),
                    (0x0BBA, var_id(2)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(11)))),
                    (0x0BB9, var_id(2)),
                    (0x0BBA, var_id(3)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(12)))),
                    (0x0BB9, var_id(3)),
                    (0x0BBA, var_id(1)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(13)))),
                    (0x0BB9, var_id(4)),
                    (0x0BBA, var_id(5)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(14)))),
                    (0x0BB9, var_id(5)),
                    (0x0BBA, var_id(6)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(15)))),
                    (0x0BB9, var_id(6)),
                    (0x0BBA, var_id(4)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(16)))),
                    (0x0BB9, var_id(7)),
                    (0x0BBA, var_id(8)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(17)))),
                    (0x0BB9, var_id(8)),
                    (0x0BBA, var_id(9)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(18)))),
                    (0x0BB9, var_id(9)),
                    (0x0BBA, var_id(7)),
                ]),
            ),
        ]);
        let make_face = |fid: u64, eids: [u64; 3]| {
            let uses = tlv_many(&[
                (0x0FA0, tlv(0x0FA1, &var_id(eids[0]))),
                (0x0FA0, tlv(0x0FA1, &var_id(eids[1]))),
                (0x0FA0, tlv(0x0FA1, &var_id(eids[2]))),
            ]);
            let base = if fid == 0 {
                tlv(0x07D1, &var_id(50))
            } else {
                tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(fid))), (0x07D1, var_id(50))])
            };
            tlv(
                0x0DAC,
                &tlv_many(&[
                    (0x07D0, base),
                    (0x0DAD, f64s(&[0.0, 0.0, 1.0, 0.0])),
                    (0x0DAE, tlv(0x1194, &tlv(0x1195, &uses))),
                    (0x0DAF, var_id(50)),
                ]),
            )
        };
        // Two faces share ID 20 and one face omits an ID (0).
        let faces = [
            make_face(20, [10, 11, 12]),
            make_face(20, [13, 14, 15]),
            make_face(0, [16, 17, 18]),
        ]
        .concat();
        // Plain curve collides with edge ID 10.
        let curve = tlv(
            0x4A38,
            &tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(10))), (0x4A39, var_id(10))]),
        );
        let entities = tlv(
            0x1388,
            &tlv_many(&[
                (0x1389, verts),
                (0x138A, edges),
                (0x138B, faces),
                (0x1396, curve),
            ]),
        );
        let model_dat = build_model_dat(&[(0x01F6, &entities), (0x01F7, &mats_sec)]);
        let skp = build_vff_skp(
            "25.0.0",
            1,
            17,
            &[
                ("meta/meta.dat", &meta),
                ("materials/Red/material.xml", mat_xml),
                ("model.dat", &model_dat),
            ],
        );

        let decoded = SkpCodec
            .decode(&mut Cursor::new(&skp), &DecodeOptions::default())
            .expect("duplicate and zero face IDs decode cleanly");
        let ir = decoded.ir();
        assert_eq!(ir.geometry.faces.len(), 3);
        assert_eq!(ir.geometry.bodies.len(), 3);
        // Back-face native arena stays intact instead of being wiped by collisions.
        let ns = ir
            .native
            .namespace_any("skp")
            .expect("skp native namespace");
        assert_eq!(ns.arenas().get("face_back_materials").unwrap().len(), 3);
        assert_eq!(
            decoded
                .report()
                .losses
                .iter()
                .filter(|n| SkpLossCode::EntityIdRenumbered.matches(n))
                .count(),
            1
        );
        let report = validate_neutral(ir).expect("validate runs");
        assert!(report.is_ok(), "{:?}", report.findings);
    }

    #[test]
    fn normalise_preserves_clean_ids_and_keeps_references_pointing_at_first_owner() {
        let ctx = service_decode_context();
        let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
        let def1 = b.add_definition(10, DefinitionKind::Component, "One");
        let def2 = b.add_definition(10, DefinitionKind::Component, "Two");
        let inst1 = b.add_instance(
            DefIdx::ROOT,
            20,
            InstanceKind::Component,
            def1,
            SkpTransform::identity(),
            (None, None, None),
        );
        let inst2 = b.add_instance(
            DefIdx::ROOT,
            20,
            InstanceKind::Component,
            def2,
            SkpTransform::identity(),
            (None, None, None),
        );
        let v0 = b.add_vertex(DefIdx::ROOT, 2, [0.0, 0.0, 0.0]);
        let v1 = b.add_vertex(DefIdx::ROOT, 2, [1.0, 0.0, 0.0]);
        let v2 = b.add_vertex(DefIdx::ROOT, 1, [0.0, 1.0, 0.0]);
        let _e0 = b.add_edge(DefIdx::ROOT, 0, v0, v1, DrawFlags::default(), None);
        let _e1 = b.add_edge(DefIdx::ROOT, 0, v1, v2, DrawFlags::default(), None);
        let mut model = b.build();

        let mut losses = Vec::new();
        normalise_entity_ids(&ctx, &mut model, &mut losses).expect("normalise succeeds");

        assert_eq!(model.definitions[0].entity_id, 0);
        assert_eq!(model.definitions[def1.index()].entity_id, 10);
        assert_ne!(model.definitions[def2.index()].entity_id, 10);
        assert_ne!(model.definitions[def2.index()].entity_id, 0);
        // Instance targeting renumbered def2 tracks its new entity_id.
        assert_eq!(
            model.definitions[0].instances[inst2.index()].raw_def_entity_id,
            Some(model.definitions[def2.index()].entity_id)
        );
        assert_eq!(
            model.definitions[0].instances[inst1.index()].raw_def_entity_id,
            Some(10)
        );
        // Existing later ID 1 was never stolen when reassigning earlier duplicate/zero IDs.
        assert_eq!(model.definitions[0].vertices[v2.index()].entity_id, 1);
        assert_eq!(model.definitions[0].vertices[v0.index()].entity_id, 2);
        assert_ne!(model.definitions[0].vertices[v1.index()].entity_id, 2);
        assert_ne!(model.definitions[0].vertices[v1.index()].entity_id, 1);
        assert_eq!(
            model.entity(10),
            Some(crate::model::EntityRef::Definition(def1))
        );
        assert_eq!(
            model.entity(model.definitions[def2.index()].entity_id),
            Some(crate::model::EntityRef::Definition(def2))
        );
        assert_eq!(losses.len(), 1);
        assert!(SkpLossCode::EntityIdRenumbered.matches(&losses[0]));

        // Clean pass produces no second loss and leaves every ID unchanged.
        let snapshot = model.clone();
        let mut clean_losses = Vec::new();
        normalise_entity_ids(&ctx, &mut model, &mut clean_losses).expect("clean pass succeeds");
        assert_eq!(model, snapshot);
        assert!(clean_losses.is_empty());

        // Zero-only IDs are assigned fresh unique non-zero IDs silently (no loss).
        let mut z = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
        let zv0 = z.add_vertex(DefIdx::ROOT, 1, [0.0, 0.0, 0.0]);
        let zv1 = z.add_vertex(DefIdx::ROOT, 2, [1.0, 0.0, 0.0]);
        let ze = z.add_edge(DefIdx::ROOT, 0, zv0, zv1, DrawFlags::default(), None);
        let mut zmodel = z.build();
        let mut zlosses = Vec::new();
        normalise_entity_ids(&ctx, &mut zmodel, &mut zlosses).expect("zero-id pass succeeds");
        assert_ne!(zmodel.definitions[0].edges[ze.index()].entity_id, 0);
        assert!(
            zlosses.is_empty(),
            "expected no loss for zero-only ID: {zlosses:?}"
        );
    }

    #[test]
    fn normalise_charges_temporary_table_against_retained_byte_budget() {
        let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.0");
        b.add_vertex(DefIdx::ROOT, 1, [0.0, 0.0, 0.0]);
        let mut model = b.build();

        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_retained_bytes = 8;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut losses = Vec::new();
        let err = normalise_entity_ids(&ctx, &mut model, &mut losses)
            .expect_err("tight retained-byte limit refuses normalisation table");
        assert!(matches!(
            err,
            CodecError::ResourceLimit(limit)
                if limit.dimension == ResourceDimension::RetainedBytes
        ));
    }
}
