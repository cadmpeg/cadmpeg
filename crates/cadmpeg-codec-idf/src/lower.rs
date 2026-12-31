// SPDX-License-Identifier: Apache-2.0
//! Lowering of parsed IDF 2.0 / 3.0 / 4.0 documents into CADIR v11.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::construction::{Construction, FrameValue};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, PlanarCurve, Sketch, SketchEntity, SketchLoop, SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::design::selection::BoundaryUse;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::ids::{AttributeId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::is_full_turn;
use cadmpeg_ir::scalar::{Angle, FinitePoint2, FinitePoint3, PositiveLength, UnitVector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, ExternalDocument};

use crate::brep::{
    self, group_loops, ExtrudeRequest, FULL_CIRCLE_ANGLE_TOL_DEG, LOOP_CLOSURE_TOL_MM,
    MIN_ARC_ANGLE_DEG, MIN_GEOMETRY_EXTENT_MM,
};
use crate::dialect::{IdfFileKind, IdfUnits};
use crate::loss::IdfLossCode;
use crate::parser::{
    BoardSide, ComponentPlacement, OutlineSection, OutlineSectionKind, OutlineVertex, ParsedIdf,
    PlacementStatus,
};

/// Maximum outline entities emitted across a document to stay bounded.
// resource-cap: MAX_LOWERED_SKETCH_ENTITIES = 2
const MAX_LOWERED_SKETCH_ENTITIES: usize = 500_000;

/// Lower a parsed IDF document into CADIR v11 records.
///
/// Returns `true` when at least one neutral model or design record was emitted.
pub(crate) fn lower(
    ctx: &DecodeContext<'_>,
    parsed: &ParsedIdf,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let mut state = LowerState {
        ctx,
        ir,
        losses,
        next_attr: 0,
        emitted_entities: 0,
        emitted_brep_faces: 0,
        entity_cap_hit: false,
    };

    match parsed.header.file_kind {
        IdfFileKind::Board | IdfFileKind::Panel => state.lower_board(parsed)?,
        IdfFileKind::Library => state.lower_library(parsed)?,
    }

    if state.entity_cap_hit {
        state.losses.push(IdfLossCode::BodyScanCapped.note(format!(
            "stopped lowering IDF outline geometry after {MAX_LOWERED_SKETCH_ENTITIES} sketch entities"
        )));
    }

    Ok(!state.ir.model.product_definitions.is_empty())
}

struct LowerState<'a, 'ctx> {
    ctx: &'a DecodeContext<'ctx>,
    ir: &'a mut CadIr,
    losses: &'a mut Vec<LossNote>,
    next_attr: usize,
    emitted_entities: usize,
    emitted_brep_faces: usize,
    entity_cap_hit: bool,
}

fn checked_inc(counter: &mut usize, context: &'static str) -> Result<(), CodecError> {
    let next = (*counter)
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed(format!("{context} overflow")))?;
    *counter = next;
    Ok(())
}

impl LowerState<'_, '_> {
    fn lower_board(&mut self, parsed: &ParsedIdf) -> Result<(), CodecError> {
        let units = parsed.header.units.unwrap_or(IdfUnits::Mm);
        let scale = units.to_mm();
        let board_thickness_mm = parsed.board_thickness_source() * scale;

        let root_id = mint_product_id("root")?;
        let mut root = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
        root.kind = Some(if parsed.placements.is_empty() {
            ProductDefinitionKind::Part
        } else {
            ProductDefinitionKind::Assembly
        });
        root.source_name.clone_from(&parsed.header.board_name);
        root.units = units.cadir_unit_system();

        let mut features = Vec::new();
        let mut ecad_constraint_sections = 0usize;
        let mut pending_extrusions: Vec<String> = Vec::new();
        let mut bored_holes_total = 0usize;
        let mut holes_assigned = false;

        for (index, outline) in parsed.outlines.iter().enumerate() {
            let feature_key = format!("outline-{index}");
            let sketch_key = format!("outline-{index}");
            let name = outline_display_name(outline, index);
            if outline.kind.is_ecad_constraint() {
                checked_inc(
                    &mut ecad_constraint_sections,
                    "IDF constraint section count",
                )?;
            }
            if matches!(
                outline.kind,
                OutlineSectionKind::BoardOutline
                    | OutlineSectionKind::PanelOutline
                    | OutlineSectionKind::OtherOutline
            ) {
                let thickness_mm = outline.thickness_or_height.unwrap_or(0.0) * scale;
                let holes_for_outline = if matches!(
                    outline.kind,
                    OutlineSectionKind::BoardOutline | OutlineSectionKind::PanelOutline
                ) && !holes_assigned
                {
                    holes_assigned = true;
                    parsed.drilled_holes.as_slice()
                } else {
                    &[]
                };
                let id_prefix = format!("outline-{index}");
                let outcome = brep::extrude_outline(
                    self.ctx,
                    self.ir,
                    &ExtrudeRequest {
                        id_prefix: &id_prefix,
                        body_name: &name,
                        vertices: &outline.vertices,
                        scale,
                        thickness_mm,
                        drilled_holes: holes_for_outline,
                    },
                    &mut self.emitted_brep_faces,
                )?;
                bored_holes_total = bored_holes_total
                    .checked_add(outcome.bored_holes)
                    .ok_or_else(|| {
                        CodecError::Malformed("IDF bored hole count overflow".to_owned())
                    })?;
                root.bodies.extend(outcome.body_ids);
                if let Some(reason) = outcome.pending_reason {
                    pending_extrusions.push(reason);
                }
            }

            if let Some((feature, sketch_id)) = self.emit_outline_sketch(
                &feature_key,
                &sketch_key,
                name,
                &outline.vertices,
                scale,
                0.0,
            )? {
                self.attach_outline_attributes(&sketch_id, outline, scale)?;
                features.push(feature);
            }
        }

        if !parsed.drilled_holes.is_empty() {
            if !holes_assigned {
                pending_extrusions.push(format!(
                    "{} drilled hole(s) have no board/panel outline solid to bore",
                    parsed.drilled_holes.len()
                ));
            }
            if let Some((feature, sketch_id)) = self.emit_drilled_holes_sketch(parsed, scale)? {
                self.attach_hole_summary_attributes(&sketch_id, parsed)?;
                features.push(feature);
            }
            let detail = if bored_holes_total == parsed.drilled_holes.len() {
                format!(
                    "{} drilled hole(s) lowered as cylindrical B-rep bores and 2D circular sketch profiles; ECAD plating/type/associated-part semantics are preserved only as source attributes",
                    parsed.drilled_holes.len()
                )
            } else {
                format!(
                    "{} drilled hole(s) lowered as 2D circular sketch profiles ({bored_holes_total} bored into B-rep solid); ECAD plating/type/associated-part semantics are preserved only as source attributes",
                    parsed.drilled_holes.len()
                )
            };
            self.losses
                .push(IdfLossCode::HolesMetadataUnmodeled.note(detail));
        }

        // Component placements -> external prototype ProductDefinitions + root Occurrences.
        let mut prototype_ids: BTreeMap<(String, String), ProductDefinitionId> = BTreeMap::new();
        let mut grounded_occurrences: BTreeMap<OccurrenceId, OccurrenceDesign> = BTreeMap::new();
        let mut extra_defs = Vec::new();

        for (index, placement) in parsed.placements.iter().enumerate() {
            let proto_key = (
                placement.package_name.clone(),
                placement.part_number.clone(),
            );
            let proto_id = if let Some(existing) = prototype_ids.get(&proto_key) {
                existing.clone()
            } else {
                let next_idx = prototype_ids.len();
                let id = mint_product_id(&format!("component-{next_idx}"))?;
                let mut def = ProductDefinition::new(
                    id.clone(),
                    Storage::External(ExternalDocument::default()),
                );
                def.kind = Some(ProductDefinitionKind::Part);
                if !placement.package_name.is_empty() {
                    def.source_name = Some(placement.package_name.clone());
                }
                if !placement.part_number.is_empty() {
                    def.part_number = Some(placement.part_number.clone());
                }
                self.ctx.charge_entities(1, "idf component prototype")?;
                extra_defs.push(def);
                prototype_ids.insert(proto_key, id.clone());
                id
            };

            let occ_id = mint_occurrence_id(&format!("placement-{index}"))?;
            let transform = placement_transform(placement, scale, board_thickness_mm);
            let mut occurrence = Occurrence::new(occ_id.clone(), proto_id, transform);
            if !placement.refdes.is_empty() {
                occurrence.name = Some(placement.refdes.clone());
            }
            if placement.status == PlacementStatus::Unplaced {
                occurrence.suppressed = Some(true);
            }
            if matches!(
                placement.status,
                PlacementStatus::Fixed | PlacementStatus::Mcad
            ) {
                grounded_occurrences.insert(occ_id.clone(), OccurrenceDesign::grounded());
            }

            self.ctx.charge_entities(1, "idf component occurrence")?;
            self.ir.model.occurrences.push(occurrence);
            root.occurrences.push(occ_id.clone());

            self.push_attr(
                AttributeTarget::Occurrence(occ_id.clone()),
                "idf.placement_side",
                vec![Some(AttributeValue::String(
                    placement.side.label().to_owned(),
                ))],
            )?;
            self.push_attr(
                AttributeTarget::Occurrence(occ_id.clone()),
                "idf.placement_status",
                vec![Some(AttributeValue::String(
                    placement.status.label().to_owned(),
                ))],
            )?;
            if let Some(val) =
                AttributeValue::quantity(placement.z_offset * scale, Quantity::LENGTH)
            {
                self.push_attr(
                    AttributeTarget::Occurrence(occ_id),
                    "idf.z_offset_mm",
                    vec![Some(val)],
                )?;
            }
        }

        if !parsed.placements.is_empty() {
            self.losses.push(IdfLossCode::ExternalLibraryUnresolved.note(format!(
                "{} component placement(s) reference {} external package definition(s) from companion .emp library files that are not loaded in single-file decode",
                parsed.placements.len(),
                prototype_ids.len()
            )));
        }

        if !pending_extrusions.is_empty() {
            self.losses.push(IdfLossCode::ExtrusionPending.note(format!(
                "3D B-rep extrusion pending for {}",
                pending_extrusions.join("; ")
            )));
        }
        if ecad_constraint_sections > 0 {
            self.losses.push(IdfLossCode::EcadConstraintsUnmodeled.note(format!(
                "{ecad_constraint_sections} ECAD routing/placement outline, keepout, or region section(s) lowered as 2D profile sketches with source attributes; ECAD electrical/placement rules are unmodeled in CADIR"
            )));
        }
        if !parsed.notes.is_empty() {
            for (index, note) in parsed.notes.iter().enumerate() {
                self.push_attr(
                    AttributeTarget::ProductDefinition(root_id.clone()),
                    &format!("idf.note.{index}"),
                    vec![
                        Some(AttributeValue::String(note.text.clone())),
                        AttributeValue::quantity(note.x * scale, Quantity::LENGTH),
                        AttributeValue::quantity(note.y * scale, Quantity::LENGTH),
                        AttributeValue::quantity(note.text_height * scale, Quantity::LENGTH),
                        AttributeValue::quantity(note.text_length * scale, Quantity::LENGTH),
                    ],
                )?;
            }
            self.losses.push(IdfLossCode::NotesPending.note(format!(
                "{} .NOTES annotation(s) inventoried as source attributes; PMI/drawing text transfer is pending",
                parsed.notes.len()
            )));
        }

        // Attach document-level unit metadata as a SourceAttribute on root.
        self.push_attr(
            AttributeTarget::ProductDefinition(root_id.clone()),
            "idf.units",
            vec![Some(AttributeValue::String(units.label().to_owned()))],
        )?;
        if let Some(thickness) = AttributeValue::quantity(board_thickness_mm, Quantity::LENGTH) {
            if board_thickness_mm > 0.0 {
                self.push_attr(
                    AttributeTarget::ProductDefinition(root_id.clone()),
                    "idf.board_thickness_mm",
                    vec![Some(thickness)],
                )?;
            }
        }

        self.ir.model.product_definitions.push(root);
        self.ir.model.product_definitions.extend(extra_defs);

        // Build root DesignScope only when it has features or grounded occurrences.
        let mut roots = Vec::new();
        if !features.is_empty() {
            let timeline_id = mint_container_id("timeline")?;
            let members = features
                .iter()
                .map(|f| Member::Feature(f.id.clone()))
                .collect();
            self.ir.design.containers.push(Container::Ordered {
                id: timeline_id.clone(),
                name: Some("IDF Board".to_owned()),
                kind: OrderedKind::Timeline,
                members,
                folders: Vec::new(),
                rollback: Some(Rollback::End),
                placement: None,
            });
            self.ir.design.features.extend(features);
            roots.push(timeline_id);
        }

        if !roots.is_empty() || !grounded_occurrences.is_empty() {
            let mut scope = DesignScope {
                roots,
                occurrences: grounded_occurrences,
                ..DesignScope::new(root_id)
            };
            scope.unproduced = self.ir.unproduced_bodies(&scope);
            self.ir.design.scopes.push(scope);
        }

        Ok(())
    }

    fn lower_library(&mut self, parsed: &ParsedIdf) -> Result<(), CodecError> {
        let root_id = mint_product_id("library-root")?;
        let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
        root.kind = Some(ProductDefinitionKind::Group);
        root.source_name = parsed
            .header
            .board_name
            .clone()
            .or_else(|| Some("IDF Library".to_owned()));
        if let Some(units) = parsed.header.units {
            root.units = units.cadir_unit_system();
        }
        self.ir.model.product_definitions.push(root);

        let mut pending_footprints: Vec<String> = Vec::new();
        let mut prop_count = 0usize;

        for (index, fp) in parsed.footprints.iter().enumerate() {
            let scale = fp.units.to_mm();
            let height_mm = fp.height * scale;
            let def_id = mint_product_id(&format!("footprint-{index}"))?;
            let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
            def.kind = Some(ProductDefinitionKind::Part);
            if !fp.package_name.is_empty() {
                def.source_name = Some(fp.package_name.clone());
            }
            if !fp.part_number.is_empty() {
                def.part_number = Some(fp.part_number.clone());
            }
            def.units = fp.units.cadir_unit_system();

            let sketch_name = if fp.package_name.is_empty() {
                format!("FOOTPRINT_{index}")
            } else {
                fp.package_name.clone()
            };
            let id_prefix = format!("fp-{index}");
            let outcome = brep::extrude_outline(
                self.ctx,
                self.ir,
                &ExtrudeRequest {
                    id_prefix: &id_prefix,
                    body_name: &sketch_name,
                    vertices: &fp.vertices,
                    scale,
                    thickness_mm: height_mm,
                    drilled_holes: &[],
                },
                &mut self.emitted_brep_faces,
            )?;
            def.bodies.extend(outcome.body_ids);
            if let Some(reason) = outcome.pending_reason {
                pending_footprints.push(reason);
            }

            self.ctx.charge_entities(1, "idf library footprint")?;
            self.ir.model.product_definitions.push(def);

            self.push_attr(
                AttributeTarget::ProductDefinition(def_id.clone()),
                "idf.component_class",
                vec![Some(AttributeValue::String(fp.class.label().to_owned()))],
            )?;
            self.push_attr(
                AttributeTarget::ProductDefinition(def_id.clone()),
                "idf.units",
                vec![Some(AttributeValue::String(fp.units.label().to_owned()))],
            )?;
            if let Some(h) = AttributeValue::quantity(height_mm, Quantity::LENGTH) {
                self.push_attr(
                    AttributeTarget::ProductDefinition(def_id.clone()),
                    "idf.component_height_mm",
                    vec![Some(h)],
                )?;
            }
            for (prop_name, prop_val) in &fp.properties {
                checked_inc(&mut prop_count, "IDF footprint property count")?;
                self.push_attr(
                    AttributeTarget::ProductDefinition(def_id.clone()),
                    &format!("idf.prop.{prop_name}"),
                    vec![Some(AttributeValue::String(prop_val.clone()))],
                )?;
            }

            let feature_key = format!("footprint-{index}-outline");
            let sketch_key = format!("footprint-{index}-outline");

            if let Some((feature, _sketch_id)) = self.emit_outline_sketch(
                &feature_key,
                &sketch_key,
                sketch_name,
                &fp.vertices,
                scale,
                0.0,
            )? {
                let container_id = mint_container_id(&format!("footprint-{index}-timeline"))?;
                let feature_id = feature.id.clone();
                self.ir.design.features.push(feature);
                self.ir.design.containers.push(Container::Ordered {
                    id: container_id.clone(),
                    name: Some(format!("Footprint {}", fp.package_name)),
                    kind: OrderedKind::Timeline,
                    members: vec![Member::Feature(feature_id)],
                    folders: Vec::new(),
                    rollback: Some(Rollback::End),
                    placement: None,
                });
                let mut scope = DesignScope {
                    roots: vec![container_id],
                    ..DesignScope::new(def_id)
                };
                scope.unproduced = self.ir.unproduced_bodies(&scope);
                self.ir.design.scopes.push(scope);
            }
        }

        if !pending_footprints.is_empty() {
            self.losses.push(IdfLossCode::ExtrusionPending.note(format!(
                "3D B-rep extrusion pending for {}",
                pending_footprints.join("; ")
            )));
        }
        if prop_count > 0 {
            self.losses.push(IdfLossCode::EcadConstraintsUnmodeled.note(format!(
                "{prop_count} ECAD footprint PROP attribute(s) retained as SourceAttributes; electrical/thermal parameters are not typed CADIR properties"
            )));
        }

        Ok(())
    }

    fn emit_outline_sketch(
        &mut self,
        feature_key: &str,
        sketch_key: &str,
        name: String,
        vertices: &[OutlineVertex],
        scale: f64,
        z_mm: f64,
    ) -> Result<Option<(Feature, SketchId)>, CodecError> {
        let grouped = group_loops(vertices);
        if grouped.is_empty() {
            return Ok(None);
        }

        let feature_id = mint_feature_id(feature_key)?;
        let sketch_id = mint_sketch_id(sketch_key)?;
        let plane = xy_sketch_plane(z_mm)?;

        let mut sketch_loops = Vec::new();
        let mut local_entity_idx = 0usize;
        let mut degenerate_segments = 0usize;
        let mut unclosed_loops = 0usize;

        for (_label, pts) in grouped {
            let mut boundary = Vec::new();
            let count = pts.len();
            if count < 2 {
                checked_inc(&mut degenerate_segments, "IDF degenerate segment count")?;
                continue;
            }

            // Full-circle two-point encoding:
            //   point 0: (cx, cy, 0)
            //   point 1: (px, py, +/-360)
            if count == 2
                && is_full_turn(
                    pts[1].included_angle_deg.to_radians(),
                    FULL_CIRCLE_ANGLE_TOL_DEG.to_radians(),
                )
            {
                let cx = pts[0].x * scale;
                let cy = pts[0].y * scale;
                let px = pts[1].x * scale;
                let py = pts[1].y * scale;
                let radius = (px - cx).portable_hypot(py - cy);
                if let (Some(center), Some(rad)) = (
                    FinitePoint2::new(Point2::new(cx, cy)),
                    PositiveLength::new(radius).filter(|r| r.get() > MIN_GEOMETRY_EXTENT_MM),
                ) {
                    if let Some(eid) = self.push_sketch_entity(
                        &sketch_id,
                        sketch_key,
                        &mut local_entity_idx,
                        PlanarCurve::Circle {
                            center,
                            radius: rad,
                        },
                    )? {
                        boundary.push(BoundaryUse {
                            reversed: Some(pts[1].included_angle_deg < 0.0),
                            ..BoundaryUse::whole(eid)
                        });
                    }
                } else {
                    checked_inc(&mut degenerate_segments, "IDF degenerate segment count")?;
                }
                if !boundary.is_empty() {
                    sketch_loops.push(SketchLoop::Boundary(boundary));
                }
                continue;
            }

            for pair in pts.windows(2) {
                let p0 = pair[0];
                let p1 = pair[1];
                match build_segment_curve(p0, p1, scale) {
                    Some((curve, reversed)) => {
                        if let Some(eid) = self.push_sketch_entity(
                            &sketch_id,
                            sketch_key,
                            &mut local_entity_idx,
                            curve,
                        )? {
                            boundary.push(BoundaryUse {
                                reversed: Some(reversed),
                                ..BoundaryUse::whole(eid)
                            });
                        }
                    }
                    None => {
                        checked_inc(&mut degenerate_segments, "IDF degenerate segment count")?;
                    }
                }
            }

            // Check closure between last and first vertex.
            if let (Some(first), Some(last)) = (pts.first(), pts.last()) {
                let gap = ((last.x - first.x) * scale).portable_hypot((last.y - first.y) * scale);
                if gap > LOOP_CLOSURE_TOL_MM {
                    checked_inc(&mut unclosed_loops, "IDF unclosed loop count")?;
                    if let Some((curve, reversed)) = build_segment_curve(*last, *first, scale) {
                        if let Some(eid) = self.push_sketch_entity(
                            &sketch_id,
                            sketch_key,
                            &mut local_entity_idx,
                            curve,
                        )? {
                            boundary.push(BoundaryUse {
                                reversed: Some(reversed),
                                ..BoundaryUse::whole(eid)
                            });
                        }
                    }
                }
            }

            if !boundary.is_empty() {
                sketch_loops.push(SketchLoop::Boundary(boundary));
            }
        }

        if degenerate_segments > 0 {
            self.losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
                "outline '{name}' skipped {degenerate_segments} degenerate or zero-length segment(s)"
            )));
        }
        if unclosed_loops > 0 {
            self.losses.push(IdfLossCode::ContainerNoncanonical.note(format!(
                "outline '{name}' had {unclosed_loops} noncanonical open loop(s) closed automatically"
            )));
        }

        if local_entity_idx == 0 {
            return Ok(None);
        }

        let sketch = Sketch {
            loops: sketch_loops,
            ..Sketch::new(
                sketch_id.clone(),
                feature_id.clone(),
                plane,
                SketchSolve::new(EvaluationStatus::Current),
            )
        };
        self.ir.design.sketches.push(sketch);

        let feature = Feature {
            name: Some(name),
            ..Feature::new(
                feature_id,
                FeatureDefinition::new(FeatureOperation::Sketch(sketch_id.clone())),
            )
        };
        Ok(Some((feature, sketch_id)))
    }

    fn emit_drilled_holes_sketch(
        &mut self,
        parsed: &ParsedIdf,
        scale: f64,
    ) -> Result<Option<(Feature, SketchId)>, CodecError> {
        let feature_id = mint_feature_id("drilled-holes")?;
        let sketch_id = mint_sketch_id("drilled-holes")?;
        let plane = xy_sketch_plane(0.0)?;

        let mut sketch_loops = Vec::new();
        let mut local_idx = 0usize;
        let mut skipped = 0usize;

        for hole in &parsed.drilled_holes {
            let cx = hole.x * scale;
            let cy = hole.y * scale;
            let radius = (hole.diameter * 0.5) * scale;
            let (Some(center), Some(rad)) = (
                FinitePoint2::new(Point2::new(cx, cy)),
                PositiveLength::new(radius).filter(|r| r.get() > MIN_GEOMETRY_EXTENT_MM),
            ) else {
                checked_inc(&mut skipped, "IDF skipped hole count")?;
                continue;
            };
            if let Some(eid) = self.push_sketch_entity(
                &sketch_id,
                "drilled-holes",
                &mut local_idx,
                PlanarCurve::Circle {
                    center,
                    radius: rad,
                },
            )? {
                sketch_loops.push(SketchLoop::Boundary(vec![BoundaryUse::whole(eid)]));
            }
        }

        if skipped > 0 {
            self.losses
                .push(IdfLossCode::ContainerNoncanonical.note(format!(
                    ".DRILLED_HOLES skipped {skipped} hole(s) with non-finite or zero radius"
                )));
        }
        if local_idx == 0 {
            return Ok(None);
        }

        let sketch = Sketch {
            loops: sketch_loops,
            ..Sketch::new(
                sketch_id.clone(),
                feature_id.clone(),
                plane,
                SketchSolve::new(EvaluationStatus::Current),
            )
        };
        self.ir.design.sketches.push(sketch);

        let feature = Feature {
            name: Some("DRILLED_HOLES".to_owned()),
            ..Feature::new(
                feature_id,
                FeatureDefinition::new(FeatureOperation::Sketch(sketch_id.clone())),
            )
        };
        Ok(Some((feature, sketch_id)))
    }

    fn push_sketch_entity(
        &mut self,
        sketch_id: &SketchId,
        sketch_key: &str,
        local_idx: &mut usize,
        curve: PlanarCurve,
    ) -> Result<Option<SketchEntityId>, CodecError> {
        if self.emitted_entities >= MAX_LOWERED_SKETCH_ENTITIES {
            self.entity_cap_hit = true;
            return Ok(None);
        }
        self.ctx.charge_entities(1, "idf sketch entity")?;
        let idx = *local_idx;
        checked_inc(local_idx, "IDF local sketch entity index")?;
        checked_inc(&mut self.emitted_entities, "IDF emitted entity count")?;
        let eid = mint_sketch_entity_id(&format!("{sketch_key}-e{idx}"))?;
        let entity = SketchEntity {
            construction: Some(false),
            ..SketchEntity::new(
                eid.clone(),
                sketch_id.clone(),
                EntityDefinition::Free(curve),
            )
        };
        self.ir.design.sketch_entities.push(entity);
        Ok(Some(eid))
    }

    fn attach_outline_attributes(
        &mut self,
        sketch_id: &SketchId,
        outline: &OutlineSection,
        scale: f64,
    ) -> Result<(), CodecError> {
        self.push_attr(
            AttributeTarget::Sketch(sketch_id.clone()),
            "idf.section_kind",
            vec![Some(AttributeValue::String(
                outline.kind.section_name().to_owned(),
            ))],
        )?;
        if let Some(owner) = outline.owner {
            self.push_attr(
                AttributeTarget::Sketch(sketch_id.clone()),
                "idf.owner",
                vec![Some(AttributeValue::String(owner.label().to_owned()))],
            )?;
        }
        if let Some(id) = &outline.identifier {
            self.push_attr(
                AttributeTarget::Sketch(sketch_id.clone()),
                "idf.identifier",
                vec![Some(AttributeValue::String(id.clone()))],
            )?;
        }
        if let Some(side) = outline.side {
            self.push_attr(
                AttributeTarget::Sketch(sketch_id.clone()),
                "idf.side",
                vec![Some(AttributeValue::String(side.label().to_owned()))],
            )?;
        }
        if let Some(layers) = outline.routing_layers {
            self.push_attr(
                AttributeTarget::Sketch(sketch_id.clone()),
                "idf.routing_layers",
                vec![Some(AttributeValue::String(layers.label().to_owned()))],
            )?;
        }
        if let Some(t) = outline.thickness_or_height {
            if let Some(val) = AttributeValue::quantity(t * scale, Quantity::LENGTH) {
                self.push_attr(
                    AttributeTarget::Sketch(sketch_id.clone()),
                    "idf.thickness_or_height_mm",
                    vec![Some(val)],
                )?;
            }
        }
        Ok(())
    }

    fn attach_hole_summary_attributes(
        &mut self,
        sketch_id: &SketchId,
        parsed: &ParsedIdf,
    ) -> Result<(), CodecError> {
        let mut pth = 0i64;
        let mut npth = 0i64;
        for hole in &parsed.drilled_holes {
            match hole.plating {
                crate::parser::HolePlating::Pth => {
                    pth = pth.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("IDF PTH hole count overflow".to_owned())
                    })?;
                }
                crate::parser::HolePlating::Npth => {
                    npth = npth.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("IDF NPTH hole count overflow".to_owned())
                    })?;
                }
            }
        }
        self.push_attr(
            AttributeTarget::Sketch(sketch_id.clone()),
            "idf.hole_pth_count",
            vec![Some(AttributeValue::Integer(pth))],
        )?;
        self.push_attr(
            AttributeTarget::Sketch(sketch_id.clone()),
            "idf.hole_npth_count",
            vec![Some(AttributeValue::Integer(npth))],
        )?;
        for (index, hole) in parsed.drilled_holes.iter().enumerate() {
            let mut values = vec![
                Some(AttributeValue::String(hole.plating.label().to_owned())),
                Some(AttributeValue::String(hole.associated_part.clone())),
                hole.hole_type
                    .as_ref()
                    .map(|t| AttributeValue::String(t.clone())),
                hole.owner
                    .map(|o| AttributeValue::String(o.label().to_owned())),
            ];
            while matches!(values.last(), Some(None)) {
                values.pop();
            }
            self.push_attr(
                AttributeTarget::Sketch(sketch_id.clone()),
                &format!("idf.hole.{index}"),
                values,
            )?;
        }
        Ok(())
    }

    fn push_attr(
        &mut self,
        target: AttributeTarget,
        name: &str,
        values: Vec<Option<AttributeValue>>,
    ) -> Result<(), CodecError> {
        let id = mint_attribute_id(&format!("a{}", self.next_attr))?;
        checked_inc(&mut self.next_attr, "IDF attribute index")?;
        self.ctx.charge_entities(1, "idf attribute")?;
        self.ir.model.attributes.push(SourceAttribute {
            values,
            ..SourceAttribute::new(id, target.into(), name.to_owned())
        });
        Ok(())
    }
}

/// Convert one consecutive IDF vertex pair `p0 -> p1` (with `p1.included_angle_deg`)
/// into a CADIR `PlanarCurve` plus traversal `reversed` flag.
fn build_segment_curve(
    p0: OutlineVertex,
    p1: OutlineVertex,
    scale: f64,
) -> Option<(PlanarCurve, bool)> {
    let x0 = p0.x * scale;
    let y0 = p0.y * scale;
    let x1 = p1.x * scale;
    let y1 = p1.y * scale;
    let dx = x1 - x0;
    let dy = y1 - y0;
    let chord = dx.portable_hypot(dy);
    if !chord.is_finite() || chord <= MIN_GEOMETRY_EXTENT_MM {
        return None;
    }

    let angle_deg = p1.included_angle_deg;
    if !angle_deg.is_finite() {
        return None;
    }

    // Straight line segment when included angle is ~0.
    if angle_deg.abs() <= MIN_ARC_ANGLE_DEG {
        let start = FinitePoint2::new(Point2::new(x0, y0))?;
        let end = FinitePoint2::new(Point2::new(x1, y1))?;
        return Some((PlanarCurve::Line { start, end }, false));
    }

    // Circular arc when 0 < |included_angle_deg| < 360.
    if angle_deg.abs() >= 360.0 - FULL_CIRCLE_ANGLE_TOL_DEG {
        return None;
    }

    let theta = angle_deg * cadmpeg_ir::design::units::UnitSymbol::Deg.canonical().0;
    let half = 0.5 * theta;
    let (sin_half, cos_half) = half.portable_sin_cos();
    if sin_half.abs() <= MIN_GEOMETRY_EXTENT_MM {
        let start = FinitePoint2::new(Point2::new(x0, y0))?;
        let end = FinitePoint2::new(Point2::new(x1, y1))?;
        return Some((PlanarCurve::Line { start, end }, false));
    }

    let radius_val = chord / (2.0 * sin_half.abs());
    let radius = PositiveLength::new(radius_val).filter(|r| r.get() > MIN_GEOMETRY_EXTENT_MM)?;

    let mx = 0.5 * (x0 + x1);
    let my = 0.5 * (y0 + y1);
    // Unit left normal of chord p0 -> p1.
    let nx = -dy / chord;
    let ny = dx / chord;
    // Signed distance from chord midpoint to circle center along left normal:
    // d_center = (chord / 2) * cot(theta / 2).
    let d_center = 0.5 * chord * (cos_half / sin_half);
    let cx = mx + d_center * nx;
    let cy = my + d_center * ny;
    let center = FinitePoint2::new(Point2::new(cx, cy))?;

    let a0 = (y0 - cy).portable_atan2(x0 - cx);
    let a1 = (y1 - cy).portable_atan2(x1 - cx);

    // CADIR `PlanarCurve::Arc` runs counterclockwise from `start` to `end`.
    if theta > 0.0 {
        let start = Angle::new(a0)?;
        let end = Angle::new(a1)?;
        Some((
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            },
            false,
        ))
    } else {
        let start = Angle::new(a1)?;
        let end = Angle::new(a0)?;
        Some((
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            },
            true,
        ))
    }
}

/// Build the rigid 3D placement [`Transform`] for an IDF component placement.
///
/// - `TOP`: translated to `(x, y, board_thickness + z_offset)`, rotated CCW
///   around `+Z` by `rotation_deg`.
/// - `BOTTOM`: translated to `(x, y, -z_offset)`, rotated 180° about local Y
///   so local `+Z` faces board `-Z`, then rotated CCW around board `+Z` by
///   `rotation_deg`.
fn placement_transform(
    placement: &ComponentPlacement,
    scale: f64,
    board_thickness_mm: f64,
) -> Option<Transform> {
    let tx = placement.x * scale;
    let ty = placement.y * scale;
    let tz = match placement.side {
        BoardSide::Top | BoardSide::Both => board_thickness_mm + placement.z_offset * scale,
        BoardSide::Bottom => -(placement.z_offset * scale),
    };
    let rad = placement.rotation_deg * cadmpeg_ir::design::units::UnitSymbol::Deg.canonical().0;
    let (sin_r, cos_r) = rad.portable_sin_cos();

    let rows = match placement.side {
        BoardSide::Top | BoardSide::Both => [
            [cos_r, -sin_r, 0.0, tx],
            [sin_r, cos_r, 0.0, ty],
            [0.0, 0.0, 1.0, tz],
        ],
        BoardSide::Bottom => [
            [-cos_r, -sin_r, 0.0, tx],
            [-sin_r, cos_r, 0.0, ty],
            [0.0, 0.0, -1.0, tz],
        ],
    };
    Transform::affine(rows)
}

fn xy_sketch_plane(z_mm: f64) -> Result<SketchPlane, CodecError> {
    let origin = FinitePoint3::new(Point3::new(0.0, 0.0, z_mm))
        .ok_or_else(|| CodecError::Malformed("non-finite sketch plane Z coordinate".to_owned()))?;
    let frame = FrameValue {
        origin,
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    Ok(SketchPlane::Placed(Box::new(Construction::new(
        Vec::new(),
        Some(frame),
    ))))
}

fn outline_display_name(outline: &OutlineSection, index: usize) -> String {
    match &outline.identifier {
        Some(id) if !id.is_empty() => format!("{}:{id}", outline.kind.section_name()),
        _ if index == 0 => outline.kind.section_name().to_owned(),
        _ => format!("{}_{index}", outline.kind.section_name()),
    }
}

fn mint_product_id(key: &str) -> Result<ProductDefinitionId, CodecError> {
    ProductDefinitionId::mint(format!("idf:model:product-definition#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid product definition id: {err}")))
}

fn mint_occurrence_id(key: &str) -> Result<OccurrenceId, CodecError> {
    OccurrenceId::mint(format!("idf:model:occurrence#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid occurrence id: {err}")))
}

fn mint_attribute_id(key: &str) -> Result<AttributeId, CodecError> {
    AttributeId::mint(format!("idf:model:attribute#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid attribute id: {err}")))
}

fn mint_container_id(key: &str) -> Result<ContainerId, CodecError> {
    ContainerId::mint(format!("idf:design:container#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid container id: {err}")))
}

fn mint_feature_id(key: &str) -> Result<FeatureId, CodecError> {
    FeatureId::mint(format!("idf:design:feature#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid feature id: {err}")))
}

fn mint_sketch_id(key: &str) -> Result<SketchId, CodecError> {
    SketchId::mint(format!("idf:design:sketch#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid sketch id: {err}")))
}

fn mint_sketch_entity_id(key: &str) -> Result<SketchEntityId, CodecError> {
    SketchEntityId::mint(format!("idf:design:sketch-entity#{key}"))
        .map_err(|err| CodecError::Malformed(format!("invalid sketch entity id: {err}")))
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_2;

    use super::{build_segment_curve, placement_transform, MIN_GEOMETRY_EXTENT_MM};
    use crate::parser::{BoardSide, ComponentPlacement, OutlineVertex, PlacementStatus};
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use cadmpeg_ir::math::Point3;

    #[test]
    fn ccw_and_cw_quarter_arcs_recover_exact_center_and_radius() {
        let p0 = OutlineVertex {
            loop_label: 0,
            x: 10.0,
            y: 0.0,
            included_angle_deg: 0.0,
        };
        let p1_ccw = OutlineVertex {
            loop_label: 0,
            x: 0.0,
            y: 10.0,
            included_angle_deg: 90.0,
        };
        let (curve, reversed) = build_segment_curve(p0, p1_ccw, 1.0).unwrap();
        assert!(!reversed);
        match curve {
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => {
                assert!(center.get().u.abs() < 1e-9);
                assert!(center.get().v.abs() < 1e-9);
                assert!((radius.get() - 10.0).abs() < 1e-9);
                assert!(start.get().abs() < 1e-9);
                assert!((end.get() - FRAC_PI_2).abs() < 1e-9);
            }
            other => panic!("expected Arc, got {other:?}"),
        }

        let p0_cw = OutlineVertex {
            loop_label: 0,
            x: 0.0,
            y: 10.0,
            included_angle_deg: 0.0,
        };
        let p1_cw = OutlineVertex {
            loop_label: 0,
            x: 10.0,
            y: 0.0,
            included_angle_deg: -90.0,
        };
        let (curve_cw, rev_cw) = build_segment_curve(p0_cw, p1_cw, 1.0).unwrap();
        assert!(rev_cw);
        match curve_cw {
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => {
                assert!(center.get().u.abs() < 1e-9);
                assert!(center.get().v.abs() < 1e-9);
                assert!((radius.get() - 10.0).abs() < 1e-9);
                assert!(start.get().abs() < 1e-9);
                assert!((end.get() - FRAC_PI_2).abs() < 1e-9);
            }
            other => panic!("expected Arc, got {other:?}"),
        }
    }

    #[test]
    fn top_and_bottom_placement_transforms_are_proper_rigid_frames() {
        let top = ComponentPlacement {
            package_name: "R0603".to_owned(),
            part_number: "RES10K".to_owned(),
            refdes: "R1".to_owned(),
            x: 10.0,
            y: 20.0,
            z_offset: 0.5,
            rotation_deg: 90.0,
            side: BoardSide::Top,
            status: PlacementStatus::Placed,
        };
        let xf = placement_transform(&top, 1.0, 1.6).unwrap();
        let origin = xf.apply_point(Point3::new(0.0, 0.0, 0.0)).unwrap().get();
        assert!((origin.x - 10.0).abs() < MIN_GEOMETRY_EXTENT_MM);
        assert!((origin.y - 20.0).abs() < MIN_GEOMETRY_EXTENT_MM);
        assert!((origin.z - 2.1).abs() < MIN_GEOMETRY_EXTENT_MM);
        let x_tip = xf.apply_point(Point3::new(1.0, 0.0, 0.0)).unwrap().get();
        assert!((x_tip.x - 10.0).abs() < 1e-9);
        assert!((x_tip.y - 21.0).abs() < 1e-9);

        let bottom = ComponentPlacement {
            side: BoardSide::Bottom,
            rotation_deg: 0.0,
            z_offset: 0.2,
            ..top
        };
        let xf_bot = placement_transform(&bottom, 1.0, 1.6).unwrap();
        let origin_bot = xf_bot
            .apply_point(Point3::new(0.0, 0.0, 0.0))
            .unwrap()
            .get();
        assert!((origin_bot.z + 0.2).abs() < 1e-9);
        let z_tip = xf_bot
            .apply_point(Point3::new(0.0, 0.0, 1.0))
            .unwrap()
            .get();
        assert!((z_tip.z + 1.2).abs() < 1e-9);
    }
}
