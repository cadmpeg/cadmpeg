// SPDX-License-Identifier: Apache-2.0
//! ISO 14739-1 `FileStructureGeometry` (`306`) bitstream reader for
//! topological contexts, plain B-rep and wire bodies, curves, surfaces, and
//! math functions.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod curves;
mod surfaces;
#[cfg(test)]
mod tests;

use super::common::expect_tag;
use crate::bits::{BitError, BitReader};
use crate::model::common::{prc_type, Domain, Interval, Parameterization, UvParameterization};
use crate::model::geom::{
    BaseTopology, CompressedBrepBody, ContentCurve, CurveTransform, FileStructureGeometry,
    PlainGeomTables, TopoBody, TopoContext, TopoItem,
};

use super::common::{
    read_bbox, read_content_prc_base, read_content_surface, read_domain, read_transform_2d,
    read_transform_3d, ReadCtx,
};

/// Maximum nesting depth permitted inside recursive geometry/topology records.
// resource-cap: MAX_GEOM_DEPTH = 1
pub(super) const MAX_GEOM_DEPTH: usize = 64;

/// Mutable context-scoped state for one `PRC_TYPE_TOPO_Context` (`141`).
pub(super) struct GeomCtx<'a, 's, 'c> {
    pub(super) rctx: &'a mut ReadCtx<'s, 'c>,
    pub(super) tables: PlainGeomTables,
    pub(super) depth: usize,
}

impl<'a, 's, 'c> GeomCtx<'a, 's, 'c> {
    fn new(rctx: &'a mut ReadCtx<'s, 'c>) -> Self {
        Self {
            rctx,
            tables: PlainGeomTables::default(),
            depth: 0,
        }
    }

    pub(super) fn enter(&mut self, bit_pos: usize) -> Result<(), BitError> {
        let next = self
            .depth
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(bit_pos, "geometry nesting depth overflow"))?;
        if next > MAX_GEOM_DEPTH {
            return Err(BitError::invalid(
                bit_pos,
                format!("geometry nesting depth exceeded {MAX_GEOM_DEPTH}"),
            ));
        }
        self.depth = next;
        Ok(())
    }

    pub(super) fn leave(&mut self) {
        if let Some(outer) = self.depth.checked_sub(1) {
            self.depth = outer;
        }
    }

    pub(super) fn reserve_topo_slot(&mut self, bit_pos: usize) -> Result<u32, BitError> {
        self.tables.topo_items.push(TopoItem::Empty);
        let idx = self.tables.topo_items.len();
        u32::try_from(idx).map_err(|_| BitError::invalid(bit_pos, "topology ref table overflow"))
    }

    pub(super) fn reserve_surface_slot(&mut self, bit_pos: usize) -> Result<u32, BitError> {
        let dummy =
            crate::model::geom::Surface::Plane(crate::model::common::SurfacePlane::default());
        self.tables.surfaces.push(dummy);
        let idx = self.tables.surfaces.len();
        u32::try_from(idx).map_err(|_| BitError::invalid(bit_pos, "surface ref table overflow"))
    }

    pub(super) fn reserve_curve_slot(&mut self, bit_pos: usize) -> Result<u32, BitError> {
        let dummy = crate::model::geom::Curve::Line {
            content: ContentCurve::default(),
            transform: None,
            param: Parameterization::default(),
        };
        self.tables.curves.push(dummy);
        let idx = self.tables.curves.len();
        u32::try_from(idx).map_err(|_| BitError::invalid(bit_pos, "curve ref table overflow"))
    }

    pub(super) fn write_topo_slot(&mut self, ref_id: u32, item: TopoItem) {
        if let Some(slot) = ref_id
            .checked_sub(1)
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| self.tables.topo_items.get_mut(i))
        {
            *slot = item;
        }
    }

    pub(super) fn write_surface_slot(&mut self, ref_id: u32, surf: crate::model::geom::Surface) {
        if let Some(slot) = ref_id
            .checked_sub(1)
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| self.tables.surfaces.get_mut(i))
        {
            *slot = surf;
        }
    }

    pub(super) fn write_curve_slot(&mut self, ref_id: u32, curve: crate::model::geom::Curve) {
        if let Some(slot) = ref_id
            .checked_sub(1)
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| self.tables.curves.get_mut(i))
        {
            *slot = curve;
        }
    }
}

/// Reads a `PRC_TYPE_ASM_FileStructureGeometry` (`306`) section.
pub(crate) fn read_geometry(
    reader: &mut BitReader<'_>,
    rctx: &mut ReadCtx<'_, '_>,
) -> Result<FileStructureGeometry, BitError> {
    expect_tag(reader, prc_type::ASM_FILE_STRUCTURE_GEOMETRY)?;
    let base = read_content_prc_base(reader, rctx)?;
    let ctx_count = reader.read_length(1)?;
    let mut contexts = rctx.alloc_vec(ctx_count, "PRC topo context")?;
    let mut partial_stop: Option<String> = None;

    'contexts: for ctx_idx in 0..ctx_count {
        let cstart = reader.bit_pos();
        let ctag = reader.read_u32()?;
        if ctag != prc_type::TOPO_CONTEXT {
            return Err(BitError::invalid(
                cstart,
                format!("expected TOPO_Context (141), got {ctag}"),
            ));
        }
        let cbase = read_content_prc_base(reader, rctx)?;
        let behaviour = reader.read_i8()?;
        let granularity = reader.read_double()?;
        let tolerance = reader.read_double()?;
        let smallest_thickness = if reader.read_bool()? {
            Some(reader.read_double()?)
        } else {
            None
        };
        let scale = if reader.read_bool()? {
            Some(reader.read_double()?)
        } else {
            None
        };
        let body_count = reader.read_length(1)?;
        let mut bodies = rctx.alloc_vec(body_count, "PRC topo body")?;
        let mut gctx = GeomCtx::new(rctx);

        for body_idx in 0..body_count {
            let bstart = reader.bit_pos();
            let btag = reader.read_u32()?;
            let read = match btag {
                prc_type::TOPO_SINGLE_WIRE_BODY_COMPRESS => {
                    read_compressed_body(reader, &mut gctx, btag, bstart)
                        .map(TopoBody::SingleWireCompressed)
                }
                prc_type::TOPO_BREP_DATA_COMPRESS => {
                    read_compressed_body(reader, &mut gctx, btag, bstart)
                        .map(TopoBody::BrepDataCompressed)
                }
                _ => read_topo_body(reader, &mut gctx, btag, bstart),
            };
            match read {
                Ok(body) => bodies.push(body),
                Err(err @ BitError::Limit(_)) => return Err(err),
                Err(err) => {
                    partial_stop = Some(format!("context {ctx_idx} body {body_idx} failed: {err}"));
                    let tables = gctx.tables;
                    contexts.push(TopoContext {
                        base: cbase,
                        behaviour,
                        granularity,
                        tolerance,
                        smallest_thickness,
                        scale,
                        bodies,
                        plain_tables: tables,
                    });
                    break 'contexts;
                }
            }
        }

        gctx.rctx.eval_schema(reader, prc_type::TOPO_CONTEXT)?;
        let tables = gctx.tables;
        contexts.push(TopoContext {
            base: cbase,
            behaviour,
            granularity,
            tolerance,
            smallest_thickness,
            scale,
            bodies,
            plain_tables: tables,
        });
    }

    if partial_stop.is_some() {
        return Ok(FileStructureGeometry {
            base,
            contexts,
            user_data_bits: 0,
            partial_stop,
        });
    }

    rctx.eval_schema(reader, prc_type::ASM_FILE_STRUCTURE_GEOMETRY)?;
    let user_data_bits = reader.read_user_data()?;
    Ok(FileStructureGeometry {
        base,
        contexts,
        user_data_bits,
        partial_stop: None,
    })
}

pub(super) fn read_interval(reader: &mut BitReader<'_>) -> Result<Interval, BitError> {
    Ok(Interval {
        min: reader.read_double()?,
        max: reader.read_double()?,
    })
}

pub(super) fn read_param(reader: &mut BitReader<'_>) -> Result<Parameterization, BitError> {
    Ok(Parameterization {
        interval: read_interval(reader)?,
        coeff_a: reader.read_double()?,
        coeff_b: reader.read_double()?,
    })
}

pub(super) fn read_uv_param(reader: &mut BitReader<'_>) -> Result<UvParameterization, BitError> {
    let swap_uv = reader.read_bool()?;
    let domain = read_domain(reader)?;
    let u_coeff_a = reader.read_double()?;
    let v_coeff_a = reader.read_double()?;
    let u_coeff_b = reader.read_double()?;
    let v_coeff_b = reader.read_double()?;
    Ok(UvParameterization {
        swap_uv,
        domain,
        u_coeff_a,
        v_coeff_a,
        u_coeff_b,
        v_coeff_b,
    })
}

pub(super) fn read_content_curve(
    reader: &mut BitReader<'_>,
    rctx: &mut ReadCtx<'_, '_>,
) -> Result<ContentCurve, BitError> {
    let has_base = reader.read_bool()?;
    let (base, cad_id) = if has_base {
        (
            Some(read_content_prc_base(reader, rctx)?),
            Some(reader.read_u32()?),
        )
    } else {
        (None, None)
    };
    let extend_type = reader.read_u32()?;
    let is_3d = reader.read_bool()?;
    Ok(ContentCurve {
        base,
        cad_id,
        extend_type,
        is_3d,
    })
}

pub(super) fn read_content_surface_hdr(
    reader: &mut BitReader<'_>,
    rctx: &mut ReadCtx<'_, '_>,
) -> Result<crate::model::common::ContentSurface, BitError> {
    read_content_surface(reader, rctx)
}

pub(super) fn read_tx_for_curve(
    reader: &mut BitReader<'_>,
    is_3d: bool,
) -> Result<Option<CurveTransform>, BitError> {
    if !reader.read_bool()? {
        return Ok(None);
    }
    if is_3d {
        Ok(Some(CurveTransform::D3(read_transform_3d(reader)?)))
    } else {
        Ok(Some(CurveTransform::D2(read_transform_2d(reader)?)))
    }
}

fn read_base_topo(
    reader: &mut BitReader<'_>,
    rctx: &mut ReadCtx<'_, '_>,
) -> Result<BaseTopology, BitError> {
    let has_base = reader.read_bool()?;
    if has_base {
        let base = Some(read_content_prc_base(reader, rctx)?);
        let cad_id = Some(reader.read_u32()?);
        Ok(BaseTopology { base, cad_id })
    } else {
        Ok(BaseTopology::default())
    }
}

fn read_content_body(
    reader: &mut BitReader<'_>,
    rctx: &mut ReadCtx<'_, '_>,
) -> Result<(BaseTopology, u8), BitError> {
    let base = read_base_topo(reader, rctx)?;
    let bbox_behavior = reader.read_u8()?;
    Ok((base, bbox_behavior))
}

fn read_ptr_topo(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
) -> Result<Option<u32>, BitError> {
    if reader.read_bool()? {
        let ref_id = reader.read_u32()?;
        let len = gctx.tables.topo_items.len();
        let valid = ref_id
            .checked_sub(1)
            .and_then(|i| usize::try_from(i).ok())
            .is_some_and(|i| i < len);
        if !valid {
            return Err(BitError::invalid(
                reader.bit_pos(),
                format!("topology back-reference {ref_id} out of range (len={len})"),
            ));
        }
        return Ok(Some(ref_id));
    }
    let tag_start = reader.bit_pos();
    let tag = reader.read_u32()?;
    if tag == prc_type::ROOT {
        return Ok(None);
    }
    let ref_id = gctx.reserve_topo_slot(tag_start)?;
    let item = read_topo_item(reader, gctx, tag, tag_start)?;
    gctx.write_topo_slot(ref_id, item);
    Ok(Some(ref_id))
}

fn read_content_wire_edge(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
) -> Result<(BaseTopology, Option<u32>, Option<Interval>), BitError> {
    let base = read_base_topo(reader, gctx.rctx)?;
    let curve_3d = curves::read_ptr_curve(reader, gctx)?;
    let domain = if reader.read_bool()? {
        Some(read_interval(reader)?)
    } else {
        None
    };
    Ok((base, curve_3d, domain))
}

fn read_topo_item(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
    tag: u32,
    tag_start: usize,
) -> Result<TopoItem, BitError> {
    gctx.enter(tag_start)?;
    let res = read_topo_item_inner(reader, gctx, tag, tag_start);
    gctx.leave();
    res
}

fn read_topo_item_inner(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
    tag: u32,
    tag_start: usize,
) -> Result<TopoItem, BitError> {
    match tag {
        prc_type::TOPO_UNIQUE_VERTEX => {
            let base = read_base_topo(reader, gctx.rctx)?;
            let point = reader.read_vec3()?;
            let tolerance = if reader.read_bool()? {
                Some(reader.read_double()?)
            } else {
                None
            };
            Ok(TopoItem::UniqueVertex {
                base,
                point,
                tolerance,
            })
        }
        prc_type::TOPO_MULTIPLE_VERTEX => {
            let base = read_base_topo(reader, gctx.rctx)?;
            let count = reader.read_length(3)?;
            let mut points = gctx.rctx.alloc_vec(count, "PRC multiple vertex point")?;
            for _ in 0..count {
                points.push(reader.read_vec3()?);
            }
            Ok(TopoItem::MultipleVertex { base, points })
        }
        prc_type::TOPO_WIRE_EDGE => {
            let (base, curve_3d, domain) = read_content_wire_edge(reader, gctx)?;
            Ok(TopoItem::WireEdge {
                base,
                curve_3d,
                domain,
            })
        }
        prc_type::TOPO_EDGE => {
            let (base, curve_3d, domain) = read_content_wire_edge(reader, gctx)?;
            let start_vertex = read_ptr_topo(reader, gctx)?;
            let end_vertex = read_ptr_topo(reader, gctx)?;
            let tolerance = if reader.read_bool()? {
                Some(reader.read_double()?)
            } else {
                None
            };
            Ok(TopoItem::Edge {
                base,
                curve_3d,
                domain,
                start_vertex,
                end_vertex,
                tolerance,
            })
        }
        prc_type::TOPO_COEDGE => {
            let base = read_base_topo(reader, gctx.rctx)?;
            let edge = read_ptr_topo(reader, gctx)?;
            let curve_uv = curves::read_ptr_curve(reader, gctx)?;
            let orientation_with_loop = reader.read_u8()?;
            let orientation_uv_with_loop = reader.read_u8()?;
            Ok(TopoItem::CoEdge {
                base,
                edge,
                curve_uv,
                orientation_with_loop,
                orientation_uv_with_loop,
            })
        }
        prc_type::TOPO_LOOP => {
            let base = read_base_topo(reader, gctx.rctx)?;
            let orientation_with_surface = reader.read_u8()?;
            let count = reader.read_length(2)?;
            let mut coedges = gctx.rctx.alloc_vec(count, "PRC loop coedge")?;
            for _ in 0..count {
                let ce = read_ptr_topo(reader, gctx)?;
                let neighbor_idx = reader.read_u32()?;
                coedges.push((ce, neighbor_idx));
            }
            Ok(TopoItem::Loop {
                base,
                orientation_with_surface,
                coedges,
            })
        }
        prc_type::TOPO_FACE => {
            let base = read_base_topo(reader, gctx.rctx)?;
            let surface = surfaces::read_ptr_surface(reader, gctx)?;
            let trim_domain: Option<Domain> = if reader.read_bool()? {
                Some(read_domain(reader)?)
            } else {
                None
            };
            let tolerance = if reader.read_bool()? {
                Some(reader.read_double()?)
            } else {
                None
            };
            let count = reader.read_length(1)?;
            let raw_outer = reader.read_i32()?;
            let outer_loop_index = (raw_outer >= 0).then_some(raw_outer);
            let mut loops = gctx.rctx.alloc_vec(count, "PRC face loop")?;
            for _ in 0..count {
                loops.push(read_ptr_topo(reader, gctx)?);
            }
            Ok(TopoItem::Face {
                base,
                surface,
                trim_domain,
                tolerance,
                outer_loop_index,
                loops,
            })
        }
        prc_type::TOPO_SHELL => {
            let base = read_base_topo(reader, gctx.rctx)?;
            let is_closed = reader.read_bool()?;
            let count = reader.read_length(9)?;
            let mut faces = gctx.rctx.alloc_vec(count, "PRC shell face")?;
            for _ in 0..count {
                let face = read_ptr_topo(reader, gctx)?;
                let orient = reader.read_u8()?;
                faces.push((face, orient));
            }
            Ok(TopoItem::Shell {
                base,
                is_closed,
                faces,
            })
        }
        prc_type::TOPO_CONNEX => {
            let base = read_base_topo(reader, gctx.rctx)?;
            let count = reader.read_length(1)?;
            let mut shells = gctx.rctx.alloc_vec(count, "PRC connex shell")?;
            for _ in 0..count {
                shells.push(read_ptr_topo(reader, gctx)?);
            }
            Ok(TopoItem::Connex { base, shells })
        }
        other => Err(BitError::unsupported(
            tag_start,
            format!("unsupported topology item type {other}"),
        )),
    }
}

fn read_topo_body(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
    tag: u32,
    tag_start: usize,
) -> Result<TopoBody, BitError> {
    gctx.enter(tag_start)?;
    let res = match tag {
        prc_type::TOPO_BODY => {
            let inner_start = reader.bit_pos();
            let inner_tag = reader.read_u32()?;
            read_topo_body(reader, gctx, inner_tag, inner_start)
        }
        prc_type::TOPO_SINGLE_WIRE_BODY => {
            let (base, bbox_behavior) = read_content_body(reader, gctx.rctx)?;
            let wire_edge_ref = read_ptr_topo(reader, gctx)?;
            Ok(TopoBody::SingleWire {
                base,
                serial_id: tag,
                bbox_behavior,
                bbox: None,
                wire_edge_ref,
            })
        }
        prc_type::TOPO_BREP_DATA => {
            let (base, bbox_behavior) = read_content_body(reader, gctx.rctx)?;
            let count = reader.read_length(1)?;
            let mut connex_refs = gctx.rctx.alloc_vec(count, "PRC brep connex")?;
            for _ in 0..count {
                connex_refs.push(read_ptr_topo(reader, gctx)?);
            }
            let bbox = if (bbox_behavior & 3) != 0 {
                Some(read_bbox(reader)?)
            } else {
                None
            };
            Ok(TopoBody::BrepData {
                base,
                serial_id: tag,
                bbox_behavior,
                bbox,
                connex_refs,
            })
        }
        prc_type::TOPO_WIRE_BODY => Err(BitError::unsupported(
            tag_start,
            "TOPO_WireBody (157) layout is not implemented",
        )),
        other => Err(BitError::invalid(
            tag_start,
            format!("expected topology body tag, got {other}"),
        )),
    };
    gctx.leave();
    res
}

/// Reads one compressed body after its entity tag.
fn read_compressed_body(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
    tag: u32,
    raw_bit_start: usize,
) -> Result<CompressedBrepBody, BitError> {
    let decode = gctx.rctx.decode;
    let mut host = GeomCtxHost(gctx);
    let mut body = CompressedBrepBody {
        raw_bit_start,
        ..CompressedBrepBody::default()
    };
    if tag == prc_type::TOPO_SINGLE_WIRE_BODY_COMPRESS {
        let wire = crate::read::geomz::read_single_wire_body_compress(reader, decode, &mut host)?;
        body.tolerance = wire.tolerance;
        body.wire = Some(Box::new(wire));
    } else {
        let brep = crate::read::geomz::read_brep_data_compress(reader, decode, &mut host)?;
        body.tolerance = brep.tolerance;
        body.brep = Some(Box::new(brep));
    }
    body.raw_bit_end = Some(reader.bit_pos());
    Ok(body)
}

struct GeomCtxHost<'h, 'a, 's, 'c>(&'h mut GeomCtx<'a, 's, 'c>);

impl crate::read::geomz::GeomzHost for GeomCtxHost<'_, '_, '_, '_> {
    fn read_content_body(
        &mut self,
        reader: &mut BitReader<'_>,
    ) -> Result<(BaseTopology, u8), BitError> {
        read_content_body(reader, self.0.rctx)
    }

    fn read_surface(
        &mut self,
        reader: &mut BitReader<'_>,
    ) -> Result<crate::model::geom::Surface, BitError> {
        surfaces::read_surface_for_geomz(reader, self.0)
    }

    fn read_base_topo(&mut self, reader: &mut BitReader<'_>) -> Result<BaseTopology, BitError> {
        read_base_topo(reader, self.0.rctx)
    }
}
