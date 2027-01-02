// SPDX-License-Identifier: Apache-2.0
//! In-place edits to a retained native partition with a stable entity graph.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::convert::Infallible;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, PointId, SurfaceId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::Annotations;
use cadmpeg_lower::record_edits::{edited_records, EditedRecords};
use cadmpeg_parasolid::xt::emitted::spline::ArrayWrite;
use cadmpeg_parasolid::xt::node_kind::NodeKind;
use cadmpeg_parasolid::xt::topology::{Graph, Node};

use crate::brep::patch::{
    apply_writes, plan_nurbs_writes, point_patch_write, trailing_values_write,
};
use crate::parasolid::XT_PRODUCT_LABEL;
use crate::stored::IR_TO_NATIVE;

pub(super) fn patch_partition(
    ir: &CadIr,
    annotations: &Annotations,
    source: Option<(&crate::writer::RetainedImage<'_>, &CadIr)>,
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
    crate::container::order_partition_streams(&mut streams);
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
        return Ok(None);
    }
    if !same_pcurves(ir, native) {
        return Ok(None);
    }
    let Some(edits) = carrier_edits(&ir.geometry, &stored.geometry) else {
        return Ok(None);
    };
    let section = block.section.source_stream().as_str();
    if !holds_records(native, &stored.geometry) {
        return Ok(None);
    }
    let graph = Graph::parse(
        &block.payload,
        &cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout,
    );
    let Some(planned) = plan_edits(
        &block.payload,
        &graph,
        &edits,
        &stored.geometry,
        &ir.geometry,
        annotations,
        section,
    )?
    else {
        return Ok(None);
    };
    let mut payload = block.payload.clone();
    for (_, writes) in planned.into_values() {
        if !apply_writes(&mut payload, &writes) {
            return Ok(None);
        }
    }
    Ok(Some((section.to_owned(), payload)))
}

fn record_at(graph: &Graph, kind: NodeKind, offset: usize) -> Option<&Node> {
    graph.at_pos(offset).filter(|node| node.kind() == kind)
}

struct CarrierEdits<'a> {
    points: EditedRecords<'a, &'a PointId, Point>,
    surfaces: EditedRecords<'a, &'a SurfaceId, Surface>,
    curves: EditedRecords<'a, &'a CurveId, Curve>,
}

type PlannedWrites = BTreeMap<usize, (NodeKind, Vec<ArrayWrite>)>;

fn plan_edits(
    payload: &[u8],
    graph: &Graph,
    edits: &CarrierEdits<'_>,
    stored: &Topology,
    edited: &Topology,
    annotations: &Annotations,
    section: &str,
) -> Result<Option<PlannedWrites>, CodecError> {
    let mut touched = HashSet::new();
    let edited_ids = edits
        .points
        .iter()
        .map(|(id, ..)| id.as_str())
        .chain(edits.surfaces.iter().map(|(id, ..)| id.as_str()))
        .chain(edits.curves.iter().map(|(id, ..)| id.as_str()));
    for id in edited_ids {
        let Some(offset) = annotation_offset(annotations, id, section)? else {
            return Ok(None);
        };
        touched.insert(offset);
    }
    if touched.is_empty() {
        return Ok(Some(BTreeMap::new()));
    }

    let mut planned = PlannedWrites::new();
    let mut stage = |offset: usize, kind: NodeKind, writes: Vec<ArrayWrite>| {
        if let Some((existing_kind, existing_writes)) = planned.get(&offset) {
            return *existing_kind == kind && same_writes(existing_writes, &writes);
        }
        planned.insert(offset, (kind, writes));
        true
    };

    let stored_points: HashMap<&str, &Point> =
        stored.points.iter().map(|p| (p.id.as_str(), p)).collect();
    for new in &edited.points {
        let Some(offset) = shared_offset(annotations, new.id.as_str(), section, &touched) else {
            continue;
        };
        let Some(old) = stored_points.get(new.id.as_str()) else {
            return Ok(None);
        };
        let Some(node) = record_at(graph, NodeKind::Point, offset) else {
            return Ok(None);
        };
        let Some(values_at) = node.point_coordinate_offset() else {
            return Ok(None);
        };
        let Some(write) = point_patch_write(
            payload,
            values_at,
            old.position().get(),
            new.position().get(),
        ) else {
            return Ok(None);
        };
        if !stage(offset, NodeKind::Point, vec![write]) {
            return Ok(None);
        }
    }

    let stored_surfaces: HashMap<&str, &Surface> =
        stored.surfaces.iter().map(|s| (s.id.as_str(), s)).collect();
    for new in &edited.surfaces {
        let Some(offset) = shared_offset(annotations, new.id.as_str(), section, &touched) else {
            continue;
        };
        let Some(old) = stored_surfaces.get(new.id.as_str()) else {
            return Ok(None);
        };
        let Some(kind) = surface_node_kind(&new.geometry) else {
            return Ok(None);
        };
        if surface_node_kind(&old.geometry) != Some(kind) {
            return Ok(None);
        }
        let Some(node) = record_at(graph, kind, offset) else {
            return Ok(None);
        };
        let Some(writes) = plan_surface(payload, node, (&old.geometry, &new.geometry))? else {
            return Ok(None);
        };
        if !stage(offset, kind, writes) {
            return Ok(None);
        }
    }

    let stored_curves: HashMap<&str, &Curve> =
        stored.curves.iter().map(|c| (c.id.as_str(), c)).collect();
    for new in &edited.curves {
        let Some(offset) = shared_offset(annotations, new.id.as_str(), section, &touched) else {
            continue;
        };
        let Some(old) = stored_curves.get(new.id.as_str()) else {
            return Ok(None);
        };
        let Some(kind) = curve_node_kind(&new.geometry) else {
            return Ok(None);
        };
        if curve_node_kind(&old.geometry) != Some(kind) {
            return Ok(None);
        }
        let Some(node) = record_at(graph, kind, offset) else {
            return Ok(None);
        };
        let Some(writes) = plan_curve(payload, node, (&old.geometry, &new.geometry))? else {
            return Ok(None);
        };
        if !stage(offset, kind, writes) {
            return Ok(None);
        }
    }

    Ok(Some(planned))
}

fn shared_offset(
    annotations: &Annotations,
    id: &str,
    section: &str,
    touched: &HashSet<usize>,
) -> Option<usize> {
    let provenance = annotations.provenance.get(id)?;
    if provenance.stream() != section {
        return None;
    }
    let offset = usize::try_from(provenance.offset?).ok()?;
    touched.contains(&offset).then_some(offset)
}

fn same_writes(left: &[ArrayWrite], right: &[ArrayWrite]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(a, b)| {
            a.start == b.start
                && a.values.len() == b.values.len()
                && a.values
                    .iter()
                    .zip(&b.values)
                    .all(|(x, y)| x.to_bits() == y.to_bits())
        })
}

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
    let Some(offset) = provenance.offset else {
        return Ok(None);
    };
    usize::try_from(offset).map(Some).map_err(|_| {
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
    let records = TopologyRecords::new(&ir.geometry);
    ir.geometry.pcurves.len() == native.pcurves.len()
        && native
            .pcurves
            .iter()
            .all(|pcurve| records.pcurves(pcurve.id.as_str()) == Some(pcurve))
}

fn surface_node_kind(geometry: &SurfaceGeometry) -> Option<NodeKind> {
    match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => Some(NodeKind::Plane),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_)) => Some(NodeKind::Cylinder),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_)) => Some(NodeKind::Cone),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)) => Some(NodeKind::Sphere),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_)) => Some(NodeKind::Torus),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_)) => Some(NodeKind::BSurface),
        _ => None,
    }
}

fn curve_node_kind(geometry: &CurveGeometry) -> Option<NodeKind> {
    match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_)) => Some(NodeKind::Line),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(_)) => Some(NodeKind::Circle),
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_)) => Some(NodeKind::Ellipse),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_)) => Some(NodeKind::BCurve),
        _ => None,
    }
}

fn same_surface_record(edited: &SurfaceGeometry, stored: &SurfaceGeometry) -> bool {
    matches!(
        (surface_node_kind(edited), surface_node_kind(stored)),
        (Some(a), Some(b)) if a == b
    )
}

fn same_curve_record(edited: &CurveGeometry, stored: &CurveGeometry) -> bool {
    matches!(
        (curve_node_kind(edited), curve_node_kind(stored)),
        (Some(a), Some(b)) if a == b
    )
}

fn plan_surface(
    payload: &[u8],
    node: &Node,
    (old, new): (&SurfaceGeometry, &SurfaceGeometry),
) -> Result<Option<Vec<ArrayWrite>>, CodecError> {
    match (old, new) {
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(old)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(new)),
        ) => {
            use cadmpeg_parasolid::xt::emitted::spline::surface_patch_plan;
            plan_nurbs_writes(payload, node, |b, o| {
                surface_patch_plan(b, o, old, new, IR_TO_NATIVE)
            })
        }
        (_, geometry @ SurfaceGeometry::Solved(solved)) => {
            let values = cadmpeg_parasolid::xt::encode::surface_values(
                geometry,
                cadmpeg_parasolid::xt::encode::surface_reference(solved),
                IR_TO_NATIVE,
                XT_PRODUCT_LABEL,
            )?;
            Ok(trailing_values_write(payload, node.end(), values).map(|write| vec![write]))
        }
        (_, SurfaceGeometry::Procedural { .. }) => Ok(None),
    }
}

fn plan_curve(
    payload: &[u8],
    node: &Node,
    (old, new): (&CurveGeometry, &CurveGeometry),
) -> Result<Option<Vec<ArrayWrite>>, CodecError> {
    if let (
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(old)),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(new)),
    ) = (old, new)
    {
        use cadmpeg_parasolid::xt::emitted::spline::curve_patch_plan;
        return plan_nurbs_writes(payload, node, |b, o| {
            curve_patch_plan(b, o, old, new, IR_TO_NATIVE)
        });
    }
    let values = cadmpeg_parasolid::xt::encode::curve_values(new, IR_TO_NATIVE, XT_PRODUCT_LABEL)?;
    Ok(trailing_values_write(payload, node.end(), values).map(|write| vec![write]))
}

#[cfg(test)]
mod tests;
