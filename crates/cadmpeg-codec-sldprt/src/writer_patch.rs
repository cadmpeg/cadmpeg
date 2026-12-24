// SPDX-License-Identifier: Apache-2.0
//! In-place edits to a retained native partition with a stable entity graph.

use std::collections::HashMap;
use std::convert::Infallible;
use std::mem::discriminant;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::record_edits::{edited_records, EditedRecords};
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, PointId, SurfaceId};
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::Annotations;
use cadmpeg_parasolid::xt::encode::metres;

/// The active partition of the retained source with the edits of `ir`, where
/// a partition that this writer makes cannot hold the carriers of `ir`.
/// `source` is the retained image and the document that its decode gives.
/// `None` where the edit changes more of the B-rep than the patch writes.
pub(crate) fn patch_partition(
    ir: &CadIr,
    annotations: &Annotations,
    source: Option<(&crate::writer::RetainedImage<'_>, &CadIr)>,
    scale: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(String, Vec<u8>)>, CodecError> {
    if !crate::writer::requires_native_partition(ir) {
        return Ok(None);
    }
    let Some((image, stored)) = source else {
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
    let Some(edits) = carrier_edits(&ir.geometry, &stored.geometry) else {
        return Ok(None);
    };
    if !holds_records(native, &stored.geometry)
        || !edits.are_located(annotations, block.section.source_stream().as_str())?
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
    if patch_points(
        &edits.points,
        annotations,
        &point_values,
        &mut payload,
        scale,
    )?
    .is_none()
        || patch_surfaces(
            &edits.surfaces,
            annotations,
            &record_ends,
            &mut payload,
            scale,
        )?
        .is_none()
        || patch_curves(
            &edits.curves,
            annotations,
            &record_ends,
            &mut payload,
            scale,
        )?
        .is_none()
    {
        return Ok(None);
    }
    Ok(Some((
        block.section.source_stream().as_str().to_owned(),
        payload,
    )))
}

/// The records whose stored values an edit replaces, each with its id and its
/// source record.
struct CarrierEdits<'a> {
    points: EditedRecords<'a, &'a PointId, Point>,
    surfaces: EditedRecords<'a, &'a SurfaceId, Surface>,
    curves: EditedRecords<'a, &'a CurveId, Curve>,
}

impl CarrierEdits<'_> {
    /// Whether the decoder read each edited record at a position of `section`.
    fn are_located(&self, annotations: &Annotations, section: &str) -> Result<bool, CodecError> {
        let ids = self
            .points
            .iter()
            .map(|(id, ..)| id.as_str())
            .chain(self.surfaces.iter().map(|(id, ..)| id.as_str()))
            .chain(self.curves.iter().map(|(id, ..)| id.as_str()));
        for id in ids {
            if annotation_offset(annotations, id, section)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// The edits of positions and of carrier values that turn the B-rep of
/// `stored` into `edited`, or `None` where another part of it changed. The
/// writer states the names and the colours of the bodies, and that it shows a
/// hidden one, outside the partition, and has baked their placements into the
/// geometry.
fn carrier_edits<'a>(edited: &'a Topology, stored: &'a Topology) -> Option<CarrierEdits<'a>> {
    changed(
        &stored.bodies,
        &edited.bodies,
        |body| &body.id,
        |rest, before| {
            rest.name.clone_from(&before.name);
            rest.color = before.color;
            rest.visible = before.visible;
            rest.transform = before.transform;
        },
    )?;
    changed(
        &stored.faces,
        &edited.faces,
        |face| &face.id,
        |rest, before| {
            rest.name.clone_from(&before.name);
        },
    )?;
    let points = changed(
        &stored.points,
        &edited.points,
        |point| &point.id,
        |rest, before| {
            rest.set_position(before.position());
        },
    )?;
    let surfaces = changed(
        &stored.surfaces,
        &edited.surfaces,
        |surface| &surface.id,
        |rest, before| {
            if same_surface_record(&rest.geometry, &before.geometry) {
                rest.geometry.clone_from(&before.geometry);
            }
        },
    )?;
    let curves = changed(
        &stored.curves,
        &edited.curves,
        |curve| &curve.id,
        |rest, before| {
            if same_curve_record(&rest.geometry, &before.geometry) {
                rest.geometry.clone_from(&before.geometry);
            }
        },
    )?;
    let kept = [
        unchanged(&stored.regions, &edited.regions, |region| &region.id),
        unchanged(&stored.shells, &edited.shells, |shell| &shell.id),
        unchanged(&stored.loops, &edited.loops, |one| &one.id),
        unchanged(&stored.coedges, &edited.coedges, |coedge| &coedge.id),
        unchanged(&stored.edges, &edited.edges, |edge| &edge.id),
        unchanged(&stored.vertices, &edited.vertices, |vertex| &vertex.id),
        unchanged(&stored.pcurves, &edited.pcurves, |pcurve| &pcurve.id),
        unchanged(
            &stored.procedural_surfaces,
            &edited.procedural_surfaces,
            |surface| &surface.id,
        ),
        unchanged(
            &stored.procedural_curves,
            &edited.procedural_curves,
            |curve| &curve.id,
        ),
    ];
    kept.iter().all(|kept| *kept).then_some(CarrierEdits {
        points,
        surfaces,
        curves,
    })
}

/// The records that the edit changed, or `None` where it changed more of one
/// than `restore` puts back.
fn changed<'a, T: Clone + PartialEq, K: Ord>(
    stored: &'a [T],
    edited: &'a [T],
    id: impl Fn(&'a T) -> K,
    restore: impl Fn(&mut T, &T),
) -> Option<EditedRecords<'a, K, T>> {
    edited_records(stored, edited, id, |rest, before| {
        restore(rest, before);
        Ok::<(), Infallible>(())
    })
    .ok()
}

fn unchanged<'a, T: Clone + PartialEq, K: Ord>(
    stored: &'a [T],
    edited: &'a [T],
    id: impl Fn(&'a T) -> K,
) -> bool {
    changed(stored, edited, id, |_, _| ()).is_some()
}

/// Whether the decode of the partition gives every record of `stored`.
fn holds_records(native: &crate::brep::site::Brep, stored: &Topology) -> bool {
    [
        (native.bodies.len(), stored.bodies.len()),
        (native.faces.len(), stored.faces.len()),
        (native.edges.len(), stored.edges.len()),
        (native.vertices.len(), stored.vertices.len()),
        (native.points.len(), stored.points.len()),
        (native.surfaces.len(), stored.surfaces.len()),
        (native.curves.len(), stored.curves.len()),
    ]
    .iter()
    .all(|(native, stored)| native == stored)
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

/// Whether both carriers are of the one kind of partition record whose values
/// the patch replaces.
fn same_surface_record(edited: &SurfaceGeometry, stored: &SurfaceGeometry) -> bool {
    match (edited, stored) {
        (SurfaceGeometry::Solved(edited), SurfaceGeometry::Solved(stored)) => {
            discriminant(edited) == discriminant(stored)
                && matches!(
                    edited,
                    SolvedSurfaceGeometry::Plane(_)
                        | SolvedSurfaceGeometry::Cylinder(_)
                        | SolvedSurfaceGeometry::Cone(_)
                        | SolvedSurfaceGeometry::Sphere(_)
                        | SolvedSurfaceGeometry::Torus(_)
                        | SolvedSurfaceGeometry::Nurbs(_)
                )
        }
        _ => false,
    }
}

/// As [`same_surface_record`], for a curve.
fn same_curve_record(edited: &CurveGeometry, stored: &CurveGeometry) -> bool {
    match (edited, stored) {
        (CurveGeometry::Solved(edited), CurveGeometry::Solved(stored)) => {
            discriminant(edited) == discriminant(stored)
                && matches!(
                    edited,
                    SolvedCurveGeometry::Line(_)
                        | SolvedCurveGeometry::Circle(_)
                        | SolvedCurveGeometry::Ellipse(_)
                        | SolvedCurveGeometry::Nurbs(_)
                )
        }
        _ => false,
    }
}

fn patch_points(
    edits: &[(&PointId, &Point, &Point)],
    annotations: &Annotations,
    point_values: &HashMap<usize, usize>,
    payload: &mut [u8],
    scale: f64,
) -> Result<Option<()>, CodecError> {
    for (id, old, new) in edits {
        let offset = raw_annotation_offset(annotations, id)?;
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
    edits: &[(&SurfaceId, &Surface, &Surface)],
    annotations: &Annotations,
    record_ends: &HashMap<usize, usize>,
    payload: &mut [u8],
    scale: f64,
) -> Result<Option<()>, CodecError> {
    for (id, old, new) in edits {
        let offset = raw_annotation_offset(annotations, id)?;
        let patched = match (&old.geometry, &new.geometry) {
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(old)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(new)),
            ) => crate::brep::patch::patch_nurbs_surface(payload, offset, old, new, scale)?,
            (_, geometry @ SurfaceGeometry::Solved(solved)) => {
                let (_, values) = cadmpeg_parasolid::xt::encode::surface_values(
                    geometry,
                    cadmpeg_parasolid::xt::encode::surface_reference(solved),
                    scale,
                    super::writer::XT_PRODUCT_LABEL,
                )?;
                patch_record_values(payload, record_ends, offset, &values)
            }
            (_, SurfaceGeometry::Procedural { .. }) => None,
        };
        if patched.is_none() {
            return Ok(None);
        }
    }
    Ok(Some(()))
}

fn patch_curves(
    edits: &[(&CurveId, &Curve, &Curve)],
    annotations: &Annotations,
    record_ends: &HashMap<usize, usize>,
    payload: &mut [u8],
    scale: f64,
) -> Result<Option<()>, CodecError> {
    for (id, old, new) in edits {
        let offset = raw_annotation_offset(annotations, id)?;
        let patched = match (&old.geometry, &new.geometry) {
            (
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(old)),
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(new)),
            ) => crate::brep::patch::patch_nurbs_curve(payload, offset, old, new, scale)?,
            (_, geometry) => {
                let (_, values) = cadmpeg_parasolid::xt::encode::curve_values(
                    geometry,
                    scale,
                    super::writer::XT_PRODUCT_LABEL,
                )?;
                patch_record_values(payload, record_ends, offset, &values)
            }
        };
        if patched.is_none() {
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
