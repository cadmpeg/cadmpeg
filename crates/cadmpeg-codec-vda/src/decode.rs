// SPDX-License-Identifier: Apache-2.0
//! DIN 66301 `VDA-FS` inspection, dialect classification, and CADIR v11 decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::codec::{Confidence, DecodeBody, Decoded};
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, LayerId, PointCloudId, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::point_cloud::PointCloud;
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    FinitePoint3, FiniteReal, FiniteVector3, IncreasingParameterInterval, OrthonormalFrame3,
    PositiveLength,
};
use cadmpeg_ir::topology::{
    Body, BodyKind, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Point, Region, Sense, Shell,
    Vertex,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{Tolerances, COINCIDENCE_TOLERANCE};
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::{
    CadIr, ContainerKind, ContainerSummary, ExternalDocument, SourceFidelity, SourceMeta,
};

use crate::detect;
use crate::ids;
use crate::loss::VdaLossCode;
use crate::parser::{self, VdaDocument, VdaEntity, VdaEntityRecord, VdaLengthUnit};
use crate::polynomial::{self, PolyCurveSegment, PolySurfPatch, SurfEvalRef};
use crate::trim::{self, ConsEntry, CurveEntry, TrimmedFaceInfo, TrimmedFaceInput};

const EPS_FULL_CIRCLE_DEG: f64 = 1.0e-5;
const EPS_VECTOR_NORM: f64 = 1.0e-12;
const EPS_CLOSED_ENDPOINT: f64 = 1.0e-5;

// resource-cap: MAX_TRANSFORM_DEPTH = 2
const MAX_TRANSFORM_DEPTH: usize = 32;

// resource-cap: MAX_GROUP_EXPAND_DEPTH = 2
const MAX_GROUP_EXPAND_DEPTH: usize = 32;

pub(crate) fn classify(
    _ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<DialectLayers, CodecError> {
    let bytes = root.window();
    if detect::detect_whole(bytes) == Confidence::No {
        return Err(CodecError::WrongFormat(
            "not a DIN 66301 VDA-FS ASCII file".to_owned(),
        ));
    }
    let doc = parser::parse(bytes, true);
    Ok(doc.dialect().layers(declared_entries(&doc)))
}

pub(crate) fn inspect(
    _ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let bytes = root.window();
    if detect::detect_whole(bytes) == Confidence::No {
        return Err(CodecError::WrongFormat(
            "not a DIN 66301 VDA-FS ASCII file".to_owned(),
        ));
    }
    let doc = parser::parse(bytes, true);
    let dialect = doc.dialect();

    let mut entries = Vec::new();
    if let Some(header_name) = &doc.header_name {
        let mut attrs = BTreeMap::new();
        attrs.insert("lines".to_owned(), doc.header.line_count.to_string());
        if let Some(unit) = doc.header.unit {
            attrs.insert("unit".to_owned(), unit.label().to_owned());
        }
        entries.push(ContainerEntry {
            name: format!("HEADER:{header_name}"),
            role: ContainerRole::Metadata,
            storage: EntryStorage::verbatim(VerbatimLabel::Stored, 0),
            attributes: attrs,
        });
    }

    let total_entities: u64 = doc.entity_type_counts.values().copied().sum();
    let mut entity_attrs = BTreeMap::new();
    entity_attrs.insert("count".to_owned(), total_entities.to_string());
    for (kw, count) in &doc.entity_type_counts {
        entity_attrs.insert(kw.to_ascii_lowercase(), count.to_string());
    }
    entries.push(ContainerEntry {
        name: "ENTITIES".to_owned(),
        role: ContainerRole::ModelData,
        storage: EntryStorage::verbatim(VerbatimLabel::Stored, u64_from_index(bytes.len())),
        attributes: entity_attrs,
    });

    let notes = vec![format!(
        "DIN 66301 VDA-FS {} ({} header line(s), {} statement(s), {})",
        dialect.label(),
        doc.header.line_count,
        total_entities,
        if doc.has_end {
            "END present"
        } else {
            "END absent"
        }
    )];

    Ok(ContainerSummary::new(
        dialect.layers(declared_entries(&doc)),
        ContainerKind::FixedAscii,
        entries,
        doc.losses,
        notes,
    ))
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let bytes = root.window();
    if detect::detect_whole(bytes) == Confidence::No {
        return Err(CodecError::WrongFormat(
            "not a DIN 66301 VDA-FS ASCII file".to_owned(),
        ));
    }

    let doc = parser::parse(bytes, ctx.container_only());
    let dialect = doc.dialect();
    let mut losses = doc.losses.clone();
    let attributes = build_attributes(&doc);
    let declared = declared_entries(&doc);

    let mut ir = CadIr::empty();
    let unit = doc.header.unit.unwrap_or(VdaLengthUnit::Millimeter);
    let scale = unit.to_mm_factor();

    if let Some(raw_tol) = doc.header.tolerance {
        let linear_mm = raw_tol * scale;
        if let Some(pos) = PositiveLength::new(linear_mm) {
            ir.tolerances = Tolerances {
                linear: pos,
                angular: ir.tolerances.angular,
            };
        }
    }

    let root_product_id = ids::root_product()?;
    let mut given_up: Vec<GivenUpPart> = Vec::new();

    if !ctx.container_only() {
        let tolerance = ir.tolerances.linear.get().max(COINCIDENCE_TOLERANCE);
        let mut state = LowerState {
            ctx,
            root_start: u64_from_index(root.start()),
            scale,
            tolerance,
            root_product_id: &root_product_id,
            ir: &mut ir,
            losses: &mut losses,
            given_up: &mut given_up,
            next_body_ord: 0,
            reg: LoweredRegistry::default(),
        };
        state.lower_document(&doc)?;
    }

    // discarded-value: state_root_definition registers the root product and binds all bodies
    let _ = ir.state_root_definition(ctx, root_product_id, ExternalDocument::default())?;

    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;

    ir.source = Some(SourceMeta::classified(dialect.layers(declared), attributes));
    ir.finalize();

    let geometry_transferred = ir.has_transferred_geometry();
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), geometry_transferred));
    body.losses = losses;

    Ok(Decoded {
        ir,
        source_fidelity,
        body,
    })
}

#[derive(Debug, Default)]
struct LoweredRegistry {
    bodies_by_name: BTreeMap<String, Vec<BodyId>>,
    point_clouds_by_name: BTreeMap<String, PointCloudId>,
    groups_by_name: BTreeMap<String, Vec<String>>,
    transforms_by_name: BTreeMap<String, Transform>,
    used_transforms: BTreeSet<String>,
}

struct LowerState<'a, 'ctx> {
    ctx: &'a DecodeContext<'ctx>,
    root_start: u64,
    scale: f64,
    tolerance: f64,
    root_product_id: &'a ProductDefinitionId,
    ir: &'a mut CadIr,
    losses: &'a mut Vec<LossNote>,
    given_up: &'a mut Vec<GivenUpPart>,
    next_body_ord: usize,
    reg: LoweredRegistry,
}

struct CircleSpec {
    center: [f64; 3],
    radius: f64,
    u_dir: [f64; 3],
    v_dir: [f64; 3],
    start_deg: f64,
    end_deg: f64,
}

struct SurfSpec<'a> {
    source_ordinal: usize,
    name: &'a str,
    u_knots: &'a [f64],
    v_knots: &'a [f64],
    nu: usize,
    nv: usize,
    patches: &'a [PolySurfPatch],
}

impl LowerState<'_, '_> {
    fn next_body_ordinal(&mut self) -> Result<usize, CodecError> {
        let ord = self.next_body_ord;
        self.next_body_ord = self
            .next_body_ord
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("VDA body ordinal overflow"))?;
        Ok(ord)
    }

    fn give_up_record(
        &mut self,
        kind: &'static str,
        name: &str,
        error: CodecError,
    ) -> Result<(), CodecError> {
        let part = Part::at("vda", kind, self.root_start, &[], [ArenaClass::Model]).named(name);
        self.given_up
            .push(self.ctx.give_up_part(part, Cause::Unreadable, error)?);
        Ok(())
    }

    fn lower_document(&mut self, doc: &VdaDocument) -> Result<(), CodecError> {
        let mut surf_by_name: BTreeMap<String, &VdaEntityRecord> = BTreeMap::new();
        let mut cons_by_name: BTreeMap<String, ConsEntry<'_>> = BTreeMap::new();
        let mut curve_by_name: BTreeMap<String, CurveEntry<'_>> = BTreeMap::new();
        let mut face_surfs: BTreeSet<String> = BTreeSet::new();
        let mut face_cons: BTreeSet<String> = BTreeSet::new();
        let mut top_records: Vec<&VdaEntityRecord> = Vec::new();
        let mut raw_tmats: BTreeMap<String, [[f64; 4]; 3]> = BTreeMap::new();
        let mut raw_tlists: BTreeMap<String, Vec<String>> = BTreeMap::new();

        for record in &doc.entities {
            match &record.kind {
                VdaEntity::Surf { .. } => {
                    surf_by_name.insert(record.name.clone(), record);
                }
                VdaEntity::Curve { knots, segments } => {
                    curve_by_name.insert(record.name.clone(), CurveEntry { knots, segments });
                }
                VdaEntity::Cons {
                    surf_name,
                    partner,
                    knots,
                    segments,
                } => {
                    if polynomial::validate_cons(knots, segments).is_ok() {
                        cons_by_name.insert(
                            record.name.clone(),
                            ConsEntry {
                                surf_name,
                                partner: partner.as_ref(),
                                knots,
                                segments,
                            },
                        );
                    }
                }
                VdaEntity::Face { surf_name, loops } => {
                    face_surfs.insert(surf_name.clone());
                    for lp in loops {
                        for seg in lp {
                            face_cons.insert(seg.cons_name.clone());
                        }
                    }
                }
                VdaEntity::Top { .. } => {
                    top_records.push(record);
                }
                VdaEntity::Tmat { rows } => {
                    raw_tmats.insert(record.name.clone(), *rows);
                }
                VdaEntity::Tlist { tmats } => {
                    raw_tlists.insert(record.name.clone(), tmats.clone());
                }
                VdaEntity::Group { members } | VdaEntity::Set { members } => {
                    self.reg
                        .groups_by_name
                        .insert(record.name.clone(), members.clone());
                }
                _ => {}
            }
        }

        for (name, rows) in &raw_tmats {
            let scaled = scale_transform_translation(*rows, self.scale);
            if let Some(tf) = Transform::affine(scaled) {
                self.reg.transforms_by_name.insert(name.clone(), tf);
            } else {
                self.losses.push(
                    VdaLossCode::EntityInvalid
                        .note(format!("TMAT '{name}' has non-finite coefficients")),
                );
            }
        }
        for name in raw_tlists.keys() {
            let mut visiting = BTreeSet::new();
            match resolve_tlist(
                name,
                &raw_tlists,
                &self.reg.transforms_by_name,
                &mut visiting,
                0,
            ) {
                Ok(tf) => {
                    self.reg.transforms_by_name.insert(name.clone(), tf);
                }
                Err(reason) => {
                    self.losses
                        .push(VdaLossCode::EntityInvalid.note(format!("TLIST '{name}': {reason}")));
                }
            }
        }

        // Collect TRANS/COPY statements that precede the earliest TOP statement
        // referencing a FACE, so transformed faces stitch in common 3D space.
        let mut pre_top_face_transforms: BTreeMap<String, Transform> = BTreeMap::new();
        let mut baked_trans_ordinals: BTreeSet<usize> = BTreeSet::new();
        let first_top_ordinal = top_records.iter().map(|r| r.ordinal).min();
        if let Some(top_ord) = first_top_ordinal {
            let face_names: BTreeSet<&str> = doc
                .entities
                .iter()
                .filter_map(|r| matches!(r.kind, VdaEntity::Face { .. }).then_some(r.name.as_str()))
                .collect();
            for record in &doc.entities {
                if record.ordinal >= top_ord {
                    continue;
                }
                if let VdaEntity::Trans {
                    first,
                    second,
                    is_copy: _,
                } = &record.kind
                {
                    let (target, tmat) = if self.reg.transforms_by_name.contains_key(second) {
                        (first.as_str(), second.as_str())
                    } else if self.reg.transforms_by_name.contains_key(first) {
                        (second.as_str(), first.as_str())
                    } else {
                        continue;
                    };
                    if !face_names.contains(target) {
                        continue;
                    }
                    if let Some(&tf) = self.reg.transforms_by_name.get(tmat) {
                        let composed = match pre_top_face_transforms.get(target).copied() {
                            Some(existing) => tf.compose(existing).unwrap_or(tf),
                            None => tf,
                        };
                        pre_top_face_transforms.insert(target.to_owned(), composed);
                        baked_trans_ordinals.insert(record.ordinal);
                        self.reg.used_transforms.insert(tmat.to_owned());
                    }
                }
            }
        }

        let mut trimmed_faces: Vec<TrimmedFaceInfo> = Vec::new();
        let mut deferred_transforms: Vec<&VdaEntityRecord> = Vec::new();

        for record in &doc.entities {
            let outcome = self.ctx.run_part(|| match &record.kind {
                VdaEntity::Point(coords) => self.lower_point(record, *coords),
                VdaEntity::Pset(points) => self.lower_pset(record, points, None),
                VdaEntity::Mdi(items) => {
                    let positions: Vec<[f64; 3]> = items.iter().map(|(p, _)| *p).collect();
                    let normals: Vec<[f64; 3]> = items.iter().map(|(_, n)| *n).collect();
                    self.lower_pset(record, &positions, Some(&normals))
                }
                VdaEntity::Circle {
                    center,
                    radius,
                    u_dir,
                    v_dir,
                    start_deg,
                    end_deg,
                } => self.lower_circle(
                    record,
                    &CircleSpec {
                        center: *center,
                        radius: *radius,
                        u_dir: *u_dir,
                        v_dir: *v_dir,
                        start_deg: *start_deg,
                        end_deg: *end_deg,
                    },
                ),
                VdaEntity::Curve { knots, segments } => self.lower_curve(record, knots, segments),
                VdaEntity::Surf {
                    u_knots,
                    v_knots,
                    nu,
                    nv,
                    patches,
                } => {
                    if face_surfs.contains(&record.name) {
                        return Ok(());
                    }
                    self.lower_surf(&SurfSpec {
                        source_ordinal: record.ordinal,
                        name: &record.name,
                        u_knots,
                        v_knots,
                        nu: *nu,
                        nv: *nv,
                        patches,
                    })
                }
                VdaEntity::Cons {
                    surf_name,
                    partner: _,
                    knots,
                    segments,
                } => {
                    if let Err(reason) = polynomial::validate_cons(knots, segments) {
                        self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                            "CONS '{}' at line {}: {reason}",
                            record.name, record.line
                        )));
                    } else if !face_cons.contains(&record.name) {
                        self.losses.push(VdaLossCode::ConsNotTransferred.note(format!(
                            "standalone CONS '{}' on surface '{}' ({} segment(s)) has no standalone neutral pcurve carrier",
                            record.name,
                            surf_name,
                            segments.len()
                        )));
                    }
                    Ok(())
                }
                VdaEntity::Face { surf_name, loops } => {
                    if let Some(surf_rec) = surf_by_name.get(surf_name) {
                        if let VdaEntity::Surf {
                            u_knots,
                            v_knots,
                            nu,
                            nv,
                            patches,
                        } = &surf_rec.kind
                        {
                            let pre_tf = pre_top_face_transforms.get(&record.name).copied();
                            let body_ord = self.next_body_ordinal()?;
                            let surf_ref = SurfEvalRef {
                                u_knots,
                                v_knots,
                                nu: *nu,
                                nv: *nv,
                                patches,
                                scale: self.scale,
                            };
                            if !loops.is_empty() {
                                match trim::try_lower_trimmed_face(
                                    self.ctx,
                                    self.ir,
                                    &TrimmedFaceInput {
                                        face_record: record,
                                        surf_name,
                                        surf_ref: &surf_ref,
                                        loops,
                                        cons_by_name: &cons_by_name,
                                        curve_by_name: &curve_by_name,
                                        pre_transform: pre_tf,
                                        body_ord,
                                        tolerance: self.tolerance,
                                    },
                                )? {
                                    Ok(info) => {
                                        if info.hole_in_hole {
                                            self.losses.push(VdaLossCode::HoleInsideHole.note(
                                                format!(
                                                    "FACE '{}' has a hole inside another hole; \
                                                     both are kept as holes of the face",
                                                    record.name
                                                ),
                                            ));
                                        }
                                        self.reg
                                            .bodies_by_name
                                            .entry(record.name.clone())
                                            .or_default()
                                            .push(info.body_id.clone());
                                        trimmed_faces.push(info);
                                        return Ok(());
                                    }
                                    Err(reason) => {
                                        self.losses.push(
                                            VdaLossCode::FaceTrimmingNotTransferred.note(format!(
                                                "FACE '{}' on SURF '{}' transferred as untrimmed sheet face: {reason}",
                                                record.name, surf_name
                                            )),
                                        );
                                    }
                                }
                            }
                            self.lower_surf(&SurfSpec {
                                source_ordinal: record.ordinal,
                                name: &record.name,
                                u_knots,
                                v_knots,
                                nu: *nu,
                                nv: *nv,
                                patches,
                            })?;
                            if let Some(tf) = pre_tf {
                                if let Some(ids) = self.reg.bodies_by_name.get(&record.name) {
                                    for body_id in ids {
                                        if let Some(body) = self
                                            .ir
                                            .geometry
                                            .bodies
                                            .iter_mut()
                                            .find(|b| &b.id == body_id)
                                        {
                                            body.transform = Some(tf);
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                            "FACE '{}' at line {} references unknown SURF '{surf_name}'",
                            record.name, record.line
                        )));
                    }
                    Ok(())
                }
                VdaEntity::Top { .. } => Ok(()),
                VdaEntity::Trans { .. } => {
                    if baked_trans_ordinals.contains(&record.ordinal) {
                        if let Some(bodies) = self
                            .reg
                            .bodies_by_name
                            .get(match &record.kind {
                                VdaEntity::Trans { first, second, .. } => {
                                    if self.reg.transforms_by_name.contains_key(second) {
                                        first.as_str()
                                    } else {
                                        second.as_str()
                                    }
                                }
                                _ => "",
                            })
                            .cloned()
                        {
                            self.reg
                                .bodies_by_name
                                .entry(record.name.clone())
                                .or_default()
                                .extend(bodies);
                        }
                    } else {
                        deferred_transforms.push(record);
                    }
                    Ok(())
                }
                VdaEntity::Unsupported { keyword } => {
                    self.losses
                        .push(VdaLossCode::UnsupportedEntity.note(format!(
                        "VDA-FS entity {keyword} '{}' at line {} has no neutral geometry lowering",
                        record.name, record.line
                    )));
                    Ok(())
                }
                VdaEntity::Group { .. }
                | VdaEntity::Set { .. }
                | VdaEntity::Tmat { .. }
                | VdaEntity::Tlist { .. } => Ok(()),
            })?;
            if let Err(error) = outcome {
                self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                    "entity '{}' at line {} could not be lowered: {error}",
                    record.name, record.line
                )));
                self.give_up_record("entity", &record.name, error)?;
            }
        }

        let stitch_outcome = self.ctx.run_part(|| {
            trim::stitch_top_records(
                self.ctx,
                self.ir,
                self.losses,
                &trim::TopStitchInput {
                    top_records: &top_records,
                    trimmed_faces: &trimmed_faces,
                    scale: self.scale,
                    tolerance: self.tolerance,
                },
                &mut self.reg.bodies_by_name,
            )
        })?;
        if let Err(error) = stitch_outcome {
            self.losses
                .push(VdaLossCode::TopAdjacencyNotTransferred.note(format!(
                    "TOP face stitching failed and was skipped: {error}"
                )));
            self.give_up_record("top-stitch", "TOP", error)?;
        }

        for record in deferred_transforms {
            if let VdaEntity::Trans {
                first,
                second,
                is_copy,
            } = &record.kind
            {
                self.apply_transform_entity(record, first, second, *is_copy);
            }
        }

        for name in self.reg.transforms_by_name.keys() {
            if !self.reg.used_transforms.contains(name) {
                self.losses
                    .push(VdaLossCode::StandaloneTransformNotTransferred.note(format!(
                        "TMAT/TLIST '{name}' is defined without any referencing TRANS/COPY entity"
                    )));
            }
        }

        let layer_outcome = self.ctx.run_part(|| self.lower_layers(doc))?;
        if let Err(error) = layer_outcome {
            self.give_up_record("layers", "LAYERS", error)?;
        }
        Ok(())
    }

    fn lower_point(
        &mut self,
        record: &VdaEntityRecord,
        coords: [f64; 3],
    ) -> Result<(), CodecError> {
        let Some(pos) = FinitePoint3::new(Point3::new(
            coords[0] * self.scale,
            coords[1] * self.scale,
            coords[2] * self.scale,
        )) else {
            self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                "POINT '{}' at line {} has non-finite scaled coordinates",
                record.name, record.line
            )));
            return Ok(());
        };
        self.ctx.charge_entities(5, "vda_point")?;
        let ord = self.next_body_ordinal()?;

        let pt_id = ids::point(ord, "pt")?;
        let vtx_id = ids::vertex(ord, "vtx")?;
        self.ir
            .geometry
            .points
            .push(Point::new(pt_id.clone(), pos, None));
        self.ir
            .geometry
            .vertices
            .push(Vertex::new(vtx_id.clone(), pt_id));

        let body_id = ids::body(ord, "")?;
        let wire_ids = WireBodyIds {
            body: body_id.clone(),
            region: ids::region(ord, "")?,
            shell: ids::shell(ord, "")?,
        };
        if let Some(body) = self
            .ir
            .geometry
            .push_wire_body(wire_ids, Vec::new(), vec![vtx_id])
        {
            body.name = Some(record.name.clone());
        }
        self.reg
            .bodies_by_name
            .entry(record.name.clone())
            .or_default()
            .push(body_id);
        Ok(())
    }

    fn lower_pset(
        &mut self,
        record: &VdaEntityRecord,
        positions_raw: &[[f64; 3]],
        normals_raw: Option<&[[f64; 3]]>,
    ) -> Result<(), CodecError> {
        let mut positions = Vec::new();
        for &[rx, ry, rz] in positions_raw {
            let Some(pt) = FinitePoint3::new(Point3::new(
                rx * self.scale,
                ry * self.scale,
                rz * self.scale,
            )) else {
                self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                    "PSET/MDI '{}' at line {} contains a non-finite point",
                    record.name, record.line
                )));
                return Ok(());
            };
            positions.push(pt);
        }

        let mut normals = Vec::new();
        if let Some(raw_norms) = normals_raw {
            for &[nx, ny, nz] in raw_norms {
                let Some(vec) = FiniteVector3::new(Vector3::new(nx, ny, nz)) else {
                    self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                        "MDI '{}' at line {} contains a non-finite vector",
                        record.name, record.line
                    )));
                    return Ok(());
                };
                normals.push(vec);
            }
        }

        self.ctx.charge_entities(1, "vda_point_cloud")?;
        let cloud_id = ids::point_cloud(record.ordinal)?;
        let cloud = PointCloud {
            name: NonBlankString::new(record.name.clone()),
            positions,
            normals,
            ..PointCloud::new(cloud_id.clone(), self.root_product_id.clone())
        };
        self.ir.model.point_clouds.push(cloud);
        self.reg
            .point_clouds_by_name
            .insert(record.name.clone(), cloud_id);
        Ok(())
    }

    fn lower_circle(
        &mut self,
        record: &VdaEntityRecord,
        spec: &CircleSpec,
    ) -> Result<(), CodecError> {
        let scaled_radius = spec.radius * self.scale;
        let Some(pos_radius) = PositiveLength::new(scaled_radius) else {
            self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                "CIRCLE '{}' at line {} has non-positive or non-finite radius",
                record.name, record.line
            )));
            return Ok(());
        };
        let Some(center_pt) = FinitePoint3::new(Point3::new(
            spec.center[0] * self.scale,
            spec.center[1] * self.scale,
            spec.center[2] * self.scale,
        )) else {
            self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                "CIRCLE '{}' at line {} has non-finite center",
                record.name, record.line
            )));
            return Ok(());
        };

        let u_vec = Vector3::new(spec.u_dir[0], spec.u_dir[1], spec.u_dir[2]);
        let v_vec = Vector3::new(spec.v_dir[0], spec.v_dir[1], spec.v_dir[2]);
        let u_len = u_vec.norm();
        if !u_len.is_finite() || u_len <= EPS_VECTOR_NORM {
            self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                "CIRCLE '{}' at line {} has degenerate u-direction vector",
                record.name, record.line
            )));
            return Ok(());
        }
        let u_unit = Vector3::new(u_vec.x / u_len, u_vec.y / u_len, u_vec.z / u_len);
        let raw_axis = u_unit.cross(v_vec);
        let axis_len = raw_axis.norm();
        if !axis_len.is_finite() || axis_len <= EPS_VECTOR_NORM {
            self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                "CIRCLE '{}' at line {} has collinear u/v direction vectors",
                record.name, record.line
            )));
            return Ok(());
        }
        let axis_unit = Vector3::new(
            raw_axis.x / axis_len,
            raw_axis.y / axis_len,
            raw_axis.z / axis_len,
        );
        let Some(frame) = OrthonormalFrame3::new(axis_unit, u_unit) else {
            self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                "CIRCLE '{}' at line {} does not form an orthonormal frame",
                record.name, record.line
            )));
            return Ok(());
        };
        let w_unit = axis_unit.cross(u_unit);
        let circle = CircleCurve::new(center_pt, frame, pos_radius);

        let mut span_deg = spec.end_deg - spec.start_deg;
        if !span_deg.is_finite() || span_deg.abs() <= EPS_FULL_CIRCLE_DEG {
            self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                "CIRCLE '{}' at line {} has degenerate angular span",
                record.name, record.line
            )));
            return Ok(());
        }
        if span_deg < 0.0 {
            span_deg += 360.0;
        }
        let full_circle = span_deg >= 360.0 - EPS_FULL_CIRCLE_DEG;
        let (t0, t1) = if full_circle {
            (0.0, std::f64::consts::TAU)
        } else {
            (
                spec.start_deg.to_radians(),
                (spec.start_deg + span_deg).to_radians(),
            )
        };
        let Some(range) = IncreasingParameterInterval::new([t0, t1]) else {
            self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                "CIRCLE '{}' at line {} has non-increasing parameter interval",
                record.name, record.line
            )));
            return Ok(());
        };
        let [r0, r1] = range.endpoints();
        let eval = |theta: f64| {
            let (s, c) = theta.sin_cos();
            let p = center_pt
                .get()
                .translated(u_unit, scaled_radius * c)
                .translated(w_unit, scaled_radius * s);
            FinitePoint3::new(p)
        };
        let (Some(start_pt), Some(end_pt)) = (eval(r0), eval(r1)) else {
            self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                "CIRCLE '{}' at line {} evaluated to non-finite endpoints",
                record.name, record.line
            )));
            return Ok(());
        };

        self.ctx.charge_entities(7, "vda_circle")?;
        let ord = self.next_body_ordinal()?;

        let curve_id = ids::curve(ord, "")?;
        let edge_id = ids::edge(ord, "")?;
        let start_pt_id = ids::point(ord, "start")?;
        let start_vtx_id = ids::vertex(ord, "start")?;

        self.ir
            .geometry
            .points
            .push(Point::new(start_pt_id.clone(), start_pt, None));
        self.ir
            .geometry
            .vertices
            .push(Vertex::new(start_vtx_id.clone(), start_pt_id));

        let end_vtx_id = if full_circle {
            start_vtx_id.clone()
        } else {
            let end_pt_id = ids::point(ord, "end")?;
            let ev_id = ids::vertex(ord, "end")?;
            self.ir
                .geometry
                .points
                .push(Point::new(end_pt_id.clone(), end_pt, None));
            self.ir
                .geometry
                .vertices
                .push(Vertex::new(ev_id.clone(), end_pt_id));
            ev_id
        };

        let curve = Curve {
            source_object: Some(ids::source_object(record.ordinal, &record.name)?),
            ..Curve::new(
                curve_id.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
            )
        };
        let edge = Edge {
            ends: Some(EdgeEnds::new(start_vtx_id, end_vtx_id)),
            ..Edge::new(
                edge_id.clone(),
                EdgeCarrier::new(Some(curve_id), Some([r0, r1])).map_err(CodecError::malformed)?,
            )
        };
        self.ir.geometry.curves.push(curve);
        self.ir.geometry.edges.push(edge);

        let body_id = ids::body(ord, "")?;
        let wire_ids = WireBodyIds {
            body: body_id.clone(),
            region: ids::region(ord, "")?,
            shell: ids::shell(ord, "")?,
        };
        if let Some(body) = self
            .ir
            .geometry
            .push_wire_body(wire_ids, vec![edge_id], Vec::new())
        {
            body.name = Some(record.name.clone());
        }
        self.reg
            .bodies_by_name
            .entry(record.name.clone())
            .or_default()
            .push(body_id);
        Ok(())
    }

    fn lower_curve(
        &mut self,
        record: &VdaEntityRecord,
        knots: &[f64],
        segments: &[PolyCurveSegment],
    ) -> Result<(), CodecError> {
        let conversion =
            match polynomial::curve_to_nurbs(knots, segments, self.scale, self.tolerance) {
                Ok(conv) => conv,
                Err(reason) => {
                    self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                        "CURVE '{}' at line {}: {reason}",
                        record.name, record.line
                    )));
                    return Ok(());
                }
            };

        if conversion.discontinuous_joints > 0 {
            self.losses.push(VdaLossCode::CurveDiscontinuous.note(format!(
                "CURVE '{}' at line {} has {} discontinuous segment joint(s); split into {} continuous NURBS curve(s)",
                record.name,
                record.line,
                conversion.discontinuous_joints,
                conversion.runs.len()
            )));
        }

        let mut edge_ids = Vec::new();
        let body_ord = self.next_body_ordinal()?;

        for (run_idx, (nurbs, range_raw)) in conversion.runs.into_iter().enumerate() {
            let Some(range) = IncreasingParameterInterval::new(range_raw) else {
                continue;
            };
            let [t0, t1] = range.endpoints();
            let poles = nurbs.pole_rows();
            let Some(last_pole_idx) = poles.count().checked_sub(1) else {
                continue;
            };
            let (Some(start_pt), Some(end_pt)) = (poles.point_at(0), poles.point_at(last_pole_idx))
            else {
                continue;
            };
            let closed =
                start_pt.get().distance(end_pt.get()) <= self.tolerance.max(EPS_CLOSED_ENDPOINT);

            self.ctx.charge_entities(6, "vda_curve")?;
            let item_ord = body_ord
                .checked_mul(1024)
                .and_then(|v| v.checked_add(run_idx))
                .ok_or_else(|| CodecError::malformed("VDA curve ordinal overflow"))?;
            let curve_id = ids::curve(item_ord, "seg")?;
            let edge_id = ids::edge(item_ord, "seg")?;
            let start_pt_id = ids::point(item_ord, "start")?;
            let start_vtx_id = ids::vertex(item_ord, "start")?;

            self.ir
                .geometry
                .points
                .push(Point::new(start_pt_id.clone(), start_pt, None));
            self.ir
                .geometry
                .vertices
                .push(Vertex::new(start_vtx_id.clone(), start_pt_id));

            let end_vtx_id = if closed {
                start_vtx_id.clone()
            } else {
                let end_pt_id = ids::point(item_ord, "end")?;
                let ev_id = ids::vertex(item_ord, "end")?;
                self.ir
                    .geometry
                    .points
                    .push(Point::new(end_pt_id.clone(), end_pt, None));
                self.ir
                    .geometry
                    .vertices
                    .push(Vertex::new(ev_id.clone(), end_pt_id));
                ev_id
            };

            let curve = Curve {
                source_object: Some(ids::source_object(record.ordinal, &record.name)?),
                ..Curve::new(
                    curve_id.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
                )
            };
            let edge = Edge {
                ends: Some(EdgeEnds::new(start_vtx_id, end_vtx_id)),
                ..Edge::new(
                    edge_id.clone(),
                    EdgeCarrier::new(Some(curve_id), Some([t0, t1]))
                        .map_err(CodecError::malformed)?,
                )
            };
            self.ir.geometry.curves.push(curve);
            self.ir.geometry.edges.push(edge);
            edge_ids.push(edge_id);
        }

        if !edge_ids.is_empty() {
            let body_id = ids::body(body_ord, "")?;
            let wire_ids = WireBodyIds {
                body: body_id.clone(),
                region: ids::region(body_ord, "")?,
                shell: ids::shell(body_ord, "")?,
            };
            if let Some(body) = self
                .ir
                .geometry
                .push_wire_body(wire_ids, edge_ids, Vec::new())
            {
                body.name = Some(record.name.clone());
            }
            self.reg
                .bodies_by_name
                .entry(record.name.clone())
                .or_default()
                .push(body_id);
        }

        Ok(())
    }

    fn lower_surf(&mut self, spec: &SurfSpec<'_>) -> Result<(), CodecError> {
        let conversion = match polynomial::surf_to_nurbs(
            spec.u_knots,
            spec.v_knots,
            spec.nu,
            spec.nv,
            spec.patches,
            self.scale,
            self.tolerance,
        ) {
            Ok(conv) => conv,
            Err(reason) => {
                self.losses.push(
                    VdaLossCode::EntityInvalid.note(format!("SURF/FACE '{}': {reason}", spec.name)),
                );
                return Ok(());
            }
        };

        if conversion.discontinuous_seams > 0 {
            self.losses.push(VdaLossCode::SurfaceDiscontinuous.note(format!(
                "SURF/FACE '{}' has {} discontinuous patch seam pole(s); emitted {} individual patch NURBS surface(s)",
                spec.name,
                conversion.discontinuous_seams,
                conversion.surfaces.len()
            )));
        }

        let body_ord = self.next_body_ordinal()?;
        let body_id = ids::body(body_ord, "")?;
        let region_id = ids::region(body_ord, "")?;
        let shell_id = ids::shell(body_ord, "")?;

        let charge_count = conversion
            .surfaces
            .len()
            .checked_mul(2)
            .and_then(|v| v.checked_add(3))
            .ok_or_else(|| CodecError::malformed("VDA surface entity count overflow"))?;
        self.ctx
            .charge_entities(u64_from_index(charge_count), "vda_surf")?;

        for (patch_idx, nurbs) in conversion.surfaces.into_iter().enumerate() {
            let item_ord = body_ord
                .checked_mul(1024)
                .and_then(|v| v.checked_add(patch_idx))
                .ok_or_else(|| CodecError::malformed("VDA surface ordinal overflow"))?;
            let surf_id = ids::surface(item_ord, "patch")?;
            let face_id = ids::face(item_ord, "patch")?;
            let surface = Surface {
                source_object: Some(ids::source_object(spec.source_ordinal, spec.name)?),
                ..Surface::new(
                    surf_id.clone(),
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
                )
            };
            let face = Face {
                name: Some(spec.name.to_owned()),
                ..Face::new(
                    face_id,
                    shell_id.clone(),
                    surf_id,
                    Sense::Forward,
                    FaceLoops::unspecified(Vec::new()),
                )
            };
            self.ir.geometry.surfaces.push(surface);
            self.ir.geometry.faces.push(face);
        }

        self.ir
            .geometry
            .shells
            .push(Shell::new(shell_id.clone(), region_id.clone()));
        self.ir
            .geometry
            .regions
            .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
        let mut body = Body::new(body_id.clone(), BodyKind::Sheet);
        body.name = Some(spec.name.to_owned());
        self.ir.geometry.bodies.push(body);

        self.reg
            .bodies_by_name
            .entry(spec.name.to_owned())
            .or_default()
            .push(body_id);
        Ok(())
    }

    fn apply_transform_entity(
        &mut self,
        record: &VdaEntityRecord,
        first: &str,
        second: &str,
        is_copy: bool,
    ) {
        let (target_name, tmat_name) = if self.reg.transforms_by_name.contains_key(second) {
            (first, second)
        } else if self.reg.transforms_by_name.contains_key(first) {
            (second, first)
        } else {
            self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                "{} '{}' at line {} references unknown TMAT/TLIST ('{first}', '{second}')",
                if is_copy { "COPY" } else { "TRANS" },
                record.name,
                record.line
            )));
            return;
        };

        let Some(&tf) = self.reg.transforms_by_name.get(tmat_name) else {
            return;
        };
        self.reg.used_transforms.insert(tmat_name.to_owned());

        let Some(target_bodies) = self.reg.bodies_by_name.get(target_name).cloned() else {
            self.losses.push(VdaLossCode::EntityInvalid.note(format!(
                "{} '{}' at line {} references untransferred or unknown target '{target_name}'",
                if is_copy { "COPY" } else { "TRANS" },
                record.name,
                record.line
            )));
            return;
        };

        let unique_bodies: BTreeSet<BodyId> = target_bodies.iter().cloned().collect();
        for body_id in &unique_bodies {
            if let Some(body) = self
                .ir
                .geometry
                .bodies
                .iter_mut()
                .find(|b| &b.id == body_id)
            {
                let composed = match body.transform {
                    Some(existing) => tf.compose(existing).unwrap_or(tf),
                    None => tf,
                };
                body.transform = Some(composed);
            }
        }
        self.reg
            .bodies_by_name
            .entry(record.name.clone())
            .or_default()
            .extend(target_bodies);
    }

    fn lower_layers(&mut self, doc: &VdaDocument) -> Result<(), CodecError> {
        let mut next_layer_ord: usize = 0;

        let mut begin_set_layer_ids: Vec<LayerId> = Vec::new();
        for _ in 0..doc.begin_sets.len() {
            let lid = ids::layer(next_layer_ord)?;
            next_layer_ord = next_layer_ord
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("VDA layer ordinal overflow"))?;
            begin_set_layer_ids.push(lid);
        }

        for (scope, layer_id) in doc.begin_sets.iter().zip(begin_set_layer_ids.iter()) {
            let mut items = BTreeSet::new();
            let mut visited = BTreeSet::new();
            collect_member_items(&scope.members, &self.reg, &mut items, &mut visited, 0);
            let parent = scope
                .parent
                .and_then(|p| begin_set_layer_ids.get(p).cloned());
            self.ctx.charge_entities(1, "vda_layer")?;
            self.ir.model.presentation_layers.push(PresentationLayer {
                parent,
                description: Some("VDA-FS BEGINSET".to_owned()),
                items,
                ..PresentationLayer::new(layer_id.clone(), scope.name.clone())
            });
        }

        for record in &doc.entities {
            let (members, desc) = match &record.kind {
                VdaEntity::Group { members } => (members, "VDA-FS GROUP"),
                VdaEntity::Set { members } => (members, "VDA-FS SET"),
                _ => continue,
            };
            let mut items = BTreeSet::new();
            let mut visited = BTreeSet::new();
            visited.insert(record.name.clone());
            collect_member_items(members, &self.reg, &mut items, &mut visited, 0);
            self.ctx.charge_entities(1, "vda_layer")?;
            let lid = ids::layer(next_layer_ord)?;
            next_layer_ord = next_layer_ord
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("VDA layer ordinal overflow"))?;
            self.ir.model.presentation_layers.push(PresentationLayer {
                description: Some(desc.to_owned()),
                items,
                ..PresentationLayer::new(lid, record.name.clone())
            });
        }

        Ok(())
    }
}

fn scale_transform_translation(mut rows: [[f64; 4]; 3], scale: f64) -> [[f64; 4]; 3] {
    rows[0][3] *= scale;
    rows[1][3] *= scale;
    rows[2][3] *= scale;
    rows
}

fn resolve_tlist(
    name: &str,
    tlists: &BTreeMap<String, Vec<String>>,
    tmats: &BTreeMap<String, Transform>,
    visiting: &mut BTreeSet<String>,
    depth: usize,
) -> Result<Transform, String> {
    if depth >= MAX_TRANSFORM_DEPTH {
        return Err(format!("transform nesting exceeded {MAX_TRANSFORM_DEPTH}"));
    }
    if let Some(tf) = tmats.get(name) {
        return Ok(*tf);
    }
    let Some(list) = tlists.get(name) else {
        return Err(format!("references unknown transform '{name}'"));
    };
    if !visiting.insert(name.to_owned()) {
        return Err(format!("cyclic TLIST reference through '{name}'"));
    }
    let mut acc = Transform::identity();
    for item in list {
        let next_depth = depth
            .checked_add(1)
            .ok_or_else(|| "transform nesting overflow".to_owned())?;
        let next = resolve_tlist(item, tlists, tmats, visiting, next_depth)?;
        acc = acc
            .compose(next)
            .map_err(|err| format!("transform composition failed: {err}"))?;
    }
    visiting.remove(name);
    Ok(acc)
}

fn collect_member_items(
    members: &[String],
    reg: &LoweredRegistry,
    items: &mut BTreeSet<InstanceTarget<PresentationItem>>,
    visited_groups: &mut BTreeSet<String>,
    depth: usize,
) {
    if depth >= MAX_GROUP_EXPAND_DEPTH {
        return;
    }
    for name in members {
        if let Some(bodies) = reg.bodies_by_name.get(name) {
            for body_id in bodies {
                items.insert(InstanceTarget::new(PresentationItem::Body {
                    body: body_id.clone(),
                }));
            }
        }
        if let Some(cloud_id) = reg.point_clouds_by_name.get(name) {
            items.insert(InstanceTarget::new(PresentationItem::PointCloud {
                point_cloud: cloud_id.clone(),
            }));
        }
        if let Some(sub_members) = reg.groups_by_name.get(name) {
            if visited_groups.insert(name.clone()) {
                if let Some(next_depth) = depth.checked_add(1) {
                    collect_member_items(sub_members, reg, items, visited_groups, next_depth);
                }
            }
        }
    }
}

fn declared_entries(doc: &VdaDocument) -> Vec<(NonBlankString, String)> {
    let mut declared = Vec::new();
    if let Some(ver) = &doc.header.declared_version_text {
        declared.push((cadmpeg_core::nonblank_const!("version"), ver.clone()));
    }
    if let Some(unit) = doc.header.unit {
        declared.push((
            cadmpeg_core::nonblank_const!("unit"),
            unit.label().to_owned(),
        ));
    }
    if let Some(system) = &doc.header.system {
        declared.push((cadmpeg_core::nonblank_const!("system"), system.clone()));
    }
    declared
}

fn build_attributes(doc: &VdaDocument) -> BTreeMap<NonBlankString, String> {
    let mut attrs = BTreeMap::new();
    attrs.insert(
        cadmpeg_core::nonblank_const!("vda.version"),
        doc.dialect().label().to_owned(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("vda.units"),
        doc.header
            .unit
            .unwrap_or(VdaLengthUnit::Millimeter)
            .label()
            .to_owned(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("vda.header_lines"),
        doc.header.line_count.to_string(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("vda.has_end"),
        doc.has_end.to_string(),
    );

    let total_entities: u64 = doc.entity_type_counts.values().copied().sum();
    attrs.insert(
        cadmpeg_core::nonblank_const!("vda.entity_count"),
        total_entities.to_string(),
    );
    if !doc.entity_type_counts.is_empty() {
        let summary = doc
            .entity_type_counts
            .iter()
            .map(|(k, v)| format!("{k}:{v}"))
            .collect::<Vec<_>>()
            .join(",");
        attrs.insert(cadmpeg_core::nonblank_const!("vda.entity_types"), summary);
    }

    for (key, value) in [
        (
            cadmpeg_core::nonblank_const!("vda.header_name"),
            doc.header_name.as_deref(),
        ),
        (
            cadmpeg_core::nonblank_const!("vda.author"),
            doc.header.author.as_deref(),
        ),
        (
            cadmpeg_core::nonblank_const!("vda.sender"),
            doc.header.sender.as_deref(),
        ),
        (
            cadmpeg_core::nonblank_const!("vda.system"),
            doc.header.system.as_deref(),
        ),
        (
            cadmpeg_core::nonblank_const!("vda.date"),
            doc.header.date.as_deref(),
        ),
        (
            cadmpeg_core::nonblank_const!("vda.project"),
            doc.header.project.as_deref(),
        ),
        (
            cadmpeg_core::nonblank_const!("vda.part"),
            doc.header.part.as_deref(),
        ),
    ] {
        if let Some(val) = value {
            if !val.trim().is_empty() {
                attrs.insert(key, val.to_owned());
            }
        }
    }

    if let Some(tol) = doc.header.tolerance {
        attrs.insert(
            cadmpeg_core::nonblank_const!("vda.tolerance"),
            FiniteReal::new(tol).map_or_else(|| tol.to_string(), |r| r.get().to_string()),
        );
    }

    attrs
}
