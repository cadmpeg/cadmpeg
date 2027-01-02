// SPDX-License-Identifier: Apache-2.0
//! `SolveSpace` `.slvs` document decode into [`cadmpeg_ir::CadIr`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetContent, AssetId};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::brep;
use crate::design;
use crate::dialect;
use crate::loss::SlvsLossCode;
use crate::parser::{
    self, EntityRecord, ParsedSlvs, ENTITY_ARC, ENTITY_CIRCLE, ENTITY_LINE_SEGMENT,
    ENTITY_WORKPLANE, GROUP_LINKED, MAX_PARSE_WORK,
};
use crate::style;

/// Maximum analytic entity curves transferred into `CadIr.geometry.curves`.
// resource-cap: MAX_TRANSFERRED_CURVES = 2
const MAX_TRANSFERRED_CURVES: usize = 100_000;

/// Minimum unit-quaternion magnitude accepted for normal entity frames.
const MIN_NORMAL_NORM: f64 = 1e-12;
/// Minimum line segment length or arc radius (millimeters) accepted as non-degenerate.
const MIN_CURVE_EXTENT: f64 = 1e-12;
/// Maximum relative mismatch between start and end radii of a circular arc.
const ARC_RADIUS_REL_TOL: f64 = 1e-3;
/// Minimum positive sweep angle (radians) before wrapping a circular arc by `TAU`.
const MIN_ARC_SWEEP_RAD: f64 = 1e-12;

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let work_bytes = root
        .window()
        .len()
        .checked_mul(2)
        .ok_or_else(|| CodecError::Malformed("SLVS input length overflow".to_owned()))?;
    let work = WorkBudget::new(MAX_PARSE_WORK.max(work_bytes));
    let parsed = parser::parse(ctx, root, &work)?;
    let mut losses = parsed.losses.clone();
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let declared = parser::declared_entries(parsed.revision);

    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.revision"),
        parsed.revision.tag().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.header"),
        parsed.revision.header_label().to_owned(),
    );
    attributes.insert(cadmpeg_core::nonblank_const!("slvs.units"), "mm".to_owned());
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.group_count"),
        parsed.groups.len().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.param_count"),
        parsed.params.len().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.request_count"),
        parsed.requests.len().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.entity_count"),
        parsed.entities.len().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.constraint_count"),
        parsed.constraints.len().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.style_count"),
        parsed.styles.len().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.surface_count"),
        parsed.surfaces.len().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.curve_count"),
        parsed.curves.len().to_string(),
    );

    if parsed.noncanonical_count > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("slvs.noncanonical_count"),
            parsed.noncanonical_count.to_string(),
        );
    }
    if parsed.unknown_line_count > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("slvs.unknown_line_count"),
            parsed.unknown_line_count.to_string(),
        );
    }
    if parsed.unknown_record_count > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("slvs.unknown_record_count"),
            parsed.unknown_record_count.to_string(),
        );
    }

    let mut ir = CadIr::empty();
    let mut given_up: Vec<GivenUpPart> = Vec::new();
    if !ctx.container_only() {
        populate_type_attributes(&parsed, &mut attributes)?;

        let links = parser::collect_linked_files(&parsed.groups);
        let root_id = ProductDefinitionId::mint("slvs:model:product-definition#root").ok();
        let mut has_root_def = false;
        if !links.is_empty() {
            attributes.insert(
                cadmpeg_core::nonblank_const!("slvs.linked_file_count"),
                links.len().to_string(),
            );
            for (handle, uri) in &links {
                if let (Ok(id), Some(uri_nb)) = (
                    AssetId::mint(format!("slvs:model:asset#g{handle:08x}")),
                    NonBlankString::new(uri.clone()),
                ) {
                    ir.model.assets.push(Asset {
                        name: uri_basename(uri),
                        media_type: NonBlankString::new("application/x-solvespace".to_owned()),
                        ..Asset::new(id, AssetContent::External { uri: uri_nb })
                    });
                }
            }
            if !ir.model.assets.is_empty() {
                if let Some(rid) = root_id.clone() {
                    ir.model
                        .product_definitions
                        .push(ProductDefinition::root(rid, ExternalDocument::default()));
                    has_root_def = true;
                }
            }
            losses.push(SlvsLossCode::LinkUnresolved.note(format!(
                "{} linked external .slvs file reference(s) recorded as external assets and not resolved",
                links.len()
            )));
        }

        let (validated_curves, skipped_curves, curve_capped) = validate_entity_curves(&parsed)?;
        if validated_curves > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("slvs.validated_analytic_curve_count"),
                validated_curves.to_string(),
            );
        }
        if skipped_curves > 0 {
            losses.push(SlvsLossCode::ContainerNoncanonical.note(format!(
                "{skipped_curves} non-construction line, circle, or arc entity record(s) skipped due to missing or degenerate geometry"
            )));
        }
        if curve_capped {
            losses.push(SlvsLossCode::BodyScanCapped.note(format!(
                "stopped validating analytic entity curves after {MAX_TRANSFERRED_CURVES} curves"
            )));
        }

        // Lower cached rational Bézier B-rep surfaces and curves.
        let brep_outcome = ctx.run_part(|| {
            brep::lower_cached_brep(ctx, &parsed, &mut ir, &mut losses, &mut given_up)
        })?;
        let brep_summary = match brep_outcome {
            Ok(summary) => summary,
            Err(error) => {
                let part = Part::at("slvs", "brep", 0, &[], [ArenaClass::Model])
                    .named("cached-brep")
                    .digest_only();
                given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                brep::BrepLoweringSummary::default()
            }
        };
        if brep_summary.lowered_surfaces > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("slvs.lowered_surface_count"),
                brep_summary.lowered_surfaces.to_string(),
            );
        }
        if brep_summary.lowered_curves > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("slvs.lowered_curve_count"),
                brep_summary.lowered_curves.to_string(),
            );
        }
        if brep_summary.trimmed_faces > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("slvs.trimmed_face_count"),
                brep_summary.trimmed_faces.to_string(),
            );
        }
        if brep_summary.solid_bodies > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("slvs.solid_body_count"),
                brep_summary.solid_bodies.to_string(),
            );
        }
        if brep_summary.sheet_bodies > 0 {
            attributes.insert(
                cadmpeg_core::nonblank_const!("slvs.sheet_body_count"),
                brep_summary.sheet_bodies.to_string(),
            );
        }

        // Lower Style records into Appearance and PresentationLayer records.
        let style_outcome = ctx
            .run_part(|| style::lower_styles(ctx, &parsed, &mut ir, &mut losses, &mut given_up))?;
        if let Err(error) = style_outcome {
            let part = Part::at("slvs", "styles", 0, &[], [ArenaClass::Model])
                .named("styles")
                .digest_only();
            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
        }

        // Lower Groups, Params, Sketches, Features, and verified Constraints.
        let needs_design = !parsed.groups.is_empty()
            || !parsed.params.is_empty()
            || !parsed.requests.is_empty()
            || !parsed.constraints.is_empty();
        if needs_design {
            if let Some(rid) = root_id.clone() {
                let design_outcome =
                    ctx.run_part(|| design::lower_design(&parsed, &rid, &mut ir, &mut losses))?;
                match design_outcome {
                    Ok(design_summary) => {
                        if design_summary.transferred_any && !has_root_def {
                            ir.model
                                .product_definitions
                                .push(ProductDefinition::root(rid, ExternalDocument::default()));
                            has_root_def = true;
                        }
                        if design_summary.unlowered_curve_entities > 0 {
                            losses.push(SlvsLossCode::CurvePending.note(format!(
                                "{} validated analytic entity curve(s) not attached to a lowered sketch",
                                design_summary.unlowered_curve_entities
                            )));
                        }
                    }
                    Err(error) => {
                        let part = Part::at("slvs", "design", 0, &[], [ArenaClass::Model])
                            .named("design")
                            .digest_only();
                        given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                    }
                }
            }
        } else if validated_curves > 0 {
            losses.push(SlvsLossCode::CurvePending.note(format!(
                "{validated_curves} validated analytic entity curve(s) inspected; no owning sketch group present"
            )));
        }

        // Register lowered B-rep bodies on the root ProductDefinition.
        if !ir.geometry.bodies.is_empty() {
            if !has_root_def {
                if let Some(rid) = root_id {
                    ir.model
                        .product_definitions
                        .push(ProductDefinition::root(rid, ExternalDocument::default()));
                }
            }
            let body_ids: Vec<_> = ir.geometry.bodies.iter().map(|b| b.id.clone()).collect();
            if let Some(root_def) = ir.model.product_definitions.first_mut() {
                root_def.bodies.extend(body_ids);
            }
            if !ir.design.scopes.is_empty() {
                ir.separate_unproduced_bodies();
            }
        }
    }

    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;

    ir.source = Some(SourceMeta::classified(
        dialect::layers(parsed.revision, declared),
        attributes,
    ));
    let mut body = DecodeBody::new(DecodeTransfer::at(
        ctx.depth(),
        ir.has_transferred_geometry(),
    ));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn populate_type_attributes(
    parsed: &ParsedSlvs,
    attributes: &mut BTreeMap<NonBlankString, String>,
) -> Result<(), CodecError> {
    let mut group_types = BTreeMap::new();
    let mut suppressed_groups = 0usize;
    let mut linked_groups = 0usize;
    for group in &parsed.groups {
        if let Some(gt) = group.group_type {
            parser::bump_usize(
                group_types.entry(gt).or_insert(0usize),
                "SLVS group type counter",
            )?;
            if gt == GROUP_LINKED {
                parser::bump_usize(&mut linked_groups, "SLVS linked group counter")?;
            }
        }
        if group.suppress == Some(true) {
            parser::bump_usize(&mut suppressed_groups, "SLVS suppressed group counter")?;
        }
    }
    if !group_types.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("slvs.group_types"),
            format_type_counts(&group_types),
        );
    }
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.suppressed_group_count"),
        suppressed_groups.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.linked_group_count"),
        linked_groups.to_string(),
    );

    let valued_params = parsed.params.iter().filter(|p| p.value.is_some()).count();
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.param_valued_count"),
        valued_params.to_string(),
    );

    let mut request_types = BTreeMap::new();
    for req in &parsed.requests {
        if let Some(rt) = req.request_type {
            parser::bump_usize(
                request_types.entry(rt).or_insert(0usize),
                "SLVS request type counter",
            )?;
        }
    }
    if !request_types.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("slvs.request_types"),
            format_type_counts(&request_types),
        );
    }

    let mut entity_types = BTreeMap::new();
    let mut points = 0usize;
    let mut normals = 0usize;
    let mut distances = 0usize;
    let mut faces = 0usize;
    let mut workplanes = 0usize;
    let mut lines = 0usize;
    let mut circles = 0usize;
    let mut arcs = 0usize;
    for ent in &parsed.entities {
        if let Some(et) = ent.entity_type {
            parser::bump_usize(
                entity_types.entry(et).or_insert(0usize),
                "SLVS entity type counter",
            )?;
            match et {
                2_000..=2_999 => parser::bump_usize(&mut points, "SLVS point counter")?,
                3_000..=3_999 => parser::bump_usize(&mut normals, "SLVS normal counter")?,
                4_000..=4_999 => parser::bump_usize(&mut distances, "SLVS distance counter")?,
                5_000..=5_999 => parser::bump_usize(&mut faces, "SLVS face counter")?,
                ENTITY_WORKPLANE => parser::bump_usize(&mut workplanes, "SLVS workplane counter")?,
                ENTITY_LINE_SEGMENT => parser::bump_usize(&mut lines, "SLVS line counter")?,
                ENTITY_CIRCLE => parser::bump_usize(&mut circles, "SLVS circle counter")?,
                ENTITY_ARC => parser::bump_usize(&mut arcs, "SLVS arc counter")?,
                _ => {}
            }
        }
    }
    if !entity_types.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("slvs.entity_types"),
            format_type_counts(&entity_types),
        );
    }
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.entity_point_count"),
        points.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.entity_normal_count"),
        normals.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.entity_distance_count"),
        distances.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.entity_face_count"),
        faces.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.entity_workplane_count"),
        workplanes.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.entity_line_count"),
        lines.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.entity_circle_count"),
        circles.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("slvs.entity_arc_count"),
        arcs.to_string(),
    );

    let mut constraint_types = BTreeMap::new();
    for con in &parsed.constraints {
        if let Some(ct) = con.constraint_type {
            parser::bump_usize(
                constraint_types.entry(ct).or_insert(0usize),
                "SLVS constraint type counter",
            )?;
        }
    }
    if !constraint_types.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("slvs.constraint_types"),
            format_type_counts(&constraint_types),
        );
    }

    if !parsed.surfaces.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("slvs.surface_ctrl_count"),
            parsed.total_surface_ctrls.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("slvs.surface_trim_count"),
            parsed.total_surface_trims.to_string(),
        );
    }
    if !parsed.curves.is_empty() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("slvs.curve_ctrl_count"),
            parsed.total_curve_ctrls.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("slvs.curve_point_count"),
            parsed.total_curve_points.to_string(),
        );
    }
    Ok(())
}

fn format_type_counts(counts: &BTreeMap<u32, usize>) -> String {
    counts
        .iter()
        .map(|(k, v)| format!("{k}:{v}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn uri_basename(uri: &str) -> Option<NonBlankString> {
    let base = uri.rsplit(['/', '\\']).next().unwrap_or(uri).trim();
    NonBlankString::new(base.to_owned())
}

/// Validates non-construction analytic entity curves (lines, circles, arcs)
/// using unit-quaternion normal frames and returns `(valid_count, skipped_count, capped)`.
fn validate_entity_curves(parsed: &ParsedSlvs) -> Result<(usize, usize, bool), CodecError> {
    let mut valid = 0usize;
    let mut seen_ids = BTreeSet::new();
    let mut skipped = 0usize;
    let mut capped = false;

    for ent in &parsed.entities {
        if ent.construction {
            continue;
        }
        let Some(kind) = ent.entity_type else {
            continue;
        };
        if !matches!(kind, ENTITY_LINE_SEGMENT | ENTITY_CIRCLE | ENTITY_ARC) {
            continue;
        }
        if valid >= MAX_TRANSFERRED_CURVES {
            capped = true;
            break;
        }
        let Some(handle) = ent.handle else {
            parser::bump_usize(&mut skipped, "SLVS skipped curve counter")?;
            continue;
        };
        if !seen_ids.insert(handle) {
            continue;
        }
        let ok = match kind {
            ENTITY_LINE_SEGMENT => build_line_curve(parsed, ent).is_some(),
            ENTITY_CIRCLE => build_circle_curve(parsed, ent).is_some(),
            ENTITY_ARC => build_arc_curve(parsed, ent).is_some(),
            _ => false,
        };
        if ok {
            parser::bump_usize(&mut valid, "SLVS validated curve counter")?;
        } else {
            parser::bump_usize(&mut skipped, "SLVS skipped curve counter")?;
        }
    }

    Ok((valid, skipped, capped))
}

fn lookup_point(parsed: &ParsedSlvs, handle: Option<u32>) -> Option<Point3> {
    let idx = *parsed.entity_index.get(&handle?)?;
    let ent = parsed.entities.get(idx)?;
    let x = ent.act_point[0].unwrap_or(0.0);
    let y = ent.act_point[1].unwrap_or(0.0);
    let z = ent.act_point[2].unwrap_or(0.0);
    if x.is_finite() && y.is_finite() && z.is_finite() {
        Some(Point3::new(x, y, z))
    } else {
        None
    }
}

fn lookup_normal_frame(parsed: &ParsedSlvs, handle: Option<u32>) -> Option<(Vector3, Vector3)> {
    let idx = *parsed.entity_index.get(&handle?)?;
    let ent = parsed.entities.get(idx)?;
    let qw = ent.act_normal[0].unwrap_or(0.0);
    let qx = ent.act_normal[1].unwrap_or(0.0);
    let qy = ent.act_normal[2].unwrap_or(0.0);
    let qz = ent.act_normal[3].unwrap_or(0.0);
    let norm = (qw * qw + qx * qx + qy * qy + qz * qz).sqrt();
    if !norm.is_finite() || norm <= MIN_NORMAL_NORM {
        return None;
    }
    let quat = (qw / norm, qx / norm, qy / norm, qz / norm);
    let u_axis = quat_rotate(quat, (1.0, 0.0, 0.0));
    let z_axis = quat_rotate(quat, (0.0, 0.0, 1.0));
    Some((
        Vector3::new(z_axis.0, z_axis.1, z_axis.2),
        Vector3::new(u_axis.0, u_axis.1, u_axis.2),
    ))
}

fn lookup_distance(parsed: &ParsedSlvs, handle: Option<u32>) -> Option<f64> {
    let idx = *parsed.entity_index.get(&handle?)?;
    let ent = parsed.entities.get(idx)?;
    let dist = ent.act_distance?;
    (dist.is_finite() && dist > 0.0).then_some(dist)
}

fn quat_rotate(quat: (f64, f64, f64, f64), vec: (f64, f64, f64)) -> (f64, f64, f64) {
    let (qw, qx, qy, qz) = quat;
    let tx = 2.0 * (qy * vec.2 - qz * vec.1);
    let ty = 2.0 * (qz * vec.0 - qx * vec.2);
    let tz = 2.0 * (qx * vec.1 - qy * vec.0);
    (
        vec.0 + qw * tx + (qy * tz - qz * ty),
        vec.1 + qw * ty + (qz * tx - qx * tz),
        vec.2 + qw * tz + (qx * ty - qy * tx),
    )
}

fn build_line_curve(
    parsed: &ParsedSlvs,
    ent: &EntityRecord,
) -> Option<(LineCurve, IncreasingParameterInterval)> {
    let p0 = lookup_point(parsed, ent.point_refs[0])?;
    let p1 = lookup_point(parsed, ent.point_refs[1])?;
    let delta = Vector3::new(p1.x - p0.x, p1.y - p0.y, p1.z - p0.z);
    let length = delta.norm();
    if !length.is_finite() || length <= MIN_CURVE_EXTENT {
        return None;
    }
    let dir = Vector3::new(delta.x / length, delta.y / length, delta.z / length);
    let line = LineCurve::try_new(p0, dir).ok()?;
    let range = IncreasingParameterInterval::new([0.0, length])?;
    Some((line, range))
}

fn build_circle_curve(
    parsed: &ParsedSlvs,
    ent: &EntityRecord,
) -> Option<(CircleCurve, IncreasingParameterInterval)> {
    let center = lookup_point(parsed, ent.point_refs[0])?;
    let (axis, u_axis) = lookup_normal_frame(parsed, ent.normal_ref)?;
    let radius = lookup_distance(parsed, ent.distance_ref)?;
    let circle = CircleCurve::try_new(center, axis, u_axis, radius).ok()?;
    Some((circle, IncreasingParameterInterval::TURN))
}

fn build_arc_curve(
    parsed: &ParsedSlvs,
    ent: &EntityRecord,
) -> Option<(CircleCurve, IncreasingParameterInterval)> {
    let center = lookup_point(parsed, ent.point_refs[0])?;
    let start = lookup_point(parsed, ent.point_refs[1])?;
    let end = lookup_point(parsed, ent.point_refs[2])?;
    let (axis, _) = lookup_normal_frame(parsed, ent.normal_ref)?;

    let r_start = Vector3::new(start.x - center.x, start.y - center.y, start.z - center.z);
    let r_end = Vector3::new(end.x - center.x, end.y - center.y, end.z - center.z);
    let radius = r_start.norm();
    let end_radius = r_end.norm();
    if !radius.is_finite()
        || radius <= MIN_CURVE_EXTENT
        || !end_radius.is_finite()
        || end_radius <= MIN_CURVE_EXTENT
    {
        return None;
    }
    if (radius - end_radius).abs() > ARC_RADIUS_REL_TOL * radius.max(1.0) {
        return None;
    }
    let u_axis = Vector3::new(r_start.x / radius, r_start.y / radius, r_start.z / radius);
    let v_axis = axis.cross(u_axis);
    let mut sweep = r_end.dot(v_axis).atan2(r_end.dot(u_axis));
    if !sweep.is_finite() {
        return None;
    }
    if sweep <= MIN_ARC_SWEEP_RAD {
        sweep += TAU;
    }
    let circle = CircleCurve::try_new(center, axis, u_axis, radius).ok()?;
    let range = IncreasingParameterInterval::new([0.0, sweep])?;
    Some((circle, range))
}
