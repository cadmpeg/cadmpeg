// SPDX-License-Identifier: Apache-2.0
//! Geometry records owned by the legacy ASCII persistence object graph.

use crate::legacy::value_index;
use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::PositiveLength;
use std::collections::BTreeMap;

use crate::curve::{CurveTopologyRow, PcurveEndpoints, TwoChartPcurveSamples};
use crate::legacy::{self, NumericPayload, ObjectRecord, ObjectTree, Persistence, RealRecord};
use crate::surface::{self, SurfaceKind, SurfaceRow};

/// Acceptance gate on the handedness of a legacy `local_sys` matrix.
/// A unit-length error of `1e-9`, which [`surface::PositionalFrame`] admits,
/// gives twice that in the squared length.
const EPS_LOCAL_SYSTEM_RIGID: f64 = 2.0e-9;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LegacyHermiteSpline {
    pub(crate) points: Vec<[f64; 3]>,
    pub(crate) tangents: Vec<[f64; 3]>,
    pub(crate) params: Vec<f64>,
}

/// A complete model-space carrier from one legacy analytic surface prototype.
///
/// Every stored coordinate and dimension is finite: [`crate::legacy::Real`] is
/// admitted from its stored IEEE-754 bits only when those bits state a finite
/// value, and a legacy record holding one non-finite real is withheld whole.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LegacySurfaceGeometry {
    Plane {
        frame: surface::PositionalFrame,
    },
    Cylinder {
        frame: surface::PositionalFrame,
        radius: PositiveLength,
    },
    Cone {
        frame: surface::PositionalFrame,
        half_angle: surface::ApexConeHalfAngle,
        parameter_sign: f64,
    },
    Torus {
        frame: surface::PositionalFrame,
        major_radius: PositiveLength,
        minor_radius: PositiveLength,
    },
    Sphere {
        frame: surface::PositionalFrame,
        radius: PositiveLength,
    },
    Spline(crate::interpolation_grid::InterpolationGrid),
    Fillet(Box<crate::surface::fillet::FilletSurfaceCarrier>),
    TabulatedCylinder {
        frame: surface::PositionalFrame,
        directrix: LegacyHermiteSpline,
        v_bounds: [f64; 2],
    },
    RuledSpline {
        frame: surface::PositionalFrame,
        first: LegacyHermiteSpline,
        second: LegacyHermiteSpline,
        v_bounds: [f64; 2],
    },
    RevolvedSpline {
        frame: surface::PositionalFrame,
        profile: LegacyHermiteSpline,
        u_bounds: [f64; 2],
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacySurfaceNamespace {
    Visible,
    NonVisible,
}

impl LegacySurfaceNamespace {
    pub(crate) const fn source_prefix(self) -> &'static str {
        match self {
            Self::Visible => "VisibGeom:",
            Self::NonVisible => "NovisGeom:",
        }
    }

    pub(crate) const fn is_visible(self) -> bool {
        matches!(self, Self::Visible)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LegacySurfaceCarrier {
    pub(crate) namespace: LegacySurfaceNamespace,
    pub(crate) surface_id: u32,
    pub(crate) geometry: LegacySurfaceGeometry,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyQuiltEntry {
    pub(crate) quilt_id: u32,
    pub(crate) first_geom_ptr: u32,
    pub(crate) next_quilt_ptr: u32,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct LegacyGeometryScan {
    pub(crate) rows: Vec<SurfaceRow>,
    pub(crate) nonvisible_rows: Vec<SurfaceRow>,
    pub(crate) quilt_roots: Vec<u32>,
    pub(crate) quilt_entries: Vec<LegacyQuiltEntry>,
    pub(crate) carriers: Vec<LegacySurfaceCarrier>,
    pub(crate) topology_rows: Vec<CurveTopologyRow>,
    pub(crate) pcurves: Vec<PcurveEndpoints>,
    pub(crate) two_chart_pcurves: Vec<TwoChartPcurveSamples>,
    /// Offsets of the surface and curve rows, and of their arrays, that do not read.
    pub(crate) unread: Vec<usize>,
}

const PRIMITIVE_PREFIX: &str = "srf_prim_ptr(";

type IntegerFieldIndex<'a> = legacy::ValueIndex<'a, legacy::IntegerCode>;
type RealFieldIndex<'a> = legacy::ValueIndex<'a, legacy::RealCode>;

pub(crate) fn scan(
    ctx: &DecodeContext<'_>,
    persistence: &Persistence,
) -> Result<LegacyGeometryScan, CodecError> {
    let objects = ObjectTree::new(persistence.objects.iter().filter(|object| {
        matches!(
            object.name.as_str(),
            "Sld_VisGeom"
                | "Sld_NonVisGeom"
                | "active_geom"
                | "inactive_geom"
                | "srf_array"
                | "crv_array"
                | "qlt_array"
                | "pnt_spline"
                | "ctr_spline"
                | "tan_spline"
                | "curve(spline)"
                | "curve_1(spline)"
                | "curve_2(spline)"
        ) || object.name.starts_with(PRIMITIVE_PREFIX)
    }));
    let integer_fields = value_index(persistence.integer_values.rows.iter().filter(|record| {
        matches!(
            record.name.as_str(),
            "geom_type"
                | "feat_id"
                | "geom_id"
                | "boundary_type"
                | "orient"
                | "next_geom_ptr"
                | "data_type"
                | "first_geom_ptr"
                | "quilt_id"
                | "next_quilt_ptr"
                | "used_by_feat_id"
                | "offset_type"
                | "tan_cond"
                | "flip"
                | "crv_id"
                | "type"
                | "crv_pnt_dir"
                | "crv_hdr_geom_ptr[0]"
                | "crv_hdr_geom_ptr[1]"
                | "next_crv_hdr_ptr[0]"
                | "next_crv_hdr_ptr[1]"
        )
    }));
    let real_fields = value_index(persistence.real_values.rows.iter().filter(|record| {
        matches!(
            record.name.as_str(),
            "crv_pnt_arr"
                | "envlp"
                | "local_sys"
                | "radius"
                | "half_angle"
                | "radius1"
                | "radius2"
                | "height"
                | "par_v_0"
                | "par_v_1"
                | "i_points"
                | "i_pnts"
                | "tangts"
                | "end_tangts"
                | "params"
                | "u_params"
                | "v_params"
                | "u_tangts"
                | "v_tangts"
                | "uv_deriv"
        )
    }));
    // A run-length array states any number of values in a few bytes, and the readers expand it.
    let values = real_fields
        .values()
        .flatten()
        .map(|record| u64_from_index(record.payload.element_count()))
        .fold(0_u64, u64::saturating_add);
    ctx.charge_entities(values, "Creo legacy geometry values")?;
    let mut unread = Vec::new();
    let index = LegacyGeometryIndex {
        objects: &objects,
        integer_fields: &integer_fields,
        real_fields: &real_fields,
    };
    let (rows, mut carriers) = namespace(
        &index,
        "Sld_VisGeom",
        "active_geom",
        LegacySurfaceNamespace::Visible,
        &mut unread,
    )?;
    let (nonvisible_rows, mut nonvisible_carriers) = namespace(
        &index,
        "Sld_NonVisGeom",
        "inactive_geom",
        LegacySurfaceNamespace::NonVisible,
        &mut unread,
    )?;
    carriers.append(&mut nonvisible_carriers);
    carriers.as_mut_slice().sort_by_key(|left| left.offset);
    let (quilt_roots, quilt_entries) = active_quilt_entries(&objects, &integer_fields, &mut unread);
    let chart_signs = LegacyChartSigns::new(&carriers);
    let (topology_rows, pcurves, two_chart_pcurves) =
        curve_namespace(&objects, &integer_fields, &real_fields, &mut unread);
    Ok(LegacyGeometryScan {
        rows,
        nonvisible_rows,
        quilt_roots,
        quilt_entries,
        carriers,
        topology_rows,
        pcurves,
        two_chart_pcurves: two_chart_pcurves
            .into_iter()
            .map(|path| chart_signs.canonical_path(path))
            .collect(),
        unread,
    })
}

fn active_quilt_entries(
    objects: &ObjectTree<'_>,
    integers: &IntegerFieldIndex<'_>,
    unread: &mut Vec<usize>,
) -> (Vec<u32>, Vec<LegacyQuiltEntry>) {
    const LIST_TYPE_QUILT: i32 = 0x39;
    let Some(elements) =
        geometry_array_elements(objects, "Sld_VisGeom", "active_geom", "qlt_array", unread)
    else {
        return (Vec::new(), Vec::new());
    };
    let mut roots = Vec::new();
    let mut entries = Vec::new();
    for quilt_object in elements {
        if integer_field(integers, quilt_object.offset, "data_type") != Some(LIST_TYPE_QUILT) {
            continue;
        }
        if integer_field(integers, quilt_object.offset, "used_by_feat_id") != Some(-1) {
            continue;
        }
        let Some(first_geom_ptr) = integer_field(integers, quilt_object.offset, "first_geom_ptr")
            .and_then(|value| u32::try_from(value).ok())
            .filter(|root| *root != 0)
        else {
            continue;
        };
        roots.push(first_geom_ptr);
        if let (Some(quilt_id), Some(next_quilt_ptr)) = (
            integer_field(integers, quilt_object.offset, "quilt_id")
                .and_then(|value| u32::try_from(value).ok())
                .filter(|id| *id != 0),
            integer_field(integers, quilt_object.offset, "next_quilt_ptr")
                .and_then(|value| u32::try_from(value).ok()),
        ) {
            entries.push(LegacyQuiltEntry {
                quilt_id,
                first_geom_ptr,
                next_quilt_ptr,
            });
        }
    }
    roots.sort_unstable();
    roots.dedup();
    (roots, entries)
}

fn curve_namespace(
    objects: &ObjectTree<'_>,
    integer_fields: &IntegerFieldIndex<'_>,
    real_fields: &RealFieldIndex<'_>,
    unread: &mut Vec<usize>,
) -> (
    Vec<CurveTopologyRow>,
    Vec<PcurveEndpoints>,
    Vec<TwoChartPcurveSamples>,
) {
    let Some(elements) =
        geometry_array_elements(objects, "Sld_VisGeom", "active_geom", "crv_array", unread)
    else {
        return (Vec::new(), Vec::new(), Vec::new());
    };
    let mut topology_rows = Vec::new();
    let mut pcurves = Vec::new();
    let mut two_chart_pcurves = Vec::new();
    for curve_object in elements {
        let Some(row) = curve_topology_row(curve_object, integer_fields) else {
            unread.push(curve_object.offset);
            continue;
        };
        if let Some(path) = curve_samples(curve_object, &row, real_fields) {
            if let [first, interior @ .., last] = path.samples.as_slice() {
                pcurves.push(PcurveEndpoints {
                    curve_id: row.id,
                    faces: row.faces,
                    face_0_endpoints: [first[0], last[0]],
                    face_1_endpoints: [first[1], last[1]],
                    offset: path.offset,
                });
                if !interior.is_empty() {
                    two_chart_pcurves.push(path);
                }
            }
        }
        topology_rows.push(row);
    }
    topology_rows.as_mut_slice().sort_by_key(|left| left.offset);
    topology_rows.dedup_by_key(|row| row.offset);
    pcurves.as_mut_slice().sort_by_key(|left| left.offset);
    pcurves.dedup_by_key(|pcurve| pcurve.offset);
    two_chart_pcurves
        .as_mut_slice()
        .sort_by_key(|left| left.offset);
    two_chart_pcurves.dedup_by_key(|path| path.offset);
    (topology_rows, pcurves, two_chart_pcurves)
}

fn geometry_array_elements<'a>(
    objects: &ObjectTree<'a>,
    root_name: &str,
    branch_name: &str,
    array_name: &str,
    unread: &mut Vec<usize>,
) -> Option<Vec<&'a ObjectRecord>> {
    let root = objects.child(None, root_name)?;
    let branch = objects.child(Some(root.offset), branch_name)?;
    let mut arrays = objects
        .children(Some(branch.offset), array_name)
        .iter()
        .filter(|array| array.payload.is_complete());
    let array = arrays.next()?;
    let elements = match arrays.next() {
        Some(_) => None,
        None => objects.elements(array),
    };
    if elements.is_none() {
        unread.push(array.offset);
    }
    elements
}

fn curve_topology_row(
    curve_object: &ObjectRecord,
    integers: &IntegerFieldIndex<'_>,
) -> Option<CurveTopologyRow> {
    let id = u32::try_from(integer_field(integers, curve_object.offset, "crv_id")?).ok()?;
    let type_byte = u8::try_from(integer_field(integers, curve_object.offset, "type")?).ok()?;
    let feature_id =
        u32::try_from(integer_field(integers, curve_object.offset, "feat_id")?).ok()?;
    let [first_direction, second_direction] =
        integer_pair(integers, curve_object.offset, "crv_pnt_dir")?;
    let directions = [
        legacy_direction(first_direction)?,
        legacy_direction(second_direction)?,
    ];
    let faces = [
        u32::try_from(integer_field(
            integers,
            curve_object.offset,
            "crv_hdr_geom_ptr[0]",
        )?)
        .ok()?,
        u32::try_from(integer_field(
            integers,
            curve_object.offset,
            "crv_hdr_geom_ptr[1]",
        )?)
        .ok()?,
    ];
    let next_edges = [
        u32::try_from(integer_field(
            integers,
            curve_object.offset,
            "next_crv_hdr_ptr[0]",
        )?)
        .ok()?,
        u32::try_from(integer_field(
            integers,
            curve_object.offset,
            "next_crv_hdr_ptr[1]",
        )?)
        .ok()?,
    ];
    Some(CurveTopologyRow {
        id,
        type_byte,
        feature_id,
        directions,
        faces: faces.map(std::num::NonZeroU32::new),
        next_edges,
        offset: integer_record(integers, curve_object.offset, "crv_id")?.offset,
    })
}

fn curve_samples(
    curve_object: &ObjectRecord,
    topology: &CurveTopologyRow,
    reals: &RealFieldIndex<'_>,
) -> Option<TwoChartPcurveSamples> {
    let record = real_record(reals, curve_object.offset, "crv_pnt_arr")?;
    let NumericPayload::Array(array) = &record.payload else {
        return None;
    };
    let [sample_count, 4] = array.dimensions() else {
        return None;
    };
    (*sample_count >= 2).then_some(())?;
    let values = real_array_values(record)?;
    Some(TwoChartPcurveSamples {
        curve_id: topology.id,
        faces: topology
            .faces
            .map(|face| face.map_or(0, std::num::NonZeroU32::get)),
        samples: values
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[u0, v0, u1, v1]| [[u0, v0], [u1, v1]])
            .collect(),
        offset: record.offset,
    })
}

fn legacy_direction(value: i32) -> Option<u8> {
    match value {
        1 => Some(0x01),
        -1 => Some(0xf6),
        _ => None,
    }
}

struct LegacyGeometryIndex<'a> {
    objects: &'a ObjectTree<'a>,
    integer_fields: &'a IntegerFieldIndex<'a>,
    real_fields: &'a RealFieldIndex<'a>,
}

fn namespace(
    index: &LegacyGeometryIndex<'_>,
    root_name: &str,
    branch_name: &str,
    namespace: LegacySurfaceNamespace,
    unread: &mut Vec<usize>,
) -> Result<(Vec<SurfaceRow>, Vec<LegacySurfaceCarrier>), CodecError> {
    let Some(elements) =
        geometry_array_elements(index.objects, root_name, branch_name, "srf_array", unread)
    else {
        return Ok((Vec::new(), Vec::new()));
    };

    let mut rows = Vec::new();
    let mut carriers = Vec::new();
    for row_object in elements {
        let Some(row) = surface_row(row_object, index.integer_fields) else {
            unread.push(row_object.offset);
            continue;
        };
        let carrier = match row.kind {
            SurfaceKind::Spline => spline_surface_carrier(
                row_object,
                &row,
                index.objects,
                index.real_fields,
                namespace,
            )?,
            SurfaceKind::Fillet => fillet_surface_carrier(
                row_object,
                &row,
                index.objects,
                index.integer_fields,
                index.real_fields,
                namespace,
            ),
            SurfaceKind::Revolution => revolution_surface_carrier(
                row_object,
                &row,
                index.objects,
                index.integer_fields,
                index.real_fields,
                namespace,
            ),
            SurfaceKind::Extrusion(_) => extrusion_surface_carrier(
                row_object,
                &row,
                index.objects,
                index.integer_fields,
                index.real_fields,
                namespace,
            ),
            _ => surface_carrier(
                row_object,
                &row,
                index.objects,
                index.real_fields,
                namespace,
            ),
        };
        if let Some(carrier) = carrier {
            carriers.push(carrier);
        }
        rows.push(row);
    }
    rows.as_mut_slice().sort_by_key(|left| left.offset);
    carriers.as_mut_slice().sort_by_key(|left| left.offset);
    Ok((rows, carriers))
}

fn spline_surface_carrier(
    row_object: &ObjectRecord,
    row: &SurfaceRow,
    objects: &ObjectTree<'_>,
    reals: &RealFieldIndex<'_>,
    namespace: LegacySurfaceNamespace,
) -> Result<Option<LegacySurfaceCarrier>, CodecError> {
    let Some(primitive) = objects.child_with_prefix(row_object.offset, PRIMITIVE_PREFIX) else {
        return Ok(None);
    };
    if primitive.name != "srf_prim_ptr(splsrf)" {
        return Ok(None);
    }
    let Some(points) = real_vector_array(reals, primitive.offset, "i_points") else {
        return Ok(None);
    };
    let Some(u_parameters) = real_scalar_array(reals, primitive.offset, "u_params") else {
        return Ok(None);
    };
    let Some(v_parameters) = real_scalar_array(reals, primitive.offset, "v_params") else {
        return Ok(None);
    };
    let Some(u_tangents) = real_vector_array(reals, primitive.offset, "u_tangts") else {
        return Ok(None);
    };
    let Some(v_tangents) = real_vector_array(reals, primitive.offset, "v_tangts") else {
        return Ok(None);
    };
    let Some(mixed_derivatives) = real_vector_array(reals, primitive.offset, "uv_deriv") else {
        return Ok(None);
    };
    let spline = crate::interpolation_grid::InterpolationGrid::from_full_tangent_grid(
        points,
        u_parameters,
        v_parameters,
        &u_tangents,
        &v_tangents,
        &mixed_derivatives,
    )?;
    Ok(spline.map(|spline| LegacySurfaceCarrier {
        namespace,
        surface_id: row.id,
        geometry: LegacySurfaceGeometry::Spline(spline),
        offset: primitive.offset,
    }))
}

fn real_envelope(reals: &RealFieldIndex<'_>, parent: usize) -> Option<[f64; 4]> {
    let record = real_record(reals, parent, "envlp")?;
    let NumericPayload::Array(array) = &record.payload else {
        return None;
    };
    (array.dimensions() == [2, 2]).then_some(())?;
    let values = real_array_values(record)?;
    let [u_min, v_min, u_max, v_max]: [f64; 4] = values.try_into().ok()?;
    [u_min, v_min, u_max, v_max]
        .into_iter()
        .all(f64::is_finite)
        .then_some([u_min, v_min, u_max, v_max])
}

fn hermite_spline(
    object: &ObjectRecord,
    integers: &IntegerFieldIndex<'_>,
    reals: &RealFieldIndex<'_>,
) -> Option<LegacyHermiteSpline> {
    (integer_field(integers, object.offset, "type") == Some(12)).then_some(())?;
    let flipped = match integer_field(integers, object.offset, "flip") {
        None | Some(1) => false,
        Some(-1) => true,
        Some(_) => return None,
    };
    let mut points = real_vector_array(reals, object.offset, "i_pnts")?;
    let mut tangents = real_vector_array(reals, object.offset, "tangts")?;
    let mut params = real_scalar_array(reals, object.offset, "params")?;
    let count = points.len();
    (count >= 2 && tangents.len() == count && params.len() == count).then_some(())?;
    if !params
        .windows(2)
        .all(|pair| pair[0].is_finite() && pair[1].is_finite() && pair[0] < pair[1])
    {
        return None;
    }
    if flipped {
        let p_sum = params[0] + params[count - 1];
        if !p_sum.is_finite() {
            return None;
        }
        points.reverse();
        tangents.reverse();
        for tangent in &mut tangents {
            for coord in tangent {
                *coord = -*coord;
            }
        }
        params.reverse();
        for param in &mut params {
            *param = p_sum - *param;
        }
        if !params
            .windows(2)
            .all(|pair| pair[0].is_finite() && pair[1].is_finite() && pair[0] < pair[1])
        {
            return None;
        }
    }
    Some(LegacyHermiteSpline {
        points,
        tangents,
        params,
    })
}

type FilletSplineData = (Vec<[f64; 3]>, [[f64; 3]; 2], Vec<f64>);

fn fillet_spline(
    parent: usize,
    name: &str,
    objects: &ObjectTree<'_>,
    integers: &IntegerFieldIndex<'_>,
    reals: &RealFieldIndex<'_>,
) -> Option<FilletSplineData> {
    let spline = objects.child(Some(parent), name)?;
    (integer_field(integers, spline.offset, "type") == Some(12)).then_some(())?;
    let tan_cond = integer_field(integers, spline.offset, "tan_cond")?;
    matches!(tan_cond, 0 | 3 | 4).then_some(())?;
    let points = real_vector_array(reals, spline.offset, "i_pnts")?;
    let params = real_scalar_array(reals, spline.offset, "params")?;
    (points.len() >= 2 && params.len() == points.len()).then_some(())?;
    let tangents = real_vector_array(reals, spline.offset, "tangts")
        .or_else(|| real_vector_array(reals, spline.offset, "end_tangts"))?;
    let end_tangents = [*tangents.first()?, *tangents.last()?];
    Some((points, end_tangents, params))
}

fn fillet_surface_carrier(
    row_object: &ObjectRecord,
    row: &SurfaceRow,
    objects: &ObjectTree<'_>,
    integers: &IntegerFieldIndex<'_>,
    reals: &RealFieldIndex<'_>,
    namespace: LegacySurfaceNamespace,
) -> Option<LegacySurfaceCarrier> {
    let primitive = objects.child_with_prefix(row_object.offset, PRIMITIVE_PREFIX)?;
    (primitive.name == "srf_prim_ptr(fillet_srf)").then_some(())?;
    matches!(
        integer_field(integers, primitive.offset, "offset_type"),
        Some(0 | 1)
    )
    .then_some(())?;
    let [u_min, v_min, u_max, v_max] = real_envelope(reals, row_object.offset)?;
    let par_v_0 = real_scalar(reals, primitive.offset, "par_v_0")?;
    let par_v_1 = real_scalar(reals, primitive.offset, "par_v_1")?;
    let pnt = fillet_spline(primitive.offset, "pnt_spline", objects, integers, reals)?;
    let ctr = fillet_spline(primitive.offset, "ctr_spline", objects, integers, reals)?;
    let tan = fillet_spline(primitive.offset, "tan_spline", objects, integers, reals)?;
    let carrier = crate::surface::fillet::FilletSurfaceCarrier::from_splines(
        [u_min, u_max],
        [v_min, v_max],
        pnt,
        ctr,
        tan,
        [par_v_0, par_v_1],
    )?;
    Some(LegacySurfaceCarrier {
        namespace,
        surface_id: row.id,
        geometry: LegacySurfaceGeometry::Fillet(Box::new(carrier)),
        offset: primitive.offset,
    })
}

fn local_system_frame(
    reals: &RealFieldIndex<'_>,
    parent: usize,
) -> Option<surface::PositionalFrame> {
    let local_system = real_record(reals, parent, "local_sys")?;
    let slots = local_system_slots(local_system)?;
    let frame = crate::vecmath::local_system_transform(slots)?;
    (frame.rigid_mirrored(EPS_LOCAL_SYSTEM_RIGID) == Some(false)).then_some(())?;
    surface::PositionalFrame::new(
        [slots[9], slots[10], slots[11]],
        [slots[2], slots[5], slots[8]],
        [slots[0], slots[3], slots[6]],
    )
}

fn extrusion_surface_carrier(
    row_object: &ObjectRecord,
    row: &SurfaceRow,
    objects: &ObjectTree<'_>,
    integers: &IntegerFieldIndex<'_>,
    reals: &RealFieldIndex<'_>,
    namespace: LegacySurfaceNamespace,
) -> Option<LegacySurfaceCarrier> {
    let primitive = objects.child_with_prefix(row_object.offset, PRIMITIVE_PREFIX)?;
    let [_, v_min, _, v_max] = real_envelope(reals, row_object.offset)?;
    let frame = local_system_frame(reals, primitive.offset)?;
    match primitive.name.as_str() {
        "srf_prim_ptr(tab_cyl)" => {
            (v_max > v_min).then_some(())?;
            let curve = objects.child(Some(primitive.offset), "curve(spline)")?;
            let directrix = hermite_spline(curve, integers, reals)?;
            Some(LegacySurfaceCarrier {
                namespace,
                surface_id: row.id,
                geometry: LegacySurfaceGeometry::TabulatedCylinder {
                    frame,
                    directrix,
                    v_bounds: [v_min, v_max],
                },
                offset: primitive.offset,
            })
        }
        "srf_prim_ptr(ruled_srf)" => {
            (real_scalar(reals, primitive.offset, "height") == Some(0.0)).then_some(())?;
            let first_obj = objects.child(Some(primitive.offset), "curve_1(spline)")?;
            let second_obj = objects.child(Some(primitive.offset), "curve_2(spline)")?;
            let first = hermite_spline(first_obj, integers, reals)?;
            let second = hermite_spline(second_obj, integers, reals)?;
            let v_start = v_min.min(0.0);
            let v_end = v_max.max(1.0);
            (v_end > v_start).then_some(())?;
            Some(LegacySurfaceCarrier {
                namespace,
                surface_id: row.id,
                geometry: LegacySurfaceGeometry::RuledSpline {
                    frame,
                    first,
                    second,
                    v_bounds: [v_start, v_end],
                },
                offset: primitive.offset,
            })
        }
        _ => None,
    }
}

fn revolution_surface_carrier(
    row_object: &ObjectRecord,
    row: &SurfaceRow,
    objects: &ObjectTree<'_>,
    integers: &IntegerFieldIndex<'_>,
    reals: &RealFieldIndex<'_>,
    namespace: LegacySurfaceNamespace,
) -> Option<LegacySurfaceCarrier> {
    let primitive = objects.child_with_prefix(row_object.offset, PRIMITIVE_PREFIX)?;
    (primitive.name == "srf_prim_ptr(srf_rev)").then_some(())?;
    let [u_min, _, u_max, _] = real_envelope(reals, row_object.offset)?;
    (u_max > u_min).then_some(())?;
    let frame = local_system_frame(reals, primitive.offset)?;
    let curve = objects.child(Some(primitive.offset), "curve(spline)")?;
    let profile = hermite_spline(curve, integers, reals)?;
    Some(LegacySurfaceCarrier {
        namespace,
        surface_id: row.id,
        geometry: LegacySurfaceGeometry::RevolvedSpline {
            frame,
            profile,
            u_bounds: [u_min, u_max],
        },
        offset: primitive.offset,
    })
}

fn surface_row(row_object: &ObjectRecord, integers: &IntegerFieldIndex<'_>) -> Option<SurfaceRow> {
    let type_byte = u8::try_from(integer_field(integers, row_object.offset, "geom_type")?).ok()?;
    let kind = SurfaceKind::from_byte(type_byte)
        .or_else(|| (type_byte == 43).then_some(SurfaceKind::Revolution))?;
    let feature_id = u32::try_from(integer_field(integers, row_object.offset, "feat_id")?).ok()?;
    let id = u32::try_from(integer_field(integers, row_object.offset, "geom_id")?).ok()?;
    let boundary_type = match integer_field(integers, row_object.offset, "boundary_type")? {
        -1 => surface::BoundaryType::CodeF6,
        raw => surface::BoundaryType::from_byte(u8::try_from(raw).ok()?)?,
    };
    let orientation = integer_field(integers, row_object.offset, "orient")?;
    let reversed = match orientation {
        1 => false,
        -1 => true,
        _ => return None,
    };
    let next_surface =
        u32::try_from(integer_field(integers, row_object.offset, "next_geom_ptr")?).ok()?;
    Some(SurfaceRow {
        id,
        kind,
        feature_id,
        reversed,
        boundary_type,
        next_surface,
        offset: integer_record(integers, row_object.offset, "geom_id")?.offset,
    })
}

fn surface_carrier(
    row_object: &ObjectRecord,
    row: &SurfaceRow,
    objects: &ObjectTree<'_>,
    reals: &RealFieldIndex<'_>,
    namespace: LegacySurfaceNamespace,
) -> Option<LegacySurfaceCarrier> {
    enum AnalyticFamily {
        Plane,
        Cylinder,
        Cone,
        TorusOrSphere,
    }

    let primitive = objects.child_with_prefix(row_object.offset, PRIMITIVE_PREFIX)?;
    let (family, expected_name) = match row.kind {
        SurfaceKind::Plane => (AnalyticFamily::Plane, "srf_prim_ptr(plane)"),
        SurfaceKind::Cylinder => (AnalyticFamily::Cylinder, "srf_prim_ptr(cylinder)"),
        SurfaceKind::Cone => (AnalyticFamily::Cone, "srf_prim_ptr(cone)"),
        SurfaceKind::TorusOrSphere => (AnalyticFamily::TorusOrSphere, "srf_prim_ptr(torus)"),
        SurfaceKind::Spline => return None,
        SurfaceKind::Fillet | SurfaceKind::Revolution | SurfaceKind::Extrusion(_) => return None,
    };
    (primitive.name == expected_name).then_some(())?;

    let frame = local_system_frame(reals, primitive.offset)?;
    let geometry = match family {
        AnalyticFamily::Plane => LegacySurfaceGeometry::Plane { frame },
        AnalyticFamily::Cylinder => LegacySurfaceGeometry::Cylinder {
            frame,
            radius: real_scalar(reals, primitive.offset, "radius").and_then(PositiveLength::new)?,
        },
        AnalyticFamily::Cone => {
            // The legacy record signs the half angle: the magnitude is the half angle and the
            // sign gives the axis direction. The magnitude is an apex cone half angle, because
            // `decode::surfaces::prototypes` builds the same `radius = 0.0`, `ratio = 1.0`
            // cone from this carrier as the positional cone rows do.
            let signed_half_angle = real_scalar(reals, primitive.offset, "half_angle")?;
            let half_angle = surface::ApexConeHalfAngle::new(signed_half_angle.abs())?;
            LegacySurfaceGeometry::Cone {
                frame: if signed_half_angle.is_sign_positive() {
                    frame
                } else {
                    frame.with_reversed_axis()
                },
                half_angle,
                parameter_sign: signed_half_angle.signum(),
            }
        }
        AnalyticFamily::TorusOrSphere => {
            let major_radius =
                real_scalar(reals, primitive.offset, "radius1").filter(|radius| *radius >= 0.0)?;
            let minor_radius =
                real_scalar(reals, primitive.offset, "radius2").and_then(PositiveLength::new)?;
            if major_radius == 0.0 {
                LegacySurfaceGeometry::Sphere {
                    frame,
                    radius: minor_radius,
                }
            } else {
                LegacySurfaceGeometry::Torus {
                    frame,
                    major_radius: PositiveLength::new(major_radius)?,
                    minor_radius,
                }
            }
        }
    };
    Some(LegacySurfaceCarrier {
        namespace,
        surface_id: row.id,
        geometry,
        offset: primitive.offset,
    })
}

/// The sign of the pcurve parameters of each face, taken from the first legacy
/// carrier of that face: the cone parameter sign for a cone, `1.0` for other
/// carriers.
///
/// A cone with a negative half angle is emitted with its axis reversed and its
/// reference direction kept. The transverse direction reverses with the axis,
/// so the same model point has both parameters negated.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct LegacyChartSigns(BTreeMap<u32, f64>);

impl LegacyChartSigns {
    pub(crate) fn new(carriers: &[LegacySurfaceCarrier]) -> Self {
        let mut signs = BTreeMap::new();
        for carrier in carriers {
            signs
                .entry(carrier.surface_id)
                .or_insert(match carrier.geometry {
                    LegacySurfaceGeometry::Cone { parameter_sign, .. } => parameter_sign,
                    _ => 1.0,
                });
        }
        Self(signs)
    }

    pub(crate) fn canonicalize(&self, face_id: u32, endpoints: [[f64; 2]; 2]) -> [[f64; 2]; 2] {
        let sign = self.0.get(&face_id).copied().unwrap_or(1.0);
        endpoints.map(|uv| uv.map(|parameter| parameter * sign))
    }

    fn canonical_path(&self, mut path: TwoChartPcurveSamples) -> TwoChartPcurveSamples {
        let signs = path
            .faces
            .map(|face| self.0.get(&face).copied().unwrap_or(1.0));
        for sample in &mut path.samples {
            for (uv, sign) in sample.iter_mut().zip(signs) {
                *uv = uv.map(|parameter| parameter * sign);
            }
        }
        path
    }
}

fn real_vector_array(
    records: &RealFieldIndex<'_>,
    parent: usize,
    name: &str,
) -> Option<Vec<[f64; 3]>> {
    let record = real_record(records, parent, name)?;
    let NumericPayload::Array(array) = &record.payload else {
        return None;
    };
    let dimensions = array.dimensions();
    let [_, width] = dimensions else {
        return None;
    };
    if *width != 3 {
        return None;
    }
    let values = real_array_values(record)?;
    let mut vectors = Vec::new();
    vectors.extend(values.as_chunks::<3>().0.iter().copied());
    Some(vectors)
}

fn real_scalar_array(records: &RealFieldIndex<'_>, parent: usize, name: &str) -> Option<Vec<f64>> {
    let record = real_record(records, parent, name)?;
    let NumericPayload::Array(array) = &record.payload else {
        return None;
    };
    let dimensions = array.dimensions();
    if dimensions.len() != 1 {
        return None;
    }
    real_array_values(record)
}

fn real_array_values(record: &RealRecord) -> Option<Vec<f64>> {
    let NumericPayload::Array(array) = &record.payload else {
        return None;
    };
    let mut values = Vec::new();
    values.extend(
        array
            .runs()
            .iter()
            .flat_map(|run| std::iter::repeat_n(run.value.value(), index_from_u32(run.count))),
    );
    Some(values)
}

fn integer_record<'a>(
    records: &'a IntegerFieldIndex<'a>,
    parent: usize,
    name: &str,
) -> Option<&'a legacy::IntegerRecord> {
    records.get(&(parent, name)).copied().flatten()
}

fn integer_field(records: &IntegerFieldIndex<'_>, parent: usize, name: &str) -> Option<i32> {
    let record = integer_record(records, parent, name)?;
    record.payload.scalar().copied()
}

fn integer_pair(records: &IntegerFieldIndex<'_>, parent: usize, name: &str) -> Option<[i32; 2]> {
    let record = integer_record(records, parent, name)?;
    let NumericPayload::Array(array) = &record.payload else {
        return None;
    };
    if record.payload.element_count() != 2 {
        return None;
    }
    let mut values = array
        .runs()
        .iter()
        .flat_map(|run| std::iter::repeat_n(run.value, index_from_u32(run.count)));
    Some([values.next()?, values.next()?])
}

fn real_record<'a>(
    records: &'a RealFieldIndex<'a>,
    parent: usize,
    name: &str,
) -> Option<&'a RealRecord> {
    records.get(&(parent, name)).copied().flatten()
}

fn real_scalar(records: &RealFieldIndex<'_>, parent: usize, name: &str) -> Option<f64> {
    let record = real_record(records, parent, name)?;
    record.payload.scalar().map(|value| value.value())
}

pub(crate) fn local_system_slots(record: &RealRecord) -> Option<[f64; 12]> {
    let NumericPayload::Array(array) = &record.payload else {
        return None;
    };
    (array.dimensions() == [4, 3]).then_some(())?;
    let mut slots = [0.0; 12];
    let values = array
        .runs()
        .iter()
        .flat_map(|run| std::iter::repeat_n(run.value.value(), index_from_u32(run.count)));
    for (slot, value) in slots.iter_mut().zip(values) {
        *slot = value;
    }
    Some(slots)
}

#[cfg(test)]
mod tests {
    use super::{
        scan as scan_checked, LegacyChartSigns, LegacySurfaceCarrier, LegacySurfaceGeometry,
        LegacySurfaceNamespace,
    };
    use crate::legacy::{
        ObjectPayload, Persistence, Real, RealPayload, RealRecord, RealRun, ValueRecord,
    };
    use crate::test_support::{fixture_offset, object};
    use crate::test_support::{integer_record, real_record};

    fn scan(persistence: &Persistence) -> super::LegacyGeometryScan {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        scan_checked(&ctx, persistence).expect("scan the container")
    }

    use cadmpeg_ir::scalar::PositiveLength;

    fn real(value: f64) -> String {
        format!("{:016X}", value.to_bits())
    }

    fn frame(
        origin: [f64; 3],
        axis: [f64; 3],
        ref_direction: [f64; 3],
    ) -> crate::surface::PositionalFrame {
        let Some(frame) = crate::surface::PositionalFrame::new(origin, axis, ref_direction) else {
            panic!("the test states a finite origin and an orthonormal direction pair");
        };
        frame
    }

    fn fixture(radius: f64, conflicting: bool) -> Vec<u8> {
        let mut data = format!(
            r"#UGC:2 PART 1
#-END_OF_UGC_HEADER
#P_OBJECT 6
@Sld_VisGeom 1 0
@active_geom 2 0
@srf_array 3 0
@geom_type 4 1
@geom_id 5 1
@feat_id 6 1
@boundary_type 7 1
@next_geom_ptr 8 1
@orient 9 1
@srf_prim_ptr(cylinder) 10 0
@local_sys 11 2
@radius 12 2
@principal_sys_units 13 10
0 13 millimeter Newton Second (mmNs)
0 1 ->
1 2 ->
2 3 [1]
3 3 ->
4 4 36
4 5 42
4 6 7
4 7 0
4 8 0
4 9 1
4 10 ->
5 11 [4][3]
$3FF,0,0,0,3FF,0,0,0,3FF,0,0,0
5 12 {}
",
            real(radius)
        );
        if conflicting {
            data.push_str("5 12 ");
            data.push_str(&real(radius + 1.0));
            data.push('\n');
        }
        data.push_str("#END_OF_P_OBJECT\n#Pro/ENGINEER  TM  Version H-01-21\n");
        data.into_bytes()
    }

    fn spline_real_array(
        parent: &str,
        name: &str,
        dimensions: Vec<u32>,
        values: impl IntoIterator<Item = f64>,
        offset: usize,
    ) -> crate::legacy::RealRecord {
        let runs = values
            .into_iter()
            .map(|value| RealRun {
                count: 1,
                value: Real::from_bits(value.to_bits()),
            })
            .collect();
        ValueRecord {
            name: name.to_string(),
            attribute_id: 0,
            scope_offset: 0,
            parent: Some(fixture_offset(parent)),
            depth: 0,
            payload: { RealPayload::array(dimensions, runs) }
                .expect("numeric array work admission"),
            offset,
        }
    }

    fn surface_persistence(
        prefix: &str,
        primitive_name: &str,
        geom_type: i32,
        real_values: impl FnOnce(&str) -> Vec<RealRecord>,
    ) -> Persistence {
        let root = format!("{prefix}_root");
        let branch = format!("{prefix}_branch");
        let array = format!("{prefix}_array");
        let row = format!("{prefix}_row");
        let primitive = format!("{prefix}_primitive");
        let objects = vec![
            object(&root, "Sld_VisGeom", None, ObjectPayload::Arrow),
            object(&branch, "active_geom", Some(&root), ObjectPayload::Arrow),
            object(
                &array,
                "srf_array",
                Some(&branch),
                ObjectPayload::Array {
                    dimensions: vec![1],
                    elements: vec![row.clone()],
                },
            ),
            object(&row, "srf_array", Some(&array), ObjectPayload::Arrow),
            object(&primitive, primitive_name, Some(&row), ObjectPayload::Arrow),
        ];
        let integer_values = [
            ("geom_type", geom_type),
            ("geom_id", 42),
            ("feat_id", 7),
            ("boundary_type", 0),
            ("next_geom_ptr", 0),
            ("orient", 1),
        ]
        .into_iter()
        .zip(10..)
        .map(|((name, value), offset)| integer_record(&row, name, value, offset))
        .collect();
        Persistence {
            real_values: crate::legacy::TypedValues {
                rows: real_values(&primitive),
                unresolved: Vec::new(),
            },
            integer_values: crate::legacy::TypedValues {
                rows: integer_values,
                unresolved: Vec::new(),
            },
            objects,
            ..Persistence::default()
        }
    }

    fn cone_persistence(signed_half_angle: Option<f64>) -> Persistence {
        surface_persistence("cone", "srf_prim_ptr(cone)", 37, |primitive| {
            let mut real_values = vec![spline_real_array(
                primitive,
                "local_sys",
                vec![4, 3],
                [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 3.0],
                20,
            )];
            if let Some(signed_half_angle) = signed_half_angle {
                real_values.push(real_record(primitive, "half_angle", signed_half_angle, 21));
            }
            real_values
        })
    }

    fn torus_persistence(major_radius: f64, minor_radius: f64) -> Persistence {
        surface_persistence("torus", "srf_prim_ptr(torus)", 38, |primitive| {
            vec![
                spline_real_array(
                    primitive,
                    "local_sys",
                    vec![4, 3],
                    [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 2.0, 3.0],
                    20,
                ),
                real_record(primitive, "radius1", major_radius, 21),
                real_record(primitive, "radius2", minor_radius, 22),
            ]
        })
    }

    #[test]
    fn a_run_length_array_is_charged_before_it_is_expanded() {
        let count = 4_000_000_000;
        let persistence = surface_persistence("cone", "srf_prim_ptr(cone)", 37, |primitive| {
            let mut record = real_record(primitive, "params", 0.0, 20);
            let value = Real::from_bits(0);
            record.payload = RealPayload::array(vec![count], vec![RealRun { count, value }])
                .expect("one run states every element");
            vec![record]
        });
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        assert!(matches!(
            scan_checked(&ctx, &persistence),
            Err(cadmpeg_core::CodecError::ResourceLimit(_))
        ));
    }

    #[test]
    fn a_surface_row_that_does_not_read_is_reported() {
        let mut persistence = cone_persistence(Some(0.5));
        for record in &mut persistence.integer_values.rows {
            if record.name == "orient" {
                record.payload = crate::legacy::NumericPayload::Scalar { value: 0 };
            }
        }
        let result = scan(&persistence);
        assert!(result.rows.is_empty());
        assert_eq!(result.unread, [fixture_offset("cone_row")]);

        let data = String::from_utf8(fixture(2.0, false)).expect("ASCII fixture");
        let data = data.replace("@geom_type", "@geom_typo").into_bytes();
        let kind = crate::loss::CreoLossCode::LegacyGeometryUnread.kind();
        assert!(crate::test_support::decode_prt(&data)
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == kind));
    }

    #[test]
    fn extracts_row_major_cylinder_carrier_from_active_namespace() {
        let data = fixture(2.0, false);
        let persistence = crate::test_support::legacy_persistence(&data);
        let result = scan(&persistence);

        assert_eq!(result.rows.len(), 1);
        assert_eq!(result.carriers.len(), 1);
        assert_eq!(
            result.carriers[0].namespace,
            LegacySurfaceNamespace::Visible
        );
        assert_eq!(result.rows[0].id, 42);
        assert_eq!(
            result.carriers[0].geometry,
            LegacySurfaceGeometry::Cylinder {
                frame: frame([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
                radius: PositiveLength::new(2.0).expect("positive radius"),
            }
        );
    }

    #[test]
    fn conflicting_complete_scalar_fields_withhold_legacy_carrier() {
        let data = fixture(2.0, true);
        let persistence = crate::test_support::legacy_persistence(&data);
        let result = scan(&persistence);

        assert_eq!(result.rows.len(), 1);
        assert!(result.carriers.is_empty());
    }

    #[test]
    fn a_left_handed_local_system_withholds_the_legacy_carrier() {
        let data = String::from_utf8(fixture(2.0, false))
            .expect("ASCII fixture")
            .replace(
                "$3FF,0,0,0,3FF,0,0,0,3FF,0,0,0",
                "$3FF,0,0,0,BFF,0,0,0,3FF,0,0,0",
            )
            .into_bytes();
        let persistence = crate::test_support::legacy_persistence(&data);

        assert!(persistence
            .real_values
            .rows
            .iter()
            .any(|record| record.name == "local_sys"));
        assert!(persistence.real_values.unresolved.is_empty());

        let result = scan(&persistence);

        assert_eq!(result.rows.len(), 1);
        assert!(result.carriers.is_empty());
    }

    #[test]
    fn converts_full_spline_derivative_grid_to_boundary_order() {
        let points = vec![[0.0; 3]; 3 * 2];
        let u_parameters = [0.0, 0.5, 1.0];
        let v_parameters = [0.0, 1.0];
        let vector = |value: f64| [value, value, value];
        let u_tangents = (0..6)
            .map(|value| vector(f64::from(value)))
            .collect::<Vec<_>>();
        let v_tangents = (10..16)
            .map(|value| vector(f64::from(value)))
            .collect::<Vec<_>>();
        let mixed_derivatives = (20..26)
            .map(|value| vector(f64::from(value)))
            .collect::<Vec<_>>();

        let spline = crate::interpolation_grid::InterpolationGrid::from_full_tangent_grid(
            points,
            u_parameters.to_vec(),
            v_parameters.to_vec(),
            &u_tangents,
            &v_tangents,
            &mixed_derivatives,
        )
        .expect("construct the interpolation grid")
        .expect("complete full derivative grid");
        let u_derivatives = spline.u_derivatives();
        let v_derivatives = spline.v_derivatives();
        let mixed_derivatives = spline.mixed_derivatives();

        assert_eq!(u_derivatives, [0.0, 1.0, 4.0, 5.0].map(vector));
        assert_eq!(
            v_derivatives,
            [10.0, 12.0, 14.0, 11.0, 13.0, 15.0].map(vector)
        );
        assert_eq!(*mixed_derivatives, [20.0, 21.0, 24.0, 25.0].map(vector));
    }

    #[test]
    fn legacy_cone_half_angle_magnitude_takes_the_apex_cone_interval() {
        let refused = [
            0.0,
            -0.0,
            std::f64::consts::FRAC_PI_2,
            -std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ];
        for signed_half_angle in refused {
            let result = scan(&cone_persistence(Some(signed_half_angle)));
            assert_eq!(result.rows.len(), 1);
            assert!(
                result.carriers.is_empty(),
                "{signed_half_angle} is outside the apex cone interval"
            );
        }

        let largest_admitted = f64::from_bits(std::f64::consts::FRAC_PI_2.to_bits() - 1);
        let smallest_admitted = f64::MIN_POSITIVE;
        for (signed_half_angle, half_angle, parameter_sign) in [
            (largest_admitted, largest_admitted, 1.0),
            (-largest_admitted, largest_admitted, -1.0),
            (smallest_admitted, smallest_admitted, 1.0),
            (-smallest_admitted, smallest_admitted, -1.0),
        ] {
            let result = scan(&cone_persistence(Some(signed_half_angle)));
            assert_eq!(result.rows.len(), 1);
            assert_eq!(result.carriers.len(), 1);
            assert_eq!(
                result.carriers[0].geometry,
                LegacySurfaceGeometry::Cone {
                    frame: frame(
                        [1.0, 2.0, 3.0],
                        if parameter_sign > 0.0 {
                            [0.0, 0.0, 1.0]
                        } else {
                            [-0.0, -0.0, -1.0]
                        },
                        [1.0, 0.0, 0.0],
                    ),
                    half_angle: crate::surface::ApexConeHalfAngle::new(half_angle)
                        .expect("apex cone half angle"),
                    parameter_sign,
                }
            );
        }
    }

    #[test]
    fn extracts_legacy_torus_and_zero_major_radius_sphere_carriers() {
        let torus = scan(&torus_persistence(4.0, 0.5));
        assert_eq!(torus.rows.len(), 1);
        assert_eq!(torus.carriers.len(), 1);
        assert_eq!(
            torus.carriers[0].geometry,
            LegacySurfaceGeometry::Torus {
                frame: frame([1.0, 2.0, 3.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                major_radius: PositiveLength::new(4.0).expect("positive radius"),
                minor_radius: PositiveLength::new(0.5).expect("positive radius"),
            }
        );

        let sphere = scan(&torus_persistence(0.0, 2.0));
        assert_eq!(sphere.rows.len(), 1);
        assert_eq!(sphere.carriers.len(), 1);
        assert_eq!(
            sphere.carriers[0].geometry,
            LegacySurfaceGeometry::Sphere {
                frame: frame([1.0, 2.0, 3.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                radius: PositiveLength::new(2.0).expect("positive radius"),
            }
        );
    }

    #[test]
    fn a_reversed_legacy_cone_axis_negates_both_chart_parameters() {
        let carriers = [LegacySurfaceCarrier {
            namespace: LegacySurfaceNamespace::Visible,
            surface_id: 42,
            geometry: LegacySurfaceGeometry::Cone {
                frame: frame([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
                half_angle: crate::surface::ApexConeHalfAngle::new(std::f64::consts::FRAC_PI_4)
                    .expect("apex cone half angle"),
                parameter_sign: -1.0,
            },
            offset: 0,
        }];

        assert_eq!(
            LegacyChartSigns::new(&carriers)
                .canonicalize(42, [[0.0, 2.0], [std::f64::consts::PI, -3.0]]),
            [[0.0, -2.0], [-std::f64::consts::PI, 3.0]],
        );
        let path = crate::curve::TwoChartPcurveSamples {
            curve_id: 7,
            faces: [42, 43],
            samples: vec![[[0.0, 2.0], [5.0, 6.0]], [[1.0, -3.0], [7.0, 8.0]]],
            offset: 0,
        };
        assert_eq!(
            LegacyChartSigns::new(&carriers)
                .canonical_path(path)
                .samples,
            [[[0.0, -2.0], [5.0, 6.0]], [[-1.0, 3.0], [7.0, 8.0]]],
            "only the chart of the reversed cone changes sign"
        );
    }

    #[test]
    fn negated_parameters_keep_the_model_point_of_a_reversed_legacy_cone() {
        let signed_half_angle = -0.5_f64;
        let result = scan(&cone_persistence(Some(signed_half_angle)));
        let [carrier] = result.carriers.as_slice() else {
            panic!("one cone carrier expected");
        };
        let LegacySurfaceGeometry::Cone {
            frame, half_angle, ..
        } = &carrier.geometry
        else {
            panic!("cone expected");
        };
        let [u, v] = [0.7_f64, -2.0_f64];
        let radius = v * signed_half_angle.tan();
        let source = [1.0 + radius * u.cos(), 2.0 + radius * u.sin(), 3.0 + v];
        let [[u, v], _] = LegacyChartSigns::new(&result.carriers)
            .canonicalize(carrier.surface_id, [[u, v], [0.0, 0.0]]);
        let (axis, reference) = (frame.axis(), frame.ref_direction());
        let transverse = <[f64; 3]>::from(
            cadmpeg_ir::math::Vector3::from(axis).cross(cadmpeg_ir::math::Vector3::from(reference)),
        );
        let radius = v * half_angle.get().get().tan();
        let emitted: [f64; 3] = std::array::from_fn(|index| {
            frame.origin()[index]
                + v * axis[index]
                + radius * (u.cos() * reference[index] + u.sin() * transverse[index])
        });
        assert!(
            crate::vecmath::points_agree_within(source, emitted, 1.0e-12),
            "{source:?} and {emitted:?} are one model point"
        );
    }

    #[test]
    fn extracts_legacy_active_quilt_roots_only_when_unconsumed() {
        let data = br"#UGC:2 PART 1
#-END_OF_UGC_HEADER
#P_OBJECT 6
@Sld_VisGeom 1 0
@active_geom 2 0
@qlt_array 3 0
@data_type 4 1
@used_by_feat_id 5 1
@first_geom_ptr 6 1
@principal_sys_units 7 10
0 7 millimeter Newton Second (mmNs)
0 1 ->
1 2 ->
2 3 [2]
3 3 ->
4 4 57
4 5 -1
4 6 41
3 3 ->
4 4 57
4 5 12
4 6 55
";
        let persistence = crate::test_support::legacy_persistence(data);
        let result = scan(&persistence);
        assert_eq!(result.quilt_roots, vec![41]);
    }

    #[test]
    fn extracts_legacy_fillet_tab_cyl_and_ruled_spline_carriers() {
        let data = format!(
            r"#UGC:2 PART 1
#-END_OF_UGC_HEADER
#P_OBJECT 6
@Sld_VisGeom 1 0
@active_geom 2 0
@srf_array 3 0
@geom_type 4 1
@geom_id 5 1
@feat_id 6 1
@boundary_type 7 1
@next_geom_ptr 8 1
@orient 9 1
@envlp 10 2
@srf_prim_ptr(fillet_srf) 11 0
@offset_type 12 1
@pnt_spline 13 0
@ctr_spline 14 0
@tan_spline 15 0
@type 16 1
@tan_cond 17 1
@i_pnts 18 2
@tangts 19 2
@params 20 2
@srf_prim_ptr(tab_cyl) 21 0
@local_sys 22 2
@curve(spline) 23 0
@srf_prim_ptr(ruled_srf) 24 0
@height 25 2
@curve_1(spline) 26 0
@curve_2(spline) 27 0
@principal_sys_units 28 10
@par_v_0 29 2
@par_v_1 30 2
0 28 millimeter Newton Second (mmNs)
0 1 ->
1 2 ->
2 3 [5]
3 3 ->
4 4 41
4 5 101
4 6 7
4 7 0
4 8 0
4 9 1
4 10 [2][2]
$0,0
${p1},{p1}
4 11 ->
5 12 0
5 29 0
5 30 {p1}
5 13 ->
6 16 12
6 17 0
6 18 [2][3]
$0,0,{p2}
${p5},0,{p2}
6 19 [2][3]
${p5},0,0
${p5},0,0
6 20 [2]
$0,{p1}
5 14 ->
6 16 12
6 17 0
6 18 [2][3]
$0,{p2},{p2}
${p5},{p2},{p2}
6 19 [2][3]
${p5},0,0
${p5},0,0
6 20 [2]
$0,{p1}
5 15 ->
6 16 12
6 17 3
6 18 [2][3]
${p1},0,0
${p1},0,0
6 19 [2][3]
$0,0,0
$0,0,0
6 20 [2]
$0,{p1}
3 3 ->
4 4 41
4 5 102
4 6 7
4 7 0
4 8 0
4 9 1
4 10 [2][2]
$0,0
${p1},{p1}
4 11 ->
5 12 1
5 29 0
5 30 {p1}
5 13 ->
6 16 12
6 17 0
6 18 [2][3]
$0,0,{p2}
${p5},0,{p2}
6 19 [2][3]
${p5},0,0
${p5},0,0
6 20 [2]
$0,{p1}
5 14 ->
6 16 12
6 17 0
6 18 [2][3]
$0,{p2},{p2}
${p5},{p2},{p2}
6 19 [2][3]
${p5},0,0
${p5},0,0
6 20 [2]
$0,{p1}
5 15 ->
6 16 12
6 17 3
6 18 [2][3]
${p1},0,0
${p1},0,0
6 19 [2][3]
$0,0,0
$0,0,0
6 20 [2]
$0,{p1}
3 3 ->
4 4 42
4 5 103
4 6 8
4 7 0
4 8 0
4 9 1
4 10 [2][2]
$0,0
${p1},{p5}
4 21 ->
5 22 [4][3]
${p1},0,0,0,{p1},0,0,0,{p1},0,0,0
5 23 ->
6 16 12
6 17 0
6 18 [2][3]
$0,0,0
${p2},0,0
6 19 [2][3]
${p2},0,0
${p2},0,0
6 20 [2]
$0,{p1}
3 3 ->
4 4 42
4 5 104
4 6 9
4 7 0
4 8 0
4 9 1
4 10 [2][2]
$0,0
${p1},{p1}
4 24 ->
5 22 [4][3]
${p1},0,0,0,{p1},0,0,0,{p1},0,0,0
5 25 0
5 26 ->
6 16 12
6 17 0
6 18 [2][3]
$0,0,0
${p2},0,0
6 19 [2][3]
${p2},0,0
${p2},0,0
6 20 [2]
$0,{p1}
5 27 ->
6 16 12
6 17 0
6 18 [2][3]
$0,0,{p5}
${p2},0,{p5}
6 19 [2][3]
${p2},0,0
${p2},0,0
6 20 [2]
$0,{p1}
3 3 ->
4 4 42
4 5 105
4 6 9
4 7 0
4 8 0
4 9 1
4 10 [2][2]
$0,0
${p1},{p1}
4 24 ->
5 22 [4][3]
${p1},0,0,0,{p1},0,0,0,{p1},0,0,0
5 25 {p2}
5 26 ->
6 16 12
6 17 0
6 18 [2][3]
$0,0,0
${p2},0,0
6 19 [2][3]
${p2},0,0
${p2},0,0
6 20 [2]
$0,{p1}
5 27 ->
6 16 12
6 17 0
6 18 [2][3]
$0,0,{p5}
${p2},0,{p5}
6 19 [2][3]
${p2},0,0
${p2},0,0
6 20 [2]
$0,{p1}
",
            p1 = real(1.0),
            p2 = real(2.0),
            p5 = real(5.0),
        );
        let persistence = crate::test_support::legacy_persistence(data.as_bytes());
        let result = scan(&persistence);
        assert_eq!(result.rows.len(), 5);
        let ids: Vec<u32> = result.carriers.iter().map(|c| c.surface_id).collect();
        assert_eq!(ids, vec![101, 102, 103, 104]);
        assert!(matches!(
            result.carriers[0].geometry,
            LegacySurfaceGeometry::Fillet(_)
        ));
        assert!(matches!(
            result.carriers[1].geometry,
            LegacySurfaceGeometry::Fillet(_)
        ));
        assert!(matches!(
            result.carriers[2].geometry,
            LegacySurfaceGeometry::TabulatedCylinder { v_bounds, .. } if v_bounds == [0.0, 5.0]
        ));
        assert!(matches!(
            result.carriers[3].geometry,
            LegacySurfaceGeometry::RuledSpline { v_bounds, .. } if v_bounds == [0.0, 1.0]
        ));

        let refused_offset = data.replace("5 12 1\n", "5 12 2\n");
        let refused_persistence =
            crate::test_support::legacy_persistence(refused_offset.as_bytes());
        let refused_ids: Vec<u32> = scan(&refused_persistence)
            .carriers
            .iter()
            .map(|c| c.surface_id)
            .collect();
        assert_eq!(refused_ids, vec![101, 103, 104]);
    }

    #[test]
    fn extracts_legacy_quilt_entries_with_quilt_id_and_next_quilt_ptr() {
        let data = "\
@Sld_VisGeom 1 0
0 1 ->
@active_geom 2 0
1 2 ->
@qlt_array 3 0
2 3 [3]
3 3 ->
@quilt_id 4 1
4 4 100
@data_type 5 1
4 5 57
@first_geom_ptr 6 1
4 6 10
@used_by_feat_id 7 1
4 7 -1
@next_quilt_ptr 8 1
4 8 200
3 3 ->
4 4 150
4 5 57
4 6 15
4 7 42
4 8 200
3 3 ->
4 4 200
4 5 57
4 6 20
4 7 -1
4 8 0
";
        let persistence = crate::test_support::legacy_persistence(data.as_bytes());
        let result = scan(&persistence);
        assert_eq!(result.quilt_roots, vec![10, 20]);
        assert_eq!(
            result.quilt_entries,
            vec![
                super::LegacyQuiltEntry {
                    quilt_id: 100,
                    first_geom_ptr: 10,
                    next_quilt_ptr: 200,
                },
                super::LegacyQuiltEntry {
                    quilt_id: 200,
                    first_geom_ptr: 20,
                    next_quilt_ptr: 0,
                },
            ]
        );
    }

    #[test]
    fn maps_negative_one_boundary_type_flips_hermite_and_decodes_revolved_spline() {
        let real = |v: f64| format!("{:016X}", v.to_bits());
        let data = format!(
            "\
@Sld_VisGeom 1 0
0 1 ->
@active_geom 2 0
1 2 ->
@srf_array 3 0
2 3 [4]
3 3 ->
@geom_type 4 1
4 4 34
@geom_id 5 1
4 5 201
@feat_id 6 1
4 6 1
@boundary_type 7 1
4 7 -1
@next_geom_ptr 8 1
4 8 0
@orient 9 1
4 9 1
@envlp 10 2
4 10 [2][2]
$0,0
${p1},{p1}
@srf_prim_ptr(plane) 11 0
4 11 ->
@local_sys 12 2
5 12 [4][3]
${p1},0,0,0,{p1},0,0,0,{p1},0,0,0
3 3 ->
4 4 34
4 5 202
4 6 1
4 7 -2
4 8 0
4 9 1
4 10 [2][2]
$0,0
${p1},{p1}
4 11 ->
5 12 [4][3]
${p1},0,0,0,{p1},0,0,0,{p1},0,0,0
3 3 ->
4 4 44
4 5 203
4 6 1
4 7 0
4 8 0
4 9 1
4 10 [2][2]
$0,0
${p1},{p2}
@srf_prim_ptr(tab_cyl) 13 0
4 13 ->
5 12 [4][3]
${p1},0,0,0,{p1},0,0,0,{p1},0,0,0
@curve(spline) 14 0
5 14 ->
@type 15 1
6 15 12
@flip 16 1
6 16 -1
@i_pnts 17 2
6 17 [2][3]
$0,0,0
${p2},0,0
@tangts 18 2
6 18 [2][3]
${p2},0,0
${p2},0,0
@params 19 2
6 19 [2]
$0,{p1}
3 3 ->
4 4 43
4 5 204
4 6 1
4 7 0
4 8 0
4 9 1
4 10 [2][2]
$0,0
${pi},{p1}
@srf_prim_ptr(srf_rev) 20 0
4 20 ->
5 12 [4][3]
${p1},0,0,0,{p1},0,0,0,{p1},0,0,0
5 14 ->
6 15 12
6 16 1
6 17 [2][3]
${p2},0,0
${p2},0,{p1}
6 18 [2][3]
$0,0,{p1}
$0,0,{p1}
6 19 [2]
$0,{p1}
",
            p1 = real(1.0),
            p2 = real(2.0),
            pi = real(std::f64::consts::PI),
        );
        let persistence = crate::test_support::legacy_persistence(data.as_bytes());
        let result = scan(&persistence);
        // Row 202 with boundary_type = -2 is refused; 201 (-1 -> CodeF6), 203, 204 are kept.
        assert_eq!(
            result.rows.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![201, 203, 204]
        );
        assert_eq!(
            result.rows[0].boundary_type,
            crate::surface::BoundaryType::CodeF6
        );
        assert_eq!(result.rows[2].kind, crate::surface::SurfaceKind::Revolution);

        // Flipped tab_cyl directrix starts at x=2 and ends at x=0 with negated tangents.
        let tab = result
            .carriers
            .iter()
            .find(|c| c.surface_id == 203)
            .expect("flipped tab_cyl carrier");
        match &tab.geometry {
            LegacySurfaceGeometry::TabulatedCylinder { directrix, .. } => {
                assert_eq!(directrix.points, vec![[2.0, 0.0, 0.0], [0.0, 0.0, 0.0]]);
                assert_eq!(directrix.tangents, vec![[-2.0, 0.0, 0.0], [-2.0, 0.0, 0.0]]);
            }
            other => panic!("expected TabulatedCylinder, got {other:?}"),
        }

        // Revolved spline captures the local system, angular bounds, and profile spline.
        let rev = result
            .carriers
            .iter()
            .find(|c| c.surface_id == 204)
            .expect("revolved spline carrier");
        assert!(matches!(
            &rev.geometry,
            LegacySurfaceGeometry::RevolvedSpline { u_bounds, profile, .. }
                if (u_bounds[0] - 0.0).abs() < 1.0e-12
                    && (u_bounds[1] - std::f64::consts::PI).abs() < 1.0e-12
                    && profile.points.len() == 2
        ));
    }
}
