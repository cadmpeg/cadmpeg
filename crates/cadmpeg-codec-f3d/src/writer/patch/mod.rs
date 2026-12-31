// SPDX-License-Identifier: Apache-2.0
//! Edit-and-patch engine: diff a neutral `CadIr` against a decoded baseline and
//! patch a retained F3D archive in place.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::act::ActTableReference;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::native::NativeToken;

use crate::loss::F3dLossCode;
use crate::writer::primitives::{f3d_native, native_edge_range};
use crate::writer::read_written_document;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_lower::edits::DesignEdit;
pub(crate) mod design;
pub(crate) mod edits;
mod geometry;
pub(super) mod parameters;
pub(crate) mod records;
mod user_knots;
use edits::{
    assumed_body_display_loss, edited_bodies, edited_faces, edited_points,
    validate_act_appearance_bindings, validate_act_entity_edits, validate_act_guid_edits,
    validate_act_link_edits, validate_act_registry_channel_edits, validate_body_member_edits,
    validate_body_native_key_edits, validate_body_transform_edits, validate_body_visibility_edits,
    validate_coedge_sense_edits, validate_color_edits, validate_configuration_edits,
    validate_construction_recipe_edits, validate_creation_timestamp_edits, validate_curve_edits,
    validate_design_type_edits, validate_edge_continuity_edits, validate_edge_ownership_edits,
    validate_edge_range_edits, validate_entity_header_edits, validate_face_sense_edits,
    validate_face_sidedness_edits, validate_history_state_edits, validate_lost_edge_edits,
    validate_material_assignment_appearances, validate_material_assignment_edits,
    validate_pcurve_edits, validate_persistent_reference_edits, validate_procedural_curve_edits,
    validate_procedural_surface_edits, validate_procedural_surface_fit_edits,
    validate_sketch_curve_edits, validate_sketch_point_edits, validate_sketch_relation_edits,
    validate_surface_edits, validate_tolerant_coedge_edits, validate_tolerant_edge_edits,
    validate_tolerant_vertex_edits, validate_transform_hint_edits, validate_vertex_ownership_edits,
    validate_wire_topology_edits, NurbsCurveEdit, NurbsSurfaceEdit, PatchNatives, StreamEdits,
};
use geometry::patch_geometry;
use records::{
    patch_body_members, patch_body_native_keys, patch_body_visibilities, patch_byte_edits,
    patch_design_body_keys, patch_edge_ownerships, patch_history_states, patch_sketch_curves,
    patch_tolerant_coedge_parameters, patch_transform_hints, patch_wire_topologies,
};

pub(crate) fn write_semantic<'c: 'a, 'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'c>,
    token: NativeToken,
    target: &CadIr,
    source: &super::KeptArchive<'a>,
    writer: &mut dyn Write,
    notes: &mut Vec<String>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<DesignEdit>, CodecError> {
    let baseline = source.decoded(ctx, token)?;
    let scan = source.scan(ctx)?;
    let mut projected_target =
        (baseline.ir().geometry.points != target.geometry.points).then(|| target.clone());
    if let Some(target) = &mut projected_target {
        let mut projection_notes = Vec::new();
        crate::geometry_admission::project_line_endpoints(target, &mut projection_notes)?;
        losses.extend(projection_notes.iter().map(|note| note.loss(note.record())));
    }
    let target = projected_target.as_ref().unwrap_or(target);

    let mut table_losses = Vec::new();
    if baseline.report().losses.iter().any(|loss| {
        [
            F3dLossCode::DesignIntentUndecoded,
            F3dLossCode::DesignIntentUnreadable,
        ]
        .iter()
        .any(|code| loss.code == code.kind())
    }) {
        return Err(CodecError::NotImplemented(
            "F3D semantic patching refuses a source whose design intent was not decoded".into(),
        ));
    }
    let baseline_native = f3d_native(ctx, token, baseline.ir())?;
    let target_was_compacted = baseline
        .ir()
        .native
        .own(token)
        .zip(target.native.own(token))
        .is_some_and(|(stated, namespace)| {
            cadmpeg_f3d_native::native::F3dNative::is_source_image_compacted(
                baseline.ir(),
                stated,
                namespace,
            )
        });
    let mut target_native = f3d_native(ctx, token, target)?;
    if target_was_compacted {
        if let (Some(baseline), Some(target_native)) =
            (baseline_native.as_ref(), target_native.as_mut())
        {
            target_native.merge_missing_source_backed(baseline);
        }
    }
    let (edits, dropped) = design::edits(baseline.ir(), target)?;
    let mut rebased = if edits.is_empty() {
        None
    } else {
        parameters::active_edits(target, baseline.ir())
    };
    let rebased_edits = rebased.as_ref().map(|rebased| {
        let mut edits = design::parameter_edits(&baseline.ir().design, &rebased.ir.design);
        edits.retain(|edit| {
            edit.parameter()
                .is_none_or(|parameter| !design::leaves_out(&dropped, &parameter.id))
        });
        edits
    });
    let parameter_edits = parameters::Parameters::plan(
        scan,
        baseline,
        rebased_edits.as_deref().unwrap_or(&edits),
        baseline_native.as_ref(),
    )?;
    if let Some(rebased) = &mut rebased {
        parameters::keep_unwritten_overrides(rebased, target, &parameter_edits.written);
        if edits
            .iter()
            .filter_map(design::Edit::parameter)
            .any(|parameter| rebased.parameters.contains_key(&parameter.id))
        {
            table_losses.append(&mut rebased.losses);
        }
    }
    let table_target = rebased.as_ref().map_or(target, |rebased| &rebased.ir);
    let tables = target_native
        .as_ref()
        .filter(|native| {
            edits.contains(&design::Edit::Configurations)
                || !parameter_edits.written.is_empty()
                || baseline_native.as_ref().is_none_or(|stored| {
                    stored.design_configurations != native.design_configurations
                })
        })
        .map(|native| {
            crate::writer::generate::configuration_table::patched(
                table_target,
                native,
                &baseline.ir().design,
                &parameter_edits.written,
            )
        })
        .transpose()?;
    let natives = PatchNatives {
        baseline: baseline_native.as_ref(),
        target: target_native.as_ref(),
    };
    let moved_points = edited_points(&baseline.ir().geometry.points, &target.geometry.points)?;
    let edited_curves =
        validate_curve_edits(&baseline.ir().geometry.curves, &target.geometry.curves)?;
    let edge_senses = target_native
        .as_ref()
        .or(baseline_native.as_ref())
        .map(|native| {
            native
                .edge_continuities
                .iter()
                .map(|c| (c.edge.as_str(), c.sense))
                .collect::<std::collections::HashMap<_, _>>()
        })
        .unwrap_or_default();
    let reversed_curves =
        crate::writer::primitives::reversed_curve_ids(&target.geometry.edges, |edge| {
            edge_senses
                .get(edge.id.as_str())
                .copied()
                .unwrap_or(cadmpeg_ir::topology::Sense::Forward)
        });
    let subset_shifts = native_subset_shifts(target);
    let nurbs_curve_edits =
        edited_curves
            .iter()
            .filter_map(|(id, before, after)| {
                let (
                    Some(SolvedCurveGeometry::Nurbs(before)),
                    Some(SolvedCurveGeometry::Nurbs(nurbs)),
                ) = (before.geometry.solved(), after.geometry.solved())
                else {
                    return None;
                };
                let mut nurbs = nurbs.clone();
                if reversed_curves.contains(&after.id) {
                    nurbs.reverse_parameterization();
                }
                if let Some(&shift) = subset_shifts.get(after.id.as_str()) {
                    nurbs
                        .edit_knots(|knots| knots.iter_mut().for_each(|knot| *knot += shift))
                        .ok()?;
                }
                Some((
                    (*id).to_owned(),
                    NurbsCurveEdit {
                        periodic: (before.periodic() != nurbs.periodic())
                            .then_some(nurbs.periodic()),
                        curve: nurbs,
                    },
                ))
            })
            .collect::<BTreeMap<_, _>>();
    let pcurve_edits = validate_pcurve_edits(&baseline.ir().geometry, &target.geometry)?;
    let edited_surfaces =
        validate_surface_edits(&baseline.ir().geometry.surfaces, &target.geometry.surfaces)?;
    let nurbs_surface_edits = edited_surfaces
        .iter()
        .filter_map(|(id, before, after)| {
            let (
                Some(SolvedSurfaceGeometry::Nurbs(before)),
                Some(SolvedSurfaceGeometry::Nurbs(nurbs)),
            ) = (before.geometry.solved(), after.geometry.solved())
            else {
                return None;
            };
            Some((
                (*id).to_owned(),
                NurbsSurfaceEdit {
                    surface: nurbs.clone(),
                    periodic: (before.u_periodic() != nurbs.u_periodic()
                        || before.v_periodic() != nurbs.v_periodic())
                    .then_some([nurbs.u_periodic(), nurbs.v_periodic()]),
                },
            ))
        })
        .collect::<BTreeMap<_, _>>();
    let extrusion_direction_edits = validate_procedural_surface_edits(baseline.ir(), target)?;
    let procedural_surface_fit_edits =
        validate_procedural_surface_fit_edits(baseline.ir(), target)?;
    let procedural_curve_edits = validate_procedural_curve_edits(
        &baseline.ir().geometry.procedural_curves,
        &target.geometry.procedural_curves,
    )?;
    let validators: [fn(PatchNatives<'_>) -> Result<StreamEdits, CodecError>; 12] = [
        validate_sketch_point_edits,
        validate_sketch_relation_edits,
        validate_persistent_reference_edits,
        validate_construction_recipe_edits,
        validate_entity_header_edits,
        validate_design_type_edits,
        validate_lost_edge_edits,
        validate_material_assignment_edits,
        validate_act_guid_edits,
        validate_act_registry_channel_edits,
        validate_act_link_edits,
        validate_act_entity_edits,
    ];
    let mut stream_edits = StreamEdits::new();
    for validate in validators {
        for (stream, edits) in validate(natives)? {
            stream_edits.entry(stream).or_default().extend(edits);
        }
    }
    let sketch_curve_edits = validate_sketch_curve_edits(natives)?;
    let body_member_edits = validate_body_member_edits(natives)?;
    let protein_appearance_edits =
        validate_material_assignment_appearances(natives, baseline.ir(), target)?;
    let baseline_act_table_references = natives
        .baseline
        .map(|native| &native.act_table_references[..])
        .unwrap_or_default();
    let target_act_table_references = natives
        .target
        .map(|native| &native.act_table_references[..])
        .unwrap_or_default();
    if baseline_act_table_references != target_act_table_references {
        let changed = |side: &[ActTableReference], other: &[ActTableReference]| {
            side.iter()
                .filter(|reference| !other.contains(reference))
                .map(|reference| reference.id().clone())
                .collect::<BTreeSet<_>>()
        };
        let mut records = changed(baseline_act_table_references, target_act_table_references);
        records.extend(changed(
            target_act_table_references,
            baseline_act_table_references,
        ));
        return Err(edits::naming(
            "F3D ACT table-reference edits require regeneration of the complete table graph",
            records,
        ));
    }
    let configuration_edits = validate_configuration_edits(
        baseline_native
            .as_ref()
            .map_or(&[][..], |native| native.design_configurations.as_slice()),
        match (&tables, &target_native) {
            (Some(tables), _) => tables.destination.documents.as_ref(),
            (None, Some(native)) => &native.design_configurations,
            (None, None) => &[],
        },
    )?;
    validate_act_appearance_bindings(natives, baseline.ir(), target)?;
    let bodies = edited_bodies(baseline.ir(), target)?;
    let faces = edited_faces(baseline.ir(), target)?;
    let body_transform_edits = validate_body_transform_edits(&bodies)?;
    let body_visibility_edits = validate_body_visibility_edits(natives, &bodies)?;
    table_losses.extend(assumed_body_display_loss(&body_visibility_edits));
    let body_native_key_edits = validate_body_native_key_edits(natives)?;
    let transform_hint_edits = validate_transform_hint_edits(natives)?;
    let entity_color_edits = validate_color_edits(&bodies, &faces)?;
    let mut edge_range_edits =
        validate_edge_range_edits(&baseline.ir().geometry.edges, &target.geometry.edges)?;
    let records = TopologyRecords::new(&target.geometry);
    for (edge_id, range) in &mut edge_range_edits {
        let Some(curve) = records.edges(edge_id).and_then(|edge| edge.curve()) else {
            continue;
        };
        if let Some(carrier) = records.curves(curve.as_str()) {
            *range = native_edge_range(*range, &carrier.geometry);
        }
        if let Some(&shift) = subset_shifts.get(curve.as_str()) {
            range[0] += shift;
            range[1] += shift;
        }
    }
    let face_sense_edits = validate_face_sense_edits(natives, &faces);
    let coedge_sense_edits =
        validate_coedge_sense_edits(&baseline.ir().geometry.coedges, &target.geometry.coedges)?;
    let history_state_edits = validate_history_state_edits(natives, |histories| {
        crate::history::restore_state_children(ctx, scan, histories)
    })?;
    let creation_timestamp_edits = validate_creation_timestamp_edits(natives)?;
    let edge_continuity_edits = validate_edge_continuity_edits(natives)?;
    let edge_ownership_edits = validate_edge_ownership_edits(natives, target)?;
    let vertex_ownership_edits = validate_vertex_ownership_edits(natives, target)?;
    let face_sidedness_edits = validate_face_sidedness_edits(natives)?;
    let tolerant_edge_edits = validate_tolerant_edge_edits(natives, baseline.ir(), target)?;
    let tolerant_vertex_edits = validate_tolerant_vertex_edits(natives, baseline.ir(), target)?;
    let tolerant_coedge_edits = validate_tolerant_coedge_edits(natives, baseline.ir(), target)?;
    let wire_topology_edits = validate_wire_topology_edits(natives)?;
    let mut user_knot_edits = user_knots::edits(baseline.ir(), target)?;
    let mut supported_target = baseline.ir().clone();
    supported_target
        .geometry
        .subds
        .clone_from(&target.geometry.subds);
    supported_target
        .geometry
        .points
        .clone_from(&target.geometry.points);
    supported_target
        .geometry
        .curves
        .clone_from(&target.geometry.curves);
    supported_target
        .geometry
        .surfaces
        .clone_from(&target.geometry.surfaces);
    supported_target
        .geometry
        .pcurves
        .clone_from(&target.geometry.pcurves);
    let records = cadmpeg_ir::index::records::TopologyRecords::new(&target.geometry);
    for body in &mut supported_target.geometry.bodies {
        if let Some(candidate) = records.bodies(body.id.as_str()) {
            body.transform = candidate.transform;
            body.color = candidate.color;
            body.visible = candidate.visible;
        }
    }
    supported_target
        .geometry
        .edges
        .clone_from(&target.geometry.edges);
    supported_target
        .geometry
        .vertices
        .clone_from(&target.geometry.vertices);
    supported_target
        .geometry
        .faces
        .clone_from(&target.geometry.faces);
    supported_target
        .geometry
        .coedges
        .clone_from(&target.geometry.coedges);
    supported_target
        .model
        .appearance_bindings
        .clone_from(&target.model.appearance_bindings);
    supported_target
        .model
        .appearances
        .clone_from(&target.model.appearances);
    supported_target
        .geometry
        .procedural_surfaces
        .clone_from(&target.geometry.procedural_surfaces);
    supported_target
        .geometry
        .procedural_curves
        .clone_from(&target.geometry.procedural_curves);
    if let (Some(mut supported), Some(target_native)) =
        (baseline_native.clone(), target_native.as_ref())
    {
        supported
            .body_native_keys
            .clone_from(&target_native.body_native_keys);
        supported
            .sketch_points
            .clone_from(&target_native.sketch_points);
        supported
            .sketch_curve_identities
            .clone_from(&target_native.sketch_curve_identities);
        supported
            .sketch_relations
            .clone_from(&target_native.sketch_relations);
        supported
            .persistent_references
            .clone_from(&target_native.persistent_references);
        supported
            .construction_recipes
            .clone_from(&target_native.construction_recipes);
        supported
            .design_body_members
            .clone_from(&target_native.design_body_members);
        supported
            .design_configurations
            .clone_from(&target_native.design_configurations);
        supported
            .design_entity_headers
            .clone_from(&target_native.design_entity_headers);
        supported
            .design_types
            .clone_from(&target_native.design_types);
        supported
            .lost_edge_references
            .clone_from(&target_native.lost_edge_references);
        supported
            .design_material_assignments
            .clone_from(&target_native.design_material_assignments);
        supported.act_guids.clone_from(&target_native.act_guids);
        supported
            .act_registry_channels
            .clone_from(&target_native.act_registry_channels);
        supported
            .act_component_links
            .clone_from(&target_native.act_component_links);
        supported
            .act_entities
            .clone_from(&target_native.act_entities);
        supported
            .asm_histories
            .clone_from(&target_native.asm_histories);
        supported
            .creation_timestamps
            .clone_from(&target_native.creation_timestamps);
        supported
            .edge_continuities
            .clone_from(&target_native.edge_continuities);
        supported
            .edge_ownerships
            .clone_from(&target_native.edge_ownerships);
        supported
            .vertex_ownerships
            .clone_from(&target_native.vertex_ownerships);
        supported
            .face_sidedness
            .clone_from(&target_native.face_sidedness);
        supported
            .tolerant_coedge_parameters
            .clone_from(&target_native.tolerant_coedge_parameters);
        supported
            .tolerant_edge_tails
            .clone_from(&target_native.tolerant_edge_tails);
        supported
            .tolerant_vertex_tails
            .clone_from(&target_native.tolerant_vertex_tails);
        supported
            .transform_hints
            .clone_from(&target_native.transform_hints);
        supported
            .wire_topologies
            .clone_from(&target_native.wire_topologies);
        supported.store(ctx, supported_target.native.own_mut(token))?;
        if target_was_compacted {
            crate::decode::compact_root_source_backed(token, &mut supported_target, target);
        }
    }
    let mut stated = target.clone();
    for document in [&mut supported_target, &mut stated] {
        document.design = cadmpeg_ir::document::Design::default();
        if let Some(namespace) = document.native.own_get_mut(token) {
            namespace
                .arenas_mut()
                .retain(|_, records| !records.is_empty());
        }
        document.native.remove_if_empty(token);
    }
    if let Some(losses) = cadmpeg_lower::edits::edits_outside_digest(
        ctx,
        "f3d",
        "F3D",
        cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID,
        "does not write these edited records",
        &supported_target,
        &stated,
    )? {
        let named = losses
            .into_iter()
            .map(|loss| loss.message)
            .collect::<Vec<_>>()
            .join("; ");
        return Err(CodecError::NotImplemented(format!(
            "the document has an edit outside its design, in a record or a field that the F3D \
             patch does not write: {named}"
        )));
    }

    let active_brep = baseline
        .ir()
        .source
        .as_ref()
        .and_then(|source| source.attributes.get("active_brep"));
    if active_brep.is_none() && baseline.ir().geometry != target.geometry {
        return Err(CodecError::malformed("F3D baseline has no active BREP"));
    }
    if baseline.ir().geometry != target.geometry {
        let geometry = &baseline.ir().geometry;
        let qualified = geometry
            .points
            .iter()
            .any(|item| item.id.as_str().starts_with("f3d:brep/"))
            || geometry
                .curves
                .iter()
                .any(|item| item.id.as_str().starts_with("f3d:brep/"))
            || geometry
                .surfaces
                .iter()
                .any(|item| item.id.as_str().starts_with("f3d:brep/"))
            || geometry
                .bodies
                .iter()
                .any(|item| item.id.as_str().starts_with("f3d:brep/"));
        if qualified
            || matches!(
                scan.kind,
                crate::container::F3dContainerKind::MultiDocument { .. }
            )
        {
            return Err(CodecError::NotImplemented(
                "F3D geometry patching cannot address qualified or nested BREP records".into(),
            ));
        }
    }
    let positions = moved_points
        .iter()
        .map(|(id, _, point)| ((*id).to_owned(), point.position().get()))
        .collect::<BTreeMap<_, _>>();
    let mut lines = BTreeMap::new();
    let mut conics = BTreeMap::new();
    let mut degenerate_curves = BTreeMap::new();
    for (id, _, curve) in &edited_curves {
        let CurveGeometry::Solved(geometry) = &curve.geometry else {
            continue;
        };
        let id = (*id).to_owned();
        let reverse = reversed_curves.contains(&curve.id);
        match geometry {
            SolvedCurveGeometry::Line(line) => {
                let mut line = *line;
                if reverse {
                    line.reverse_parameterization();
                }
                lines.insert(id, (line.origin().get(), *line.direction().as_raw()));
            }
            SolvedCurveGeometry::Circle(circle) => {
                let mut circle = *circle;
                if reverse {
                    circle.reverse_parameterization();
                }
                let (frame, radius) = (circle.frame(), circle.radius().get());
                conics.insert(
                    id,
                    (
                        circle.center().get(),
                        *frame.axis().as_raw(),
                        *frame.reference().as_raw(),
                        radius,
                        radius,
                    ),
                );
            }
            SolvedCurveGeometry::Ellipse(ellipse) => {
                let mut ellipse = *ellipse;
                if reverse {
                    ellipse.reverse_parameterization();
                }
                conics.insert(
                    id,
                    (
                        ellipse.center().get(),
                        *ellipse.frame().axis().as_raw(),
                        *ellipse.frame().reference().as_raw(),
                        ellipse.major_radius().get(),
                        ellipse.minor_radius().get(),
                    ),
                );
            }
            SolvedCurveGeometry::Degenerate(degenerate) => {
                degenerate_curves.insert(id, degenerate.point().get());
            }
            _ => {}
        }
    }
    let mut planes = BTreeMap::new();
    let mut spheres = BTreeMap::new();
    let mut tori = BTreeMap::new();
    let mut cones = BTreeMap::new();
    for (id, _, surface) in &edited_surfaces {
        let SurfaceGeometry::Solved(geometry) = &surface.geometry else {
            continue;
        };
        let id = (*id).to_owned();
        match geometry {
            SolvedSurfaceGeometry::Plane(plane) => {
                planes.insert(
                    id,
                    (
                        plane.origin().get(),
                        *plane.frame().axis().as_raw(),
                        *plane.frame().reference().as_raw(),
                    ),
                );
            }
            SolvedSurfaceGeometry::Sphere(sphere) => {
                spheres.insert(
                    id,
                    (
                        sphere.center().get(),
                        *sphere.frame().axis().as_raw(),
                        *sphere.frame().reference().as_raw(),
                        sphere.radius().get(),
                    ),
                );
            }
            SolvedSurfaceGeometry::Torus(torus) => {
                tori.insert(
                    id,
                    (
                        torus.center().get(),
                        *torus.frame().axis().as_raw(),
                        *torus.frame().reference().as_raw(),
                        torus.major_radius().get(),
                        torus.minor_radius().get(),
                    ),
                );
            }
            SolvedSurfaceGeometry::Cylinder(cylinder) => {
                cones.insert(
                    id,
                    (
                        cylinder.origin().get(),
                        *cylinder.frame().axis().as_raw(),
                        *cylinder.frame().reference().as_raw(),
                        cylinder.radius().get(),
                        1.0,
                        0.0,
                    ),
                );
            }
            SolvedSurfaceGeometry::Cone(cone) => {
                cones.insert(
                    id,
                    (
                        cone.origin().get(),
                        *cone.frame().axis().as_raw(),
                        *cone.frame().reference().as_raw(),
                        cone.radius().get(),
                        cone.ratio().get(),
                        cone.half_angle().get(),
                    ),
                );
            }
            _ => {}
        }
    }

    let mut patched_protein_appearances = BTreeSet::new();
    let patch_member =
        |name: &str, bytes: &mut Vec<u8>, notes: &mut Vec<String>| -> Result<(), CodecError> {
            parameter_edits.rewrite_index(name, bytes);
            if let Some(cage) = user_knot_edits.remove(name) {
                *bytes = crate::tsm::user_knots::rewrite(ctx, name, bytes, &cage)?;
            }
            if let Some(configuration) = configuration_edits.get(name) {
                bytes.clone_from(configuration);
            }
            if active_brep.is_some_and(|active| name == active) {
                patch_geometry(
                    bytes,
                    &geometry::GeometryEdits {
                        positions: &positions,
                        lines: &lines,
                        conics: &conics,
                        degenerate_curves: &degenerate_curves,
                        planes: &planes,
                        spheres: &spheres,
                        tori: &tori,
                        cones: &cones,
                        body_transforms: &body_transform_edits,
                        entity_colors: &entity_color_edits,
                        edge_ranges: &edge_range_edits,
                        face_senses: &face_sense_edits,
                        coedge_senses: &coedge_sense_edits,
                        procedural_surface_edits: &extrusion_direction_edits,
                        nurbs_surfaces: &nurbs_surface_edits,
                        nurbs_curves: &nurbs_curve_edits,
                        pcurves: &pcurve_edits,
                        procedural_curve_edits: &procedural_curve_edits,
                        procedural_surface_fits: &procedural_surface_fit_edits,
                        creation_timestamps: &creation_timestamp_edits,
                        edge_continuities: &edge_continuity_edits,
                        vertex_ownerships: &vertex_ownership_edits,
                        face_sidedness: &face_sidedness_edits,
                        tolerant_edges: &tolerant_edge_edits,
                        tolerant_vertices: &tolerant_vertex_edits,
                    },
                )?;
                patch_transform_hints(bytes, &transform_hint_edits)?;
                patch_tolerant_coedge_parameters(bytes, &tolerant_coedge_edits)?;
                patch_wire_topologies(bytes, &wire_topology_edits)?;
                patch_edge_ownerships(bytes, &edge_ownership_edits)?;
                patch_body_native_keys(bytes, &body_native_key_edits.asm)?;
                if let Some(edits) = history_state_edits.get(name) {
                    patch_history_states(bytes, edits)?;
                }
            } else {
                if name.ends_with(".protein") && !protein_appearance_edits.is_empty() {
                    let protein = crate::materials::protein_source(ctx, scan, name)?;
                    let (patched_bytes, patched_guids) = crate::materials::patch_protein_source(
                        &protein,
                        &protein_appearance_edits,
                        notes,
                        ctx,
                    )?;
                    *bytes = patched_bytes;
                    patched_protein_appearances.extend(patched_guids);
                }
                if let Some(edits) = sketch_curve_edits.get(name) {
                    patch_sketch_curves(bytes, edits)?;
                }
                if let Some(edits) = body_member_edits.get(name) {
                    patch_body_members(bytes, edits)?;
                }
                if let Some(edits) = body_visibility_edits.get(name) {
                    patch_body_visibilities(bytes, edits)?;
                }
                if let Some(edits) = body_native_key_edits.design.get(name) {
                    patch_design_body_keys(bytes, edits)?;
                }
                if let Some(edits) = stream_edits.get(name) {
                    patch_byte_edits(bytes, edits)?;
                }
            }
            parameter_edits.rewrite_bulk(name, bytes)
        };
    let output = crate::zip_write::rewrite(
        ctx,
        source.bytes(),
        "F3D",
        notes,
        |name, entry| scan.rewrite_member(name, entry),
        patch_member,
    )?;
    if !user_knot_edits.is_empty() {
        return Err(edits::naming(
            "one or more edited T-spline surfaces have no writable TSM member",
            target
                .geometry
                .subds
                .iter()
                .filter(|surface| {
                    surface.source_object.as_ref().is_some_and(|source| {
                        user_knot_edits.contains_key(source.object_id.as_str())
                    })
                })
                .map(|surface| surface.id.as_str()),
        ));
    }
    if patched_protein_appearances.len() != protein_appearance_edits.len() {
        return Err(edits::naming(
            "one or more edited F3D appearances have no writable Protein carrier",
            target
                .model
                .appearances
                .iter()
                .filter(|appearance| {
                    appearance.visual_guid.as_ref().is_some_and(|guid| {
                        protein_appearance_edits.contains_key(guid)
                            && !patched_protein_appearances.contains(guid)
                    })
                })
                .map(|appearance| appearance.id.as_str()),
        ));
    }
    let destination = tables.as_ref().map(|tables| &tables.destination);
    let read_losses = if parameter_edits.is_empty() {
        destination.map_or_else(Vec::new, |tables| {
            tables.read_back(token, ctx.policy(), &output, table_target)
        })
    } else {
        read_written_document(&output, ctx.policy(), token, |read, native| {
            let tables = destination.map_or_else(Vec::new, |tables| {
                tables.differences(table_target, read, native)
            });
            parameter_edits
                .differences(table_target, read, native)
                .into_iter()
                .chain(tables)
                .collect()
        })
        .unwrap_or_else(|error| {
            let tables = destination.map(|tables| tables.unread(&error));
            parameter_edits
                .unread(&error)
                .into_iter()
                .chain(tables)
                .collect()
        })
    };
    table_losses.extend(read_losses);
    parameter_edits.stale_losses(target, &mut table_losses);
    if let Some(tables) = tables {
        table_losses.extend(tables.losses);
    }
    writer.write_all(&output)?;
    losses.extend(table_losses);
    Ok(dropped)
}

fn native_subset_shifts(ir: &CadIr) -> std::collections::HashMap<&str, f64> {
    ir.geometry
        .procedural_curves
        .iter()
        .filter_map(|procedural| {
            let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Subset(subset) =
                procedural.definition()
            else {
                return None;
            };
            let curve = ir.geometry.procedural_curve_owner(&procedural.id)?;
            let [first, last] = subset.parameter_range().endpoints();
            let shift = if *subset.sense() { first } else { -last };
            Some((curve.as_str(), shift))
        })
        .collect()
}

#[cfg(test)]
mod tests;
