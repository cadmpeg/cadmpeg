// SPDX-License-Identifier: Apache-2.0
//! In-place edits to a retained native partition with a stable entity graph.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::Annotations;
use cadmpeg_parasolid::xt::encode::metres;

pub(crate) fn patch_partition(
    ir: &CadIr,
    annotations: &Annotations,
    source: Option<&crate::writer::RetainedImage<'_>>,
    scale: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(String, Vec<u8>)>, CodecError> {
    if !crate::writer::requires_native_partition(ir) {
        return Ok(None);
    }
    let Some(image) = source else {
        return Ok(None);
    };
    let scan = &image.scan;
    let Some(selected) = crate::container::select_active_parasolid_site(scan) else {
        return Ok(None);
    };
    let crate::container::Section::Block(block) = selected.section else {
        return Ok(None);
    };
    if block
        .ps_streams
        .first()
        .map(|stream| stream.payload.as_slice())
        != Some(block.payload.as_slice())
    {
        return Ok(None);
    }
    let key = named_site(block);
    let mut streams = scan
        .blocks
        .iter()
        .filter(|candidate| named_site(candidate) == key)
        .flat_map(|candidate| {
            let section = crate::container::Section::Block(candidate);
            candidate.ps_streams.iter().filter_map(move |stream| {
                crate::parasolid::is_body_stream(&stream.header).then_some(
                    crate::container::ActiveParasolidSite {
                        section,
                        offset: stream.offset,
                        payload: &stream.payload,
                        header: &stream.header,
                    },
                )
            })
        })
        .collect::<Vec<_>>();
    crate::decode::order_partition_streams(&mut streams);
    let native = match ctx.run_part(|| image.partition(ctx, &streams))? {
        Ok(native) => native,
        Err(error) => return Err(CodecError::malformed(error)),
    };
    let native = native.as_ref();
    let display = DisplayIndex::of(ir);
    if native.faces.iter().any(|face| {
        let stated = display.stated(&face.id).and_then(|look| look.color);
        stated != face.color
    }) {
        return Err(CodecError::NotImplemented(
            "SLDPRT native partition patch cannot write changed face colours".into(),
        ));
    }
    if !same_pcurves(ir, native) {
        return Err(CodecError::NotImplemented(
            "SLDPRT native partition patch cannot write changed pcurve geometry or metadata".into(),
        ));
    }
    if !same_graph(ir, native) {
        return Ok(None);
    }
    if validate_changed_annotations(
        ir,
        annotations,
        native,
        block.section.source_stream().as_str(),
    )?
    .is_none()
    {
        return Ok(None);
    }

    let graph = cadmpeg_parasolid::xt::topology::Graph::parse(
        &block.payload,
        &cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout,
    );
    let point_values = graph
        .of_kind(cadmpeg_parasolid::xt::node_kind::NodeKind::Point)
        .filter_map(|node| Some((node.pos(), node.point_coordinate_offset()?)))
        .collect::<HashMap<_, _>>();
    let record_ends = graph
        .nodes()
        .map(|node| (node.pos(), node.end()))
        .collect::<HashMap<_, _>>();
    let mut payload = block.payload.clone();
    if patch_points(ir, annotations, native, &point_values, &mut payload, scale)?.is_none() {
        return Ok(None);
    }
    if patch_surfaces(ir, annotations, native, &record_ends, &mut payload, scale)?.is_none() {
        return Ok(None);
    }
    if patch_curves(ir, annotations, native, &record_ends, &mut payload, scale)?.is_none() {
        return Ok(None);
    }
    Ok(Some((
        block.section.source_stream().as_str().to_owned(),
        payload,
    )))
}

fn validate_changed_annotations(
    ir: &CadIr,
    annotations: &Annotations,
    native: &crate::brep::site::Brep,
    section: &str,
) -> Result<Option<()>, CodecError> {
    let points = native
        .points
        .iter()
        .map(|value| (&value.id, value))
        .collect::<HashMap<_, _>>();
    let surfaces = native
        .surfaces
        .iter()
        .map(|value| (&value.id, value))
        .collect::<HashMap<_, _>>();
    let curves = native
        .curves
        .iter()
        .map(|value| (&value.id, value))
        .collect::<HashMap<_, _>>();
    for point in &ir.geometry.points {
        if points
            .get(&point.id)
            .is_some_and(|old| old.position().get() != point.position().get())
            && annotation_offset(annotations, &point.id, section)?.is_none()
        {
            return Ok(None);
        }
    }
    for surface in &ir.geometry.surfaces {
        if surfaces
            .get(&surface.id)
            .is_some_and(|old| old.geometry != surface.geometry)
            && annotation_offset(annotations, &surface.id, section)?.is_none()
        {
            return Ok(None);
        }
    }
    for curve in &ir.geometry.curves {
        if curves
            .get(&curve.id)
            .is_some_and(|old| old.geometry != curve.geometry)
            && annotation_offset(annotations, &curve.id, section)?.is_none()
        {
            return Ok(None);
        }
    }
    Ok(Some(()))
}

/// Where the changed carrier `id` was read in `section`, or `None` where the
/// decoder holds no position for it (a carrier it built itself): the patch
/// cannot write it, and the writer rebuilds the BREP instead.
fn annotation_offset(
    annotations: &Annotations,
    id: impl std::fmt::Display,
    section: &str,
) -> Result<Option<usize>, CodecError> {
    let id = id.to_string();
    let Some(provenance) = annotations.provenance.get(id.as_str()) else {
        return Ok(None);
    };
    let stream = provenance.stream();
    if stream != section {
        return Err(CodecError::malformed(format_args!(
            "SLDPRT mutation provenance for {id} references {stream}, not {section}"
        )));
    }
    if provenance.offset.is_none() {
        return Ok(None);
    }
    raw_annotation_offset(annotations, &id).map(Some)
}

fn raw_annotation_offset(
    annotations: &Annotations,
    id: impl std::fmt::Display,
) -> Result<usize, CodecError> {
    let id = id.to_string();
    let provenance = annotations.provenance.get(id.as_str()).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "SLDPRT mutation requires provenance annotation for {id}"
        ))
    })?;
    let offset = provenance.offset.ok_or_else(|| {
        CodecError::malformed(format_args!(
            "SLDPRT mutation requires provenance offset for {id}"
        ))
    })?;
    usize::try_from(offset).map_err(|_| {
        CodecError::malformed(format_args!(
            "SLDPRT mutation provenance offset for {id} exceeds address space"
        ))
    })
}

fn named_site(block: &crate::container::Block) -> String {
    let mut key = block.section.source_stream().as_str().to_ascii_lowercase();
    for suffix in ["partition", "deltas"] {
        if let Some(offset) = key.rfind(suffix) {
            key.truncate(offset);
            break;
        }
    }
    key.trim_end_matches(['-', '/', '_']).to_owned()
}

fn same_pcurves(ir: &CadIr, native: &crate::brep::site::Brep) -> bool {
    let current = ir
        .geometry
        .pcurves
        .iter()
        .map(|pcurve| (&pcurve.id, pcurve))
        .collect::<HashMap<_, _>>();
    current.len() == ir.geometry.pcurves.len()
        && current.len() == native.pcurves.len()
        && native.pcurves.iter().all(|pcurve| {
            current
                .get(&pcurve.id)
                .is_some_and(|current| *current == pcurve)
        })
}

fn same_graph(ir: &CadIr, native: &crate::brep::site::Brep) -> bool {
    same_pcurves(ir, native)
        && ir
            .geometry
            .bodies
            .iter()
            .map(|v| (&v.id, v.kind))
            .eq(native.bodies.iter().map(|v| (&v.id, v.kind)))
        && ir
            .geometry
            .regions
            .iter()
            .map(|v| {
                (
                    &v.id,
                    &v.body,
                    &v.unstated,
                    v.stated_shells().collect::<Vec<_>>(),
                )
            })
            .eq(native.regions.iter().map(|v| {
                (
                    &v.id,
                    &v.body,
                    &v.unstated,
                    v.stated_shells().collect::<Vec<_>>(),
                )
            }))
        && ir
            .geometry
            .shells
            .iter()
            .map(|v| (&v.id, &v.region, &v.members))
            .eq(native.shells.iter().map(|v| (&v.id, &v.region, &v.members)))
        && ir
            .geometry
            .faces
            .iter()
            .map(|v| (&v.id, &v.shell, &v.surface, v.sense, &v.loops, v.color))
            .eq(native
                .faces
                .iter()
                .map(|v| (&v.id, &v.shell, &v.surface, v.sense, &v.loops, v.color)))
        && ir
            .geometry
            .loops
            .iter()
            .map(|v| (&v.id, &v.face, v.coedges()))
            .eq(native.loops.iter().map(|v| (&v.id, &v.face, v.coedges())))
        && ir
            .geometry
            .coedges
            .iter()
            .map(|v| {
                (
                    &v.id,
                    &v.owner_loop,
                    &v.edge,
                    &v.radial_next,
                    v.sense,
                    &v.pcurves,
                )
            })
            .eq(native.coedges.iter().map(|v| {
                (
                    &v.id,
                    &v.owner_loop,
                    &v.edge,
                    &v.radial_next,
                    v.sense,
                    &v.pcurves,
                )
            }))
        && ir
            .geometry
            .edges
            .iter()
            .map(|v| (&v.id, v.curve(), &v.ends, v.param_range()))
            .eq(native
                .edges
                .iter()
                .map(|v| (&v.id, v.curve(), &v.ends, v.param_range())))
        && ir
            .geometry
            .vertices
            .iter()
            .map(|v| (&v.id, &v.point))
            .eq(native.vertices.iter().map(|v| (&v.id, &v.point)))
        && ir
            .geometry
            .points
            .iter()
            .map(|v| &v.id)
            .eq(native.points.iter().map(|v| &v.id))
        && ir
            .geometry
            .surfaces
            .iter()
            .map(|v| (&v.id, surface_class(&v.geometry)))
            .eq(native
                .surfaces
                .iter()
                .map(|v| (&v.id, surface_class(&v.geometry))))
        && ir
            .geometry
            .curves
            .iter()
            .map(|v| (&v.id, curve_class(&v.geometry)))
            .eq(native
                .curves
                .iter()
                .map(|v| (&v.id, curve_class(&v.geometry))))
}

fn surface_class(value: &SurfaceGeometry) -> u8 {
    match value {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => 0,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_)) => 1,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_)) => 2,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)) => 3,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_)) => 4,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_)) => 5,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. }) => 6,
        SurfaceGeometry::Procedural { .. } => 7,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(_)) => 7,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(_)) => 8,
    }
}

fn curve_class(value: &CurveGeometry) -> u8 {
    match value {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_)) => 0,
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(_)) => 1,
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_)) => 2,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_)) => 3,
        CurveGeometry::Solved(SolvedCurveGeometry::Parabola(_)) => 4,
        CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(_)) => 5,
        CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(_)) => 6,
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. }) => 7,
        CurveGeometry::Procedural { .. } => 8,
        CurveGeometry::Solved(SolvedCurveGeometry::Transformed(_)) => 8,
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(_)) => 9,
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. }) => 10,
    }
}

fn patch_points(
    ir: &CadIr,
    annotations: &Annotations,
    native: &crate::brep::site::Brep,
    point_values: &HashMap<usize, usize>,
    payload: &mut [u8],
    scale: f64,
) -> Result<Option<()>, CodecError> {
    let mut current = HashMap::new();
    for point in &ir.geometry.points {
        current.insert(&point.id, point);
    }
    for old in &native.points {
        let Some(new) = current.get(&old.id) else {
            return Ok(None);
        };
        if new.position().get() == old.position().get() {
            continue;
        }
        let offset = raw_annotation_offset(annotations, &old.id)?;
        let Some(&values) = point_values.get(&offset) else {
            return Ok(None);
        };
        let old_xyz_m = [
            old.position().get().x * 0.001,
            old.position().get().y * 0.001,
            old.position().get().z * 0.001,
        ];
        let new_xyz_m = [
            new.position().get().x,
            new.position().get().y,
            new.position().get().z,
        ]
        .map(|value| metres(value, scale));
        if !crate::brep::patch::patch_point_values(payload, values, old_xyz_m, new_xyz_m) {
            return Ok(None);
        }
    }
    Ok(Some(()))
}

fn patch_surfaces(
    ir: &CadIr,
    annotations: &Annotations,
    native: &crate::brep::site::Brep,
    record_ends: &HashMap<usize, usize>,
    payload: &mut [u8],
    scale: f64,
) -> Result<Option<()>, CodecError> {
    let old = native
        .surfaces
        .iter()
        .map(|v| (&v.id, v))
        .collect::<std::collections::HashMap<_, _>>();
    for surface in &ir.geometry.surfaces {
        let Some(baseline) = old.get(&surface.id) else {
            return Ok(None);
        };
        match (&surface.geometry, &baseline.geometry) {
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. }),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. }),
            ) => continue,
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(new)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(old)),
            ) if new == old => continue,
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(new)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(old)),
            ) => {
                if crate::brep::patch::patch_nurbs_surface(
                    payload,
                    raw_annotation_offset(annotations, &surface.id)?,
                    old,
                    new,
                    scale,
                )?
                .is_none()
                {
                    return Ok(None);
                }
                continue;
            }
            _ if surface.geometry == baseline.geometry => continue,
            _ => {}
        }
        let Some(solved) = surface.geometry.solved() else {
            return Ok(None);
        };
        let reference = cadmpeg_parasolid::xt::encode::surface_reference(solved);
        let (_, values) = cadmpeg_parasolid::xt::encode::surface_values(
            &surface.geometry,
            reference,
            scale,
            super::writer::XT_PRODUCT_LABEL,
        )?;
        if patch_record_values(
            payload,
            record_ends,
            raw_annotation_offset(annotations, &surface.id)?,
            &values,
        )
        .is_none()
        {
            return Ok(None);
        }
    }
    Ok(Some(()))
}

fn patch_curves(
    ir: &CadIr,
    annotations: &Annotations,
    native: &crate::brep::site::Brep,
    record_ends: &HashMap<usize, usize>,
    payload: &mut [u8],
    scale: f64,
) -> Result<Option<()>, CodecError> {
    let old = native
        .curves
        .iter()
        .map(|v| (&v.id, v))
        .collect::<std::collections::HashMap<_, _>>();
    for curve in &ir.geometry.curves {
        let Some(baseline) = old.get(&curve.id) else {
            return Ok(None);
        };
        match (&curve.geometry, &baseline.geometry) {
            (
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. }),
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. }),
            ) => continue,
            (
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(new)),
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(old)),
            ) if new == old => continue,
            (
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(new)),
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(old)),
            ) => {
                if crate::brep::patch::patch_nurbs_curve(
                    payload,
                    raw_annotation_offset(annotations, &curve.id)?,
                    old,
                    new,
                    scale,
                )?
                .is_none()
                {
                    return Ok(None);
                }
                continue;
            }
            _ if curve.geometry == baseline.geometry => continue,
            _ => {}
        }
        let (_, values) = cadmpeg_parasolid::xt::encode::curve_values(
            &curve.geometry,
            scale,
            super::writer::XT_PRODUCT_LABEL,
        )?;
        if patch_record_values(
            payload,
            record_ends,
            raw_annotation_offset(annotations, &curve.id)?,
            &values,
        )
        .is_none()
        {
            return Ok(None);
        }
    }
    Ok(Some(()))
}

/// Write `values` as the trailing value fields of the fixed record at
/// `offset`.
fn patch_record_values(
    payload: &mut [u8],
    record_ends: &HashMap<usize, usize>,
    offset: usize,
    values: &[f64],
) -> Option<()> {
    let end = *record_ends.get(&offset)?;
    let start = end.checked_sub(values.len() * 8)?;
    for (index, value) in values.iter().enumerate() {
        payload
            .get_mut(start + index * 8..start + (index + 1) * 8)?
            .copy_from_slice(&value.to_be_bytes());
    }
    Some(())
}

#[cfg(test)]
mod tests;
