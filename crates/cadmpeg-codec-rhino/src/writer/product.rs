// SPDX-License-Identifier: Apache-2.0
//! Assembly product definitions (`IDef`) and occurrence references (`IRef`).

use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::graph::{dependency_order, Descent};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::queries::placed::top_definitions;
use cadmpeg_ir::queries::presence::{Absence, Presence};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::transform::Transform;

use crate::instances::{check_invertible_affine, InverseRefusal};
use crate::loss::RhinoLossCode;
use crate::RhinoArchiveVersion;

use super::materials::{model_component_attributes, MaterialPlan};

const TCODE_ANONYMOUS: u32 = 0x4000_8000;
const TCODE_INSTANCE_DEFINITION_RECORD: u32 = 0x2000_8076;
const INSTANCE_REFERENCE_OBJECT_TYPE: i64 = 0x1000;
const EMPTY_BOX: [f64; 6] = [1.0, 0.0, 0.0, -1.0, 0.0, 0.0];

#[derive(Debug, Clone, Copy)]
pub(super) struct BBox {
    min: [f64; 3],
    max: [f64; 3],
    empty: bool,
}

impl BBox {
    pub(super) const fn empty() -> Self {
        Self {
            min: [f64::INFINITY; 3],
            max: [f64::NEG_INFINITY; 3],
            empty: true,
        }
    }

    pub(super) fn from_points(points: impl IntoIterator<Item = Point3>) -> Self {
        let mut box_ = Self::empty();
        for p in points {
            box_.include_point(p);
        }
        box_
    }

    pub(super) fn include_point(&mut self, p: Point3) {
        if p.x.is_finite() && p.y.is_finite() && p.z.is_finite() {
            self.min[0] = self.min[0].min(p.x);
            self.min[1] = self.min[1].min(p.y);
            self.min[2] = self.min[2].min(p.z);
            self.max[0] = self.max[0].max(p.x);
            self.max[1] = self.max[1].max(p.y);
            self.max[2] = self.max[2].max(p.z);
            self.empty = false;
        }
    }

    pub(super) fn union(&mut self, other: Self) {
        if other.empty {
            return;
        }
        if self.empty {
            *self = other;
            return;
        }
        for axis in 0..3 {
            self.min[axis] = self.min[axis].min(other.min[axis]);
            self.max[axis] = self.max[axis].max(other.max[axis]);
        }
    }

    pub(super) fn transformed(self, transform: Transform) -> Self {
        if self.empty {
            return Self::empty();
        }
        let mut out = Self::empty();
        for &x in &[self.min[0], self.max[0]] {
            for &y in &[self.min[1], self.max[1]] {
                for &z in &[self.min[2], self.max[2]] {
                    if let Some(p) = transform.apply_point(Point3::new(x, y, z)) {
                        out.include_point(p.get());
                    }
                }
            }
        }
        out
    }

    pub(super) fn to_array(self) -> [f64; 6] {
        if self.empty {
            EMPTY_BOX
        } else {
            [
                self.min[0],
                self.min[1],
                self.min[2],
                self.max[0],
                self.max[1],
                self.max[2],
            ]
        }
    }
}

pub(super) struct ProductPlan<'a> {
    top_level_defs: BTreeSet<&'a str>,
    idef_defs: Vec<&'a ProductDefinition>,
    idef_set: BTreeSet<&'a str>,
    defs_by_id: HashMap<&'a str, &'a ProductDefinition>,
    occs_by_id: HashMap<&'a str, &'a Occurrence>,
    body_to_def: HashMap<&'a str, &'a ProductDefinitionId>,
    mesh_to_def: HashMap<&'a str, &'a ProductDefinitionId>,
    occ_to_def: HashMap<&'a str, &'a ProductDefinitionId>,
    idef_members: HashMap<&'a str, Vec<[u8; 16]>>,
    idef_boxes: HashMap<&'a str, BBox>,
    presence: Presence<'a>,
    suppressed_occurrences: Vec<String>,
    rolled_back_occurrences: Vec<String>,
    root_occurrences: Vec<String>,
    external_occurrences: Vec<String>,
    cyclic_occurrences: Vec<String>,
    omitted_occurrence_values: Vec<(String, String)>,
    omitted_definition_values: Vec<(String, String)>,
    cut_names: Vec<String>,
    single_root_body_name: Option<(&'a str, &'a str)>,
    written_def_names: HashMap<String, BTreeSet<String>>,
}

/// The archive's own name comes first, so that a read name is written back.
fn definition_name(def: &ProductDefinition) -> Option<&str> {
    [&def.source_name, &def.label]
        .into_iter()
        .filter_map(Option::as_deref)
        .find(|name| !name.trim().is_empty())
}

impl<'a> ProductPlan<'a> {
    pub(super) fn prepare(ir: &'a CadIr) -> Self {
        let defs_by_id: HashMap<&str, &ProductDefinition> = ir
            .model
            .product_definitions
            .iter()
            .map(|def| (def.id.as_str(), def))
            .collect();
        let occs_by_id: HashMap<&str, &Occurrence> = ir
            .model
            .occurrences
            .iter()
            .map(|occ| (occ.id.as_str(), occ))
            .collect();

        let top_level_defs: BTreeSet<&str> = top_definitions(&ir.model)
            .into_iter()
            .map(|definition| definition.id.as_str())
            .collect();

        let mut idef_defs = Vec::new();
        let mut idef_set = BTreeSet::new();
        let local_meshes = ir
            .model
            .tessellations
            .iter()
            .filter_map(|mesh| match &mesh.of {
                Meshed::Definition { definition, .. } => Some(definition.as_str()),
                _ => None,
            })
            .collect::<std::collections::HashSet<_>>();
        for def in &ir.model.product_definitions {
            let id = def.id.as_str();
            if top_level_defs.contains(id) {
                continue;
            }
            let has_local_mesh = local_meshes.contains(id);
            if matches!(def.storage, Storage::External(_))
                && def.bodies.is_empty()
                && def.occurrences.is_empty()
                && !has_local_mesh
            {
                continue;
            }
            idef_set.insert(id);
            idef_defs.push(def);
        }

        let mut body_to_def = HashMap::new();
        let mut occ_to_def = HashMap::new();
        for def in &ir.model.product_definitions {
            for body_id in &def.bodies {
                body_to_def.insert(body_id.as_str(), &def.id);
            }
            for occ_id in &def.occurrences {
                occ_to_def.insert(occ_id.as_str(), &def.id);
            }
        }
        let mut mesh_to_def = HashMap::new();
        for mesh in &ir.model.tessellations {
            match &mesh.of {
                Meshed::Definition { definition, .. } => {
                    mesh_to_def.insert(mesh.id.as_str(), definition);
                }
                Meshed::Body { body, .. } => {
                    if let Some(&def_id) = body_to_def.get(body.as_str()) {
                        mesh_to_def.insert(mesh.id.as_str(), def_id);
                    }
                }
                _ => {}
            }
        }

        let idef_members = idef_set
            .iter()
            .map(|&id| (id, Vec::new()))
            .collect::<HashMap<_, _>>();
        let idef_boxes = idef_set
            .iter()
            .map(|&id| (id, BBox::empty()))
            .collect::<HashMap<_, _>>();
        let single_root_body_name = if top_level_defs.len() == 1 && ir.geometry.bodies.len() == 1 {
            let body = &ir.geometry.bodies[0];
            top_level_defs
                .iter()
                .next()
                .and_then(|&top_id| defs_by_id.get(top_id).copied())
                .filter(|def| {
                    def.bodies.len() == 1
                        && def.bodies[0].as_str() == body.id.as_str()
                        && body.name.as_deref().is_none_or(|n| n.trim().is_empty())
                })
                .and_then(definition_name)
                .map(|name| (body.id.as_str(), name))
        } else {
            None
        };

        Self {
            top_level_defs,
            idef_defs,
            idef_set,
            defs_by_id,
            occs_by_id,
            body_to_def,
            mesh_to_def,
            occ_to_def,
            idef_members,
            idef_boxes,
            presence: Presence::new(ir),
            suppressed_occurrences: Vec::new(),
            rolled_back_occurrences: Vec::new(),
            root_occurrences: Vec::new(),
            external_occurrences: Vec::new(),
            cyclic_occurrences: Vec::new(),
            omitted_occurrence_values: Vec::new(),
            omitted_definition_values: Vec::new(),
            cut_names: Vec::new(),
            single_root_body_name,
            written_def_names: HashMap::new(),
        }
    }

    pub(super) fn body_owner(&self, body_id: &str) -> Option<&'a ProductDefinitionId> {
        self.body_to_def.get(body_id).copied()
    }

    pub(super) fn mesh_owner(&self, mesh_id: &str) -> Option<&'a ProductDefinitionId> {
        self.mesh_to_def.get(mesh_id).copied()
    }

    pub(super) fn is_idef_body(&self, body_id: &str) -> bool {
        self.body_to_def
            .get(body_id)
            .is_some_and(|def_id| self.idef_set.contains(def_id.as_str()))
    }

    pub(super) fn is_idef_mesh(&self, mesh_id: &str) -> bool {
        self.mesh_to_def
            .get(mesh_id)
            .is_some_and(|def_id| self.idef_set.contains(def_id.as_str()))
    }

    pub(super) fn fallback_body_name(&self, body_id: &str) -> Option<&'a str> {
        self.single_root_body_name
            .filter(|(id, _)| *id == body_id)
            .map(|(_, name)| name)
    }

    pub(super) fn record_body_object(
        &mut self,
        body_id: &str,
        object_id: [u8; 16],
        bbox: BBox,
        written_name: Option<&str>,
    ) {
        let owner = self.body_owner(body_id);
        self.record_member(owner, object_id, bbox);
        if let (Some(def_id), Some(name)) = (owner, written_name) {
            if !name.trim().is_empty() {
                self.written_def_names
                    .entry(def_id.as_str().to_owned())
                    .or_default()
                    .insert(name.to_owned());
            }
        }
    }

    pub(super) fn record_mesh_object(&mut self, mesh_id: &str, object_id: [u8; 16], bbox: BBox) {
        self.record_member(self.mesh_owner(mesh_id), object_id, bbox);
    }

    fn record_member(
        &mut self,
        def_id: Option<&ProductDefinitionId>,
        object_id: [u8; 16],
        bbox: BBox,
    ) {
        let Some(def_id) = def_id.map(ProductDefinitionId::as_str) else {
            return;
        };
        if self.idef_set.contains(def_id) {
            if let Some(members) = self.idef_members.get_mut(def_id) {
                members.push(object_id);
            }
            if let Some(box_) = self.idef_boxes.get_mut(def_id) {
                box_.union(bbox);
            }
        }
    }

    /// The instance definitions, each after those that it places, and the
    /// occurrences that place a definition inside itself.
    fn definition_order(&self) -> (Vec<&'a ProductDefinition>, BTreeSet<&'a str>) {
        let places = self
            .idef_defs
            .iter()
            .enumerate()
            .map(|(at, def)| (def.id.as_str(), at))
            .collect::<HashMap<_, _>>();
        let placed = self
            .idef_defs
            .iter()
            .map(|def| {
                let placed = def.occurrences.iter().filter_map(|id| {
                    let occ = self.occs_by_id.get(id.as_str())?;
                    Some((id.as_str(), *places.get(occ.prototype.as_str())?))
                });
                placed.collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let mut cyclic_occs = BTreeSet::new();
        let mut walk = Descent::new(u64::MAX);
        for start in 0..placed.len() {
            walk.start(start);
            while let Some((at, edge)) = walk.next_edge(|at: usize| placed[at].len()) {
                let (occ_id, proto) = placed[at][edge];
                if walk.enter(proto).is_err() {
                    cyclic_occs.insert(occ_id);
                }
            }
        }
        let order = dependency_order(
            placed.len(),
            |at| {
                let kept = placed[at]
                    .iter()
                    .filter(|(occ_id, _)| !cyclic_occs.contains(occ_id));
                kept.map(|(_, proto)| *proto)
            },
            |at| at,
        );
        let order = order.into_iter().map(|at| self.idef_defs[at]).collect();
        (order, cyclic_occs)
    }

    pub(super) fn emit_references_and_definitions(
        &mut self,
        ir: &'a CadIr,
        archive_version: RhinoArchiveVersion,
        materials: &mut MaterialPlan<'_>,
        records: &mut super::Records,
    ) -> Result<(Vec<Vec<u8>>, Option<String>), CodecError> {
        let (order, cyclic_occs) = self.definition_order();
        let mut visited_occurrences = BTreeSet::new();

        for def in &order {
            self.emit_definition_occurrences(
                def,
                Some(def.id.as_str()),
                &cyclic_occs,
                &mut visited_occurrences,
                materials,
                records,
            )?;
        }

        let top_defs: Vec<&ProductDefinition> = ir
            .model
            .product_definitions
            .iter()
            .filter(|def| self.top_level_defs.contains(def.id.as_str()))
            .collect();
        for def in top_defs {
            self.emit_definition_occurrences(
                def,
                None,
                &cyclic_occs,
                &mut visited_occurrences,
                materials,
                records,
            )?;
        }

        for occ in &ir.model.occurrences {
            if !visited_occurrences.contains(occ.id.as_str()) {
                records.omitted.push((
                    occ.id.as_str().to_owned(),
                    "it is not owned by a written product definition".to_owned(),
                ));
            }
        }

        let mut definitions = Vec::with_capacity(self.idef_defs.len());
        for (pos, def) in self.idef_defs.clone().into_iter().enumerate() {
            let def_id = def.id.as_str();
            let raw_name = definition_name(def).unwrap_or("");
            let cut_name = super::written_name(Some(raw_name)).unwrap_or("");
            if cut_name != raw_name {
                self.cut_names.push(def_id.to_owned());
            }
            let raw_desc = def.description.as_deref().unwrap_or("");
            let cut_desc = super::written_name(Some(raw_desc)).unwrap_or("");
            if cut_desc != raw_desc {
                self.omitted_definition_values.push((
                    def_id.to_owned(),
                    "truncated its description at a NUL character".to_owned(),
                ));
            }
            self.omit_definition_values(def);

            let index = super::native_i32_count(
                pos,
                "instance definition count exceeds the Rhino archive index range".into(),
            )?;
            let members = self.idef_members.get(def_id).map_or(&[][..], Vec::as_slice);
            let bbox = self
                .idef_boxes
                .get(def_id)
                .copied()
                .unwrap_or_else(BBox::empty);
            definitions.push(encode_instance_definition(
                super::object_uuid(&format!("idef:{def_id}")),
                index,
                cut_name,
                cut_desc,
                bbox,
                members,
                archive_version,
            )?);
        }

        let mut notes: Option<String> = None;
        for def in &ir.model.product_definitions {
            if !self.top_level_defs.contains(def.id.as_str()) {
                continue;
            }
            if let Some(raw_name) = definition_name(def) {
                let cut_name = super::written_name(Some(raw_name)).unwrap_or("");
                let held_by_body = self
                    .written_def_names
                    .get(def.id.as_str())
                    .is_some_and(|names| names.contains(cut_name));
                if !held_by_body {
                    self.omitted_definition_values.push((
                        def.id.as_str().to_owned(),
                        "omits its name, which no top-level 3DM record holds".to_owned(),
                    ));
                } else if cut_name != raw_name
                    && self
                        .single_root_body_name
                        .is_none_or(|(_, fallback)| fallback != raw_name)
                {
                    self.omitted_definition_values.push((
                        def.id.as_str().to_owned(),
                        "truncated its name at a NUL character".to_owned(),
                    ));
                }
            }
            if let Some(raw_desc) = def
                .description
                .as_deref()
                .filter(|desc| !desc.trim().is_empty())
            {
                let cut_desc = super::written_name(Some(raw_desc)).unwrap_or("");
                match notes.as_deref() {
                    None => {
                        if cut_desc != raw_desc {
                            self.omitted_definition_values.push((
                                def.id.as_str().to_owned(),
                                "truncated its description at a NUL character".to_owned(),
                            ));
                        }
                        notes = Some(cut_desc.to_owned());
                    }
                    Some(existing) if existing == cut_desc => {
                        if cut_desc != raw_desc {
                            self.omitted_definition_values.push((
                                def.id.as_str().to_owned(),
                                "truncated its description at a NUL character".to_owned(),
                            ));
                        }
                    }
                    Some(_) => {
                        self.omitted_definition_values.push((
                            def.id.as_str().to_owned(),
                            "omits its description because document notes hold another description"
                                .to_owned(),
                        ));
                    }
                }
            }
            self.omit_definition_values(def);
        }

        Ok((definitions, notes))
    }

    /// Names the values of `def` that no 3DM record holds.
    fn omit_definition_values(&mut self, def: &ProductDefinition) {
        for (stated, values) in [
            (
                !def.instance_bodies.is_empty(),
                "per-instance body overrides",
            ),
            (
                def.representations.is_some() || def.default_representation.is_some(),
                "representations",
            ),
            (
                def.part_number.is_some() || def.title.is_some() || !def.bom_properties.is_empty(),
                "BOM identity fields",
            ),
            (
                def.generated_from.is_some(),
                "table-driven factory metadata",
            ),
            (def.general_tolerance.is_some(), "general tolerance rules"),
        ] {
            if stated {
                self.omitted_definition_values.push((
                    def.id.as_str().to_owned(),
                    format!("omits {values}, which 3DM does not hold"),
                ));
            }
        }
    }

    fn emit_definition_occurrences(
        &mut self,
        owner: &'a ProductDefinition,
        parent_idef_id: Option<&'a str>,
        cyclic_occs: &BTreeSet<&'a str>,
        visited_occurrences: &mut BTreeSet<&'a str>,
        materials: &mut MaterialPlan<'_>,
        records: &mut super::Records,
    ) -> Result<(), CodecError> {
        for occ_id in &owner.occurrences {
            let occ_key = occ_id.as_str();
            visited_occurrences.insert(occ_key);
            let Some(&occ) = self.occs_by_id.get(occ_key) else {
                records.omitted.push((
                    occ_key.to_owned(),
                    "occurrence record is missing from model.occurrences".to_owned(),
                ));
                continue;
            };
            if cyclic_occs.contains(occ_key) {
                self.cyclic_occurrences.push(occ_key.to_owned());
                continue;
            }
            let proto_id = occ.prototype.as_str();
            if !self.defs_by_id.contains_key(proto_id) {
                records.omitted.push((
                    occ_key.to_owned(),
                    format!("references missing prototype definition {proto_id}"),
                ));
                continue;
            }
            match self.presence.absence(&[occ]) {
                Some(Absence::RolledBack) => {
                    self.rolled_back_occurrences.push(occ_key.to_owned());
                    continue;
                }
                Some(Absence::Suppressed | Absence::Inactive) => {
                    self.suppressed_occurrences.push(occ_key.to_owned());
                    continue;
                }
                None => {}
            }
            if !self.idef_set.contains(proto_id) {
                if self.top_level_defs.contains(proto_id) {
                    self.root_occurrences.push(occ_key.to_owned());
                } else {
                    self.external_occurrences.push(occ_key.to_owned());
                }
                continue;
            }

            if !occ.overrides.is_empty() {
                self.omitted_occurrence_values.push((
                    occ_key.to_owned(),
                    "omits nested overrides, which a 3DM instance reference does not hold"
                        .to_owned(),
                ));
            }
            if occ.representation.is_some() {
                self.omitted_occurrence_values.push((
                    occ_key.to_owned(),
                    "omits representation selection, which a 3DM instance reference does not hold"
                        .to_owned(),
                ));
            }
            if occ.excluded_from_bom == Some(true) {
                self.omitted_occurrence_values.push((
                    occ_key.to_owned(),
                    "omits BOM exclusion flag, which a 3DM instance reference does not hold"
                        .to_owned(),
                ));
            }

            if occ.transform.is_none() {
                self.omitted_occurrence_values.push((
                    occ_key.to_owned(),
                    "states no placement transform and was placed at the origin".to_owned(),
                ));
            }
            let transform = occ.transform.unwrap_or_else(Transform::identity);
            let proto_box = self
                .idef_boxes
                .get(proto_id)
                .copied()
                .unwrap_or_else(BBox::empty);
            let iref_box = proto_box.transformed(transform);
            let iref_identity = format!("iref:{occ_key}");
            let raw_name = occ.name.as_deref();
            let cut_name = super::written_name(raw_name);
            if raw_name != cut_name {
                self.cut_names.push(occ_key.to_owned());
            }
            let owner_def = self.occ_to_def.get(occ_key).copied();
            let mut style = materials.object_style(&occ.id, owner_def, occ.visible);
            style.idef_member = parent_idef_id.is_some();
            let built = build_instance_ref_record(
                &iref_identity,
                super::object_uuid(&format!("idef:{proto_id}")),
                transform,
                iref_box,
                cut_name,
                style,
            );
            if !records.write_record(occ_key, built)? {
                continue;
            }
            if let Some(parent_id) = parent_idef_id {
                if let Some(members) = self.idef_members.get_mut(parent_id) {
                    members.push(super::object_uuid(&iref_identity));
                }
                if let Some(box_) = self.idef_boxes.get_mut(parent_id) {
                    box_.union(iref_box);
                }
            }
        }
        Ok(())
    }

    pub(super) fn into_losses(self) -> Vec<LossNote> {
        let mut losses = Vec::new();
        losses.extend(RhinoLossCode::WriterAttributesOmitted.listed(
            "writes these instance definition or reference names up to their first NUL character, which ends a 3DM name",
            self.cut_names,
        ));
        losses.extend(RhinoLossCode::WriterRecordOmitted.listed(
            "these suppressed occurrences are not written because 3DM instance references hold no suppression state",
            self.suppressed_occurrences,
        ));
        losses.extend(RhinoLossCode::WriterRecordOmitted.listed(
            "these occurrences do not exist at the rollback of their history and are not written",
            self.rolled_back_occurrences,
        ));
        losses.extend(RhinoLossCode::WriterRecordOmitted.listed(
            "these occurrences place a root or top-level definition and are not written",
            self.root_occurrences,
        ));
        losses.extend(RhinoLossCode::WriterRecordOmitted.listed(
            "these occurrences place an external or unrepresentable definition without local geometry and are not written",
            self.external_occurrences,
        ));
        losses.extend(RhinoLossCode::WriterRecordOmitted.listed(
            "these occurrences form a definition cycle and are not written",
            self.cyclic_occurrences,
        ));
        for (id, reason) in self.omitted_occurrence_values {
            losses.push(RhinoLossCode::WriterValueOmitted.note(format!(
                "occurrence {id} is written as an instance reference that {reason}"
            )));
        }
        for (id, reason) in self.omitted_definition_values {
            losses.push(RhinoLossCode::WriterValueOmitted.note(format!(
                "the written form of product definition {id} {reason}"
            )));
        }
        losses
    }
}

fn build_instance_ref_record(
    identity: &str,
    definition_id: [u8; 16],
    transform: Transform,
    bbox: BBox,
    name: Option<&str>,
    style: super::materials::ObjectStyle,
) -> Result<Vec<u8>, CodecError> {
    check_invertible_affine(transform).map_err(|refusal| {
        CodecError::NotImplemented(match refusal {
            InverseRefusal::NotIdentity => format!("instance transform {refusal}"),
            InverseRefusal::Inverse(error) | InverseRefusal::Product(error) => {
                format!("instance transform cannot be written to 3DM: {error}")
            }
        })
    })?;
    let mut payload = vec![0x10];
    payload.extend(definition_id);
    for row in transform.rows() {
        for value in row {
            payload.extend(value.to_le_bytes());
        }
    }
    for value in bbox.to_array() {
        payload.extend(value.to_le_bytes());
    }
    super::attributed_object_record_styled(
        INSTANCE_REFERENCE_OBJECT_TYPE,
        crate::instances::INSTANCE_REFERENCE_UUID.to_wire(),
        super::ObjectPayload::Direct(&payload),
        identity,
        name,
        style,
    )
}

fn encode_instance_definition(
    id: [u8; 16],
    index: i32,
    name: &str,
    description: &str,
    bbox: BBox,
    members: &[[u8; 16]],
    archive_version: RhinoArchiveVersion,
) -> Result<Vec<u8>, CodecError> {
    let unit_detail = {
        let mut body = 1_i32.to_le_bytes().to_vec();
        body.extend(0_i32.to_le_bytes());
        body.extend(2_u32.to_le_bytes());
        body.extend(0.001_f64.to_le_bytes());
        body.extend(super::utf16("")?);
        super::crc_chunk(TCODE_ANONYMOUS, &body)?
    };
    let member_count = super::native_i32_count(
        members.len(),
        "instance definition member count exceeds native i32".into(),
    )?;

    let (class_data, class_direct) = if archive_version == RhinoArchiveVersion::V5 {
        let mut payload = vec![0x16];
        payload.extend(id);
        payload.extend(member_count.to_le_bytes());
        for member in members {
            payload.extend(member);
        }
        payload.extend(super::utf16(name)?);
        payload.extend(super::utf16(description)?);
        payload.extend(super::utf16("")?);
        payload.extend(super::utf16("")?);
        for value in bbox.to_array() {
            payload.extend(value.to_le_bytes());
        }
        payload.extend(1_u32.to_le_bytes());
        payload.extend(super::utf16("")?);
        payload.extend([0_u8; 48]);
        payload.extend(2_u32.to_le_bytes());
        payload.extend(0.001_f64.to_le_bytes());
        payload.push(0);
        let mut direct = payload.clone();
        payload.extend(&unit_detail);
        let tail = [
            0_i32.to_le_bytes().as_slice(),
            0_u32.to_le_bytes().as_slice(),
        ]
        .concat();
        payload.extend(&tail);
        direct.extend(&tail);
        (payload, direct)
    } else {
        let mut outer = 1_i32.to_le_bytes().to_vec();
        outer.extend(0_i32.to_le_bytes());
        let mut direct = outer.clone();
        outer.extend(model_component_attributes(id, Some(index), name)?);
        let def_type = 1_u32.to_le_bytes();
        outer.extend(def_type);
        direct.extend(def_type);
        outer.extend(&unit_detail);
        let mut middle = Vec::new();
        middle.extend(super::utf16(description)?);
        middle.extend(super::utf16("")?);
        middle.extend(super::utf16("")?);
        for value in bbox.to_array() {
            middle.extend(value.to_le_bytes());
        }
        middle.push(1);
        middle.extend(member_count.to_le_bytes());
        for member in members {
            middle.extend(member);
        }
        middle.push(0);
        outer.extend(&middle);
        direct.extend(&middle);
        let anon = super::crc_chunk_with_direct(TCODE_ANONYMOUS, &outer, &direct)?;
        (anon, Vec::new())
    };

    let wrapper = super::class_wrapper_parts(
        crate::instances::INSTANCE_DEFINITION_UUID.to_wire(),
        &class_data,
        Some(&class_direct),
        &[],
    )?;
    super::zero_crc_chunk(TCODE_INSTANCE_DEFINITION_RECORD, &wrapper)
}
