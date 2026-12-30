// SPDX-License-Identifier: Apache-2.0
//! Native record writers for surfaces, curves, and pcurves.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE;
use cadmpeg_asm::nurbs::proc_surface::NO_RECORDED_RANGE;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::blends::BlendRadiusLaw;
use cadmpeg_ir::geometry::helix::{HelixFrame, HelixSurfaceConstruction, HelixSurfaceProfile};
use cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::homogeneous::RANGE_ROUNDING;
use cadmpeg_ir::geometry::nurbs::solved::SplineFormError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::{
    PcurveGeometry, PcurveInlineForm, PcurveNurbs, PcurveNurbsPoles,
};
use cadmpeg_ir::geometry::procedural_curves::{IntersectionAsm, ProceduralCurveDefinition};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::OrthonormalFrame3;
use std::borrow::Cow;
use std::collections::HashSet;

use super::native_bytes::{
    native_enum, native_f64, native_i64, native_ident, native_intcurve_base, native_length_point,
    native_length_prefixed_string, native_optional_f64, native_point, native_ref, native_string,
    native_subident, native_surface_base, native_u16_string, native_vector,
};
use super::pcurve_domains::PcurveDomain;
use crate::writer::primitives::native_bool;
use cadmpeg_asm::nurbs::support_chart::NativeChart;
use cadmpeg_asm::units::LEN_TO_MM;

const UNSET_VARIABLE_BLEND_TANGENT: f64 = 1.0e37;

pub(super) fn native_smbh_header(target: &CadIr) -> Result<Vec<u8>, CodecError> {
    let mut bytes = b"ASM BinaryFile8".to_vec();
    bytes.extend_from_slice(&23100u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&7u64.to_le_bytes());
    bytes.extend_from_slice(&3u64.to_le_bytes());
    native_string(&mut bytes, "Autodesk Neutron")?;
    native_string(&mut bytes, "ASM 231.6.3.65535 OSX")?;
    native_string(&mut bytes, "Thu Jan  1 00:00:00 1970")?;
    native_f64(&mut bytes, 60.0);
    native_f64(
        &mut bytes,
        target.tolerances.linear.get() / DESIGN_LENGTH_TO_MILLIMETRE,
    );
    native_f64(&mut bytes, target.tolerances.angular.get());
    Ok(bytes)
}

pub(super) fn native_nurbs_surface(
    bytes: &mut Vec<u8>,
    surface: &NurbsSurface,
) -> Result<(), CodecError> {
    let poles = surface.pole_grid();
    native_ident(
        bytes,
        if matches!(poles, NurbsPoleGrid::Rational { .. }) {
            "nurbs"
        } else {
            "nubs"
        },
    )?;
    native_i64(bytes, i64::from(surface.u_degree()));
    native_i64(bytes, i64::from(surface.v_degree()));
    native_enum(bytes, if surface.u_periodic() { 2 } else { 0 });
    native_enum(bytes, if surface.v_periodic() { 2 } else { 0 });
    native_enum(bytes, 0);
    native_enum(bytes, 0);
    native_nurbs_knot_counts(bytes, [surface.u_knots(), surface.v_knots()])?;
    native_nurbs_knots(bytes, surface.u_knots())?;
    native_nurbs_knots(bytes, surface.v_knots())?;
    match poles {
        NurbsPoleGrid::Polynomial { rows } => {
            for v in 0..poles.v_count() {
                for row in rows {
                    let point = row[v];
                    native_f64(bytes, point.x / LEN_TO_MM);
                    native_f64(bytes, point.y / LEN_TO_MM);
                    native_f64(bytes, point.z / LEN_TO_MM);
                }
            }
        }
        NurbsPoleGrid::Rational { rows } => {
            for v in 0..poles.v_count() {
                for row in rows {
                    let pole = row[v];
                    native_f64(bytes, pole.point.x / LEN_TO_MM);
                    native_f64(bytes, pole.point.y / LEN_TO_MM);
                    native_f64(bytes, pole.point.z / LEN_TO_MM);
                    native_f64(bytes, pole.weight.get());
                }
            }
        }
    }
    Ok(())
}

/// The carriers of a model by id, with their constructions.
pub(crate) struct Carriers<'a> {
    pub(super) records: TopologyRecords<'a>,
    repeated: HashSet<&'a str>,
}

impl<'a> Carriers<'a> {
    pub(crate) fn new(geometry: &'a Topology) -> Self {
        let mut stated = HashSet::new();
        let surfaces = geometry
            .procedural_surfaces
            .iter()
            .map(|row| row.id.as_str());
        let curves = geometry.procedural_curves.iter().map(|row| row.id.as_str());
        Self {
            records: TopologyRecords::new(geometry),
            repeated: surfaces
                .chain(curves)
                .filter(|id| !stated.insert(*id))
                .collect(),
        }
    }

    fn surface(&self, id: &SurfaceId) -> Result<&'a Surface, CodecError> {
        self.records.surfaces(id.as_str()).ok_or_else(|| {
            CodecError::malformed(format_args!("construction references missing surface {id}"))
        })
    }

    fn curve(&self, id: &CurveId) -> Result<&'a SolvedCurveGeometry, CodecError> {
        let curve = self.records.curves(id.as_str()).ok_or_else(|| {
            CodecError::malformed(format_args!("construction references missing curve {id}"))
        })?;
        curve.geometry.solved().ok_or_else(|| {
            CodecError::NotImplemented("source-less F3D carrier has no solved geometry".into())
        })
    }

    fn unique(&self, carrier: &str, construction: &str) -> Result<(), CodecError> {
        if self.repeated.contains(construction) {
            return Err(CodecError::malformed(format_args!(
                "{carrier} has multiple procedural constructions"
            )));
        }
        Ok(())
    }

    fn surface_construction(
        &self,
        surface: &Surface,
    ) -> Result<Option<&'a ProceduralSurface>, CodecError> {
        let Some(id) = surface.geometry.procedural_construction() else {
            return Ok(None);
        };
        self.unique(surface.id.as_str(), id.as_str())?;
        Ok(self.records.procedural_surfaces(id.as_str()))
    }

    fn curve_construction(&self, curve: &Curve) -> Result<Option<&'a ProceduralCurve>, CodecError> {
        let Some(id) = curve.geometry.procedural_construction() else {
            return Ok(None);
        };
        self.unique(curve.id.as_str(), id.as_str())?;
        Ok(self.records.procedural_curves(id.as_str()))
    }
}

/// Write the procedural construction of `surface`, or `false` where it has none
/// that this record family states.
pub(crate) fn native_procedural_surface(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    surface: &Surface,
) -> Result<bool, CodecError> {
    let Some(procedural) = model.surface_construction(surface)? else {
        return Ok(false);
    };
    let written = match surface.geometry.solved_cache() {
        Some(SolvedSurfaceGeometry::Nurbs(cache)) => {
            native_cached_procedural_surface(bytes, model, procedural, cache)?;
            true
        }
        _ => native_cacheless_procedural_surface(bytes, model, procedural)?,
    };
    if written {
        let bounds = procedural.record_bounds();
        for bound in bounds
            .into_iter()
            .flat_map(cadmpeg_ir::geometry::RecordBounds::get)
        {
            native_optional_f64(bytes, bound);
        }
    }
    Ok(written)
}

/// Write the procedural construction of `curve`, or `false` where it has none
/// that this record family states. `reversed` states that the record is the
/// reverse of the curve.
pub(crate) fn native_procedural_curve(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    curve: &Curve,
    reversed: bool,
) -> Result<bool, CodecError> {
    let Some(procedural) = model.curve_construction(curve)? else {
        return Ok(false);
    };
    if let Some(SolvedCurveGeometry::Nurbs(cache)) = curve.geometry.solved_cache() {
        native_cached_procedural_curve(bytes, model, procedural, cache, reversed)?;
        return Ok(true);
    }
    if procedural.cache_fit_tolerance().is_some() {
        return Err(CodecError::malformed(format_args!(
            "cacheless procedural curve {} carries a cache-fit tolerance",
            procedural.id
        )));
    }
    let Some(helix) = cacheless_curve_form(procedural.definition()) else {
        return Ok(false);
    };
    native_intcurve_base(bytes, reversed)?;
    native_helix_scope(bytes, helix)?;
    Ok(true)
}

/// The one construction that an edge curve states without a solved curve.
pub(super) const fn cacheless_curve_form(
    definition: &ProceduralCurveDefinition,
) -> Option<&cadmpeg_ir::geometry::helix::HelixCurveConstruction> {
    match definition {
        ProceduralCurveDefinition::Helix(helix) => Some(helix),
        _ => None,
    }
}

fn native_spline_scope(bytes: &mut Vec<u8>, name: &str) -> Result<(), CodecError> {
    native_surface_base(bytes, "spline")?;
    bytes.push(0x0f);
    native_ident(bytes, name)
}

fn native_intcurve_scope(
    bytes: &mut Vec<u8>,
    reversed: bool,
    name: &str,
) -> Result<(), CodecError> {
    native_intcurve_base(bytes, reversed)?;
    bytes.push(0x0f);
    native_ident(bytes, name)
}

fn native_surface_cache(
    bytes: &mut Vec<u8>,
    procedural: &ProceduralSurface,
    cache: &NurbsSurface,
) -> Result<(), CodecError> {
    native_nurbs_surface(bytes, cache)?;
    if let Some(tolerance) = procedural.cache_fit_tolerance() {
        native_f64(bytes, tolerance.get() / LEN_TO_MM);
    }
    Ok(())
}

fn native_curve_cache(
    bytes: &mut Vec<u8>,
    procedural: &ProceduralCurve,
    cache: &NurbsCurve,
) -> Result<(), CodecError> {
    native_nurbs_curve(bytes, cache)?;
    if let Some(tolerance) = procedural.cache_fit_tolerance() {
        native_f64(bytes, tolerance.get() / LEN_TO_MM);
    }
    Ok(())
}

fn native_cached_procedural_surface(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    procedural: &ProceduralSurface,
    solved_cache: &NurbsSurface,
) -> Result<(), CodecError> {
    let directrix_interval = match procedural.definition() {
        ProceduralSurfaceDefinition::Extrusion(extrusion) => extrusion
            .parameter_interval()
            .map(IncreasingParameterInterval::endpoints),
        ProceduralSurfaceDefinition::Revolution(revolution) => revolution
            .parameter_interval()
            .map(IncreasingParameterInterval::endpoints),
        _ => None,
    };
    let carrier_interval = procedural
        .directrix_carrier_interval()
        .map(|interval| interval.map(FiniteReal::get));
    if directrix_interval
        .zip(carrier_interval)
        .is_some_and(|(directrix, carrier)| directrix != carrier)
    {
        return Err(CodecError::NotImplemented(
            "F3D swept surface records cannot encode a surface parameter that differs from the directrix parameter"
                .into(),
        ));
    }
    match procedural.definition() {
        ProceduralSurfaceDefinition::Deformable(definition_payload) => {
            use cadmpeg_ir::geometry::deformable_surfaces::DeformableSurfaceData;
            let construction = definition_payload.construction().to_raw();
            let support = model.surface(&construction.support)?;
            if let Some(form) = construction
                .cache
                .as_ref()
                .and_then(cadmpeg_ir::geometry::legacy_cache::CacheContract::form)
            {
                let DeformableSurfaceData::RevisionMode3 {
                    leading_vectors,
                    leading_parameter,
                    leading_flags,
                    trailing_point,
                    trailing_vectors,
                    frame_parameter,
                    frame_flags,
                    parameters,
                    trailing_flags,
                    trailing_parameter,
                    trailing_value,
                } = &construction.data
                else {
                    return Err(CodecError::Malformed(
                        "revision-gated deformable surface requires mode-3 data".into(),
                    ));
                };
                native_spline_scope(bytes, "defm_spl_sur")?;
                native_i64(bytes, form.revision.get());
                native_embedded_surface_with_bounds(
                    bytes,
                    &support.geometry,
                    &form.support_bounds,
                )?;
                native_i64(bytes, 3);
                for vector in leading_vectors {
                    native_vector(bytes, [vector.x, vector.y, vector.z]);
                }
                native_f64(bytes, *leading_parameter);
                for flag in leading_flags {
                    bytes.push(native_bool(*flag));
                }
                native_length_point(
                    bytes,
                    [trailing_point.x, trailing_point.y, trailing_point.z],
                );
                for vector in trailing_vectors {
                    native_vector(bytes, [vector.x, vector.y, vector.z]);
                }
                native_f64(bytes, *frame_parameter);
                for flag in frame_flags {
                    bytes.push(native_bool(*flag));
                }
                for parameter in parameters {
                    native_f64(bytes, *parameter);
                }
                for flag in trailing_flags {
                    bytes.push(native_bool(*flag));
                }
                native_f64(bytes, *trailing_parameter);
                native_i64(bytes, *trailing_value);
                native_revision_surface_tail(
                    bytes,
                    "deformable surface",
                    form,
                    Some(solved_cache),
                )?;
                bytes.push(0x10);
                return Ok(());
            }
            native_spline_scope(bytes, "defm_spl_sur")?;
            native_embedded_surface(bytes, &support.geometry)?;
            let write_frame =
                |bytes: &mut Vec<u8>, frame: &cadmpeg_ir::geometry::deformable_surfaces::DeformableSurfaceFrame| {
                    for vector in frame.leading_vectors {
                        native_vector(bytes, [vector.x, vector.y, vector.z]);
                    }
                    native_f64(bytes, frame.leading_parameter);
                    for flag in frame.leading_flags {
                        bytes.push(native_bool(flag));
                    }
                    for vector in frame.secondary_vectors {
                        native_vector(bytes, [vector.x, vector.y, vector.z]);
                    }
                    native_f64(bytes, frame.secondary_parameter);
                    for flag in frame.secondary_flags {
                        bytes.push(native_bool(flag));
                    }
                    native_length_point(bytes, [frame.point.x, frame.point.y, frame.point.z]);
                    for flag in frame.trailing_flags {
                        bytes.push(native_bool(flag));
                    }
                };
            match &construction.data {
                DeformableSurfaceData::Full {
                    leading_vectors,
                    leading_parameter,
                    leading_flags,
                    selector,
                    surface,
                    native_id,
                    flag,
                    first_parameter,
                    version_value,
                    second_parameter,
                    curve,
                    frames,
                    trailing_value,
                } => {
                    native_i64(bytes, 6);
                    for vector in leading_vectors {
                        native_vector(bytes, [vector.x, vector.y, vector.z]);
                    }
                    native_f64(bytes, *leading_parameter);
                    for flag in leading_flags {
                        bytes.push(native_bool(*flag));
                    }
                    native_i64(bytes, *selector);
                    let secondary = model.surface(surface)?;
                    native_embedded_surface(bytes, &secondary.geometry)?;
                    native_i64(bytes, *native_id);
                    bytes.push(native_bool(*flag));
                    native_f64(bytes, *first_parameter);
                    if let Some(value) = version_value {
                        native_i64(bytes, *value);
                    }
                    native_f64(bytes, *second_parameter);
                    native_carrier_curve(
                        bytes,
                        model,
                        curve,
                        Some([*first_parameter, *second_parameter]),
                    )?;
                    for frame in frames.iter() {
                        for vector in frame.vectors {
                            native_vector(bytes, [vector.x, vector.y, vector.z]);
                        }
                        native_f64(bytes, frame.parameter);
                        for flag in frame.flags {
                            bytes.push(native_bool(flag));
                        }
                    }
                    native_i64(bytes, *trailing_value);
                }
                DeformableSurfaceData::SurfaceCurve {
                    surface,
                    native_id,
                    flag,
                    first_parameter,
                    selector,
                    second_parameter,
                    curve,
                    vectors,
                    frame_parameter,
                    flags,
                    parameter_triples,
                } => {
                    native_i64(bytes, 5);
                    let secondary = model.surface(surface)?;
                    native_embedded_surface(bytes, &secondary.geometry)?;
                    native_i64(bytes, *native_id);
                    bytes.push(native_bool(*flag));
                    native_f64(bytes, *first_parameter);
                    native_i64(bytes, *selector);
                    native_f64(bytes, *second_parameter);
                    native_carrier_curve(
                        bytes,
                        model,
                        curve,
                        Some([*first_parameter, *second_parameter]),
                    )?;
                    for vector in vectors {
                        native_vector(bytes, [vector.x, vector.y, vector.z]);
                    }
                    native_f64(bytes, *frame_parameter);
                    for flag in flags {
                        bytes.push(native_bool(*flag));
                    }
                    native_count(
                        bytes,
                        parameter_triples.len(),
                        "deformable triple count exceeds i64",
                    )?;
                    for triple in parameter_triples {
                        for value in triple {
                            native_f64(bytes, *value);
                        }
                    }
                }
                DeformableSurfaceData::Plain {
                    frame,
                    parameter_triples,
                } => {
                    native_i64(bytes, 1);
                    write_frame(bytes, frame);
                    native_count(
                        bytes,
                        parameter_triples.len(),
                        "deformable triple count exceeds i64",
                    )?;
                    for triple in parameter_triples {
                        for value in triple {
                            native_f64(bytes, *value);
                        }
                    }
                }
                DeformableSurfaceData::Guided {
                    frame,
                    selector,
                    guide_parameter,
                } => {
                    native_i64(bytes, 3);
                    write_frame(bytes, frame);
                    native_i64(bytes, *selector);
                    native_f64(bytes, *guide_parameter);
                }
                DeformableSurfaceData::Minimal { vectors, selector } => {
                    native_i64(bytes, 8);
                    for vector in vectors {
                        native_vector(bytes, [vector.x, vector.y, vector.z]);
                    }
                    native_i64(bytes, *selector);
                }
                DeformableSurfaceData::RevisionMode3 { .. } => {
                    return Err(CodecError::Malformed(
                        "revision mode-3 deformable data requires its revision form".into(),
                    ));
                }
            }
            native_fitted_surface_cache(
                bytes,
                "deformable surface",
                Some(solved_cache),
                procedural.cache_fit_tolerance(),
            )?;
            for values in &construction.discontinuities {
                native_compound_loft_float_array(bytes, values)?;
            }
            bytes.push(native_bool(construction.discontinuity_flag));
            bytes.push(0x10);
        }
        ProceduralSurfaceDefinition::TSpline { construction } => {
            native_spline_scope(bytes, "t_spl_sur")?;
            if let Some(form) = construction
                .revision_form()
                .map(cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm::to_raw)
            {
                native_i64(bytes, form.revision.get());
                native_revision_surface_tail(bytes, "T-spline surface", &form, Some(solved_cache))?;
                for bound in &form.support_bounds {
                    native_optional_f64(bytes, *bound);
                }
                native_enum(bytes, construction.type_code());
            } else {
                native_fitted_surface_cache(
                    bytes,
                    "T-spline surface",
                    Some(solved_cache),
                    procedural.cache_fit_tolerance(),
                )?;
                for values in
                    cadmpeg_ir::scalar::FiniteReal::raw_lanes(construction.discontinuities())
                {
                    native_compound_loft_float_array(bytes, &values)?;
                }
                bytes.push(native_bool(construction.discontinuity_flag()));
                for range in construction.parameter_ranges() {
                    let stored = range.map_or(NO_RECORDED_RANGE, |range| {
                        range.endpoints().map(|bound| bound / LEN_TO_MM)
                    });
                    for value in stored {
                        native_f64(bytes, value);
                    }
                }
                native_i64(bytes, construction.type_code());
            }
            bytes.push(0x0f);
            let inline = construction.subtransform().inline();
            native_ident(bytes, "t_spl_subtrans_object")?;
            native_u16_string(bytes, inline.program.as_str())?;
            if let Some(separator) = inline.separator {
                bytes.push(native_bool(separator));
            }
            native_u16_string(bytes, inline.values.as_str())?;
            bytes.push(0x10);
            native_i64(bytes, construction.trailing_value());
            bytes.push(0x10);
        }
        ProceduralSurfaceDefinition::Exact(definition_payload) => {
            let asm = definition_payload
                .asm()
                .map(cadmpeg_ir::geometry::procedural_surfaces::ExactSpline::to_raw);

            native_spline_scope(bytes, "exact_spl_sur")?;
            match &asm {
                Some(cadmpeg_ir::geometry::procedural_surfaces::ExactSpline::Revision {
                    intervals,
                    extension,
                    form,
                }) => {
                    native_i64(bytes, form.revision.get());
                    native_revision_surface_tail(
                        bytes,
                        "exact spline surface",
                        form,
                        Some(solved_cache),
                    )?;
                    for interval in intervals {
                        for bound in interval {
                            native_optional_f64(bytes, *bound);
                        }
                    }
                    native_enum(bytes, *extension);
                }
                Some(cadmpeg_ir::geometry::procedural_surfaces::ExactSpline::Legacy { .. })
                | None => {
                    native_fitted_surface_cache(
                        bytes,
                        "exact spline surface",
                        Some(solved_cache),
                        procedural.cache_fit_tolerance(),
                    )?;
                    for bound in definition_payload
                        .parameter_ranges()
                        .iter()
                        .flatten()
                        .flatten()
                    {
                        native_f64(bytes, bound.get());
                    }
                    native_i64(
                        bytes,
                        match &asm {
                            Some(
                                cadmpeg_ir::geometry::procedural_surfaces::ExactSpline::Legacy {
                                    extension,
                                    ..
                                },
                            ) => *extension,
                            _ => 0,
                        },
                    );
                }
            }
            bytes.push(0x10);
        }
        ProceduralSurfaceDefinition::Compound(definition_payload) => {
            let components = definition_payload.components();

            native_spline_scope(bytes, "comp_spl_sur")?;
            native_surface_cache(bytes, procedural, solved_cache)?;
            native_count(
                bytes,
                components.len(),
                "compound surface count exceeds i64",
            )?;
            for component in components {
                native_f64(bytes, component.parameter.get());
            }
            for item in components {
                let component = &item.component;
                let component = model.surface(component)?;
                native_embedded_surface(bytes, &component.geometry)?;
            }
            bytes.push(0x10);
        }
        ProceduralSurfaceDefinition::SubSurface(_) => {
            return Err(CodecError::malformed(format_args!(
                "sub-surface {} must use its exact cacheless carrier",
                procedural.id
            )));
        }
        ProceduralSurfaceDefinition::Taper(definition_payload) => {
            let support = definition_payload.support();
            let reference = definition_payload.reference();
            let pcurve = definition_payload.pcurve();
            let parameter = definition_payload.parameter();
            let taper = &definition_payload.taper().to_raw();
            let revision_form = definition_payload
                .revision_form()
                .map(cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm::to_raw);
            {
                let support = model.surface(support)?;
                let reference_range = native_pcurve_knot_domain(pcurve.as_ref())?;
                let subtype = match taper {
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Standard {} => {
                        "taper_spl_sur"
                    }
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Orthogonal {
                        ..
                    } => "ortho_spl_sur",
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Edge {
                        ..
                    } => "edge_tpr_spl_sur",
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Shadow {
                        ..
                    } => "shadow_tpr_spl_sur",
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Ruled {
                        ..
                    } => "ruled_tpr_spl_sur",
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Swept {
                        ..
                    } => "swept_tpr_spl_sur",
                };
                if let Some(form) = &revision_form {
                    if !matches!(
                        taper,
                        cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Orthogonal { .. }
                    ) {
                        return Err(CodecError::Malformed(
                            "revision-gated taper generation requires the orthogonal subtype"
                                .into(),
                        ));
                    }
                    native_spline_scope(bytes, "ortho_spl_sur")?;
                    native_i64(bytes, form.revision.get());
                    native_embedded_surface_with_bounds(
                        bytes,
                        &support.geometry,
                        &form.support_bounds,
                    )?;
                    match model.records.curves(reference.as_str()) {
                        Some(helix) if helix.geometry.solved().is_none() => {
                            native_embedded_cacheless_helix(bytes, model, helix)?;
                        }
                        _ => native_carrier_curve(bytes, model, reference, reference_range)?,
                    }
                    for value in form.reference_endpoints {
                        native_optional_f64(bytes, value);
                    }
                    native_optional_pcurve(bytes, Some(&support.geometry), pcurve.as_ref())?;
                    native_f64(bytes, parameter.get());
                    native_revision_surface_tail(bytes, "taper surface", form, Some(solved_cache))?;
                    if let cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Orthogonal { sense } = taper {
                        bytes.push(native_bool(*sense));
                    }
                    bytes.push(0x10);
                    return Ok(());
                }
                native_spline_scope(bytes, subtype)?;
                native_embedded_surface(bytes, &support.geometry)?;
                native_carrier_curve(bytes, model, reference, reference_range)?;
                native_optional_pcurve(bytes, Some(&support.geometry), pcurve.as_ref())?;
                native_f64(bytes, parameter.get());
                native_surface_cache(bytes, procedural, solved_cache)?;
                let write_draft = |bytes: &mut Vec<u8>, draft: Vector3| {
                    native_vector(bytes, [draft.x, draft.y, draft.z]);
                };
                match taper {
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Standard {} => {}
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Orthogonal {
                        sense,
                    } => {
                        bytes.push(native_bool(*sense));
                    }
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Edge { draft } => {
                        write_draft(bytes, *draft);
                    }
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Shadow {
                        draft,
                        sine,
                        cosine,
                    }
                    | cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Swept {
                        draft,
                        sine,
                        cosine,
                    } => {
                        write_draft(bytes, *draft);
                        native_f64(bytes, *sine);
                        native_f64(bytes, *cosine);
                    }
                    cadmpeg_ir::geometry::procedural_surfaces::TaperSurfaceKind::Ruled {
                        draft,
                        sine,
                        cosine,
                        factor,
                    } => {
                        write_draft(bytes, *draft);
                        native_f64(bytes, *sine);
                        native_f64(bytes, *cosine);
                        native_f64(bytes, *factor);
                    }
                }
                bytes.push(0x10);
            }
        }
        ProceduralSurfaceDefinition::Loft(definition_payload) => {
            let sections = definition_payload
                .sections()
                .each_ref()
                .map(cadmpeg_ir::geometry::lofts::LoftSection::to_raw);
            encode_native_loft(
                bytes,
                model,
                procedural,
                crate::writer::generate::native_geometry::LoftSurfaceRecord {
                    sections: &sections,
                    layout: &definition_payload.layout().to_raw(),
                    solved_cache: Some(solved_cache),
                },
            )?;
        }
        ProceduralSurfaceDefinition::CompoundLoft(definition_payload) => {
            let construction = definition_payload.construction();

            encode_native_compound_loft(
                bytes,
                model,
                procedural,
                &construction.to_raw(),
                solved_cache,
            )?;
        }
        ProceduralSurfaceDefinition::ScaledCompoundLoft(definition_payload) => {
            let construction = definition_payload.construction();

            encode_native_scaled_compound_loft(
                bytes,
                model,
                procedural,
                &construction.to_raw(),
                Some(solved_cache),
            )?;
        }
        ProceduralSurfaceDefinition::Skin(definition_payload) => {
            let construction = definition_payload.construction();

            encode_native_skin_surface(
                bytes,
                model,
                procedural,
                &construction.to_raw(),
                solved_cache,
            )?;
        }
        ProceduralSurfaceDefinition::Law(definition_payload) => {
            let construction = definition_payload.construction();

            encode_native_law_surface(
                bytes,
                model,
                procedural,
                &construction.to_raw(),
                Some(solved_cache),
            )?;
        }
        ProceduralSurfaceDefinition::Net(definition_payload) => {
            let construction = definition_payload.construction();

            encode_native_net_surface(
                bytes,
                model,
                procedural,
                &construction.to_raw(),
                solved_cache,
            )?;
        }
        ProceduralSurfaceDefinition::Sweep(definition_payload) => {
            match (
                definition_payload.profile(),
                definition_payload.spine(),
                definition_payload.native(),
            ) {
                (profile, spine, Some(construction)) => encode_native_sweep_surface(
                    bytes,
                    model,
                    procedural,
                    crate::writer::generate::native_geometry::SweepSurfaceRecord {
                        profile,
                        spine,
                        construction: &construction.to_raw(),
                        solved_cache: Some(solved_cache),
                    },
                )?,
                _ => {
                    return Err(CodecError::NotImplemented(format!(
                        "source-less F3D sweep surface {} lacks its native construction graph",
                        procedural.id
                    )));
                }
            }
        }

        ProceduralSurfaceDefinition::G2Blend(definition_payload) => {
            let construction = definition_payload.construction();

            encode_native_g2_blend(
                bytes,
                model,
                procedural,
                &construction.to_raw(),
                solved_cache,
            )?;
        }
        ProceduralSurfaceDefinition::RevisionCompoundLoft { construction } => {
            encode_native_revision_compound_loft(bytes, model, construction, Some(solved_cache))?;
        }
        ProceduralSurfaceDefinition::RevisionG2Blend { construction } => {
            encode_native_revision_g2_blend(bytes, model, construction, Some(solved_cache))?;
        }
        ProceduralSurfaceDefinition::VariableBlend(definition_payload) => {
            let construction = definition_payload.construction();

            encode_native_variable_blend(bytes, model, &construction.to_raw(), Some(solved_cache))?;
        }
        ProceduralSurfaceDefinition::VertexBlend(..) => {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D vertex blend {} must use its procedural carrier because VBL_SURF has no solved-cache field",
                procedural.id
            )));
        }
        ProceduralSurfaceDefinition::Ruled { first, second, .. } => {
            native_spline_scope(bytes, "rule_sur")?;
            for profile in [first, second] {
                native_curve_part(bytes, model, profile, knot_range(solved_cache.u_knots())?)?;
            }
            native_surface_cache(bytes, procedural, solved_cache)?;
            bytes.push(0x10);
        }
        ProceduralSurfaceDefinition::Sum(definition_payload) => {
            let first = definition_payload.first();
            let second = definition_payload.second();
            let basepoint = definition_payload.basepoint();
            if let Some(form) = &definition_payload
                .revision_form()
                .map(cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm::to_raw)
            {
                native_spline_scope(bytes, "sum_spl_sur")?;
                native_i64(bytes, form.revision.get());
                for (curve, endpoints) in [
                    (first, &form.reference_endpoints),
                    (second, &form.second_endpoints),
                ] {
                    native_bounded_curve(bytes, model, curve, *endpoints, None)?;
                }
                native_length_point(bytes, [basepoint.x, basepoint.y, basepoint.z]);
                native_revision_surface_tail(bytes, "sum surface", form, Some(solved_cache))?;
                bytes.push(0x10);
                return Ok(());
            }
            native_spline_scope(bytes, "sum_spl_sur")?;
            for (curve, knots) in [
                (first, solved_cache.u_knots()),
                (second, solved_cache.v_knots()),
            ] {
                native_curve_part(bytes, model, curve, knot_range(knots)?)?;
            }
            native_length_point(bytes, [basepoint.x, basepoint.y, basepoint.z]);
            native_surface_cache(bytes, procedural, solved_cache)?;
            bytes.push(0x10);
        }
        ProceduralSurfaceDefinition::Revolution(definition_payload) => {
            let directrix = definition_payload.directrix();
            let axis_origin = definition_payload.axis_origin();
            let axis_direction = *definition_payload.axis_direction().as_raw();
            let angular_interval = definition_payload.angular_interval().endpoints();
            let angular_parameter_interval = definition_payload
                .angular_parameter_interval()
                .map(IncreasingParameterInterval::endpoints);
            let parameter_interval = definition_payload.parameter_interval();
            let transposed = definition_payload.transposed();
            let revision_form = definition_payload
                .revision_form()
                .map(cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm::to_raw);
            {
                if angular_parameter_interval
                    .is_some_and(|parameter_interval| parameter_interval != angular_interval)
                {
                    return Err(CodecError::NotImplemented(
                        "F3D rot_spl_sur cannot encode a distinct angular parameter interval"
                            .into(),
                    ));
                }
                if let Some(form) = &revision_form {
                    native_spline_scope(bytes, "rot_spl_sur")?;
                    native_i64(bytes, form.revision.get());
                    native_bounded_curve(bytes, model, directrix, form.reference_endpoints, None)?;
                    native_length_point(bytes, [axis_origin.x, axis_origin.y, axis_origin.z]);
                    native_vector(
                        bytes,
                        [axis_direction.x, axis_direction.y, axis_direction.z],
                    );
                    native_revision_surface_tail(
                        bytes,
                        "revolution surface",
                        form,
                        Some(solved_cache),
                    )?;
                    bytes.push(0x10);
                    return Ok(());
                }
                let parameter_interval = (parameter_interval).ok_or_else(|| {
                    CodecError::NotImplemented(
                        "source-less F3D rot_spl_sur requires a directrix parameter interval"
                            .into(),
                    )
                })?;
                let directrix =
                    native_interval_curve(model.curve(directrix)?, parameter_interval.endpoints())?;
                let parameter_interval = parameter_interval.endpoints();
                let native_parameter_interval = knot_range(directrix.knots())?;
                let native_angular_interval = knot_range(solved_cache.v_knots())?;
                if *transposed
                    || parameter_interval != native_parameter_interval
                    || angular_interval != native_angular_interval
                {
                    return Err(CodecError::NotImplemented(
                    "source-less F3D rot_spl_sur intervals must match its profile and solved cache and cannot be transposed".into(),
                ));
                }
                native_spline_scope(bytes, "rot_spl_sur")?;
                native_nurbs_curve(bytes, &directrix)?;
                native_length_point(bytes, [axis_origin.x, axis_origin.y, axis_origin.z]);
                native_vector(
                    bytes,
                    [axis_direction.x, axis_direction.y, axis_direction.z],
                );
                native_surface_cache(bytes, procedural, solved_cache)?;
                bytes.push(0x10);
            }
        }
        ProceduralSurfaceDefinition::Offset(definition_payload) => {
            let support = definition_payload.support();
            let distance = definition_payload.distance();
            let asm = definition_payload
                .asm()
                .map(cadmpeg_ir::geometry::OffsetAsm::to_raw);
            {
                let support = model.surface(support)?;
                let (u_sense, v_sense, extension_flags) = match &asm {
                    Some(cadmpeg_ir::geometry::OffsetAsm::Revision { form }) => {
                        native_spline_scope(bytes, "off_spl_sur")?;
                        native_i64(bytes, form.revision.get());
                        native_offset_support(
                            bytes,
                            model,
                            support,
                            &form.support_bounds,
                            form.flags[0],
                        )?;
                        native_f64(bytes, distance.get() / LEN_TO_MM);
                        for flag in form.flags {
                            bytes.push(native_bool(flag));
                        }
                        native_revision_surface_tail(
                            bytes,
                            "offset surface",
                            form,
                            Some(solved_cache),
                        )?;
                        bytes.push(0x10);
                        return Ok(());
                    }
                    Some(cadmpeg_ir::geometry::OffsetAsm::Legacy {
                        u_sense,
                        v_sense,
                        flags,
                        ..
                    }) => (*u_sense, *v_sense, legacy_extension_flag_run(*flags)),
                    None => {
                        if matches!(
                            support.geometry.solved(),
                            Some(SolvedSurfaceGeometry::Nurbs(nurbs)) if nurbs.normal_reversed()
                        ) {
                            return Err(CodecError::NotImplemented(
                                "F3D offset surface writing does not encode a support whose normal is reversed"
                                    .into(),
                            ));
                        }
                        if definition_payload.linear_support_extension() == Some(true) {
                            return Err(CodecError::NotImplemented(
                                "F3D offset surface writing does not encode a support that continues in its tangent planes"
                                    .into(),
                            ));
                        }
                        (0, 0, Vec::new())
                    }
                };
                native_spline_scope(
                    bytes,
                    if extension_flags.is_empty() {
                        "offsur"
                    } else {
                        "off_spl_sur"
                    },
                )?;
                native_embedded_surface(bytes, &support.geometry)?;
                native_f64(bytes, distance.get() / LEN_TO_MM);
                native_enum(bytes, u_sense);
                native_enum(bytes, v_sense);
                for flag in extension_flags {
                    bytes.push(native_bool(flag));
                }
                native_surface_cache(bytes, procedural, solved_cache)?;
                bytes.push(0x10);
            }
        }
        ProceduralSurfaceDefinition::Extrusion(definition_payload) => {
            let directrix = definition_payload.directrix();
            let (parameter_interval, native_position) =
                extrusion_bounds(model, definition_payload)?.ok_or_else(|| {
                    CodecError::Malformed(
                        "source-less F3D extrusion lacks its native interval or position".into(),
                    )
                })?;
            let direction = definition_payload.direction();
            let revision_form = definition_payload
                .revision_form()
                .map(cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm::to_raw);
            encode_native_extrusion(
                bytes,
                model,
                procedural,
                crate::writer::generate::native_geometry::ExtrusionSurfaceRecord {
                    directrix,
                    parameter_interval,
                    direction: direction.get(),
                    native_position,
                    revision_form: revision_form.as_ref(),
                    solved_cache: Some(solved_cache),
                },
            )?;
        }
        ProceduralSurfaceDefinition::Blend(definition_payload) => {
            let supports = definition_payload.supports();
            let spine = definition_payload.spine();
            let radius = definition_payload.radius();
            let cross_section = definition_payload.cross_section();
            let native = definition_payload.native();

            if let Some(native) = native {
                encode_complete_native_rolling_ball(
                    bytes,
                    model,
                    &native.to_raw(),
                    Some(solved_cache),
                )?;
            } else {
                encode_native_rolling_ball(
                    bytes,
                    model,
                    procedural,
                    crate::writer::generate::native_geometry::RollingBallSurfaceRecord {
                        supports,
                        spine: spine.as_ref(),
                        radius,
                        cross_section,
                        solved_cache,
                    },
                )?;
            }
        }
        ProceduralSurfaceDefinition::Helix { .. } => {
            return Err(CodecError::malformed(format_args!(
                "source-less F3D helix surface {} must use its cacheless native carrier",
                procedural.id
            )));
        }
        ProceduralSurfaceDefinition::RollingBallJet(_) => {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D procedural surface {} has no lossless native encoding",
                procedural.id
            )));
        }
        ProceduralSurfaceDefinition::LinearSweep { .. } => {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D procedural surface {} has no lossless native encoding",
                procedural.id
            )));
        }
        ProceduralSurfaceDefinition::AxisRevolution { .. } => {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D procedural surface {} has no lossless native encoding",
                procedural.id
            )));
        }
        ProceduralSurfaceDefinition::ParallelOffset(_) => {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D procedural surface {} has no lossless native encoding",
                procedural.id
            )));
        }
        ProceduralSurfaceDefinition::DegenerateTorus { .. } => {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D procedural surface {} has no lossless native encoding",
                procedural.id
            )));
        }
        ProceduralSurfaceDefinition::CurveBounded { .. } => {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D procedural surface {} has no lossless native encoding",
                procedural.id
            )));
        }
        ProceduralSurfaceDefinition::Subset(_) => {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D procedural surface {} has no lossless native encoding",
                procedural.id
            )));
        }
        ProceduralSurfaceDefinition::Replica { .. } => {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D procedural surface {} has no lossless native encoding",
                procedural.id
            )));
        }
        ProceduralSurfaceDefinition::RevisionSkin { .. }
        | ProceduralSurfaceDefinition::Unknown { .. } => {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D procedural surface {} has no lossless native encoding",
                procedural.id
            )));
        }
    }
    Ok(())
}

fn native_bridge_token(
    bytes: &mut Vec<u8>,
    token: &cadmpeg_ir::geometry::lofts::LoftBridgeToken,
) -> Result<(), CodecError> {
    match token {
        cadmpeg_ir::geometry::lofts::LoftBridgeToken::Boolean(value) => {
            bytes.push(native_bool(*value));
        }
        cadmpeg_ir::geometry::lofts::LoftBridgeToken::Integer(value) => native_i64(bytes, *value),
        cadmpeg_ir::geometry::lofts::LoftBridgeToken::Double(value) => native_f64(bytes, *value),
        cadmpeg_ir::geometry::lofts::LoftBridgeToken::Text(value) => native_string(bytes, value)?,
        cadmpeg_ir::geometry::lofts::LoftBridgeToken::Enum(value) => native_enum(bytes, *value),
    }
    Ok(())
}

/// Write what the sides of a G2 blend and the third side of a rolling-ball
/// blend start with.
fn native_blend_side_head(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    label: &str,
    (surface, curve): (&SurfaceId, &CurveId),
    pcurves: &[Option<&PcurveGeometry>],
    direction: [f64; 3],
) -> Result<(), CodecError> {
    native_string(bytes, label)?;
    let surface = &model.surface(surface)?.geometry;
    native_embedded_surface(bytes, surface)?;
    let pcurve = pcurves
        .iter()
        .copied()
        .flatten()
        .find(|pcurve| matches!(pcurve, PcurveGeometry::Nurbs { .. }));
    native_carrier_curve(bytes, model, curve, native_pcurve_knot_domain(pcurve)?)?;
    native_optional_pcurve(bytes, Some(surface), pcurves[0])?;
    native_vector(bytes, direction);
    native_optional_pcurve(bytes, None, pcurves[1])
}

fn native_g2_side(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    side: &cadmpeg_ir::geometry::blends::G2BlendSide,
) -> Result<(), CodecError> {
    native_blend_side_head(
        bytes,
        model,
        &side.label,
        (&side.surface, &side.curve),
        &side.pcurves.each_ref().map(Option::as_ref),
        [side.direction.x, side.direction.y, side.direction.z],
    )
}

fn encode_native_g2_blend(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    procedural: &cadmpeg_ir::geometry::ProceduralSurface,
    construction: &cadmpeg_ir::geometry::blends::G2BlendConstruction,
    solved_cache: &NurbsSurface,
) -> Result<(), CodecError> {
    native_spline_scope(bytes, "g2_blend_spl_sur")?;
    native_g2_side(bytes, model, &construction.first)?;
    native_enum(bytes, construction.singularity);
    match &construction.first_shape {
        cadmpeg_ir::geometry::blends::G2BlendFirstShape::Full { support } => match support {
            None => native_ident(bytes, "nullbs")?,
            Some(support) => {
                let surface = model.surface(&support.surface)?;
                let Some(SolvedSurfaceGeometry::Nurbs(surface)) = surface.geometry.solved() else {
                    return Err(CodecError::NotImplemented(
                        "source-less G2 full branch requires a NURBS exact surface".into(),
                    ));
                };
                native_nurbs_surface(bytes, surface)?;
                native_f64(bytes, support.tolerance.get() / LEN_TO_MM);
            }
        },
        cadmpeg_ir::geometry::blends::G2BlendFirstShape::None {
            coefficients,
            tolerance,
            extension,
            pcurve,
        } => {
            for coefficient in coefficients {
                native_f64(bytes, *coefficient);
            }
            native_f64(bytes, tolerance.get() / LEN_TO_MM);
            if let Some(extension) = extension {
                native_bridge_token(bytes, extension)?;
            }
            native_optional_pcurve(bytes, None, pcurve.as_ref())?;
        }
    }
    native_g2_side(bytes, model, &construction.second)?;
    let second_exact = model.surface(&construction.second_exact_surface)?;
    let Some(SolvedSurfaceGeometry::Nurbs(second_exact)) = second_exact.geometry.solved() else {
        return Err(CodecError::NotImplemented(
            "source-less G2 second exact surface must be NURBS".into(),
        ));
    };
    native_nurbs_surface(bytes, second_exact)?;
    native_carrier_curve(
        bytes,
        model,
        &construction.center_curve,
        Some(construction.center_parameters),
    )?;
    for value in construction.center_parameters {
        native_f64(bytes, value);
    }
    native_i64(bytes, construction.center_flag);
    for range in construction.parameter_ranges {
        native_f64(bytes, range[0]);
        native_f64(bytes, range[1]);
    }
    for value in construction.trailing_parameters {
        native_f64(bytes, value);
    }
    native_surface_cache(bytes, procedural, solved_cache)?;
    for discontinuities in &construction.discontinuities {
        native_count(
            bytes,
            discontinuities.len(),
            "G2 discontinuity count exceeds i64",
        )?;
        for value in discontinuities {
            native_f64(bytes, *value);
        }
    }
    bytes.push(0x10);
    Ok(())
}

fn native_loft_subdata(bytes: &mut Vec<u8>, subdata: &cadmpeg_ir::geometry::lofts::LoftSubdata) {
    native_i64(bytes, subdata.type_code());
    native_i64(bytes, subdata.row_count());
    native_i64(bytes, subdata.column_count());
    subdata.visit_rows(|parameters, columns, extra| {
        for value in parameters {
            native_f64(bytes, *value);
        }
        for column in columns {
            native_f64(bytes, column[0]);
            native_f64(bytes, column[1]);
        }
        if let Some(extra) = extra {
            native_f64(bytes, extra[0]);
            native_f64(bytes, extra[1]);
        }
    });
}

fn native_loft_profile_tail(
    bytes: &mut Vec<u8>,
    data: &cadmpeg_ir::geometry::lofts::ClassicLoftProfileData,
) {
    native_i64(bytes, data.asm_extension);
    native_loft_subdata(bytes, &data.subdata);
    bytes.push(native_bool(data.direction.is_some()));
    if let Some(direction) = data.direction {
        native_vector(bytes, [direction.x, direction.y, direction.z]);
    }
}

fn native_loft_member_tail(
    bytes: &mut Vec<u8>,
    form: &cadmpeg_ir::geometry::lofts::LoftMemberForm,
) {
    let (asm_extension, subdata, direction) = match form {
        cadmpeg_ir::geometry::lofts::LoftMemberForm::Support {
            asm_extension,
            subdata,
            direction,
            ..
        }
        | cadmpeg_ir::geometry::lofts::LoftMemberForm::PcurvePair {
            asm_extension,
            subdata,
            direction,
            ..
        } => (asm_extension, subdata, direction),
    };
    if let Some(asm_extension) = asm_extension {
        native_i64(bytes, *asm_extension);
    }
    native_loft_subdata(bytes, subdata);
    bytes.push(native_bool(direction.is_some()));
    if let Some(direction) = direction {
        native_vector(bytes, [direction.x, direction.y, direction.z]);
    }
}

fn native_loft_member_form(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    member: &cadmpeg_ir::geometry::lofts::LoftProfileMember,
) -> Result<(), CodecError> {
    match &member.form {
        cadmpeg_ir::geometry::lofts::LoftMemberForm::Support {
            surface,
            support_bounds,
            pcurve,
            first_flag,
            ..
        } => {
            let surface = surface.as_ref().map(|id| model.surface(id)).transpose()?;
            match surface {
                Some(surface) if member.profile.endpoints.is_some() => {
                    native_embedded_surface_with_bounds(bytes, &surface.geometry, support_bounds)?;
                }
                Some(surface) => native_embedded_surface(bytes, &surface.geometry)?,
                None => native_ident(bytes, "null_surface")?,
            }
            let chart = surface.map(|surface| &surface.geometry);
            native_optional_pcurve(bytes, chart, pcurve.as_ref())?;
            bytes.push(native_bool(*first_flag));
        }
        cadmpeg_ir::geometry::lofts::LoftMemberForm::PcurvePair {
            pcurve,
            secondary_pcurve,
            ..
        } => {
            native_optional_pcurve(bytes, None, pcurve.as_ref())?;
            native_optional_pcurve(bytes, None, secondary_pcurve.as_ref())?;
        }
    }
    native_loft_member_tail(bytes, &member.form);
    Ok(())
}

fn native_loft_path(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    path: &cadmpeg_ir::geometry::lofts::LoftPath,
    parameter_range: Option<[f64; 2]>,
    loft: &str,
) -> Result<(), CodecError> {
    if let Some(path_curve) = &path.path {
        native_carrier_curve(bytes, model, &path_curve.id, parameter_range)?;
        if let Some(endpoints) = path_curve.endpoints {
            for value in endpoints {
                native_optional_f64(bytes, value);
            }
        }
    } else {
        native_ident(bytes, "null_curve")?;
    }
    native_count(
        bytes,
        path.auxiliaries.len(),
        &format!("{loft} auxiliary count exceeds i64"),
    )?;
    for auxiliary in &path.auxiliaries {
        native_carrier_curve(bytes, model, auxiliary, parameter_range)?;
    }
    native_i64(bytes, path.flag);
    Ok(())
}

fn native_loft_section(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    section: &cadmpeg_ir::geometry::lofts::LoftSection,
    parameter_range: Option<[f64; 2]>,
) -> Result<(), CodecError> {
    native_count(
        bytes,
        section.entries.len(),
        "loft section count exceeds i64",
    )?;
    for entry in &section.entries {
        native_f64(bytes, entry.parameter);
        native_count(bytes, entry.profile.len(), "loft profile count exceeds i64")?;
        for member in &entry.profile {
            native_i64(bytes, member.form.type_code());
            native_carrier_curve(bytes, model, &member.profile.id, parameter_range)?;
            if let Some(endpoints) = member.profile.endpoints {
                for value in endpoints {
                    native_optional_f64(bytes, value);
                }
            }
            native_loft_member_form(bytes, model, member)?;
        }
        native_loft_path(bytes, model, &entry.path, parameter_range, "loft")?;
    }
    Ok(())
}

/// Write curve `id` as a spline for a record that states `range` beside it: a
/// spline whole, any other curve over the range, a full turn where the record
/// states none.
fn native_carrier_curve(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    id: &CurveId,
    range: Option<[f64; 2]>,
) -> Result<(), CodecError> {
    let geometry = model.curve(id)?;
    let range = match (geometry, range) {
        (SolvedCurveGeometry::Nurbs(curve), _) => return native_nurbs_curve(bytes, curve),
        (_, Some(range)) => range,
        (SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_), None) => geometry
            .closed_traversal_range()
            .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
            .ok_or_else(|| {
                CodecError::NotImplemented(
                    "source-less F3D spline field lacks a finite curve domain".into(),
                )
            })?,
        _ => {
            return Err(CodecError::NotImplemented(
                "source-less F3D spline field lacks a finite curve domain".into(),
            ))
        }
    };
    native_nurbs_curve(bytes, &native_interval_curve(geometry, range)?)
}

/// Write curve `id` with the optional ends of its range after it.
fn native_bounded_curve(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    id: &CurveId,
    ends: [Option<f64>; 2],
    unbounded: Option<[f64; 2]>,
) -> Result<(), CodecError> {
    native_carrier_curve(bytes, model, id, both(ends).or(unbounded))?;
    for end in ends {
        native_optional_f64(bytes, end);
    }
    Ok(())
}

fn both([first, last]: [Option<f64>; 2]) -> Option<[f64; 2]> {
    Some([first?, last?])
}

/// Write the part of curve `id` over `range`, for a record that has no field
/// for the range.
fn native_curve_part(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    id: &CurveId,
    range: [f64; 2],
) -> Result<(), CodecError> {
    native_nurbs_curve(bytes, &native_interval_curve(model.curve(id)?, range)?)
}

fn native_compound_loft_scale(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    scale: &cadmpeg_ir::geometry::lofts::CompoundLoftScale,
) -> Result<(), CodecError> {
    native_count(
        bytes,
        scale.members.len(),
        "compound-loft member count exceeds i64",
    )?;
    for member in &scale.members {
        native_i64(bytes, member.type_code);
        native_carrier_curve(
            bytes,
            model,
            &member.curve,
            native_pcurve_knot_domain(member.data.pcurve.as_ref())?,
        )?;
        let surface_id = &member.data.surface;
        let surface = model.surface(surface_id)?;
        native_embedded_surface(bytes, &surface.geometry)?;
        native_optional_pcurve(bytes, Some(&surface.geometry), member.data.pcurve.as_ref())?;
        bytes.push(native_bool(member.data.first_flag));
        native_loft_profile_tail(bytes, &member.data);
    }
    native_carrier_curve(bytes, model, &scale.path, None)?;
    native_count(
        bytes,
        scale.auxiliaries.len(),
        "compound-loft auxiliary count exceeds i64",
    )?;
    for auxiliary in &scale.auxiliaries {
        native_carrier_curve(bytes, model, auxiliary, None)?;
    }
    for value in scale.tail {
        native_i64(bytes, value);
    }
    Ok(())
}

fn encode_native_compound_loft(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    procedural: &cadmpeg_ir::geometry::ProceduralSurface,
    construction: &cadmpeg_ir::geometry::lofts::CompoundLoftConstruction,
    solved_cache: &NurbsSurface,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::lofts::{CompoundLoftDirection, CompoundLoftTail};

    native_spline_scope(bytes, "cl_loft_spl_sur")?;
    native_fitted_surface_cache(
        bytes,
        "compound-loft surface",
        Some(solved_cache),
        procedural.cache_fit_tolerance(),
    )?;
    for scale in construction.scales.as_slice() {
        native_compound_loft_scale(bytes, model, scale)?;
    }
    for flag in construction.flags {
        bytes.push(native_bool(flag));
    }
    match &construction.tail {
        CompoundLoftTail::Six {
            flags,
            scale,
            selector,
            direction,
            parameter_range,
            curve,
        } => {
            native_i64(bytes, 6);
            for flag in flags {
                bytes.push(native_bool(*flag));
            }
            native_compound_loft_scale(bytes, model, scale)?;
            native_i64(bytes, *selector);
            native_vector(bytes, [direction.x, direction.y, direction.z]);
            for value in parameter_range {
                native_f64(bytes, *value);
            }
            native_carrier_curve(bytes, model, curve, Some(*parameter_range))?;
        }
        CompoundLoftTail::Seven {
            first_flag,
            first_scale,
            second_flag,
            second_scale,
            selector,
            direction,
            trailing_flags,
        } => {
            native_i64(bytes, 7);
            bytes.push(native_bool(*first_flag));
            if let Some(scale) = first_scale.as_deref() {
                native_compound_loft_scale(bytes, model, scale)?;
            }
            bytes.push(native_bool(*second_flag));
            native_compound_loft_scale(bytes, model, second_scale)?;
            native_i64(bytes, *selector);
            native_vector(bytes, [direction.x, direction.y, direction.z]);
            for flag in trailing_flags {
                bytes.push(native_bool(*flag));
            }
        }
        CompoundLoftTail::Zero {
            flags,
            direction,
            trailing_flags,
        } => {
            native_i64(bytes, 0);
            for flag in flags {
                bytes.push(native_bool(*flag));
            }
            native_i64(bytes, direction.selector());
            match direction {
                CompoundLoftDirection::Vector { value } => {
                    native_vector(bytes, [value.x, value.y, value.z]);
                }
                CompoundLoftDirection::Curve { curve, .. } => {
                    native_carrier_curve(bytes, model, curve, None)?;
                }
            }
            for flag in trailing_flags {
                bytes.push(native_bool(*flag));
            }
        }
    }
    bytes.push(0x10);
    Ok(())
}

fn native_compound_loft_float_array(bytes: &mut Vec<u8>, values: &[f64]) -> Result<(), CodecError> {
    native_counted_f64s(
        bytes,
        values.iter().copied(),
        "compound-loft float-array count exceeds i64",
    )
}

/// A count field. `overflow` refuses a count that the field cannot hold.
fn native_count(bytes: &mut Vec<u8>, count: usize, overflow: &str) -> Result<(), CodecError> {
    native_i64(
        bytes,
        i64::try_from(count).map_err(|_| CodecError::NotImplemented(overflow.into()))?,
    );
    Ok(())
}

fn native_counted_f64s(
    bytes: &mut Vec<u8>,
    values: impl ExactSizeIterator<Item = f64>,
    overflow: &str,
) -> Result<(), CodecError> {
    native_count(bytes, values.len(), overflow)?;
    for value in values {
        native_f64(bytes, value);
    }
    Ok(())
}

fn encode_native_scaled_compound_loft(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    procedural: &cadmpeg_ir::geometry::ProceduralSurface,
    construction: &cadmpeg_ir::geometry::lofts::ScaledCompoundLoftConstruction,
    solved_cache: Option<&NurbsSurface>,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::lofts::{
        CompoundLoftDirection, ScaledCompoundLoftBranch, ScaledCompoundLoftShape,
    };

    native_spline_scope(bytes, "scaled_cloft_spl_sur")?;
    native_enum(bytes, construction.singularity);
    match &construction.shape {
        ScaledCompoundLoftShape::Full {} => {
            native_fitted_surface_cache(
                bytes,
                "scaled compound-loft full shape",
                solved_cache,
                procedural.cache_fit_tolerance(),
            )?;
        }
        ScaledCompoundLoftShape::None {
            parameter_ranges,
            parameters,
        } => {
            if procedural.cache_fit_tolerance().is_some() {
                return Err(CodecError::Malformed(
                    "scaled compound-loft none shape cannot carry a cache-fit tolerance".into(),
                ));
            }
            for range in parameter_ranges {
                for value in range {
                    native_f64(bytes, *value);
                }
            }
            for values in parameters {
                native_compound_loft_float_array(bytes, values)?;
            }
        }
    }
    for values in &construction.discontinuities {
        native_compound_loft_float_array(bytes, values)?;
    }
    bytes.push(native_bool(construction.discontinuity_flag));
    for scale in construction.scales.as_slice() {
        native_compound_loft_scale(bytes, model, scale)?;
    }
    for flag in construction.flags {
        bytes.push(native_bool(flag));
    }
    native_i64(bytes, construction.selector);
    match &construction.branch {
        ScaledCompoundLoftBranch::ExtendedVector {
            first_scale,
            second_scale,
            selector,
            direction,
        } => {
            bytes.push(native_bool(true));
            if let Some(scale) = first_scale.as_deref() {
                native_compound_loft_scale(bytes, model, scale)?;
            }
            bytes.push(native_bool(true));
            native_compound_loft_scale(bytes, model, second_scale)?;
            native_i64(bytes, *selector);
            native_vector(bytes, [direction.x, direction.y, direction.z]);
        }
        ScaledCompoundLoftBranch::ExtendedCurve {
            scale,
            flag,
            singularity,
            curve,
        } => {
            bytes.push(native_bool(true));
            if let Some(scale) = scale.as_deref() {
                native_compound_loft_scale(bytes, model, scale)?;
            }
            bytes.push(native_bool(false));
            bytes.push(native_bool(*flag));
            native_enum(bytes, *singularity);
            native_carrier_curve(bytes, model, curve, None)?;
        }
        ScaledCompoundLoftBranch::Direct { flag, direction } => {
            bytes.push(native_bool(false));
            bytes.push(native_bool(*flag));
            native_i64(bytes, direction.selector());
            match direction {
                CompoundLoftDirection::Vector { value } => {
                    native_vector(bytes, [value.x, value.y, value.z]);
                }
                CompoundLoftDirection::Curve { curve, .. } => {
                    native_carrier_curve(bytes, model, curve, None)?;
                }
            }
        }
    }
    for flag in construction.trailing_flags {
        bytes.push(native_bool(flag));
    }
    native_i64(bytes, construction.tail_kind);
    for direction in construction.tail_directions {
        native_vector(bytes, [direction.x, direction.y, direction.z]);
    }
    native_enum(bytes, construction.tail_singularity);
    native_carrier_curve(bytes, model, &construction.tail_curve, None)?;
    bytes.push(0x10);
    Ok(())
}

fn native_cacheless_procedural_surface(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    procedural: &ProceduralSurface,
) -> Result<bool, CodecError> {
    if let ProceduralSurfaceDefinition::Extrusion(definition_payload) = procedural.definition() {
        let directrix = definition_payload.directrix();
        let Some((parameter_interval, native_position)) =
            extrusion_bounds(model, definition_payload)?
        else {
            return Ok(false);
        };
        let direction = definition_payload.direction();
        let revision_form = definition_payload
            .revision_form()
            .map(cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm::to_raw);
        encode_native_extrusion(
            bytes,
            model,
            procedural,
            crate::writer::generate::native_geometry::ExtrusionSurfaceRecord {
                directrix,
                parameter_interval,
                direction: direction.get(),
                native_position,
                revision_form: revision_form.as_ref(),
                solved_cache: None,
            },
        )?;
        return Ok(true);
    }
    if let ProceduralSurfaceDefinition::Helix { construction } = procedural.definition() {
        native_surface_base(bytes, "spline")?;
        native_helix_surface_subtype(bytes, construction)?;
        return Ok(true);
    }
    if let ProceduralSurfaceDefinition::Ruled { first, second, .. } = procedural.definition() {
        if procedural.cache_fit_tolerance().is_some() {
            return Err(CodecError::Malformed(
                "cacheless ruled surface cannot carry a cache-fit tolerance".into(),
            ));
        }
        native_spline_scope(bytes, "rule_sur")?;
        native_carrier_curve(bytes, model, first, None)?;
        native_carrier_curve(bytes, model, second, None)?;
        bytes.push(0x10);
        return Ok(true);
    }
    if let ProceduralSurfaceDefinition::Sum(definition_payload) = procedural.definition() {
        if definition_payload.revision_form().is_none() {
            if procedural.cache_fit_tolerance().is_some() {
                return Err(CodecError::Malformed(
                    "cacheless sum surface cannot carry a cache-fit tolerance".into(),
                ));
            }
            let basepoint = definition_payload.basepoint();
            native_spline_scope(bytes, "sum_spl_sur")?;
            native_carrier_curve(bytes, model, definition_payload.first(), None)?;
            native_carrier_curve(bytes, model, definition_payload.second(), None)?;
            native_length_point(bytes, [basepoint.x, basepoint.y, basepoint.z]);
            bytes.push(0x10);
            return Ok(true);
        }
    }
    if let ProceduralSurfaceDefinition::ScaledCompoundLoft(definition_payload) =
        procedural.definition()
    {
        let construction = definition_payload.construction();

        if matches!(
            construction.shape,
            cadmpeg_ir::geometry::lofts::ScaledCompoundLoftShape::None { .. }
        ) {
            encode_native_scaled_compound_loft(
                bytes,
                model,
                procedural,
                &construction.to_raw(),
                None,
            )?;
            return Ok(true);
        }
    }
    if let ProceduralSurfaceDefinition::Law(definition_payload) = procedural.definition() {
        let construction = definition_payload.construction();

        if !matches!(
            construction.tail,
            cadmpeg_ir::geometry::laws::LawSurfaceTail::Full { .. }
        ) {
            encode_native_law_surface(bytes, model, procedural, &construction.to_raw(), None)?;
            return Ok(true);
        }
    }
    if let ProceduralSurfaceDefinition::SubSurface(definition_payload) = procedural.definition() {
        let support = definition_payload.support();
        let parameter_ranges = definition_payload.parameter_ranges();
        let support = model.surface(support)?;
        native_spline_scope(bytes, "sub_spl_sur")?;
        for value in parameter_ranges.into_iter().flatten() {
            native_f64(bytes, value);
        }
        native_embedded_surface(bytes, &support.geometry)?;
        bytes.push(0x10);
        return Ok(true);
    }
    if let ProceduralSurfaceDefinition::VertexBlend(definition_payload) = procedural.definition() {
        let construction = definition_payload.construction();

        encode_native_vertex_blend(bytes, model, &construction.to_raw())?;
        return Ok(true);
    }
    if let ProceduralSurfaceDefinition::Sweep(definition_payload) = procedural.definition() {
        if let (profile, spine, Some(construction)) = (
            definition_payload.profile(),
            definition_payload.spine(),
            definition_payload.native(),
        ) {
            if construction
                .cache
                .as_ref()
                .and_then(cadmpeg_ir::geometry::legacy_cache::CacheContract::form)
                .is_some_and(|form| form.cache.parameterization().is_some())
            {
                encode_native_sweep_surface(
                    bytes,
                    model,
                    procedural,
                    crate::writer::generate::native_geometry::SweepSurfaceRecord {
                        profile,
                        spine,
                        construction: &construction.to_raw(),
                        solved_cache: None,
                    },
                )?;
                return Ok(true);
            }
        }
    }
    if let ProceduralSurfaceDefinition::Blend(definition_payload) = procedural.definition() {
        if let (Some(construction),) = (definition_payload.native(),) {
            if construction.cache.parameterization().is_some() {
                encode_complete_native_rolling_ball(bytes, model, &construction.to_raw(), None)?;
                return Ok(true);
            }
        }
    }
    if let ProceduralSurfaceDefinition::VariableBlend(definition_payload) = procedural.definition()
    {
        let construction = definition_payload.construction();

        if construction.cache.parameterization().is_some() {
            encode_native_variable_blend(bytes, model, &construction.to_raw(), None)?;
            return Ok(true);
        }
    }
    if let ProceduralSurfaceDefinition::Loft(definition_payload) = procedural.definition() {
        if let Some(form) = definition_payload.revision_form() {
            if form.cache.parameterization().is_some() {
                encode_native_loft(
                    bytes,
                    model,
                    procedural,
                    crate::writer::generate::native_geometry::LoftSurfaceRecord {
                        sections: &definition_payload
                            .sections()
                            .each_ref()
                            .map(cadmpeg_ir::geometry::lofts::LoftSection::to_raw),
                        layout: &definition_payload.layout().to_raw(),
                        solved_cache: None,
                    },
                )?;
                return Ok(true);
            }
        }
    }
    if let ProceduralSurfaceDefinition::RevisionCompoundLoft { construction } =
        procedural.definition()
    {
        if construction.cache().parameterization().is_some() {
            encode_native_revision_compound_loft(bytes, model, construction, None)?;
            return Ok(true);
        }
    }
    if let ProceduralSurfaceDefinition::RevisionG2Blend { construction } = procedural.definition() {
        if construction.cache().parameterization().is_some() {
            encode_native_revision_g2_blend(bytes, model, construction, None)?;
            return Ok(true);
        }
    }
    Ok(false)
}

const NULL_LAW_TOKEN: &str = "null_law";

fn native_law_expression(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    expression: &cadmpeg_ir::geometry::laws::LawExpression,
    depth: usize,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::laws::LawExpression;
    if depth > 64 {
        return Err(CodecError::Malformed(
            "native law expression exceeds 64 recursive levels".into(),
        ));
    }
    match expression {
        LawExpression::Null {} => native_string(bytes, NULL_LAW_TOKEN)?,
        LawExpression::Text { value } => {
            return Err(CodecError::NotImplemented(format!(
                "law expression text {value:?} has no recursive native law spelling"
            )));
        }
        LawExpression::Integer { value } => native_i64(bytes, *value),
        LawExpression::Double { value } => native_f64(bytes, *value),
        LawExpression::Point { value } => {
            native_length_point(bytes, [value.x, value.y, value.z]);
        }
        LawExpression::Vector { value } => {
            native_vector(bytes, [value.x, value.y, value.z]);
        }
        LawExpression::Transform { scalars, enums } => {
            native_string(bytes, "TRANS")?;
            for scalar in scalars {
                native_f64(bytes, *scalar);
            }
            for value in enums {
                native_enum(bytes, *value);
            }
        }
        LawExpression::TransformVec {
            vectors,
            scale,
            flags,
        } => {
            native_string(bytes, "TRANS")?;
            for vector in vectors {
                native_vector(bytes, [vector.x, vector.y, vector.z]);
            }
            native_f64(bytes, *scale);
            for flag in flags {
                bytes.push(native_bool(*flag));
            }
        }
        LawExpression::Edge { curve, parameters } => {
            native_string(bytes, "EDGE")?;
            native_carrier_curve(bytes, model, &curve.id, Some(*parameters))?;
            if let Some(endpoints) = &curve.endpoints {
                for value in endpoints {
                    native_optional_f64(bytes, *value);
                }
            }
            for parameter in parameters {
                native_f64(bytes, *parameter);
            }
        }
        LawExpression::Spline {
            native_id,
            knots,
            controls,
            point,
        } => {
            native_string(bytes, "SPLINE_LAW")?;
            native_i64(bytes, *native_id);
            native_compound_loft_float_array(bytes, knots)?;
            native_compound_loft_float_array(bytes, controls)?;
            native_length_point(bytes, [point.x, point.y, point.z]);
        }
        LawExpression::Algebraic { operator, operands } => {
            let arity = match operator.as_str() {
                "COS" | "SIN" | "TAN" | "COT" | "SEC" | "CSC" | "COSH" | "SINH" | "TANH"
                | "COTH" | "SECH" | "CSCH" | "ARCCOS" | "ARCSIN" | "ARCTAN" | "ARCOT"
                | "ARCSEC" | "ARCCSC" | "ARCCOSH" | "ARCSINH" | "ARCTANH" | "ARCOTH"
                | "ARCSECH" | "ARCCSCH" | "ABS" | "EXP" | "LN" | "LOG" | "SIGN" | "SIZE"
                | "SET" | "SQRT" | "NORM" | "NOT" => 1,
                "CROSS" | "DOT" | "DCUR" | "O" | "ROTATE" | "TERM" => 2,
                "VEC" | "DSURF" => 3,
                "MIN" | "MAX" | "STEP" => {
                    return Err(CodecError::NotImplemented(format!(
                        "source-less F3D law operator {operator} has unresolved variable arity"
                    )));
                }
                _ => {
                    return Err(CodecError::NotImplemented(format!(
                        "source-less F3D law operator {operator} has no defined byte grammar"
                    )));
                }
            };
            if operands.len() != arity {
                return Err(CodecError::malformed(format_args!(
                    "F3D law operator {operator} requires {arity} operands, got {}",
                    operands.len()
                )));
            }
            native_string(bytes, operator)?;
            for operand in operands {
                let next_depth = depth.checked_add(1_usize).ok_or_else(|| {
                    CodecError::Malformed("native law expression depth overflows usize".into())
                })?;
                native_law_expression(bytes, model, operand, next_depth)?;
            }
        }
    }
    Ok(())
}

#[derive(Debug)]
enum SweepLawSlot {
    LegacyFirst,
    RevisionFirst,
    Second,
}

fn native_sweep_law(
    bytes: &mut Vec<u8>,
    expression: &cadmpeg_ir::geometry::laws::LawExpression,
    slot: SweepLawSlot,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::laws::LawExpression;
    use SweepLawSlot::{LegacyFirst, RevisionFirst, Second};

    match (slot, expression) {
        (_, LawExpression::Text { value }) => native_string(bytes, value.as_str())?,
        (Second, LawExpression::Integer { value }) => native_i64(bytes, *value),
        (LegacyFirst | Second, LawExpression::Double { value }) => native_f64(bytes, *value),
        (LegacyFirst | Second, LawExpression::Point { value }) => {
            native_length_point(bytes, [value.x, value.y, value.z]);
        }
        (LegacyFirst | Second, LawExpression::Vector { value }) => {
            native_vector(bytes, [value.x, value.y, value.z]);
        }
        (RevisionFirst, _) => {
            return Err(CodecError::NotImplemented(
                "revision sweep first law requires a text expression".into(),
            ));
        }
        (slot, _) => {
            return Err(CodecError::NotImplemented(format!(
                "sweep {slot:?} law has no native spelling for this expression variant"
            )));
        }
    }
    Ok(())
}

fn native_law_formula(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    formula: &cadmpeg_ir::geometry::laws::LawFormula,
) -> Result<(), CodecError> {
    let (name, variables) = match formula {
        cadmpeg_ir::geometry::laws::LawFormula::Null {} => {
            native_length_prefixed_string(bytes, NULL_LAW_TOKEN)?;
            return Ok(());
        }
        cadmpeg_ir::geometry::laws::LawFormula::Named { name, variables } => (name, variables),
    };
    if name.as_str() == NULL_LAW_TOKEN {
        return Err(CodecError::InvalidInput(format!(
            "law formula named {NULL_LAW_TOKEN} reads back as the native null law; \
             the null law is stated by the variant, not by a name"
        )));
    }
    native_length_prefixed_string(bytes, name.as_str())?;
    native_count(bytes, variables.len(), "law variable count exceeds i64")?;
    for variable in variables {
        native_law_expression(bytes, model, variable, 0)?;
    }
    Ok(())
}

fn encode_native_law_surface(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    procedural: &cadmpeg_ir::geometry::ProceduralSurface,
    construction: &cadmpeg_ir::geometry::laws::LawSurfaceConstruction,
    solved_cache: Option<&NurbsSurface>,
) -> Result<(), CodecError> {
    native_spline_scope(bytes, "law_spl_sur")?;
    if let Some(parameter_ranges) = construction.parameter_ranges {
        for range in parameter_ranges {
            for parameter in range {
                native_f64(bytes, parameter);
            }
        }
    }
    native_law_formula(bytes, model, &construction.primary)?;
    native_count(
        bytes,
        construction.additional.len(),
        "law surface formula count exceeds i64",
    )?;
    for formula in &construction.additional {
        native_law_formula(bytes, model, formula)?;
    }
    match &construction.tail {
        cadmpeg_ir::geometry::laws::LawSurfaceTail::Full { .. } => {
            if construction.parameter_ranges.is_none() {
                native_enum(bytes, 0);
            }
            native_fitted_surface_cache(
                bytes,
                "full law surface",
                solved_cache,
                procedural.cache_fit_tolerance(),
            )?;
        }
        cadmpeg_ir::geometry::laws::LawSurfaceTail::Summary {
            parameters,
            fit_tolerance,
            closures,
            singularities,
        } => {
            native_enum(bytes, 1);
            for values in parameters {
                native_compound_loft_float_array(bytes, values)?;
            }
            native_f64(bytes, fit_tolerance.get() / LEN_TO_MM);
            for value in closures.iter().chain(singularities) {
                native_enum(bytes, *value);
            }
        }
        cadmpeg_ir::geometry::laws::LawSurfaceTail::None {
            parameter_ranges,
            closures,
            singularities,
        } => {
            native_enum(bytes, 2);
            for value in parameter_ranges.iter().flatten() {
                native_f64(bytes, *value);
            }
            for value in closures.iter().chain(singularities) {
                native_enum(bytes, *value);
            }
        }
        cadmpeg_ir::geometry::laws::LawSurfaceTail::Historical {} => native_enum(bytes, 3),
        cadmpeg_ir::geometry::laws::LawSurfaceTail::Optimal {} => native_enum(bytes, 4),
    }
    for values in &construction.discontinuities {
        native_compound_loft_float_array(bytes, values)?;
    }
    bytes.push(0x10);
    Ok(())
}

fn native_skin_profile_data(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    data: &cadmpeg_ir::geometry::lofts::ClassicLoftProfileData,
) -> Result<(), CodecError> {
    let surface_id = &data.surface;
    let surface = model.surface(surface_id)?;
    native_embedded_surface(bytes, &surface.geometry)?;
    native_optional_pcurve(bytes, Some(&surface.geometry), data.pcurve.as_ref())?;
    bytes.push(native_bool(data.first_flag));
    native_loft_profile_tail(bytes, data);
    Ok(())
}

fn encode_native_skin_surface(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    procedural: &cadmpeg_ir::geometry::ProceduralSurface,
    construction: &cadmpeg_ir::geometry::skin_surfaces::SkinSurfaceConstruction,
    solved_cache: &NurbsSurface,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::skin_surfaces::SkinSurfaceLayout;
    native_spline_scope(bytes, "skin_spl_sur")?;
    native_enum(bytes, construction.surface_boolean);
    native_enum(bytes, construction.surface_normal);
    native_enum(bytes, construction.surface_direction);
    native_i64(bytes, construction.count);
    native_f64(bytes, construction.parameter);
    native_i64(bytes, construction.layout.inner_count()?);
    match &construction.layout {
        SkinSurfaceLayout::Profiles {
            profiles,
            path,
            tail,
        } => {
            for profile in profiles {
                native_i64(bytes, profile.type_code);
                native_carrier_curve(
                    bytes,
                    model,
                    &profile.curve,
                    native_pcurve_knot_domain(profile.data.pcurve.as_ref())?,
                )?;
                native_skin_profile_data(bytes, model, &profile.data)?;
            }
            native_carrier_curve(bytes, model, path, None)?;
            for value in tail {
                native_i64(bytes, *value);
            }
        }
        SkinSurfaceLayout::Compact {
            curve,
            subdata,
            first_tail,
            secondary_curve,
            second_tail,
            ..
        } => {
            native_carrier_curve(bytes, model, curve, None)?;
            native_loft_subdata(bytes, subdata);
            native_i64(bytes, *first_tail);
            native_carrier_curve(bytes, model, secondary_curve, None)?;
            native_i64(bytes, *second_tail);
        }
    }
    native_vector(
        bytes,
        [
            construction.direction.x,
            construction.direction.y,
            construction.direction.z,
        ],
    );
    native_f64(bytes, construction.trailing_parameter);
    native_law_formula(bytes, model, &construction.formula)?;
    native_carrier_curve(bytes, model, &construction.parameter_curve, None)?;
    native_fitted_surface_cache(
        bytes,
        "skin surface",
        Some(solved_cache),
        procedural.cache_fit_tolerance(),
    )?;
    for values in &construction.discontinuities {
        native_compound_loft_float_array(bytes, values)?;
    }
    bytes.push(native_bool(construction.discontinuity_flag));
    bytes.push(0x10);
    Ok(())
}

fn encode_native_net_surface(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    procedural: &cadmpeg_ir::geometry::ProceduralSurface,
    construction: &cadmpeg_ir::geometry::skin_surfaces::NetSurfaceConstruction,
    solved_cache: &NurbsSurface,
) -> Result<(), CodecError> {
    native_spline_scope(bytes, "net_spl_sur")?;
    for section in construction.sections.iter() {
        native_loft_section(bytes, model, section, None)?;
    }
    for parameter in construction.frame_parameters {
        native_f64(bytes, parameter);
    }
    native_i64(bytes, construction.flag);
    for direction in construction.directions {
        native_vector(bytes, [direction.x, direction.y, direction.z]);
    }
    for formula in construction.formulas.iter() {
        native_law_formula(bytes, model, formula)?;
    }
    native_fitted_surface_cache(
        bytes,
        "net surface",
        Some(solved_cache),
        procedural.cache_fit_tolerance(),
    )?;
    for values in &construction.discontinuities {
        native_compound_loft_float_array(bytes, values)?;
    }
    bytes.push(native_bool(construction.discontinuity_flag));
    bytes.push(0x10);
    Ok(())
}

#[derive(Clone, Copy)]
struct SweepSurfaceRecord<'a> {
    profile: &'a cadmpeg_ir::ids::CurveId,
    spine: &'a cadmpeg_ir::ids::CurveId,
    construction: &'a cadmpeg_ir::geometry::sweep_surfaces::SweepSurfaceConstruction,
    solved_cache: Option<&'a NurbsSurface>,
}

fn native_sweep_curve(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    curve: &CurveId,
    range: [f64; 2],
    unit: f64,
    endpoints: Option<[Option<f64>; 2]>,
) -> Result<(), CodecError> {
    native_carrier_curve(bytes, model, curve, Some(range))?;
    let range = range.map(|value| value / unit);
    if let Some(endpoints) = endpoints {
        for value in endpoints.into_iter().chain(range.map(Some)) {
            native_optional_f64(bytes, value);
        }
    } else {
        for value in range {
            native_f64(bytes, value);
        }
    }
    Ok(())
}

fn native_sweep_frame(
    bytes: &mut Vec<u8>,
    profile_frame: Option<&(Point3, Vector3)>,
    origin: &Point3,
    directions: &[Vector3; 3],
) {
    bytes.push(native_bool(profile_frame.is_some()));
    if let Some((point, direction)) = profile_frame {
        native_length_point(bytes, [point.x, point.y, point.z]);
        native_vector(bytes, [direction.x, direction.y, direction.z]);
    }
    native_length_point(bytes, [origin.x, origin.y, origin.z]);
    for direction in directions {
        native_vector(bytes, [direction.x, direction.y, direction.z]);
    }
}

fn encode_native_sweep_surface(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    procedural: &cadmpeg_ir::geometry::ProceduralSurface,
    input: SweepSurfaceRecord<'_>,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::sweep_surfaces::SweepSurfaceLayout;
    let SweepSurfaceRecord {
        profile,
        spine,
        construction,
        solved_cache,
    } = input;
    let form = construction
        .cache
        .as_ref()
        .and_then(cadmpeg_ir::geometry::legacy_cache::CacheContract::form);
    let profile_endpoints = form.map(|form| form.profile_endpoints);
    let path_endpoints = form.map(|form| form.path_endpoints);
    native_surface_base(bytes, "spline")?;
    bytes.push(0x0f);
    if let Some(form) = form {
        if !matches!(
            construction.layout,
            SweepSurfaceLayout::LawDriven { .. } | SweepSurfaceLayout::ExplicitFormula { .. }
        ) {
            return Err(CodecError::Malformed(
                "revision-gated sweep generation requires the explicit formula layout".into(),
            ));
        }
        native_ident(bytes, "sweep_sur")?;
        native_i64(bytes, form.revision.get());
        bytes.push(native_bool(form.primary_flag));
    } else {
        native_ident(bytes, "sweep_spl_sur")?;
        native_enum(bytes, construction.primary_kind);
    }
    match &construction.layout {
        SweepSurfaceLayout::ProfileFirst {
            secondary_kind,
            directions,
            origin,
            parameters,
            formulas,
        } => {
            native_carrier_curve(bytes, model, profile, None)?;
            native_carrier_curve(bytes, model, spine, None)?;
            native_enum(bytes, *secondary_kind);
            for direction in directions {
                native_vector(bytes, [direction.x, direction.y, direction.z]);
            }
            native_length_point(bytes, [origin.x, origin.y, origin.z]);
            for parameter in parameters {
                native_f64(bytes, *parameter);
            }
            for formula in formulas.iter() {
                native_law_formula(bytes, model, formula)?;
            }
        }
        SweepSurfaceLayout::ExplicitFormula {
            mode,
            profile_range,
            profile_frame,
            origin,
            directions,
            trajectory_flag,
            path_range,
            path_parameter,
            formula_flag,
            formula,
            trailing_flag,
        } => {
            native_i64(bytes, *mode);
            native_sweep_curve(
                bytes,
                model,
                profile,
                *profile_range,
                1.0,
                profile_endpoints,
            )?;
            native_sweep_frame(bytes, profile_frame.as_ref(), origin, directions);
            native_i64(bytes, 1);
            bytes.push(native_bool(*trajectory_flag));
            native_sweep_curve(bytes, model, spine, *path_range, LEN_TO_MM, path_endpoints)?;
            native_f64(bytes, *path_parameter);
            bytes.push(native_bool(*formula_flag));
            native_law_formula(bytes, model, formula)?;
            bytes.push(native_bool(*trailing_flag));
        }
        SweepSurfaceLayout::ExplicitGuide {
            mode,
            profile_range,
            profile_frame,
            origin,
            directions,
            trajectory_flag,
            path_range,
            path_parameter,
            guide_flags,
            guide_curve,
            guide_range,
            guide_modes,
            guide_parameters,
            trailing_flags,
        } => {
            native_i64(bytes, *mode);
            native_sweep_curve(bytes, model, profile, *profile_range, 1.0, None)?;
            native_sweep_frame(bytes, profile_frame.as_ref(), origin, directions);
            native_i64(bytes, 2);
            bytes.push(native_bool(*trajectory_flag));
            native_sweep_curve(bytes, model, spine, *path_range, LEN_TO_MM, None)?;
            native_f64(bytes, *path_parameter);
            for flag in guide_flags {
                bytes.push(native_bool(*flag));
            }
            native_sweep_curve(bytes, model, guide_curve, *guide_range, 1.0, None)?;
            for mode in guide_modes {
                native_i64(bytes, *mode);
            }
            for parameter in guide_parameters {
                native_f64(bytes, *parameter);
            }
            for flag in trailing_flags {
                bytes.push(native_bool(*flag));
            }
        }
        SweepSurfaceLayout::ExplicitSurface {
            mode,
            profile_range,
            profile_frame,
            origin,
            directions,
            trajectory_flag,
            path_range,
            path_parameter,
            singularity,
            support_surface,
            auxiliary_curve,
            support_flag,
            legacy_flag,
        } => {
            native_i64(bytes, *mode);
            native_sweep_curve(bytes, model, profile, *profile_range, 1.0, None)?;
            native_sweep_frame(bytes, profile_frame.as_ref(), origin, directions);
            native_i64(bytes, 3);
            bytes.push(native_bool(*trajectory_flag));
            native_sweep_curve(bytes, model, spine, *path_range, LEN_TO_MM, None)?;
            native_f64(bytes, *path_parameter);
            native_enum(bytes, *singularity);
            let support = model.surface(support_surface)?;
            native_embedded_surface(bytes, &support.geometry)?;
            bytes.push(native_bool(auxiliary_curve.is_some()));
            if let Some(curve) = auxiliary_curve {
                native_carrier_curve(bytes, model, curve, None)?;
            }
            bytes.push(native_bool(*support_flag));
            if let Some(flag) = legacy_flag {
                bytes.push(native_bool(*flag));
            }
        }
        SweepSurfaceLayout::LawDriven {
            mode,
            profile_range,
            profile_frame,
            origin,
            directions,
            first_law,
            first_mode,
            first_range,
            law_direction,
            path_mode,
            path_flag,
            path_range,
            path_parameter,
            second_law_flag,
            second_law,
            formula_mode,
            formula,
            trailing_flag,
        } => {
            let (first_slot, path_unit) = if form.is_some() {
                (SweepLawSlot::RevisionFirst, LEN_TO_MM)
            } else {
                (SweepLawSlot::LegacyFirst, 1.0)
            };
            native_i64(bytes, *mode);
            native_sweep_curve(
                bytes,
                model,
                profile,
                *profile_range,
                1.0,
                profile_endpoints,
            )?;
            native_sweep_frame(bytes, profile_frame.as_ref(), origin, directions);
            native_sweep_law(bytes, first_law, first_slot)?;
            native_i64(bytes, *first_mode);
            for value in *first_range {
                if form.is_some() {
                    native_optional_f64(bytes, Some(value));
                } else {
                    native_f64(bytes, value);
                }
            }
            native_vector(bytes, [law_direction.x, law_direction.y, law_direction.z]);
            native_i64(bytes, *path_mode);
            bytes.push(native_bool(*path_flag));
            native_sweep_curve(bytes, model, spine, *path_range, path_unit, path_endpoints)?;
            native_f64(bytes, *path_parameter);
            bytes.push(native_bool(*second_law_flag));
            native_sweep_law(bytes, second_law, SweepLawSlot::Second)?;
            native_i64(bytes, *formula_mode);
            native_law_formula(bytes, model, formula)?;
            bytes.push(native_bool(*trailing_flag));
        }
    }
    if let Some(form) = form {
        native_revision_tail_head(bytes, "sweep surface", &form.cache, solved_cache)?;
        native_revision_tail_discontinuities(bytes, &construction.discontinuities)?;
        bytes.push(native_bool(construction.discontinuity_flag));
        bytes.push(0x10);
        return Ok(());
    }
    native_fitted_surface_cache(
        bytes,
        "sweep surface",
        solved_cache,
        procedural.cache_fit_tolerance(),
    )?;
    for values in &construction.discontinuities {
        native_compound_loft_float_array(bytes, values)?;
    }
    bytes.push(native_bool(construction.discontinuity_flag));
    bytes.push(0x10);
    Ok(())
}

#[derive(Clone, Copy)]
struct LoftSurfaceRecord<'a> {
    sections: &'a [cadmpeg_ir::geometry::lofts::LoftSection; 2],
    layout: &'a cadmpeg_ir::geometry::surface_payloads::LoftLayout,
    solved_cache: Option<&'a NurbsSurface>,
}

fn encode_native_loft(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    procedural: &cadmpeg_ir::geometry::ProceduralSurface,
    input: LoftSurfaceRecord<'_>,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::surface_payloads::LoftClosure;

    let LoftSurfaceRecord {
        sections,
        layout,
        solved_cache,
    } = input;
    let (ranges, closures, singularities, mode, bridge) = match layout {
        cadmpeg_ir::geometry::surface_payloads::LoftLayout::Revision { closures, form } => {
            native_spline_scope(bytes, "loft_spl_sur")?;
            native_i64(bytes, form.revision.get());
            for section in sections {
                native_loft_section(bytes, model, section, None)?;
            }
            let [u_closure, v_closure] = closures;
            for closure in [v_closure, u_closure] {
                let interval = match closure {
                    LoftClosure::Open {} => [Some(1.0), Some(0.0)],
                    LoftClosure::Closed {
                        interval: Some(interval),
                    } => *interval,
                    LoftClosure::Closed { interval: None } | LoftClosure::Periodic {} => {
                        return Err(CodecError::malformed(
                            "a closed direction of a revision loft states no interval",
                        ))
                    }
                };
                for bound in interval {
                    native_optional_f64(bytes, bound);
                }
            }
            for flag in form.flags {
                bytes.push(native_bool(flag));
            }
            for value in form.ints {
                native_i64(bytes, value);
            }
            native_revision_tail_head(bytes, "loft surface", &form.cache, solved_cache)?;
            native_revision_tail_discontinuities(bytes, &form.discontinuities)?;
            bytes.push(native_bool(form.tail_flag));
            bytes.push(0x10);
            return Ok(());
        }
        cadmpeg_ir::geometry::surface_payloads::LoftLayout::Legacy {
            ranges,
            closures,
            singularities,
            mode,
            bridge,
            cache: _,
        } => (ranges, closures, singularities, mode, bridge),
    };
    native_spline_scope(bytes, "loft_spl_sur")?;
    for (section, range) in sections.iter().zip(ranges) {
        native_loft_section(bytes, model, section, Some(*range))?;
    }
    for range in ranges {
        native_f64(bytes, range[0]);
        native_f64(bytes, range[1]);
    }
    for closure in closures {
        native_enum(
            bytes,
            match closure {
                LoftClosure::Open {} => 0,
                LoftClosure::Closed { .. } => 1,
                LoftClosure::Periodic {} => 2,
            },
        );
    }
    for singularity in singularities {
        native_enum(bytes, *singularity);
    }
    native_i64(bytes, *mode);
    for token in bridge {
        native_bridge_token(bytes, token)?;
    }
    let solved_cache = solved_cache
        .ok_or_else(|| CodecError::Malformed("legacy loft requires a solved NURBS cache".into()))?;
    native_surface_cache(bytes, procedural, solved_cache)?;
    bytes.push(0x10);
    Ok(())
}

#[derive(Clone, Copy)]
struct ExtrusionSurfaceRecord<'a> {
    directrix: &'a cadmpeg_ir::ids::CurveId,
    parameter_interval: [f64; 2],
    direction: Vector3,
    native_position: cadmpeg_ir::math::Point3,
    revision_form: Option<&'a cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm>,
    solved_cache: Option<&'a NurbsSurface>,
}

fn extrusion_bounds(
    model: &Carriers<'_>,
    payload: &cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction,
) -> Result<Option<([f64; 2], cadmpeg_ir::math::Point3)>, CodecError> {
    let curve = model.curve(payload.directrix())?;
    let interval = match payload.parameter_interval() {
        Some(interval) => interval.endpoints(),
        None => match curve {
            SolvedCurveGeometry::Nurbs(nurbs) => {
                let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)
                else {
                    return Ok(None);
                };
                domain.endpoints()
            }
            _ => return Ok(None),
        },
    };
    let position = match payload.native_position() {
        Some(position) => position.get(),
        None => match curve {
            SolvedCurveGeometry::Nurbs(nurbs) => cadmpeg_ir::eval::decode::nurbs_curve_point_at(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                nurbs,
                interval[0],
            )
            .map_err(|error| match error {
                cadmpeg_ir::eval::EvaluationFailure::ResourceLimit(limit) => {
                    CodecError::ResourceLimit(limit)
                }
                _ => CodecError::Malformed(
                    "source-less F3D extrusion directrix start point could not be evaluated".into(),
                ),
            })?
            .get(),
            _ => return Ok(None),
        },
    };
    Ok(Some((interval, position)))
}

fn encode_native_extrusion(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    procedural: &cadmpeg_ir::geometry::ProceduralSurface,
    input: ExtrusionSurfaceRecord<'_>,
) -> Result<(), CodecError> {
    let ExtrusionSurfaceRecord {
        directrix,
        parameter_interval,
        direction,
        native_position,
        revision_form,
        solved_cache,
    } = input;
    let direction = [
        direction.x / LEN_TO_MM,
        direction.y / LEN_TO_MM,
        direction.z / LEN_TO_MM,
    ];
    let native_position = [
        native_position.x / LEN_TO_MM,
        native_position.y / LEN_TO_MM,
        native_position.z / LEN_TO_MM,
    ];
    if let Some(form) = revision_form {
        if form.flags.len() != 1 {
            return Err(CodecError::Malformed(
                "revision-gated cyl_spl_sur requires one directrix sense flag".into(),
            ));
        }
        native_spline_scope(bytes, "cyl_spl_sur")?;
        native_i64(bytes, form.revision.get());
        native_ident(bytes, "intcurve")?;
        bytes.push(native_bool(form.flags[0]));
        bytes.push(0x0f);
        native_ident(bytes, "exact_int_cur")?;
        native_carrier_curve(bytes, model, directrix, Some(parameter_interval))?;
        bytes.push(0x10);
        native_optional_f64(bytes, Some(parameter_interval[0]));
        native_optional_f64(bytes, Some(parameter_interval[1]));
        native_vector(bytes, direction);
        native_point(bytes, native_position);
        native_revision_surface_tail(bytes, "extrusion surface", form, solved_cache)?;
        bytes.push(0x10);
        return Ok(());
    }
    native_spline_scope(bytes, "cyl_spl_sur")?;
    native_f64(bytes, parameter_interval[0]);
    native_f64(bytes, parameter_interval[1]);
    native_vector(bytes, direction);
    native_point(bytes, native_position);
    native_carrier_curve(bytes, model, directrix, Some(parameter_interval))?;
    if let Some(solved_cache) = solved_cache {
        native_surface_cache(bytes, procedural, solved_cache)?;
    } else if procedural.cache_fit_tolerance().is_some() {
        return Err(CodecError::Malformed(
            "cache-less F3D extrusion cannot carry a cache-fit tolerance".into(),
        ));
    }
    bytes.push(0x10);
    Ok(())
}

/// Write a parameter curve on the native chart of `support`, or on no chart, or
/// the sentinel where there is none.
fn native_optional_pcurve(
    bytes: &mut Vec<u8>,
    support: Option<&SurfaceGeometry>,
    pcurve: Option<&PcurveGeometry>,
) -> Result<(), CodecError> {
    match (support, pcurve) {
        (_, None) => native_ident(bytes, "nullbs"),
        (None, Some(pcurve)) => native_nurbs_pcurve_block(bytes, pcurve),
        (Some(support), Some(pcurve)) => {
            native_nurbs_pcurve_payload(bytes, &native_support_pcurve(support, pcurve)?)
        }
    }
}

fn native_radius_function_pcurve_block(
    bytes: &mut Vec<u8>,
    function: &PcurveGeometry,
) -> Result<(), CodecError> {
    let PcurveGeometry::Nurbs { nurbs } = function else {
        return Err(CodecError::NotImplemented(
            "variable-blend radius function must be a NURBS pcurve".into(),
        ));
    };
    let native = PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_checked_lanes(
            nurbs.degree(),
            nurbs.knots().clone(),
            nurbs
                .control_points()
                .iter()
                .map(|point| cadmpeg_ir::math::Point2::new(point.u / LEN_TO_MM, point.v))
                .collect::<Vec<_>>(),
            nurbs.weights(),
            nurbs.periodic(),
        )
        .map_err(|error| CodecError::NotImplemented(error.to_string()))?,
    };
    native_nurbs_pcurve_block(bytes, &native)
}

fn native_variable_blend_value(
    bytes: &mut Vec<u8>,
    value: &cadmpeg_ir::geometry::variable_blends::VariableBlendValue,
    followed_by_law: bool,
    depth: usize,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::variable_blends::{VariableBlendTerminal, VariableBlendValuePayload};
    if depth > 32 {
        return Err(CodecError::NotImplemented(
            "variable blend-value recursion exceeds 32 levels".into(),
        ));
    }
    native_string(bytes, value.payload.native_name())?;
    if value.payload.discriminator() != 1 {
        native_i64(bytes, value.payload.discriminator());
    }
    native_enum(bytes, value.calibrated);
    bytes.push(native_bool(value.modern_flag));
    match &value.payload {
        VariableBlendValuePayload::TwoEnds {
            parameters, radii, ..
        } => {
            for parameter in parameters {
                native_f64(bytes, *parameter);
            }
            for radius in radii {
                native_f64(bytes, *radius / LEN_TO_MM);
            }
        }
        VariableBlendValuePayload::FixedWidth {
            parameters, width, ..
        } => {
            native_f64(bytes, parameters[0]);
            native_f64(bytes, parameters[1]);
            native_f64(bytes, *width / LEN_TO_MM);
        }
        VariableBlendValuePayload::EdgeOffset {
            scalars, lengths, ..
        } => {
            for scalar in scalars {
                native_f64(bytes, *scalar);
            }
            for length in lengths {
                native_f64(bytes, *length / LEN_TO_MM);
            }
        }
        VariableBlendValuePayload::Functional {
            parameter,
            radius,
            function,
            terminal,
            ..
        } => {
            native_f64(bytes, *parameter);
            native_f64(bytes, *radius / LEN_TO_MM);
            native_radius_function_pcurve_block(bytes, function)?;
            match terminal {
                Some(VariableBlendTerminal::Double(value)) => native_f64(bytes, *value),
                Some(VariableBlendTerminal::Text(value)) => native_string(bytes, value)?,
                None if followed_by_law => {
                    return Err(CodecError::NotImplemented(
                        "functional blend value without a terminal followed by another blend value"
                            .into(),
                    ));
                }
                None => {}
            }
        }
        VariableBlendValuePayload::Constant {
            parameters,
            radius,
            variable_chamfer,
            chamfer_type,
            nested,
            ..
        } => {
            for parameter in parameters {
                native_f64(bytes, *parameter);
            }
            native_f64(bytes, *radius / LEN_TO_MM);
            native_enum(bytes, *variable_chamfer);
            native_enum(bytes, *chamfer_type);
            let next_depth = depth.checked_add(1_usize).ok_or_else(|| {
                CodecError::NotImplemented("variable blend-value depth overflows usize".into())
            })?;
            native_variable_blend_value(bytes, nested, followed_by_law, next_depth)?;
        }
        VariableBlendValuePayload::Interpolated {
            parameter,
            radius,
            function,
            enum_count,
            enum_tagged,
            points,
            ..
        } => {
            native_f64(bytes, *parameter);
            native_f64(bytes, *radius / LEN_TO_MM);
            native_radius_function_pcurve_block(bytes, function)?;
            if *enum_tagged {
                native_enum(bytes, *enum_count);
            } else {
                native_i64(bytes, *enum_count);
            }
            native_count(
                bytes,
                points.len(),
                "variable blend point count exceeds i64",
            )?;
            for point in points {
                native_f64(bytes, point.parameter);
                native_f64(bytes, point.radius / LEN_TO_MM);
                for tangent in point.tangents {
                    native_f64(bytes, tangent.unwrap_or(UNSET_VARIABLE_BLEND_TANGENT));
                }
                native_length_point(
                    bytes,
                    [point.location.x, point.location.y, point.location.z],
                );
                native_vector(bytes, [point.normal.x, point.normal.y, point.normal.z]);
            }
        }
    }
    Ok(())
}

fn native_vertex_blend_boundary(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    boundary: &cadmpeg_ir::geometry::blends::VertexBlendBoundary,
    revision: bool,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::blends::VertexBlendBoundaryGeometry;
    let kind = match &boundary.geometry {
        VertexBlendBoundaryGeometry::Circle { .. } => "circle",
        VertexBlendBoundaryGeometry::Degenerate { .. } => "deg",
        VertexBlendBoundaryGeometry::Pcurve { .. } => "pcurve",
        VertexBlendBoundaryGeometry::Plane { .. } => "plane",
        VertexBlendBoundaryGeometry::Exact { .. } => "exact",
    };
    if revision {
        native_ident(bytes, kind)?;
    } else {
        native_string(bytes, kind)?;
    }
    bytes.push(native_bool(boundary.boundary_type));
    if revision {
        native_vector(
            bytes,
            [boundary.magic.x, boundary.magic.y, boundary.magic.z],
        );
    } else {
        native_point(
            bytes,
            [boundary.magic.x, boundary.magic.y, boundary.magic.z],
        );
    }
    bytes.push(native_bool(boundary.u_smoothing));
    bytes.push(native_bool(boundary.v_smoothing));
    native_f64(bytes, boundary.fullness);
    match &boundary.geometry {
        VertexBlendBoundaryGeometry::Circle {
            curve,
            curve_endpoints,
            twists,
            parameters,
            sense,
        } => {
            let range = if revision { None } else { Some(*parameters) };
            native_carrier_curve(bytes, model, curve, range)?;
            if revision {
                for endpoint in curve_endpoints {
                    native_optional_f64(bytes, *endpoint);
                }
            }
            native_enum(bytes, twists.form());
            for twist in twists.entries() {
                if revision && twists.form() == 3 {
                    native_vector(
                        bytes,
                        [
                            twist.x / LEN_TO_MM,
                            twist.y / LEN_TO_MM,
                            twist.z / LEN_TO_MM,
                        ],
                    );
                } else {
                    native_length_point(bytes, [twist.x, twist.y, twist.z]);
                }
            }
            native_f64(bytes, parameters[0]);
            native_f64(bytes, parameters[1]);
            bytes.push(native_bool(*sense));
        }
        VertexBlendBoundaryGeometry::Degenerate { location, normals } => {
            native_length_point(bytes, [location.x, location.y, location.z]);
            for normal in normals {
                native_vector(bytes, [normal.x, normal.y, normal.z]);
            }
        }
        VertexBlendBoundaryGeometry::Pcurve {
            surface,
            support_bounds,
            pcurve,
            sense,
            fit_tolerance,
        } => {
            let surface = model.surface(surface)?;
            if revision {
                native_embedded_surface_with_bounds(bytes, &surface.geometry, support_bounds)?;
            } else {
                native_embedded_surface(bytes, &surface.geometry)?;
            }
            native_optional_pcurve(bytes, Some(&surface.geometry), pcurve.as_ref())?;
            bytes.push(native_bool(*sense));
            native_f64(bytes, fit_tolerance.get());
        }
        VertexBlendBoundaryGeometry::Plane {
            normal,
            parameters,
            curve,
            curve_endpoints,
        } => {
            native_vector(bytes, [normal.x, normal.y, normal.z]);
            native_f64(bytes, parameters[0]);
            native_f64(bytes, parameters[1]);
            let range = if revision { None } else { Some(*parameters) };
            native_carrier_curve(bytes, model, curve, range)?;
            if revision {
                for endpoint in curve_endpoints {
                    native_optional_f64(bytes, *endpoint);
                }
            }
        }
        VertexBlendBoundaryGeometry::Exact {
            curve,
            curve_endpoints,
            offset_curve,
            offset_curve_endpoints,
        } => {
            for (target, endpoints) in [
                (curve, curve_endpoints),
                (offset_curve, offset_curve_endpoints),
            ] {
                let range = if revision { None } else { Some([0.0, 1.0]) };
                native_carrier_curve(bytes, model, target, range)?;
                if revision {
                    for endpoint in endpoints {
                        native_optional_f64(bytes, *endpoint);
                    }
                }
            }
        }
    }
    Ok(())
}

fn encode_native_vertex_blend(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    construction: &cadmpeg_ir::geometry::blends::VertexBlendConstruction,
) -> Result<(), CodecError> {
    native_spline_scope(bytes, "VBL_SURF")?;
    if let Some(revision) = construction.revision {
        native_i64(bytes, revision.get());
    }
    native_count(
        bytes,
        construction.boundaries.len(),
        "vertex-blend boundary count exceeds i64",
    )?;
    for boundary in &construction.boundaries {
        native_vertex_blend_boundary(bytes, model, boundary, construction.revision.is_some())?;
    }
    native_i64(bytes, construction.grid_size);
    native_f64(bytes, construction.fit_tolerance.get() / LEN_TO_MM);
    bytes.push(0x10);
    Ok(())
}

fn native_revision_cl_scale(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    profile: &[cadmpeg_ir::geometry::lofts::LoftProfileMember],
    path: &cadmpeg_ir::geometry::lofts::LoftPath,
) -> Result<(), CodecError> {
    native_count(
        bytes,
        profile.len(),
        "compound-loft member count exceeds i64",
    )?;
    for member in profile {
        native_i64(bytes, member.form.type_code());
        native_carrier_curve(bytes, model, &member.profile.id, None)?;
        let endpoints = member.profile.endpoints.ok_or_else(|| {
            CodecError::Malformed(
                "revision compound-loft members require optional endpoints".into(),
            )
        })?;
        for value in endpoints {
            native_optional_f64(bytes, value);
        }
        native_loft_member_form(bytes, model, member)?;
    }
    native_loft_path(bytes, model, path, None, "compound-loft")?;
    Ok(())
}

fn encode_native_revision_compound_loft(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    construction: &cadmpeg_ir::geometry::revision_forms::RevisionCompoundLoftConstruction,
    solved_cache: Option<&NurbsSurface>,
) -> Result<(), CodecError> {
    native_spline_scope(bytes, "cl_loft_spl_sur")?;
    native_i64(bytes, construction.revision().get());
    native_revision_tail_head(
        bytes,
        "compound-loft surface",
        &construction.cache().to_raw(),
        solved_cache,
    )?;
    native_revision_tail_discontinuities(
        bytes,
        &cadmpeg_ir::scalar::FiniteReal::raw_lanes(construction.discontinuities()),
    )?;
    bytes.push(native_bool(construction.tail_flag()));
    native_revision_cl_scale(
        bytes,
        model,
        &construction
            .base_profile()
            .iter()
            .map(cadmpeg_ir::geometry::lofts::LoftProfileMember::to_raw)
            .collect::<Vec<_>>(),
        &construction.base_path().to_raw(),
    )?;
    native_count(
        bytes,
        construction.entries().len(),
        "compound-loft entry count exceeds i64",
    )?;
    for entry in construction.entries() {
        let entry = entry.to_raw();
        native_revision_cl_scale(bytes, model, &entry.profile, &entry.path)?;
        native_f64(bytes, entry.parameter);
    }
    for flag in construction.flags() {
        bytes.push(native_bool(flag));
    }
    native_i64(bytes, 0);
    for flag in construction.kind_flags() {
        bytes.push(native_bool(flag));
    }
    native_i64(bytes, construction.direction().selector());
    match construction.direction() {
        cadmpeg_ir::geometry::lofts::CompoundLoftDirection::Vector { value } => {
            native_vector(bytes, [value.x, value.y, value.z]);
        }
        cadmpeg_ir::geometry::lofts::CompoundLoftDirection::Curve { curve, .. } => {
            native_carrier_curve(bytes, model, curve, None)?;
        }
    }
    for value in construction.tail().interval() {
        native_optional_f64(bytes, value.map(cadmpeg_ir::scalar::FiniteReal::get));
    }
    if let Some(curve) = construction.tail().curve() {
        native_carrier_curve(bytes, model, curve, None)?;
    }
    bytes.push(0x10);
    Ok(())
}

fn encode_native_revision_g2_blend(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    construction: &cadmpeg_ir::geometry::revision_forms::RevisionG2BlendConstruction,
    solved_cache: Option<&NurbsSurface>,
) -> Result<(), CodecError> {
    native_spline_scope(bytes, "g2_blend_spl_sur")?;
    native_i64(bytes, construction.revision().get());
    for parameter in construction.leading_parameters() {
        native_f64(bytes, parameter.get());
    }
    for side in construction.sides() {
        native_rolling_ball_side(bytes, model, &side.to_raw())?;
    }
    let center_range = construction.center_range();
    native_bounded_curve(
        bytes,
        model,
        construction.center(),
        center_range.map(|end| end.map(FiniteReal::get)),
        None,
    )?;
    for radius in construction.radii() {
        native_f64(bytes, radius.get() / LEN_TO_MM);
    }
    match construction.radius_selector() {
        cadmpeg_ir::geometry::blends::RollingBallRadiusSelector::None {} => native_enum(bytes, -1),
        cadmpeg_ir::geometry::blends::RollingBallRadiusSelector::Value { value } => {
            native_enum(bytes, value.get());
        }
    }
    for range in [construction.u_range(), construction.v_range()] {
        for endpoint in range {
            native_optional_f64(bytes, endpoint.map(cadmpeg_ir::scalar::FiniteReal::get));
        }
    }
    native_i64(bytes, construction.shape_prefix());
    native_f64(bytes, construction.shape_parameter().get());
    native_f64(bytes, construction.shape_length().get() / LEN_TO_MM);
    native_i64(bytes, construction.shape_tail());
    native_revision_tail_head(
        bytes,
        "G2 blend",
        &construction.cache().to_raw(),
        solved_cache,
    )?;
    native_revision_tail_discontinuities(
        bytes,
        &cadmpeg_ir::scalar::FiniteReal::raw_lanes(construction.discontinuities()),
    )?;
    bytes.push(native_bool(construction.tail_flag()));
    for extension in construction.tail_extensions() {
        native_i64(bytes, extension);
    }
    bytes.push(0x10);
    Ok(())
}

fn encode_native_variable_blend(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    construction: &cadmpeg_ir::geometry::variable_blends::VariableBlendConstruction,
    solved_cache: Option<&NurbsSurface>,
) -> Result<(), CodecError> {
    native_spline_scope(
        bytes,
        match construction.subtype {
            cadmpeg_ir::geometry::variable_blends::VariableBlendSurfaceSubtype::VariableBlend => "var_blend_spl_sur",
            cadmpeg_ir::geometry::variable_blends::VariableBlendSurfaceSubtype::SurfaceSurface => {
                "srf_srf_v_bl_spl_sur"
            }
            cadmpeg_ir::geometry::variable_blends::VariableBlendSurfaceSubtype::CurveCurve => "crv_crv_v_bl_spl_sur",
            cadmpeg_ir::geometry::variable_blends::VariableBlendSurfaceSubtype::CurveSurface => {
                "crv_srf_v_bl_spl_sur"
            }
            cadmpeg_ir::geometry::variable_blends::VariableBlendSurfaceSubtype::SurfaceCurveFree => {
                "sfcv_free_bl_spl_sur"
            }
        },
    )?;
    native_i64(bytes, construction.revision.get());
    for side in &construction.sides {
        native_rolling_ball_side(bytes, model, side)?;
    }
    native_bounded_curve(
        bytes,
        model,
        &construction.slice,
        construction.slice_range,
        Some(construction.u_range),
    )?;
    for offset in construction.offsets {
        native_f64(bytes, offset / LEN_TO_MM);
    }
    native_enum(
        bytes,
        match construction.radii {
            cadmpeg_ir::geometry::variable_blends::VariableBlendRadii::Single { .. } => 0,
            cadmpeg_ir::geometry::variable_blends::VariableBlendRadii::Two { .. } => 1,
        },
    );
    let second = construction.radii.second();
    native_variable_blend_value(bytes, construction.radii.first(), second.is_some(), 0)?;
    if let Some(second) = second {
        native_variable_blend_value(bytes, second, false, 0)?;
    }
    if let Some(cross_section) = &construction.cross_section {
        use cadmpeg_ir::geometry::variable_blends::VariableBlendCrossSection as CrossSection;
        match cross_section {
            CrossSection::Circular {} => native_enum(bytes, 0),
            CrossSection::Thumbweights { parameters } => {
                native_enum(bytes, 1);
                for parameter in parameters {
                    native_f64(bytes, *parameter);
                }
            }
            CrossSection::RoundedChamfer { radius } => {
                native_enum(bytes, 3);
                bytes.push(native_bool(radius.is_some()));
                if let Some(radius) = radius {
                    native_variable_blend_value(bytes, radius, false, 0)?;
                }
            }
            CrossSection::G2Round { parameters } => {
                native_enum(bytes, 7);
                for parameter in parameters {
                    native_f64(bytes, *parameter);
                }
            }
            CrossSection::UnclassifiedBare { selector } => {
                native_enum(bytes, selector.native_selector());
            }
        }
    }
    for range in [construction.u_range.map(Some), [construction.v_lower, None]] {
        for endpoint in range {
            native_optional_f64(bytes, endpoint);
        }
    }
    native_i64(bytes, construction.cache.shape_prefix());
    native_f64(bytes, construction.shape_parameter);
    native_f64(bytes, construction.shape_length / LEN_TO_MM);
    native_i64(bytes, construction.shape_tail);
    native_variable_blend_revision_tail_head(bytes, &construction.cache, solved_cache)?;
    native_revision_tail_discontinuities(bytes, &construction.discontinuities)?;
    bytes.push(native_bool(construction.tail_flag));
    for extension in construction.tail_extensions {
        native_i64(bytes, extension);
    }
    if let Some(secondary) = &construction.secondary_curve {
        native_bounded_curve(
            bytes,
            model,
            &secondary.curve,
            secondary.parameter_range,
            None,
        )?;
    } else {
        native_ident(bytes, "null_curve")?;
    }
    bytes.push(native_bool(matches!(
        construction.convexity,
        cadmpeg_ir::geometry::variable_blends::VariableBlendConvexity::Convex
    )));
    bytes.push(native_bool(matches!(
        construction.render_mode,
        cadmpeg_ir::geometry::variable_blends::VariableBlendRenderMode::RollingBallEnvelope
    )));
    for endpoint in construction.post_range {
        native_optional_f64(bytes, endpoint);
    }
    native_optional_pcurve(bytes, None, construction.post_pcurve.as_ref())?;
    if let Some(post_curve) = &construction.post_curve {
        native_carrier_curve(bytes, model, post_curve, both(construction.post_range))?;
    } else {
        native_ident(bytes, "nullbs")?;
    }
    bytes.push(0x10);
    Ok(())
}

fn native_rolling_ball_side(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    side: &cadmpeg_ir::geometry::blends::RollingBallSide,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::variable_blends::VariableBlendSupportKind;
    native_string(
        bytes,
        match side.support_kind {
            VariableBlendSupportKind::CosineCurve => "blend_support_cos_curve",
            VariableBlendSupportKind::Curve => "blend_support_curve",
            VariableBlendSupportKind::PointCurve => "blend_support_point_curve",
            VariableBlendSupportKind::Surface => "blend_support_surface",
            VariableBlendSupportKind::ZeroCurve => "blend_support_zero_curve",
        },
    )?;
    let support = if let Some(support) = &side.surface {
        let surface = model.surface(&support.surface)?;
        let [[u0, u1], [v0, v1]] = support.parameter_ranges;
        native_embedded_surface_with_bounds(bytes, &surface.geometry, &[u0, u1, v0, v1])?;
        Some(&surface.geometry)
    } else {
        native_ident(bytes, "null_surface")?;
        None
    };
    if let Some(curve) = &side.curve {
        native_bounded_curve(
            bytes,
            model,
            &curve.curve,
            curve.parameter_range,
            native_pcurve_knot_domain(side.pcurve.as_ref())?,
        )?;
    } else {
        native_ident(bytes, "null_curve")?;
    }
    native_optional_pcurve(bytes, support, side.pcurve.as_ref())?;
    native_length_point(bytes, [side.location.x, side.location.y, side.location.z]);
    native_optional_pcurve(bytes, None, side.secondary_pcurve.as_ref())?;
    if let Some(extension) = &side.extension {
        native_i64(bytes, extension.value);
        native_optional_pcurve(bytes, None, extension.pcurve.as_ref())?;
    }
    Ok(())
}

fn native_rolling_ball_third_side(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    side: &cadmpeg_ir::geometry::blends::RollingBallThirdSide,
) -> Result<(), CodecError> {
    native_blend_side_head(
        bytes,
        model,
        &side.label,
        (&side.surface, &side.curve),
        &[
            side.pcurve.as_ref(),
            side.secondary_pcurve.as_ref(),
            side.tertiary_pcurve.as_ref(),
        ],
        [side.direction.x, side.direction.y, side.direction.z],
    )?;
    native_i64(bytes, side.extension);
    native_optional_pcurve(bytes, None, side.tertiary_pcurve.as_ref())?;
    bytes.push(native_bool(side.flag));
    Ok(())
}

fn encode_complete_native_rolling_ball(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    construction: &cadmpeg_ir::geometry::blends::RollingBallConstruction,
    solved_cache: Option<&NurbsSurface>,
) -> Result<(), CodecError> {
    native_spline_scope(
        bytes,
        if construction.third.is_some() {
            "sss_blend_spl_sur"
        } else {
            "rb_blend_spl_sur"
        },
    )?;
    native_i64(bytes, construction.revision.get());
    for side in &construction.sides {
        native_rolling_ball_side(bytes, model, side)?;
    }
    native_bounded_curve(
        bytes,
        model,
        &construction.slice,
        construction.slice_range,
        both(construction.u_range),
    )?;
    for offset in construction.offsets {
        native_f64(bytes, offset / LEN_TO_MM);
    }
    match construction.radius_selector {
        cadmpeg_ir::geometry::blends::RollingBallRadiusSelector::None {} => native_enum(bytes, -1),
        cadmpeg_ir::geometry::blends::RollingBallRadiusSelector::Value { value } => {
            native_f64(bytes, value);
        }
    }
    for range in [construction.u_range, construction.v_range] {
        for endpoint in range {
            native_optional_f64(bytes, endpoint);
        }
    }
    native_i64(bytes, construction.shape_prefix);
    for parameter in construction.parameters {
        native_f64(bytes, parameter);
    }
    native_i64(bytes, construction.tail);
    native_revision_tail_head(
        bytes,
        "rolling-ball blend",
        &construction.cache,
        solved_cache,
    )?;
    native_revision_tail_discontinuities(bytes, &construction.discontinuities)?;
    bytes.push(native_bool(construction.tail_flag));
    if let Some(third) = &construction.third {
        native_rolling_ball_third_side(bytes, model, third)?;
    }
    for extension in construction.tail_extensions {
        native_i64(bytes, extension);
    }
    bytes.push(0x10);
    Ok(())
}

#[derive(Clone, Copy)]
struct RollingBallSurfaceRecord<'a> {
    supports: &'a [Option<cadmpeg_ir::geometry::blends::BlendSupport>; 2],
    spine: Option<&'a cadmpeg_ir::ids::CurveId>,
    radius: &'a BlendRadiusLaw,
    cross_section: &'a cadmpeg_ir::geometry::blends::BlendCrossSection,
    solved_cache: &'a NurbsSurface,
}

fn encode_native_rolling_ball(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    procedural: &cadmpeg_ir::geometry::ProceduralSurface,
    input: RollingBallSurfaceRecord<'_>,
) -> Result<(), CodecError> {
    let RollingBallSurfaceRecord {
        supports,
        spine,
        radius,
        cross_section,
        solved_cache,
    } = input;
    if *cross_section != cadmpeg_ir::geometry::blends::BlendCrossSection::Circular {
        return Err(CodecError::NotImplemented(
            "source-less rb_blend_spl_sur requires a circular cross-section".into(),
        ));
    }
    native_spline_scope(bytes, "rb_blend_spl_sur")?;
    for (side, support) in supports.iter().enumerate() {
        let Some(support) = support else { continue };
        if support.reversed {
            return Err(CodecError::NotImplemented(
                "source-less rb_blend_spl_sur reversed support is not defined".into(),
            ));
        }
        let carrier = model.surface(&support.surface)?;
        native_string(bytes, "blend_support_surface")?;
        native_subident(bytes, if side == 0 { "plane" } else { "sphere" })?;
        native_embedded_surface(bytes, &carrier.geometry)?;
    }
    let spine = spine.ok_or_else(|| {
        CodecError::Malformed("source-less rb_blend_spl_sur lacks a spine".into())
    })?;
    native_curve_part(bytes, model, spine, knot_range(solved_cache.u_knots())?)?;
    let (start, end) = match radius {
        BlendRadiusLaw::Constant { signed_radius } => (signed_radius.get(), signed_radius.get()),
        BlendRadiusLaw::Linear { start, end } => (start.get(), end.get()),
        BlendRadiusLaw::Law { .. } => {
            return Err(CodecError::NotImplemented(
                "source-less rb_blend_spl_sur explicit radius law is not defined".into(),
            ));
        }
    };
    native_f64(bytes, start / LEN_TO_MM);
    native_f64(bytes, end / LEN_TO_MM);
    native_enum(bytes, -1);
    native_surface_cache(bytes, procedural, solved_cache)?;
    bytes.push(0x10);
    Ok(())
}

fn native_nurbs_1d<const D: usize>(
    bytes: &mut Vec<u8>,
    (degree, periodic): (u32, bool),
    knots: &[f64],
    rational: bool,
    poles: impl Iterator<Item = ([f64; D], Option<f64>)>,
) -> Result<(), CodecError> {
    native_ident(bytes, if rational { "nurbs" } else { "nubs" })?;
    native_i64(bytes, i64::from(degree));
    native_enum(bytes, if periodic { 2 } else { 0 });
    native_count(
        bytes,
        knots.chunk_by(|a, b| a == b).count(),
        "F3D unique-knot count exceeds i64",
    )?;
    native_nurbs_knots(bytes, knots)?;
    for (point, weight) in poles {
        for value in point.into_iter().chain(weight) {
            native_f64(bytes, value);
        }
    }
    Ok(())
}

pub(super) fn native_nurbs_curve(
    bytes: &mut Vec<u8>,
    curve: &NurbsCurve,
) -> Result<(), CodecError> {
    let native = |point: Point3| [point.x, point.y, point.z].map(|value| value / LEN_TO_MM);
    let form = (curve.degree(), curve.periodic());
    match curve.pole_rows() {
        NurbsPoles3::Polynomial { points } => {
            let poles = points.iter().map(|pole| (native(pole.get()), None));
            native_nurbs_1d(bytes, form, curve.knots(), false, poles)
        }
        NurbsPoles3::Rational { points } => {
            let poles =
                (points.iter()).map(|pole| (native(pole.point.get()), Some(pole.weight.get())));
            native_nurbs_1d(bytes, form, curve.knots(), true, poles)
        }
    }
}

fn native_pcurve_knot_domain(
    pcurve: Option<&PcurveGeometry>,
) -> Result<Option<[f64; 2]>, CodecError> {
    match pcurve {
        Some(PcurveGeometry::Nurbs { nurbs }) => knot_range(nurbs.knots()).map(Some),
        _ => Ok(None),
    }
}

fn knot_range(knots: &[f64]) -> Result<[f64; 2], CodecError> {
    let ([first, ..], [.., last]) = (knots, knots) else {
        return Err(CodecError::Malformed("spline has no knot domain".into()));
    };
    Ok([*first, *last])
}

/// The part of a curve over `range`, as a spline. A spline that ends inside the
/// range has no more to give and is whole.
fn native_interval_curve(
    geometry: &SolvedCurveGeometry,
    range: [f64; 2],
) -> Result<NurbsCurve, CodecError> {
    if let SolvedCurveGeometry::Nurbs(curve) = geometry {
        let [first, last] = knot_range(curve.knots())?;
        if range[0] <= first && last <= range[1] {
            return Ok(curve.clone());
        }
    }
    geometry
        .to_nurbs(range, MAX_GENERATED_CONIC_SPANS)
        .map_err(|error| {
            CodecError::NotImplemented(format!("source-less F3D interval curve: {error}"))
        })
}

// resource-cap: MAX_GENERATED_CONIC_SPANS = N
pub(super) const MAX_GENERATED_CONIC_SPANS: u32 = 1 << 16;

#[cfg(test)]
mod native_interval_curve_tests {
    use super::native_interval_curve;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    const EPS_GENERATED_CURVE: f64 = 1.0e-12;
    const MAX_INDEX_FLOAT: f64 = if usize::BITS == 64 {
        18_446_744_073_709_551_616.0
    } else {
        4_294_967_295.0
    };

    #[test]
    fn generated_circle_interval_lowers_to_exact_rational_nurbs() {
        let curve = native_interval_curve(
            &SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    Point3::new(2.0, 3.0, 4.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    5.0,
                )
                .unwrap(),
            ),
            [0.0, std::f64::consts::PI],
        )
        .expect("generated circle interval");
        let midpoint = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &curve,
            std::f64::consts::FRAC_PI_2,
        )
        .expect("evaluate generated circle interval");
        assert!((midpoint.x - 2.0).abs() < EPS_GENERATED_CURVE);
        assert!((midpoint.y - 8.0).abs() < EPS_GENERATED_CURVE);
        assert!((midpoint.z - 4.0).abs() < EPS_GENERATED_CURVE);
    }

    #[test]
    fn a_spline_is_cut_to_its_interval() {
        let whole = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(4.0, 8.0, 0.0),
                Point3::new(8.0, 0.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap();
        let cut = native_interval_curve(&SolvedCurveGeometry::Nurbs(whole.clone()), [0.25, 0.75])
            .unwrap();
        assert_eq!(
            [cut.knots().first(), cut.knots().last()],
            [Some(&0.25), Some(&0.75)]
        );
        for parameter in [0.25, 0.5, 0.75] {
            let [stated, written] = [&whole, &cut].map(|curve| {
                cadmpeg_ir::eval::decode::nurbs_curve_point_at(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    curve,
                    parameter,
                )
                .unwrap()
                .get()
            });
            assert!(stated.distance(written) < EPS_GENERATED_CURVE);
        }
    }

    #[test]
    fn source_less_sweep_with_unallocatable_conic_intervals_writes_with_a_loss() {
        use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
        use cadmpeg_ir::codec::{Codec, DecodeOptions};
        use cadmpeg_ir::geometry::analytic::CircleCurve;
        use cadmpeg_ir::geometry::surface_payloads::SweepSurfacePayload;
        use cadmpeg_ir::geometry::sweep_surfaces::SweepSurfaceLayout;
        use std::io::Cursor;

        let decoded = crate::F3dCodec
            .decode(
                &mut Cursor::new(crate::test_support::zip_fixture::f3d_with_smbh(
                    &crate::test_support::smbh_surfaces_fixture::synthetic_law_driven_sweep_smbh(),
                )),
                &DecodeOptions::default(),
            )
            .unwrap();
        let (mut target, _, _) = decoded.into_parts();
        target.source = None;
        target.native = cadmpeg_ir::native::Native::default();

        for (range, representable) in [
            ([0.0, std::f64::consts::PI], true),
            ([-f64::MAX, f64::MAX], false),
            ([0.0, f64::MAX], false),
            ([0.0, MAX_INDEX_FLOAT], false),
            ([0.0, (MAX_INDEX_FLOAT) * 0.75], false),
            ([0.0, (MAX_INDEX_FLOAT) * 0.125], false),
        ] {
            let procedural = &mut target.geometry.procedural_surfaces[0];
            let ProceduralSurfaceDefinition::Sweep(payload) = procedural.definition() else {
                panic!("sweep construction")
            };
            let profile = payload.profile().clone();
            let mut native = payload
                .native()
                .as_deref()
                .map(cadmpeg_ir::geometry::sweep_surfaces::SweepSurfaceConstruction::to_raw)
                .unwrap();
            let SweepSurfaceLayout::LawDriven { profile_range, .. } = &mut native.layout else {
                panic!("law-driven layout")
            };
            *profile_range = range;
            let replacement = SweepSurfacePayload::try_new(
                profile.clone(),
                payload.spine().clone(),
                Some(Box::new(native)),
            )
            .expect("finite interval endpoints are admitted by the construction");
            procedural.edit_definition(|definition| {
                *definition = ProceduralSurfaceDefinition::Sweep(replacement);
            });
            target
                .geometry
                .curves
                .iter_mut()
                .find(|curve| curve.id == profile)
                .unwrap()
                .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                CircleCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    10.0,
                )
                .unwrap(),
            ));
            let mut output = vec![0x93, 0x2a];
            let result = crate::F3dCodec
                .plan(EncodeInput::new(&target, None))
                .and_then(|plan| plan.write_to(&mut output));
            if representable {
                result.expect("ordinary circle interval writes");
                let decoded = crate::F3dCodec
                    .decode(&mut Cursor::new(&output[2..]), &DecodeOptions::default())
                    .expect("ordinary circle interval decodes");
                assert_eq!(decoded.ir().geometry.procedural_surfaces.len(), 1);
            } else {
                let report = result.expect("an unallocatable conic interval still writes");
                crate::F3dCodec
                    .decode(&mut Cursor::new(&output[2..]), &DecodeOptions::default())
                    .expect("the written file decodes");
                assert!(
                    report
                        .losses
                        .iter()
                        .any(|loss| loss.message.contains("conic")),
                    "{:#?}",
                    report.losses
                );
            }
        }
    }
}

fn native_cached_procedural_curve(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    procedural: &ProceduralCurve,
    solved_cache: &NurbsCurve,
    reversed: bool,
) -> Result<(), CodecError> {
    if matches!(
        procedural.definition(),
        ProceduralCurveDefinition::Unknown { .. }
    ) {
        return Err(CodecError::NotImplemented(format!(
            "source-less F3D unknown procedural curve {} cannot be regenerated losslessly",
            procedural.id
        )));
    }
    if matches!(
        procedural.definition(),
        ProceduralCurveDefinition::Exact { .. }
    ) {
        native_intcurve_scope(bytes, reversed, "exact_int_cur")?;
        native_curve_cache(bytes, procedural, solved_cache)?;
        bytes.push(0x10);
        return Ok(());
    }
    if let ProceduralCurveDefinition::Law {
        context,
        version,
        extension,
        primary,
        additional,
        ..
    } = procedural.definition()
    {
        native_intcurve_scope(bytes, reversed, "law_int_cur")?;
        if let Some(version) = version {
            native_i64(bytes, version.stamp());
            native_enum(bytes, version.post_enum());
        }
        native_curve_cache(bytes, procedural, solved_cache)?;
        let stamped = version
            .as_ref()
            .map(cadmpeg_ir::geometry::intersection_curves::LawCurveVersionForm::parameter_range);
        native_intcurve_support_context(bytes, model, context, stamped)?;
        native_i64(bytes, *extension);
        native_law_formula(bytes, model, &primary.formula().to_raw())?;
        native_count(bytes, additional.len(), "law formula count exceeds i64")?;
        for formula in additional {
            native_law_formula(bytes, model, &formula.formula().to_raw())?;
        }
        bytes.push(0x10);
        return Ok(());
    }
    if let ProceduralCurveDefinition::Deformable(definition_payload) = procedural.definition() {
        let context = definition_payload.context();
        let cache_first = &definition_payload.cache_first().to_raw();
        let source = definition_payload.source();
        let source_parameter_range = definition_payload.source_parameter_range();
        let data = &definition_payload.data().to_raw();
        native_intcurve_scope(bytes, reversed, "defm_int_cur")?;
        native_cache_first_curve_context(bytes, model, context, cache_first, Some(solved_cache))?;
        match source {
            cadmpeg_ir::geometry::procedural_curves::DeformableCurveSource::Curve { curve } => {
                let source_range = [
                    source_parameter_range[0].map_or(
                        context.parameter_range().endpoints()[0],
                        cadmpeg_ir::scalar::FiniteReal::get,
                    ),
                    source_parameter_range[1].map_or(
                        context.parameter_range().endpoints()[1],
                        cadmpeg_ir::scalar::FiniteReal::get,
                    ),
                ];
                native_carrier_curve(bytes, model, curve, Some(source_range))?;
            }
            cadmpeg_ir::geometry::procedural_curves::DeformableCurveSource::NativeReference {
                flag,
                index,
            } => {
                native_ident(bytes, "intcurve")?;
                bytes.push(native_bool(*flag));
                bytes.push(0x0f);
                native_ident(bytes, "ref")?;
                native_i64(bytes, *index);
                bytes.push(0x10);
            }
        }
        for bound in source_parameter_range {
            native_optional_f64(bytes, bound.map(cadmpeg_ir::scalar::FiniteReal::get));
        }
        match data {
            cadmpeg_ir::geometry::procedural_curves::DeformableCurveData::VectorField {
                vectors,
                parameter_pairs,
            } => {
                native_i64(bytes, 8);
                for vector in vectors {
                    native_vector(bytes, [vector.x, vector.y, vector.z]);
                }
                native_count(
                    bytes,
                    parameter_pairs.len(),
                    "deformable parameter-pair count exceeds i64",
                )?;
                for pair in parameter_pairs {
                    native_f64(bytes, pair[0]);
                    native_f64(bytes, pair[1]);
                }
            }
            cadmpeg_ir::geometry::procedural_curves::DeformableCurveData::Mode3 {
                leading_vectors,
                leading_parameter,
                leading_flags,
                trailing_point,
                trailing_vectors,
                frame_parameter,
                frame_flags,
                parameters,
                trailing_flags,
                trailing_parameter,
                trailing_value,
            } => {
                native_i64(bytes, 3);
                for vector in leading_vectors {
                    native_vector(bytes, [vector.x, vector.y, vector.z]);
                }
                native_f64(bytes, *leading_parameter);
                for flag in leading_flags {
                    bytes.push(native_bool(*flag));
                }
                native_length_point(
                    bytes,
                    [trailing_point.x, trailing_point.y, trailing_point.z],
                );
                for vector in trailing_vectors {
                    native_vector(bytes, [vector.x, vector.y, vector.z]);
                }
                native_f64(bytes, *frame_parameter);
                for flag in frame_flags {
                    bytes.push(native_bool(*flag));
                }
                for parameter in parameters {
                    native_f64(bytes, *parameter);
                }
                for flag in trailing_flags {
                    bytes.push(native_bool(*flag));
                }
                native_f64(bytes, *trailing_parameter);
                native_i64(bytes, *trailing_value);
            }
        }
        bytes.push(0x10);
        return Ok(());
    }
    if let ProceduralCurveDefinition::Projection(definition_payload) = procedural.definition() {
        let context = definition_payload.context();
        let discontinuity_flag = definition_payload.discontinuity_flag();
        let source = definition_payload.source();
        let tail = definition_payload.tail();

        native_intcurve_scope(bytes, reversed, "proj_int_cur")?;
        native_intcurve_support_context(bytes, model, context, None)?;
        bytes.push(native_bool(*discontinuity_flag));
        native_carrier_curve(
            bytes,
            model,
            source,
            Some(context.parameter_range().endpoints()),
        )?;
        match tail {
            cadmpeg_ir::geometry::surface_curves::ProjectionTail::EarlyClose { flag } => {
                bytes.push(native_bool(*flag));
                bytes.push(0x10);
                native_curve_cache(bytes, procedural, solved_cache)?;
            }
            cadmpeg_ir::geometry::surface_curves::ProjectionTail::Ranged {
                flag,
                parameter_range,
                role,
            } => {
                bytes.push(native_bool(*flag));
                for value in parameter_range {
                    native_f64(bytes, value.get());
                }
                native_string(bytes, role.as_str())?;
                native_curve_cache(bytes, procedural, solved_cache)?;
                bytes.push(0x10);
            }
        }
        return Ok(());
    }
    if let ProceduralCurveDefinition::Compound(compound) = procedural.definition() {
        let parameters = compound.parameters();
        let components = compound.components();

        native_intcurve_scope(bytes, reversed, "comp_int_cur")?;
        native_count(
            bytes,
            parameters.len(),
            "compound parameter count exceeds i64",
        )?;
        for value in parameters {
            native_f64(bytes, value.get());
        }
        native_count(
            bytes,
            components.len(),
            "compound component count exceeds i64",
        )?;
        for item in components {
            native_f64(bytes, item.parameter.get());
        }
        bytes.push(0x0b);
        for (ordinal, component) in components.iter().enumerate() {
            let end = ordinal.checked_add(2_usize).ok_or_else(|| {
                CodecError::Malformed("compound component parameter index overflows usize".into())
            })?;
            let range = parameters
                .get(ordinal..end)
                .map(|range| [range[0].get(), range[1].get()]);
            native_carrier_curve(bytes, model, &component.component, range)?;
        }
        native_curve_cache(bytes, procedural, solved_cache)?;
        bytes.push(0x10);
        return Ok(());
    }
    if let ProceduralCurveDefinition::Intersection { context, asm, .. } = procedural.definition() {
        native_intcurve_scope(bytes, reversed, "int_int_cur")?;
        let discontinuity_flag = matches!(asm, Some(IntersectionAsm::DiscontinuityFlag(true)));
        let supports = intcurve_supports(model, context)?;
        let form = if let Some(IntersectionAsm::CacheFirst(form)) = asm {
            Some(form.to_raw())
        } else if (supports.into_iter().flatten())
            .any(|surface| helix_support(model, surface).is_some())
        {
            let fit_tolerance = procedural.cache_fit_tolerance().ok_or_else(|| {
                CodecError::NotImplemented(
                    "F3D intersection writing requires a fit tolerance on a helix surface support"
                        .into(),
                )
            })?;
            Some(cadmpeg_ir::geometry::surface_curves::CacheFirstCurveForm {
                revision: cadmpeg_ir::scalar::PositiveI64::try_from(1)
                    .map_err(CodecError::malformed)?,
                cache: cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::SolvedCache {
                    fit_tolerance,
                },
                support_bounds: [[None; 4]; 2],
                solved_range: context.parameter_range().endpoints().map(Some),
                extension: i64::from(discontinuity_flag),
            })
        } else {
            None
        };
        if let Some(form) = form {
            refuse_support_pcurve_intervals(context)?;
            native_cache_first_curve_context(bytes, model, context, &form, Some(solved_cache))?;
        } else {
            native_intcurve_support_context(bytes, model, context, None)?;
            bytes.push(native_bool(discontinuity_flag));
            native_curve_cache(bytes, procedural, solved_cache)?;
        }
        bytes.push(0x10);
        return Ok(());
    }
    if let ProceduralCurveDefinition::SurfaceCurve { family, .. } = procedural.definition() {
        let (name, context, tail) = match family {
            cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily::Blend { context, tail } => (
                "blend_int_cur",
                context,
                tail.as_ref().map(|value| (&value.form, value.flags, None)),
            ),
            cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily::SurfaceConstrained {
                context,
                tail,
            } => (
                "surf_int_cur",
                context,
                tail.as_ref().map(|value| (&value.form, value.flags, None)),
            ),
            cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily::Parametric {
                context,
                tail,
            } => (
                "par_int_cur",
                context,
                tail.as_ref()
                    .map(|value| (&value.form, value.flags.flag, value.flags.second_flag)),
            ),
            cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily::Skin { context, tail } => (
                "skin_int_cur",
                context,
                tail.as_ref().map(|value| (&value.form, value.flags, None)),
            ),
        };
        native_intcurve_scope(bytes, reversed, name)?;
        let cache_first = match tail {
            Some((tail, flag, second_flag)) => Some((tail.to_raw(), flag, second_flag)),
            None if context
                .sides()
                .iter()
                .any(|side| side.surface.is_none() || side.pcurve.is_none()) =>
            {
                refuse_support_pcurve_intervals(context)?;
                let parametric = matches!(
                    family,
                    cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily::Parametric { .. }
                );
                let fit_tolerance = procedural.cache_fit_tolerance().ok_or_else(|| {
                    CodecError::NotImplemented(
                        "F3D surface-curve writing requires a fit tolerance where a support slot is empty"
                            .into(),
                    )
                })?;
                Some((
                    cadmpeg_ir::geometry::surface_curves::CacheFirstCurveForm {
                        revision: cadmpeg_ir::scalar::PositiveI64::try_from(1)
                            .map_err(CodecError::malformed)?,
                        cache:
                            cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::SolvedCache {
                                fit_tolerance,
                            },
                        support_bounds: [[None; 4]; 2],
                        solved_range: context.parameter_range().endpoints().map(Some),
                        extension: 0,
                    },
                    parametric && context.sides()[0].pcurve.is_some(),
                    parametric.then_some(false),
                ))
            }
            None => None,
        };
        if let Some((form, flag, second_flag)) = cache_first {
            native_cache_first_curve_context(bytes, model, context, &form, Some(solved_cache))?;
            bytes.push(native_bool(flag));
            if let Some(second_flag) = second_flag {
                bytes.push(native_bool(second_flag));
            }
        } else {
            native_intcurve_support_context(bytes, model, context, None)?;
            native_curve_cache(bytes, procedural, solved_cache)?;
        }
        bytes.push(0x10);
        return Ok(());
    }
    if let ProceduralCurveDefinition::Silhouette(definition_payload) = procedural.definition() {
        let context = definition_payload.context();
        let cast_surface = definition_payload.cast_surface();
        let light_direction = definition_payload.light_direction();
        let (name, draft_factor) = match definition_payload.silhouette() {
            cadmpeg_ir::geometry::surface_curves::SilhouetteKind::Standard {} => {
                ("silh_int_cur", None)
            }
            cadmpeg_ir::geometry::surface_curves::SilhouetteKind::Parametric {} => {
                ("para_silh_int_cur", None)
            }
            cadmpeg_ir::geometry::surface_curves::SilhouetteKind::Taper { draft_factor } => {
                ("taper_silh_int_cur", Some(draft_factor.get()))
            }
        };
        let cast_surface = model.surface(cast_surface)?;
        native_intcurve_scope(bytes, reversed, name)?;
        native_intcurve_support_context(bytes, model, context, None)?;
        native_embedded_surface(bytes, &cast_surface.geometry)?;
        native_vector(
            bytes,
            [light_direction.x, light_direction.y, light_direction.z],
        );
        if let Some(draft_factor) = draft_factor {
            native_f64(bytes, draft_factor);
        }
        native_curve_cache(bytes, procedural, solved_cache)?;
        bytes.push(0x10);
        return Ok(());
    }
    if let ProceduralCurveDefinition::SurfaceOffset(definition_payload) = procedural.definition() {
        let context = definition_payload.context();
        let discontinuity_flag = definition_payload.discontinuity_flag();
        let base_u_range = definition_payload.base_u_range();
        let base_v_range = definition_payload.base_v_range();
        let base = definition_payload.base();
        let base_range = definition_payload.base_range();
        let base_endpoints = definition_payload.base_endpoints();
        let cache_first = definition_payload
            .cache_first()
            .map(cadmpeg_ir::geometry::surface_curves::CacheFirstCurveForm::to_raw);
        let distance = definition_payload.distance();
        let shift = definition_payload.shift();
        let scale = definition_payload.scale();
        native_intcurve_scope(bytes, reversed, "off_surf_int_cur")?;
        if let Some(form) = &cache_first {
            native_cache_first_curve_context(bytes, model, context, form, Some(solved_cache))?;
            for range in [base_u_range, base_v_range] {
                for value in range.endpoints() {
                    native_optional_f64(bytes, Some(value));
                }
            }
            native_carrier_curve(bytes, model, base, Some(base_range.endpoints()))?;
            for value in base_endpoints {
                native_optional_f64(bytes, value.map(cadmpeg_ir::scalar::FiniteReal::get));
            }
            for value in base_range.endpoints() {
                native_optional_f64(bytes, Some(value));
            }
            native_f64(bytes, distance.get() / LEN_TO_MM);
            native_f64(bytes, shift.get());
            native_f64(bytes, scale.get());
        } else {
            native_intcurve_support_context(bytes, model, context, None)?;
            bytes.push(native_bool(*discontinuity_flag));
            for range in [base_u_range, base_v_range] {
                for value in range.endpoints() {
                    native_f64(bytes, value);
                }
            }
            native_carrier_curve(bytes, model, base, Some(base_range.endpoints()))?;
            for value in base_range.endpoints() {
                native_f64(bytes, value);
            }
            native_f64(bytes, distance.get() / LEN_TO_MM);
            native_f64(bytes, shift.get());
            native_f64(bytes, scale.get());
            native_curve_cache(bytes, procedural, solved_cache)?;
        }
        bytes.push(0x10);
        return Ok(());
    }
    if let ProceduralCurveDefinition::Spring(definition_payload) = procedural.definition() {
        let layout = &definition_payload.layout().to_raw();
        let direction = definition_payload.direction();

        native_intcurve_scope(bytes, reversed, "spring_int_cur")?;
        let (
            supports,
            first_pcurve,
            second_pcurve,
            parameter_range,
            discontinuities,
            discontinuity_flag,
        ) = match layout {
            cadmpeg_ir::geometry::surface_curves::SpringLayout::ContextFirst {
                supports,
                first_pcurve,
                second_pcurve,
                parameter_range,
                discontinuities,
                discontinuity_flag,
                ..
            } => (
                supports,
                first_pcurve,
                second_pcurve,
                parameter_range,
                discontinuities,
                discontinuity_flag,
            ),
            cadmpeg_ir::geometry::surface_curves::SpringLayout::CacheFirst { context, form } => {
                native_cache_first_curve_context(bytes, model, context, form, Some(solved_cache))?;
                native_enum(bytes, *direction);
                bytes.push(0x10);
                return Ok(());
            }
        };
        let mut charts = [None; 2];
        for (support, chart) in supports.iter().zip(&mut charts) {
            match support {
                cadmpeg_ir::geometry::surface_curves::SpringSupport::Surface(surface) => {
                    let surface = &model.surface(surface)?.geometry;
                    native_embedded_surface(bytes, surface)?;
                    *chart = Some(surface);
                }
                cadmpeg_ir::geometry::surface_curves::SpringSupport::Ranges(ranges) => {
                    native_ident(bytes, "null_surface")?;
                    for value in ranges.iter().flatten() {
                        native_f64(bytes, *value);
                    }
                }
            }
        }
        match first_pcurve.as_ref() {
            cadmpeg_ir::geometry::surface_curves::SpringPcurve::Pcurve(pcurve) => {
                native_optional_pcurve(bytes, charts[0], Some(pcurve))?;
            }
            cadmpeg_ir::geometry::surface_curves::SpringPcurve::Range(range) => {
                native_ident(bytes, "nullbs")?;
                for value in range {
                    native_f64(bytes, *value);
                }
            }
        }
        native_optional_pcurve(bytes, charts[1], second_pcurve.as_ref())?;
        for value in parameter_range {
            native_f64(bytes, *value);
        }
        for discontinuities in discontinuities {
            native_count(
                bytes,
                discontinuities.len(),
                "discontinuity count exceeds i64",
            )?;
            for value in discontinuities {
                native_f64(bytes, *value);
            }
        }
        bytes.push(native_bool(*discontinuity_flag));
        native_enum(bytes, *direction);
        native_curve_cache(bytes, procedural, solved_cache)?;
        bytes.push(0x10);
        return Ok(());
    }
    if let ProceduralCurveDefinition::ThreeSurfaceIntersection(definition_payload) =
        procedural.definition()
    {
        let context = definition_payload.context();
        let selector = definition_payload.selector();
        let third = definition_payload.third();

        let surface_id = third.surface.as_ref().ok_or_else(|| {
            CodecError::NotImplemented(
                "source-less F3D sss_int_cur requires a third support surface".into(),
            )
        })?;
        let surface = model.surface(surface_id)?;
        let pcurve = third.pcurve.as_ref().ok_or_else(|| {
            CodecError::NotImplemented(
                "source-less F3D sss_int_cur requires a third support pcurve".into(),
            )
        })?;
        native_intcurve_scope(bytes, reversed, "sss_int_cur")?;
        native_intcurve_support_context(bytes, model, context, None)?;
        native_i64(bytes, *selector);
        native_embedded_surface(bytes, &surface.geometry)?;
        let pcurve = native_support_pcurve(&surface.geometry, &pcurve.geometry)?;
        native_nurbs_pcurve_payload(bytes, &pcurve)?;
        native_curve_cache(bytes, procedural, solved_cache)?;
        bytes.push(0x10);
        return Ok(());
    }
    if let ProceduralCurveDefinition::TwoSidedOffset(definition_payload) = procedural.definition() {
        let context = definition_payload.context();
        let discontinuity_flag = definition_payload.discontinuity_flag();
        let offsets = definition_payload.offsets();
        native_intcurve_scope(bytes, reversed, "off_int_cur")?;
        native_intcurve_support_context(bytes, model, context, None)?;
        bytes.push(native_bool(*discontinuity_flag));
        for offset in offsets.get() {
            native_f64(bytes, offset / LEN_TO_MM);
        }
        native_curve_cache(bytes, procedural, solved_cache)?;
        bytes.push(0x10);
        return Ok(());
    }
    if let ProceduralCurveDefinition::VectorOffset(definition_payload) = procedural.definition() {
        let source = definition_payload.source();
        let parameter_range = definition_payload.parameter_range();
        let offset = definition_payload.offset();
        let roles = definition_payload.roles();
        native_intcurve_scope(bytes, reversed, "offset_int_cur")?;
        bytes.push(0x0b);
        native_carrier_curve(bytes, model, source, Some(parameter_range.endpoints()))?;
        native_f64(bytes, parameter_range.endpoints()[0]);
        native_f64(bytes, parameter_range.endpoints()[1]);
        native_vector(
            bytes,
            [
                offset.x / LEN_TO_MM,
                offset.y / LEN_TO_MM,
                offset.z / LEN_TO_MM,
            ],
        );
        native_string(bytes, "source")?;
        native_i64(bytes, roles.source);
        native_string(bytes, "offset")?;
        native_i64(bytes, roles.offset);
        native_curve_cache(bytes, procedural, solved_cache)?;
        bytes.push(0x10);
        return Ok(());
    }
    if let ProceduralCurveDefinition::Subset(definition_payload) = procedural.definition() {
        let source = definition_payload.source();
        let parameter_range = definition_payload.parameter_range();
        native_intcurve_scope(bytes, reversed, "subset_int_cur")?;
        native_carrier_curve(bytes, model, source, Some(parameter_range.endpoints()))?;
        native_f64(bytes, parameter_range.endpoints()[0]);
        native_f64(bytes, parameter_range.endpoints()[1]);
        native_curve_cache(bytes, procedural, solved_cache)?;
        bytes.push(0x10);
        return Ok(());
    }
    let helix = match procedural.definition() {
        ProceduralCurveDefinition::Helix(helix) => helix,
        ProceduralCurveDefinition::Offset(_) | ProceduralCurveDefinition::SpatialOffset(_) => {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D offset curve {} lacks a defined native offset-law grammar",
                procedural.id
            )));
        }
        ProceduralCurveDefinition::BlendSpine { .. } => {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D blend-spine curve {} lacks its native blend construction",
                procedural.id
            )));
        }
        ProceduralCurveDefinition::Exact { .. }
        | ProceduralCurveDefinition::Law { .. }
        | ProceduralCurveDefinition::Compound(_)
        | ProceduralCurveDefinition::Intersection { .. }
        | ProceduralCurveDefinition::TolerantIntersection { .. }
        | ProceduralCurveDefinition::ThreeSurfaceIntersection(..)
        | ProceduralCurveDefinition::SurfaceCurve { .. }
        | ProceduralCurveDefinition::Silhouette { .. }
        | ProceduralCurveDefinition::SurfaceOffset(_)
        | ProceduralCurveDefinition::Spring(..)
        | ProceduralCurveDefinition::Deformable(_)
        | ProceduralCurveDefinition::Projection(..)
        | ProceduralCurveDefinition::TwoSidedOffset(_)
        | ProceduralCurveDefinition::VectorOffset(_)
        | ProceduralCurveDefinition::Subset(_)
        | ProceduralCurveDefinition::Replica { .. }
        | ProceduralCurveDefinition::Unknown { .. } => {
            return Err(CodecError::NotImplemented(format!(
                "source-less F3D procedural curve {} has no native helix grammar",
                procedural.id
            )));
        }
    };
    native_intcurve_base(bytes, reversed)?;
    bytes.push(0x0f);
    native_helix_fields(bytes, helix)?;
    native_curve_cache(bytes, procedural, solved_cache)?;
    bytes.push(0x10);
    Ok(())
}

fn native_embedded_cacheless_helix(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    curve: &Curve,
) -> Result<(), CodecError> {
    let Some(ProceduralCurveDefinition::Helix(helix)) = model
        .curve_construction(curve)?
        .map(ProceduralCurve::definition)
    else {
        return Err(CodecError::NotImplemented(format!(
            "source-less F3D cannot serialize embedded cacheless curve {}",
            curve.id
        )));
    };
    native_ident(bytes, "intcurve")?;
    bytes.push(native_bool(false));
    native_helix_scope(bytes, helix)
}

fn native_helix_scope(
    bytes: &mut Vec<u8>,
    helix: &cadmpeg_ir::geometry::helix::HelixCurveConstruction,
) -> Result<(), CodecError> {
    bytes.push(0x0f);
    native_helix_fields(bytes, helix)?;
    bytes.push(0x10);
    Ok(())
}

fn native_helix_fields(
    bytes: &mut Vec<u8>,
    helix_payload: &cadmpeg_ir::geometry::helix::HelixCurveConstruction,
) -> Result<(), CodecError> {
    native_ident(bytes, "helix_int_cur")?;
    for value in *helix_payload.angle_range() {
        native_optional_f64(bytes, Some(value));
    }
    let frame = HelixFrame {
        center: helix_payload.center().get(),
        major: helix_payload.major().get(),
        minor: helix_payload.minor().get(),
        pitch: helix_payload.pitch().get(),
        axis: helix_payload.axis().get(),
    };
    native_helix_frame(bytes, &frame, helix_payload.apex_factor());
    Ok(())
}

fn native_helix_frame(bytes: &mut Vec<u8>, frame: &HelixFrame, apex_factor: FiniteReal) {
    let center = frame.center;
    native_length_point(bytes, [center.x, center.y, center.z]);
    for vector in [frame.major, frame.minor, frame.pitch] {
        native_length_point(bytes, [vector.x, vector.y, vector.z]);
    }
    native_f64(bytes, apex_factor.get());
    native_vector(bytes, [frame.axis.x, frame.axis.y, frame.axis.z]);
}

pub(super) fn native_analytic_surface(
    bytes: &mut Vec<u8>,
    geometry: &SolvedSurfaceGeometry,
    head: fn(&mut Vec<u8>, &str) -> Result<(), CodecError>,
    bounds: Option<&[Option<f64>; 4]>,
) -> Result<bool, CodecError> {
    let cone = |bytes: &mut Vec<u8>,
                origin: Point3,
                frame: &OrthonormalFrame3,
                radius: f64,
                ratio: f64,
                half_angle: f64| {
        let axis = frame.axis().as_raw();
        let reference = frame.reference().as_raw();
        let (origin, axis, scaled_ref, ratio, sine, cosine, scaled_radius) =
            crate::writer::primitives::cone_record_fields(
                [origin.x, origin.y, origin.z],
                [axis.x, axis.y, axis.z],
                [reference.x, reference.y, reference.z],
                radius,
                ratio,
                half_angle,
                [1.0, 1.0],
            );
        head(bytes, "cone")?;
        native_point(bytes, origin);
        native_vector(bytes, axis);
        native_vector(bytes, scaled_ref);
        native_f64(bytes, ratio);
        bytes.extend_from_slice(&[0x0b, 0x0b]);
        native_f64(bytes, sine);
        native_f64(bytes, cosine);
        native_f64(bytes, scaled_radius);
        Ok::<(), CodecError>(())
    };
    match geometry {
        SolvedSurfaceGeometry::Plane(plane) => {
            let origin = plane.origin().get();
            let normal = plane.frame().axis().as_raw();
            let u_axis = plane.frame().reference().as_raw();
            let (origin, normal, u_axis) = crate::writer::primitives::plane_record_fields(
                [origin.x, origin.y, origin.z],
                [normal.x, normal.y, normal.z],
                [u_axis.x, u_axis.y, u_axis.z],
                1.0,
            );
            head(bytes, "plane")?;
            native_point(bytes, origin);
            native_vector(bytes, normal);
            native_vector(bytes, u_axis);
        }
        SolvedSurfaceGeometry::Cylinder(cylinder) => cone(
            bytes,
            cylinder.origin().get(),
            cylinder.frame(),
            cylinder.radius().get(),
            1.0,
            0.0,
        )?,
        SolvedSurfaceGeometry::Cone(surface) => cone(
            bytes,
            surface.origin().get(),
            surface.frame(),
            surface.radius().get(),
            surface.ratio().get(),
            surface.half_angle().get(),
        )?,
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let center = sphere.center().get();
            let axis = sphere.frame().axis().as_raw();
            let reference = sphere.frame().reference().as_raw();
            let (center, radius, reference, axis) = crate::writer::primitives::sphere_record_fields(
                [center.x, center.y, center.z],
                [axis.x, axis.y, axis.z],
                [reference.x, reference.y, reference.z],
                sphere.radius().get(),
            );
            head(bytes, "sphere")?;
            native_point(bytes, center);
            native_f64(bytes, radius);
            native_vector(bytes, reference);
            native_vector(bytes, axis);
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            let center = torus.center().get();
            let axis = torus.frame().axis().as_raw();
            let reference = torus.frame().reference().as_raw();
            let (center, axis, major, minor, reference) =
                crate::writer::primitives::torus_record_fields(
                    [center.x, center.y, center.z],
                    [axis.x, axis.y, axis.z],
                    [reference.x, reference.y, reference.z],
                    torus.major_radius().get(),
                    torus.minor_radius().get(),
                );
            head(bytes, "torus")?;
            native_point(bytes, center);
            native_vector(bytes, axis);
            native_f64(bytes, major);
            native_f64(bytes, minor);
            native_vector(bytes, reference);
        }
        SolvedSurfaceGeometry::Nurbs(_)
        | SolvedSurfaceGeometry::Unknown { .. }
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Transformed(_) => return Ok(false),
    }
    bytes.push(native_bool(false));
    match bounds {
        Some(bounds) => {
            for bound in bounds {
                native_optional_f64(bytes, *bound);
            }
        }
        None if matches!(geometry, SolvedSurfaceGeometry::Plane(_)) => {}
        None => bytes.extend_from_slice(&[0x0b; 4]),
    }
    Ok(true)
}

fn native_helix_surface_subtype(
    bytes: &mut Vec<u8>,
    construction: &HelixSurfaceConstruction,
) -> Result<(), CodecError> {
    let angle_range = *construction.angle_range();
    let dimension_range = *construction.dimension_range();
    let path = construction.path();
    let profile = *construction.profile();
    let path_angle_range = *path.angle_range();
    bytes.push(0x0f);
    let circular = matches!(profile, HelixSurfaceProfile::Circle(_));
    native_ident(
        bytes,
        if circular {
            "helix_spl_circ"
        } else {
            "helix_spl_line"
        },
    )?;
    for value in angle_range {
        native_f64(bytes, value);
    }
    for value in dimension_range {
        native_f64(bytes, value);
    }
    if let HelixSurfaceProfile::Circle(circle) = profile {
        native_f64(bytes, circle.angle().get());
    }
    for value in path_angle_range {
        native_f64(bytes, value);
    }
    let frame = HelixFrame {
        center: path.center().get(),
        major: path.major().get(),
        minor: path.minor().get(),
        pitch: path.pitch().get(),
        axis: path.axis().get(),
    };
    native_helix_frame(bytes, &frame, path.apex_factor());
    for sentinel in ["null_surface", "null_surface", "nullbs", "nullbs"] {
        native_ident(bytes, sentinel)?;
    }
    match profile {
        HelixSurfaceProfile::Circle(circle) => {
            native_f64(bytes, circle.radius().get() / LEN_TO_MM);
        }
        HelixSurfaceProfile::Line(line) => {
            let direction = line.direction();
            native_point(bytes, [direction.x, direction.y, direction.z / LEN_TO_MM]);
        }
    }
    bytes.push(0x10);
    Ok(())
}

fn native_helix_support_field(
    bytes: &mut Vec<u8>,
    construction: &HelixSurfaceConstruction,
    bounds: &[Option<f64>; 4],
) -> Result<(), CodecError> {
    native_ident(bytes, "spline")?;
    bytes.push(native_bool(false));
    native_helix_surface_subtype(bytes, construction)?;
    for bound in bounds {
        native_optional_f64(bytes, *bound);
    }
    Ok(())
}

fn helix_support<'a>(
    model: &Carriers<'a>,
    surface: &Surface,
) -> Option<&'a HelixSurfaceConstruction> {
    if surface.geometry.solved().is_some() {
        return None;
    }
    match model.surface_construction(surface).ok()??.definition() {
        ProceduralSurfaceDefinition::Helix { construction } if construction.chart_is_settled() => {
            Some(construction)
        }
        _ => None,
    }
}

fn native_embedded_surface(
    bytes: &mut Vec<u8>,
    geometry: &SurfaceGeometry,
) -> Result<(), CodecError> {
    let Some(geometry) = geometry.solved() else {
        return Err(CodecError::NotImplemented(
            "a carrier with no solved geometry is no embeddable analytic or spline support".into(),
        ));
    };
    if native_analytic_surface(bytes, geometry, native_ident, None)? {
        return Ok(());
    }
    let unsupported = match geometry {
        SolvedSurfaceGeometry::Nurbs(surface) => {
            native_ident(bytes, "spline")?;
            return native_nurbs_surface(bytes, surface);
        }
        SolvedSurfaceGeometry::Polygonal(_) => {
            "source-less F3D embedded polygonal support surfaces are unsupported"
        }
        SolvedSurfaceGeometry::Transformed(_) => {
            "source-less F3D embedded transformed support surfaces are unsupported"
        }
        _ => "source-less F3D embedded procedural or unknown support surfaces are unsupported",
    };
    Err(CodecError::NotImplemented(unsupported.into()))
}

pub(in crate::writer) fn native_support_pcurve(
    geometry: &SurfaceGeometry,
    pcurve: &PcurveGeometry,
) -> Result<PcurveNurbs, CodecError> {
    native_support_pcurve_for_range(geometry, pcurve, [0.0, 1.0])
}

fn native_support_pcurve_with_offset(
    support: &SurfaceGeometry,
    geometry: &PcurveGeometry,
    offset: [f64; 2],
    domain: &PcurveDomain,
) -> Result<PcurveNurbs, CodecError> {
    let mut native =
        native_support_pcurve_for_range(support, domain.geometry(geometry), domain.range())?;
    native.try_map_control_points(|_, point| {
        let point = point.get();
        cadmpeg_ir::scalar::FinitePoint2::new(Point2::new(point.u - offset[0], point.v - offset[1]))
            .ok_or_else(|| CodecError::malformed("pcurve UV offset subtraction overflows"))
    })?;
    domain.place(native)
}

fn native_support_pcurve_for_range(
    geometry: &SurfaceGeometry,
    pcurve: &PcurveGeometry,
    range: [f64; 2],
) -> Result<PcurveNurbs, CodecError> {
    let native = native_pcurve_geometry(pcurve, range)?;
    let chart = match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => Some(NativeChart::Plane {
            reverse_v: false,
            scale: 1.0,
        }),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => {
            NativeChart::cone(1.0, cylinder_surface.radius().get() / LEN_TO_MM, false)
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) => NativeChart::cone(
            cone_surface.half_angle().get().cos(),
            cone_surface.radius().get() / LEN_TO_MM,
            false,
        ),
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Sphere(_) | SolvedSurfaceGeometry::Torus(_),
        ) => Some(NativeChart::LatitudeFirst { reverse_v: false }),
        _ => return Ok(native.into_owned()),
    };
    let chart = chart.ok_or_else(|| {
        CodecError::NotImplemented(
            "intcurve support has an invalid cone axial parameter scale".into(),
        )
    })?;
    let mut poles = native.pole_rows().to_raw();
    poles.edit_points(|point| {
        let frame = match geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface))
                if sphere_surface.radius().get() < 0.0 =>
            {
                Point2::new(point.u - std::f64::consts::PI, -point.v)
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface))
                if torus_surface.parameter_frame_reversed() =>
            {
                let standard = Point2::new(
                    point.u + std::f64::consts::PI,
                    std::f64::consts::PI - point.v,
                );
                if torus_surface.minor_radius().get() < 0.0 {
                    Point2::new(standard.u, standard.v - std::f64::consts::PI)
                } else {
                    standard
                }
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface))
                if torus_surface.minor_radius().get() < 0.0 =>
            {
                Point2::new(point.u, point.v - std::f64::consts::PI)
            }
            _ => *point,
        };
        *point = chart.native_point(frame);
        Ok(())
    })?;
    PcurveNurbs::new(
        native.degree(),
        native.knots().to_vec(),
        poles,
        native.periodic(),
    )
    .map_err(|error| CodecError::NotImplemented(error.to_string()))
}

#[cfg(test)]
mod variable_blend_value_tests {
    use super::native_variable_blend_value;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
    use cadmpeg_ir::geometry::variable_blends::{
        VariableBlendTerminal, VariableBlendValue, VariableBlendValuePayload,
    };
    use cadmpeg_ir::math::Point2;

    fn functional(terminal: Option<VariableBlendTerminal>) -> VariableBlendValuePayload {
        VariableBlendValuePayload::Functional {
            discriminator: 0,
            parameter: 0.0,
            radius: 1.0,
            function: PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![Point2::new(1.0, 0.0), Point2::new(2.0, 1.0)],
                    None,
                    false,
                )
                .expect("valid radius function"),
            },
            terminal,
        }
    }

    fn value(payload: VariableBlendValuePayload) -> VariableBlendValue {
        VariableBlendValue {
            modern_flag: false,
            calibrated: 0,
            payload,
        }
    }

    fn constant(nested: VariableBlendValue) -> VariableBlendValue {
        value(VariableBlendValuePayload::Constant {
            discriminator: 0,
            parameters: [0.0, 1.0],
            radius: 1.0,
            variable_chamfer: 0,
            chamfer_type: 0,
            nested: Box::new(nested),
        })
    }

    fn write(value: &VariableBlendValue, followed_by_law: bool) -> Result<Vec<u8>, CodecError> {
        let mut bytes = Vec::new();
        native_variable_blend_value(&mut bytes, value, followed_by_law, 0).map(|()| bytes)
    }

    #[test]
    fn functional_value_without_terminal_is_refused_before_another_law() {
        let bare = value(functional(None));
        for case in [bare.clone(), constant(bare)] {
            assert!(write(&case, false).is_ok());
            let error = write(&case, true).expect_err("a law follows the value");
            assert!(matches!(error, CodecError::NotImplemented(_)), "{error}");
        }
    }
}

#[cfg(test)]
mod pcurve_chart_tests {
    use super::native_support_pcurve;
    use cadmpeg_ir::geometry::{pcurve::PcurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::math::{Point3, Vector3};

    #[test]
    fn generated_spring_with_overflowing_pcurve_poles_writes_its_solved_curve() {
        use cadmpeg_ir::codec::{Codec, DecodeOptions};
        use cadmpeg_ir::geometry::pcurve::LinePcurve;
        use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
        use cadmpeg_ir::geometry::surface_curves::{SpringLayout, SpringPcurve};
        use std::io::Cursor;

        let decoded = crate::F3dCodec
            .decode(
                &mut Cursor::new(crate::test_support::zip_fixture::f3d_with_smbh(
                    &crate::test_support::smbh_curves_fixture::synthetic_geometry_with_null_support_spring_smbh(),
                )),
                &DecodeOptions::default(),
            )
            .expect("spring fixture decode");
        let (mut target, _, _) = decoded.into_parts();
        target.source = None;
        target.native = cadmpeg_ir::native::Native::default();

        for (origin, direction) in [(1.0, 2.0), (f64::MAX, f64::MAX)] {
            target.geometry.procedural_curves[0].edit_definition(|definition| {
                let ProceduralCurveDefinition::Spring(payload) = definition else {
                    panic!("fixture must retain its spring construction");
                };
                let mut layout = payload.layout().to_raw();
                let SpringLayout::ContextFirst { first_pcurve, .. } = &mut layout else {
                    panic!("fixture must retain its context-first spring layout");
                };
                **first_pcurve = SpringPcurve::Pcurve(PcurveGeometry::Line(
                    LinePcurve::try_new(Point2::new(origin, 0.0), Point2::new(direction, 0.0))
                        .expect("finite nonzero line parameters"),
                ));
                *payload = cadmpeg_ir::geometry::curve_payloads::SpringCurvePayload::try_new(
                    layout,
                    *payload.direction(),
                )
                .expect("line pcurve is an admitted spring input");
            });
            let mut output = vec![0x93, 0x2a];
            let generated = crate::writer::generate::write_new(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                &target,
                cadmpeg_ir::codec::write::MissingStateForm::GeometryTrue,
                &mut output,
            )
            .expect("a spring whose construction cannot be written still writes");
            crate::F3dCodec
                .decode(&mut Cursor::new(&output[2..]), &DecodeOptions::default())
                .expect("the written file decodes");
            let reduced = generated.losses.iter().any(|loss| {
                loss.code == crate::loss::F3dLossCode::WriterProceduralReduced.kind()
                    && loss.message.contains("control_points")
            });
            assert_eq!(reduced, origin != 1.0, "{:?}", generated.losses);
        }
    }

    #[test]
    fn writer_native_support_pcurves_follow_the_native_charts() {
        use cadmpeg_ir::geometry::analytic::{
            ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface,
        };
        let origin = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let neutral = [Point2::new(1.25, 15.0), Point2::new(2.5, -3.0)];
        let pcurve = PcurveGeometry::Nurbs {
            nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                neutral.to_vec(),
                None,
                false,
            )
            .expect("valid test pcurve"),
        };
        let solved = |geometry| SurfaceGeometry::Solved(geometry);
        let mut cases = vec![
            (
                solved(SolvedSurfaceGeometry::Plane(
                    PlaneSurface::try_new(origin, axis, reference).unwrap(),
                )),
                neutral.map(|p| {
                    Point2::new(
                        p.u / crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE,
                        p.v / crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE,
                    )
                }),
            ),
            (
                solved(SolvedSurfaceGeometry::Cylinder(
                    CylinderSurface::try_new(origin, axis, reference, 12.0).unwrap(),
                )),
                neutral.map(|p| Point2::new(p.v / 12.0, p.u)),
            ),
            (
                solved(SolvedSurfaceGeometry::Sphere(
                    SphereSurface::try_new(origin, axis, reference, 12.0).unwrap(),
                )),
                neutral.map(|p| Point2::new(p.v, p.u)),
            ),
            (
                solved(SolvedSurfaceGeometry::Sphere(
                    SphereSurface::try_new(origin, axis, reference, -12.0).unwrap(),
                )),
                neutral.map(|p| Point2::new(-p.v, p.u - std::f64::consts::PI)),
            ),
            (
                solved(SolvedSurfaceGeometry::Torus(
                    TorusSurface::try_new(origin, axis, reference, 12.0, 3.0).unwrap(),
                )),
                neutral.map(|p| Point2::new(p.v, p.u)),
            ),
            (
                solved(SolvedSurfaceGeometry::Torus(
                    TorusSurface::try_new(origin, axis, reference, 12.0, -3.0).unwrap(),
                )),
                neutral.map(|p| Point2::new(p.v - std::f64::consts::PI, p.u)),
            ),
        ];
        for (minor, latitude) in [(3.0, 0.0), (-3.0, std::f64::consts::PI)] {
            let standard = TorusSurface::try_new(origin, axis, reference, 12.0, minor).unwrap();
            cases.push((
                solved(SolvedSurfaceGeometry::Torus(
                    TorusSurface::with_parameter_frame_reversed(
                        standard.center(),
                        *standard.frame(),
                        standard.major_radius(),
                        standard.minor_radius(),
                        true,
                    ),
                )),
                neutral.map(|p| {
                    Point2::new(
                        std::f64::consts::PI - p.v - latitude,
                        p.u + std::f64::consts::PI,
                    )
                }),
            ));
        }
        for half_angle in [0.5_f64, -0.5] {
            cases.push((
                solved(SolvedSurfaceGeometry::Cone(
                    ConeSurface::try_new(origin, axis, reference, 12.0, 1.0, half_angle).unwrap(),
                )),
                neutral.map(|p| Point2::new(p.v / (12.0 * half_angle.cos()), p.u)),
            ));
        }
        for (support, expected) in cases {
            let nurbs = native_support_pcurve(&support, &pcurve).expect("native support chart");
            for (point, expected) in nurbs.control_points().into_iter().zip(expected) {
                let point = point.get();
                assert!(
                    (point.u - expected.u).abs() <= f64::EPSILON * 16.0
                        && (point.v - expected.v).abs() <= f64::EPSILON * 16.0,
                    "{support:?}: {point:?} != {expected:?}"
                );
            }
        }
    }

    #[test]
    fn conic_pcurve_converts_to_exact_rational_nurbs() {
        use cadmpeg_ir::geometry::pcurve::{CirclePcurve, PcurveGeometry, PcurveNurbsPoles};
        let circle = PcurveGeometry::Circle(
            CirclePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(0.0, 1.0),
                2.0,
            )
            .unwrap(),
        );
        let nurbs = super::native_pcurve_geometry(&circle, [0.0, std::f64::consts::TAU])
            .expect("circle pcurve should convert to exact rational NURBS");
        assert!(nurbs.degree() >= 2);
        assert!(matches!(
            nurbs.pole_rows(),
            PcurveNurbsPoles::Rational { .. }
        ));
    }

    #[test]
    fn line_pcurve_uses_requested_parameter_range_as_knot_domain() {
        use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
        let line = PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(1.0, 2.0), Point2::new(3.0, 0.0)).unwrap(),
        );
        let nurbs = super::native_pcurve_geometry(&line, [0.0, 10.0])
            .expect("line pcurve should convert over [0, 10]");
        assert_eq!(nurbs.degree(), 1);
        assert_eq!(nurbs.knots().as_slice(), &[0.0, 0.0, 10.0, 10.0]);
        let poles = nurbs.pole_rows().raw_points();
        assert_eq!(poles, vec![Point2::new(1.0, 2.0), Point2::new(31.0, 2.0)]);
    }
}

fn refuse_support_pcurve_intervals(context: &IntcurveSupportContext) -> Result<(), CodecError> {
    if context
        .sides()
        .iter()
        .any(|side| side.pcurve_parameter_range().is_some())
    {
        return Err(CodecError::NotImplemented(
            "F3D intcurve writing does not encode independent support-pcurve parameter intervals"
                .into(),
        ));
    }
    Ok(())
}

/// The support surface of each side of `context`.
fn intcurve_supports<'a>(
    model: &Carriers<'a>,
    context: &IntcurveSupportContext,
) -> Result<[Option<&'a Surface>; 2], CodecError> {
    let [first, second] = context.sides().each_ref().map(|side| {
        side.surface
            .as_ref()
            .map(|surface| model.surface(surface))
            .transpose()
    });
    Ok([first?, second?])
}

fn native_intcurve_pcurves(
    bytes: &mut Vec<u8>,
    context: &IntcurveSupportContext,
    supports: [Option<&Surface>; 2],
) -> Result<(), CodecError> {
    for (side, support) in context.sides().iter().zip(supports) {
        native_optional_pcurve(
            bytes,
            support.map(|surface| &surface.geometry),
            side.pcurve.as_ref().map(|pcurve| &pcurve.geometry),
        )?;
    }
    Ok(())
}

/// Write two support surfaces, two parameter curves, the parameter interval and
/// three discontinuity arrays. A stamped record states the interval as the
/// optional bounds `stamped`.
fn native_intcurve_support_context(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    context: &IntcurveSupportContext,
    stamped: Option<[Option<FiniteReal>; 2]>,
) -> Result<(), CodecError> {
    refuse_support_pcurve_intervals(context)?;
    let supports = intcurve_supports(model, context)?;
    for support in supports {
        match support {
            Some(surface) => native_embedded_surface(bytes, &surface.geometry)?,
            None => native_ident(bytes, "null_surface")?,
        }
    }
    native_intcurve_pcurves(bytes, context, supports)?;
    match stamped {
        Some(bounds) => {
            for bound in bounds {
                native_optional_f64(bytes, bound.map(FiniteReal::get));
            }
        }
        None => {
            for value in context.parameter_range().endpoints() {
                native_f64(bytes, value);
            }
        }
    }
    write_intcurve_discontinuities(bytes, context.discontinuities())
}

fn write_intcurve_discontinuities(
    bytes: &mut Vec<u8>,
    lanes: Option<&[Vec<cadmpeg_ir::scalar::FiniteReal>; 3]>,
) -> Result<(), CodecError> {
    let empty = [Vec::new(), Vec::new(), Vec::new()];
    for discontinuities in lanes.unwrap_or(&empty) {
        native_counted_f64s(
            bytes,
            discontinuities.iter().map(|value| value.get()),
            "discontinuity count exceeds i64",
        )?;
    }
    Ok(())
}

fn native_offset_support(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    support: &cadmpeg_ir::geometry::Surface,
    bounds: &[Option<f64>; 4],
    negated_normal: bool,
) -> Result<(), CodecError> {
    let linear = helix_support(model, support)
        .filter(|construction| matches!(construction.profile(), HelixSurfaceProfile::Line(_)));
    let Some(construction) = linear else {
        return native_embedded_surface_with_bounds(bytes, &support.geometry, bounds);
    };
    if negated_normal {
        return Err(CodecError::NotImplemented(
            "F3D offset writing over a helix surface support requires a false first boolean".into(),
        ));
    }
    native_helix_support_field(bytes, construction, bounds)
}

fn native_embedded_surface_with_bounds(
    bytes: &mut Vec<u8>,
    geometry: &SurfaceGeometry,
    bounds: &[Option<f64>; 4],
) -> Result<(), CodecError> {
    if let Some(solved) = geometry.solved() {
        if native_analytic_surface(bytes, solved, native_ident, Some(bounds))? {
            return Ok(());
        }
    }
    native_embedded_surface(bytes, geometry)?;
    for bound in bounds {
        native_optional_f64(bytes, *bound);
    }
    Ok(())
}

fn native_revision_surface_tail<F: Default>(
    bytes: &mut Vec<u8>,
    carrier: &str,
    form: &cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm<F>,
    solved_cache: Option<&cadmpeg_ir::geometry::nurbs::NurbsSurface>,
) -> Result<(), CodecError> {
    native_revision_tail_head(bytes, carrier, &form.cache, solved_cache)?;
    native_revision_tail_discontinuities(bytes, &form.discontinuities)?;
    bytes.push(native_bool(form.tail_flag));
    for flag in &form.trailing_flags {
        bytes.push(native_bool(*flag));
    }
    Ok(())
}

fn require_carrier_field<T>(value: Option<T>, carrier: &str, field: &str) -> Result<T, CodecError> {
    value.ok_or_else(|| CodecError::malformed(format_args!("{carrier} requires a {field}")))
}

/// Write the solved cache and the fit tolerance that `carrier` cannot do
/// without.
fn native_fitted_surface_cache(
    bytes: &mut Vec<u8>,
    carrier: &str,
    cache: Option<&NurbsSurface>,
    tolerance: Option<FitTolerance>,
) -> Result<(), CodecError> {
    let tolerance = require_carrier_field(tolerance, carrier, "native cache-fit tolerance")?;
    native_nurbs_surface(
        bytes,
        require_carrier_field(cache, carrier, "solved cache")?,
    )?;
    native_f64(bytes, tolerance.get() / LEN_TO_MM);
    Ok(())
}

fn native_surface_parameterization(
    bytes: &mut Vec<u8>,
    parameterization: &cadmpeg_ir::geometry::revision_forms::RevisionSurfaceParameterization,
) {
    native_enum(bytes, 2);
    for bound in parameterization
        .u_interval
        .iter()
        .chain(&parameterization.v_interval)
    {
        native_optional_f64(bytes, *bound);
    }
    for value in [
        parameterization.u_closure,
        parameterization.v_closure,
        parameterization.u_singularity,
        parameterization.v_singularity,
    ] {
        native_enum(bytes, value);
    }
}

fn native_revision_tail_head(
    bytes: &mut Vec<u8>,
    carrier: &str,
    cache: &cadmpeg_ir::geometry::revision_forms::RevisionCacheForm,
    solved_cache: Option<&cadmpeg_ir::geometry::nurbs::NurbsSurface>,
) -> Result<(), CodecError> {
    match cache {
        cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::SolvedCache { fit_tolerance } => {
            native_enum(bytes, 0);
            native_fitted_surface_cache(bytes, carrier, solved_cache, Some(*fit_tolerance))?;
        }
        cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::Parameterization(
            parameterization,
        ) => {
            native_surface_parameterization(bytes, parameterization);
        }
    }
    Ok(())
}

fn native_variable_blend_revision_tail_head(
    bytes: &mut Vec<u8>,
    cache: &cadmpeg_ir::geometry::revision_forms::VariableBlendCache,
    solved_cache: Option<&cadmpeg_ir::geometry::nurbs::NurbsSurface>,
) -> Result<(), CodecError> {
    match cache {
        cadmpeg_ir::geometry::revision_forms::VariableBlendCache::Current {
            fit_tolerance, ..
        } => {
            native_enum(bytes, 0);
            native_fitted_surface_cache(
                bytes,
                "variable blend",
                solved_cache,
                Some(*fit_tolerance),
            )?;
        }
        cadmpeg_ir::geometry::revision_forms::VariableBlendCache::Stale {} => {
            return Err(CodecError::Malformed(
                "variable blend requires a native cache-fit tolerance".into(),
            ));
        }
        cadmpeg_ir::geometry::revision_forms::VariableBlendCache::Parameterization {
            parameterization,
            ..
        } => {
            native_surface_parameterization(bytes, parameterization);
        }
    }
    Ok(())
}

fn native_revision_tail_discontinuities(
    bytes: &mut Vec<u8>,
    discontinuities: &[Vec<f64>; 6],
) -> Result<(), CodecError> {
    for values in discontinuities {
        native_counted_f64s(
            bytes,
            values.iter().copied(),
            "discontinuity count exceeds i64",
        )?;
    }
    Ok(())
}

fn native_cache_first_curve_context(
    bytes: &mut Vec<u8>,
    model: &Carriers<'_>,
    context: &IntcurveSupportContext,
    form: &cadmpeg_ir::geometry::surface_curves::CacheFirstCurveForm,
    solved_cache: Option<&cadmpeg_ir::geometry::nurbs::NurbsCurve>,
) -> Result<(), CodecError> {
    native_i64(bytes, form.revision.get());
    match &form.cache {
        cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::SolvedCache { fit_tolerance } => {
            native_enum(bytes, 0);
            let solved_cache = solved_cache.ok_or_else(|| {
                CodecError::Malformed(
                    "cache-first intcurve context form `0` requires a solved cache".into(),
                )
            })?;
            native_nurbs_curve(bytes, solved_cache)?;
            native_f64(bytes, fit_tolerance.get() / LEN_TO_MM);
        }
        cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::Parameterization(
            parameterization,
        ) => {
            native_enum(bytes, 2);
            for bound in parameterization.interval {
                native_optional_f64(bytes, bound);
            }
            native_enum(bytes, parameterization.closed_form);
        }
    }
    let supports = intcurve_supports(model, context)?;
    for (support, bounds) in supports.into_iter().zip(&form.support_bounds) {
        if let Some(surface) = support {
            if let Some(construction) = helix_support(model, surface) {
                native_helix_support_field(bytes, construction, bounds)?;
            } else {
                native_embedded_surface_with_bounds(bytes, &surface.geometry, bounds)?;
            }
        } else {
            native_ident(bytes, "null_surface")?;
            if bounds.iter().any(Option::is_some) {
                return Err(CodecError::Malformed(
                    "cache-first support bounds require a non-null support".into(),
                ));
            }
        }
    }
    native_intcurve_pcurves(bytes, context, supports)?;
    for value in form.solved_range {
        native_optional_f64(bytes, value);
    }
    write_intcurve_discontinuities(bytes, context.discontinuities())?;
    native_i64(bytes, form.extension);
    Ok(())
}

#[derive(Debug)]
pub(super) enum NativePcurveForm<'a> {
    Inline(Cow<'a, PcurveInlineForm>),
    Reference {
        reversed: bool,
        uv_offset: [f64; 2],
        companion_ref: i64,
    },
}

pub(super) fn native_pcurve(
    bytes: &mut Vec<u8>,
    geometry: &PcurveGeometry,
    form: &NativePcurveForm<'_>,
    support: &SurfaceGeometry,
    domain: &PcurveDomain,
) -> Result<(), CodecError> {
    let inline = match form {
        NativePcurveForm::Reference {
            reversed,
            uv_offset,
            companion_ref,
        } => {
            native_ident(bytes, "pcurve")?;
            native_ref(bytes, -1);
            native_i64(bytes, -1);
            native_ref(bytes, -1);
            native_i64(bytes, if *reversed { -2 } else { 2 });
            native_ref(bytes, *companion_ref);
            native_f64(bytes, uv_offset[0]);
            native_f64(bytes, uv_offset[1]);
            return Ok(());
        }
        NativePcurveForm::Inline(inline) => inline,
    };
    let uv_offset = inline.uv_offset();
    let native_geometry =
        native_support_pcurve_with_offset(support, geometry, uv_offset.get(), domain)?;
    native_ident(bytes, "pcurve")?;
    native_ref(bytes, -1);
    native_i64(bytes, -1);
    native_ref(bytes, -1);
    native_i64(bytes, 0);
    bytes.push(native_bool(inline.wrapper_reversed));
    bytes.push(0x0f);
    native_ident(bytes, "exp_par_cur")?;
    native_nurbs_pcurve_payload(bytes, &native_geometry)?;
    native_f64(bytes, inline.fit_tolerance().get());
    bytes.push(0x10);
    for flag in inline.native_tail_flags {
        bytes.push(native_bool(flag));
    }
    native_f64(bytes, uv_offset[0]);
    native_f64(bytes, uv_offset[1]);
    Ok(())
}

pub(super) fn native_ref_pcurve_companion(
    bytes: &mut Vec<u8>,
    geometry: &PcurveGeometry,
    uv_offset: [f64; 2],
    support: &SurfaceGeometry,
    domain: &PcurveDomain,
) -> Result<(), CodecError> {
    let native_geometry = native_support_pcurve_with_offset(support, geometry, uv_offset, domain)?;
    let lifted = native_geometry
        .lift(|point| {
            Point3::new(
                point.u * DESIGN_LENGTH_TO_MILLIMETRE,
                point.v * DESIGN_LENGTH_TO_MILLIMETRE,
                0.0,
            )
        })
        .map_err(|error| CodecError::NotImplemented(error.to_string()))?;
    native_intcurve_base(bytes, false)?;
    native_nurbs_curve(bytes, &lifted)?;
    native_nurbs_pcurve_payload(bytes, &native_geometry)?;
    Ok(())
}

fn native_pcurve_geometry(
    geometry: &PcurveGeometry,
    range: [f64; 2],
) -> Result<Cow<'_, PcurveNurbs>, CodecError> {
    match geometry {
        PcurveGeometry::Line(_)
        | PcurveGeometry::Circle(_)
        | PcurveGeometry::Ellipse(_)
        | PcurveGeometry::Harmonic(_)
        | PcurveGeometry::Hyperbolic(_)
        | PcurveGeometry::Parabola(_)
        | PcurveGeometry::Hyperbola(_)
        | PcurveGeometry::Transformed(_) => {
            match geometry.to_nurbs(range, MAX_GENERATED_CONIC_SPANS) {
                Ok(nurbs) => Ok(Cow::Owned(nurbs)),
                Err(SplineFormError::EmptyRange { .. }) => Err(CodecError::NotImplemented(
                    "source-less F3D pcurve requires an ordered finite range".into(),
                )),
                Err(error) => Err(CodecError::NotImplemented(error.to_string())),
            }
        }
        PcurveGeometry::Nurbs { nurbs } => Ok(Cow::Borrowed(nurbs)),
        PcurveGeometry::Trimmed(trimmed_pcurve) => {
            let range = trimmed_pcurve.parameter_range().endpoints();
            native_pcurve_geometry(trimmed_pcurve.basis(), range)?
                .restricted(range, RANGE_ROUNDING)
                .map(Cow::Owned)
                .map_err(|error| CodecError::NotImplemented(error.to_string()))
        }
        PcurveGeometry::PolarHarmonic(_)
        | PcurveGeometry::PolarNurbs { .. }
        | PcurveGeometry::SphericalGreatCircle(_) => Err(CodecError::NotImplemented(
            "F3D analytic pcurve writing is not supported".into(),
        )),
        PcurveGeometry::Offset(_) => Err(CodecError::NotImplemented(
            "F3D writing of this exact pcurve family is not implemented".into(),
        )),
    }
}

fn native_nurbs_pcurve_block(
    bytes: &mut Vec<u8>,
    geometry: &PcurveGeometry,
) -> Result<(), CodecError> {
    let native = native_pcurve_geometry(geometry, [0.0, 1.0])?;
    native_nurbs_pcurve_payload(bytes, &native)
}

fn native_nurbs_pcurve_payload(bytes: &mut Vec<u8>, nurbs: &PcurveNurbs) -> Result<(), CodecError> {
    let form = (nurbs.degree(), nurbs.periodic());
    match nurbs.pole_rows() {
        PcurveNurbsPoles::Polynomial { points } => {
            let poles = points.iter().map(|pole| ([pole.u, pole.v], None));
            native_nurbs_1d(bytes, form, nurbs.knots(), false, poles)
        }
        PcurveNurbsPoles::Rational { points } => {
            let poles =
                (points.iter()).map(|pole| ([pole.point.u, pole.point.v], Some(pole.weight.get())));
            native_nurbs_1d(bytes, form, nurbs.knots(), true, poles)
        }
    }
}

fn native_nurbs_knot_counts(bytes: &mut Vec<u8>, knots: [&[f64]; 2]) -> Result<(), CodecError> {
    for knots in knots {
        native_count(
            bytes,
            knots.chunk_by(|a, b| a == b).count(),
            "F3D unique-knot count exceeds i64",
        )?;
    }
    Ok(())
}

fn native_nurbs_knots(bytes: &mut Vec<u8>, knots: &[f64]) -> Result<(), CodecError> {
    let mut runs = knots.chunk_by(|a, b| a == b).peekable();
    let mut first = true;
    while let Some(run) = runs.next() {
        let last = runs.peek().is_none();
        let endpoint_extra = usize::from(first || last);
        first = false;
        let stored = run
            .len()
            .checked_sub(endpoint_extra)
            .filter(|value| *value > 0)
            .ok_or_else(|| {
                CodecError::Malformed("F3D NURBS endpoint multiplicity is invalid".into())
            })?;
        native_f64(bytes, run[0]);
        native_count(bytes, stored, "F3D knot multiplicity exceeds i64")?;
    }
    Ok(())
}

fn legacy_extension_flag_run(flags: cadmpeg_ir::geometry::LegacyExtensionFlags) -> Vec<bool> {
    match flags {
        cadmpeg_ir::geometry::LegacyExtensionFlags::Absent {} => Vec::new(),
        cadmpeg_ir::geometry::LegacyExtensionFlags::Disabled {} => vec![false],
        cadmpeg_ir::geometry::LegacyExtensionFlags::Enabled {
            secondary,
            tertiary,
        } => {
            let mut run = vec![true, secondary];
            run.extend(tertiary);
            run
        }
    }
}

#[cfg(test)]
mod null_law_token_tests {
    use super::{native_law_expression, native_law_formula, Carriers, NULL_LAW_TOKEN};
    use cadmpeg_ir::document::CadIr;

    #[test]
    fn the_writer_cannot_emit_a_named_law_that_reads_back_as_null() {
        let target = CadIr::empty();
        let model = Carriers::new(&target.geometry);

        let mut bytes = Vec::new();
        native_law_formula(
            &mut bytes,
            &model,
            &cadmpeg_ir::geometry::laws::LawFormula::Null {},
        )
        .expect("the null law writes its token");
        assert!(
            bytes
                .windows(NULL_LAW_TOKEN.len())
                .any(|window| window == NULL_LAW_TOKEN.as_bytes()),
            "the null law writes {NULL_LAW_TOKEN}"
        );

        let named = cadmpeg_ir::geometry::laws::LawFormula::Named {
            name: cadmpeg_core::text::NonBlankString::new(NULL_LAW_TOKEN.to_string())
                .expect("the token is a non-blank string"),
            variables: Vec::new(),
        };
        let Err(error) = native_law_formula(&mut Vec::new(), &model, &named) else {
            panic!("a named null law has no native spelling");
        };
        let error = error.to_string();
        assert!(error.contains(NULL_LAW_TOKEN), "{error}");

        let text = cadmpeg_ir::geometry::laws::LawExpression::Text {
            value: cadmpeg_core::text::NonBlankString::new(NULL_LAW_TOKEN.to_string())
                .expect("the token is a non-blank string"),
        };
        let Err(error) = native_law_expression(&mut Vec::new(), &model, &text, 0) else {
            panic!("a law expression text of the token has no native spelling");
        };
        let error = error.to_string();
        assert!(error.contains(NULL_LAW_TOKEN), "{error}");
    }

    #[test]
    fn extrusion_bounds_derives_nurbs_and_skips_non_nurbs() {
        use cadmpeg_ir::geometry::analytic::LineCurve;
        use cadmpeg_ir::geometry::nurbs::NurbsCurve;
        use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
        use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
        use cadmpeg_ir::ids::CurveId;
        use cadmpeg_ir::math::{Point3, Vector3};
        use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
        let nurbs_id = CurveId::mint("test:curve:nurbs-directrix#0").expect("id");
        let nurbs = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(1.0, 2.0, 3.0), Point3::new(4.0, 2.0, 3.0)],
            None,
            false,
        )
        .expect("linear NURBS curve");
        ir.geometry.curves.push(Curve::new(
            nurbs_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
        ));
        let line_id = CurveId::mint("test:curve:line-directrix#0").expect("id");
        let line = LineCurve::new(FinitePoint3::ZERO, UnitVector3::X_AXIS);
        ir.geometry.curves.push(Curve::new(
            line_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        ));
        let model = Carriers::new(&ir.geometry);

        let nurbs_payload = ExtrusionSurfaceConstruction::try_new(
            nurbs_id,
            None,
            Vector3::new(0.0, 0.0, 1.0),
            None,
            None,
        )
        .expect("extrusion payload");
        let (interval, position) = super::extrusion_bounds(&model, &nurbs_payload)
            .expect("valid NURBS directrix")
            .expect("bounds derived from NURBS directrix");
        assert_eq!(interval, [0.0, 1.0]);
        assert_eq!(position, Point3::new(1.0, 2.0, 3.0));

        let line_payload = ExtrusionSurfaceConstruction::try_new(
            line_id,
            None,
            Vector3::new(0.0, 0.0, 1.0),
            None,
            None,
        )
        .expect("extrusion payload");
        assert!(
            super::extrusion_bounds(&model, &line_payload)
                .expect("non-NURBS returns Ok(None)")
                .is_none(),
            "missing bounds on non-NURBS directrix should omit gracefully"
        );
    }
}

#[cfg(test)]
mod law_tests;
