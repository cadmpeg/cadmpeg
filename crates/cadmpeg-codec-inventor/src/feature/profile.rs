// SPDX-License-Identifier: Apache-2.0
//! Extrusion profile selections resolved through stored boundary loops.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::HashMap;
use std::f64::consts::TAU;

use cadmpeg_asm::brep::AsmBrep;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, ResourceLimit, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::regions::chains::{chains, Chain};
use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::segment::{self, loop_winding, PlanarSegment};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::owners::BodyOwners;
use cadmpeg_ir::topology::EdgeCarrier;

use super::maps::{ProfileRead, RegionRead};
use super::{PmDcEntityStyleLink, PmDcKernelEntityLink};
use cadmpeg_ir::design::regions::TrimmedBoundaryUse;

mod islands;
mod membership;
pub(crate) mod selection;
use crate::rse::{RseInventory, SegmentKind};
use crate::sketch::read::{CurveUse, ReadCurve, ReadEntity, ReadSketch};
use crate::sketch::{PmDcSketchEntity, PmDcSketchEntityKind};

const NAMING_ATTRIBUTE: &str =
    "NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib";
const NAMED_EDGE: i64 = 2;
const CUSTOM_NAMING_ATTRIBUTE: &str = "ATTRIB_CUSTOM-attrib";
const CUSTOM_NAMING_FAMILY: &str = "INV_NMX_GEN_TAG";
const CURVE_LINK_ENTITY_TYPE: u32 = 2;
const BLOCK_INSTANCE_LINK_ENTITY_TYPE: u32 = 0x0800_0000;
const BLOCK_CURVE_FIRST_ID_OFFSET: i64 = 1;
pub(crate) const EPS_PROFILE_WIRE_POINT_MM: f64 = crate::units::EPS_POINT_MM;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::feature) struct EdgeName {
    pub(in crate::feature) naming_type: i64,
    pub(in crate::feature) associative_id: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::feature) struct ProfileEdge {
    pub(in crate::feature) name: Option<EdgeName>,
    pub(in crate::feature) start: Point3,
    pub(in crate::feature) end: Point3,
    pub(in crate::feature) middle: Option<Point3>,
    pub(in crate::feature) spline: Option<Box<(NurbsCurve, [f64; 2])>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::feature) struct ProfileWire {
    pub(in crate::feature) key: u64,
    pub(in crate::feature) edges: Vec<ProfileEdge>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProfileBody {
    pub(in crate::feature) segment_token: IdentityKey,
    pub(in crate::feature) record_ordinal: u32,
    pub(in crate::feature) wires: Vec<ProfileWire>,
}

pub(crate) struct ProfileBodies {
    pub(crate) bodies: Vec<ProfileBody>,
    pub(crate) undecoded: usize,
    pub(crate) bounded: Vec<cadmpeg_ir::report::loss::LossNote>,
}

pub(crate) fn decode_profile_bodies(
    ctx: &DecodeContext<'_>,
    document: &RseInventory<'_>,
) -> Result<ProfileBodies, CodecError> {
    let mut decoded = ProfileBodies {
        bodies: Vec::new(),
        undecoded: 0,
        bounded: Vec::new(),
    };
    for (segment, version, table) in document.readable_tables(&[SegmentKind::PmDc]) {
        for record in table
            .records
            .iter()
            .filter(|record| record.type_id == crate::kernel::KERNEL_RECORD_TYPE_ID)
        {
            let token = segment.pair.token.key();
            let ordinal = record.ordinal;
            let limit = match decode_profile_body(
                ctx,
                record.payload,
                token,
                ordinal,
                record.payload_offset,
                version,
            ) {
                Ok(Ok((body, incomplete))) => {
                    if incomplete.missing_coedges > 0 || incomplete.missing_vertices > 0 {
                        decoded.bounded.push(
                            crate::loss::InventorLossCode::FeatureProfileBodyUndecoded.note(
                                format!(
                                    "PmDc profile body {token}:{ordinal}: {} loop(s) lacked a coedge and {} wire(s) lacked an edge vertex.",
                                    incomplete.missing_coedges, incomplete.missing_vertices
                                ),
                            ),
                        );
                    }
                    let mut bytes = 0_u64;
                    let mut entities = 1_u64;
                    for wire in &body.wires {
                        let edge_entities = u64_from_index(wire.edges.len());
                        entities = entities
                            .checked_add(1)
                            .and_then(|total| total.checked_add(edge_entities))
                            .ok_or_else(|| {
                                CodecError::malformed(
                                    "Inventor profile wire entity count overflows",
                                )
                            })?;
                        for edge in &wire.edges {
                            if let Some(spline) = &edge.spline {
                                bytes = bytes.checked_add(spline_bytes(&spline.0)?).ok_or_else(
                                    || {
                                        CodecError::malformed(
                                            "Inventor profile spline byte count overflows",
                                        )
                                    },
                                )?;
                            }
                        }
                    }
                    match ctx.admit_optional(bytes, entities, "keep Inventor PmDc profile wires") {
                        Ok(()) => {
                            decoded.bodies.push(body);
                            continue;
                        }
                        Err(limit) => limit,
                    }
                }
                Ok(Err(limit)) => limit,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => {
                    decoded.undecoded = decoded.undecoded.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("Inventor undecoded profile body count overflows")
                    })?;
                    decoded.bounded.push(
                        crate::loss::InventorLossCode::FeatureProfileBodyUndecoded
                            .note(format!("PmDc profile body {token}:{ordinal}: {error}")),
                    );
                    continue;
                }
            };
            decoded.bounded.push(
                crate::loss::InventorLossCode::FeatureProfileBodyUndecoded.note(format!(
                    "PmDc profile body {token}:{ordinal}: {} during {}",
                    CodecError::ResourceLimit(limit),
                    limit.operation
                )),
            );
        }
    }
    Ok(decoded)
}

fn decode_profile_body(
    ctx: &DecodeContext<'_>,
    payload: View<'_>,
    segment_token: &IdentityKey,
    record_ordinal: u32,
    payload_offset: u64,
    version: u8,
) -> Result<Result<(ProfileBody, IncompleteWires), ResourceLimit>, CodecError> {
    let carrier = crate::kernel::parse_carrier(
        payload,
        segment_token,
        record_ordinal,
        payload_offset,
        version,
    )?;
    let header = carrier.header.as_deref().map_err(CodecError::malformed)?;
    let wires = ctx.scratch(carrier.bytes.window().len(), |scratch| {
        let brep = crate::kernel::inspect_kernel_carrier(scratch, &carrier, header)?;
        profile_wires(
            scratch,
            &brep,
            matches!(version, 10 | 13).then_some(i64::from(carrier.schema)),
        )
    })?;
    Ok(wires.map(|(wires, incomplete)| {
        (
            ProfileBody {
                segment_token: segment_token.clone(),
                record_ordinal,
                wires,
            },
            incomplete,
        )
    }))
}

fn spline_bytes(curve: &NurbsCurve) -> Result<u64, CodecError> {
    let poles = match curve.pole_rows() {
        NurbsPoles3::Polynomial { points } => std::mem::size_of_val(points.as_slice()),
        NurbsPoles3::Rational { points } => std::mem::size_of_val(points.as_slice()),
    };
    let total = poles
        .checked_add(std::mem::size_of_val(curve.knots().as_slice()))
        .ok_or_else(|| CodecError::malformed("Inventor profile spline byte size overflows"))?;
    Ok(u64_from_index(total))
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct IncompleteWires {
    missing_coedges: usize,
    missing_vertices: usize,
}

fn profile_wires(
    ctx: &DecodeContext<'_>,
    brep: &AsmBrep,
    implicit_naming_type: Option<i64>,
) -> Result<(Vec<ProfileWire>, IncompleteWires), CodecError> {
    let curves = brep
        .curves
        .iter()
        .map(|curve| (curve.id.as_str(), &curve.geometry))
        .collect::<HashMap<_, _>>();
    let points = brep
        .points
        .iter()
        .map(|point| (point.id.as_str(), *point.position().as_raw()))
        .collect::<HashMap<_, _>>();
    let vertices = brep
        .vertices
        .iter()
        .filter_map(|vertex| Some((vertex.id.as_str(), *points.get(vertex.point.as_str())?)))
        .collect::<HashMap<_, _>>();
    let mut names = HashMap::new();
    for attribute in &brep.attributes {
        if let AttributeTarget::Edge(edge) = &attribute.target.entity {
            let naming = attribute.name == NAMING_ATTRIBUTE
                || (attribute.name == CUSTOM_NAMING_ATTRIBUTE
                    && matches!(attribute.values.get(5), Some(Some(AttributeValue::String(family)))
                        if family == CUSTOM_NAMING_FAMILY));
            if !naming {
                continue;
            }
            cadmpeg_core::decode::insert_unique_with(&mut names, edge.as_str(), || {
                profile_edge_name(&attribute.name, &attribute.values, implicit_naming_type)
            });
        }
    }
    let owners = BodyOwners::new(&brep.regions, &brep.shells);
    let keys = brep
        .body_native_keys
        .iter()
        .filter_map(|key| Some((&key.body, key.asm_body_key?)))
        .collect::<HashMap<_, _>>();
    let edges = brep
        .edges
        .iter()
        .map(|edge| (edge.id.as_str(), edge))
        .collect::<HashMap<_, _>>();
    let mut rings = Vec::new();
    for wire in &brep.wire_topologies {
        let Some(key) = owners.of_shell(&wire.shell).and_then(|body| keys.get(body)) else {
            continue;
        };
        rings.push((*key, wire.members.edges().iter().collect::<Vec<_>>()));
    }
    let faces = brep
        .faces
        .iter()
        .map(|face| (face.id.as_str(), face))
        .collect::<HashMap<_, _>>();
    let coedges = brep
        .coedges
        .iter()
        .map(|coedge| (coedge.id.as_str(), coedge))
        .collect::<HashMap<_, _>>();
    let mut incomplete = IncompleteWires::default();
    for loop_ in &brep.loops {
        let Some(key) = faces
            .get(loop_.face.as_str())
            .and_then(|face| owners.of_face(face))
            .and_then(|body| keys.get(body))
        else {
            continue;
        };
        let members = match loop_
            .coedges()
            .iter()
            .map(|id| coedges.get(id.as_str()).map(|coedge| &coedge.edge))
            .collect::<Option<Vec<_>>>()
        {
            Some(members) => members,
            None => {
                incomplete.missing_coedges =
                    incomplete.missing_coedges.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("Inventor missing profile coedge count overflows")
                    })?;
                Vec::new()
            }
        };
        rings.push((*key, members));
    }
    let mut wires = Vec::new();
    for (key, members) in rings {
        let mut wire_edges = Vec::new();
        for id in members {
            let Some((start, end)) = edges.get(id.as_str()).and_then(|edge| {
                Some((
                    *vertices.get(edge.start()?.as_str())?,
                    *vertices.get(edge.end()?.as_str())?,
                ))
            }) else {
                incomplete.missing_vertices =
                    incomplete.missing_vertices.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("Inventor missing profile vertex count overflows")
                    })?;
                wire_edges.clear();
                break;
            };
            let name = names.get(id.as_str()).copied().flatten();
            let middle = match edges.get(id.as_str()).map(|edge| &edge.carrier) {
                Some(EdgeCarrier::Bounded(curve, interval)) => match curves.get(curve.as_str()) {
                    Some(geometry) => {
                        let [first, last] = interval.endpoints();
                        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
                            ctx,
                            geometry,
                            first.midpoint(last),
                        ))?
                        .map(|point| *point.as_raw())
                    }
                    None => None,
                },
                _ => None,
            };
            let spline = edges
                .get(id.as_str())
                .and_then(|edge| {
                    let EdgeCarrier::Bounded(curve, interval) = &edge.carrier else {
                        return None;
                    };
                    let SolvedCurveGeometry::Nurbs(nurbs) = curves.get(curve.as_str())?.solved()?
                    else {
                        return None;
                    };
                    Some((nurbs, interval.endpoints()))
                })
                .map(|(nurbs, interval)| {
                    ctx.retain_bytes(spline_bytes(nurbs)?, "copy Inventor profile spline")?;
                    Ok::<_, CodecError>(Box::new((nurbs.clone(), interval)))
                })
                .transpose()?;
            wire_edges.push(ProfileEdge {
                name,
                start,
                end,
                middle,
                spline,
            });
        }
        wires.push(ProfileWire {
            key,
            edges: wire_edges,
        });
    }
    Ok((wires, incomplete))
}

fn profile_edge_name(
    attribute: &str,
    values: &[Option<AttributeValue>],
    implicit_naming_type: Option<i64>,
) -> Option<EdgeName> {
    match (implicit_naming_type, attribute, values) {
        (
            Some(naming_type),
            NAMING_ATTRIBUTE,
            [_, _, _, _, _, Some(AttributeValue::Integer(0)), Some(AttributeValue::Integer(associative_id)), Some(AttributeValue::Integer(0)), Some(AttributeValue::Integer(NAMED_EDGE))],
        ) => Some(EdgeName {
            naming_type,
            associative_id: *associative_id,
        }),
        _ => edge_name(attribute, values),
    }
}

fn edge_name(attribute: &str, values: &[Option<AttributeValue>]) -> Option<EdgeName> {
    let [_, _, _, _, _, rest @ ..] = values else {
        return None;
    };
    let rest = match (attribute, rest) {
        (NAMING_ATTRIBUTE, rest) => rest,
        (
            CUSTOM_NAMING_ATTRIBUTE,
            [Some(AttributeValue::String(family)), Some(AttributeValue::Integer(1)), rest @ ..],
        ) if family == CUSTOM_NAMING_FAMILY => rest,
        _ => return None,
    };
    let integers = rest
        .iter()
        .map(|value| match value {
            Some(AttributeValue::Integer(value)) => Some(*value),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    match integers.as_slice() {
        [naming_type, 0, associative_id, 0, NAMED_EDGE] => Some(EdgeName {
            naming_type: *naming_type,
            associative_id: *associative_id,
        }),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
struct LoopRegion {
    outer: u32,
    holes: Vec<u32>,
}

#[derive(Default)]
pub(super) struct ProfileIndex<'a> {
    bodies: HashMap<(&'a str, u32), Option<&'a ProfileBody>>,
    kernel_links: HashMap<(&'a str, u32), Option<&'a PmDcKernelEntityLink>>,
    curves: HashMap<(&'a str, u32, i64), Option<String>>,
    selected_curves: HashMap<(&'a str, u32), Option<(u32, String)>>,
    by_id: HashMap<&'a str, &'a ReadEntity>,
    incomplete_sketches: HashMap<(&'a str, u32), Vec<Option<LoopCurve>>>,
    non_curves: std::collections::HashSet<String>,
    split_limit_hits: std::cell::Cell<usize>,
    split_refused_hits: std::cell::Cell<usize>,
}

impl<'a> ProfileIndex<'a> {
    pub(super) fn new(
        bodies: &'a [ProfileBody],
        kernel_links: &'a [PmDcKernelEntityLink],
        entity_style_links: &'a [PmDcEntityStyleLink],
        raw_entities: &'a [PmDcSketchEntity],
        entities: &'a [ReadEntity],
    ) -> Self {
        let mut body_index = HashMap::new();
        for body in bodies {
            cadmpeg_core::decode::insert_unique(
                &mut body_index,
                (body.segment_token.as_str(), body.record_ordinal),
                body,
            );
        }
        let raw = crate::record_identity::record_index(raw_entities);
        let mut curves = HashMap::new();
        let mut name = |key, id: Option<String>| {
            if let Some(id) = id {
                cadmpeg_core::decode::insert_unique(&mut curves, key, id);
            }
        };
        let resolve_link = |link: &'a crate::feature::PmDcEntityStyleLink| {
            let token = link.identity.segment_token.as_str();
            let entity = link
                .header
                .owner
                .index()
                .checked_sub(1)
                .and_then(|ordinal| *raw.get(&(token, ordinal))?)?;
            let sketch = entity.sketch.index().checked_sub(1)?;
            Some((token, sketch, entity, i64::from(link.associative_id)))
        };
        let mut selected_curves = HashMap::new();
        for link in entity_style_links {
            if link.entity_type != CURVE_LINK_ENTITY_TYPE {
                continue;
            }
            let Some((token, sketch, entity, _)) = resolve_link(link) else {
                continue;
            };
            let Some(id) = crate::sketch::entity_id(entity) else {
                continue;
            };
            cadmpeg_core::decode::insert_unique(
                &mut selected_curves,
                (token, link.identity.record_ordinal),
                (sketch, id.as_str().to_owned()),
            );
        }
        let mut owner_associative_ids = HashMap::new();
        let mut max_sketch_associative_ids = HashMap::<_, i64>::new();
        for link in entity_style_links {
            let Some((token, sketch, entity, associative_id)) = resolve_link(link) else {
                continue;
            };
            owner_associative_ids.insert((token, entity.identity.record_ordinal), associative_id);
            max_sketch_associative_ids
                .entry((token, sketch))
                .and_modify(|max| *max = (*max).max(associative_id))
                .or_insert(associative_id);
        }
        for link in entity_style_links {
            let Some((token, sketch, entity, associative_id)) = resolve_link(link) else {
                continue;
            };
            match (link.entity_type, &entity.kind) {
                (CURVE_LINK_ENTITY_TYPE, _) => name(
                    (token, sketch, associative_id),
                    crate::sketch::entity_id(entity).map(|id| id.as_str().to_owned()),
                ),
                (BLOCK_INSTANCE_LINK_ENTITY_TYPE, PmDcSketchEntityKind::BlockInstance { .. }) => {
                    let definition = crate::sketch::block_definition_curves_ordered(
                        entity,
                        raw_entities,
                        |curve| {
                            owner_associative_ids
                                .get(&(
                                    curve.identity.segment_token.as_str(),
                                    curve.identity.record_ordinal,
                                ))
                                .copied()
                        },
                    );
                    let Some(offsets) = crate::sketch::block_curve_offsets(&definition) else {
                        continue;
                    };
                    let base_id = max_sketch_associative_ids
                        .get(&(token, sketch))
                        .copied()
                        .unwrap_or(associative_id)
                        .max(associative_id);
                    for (curve, offset) in definition.into_iter().zip(offsets) {
                        let Some(target_id) = base_id
                            .checked_add(BLOCK_CURVE_FIRST_ID_OFFSET)
                            .and_then(|id| id.checked_add(i64::from(offset)))
                        else {
                            continue;
                        };
                        name(
                            (token, sketch, target_id),
                            crate::sketch::block_curve_id(entity, curve)
                                .map(|id| id.as_str().to_owned()),
                        );
                    }
                }
                _ => {}
            }
        }
        let resolved_ids = entities
            .iter()
            .filter(|entity| entity.curve.planar.is_some())
            .map(|entity| &entity.id)
            .collect::<std::collections::HashSet<_>>();
        let raw_geometry = crate::record_identity::record_index(raw_entities);
        let mut incomplete_sketches = HashMap::<_, Vec<_>>::new();
        let mut non_curves = std::collections::HashSet::new();
        for entity in raw_entities {
            let id = crate::sketch::entity_id(entity);
            let missing = match &entity.kind {
                PmDcSketchEntityKind::Point { .. }
                | PmDcSketchEntityKind::Polygon { .. }
                | PmDcSketchEntityKind::BlockMember { .. } => {
                    non_curves.extend(id.map(|id| id.as_str().to_owned()));
                    false
                }
                PmDcSketchEntityKind::BlockInstance { definition, .. } => {
                    let mut has_curves = false;
                    let placed = definition.record_ordinal().is_some()
                        && raw_entities
                            .iter()
                            .filter(|member| {
                                member.identity.segment_token == entity.identity.segment_token
                                    && member.sketch.index() == definition.index()
                            })
                            .all(|member| match member.kind {
                                PmDcSketchEntityKind::Point { .. }
                                | PmDcSketchEntityKind::Polygon { .. }
                                | PmDcSketchEntityKind::BlockMember { .. } => true,
                                PmDcSketchEntityKind::BlockInstance { .. } => false,
                                PmDcSketchEntityKind::Line { .. }
                                | PmDcSketchEntityKind::Circle { .. }
                                | PmDcSketchEntityKind::Ellipse { .. }
                                | PmDcSketchEntityKind::Spline { .. }
                                | PmDcSketchEntityKind::MemberCurve { .. } => {
                                    has_curves = true;
                                    crate::sketch::marks_construction(member)
                                        || crate::sketch::block_curve_id(entity, member)
                                            .is_some_and(|id| resolved_ids.contains(&id))
                                }
                            })
                        && has_curves;
                    if placed {
                        non_curves.extend(id.map(|id| id.as_str().to_owned()));
                    }
                    !placed
                }
                _ => id.is_none_or(|id| !resolved_ids.contains(&id)),
            };
            if missing && !crate::sketch::marks_construction(entity) {
                if let Some(sketch) = entity.sketch.record_ordinal() {
                    let curve = crate::sketch::read_geometry(entity, &raw_geometry)
                        .and_then(|curve| LoopCurve::of(&curve, false));
                    incomplete_sketches
                        .entry((entity.identity.segment_token.as_str(), sketch))
                        .or_default()
                        .push(curve);
                }
            }
        }
        Self {
            bodies: body_index,
            incomplete_sketches,
            non_curves,
            kernel_links: crate::record_identity::record_index(kernel_links),
            curves,
            selected_curves,
            by_id: entities
                .iter()
                .map(|entity| (entity.id.as_str(), entity))
                .collect(),
            split_limit_hits: std::cell::Cell::new(0),
            split_refused_hits: std::cell::Cell::new(0),
        }
    }

    pub(in crate::feature) fn split_losses(&self) -> Vec<cadmpeg_ir::report::loss::LossNote> {
        let mut losses = Vec::new();
        losses.extend(
            crate::loss::InventorLossCode::FeatureProfileSplitLoopLimitReached.counted(
                self.split_limit_hits.get(),
                |count| {
                    format!(
                        "{count} composite profile region(s) exceeded the split-loop cap and stayed unsplit."
                    )
                },
            ),
        );
        losses.extend(
            crate::loss::InventorLossCode::FeatureProfileSplitRefused.counted(
                self.split_refused_hits.get(),
                |count| {
                    format!(
                        "{count} composite profile region(s) could not be split around covered unselected loops and stayed unsplit."
                    )
                },
            ),
        );
        losses
    }

    fn remember_regions(
        sketch: &cadmpeg_ir::design::ids::SketchId,
        regions: &[LoopRegion],
        table: &[Vec<CurveUse>],
    ) -> Option<ProfileRead> {
        let ring = |index: u32| -> Option<Vec<SketchEntityId>> {
            Some(
                table
                    .get(usize::try_from(index).ok()?)?
                    .iter()
                    .map(|use_| use_.entity.clone())
                    .collect(),
            )
        };
        let regions = regions
            .iter()
            .map(|region| {
                Some(RegionRead::Loops {
                    outer: ring(region.outer)?,
                    holes: region
                        .holes
                        .iter()
                        .copied()
                        .map(ring)
                        .collect::<Option<_>>()?,
                })
            })
            .collect::<Option<_>>()?;
        Some(ProfileRead::Regions {
            sketch: sketch.clone(),
            regions,
        })
    }

    pub(super) fn select(
        &self,
        token: &str,
        sketch_ordinal: u32,
        sketch: &ReadSketch,
        links: &[u32],
        mode: ProfileMode<'_>,
    ) -> Option<ProfileRead> {
        let (inner, material) = match mode {
            ProfileMode::Regions => (None, false),
            ProfileMode::Material => (None, true),
            ProfileMode::MaterialMarked(marks) => {
                if marks.len() != links.len() {
                    return None;
                }
                (Some(marks), true)
            }
        };
        if let [ordinal] = links {
            if let Some(Some((owner, id))) = self.selected_curves.get(&(token, *ordinal)) {
                if *owner == sketch_ordinal
                    && matches!(sketch.profiles.as_slice(), [profile]
                        if matches!(profile.as_slice(), [use_] if use_.entity.as_str() == id))
                {
                    return self.whole_sketch(token, sketch_ordinal, sketch);
                }
                return None;
            }
        }
        let incomplete = self
            .incomplete_sketches
            .get(&(token, sketch_ordinal))
            .map_or(&[][..], Vec::as_slice);
        let frame = SketchFrame::new(sketch);
        if let Some(read) = self.closed_spline_region(token, sketch_ordinal, sketch, &frame, links)
        {
            return Some(read);
        }
        let mut rings = Vec::new();
        let mut ring_marks = Vec::new();
        for (position, ordinal) in links.iter().enumerate() {
            let link = (*self.kernel_links.get(&(token, *ordinal))?)?;
            let body = self
                .bodies
                .get(&(token, link.body.index().checked_sub(1)?))
                .copied()
                .flatten()?;
            let known = rings.len();
            for wire in body
                .wires
                .iter()
                .filter(|wire| wire.key == u64::from(link.entity_id))
            {
                rings.push(self.ring(token, sketch_ordinal, sketch, &frame, link, wire)?);
                ring_marks.push(RingMark {
                    selection: position,
                    inner: inner.is_some_and(|marks| marks[position]),
                });
            }
            if rings.len() == known {
                return None;
            }
        }
        let marks = inner.map(|_| ring_marks.as_slice());
        if rings
            .iter()
            .all(|ring| ring.iter().all(|piece| piece.whole))
        {
            self.loop_regions(sketch, &rings, marks, material, incomplete)
        } else {
            trimmed_regions(sketch, &rings, marks, material.then_some(self))
        }
    }

    fn closed_spline_region(
        &self,
        token: &str,
        sketch_ordinal: u32,
        sketch: &ReadSketch,
        frame: &SketchFrame,
        links: &[u32],
    ) -> Option<ProfileRead> {
        let [ordinal] = links else {
            return None;
        };
        let link = (*self.kernel_links.get(&(token, *ordinal))?)?;
        let body = self
            .bodies
            .get(&(token, link.body.record_ordinal()?))?
            .as_ref()?;
        let mut wires = body
            .wires
            .iter()
            .filter(|wire| wire.key == u64::from(link.entity_id));
        let wire = wires.next()?;
        if wires.next().is_some() {
            return None;
        }
        let [edge] = wire.edges.as_slice() else {
            return None;
        };
        let name = Self::naming_id(link, edge)?;
        let entity = self.sketch_curve(token, sketch_ordinal, sketch, name)?;
        let Some(PlanarCurve::Nurbs(curve)) = &entity.curve.planar else {
            return None;
        };
        let (carrier, interval) = edge.spline.as_deref()?;
        if !closed_spline_matches(frame, curve, carrier, *interval) {
            return None;
        }
        let seam = curve.control_points().first()?.get();
        if !near(frame.uv(edge.start)?, seam) || !near(frame.uv(edge.end)?, seam) {
            return None;
        }
        sketch
            .profiles
            .iter()
            .find(|profile| matches!(profile.as_slice(), [use_] if use_.entity == entity.id))?;
        Some(ProfileRead::Regions {
            sketch: sketch.id.clone(),
            regions: vec![RegionRead::Loops {
                outer: vec![entity.id.clone()],
                holes: Vec::new(),
            }],
        })
    }

    fn loop_regions(
        &self,
        sketch: &ReadSketch,
        rings: &[Vec<Piece<'a>>],
        marks: Option<&[RingMark]>,
        material: bool,
        incomplete: &[Option<LoopCurve>],
    ) -> Option<ProfileRead> {
        let mut table = sketch.profiles.clone();
        let mut ring_loops = Vec::new();
        for ring in rings {
            let mut curves = Vec::<&ReadEntity>::new();
            for piece in ring {
                if !curves.iter().any(|curve| curve.id == piece.entity.id) {
                    curves.push(piece.entity);
                }
            }
            let index = match table.iter().position(|profile| {
                profile.len() == curves.len()
                    && profile
                        .iter()
                        .all(|use_| curves.iter().any(|curve| curve.id == use_.entity))
            }) {
                Some(index) => index,
                None => {
                    let index = table.len();
                    table.push(chain(&curves)?);
                    index
                }
            };
            ring_loops.push(index);
        }
        let ring_inner = match marks {
            Some(marks) => {
                let geometry = ring_loops
                    .iter()
                    .map(|index| self.loop_curves(table.get(*index)?))
                    .collect::<Option<Vec<_>>>()?;
                inner_rings(&ring_nesting(&geometry)?, marks)
            }
            None => ring_loops.iter().map(|_| false).collect(),
        };
        let mut loops = Vec::new();
        let mut inner = Vec::new();
        for (index, is_inner) in ring_loops.into_iter().zip(ring_inner) {
            if let Some(at) = loops.iter().position(|loop_| *loop_ == index) {
                if marks.is_none() || inner[at] == is_inner {
                    return None;
                }
                inner[at] = false;
                continue;
            }
            loops.push(index);
            inner.push(is_inner);
        }
        let geometry = loops
            .iter()
            .map(|index| self.loop_curves(table.get(*index)?))
            .collect::<Option<Vec<_>>>()?;
        let nesting = ring_nesting(&geometry)?;
        let nested = nest_rings(&nesting, marks.map(|_| inner.as_slice()))?;
        let mut regions = Vec::new();
        for (outer, holes) in &nested {
            let holes = holes
                .iter()
                .map(|hole| u32::try_from(loops[*hole]).ok())
                .collect::<Option<Vec<_>>>()?;
            regions.push(LoopRegion {
                outer: u32::try_from(loops[*outer]).ok()?,
                holes,
            });
        }
        let faces = if material {
            self.material_faces(sketch, &table, &loops, &nested, incomplete)
        } else {
            None
        };
        if let Some(faces) = faces {
            regions = faces;
        }
        Self::remember_regions(&sketch.id, &regions, &table)
    }

    /// The associative id that names the curve of `edge`, where the naming
    /// is of the type that `link` states.
    fn naming_id(link: &PmDcKernelEntityLink, edge: &ProfileEdge) -> Option<i64> {
        let name = edge.name?;
        (name.naming_type == i64::from(link.entity_type)).then_some(name.associative_id)
    }

    /// The curve of `sketch`, no construction curve, that has the associative
    /// id `name`.
    fn sketch_curve(
        &self,
        token: &str,
        sketch_ordinal: u32,
        sketch: &ReadSketch,
        name: i64,
    ) -> Option<&'a ReadEntity> {
        let id = self
            .curves
            .get(&(token, sketch_ordinal, name))?
            .as_deref()?;
        let entity = *self.by_id.get(id)?;
        (entity.sketch == sketch.id && !entity.is_construction()).then_some(entity)
    }

    fn named_wire_edges<'b>(
        &self,
        token: &str,
        sketch_ordinal: u32,
        sketch: &ReadSketch,
        link: &PmDcKernelEntityLink,
        wire: &'b ProfileWire,
    ) -> Option<Vec<(&'a ReadEntity, &'b ProfileEdge)>> {
        let mut named = Vec::new();
        for edge in &wire.edges {
            let name = Self::naming_id(link, edge)?;
            named.push((
                self.sketch_curve(token, sketch_ordinal, sketch, name)?,
                edge,
            ));
        }
        Some(named)
    }

    fn whole_circle_wire(
        frame: &SketchFrame,
        named: &[(&'a ReadEntity, &ProfileEdge)],
    ) -> Option<(&'a ReadEntity, LoopCurve)> {
        let &(first, _) = named.first()?;
        let curve @ LoopCurve::Circle { center, radius } = LoopCurve::new(first, false)? else {
            return None;
        };
        if !named.iter().all(|(entity, _)| entity.id == first.id) {
            return None;
        }
        for (_, edge) in named {
            on_circle(frame.uv(edge.start)?, center, radius)?;
            on_circle(frame.uv(edge.end)?, center, radius)?;
        }
        Some((first, curve))
    }

    fn ring(
        &self,
        token: &str,
        sketch_ordinal: u32,
        sketch: &ReadSketch,
        frame: &SketchFrame,
        link: &PmDcKernelEntityLink,
        wire: &ProfileWire,
    ) -> Option<Vec<Piece<'a>>> {
        let named = self.named_wire_edges(token, sketch_ordinal, sketch, link, wire)?;
        if let Some((first, curve)) = Self::whole_circle_wire(frame, &named) {
            let start = polar_point(curve, 0.0);
            return Some(vec![Piece {
                entity: first,
                curve,
                range: [0.0, TAU],
                whole: true,
                ends: [start; 2],
                reversed: false,
            }]);
        }
        let mut pieces = named
            .into_iter()
            .map(|(entity, edge)| {
                Piece::new(frame, entity, edge)
                    .or_else(|| self.unique_sketch_piece(sketch, frame, edge))
            })
            .collect::<Option<Vec<_>>>()?;
        orient(&mut pieces)?;
        Some(pieces)
    }

    fn unique_sketch_piece(
        &self,
        sketch: &ReadSketch,
        frame: &SketchFrame,
        edge: &ProfileEdge,
    ) -> Option<Piece<'a>> {
        let mut matched = None;
        for &entity in self.by_id.values() {
            if entity.sketch != sketch.id || entity.is_construction() {
                continue;
            }
            if let Some(piece) = Piece::new(frame, entity, edge) {
                if matched.is_some() {
                    return None;
                }
                matched = Some(piece);
            }
        }
        matched
    }

    fn loop_curves(&self, profile: &[CurveUse]) -> Option<Vec<LoopCurve>> {
        profile
            .iter()
            .map(|use_| {
                let entity = self.by_id.get(use_.entity.as_str())?;
                LoopCurve::new(entity, use_.reversed)
            })
            .collect()
    }
}

fn closed_spline_matches(
    frame: &SketchFrame,
    curve: &cadmpeg_ir::geometry::pcurve::PcurveNurbs,
    carrier: &NurbsCurve,
    interval: [f64; 2],
) -> bool {
    let points = curve.control_points();
    let poles = carrier.control_points();
    let knots = curve.knots().as_slice();
    let Ok(degree) = usize::try_from(curve.degree()) else {
        return false;
    };
    let Some(last) = degree
        .checked_add(1)
        .and_then(|order| knots.len().checked_sub(order))
    else {
        return false;
    };
    let domain = knots
        .get(degree)
        .zip(knots.get(last))
        .map(|(first, last)| [*first, *last]);
    curve.periodic()
        && carrier.periodic()
        && curve.degree() == carrier.degree()
        && knots == carrier.knots().as_slice()
        && curve.weights().is_none()
        && carrier.weights().is_none()
        && domain == Some(interval)
        && points.len() == poles.len()
        && points
            .first()
            .is_some_and(|first| Some(first) == points.last())
        && points.iter().zip(poles).all(|(point, pole)| {
            frame
                .uv(*pole.as_raw())
                .is_some_and(|uv| near(point.get(), uv))
        })
}

fn trimmed_regions(
    sketch: &ReadSketch,
    rings: &[Vec<Piece<'_>>],
    marks: Option<&[RingMark]>,
    material: Option<&ProfileIndex<'_>>,
) -> Option<ProfileRead> {
    let geometry = rings
        .iter()
        .map(|ring| ring.iter().map(Piece::loop_curve).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let nesting = ring_nesting(&geometry)?;
    let inner = marks.map(|marks| inner_rings(&nesting, marks));
    let nested = nest_rings(&nesting, inner.as_deref())?;
    if let Some(index) = material {
        let used = rings
            .iter()
            .flatten()
            .map(|piece| &piece.entity.id)
            .collect();
        index.refuse_covering_pieces(sketch, &geometry, &used, &nested)?;
    }
    let pieces = |ring: &[Piece<'_>]| {
        ring.iter()
            .map(Piece::read_piece)
            .collect::<Option<Vec<_>>>()
    };
    let mut regions = Vec::new();
    for (outer, holes) in nested {
        let hole_pieces = holes
            .iter()
            .map(|hole| pieces(&rings[*hole]))
            .collect::<Option<Vec<_>>>()?;
        regions.push(RegionRead::Trimmed {
            outer: pieces(&rings[outer])?,
            holes: hole_pieces,
        });
    }
    Some(ProfileRead::Regions {
        sketch: sketch.id.clone(),
        regions,
    })
}

fn nest_rings(nesting: &Nesting, inner: Option<&[bool]>) -> Option<Vec<(usize, Vec<usize>)>> {
    match inner {
        Some(inner) => nest_marked(nesting, inner),
        None => Some(
            nesting
                .alternating()
                .map(|(outer, holes)| (outer, holes.to_vec()))
                .collect(),
        ),
    }
}

struct RingMark {
    selection: usize,
    inner: bool,
}

fn inner_rings(nesting: &Nesting, marks: &[RingMark]) -> Vec<bool> {
    marks
        .iter()
        .enumerate()
        .map(|(ring, mark)| {
            let around = nesting
                .around(ring)
                .iter()
                .filter(|other| marks[**other].selection == mark.selection)
                .count();
            mark.inner || (around & 1) == 1
        })
        .collect()
}

fn nest_marked(nesting: &Nesting, inner: &[bool]) -> Option<Vec<(usize, Vec<usize>)>> {
    let (holes, regions): (Vec<_>, Vec<_>) = (0..inner.len()).partition(|ring| inner[*ring]);
    holes
        .iter()
        .all(|ring| nesting.parent(*ring).is_some_and(|outer| !inner[outer]))
        .then(|| {
            regions
                .into_iter()
                .map(|outer| (outer, nesting.inside(outer).to_vec()))
                .collect()
        })
}

#[derive(Clone, Copy)]
pub(super) enum ProfileMode<'a> {
    Regions,
    Material,
    MaterialMarked(&'a [bool]),
}

fn ring_nesting(rings: &[Vec<LoopCurve>]) -> Option<Nesting> {
    islands::simple_nesting(rings, encloses)
}

#[derive(Clone, Copy)]
struct Piece<'a> {
    entity: &'a ReadEntity,
    curve: LoopCurve,
    range: [f64; 2],
    whole: bool,
    ends: [Point2; 2],
    reversed: bool,
}

impl<'a> Piece<'a> {
    fn new(frame: &SketchFrame, entity: &'a ReadEntity, edge: &ProfileEdge) -> Option<Self> {
        let start = frame.uv(edge.start)?;
        let end = frame.uv(edge.end)?;
        let curve = LoopCurve::new(entity, false)?;
        let (range, whole) = match curve {
            LoopCurve::Line {
                start: first,
                end: last,
            } => {
                let length = distance(first, last);
                let tolerance = EPS_PROFILE_WIRE_POINT_MM / length;
                let parameter = |point: Point2| {
                    let along = (point.u - first.u)
                        .mul_add(last.u - first.u, (point.v - first.v) * (last.v - first.v))
                        / (length * length);
                    let off = ((point.u - first.u) * (last.v - first.v)
                        - (point.v - first.v) * (last.u - first.u))
                        .abs()
                        / length;
                    (off <= EPS_PROFILE_WIRE_POINT_MM
                        && (-tolerance..=1.0 + tolerance).contains(&along))
                    .then(|| along.clamp(0.0, 1.0))
                };
                let range = ascending(parameter(start)?, parameter(end)?, tolerance)?;
                let whole = range[0] <= tolerance && range[1] >= 1.0 - tolerance;
                (if whole { [0.0, 1.0] } else { range }, whole)
            }
            LoopCurve::Arc {
                center,
                radius,
                start_angle,
                sweep,
            } => {
                let tolerance = EPS_PROFILE_WIRE_POINT_MM / radius.get();
                let angle = |point: Point2| {
                    on_circle(point, center, radius)?;
                    let offset = f64::rem_euclid(
                        (point.v - center.v).portable_atan2(point.u - center.u) - start_angle,
                        TAU,
                    );
                    let offset = if offset > TAU - tolerance {
                        0.0
                    } else {
                        offset
                    };
                    (offset <= sweep + tolerance).then(|| start_angle + offset.min(sweep))
                };
                let range = ascending(angle(start)?, angle(end)?, tolerance)?;
                let whole = range[0] <= start_angle + tolerance
                    && range[1] >= start_angle + sweep - tolerance;
                (
                    if whole {
                        [start_angle, start_angle + sweep]
                    } else {
                        range
                    },
                    whole,
                )
            }
            LoopCurve::Circle { center, radius } => {
                on_circle(start, center, radius)?;
                on_circle(end, center, radius)?;
                let tolerance = EPS_PROFILE_WIRE_POINT_MM / radius.get();
                let at = |point: Point2| (point.v - center.v).portable_atan2(point.u - center.u);
                if distance(start, end) <= EPS_PROFILE_WIRE_POINT_MM {
                    ([0.0, TAU], true)
                } else {
                    let middle = frame.uv(edge.middle?)?;
                    on_circle(middle, center, radius)?;
                    let (first, last) = (at(start), at(end));
                    let ccw = |from: f64, to: f64| f64::rem_euclid(to - from, TAU);
                    let from = if ccw(first, at(middle)) < ccw(first, last) {
                        first
                    } else {
                        last
                    };
                    let to = if from == first { last } else { first };
                    let from = f64::rem_euclid(from, TAU);
                    let span = ccw(from, to);
                    (span > tolerance).then_some(())?;
                    ([from, from + span], false)
                }
            }
        };
        Some(Self {
            entity,
            curve,
            range,
            whole,
            ends: [start, end],
            reversed: false,
        })
    }

    fn loop_curve(&self) -> LoopCurve {
        match self.curve {
            LoopCurve::Line { .. } => LoopCurve::Line {
                start: self.ends[0],
                end: self.ends[1],
            },
            LoopCurve::Arc { center, radius, .. } | LoopCurve::Circle { center, radius }
                if !(self.whole && matches!(self.curve, LoopCurve::Circle { .. })) =>
            {
                let [low, high] = self.range;
                if self.reversed {
                    LoopCurve::Arc {
                        center,
                        radius,
                        start_angle: high,
                        sweep: low - high,
                    }
                } else {
                    LoopCurve::Arc {
                        center,
                        radius,
                        start_angle: low,
                        sweep: high - low,
                    }
                }
            }
            whole => whole,
        }
    }

    fn read_piece(&self) -> Option<TrimmedBoundaryUse> {
        TrimmedBoundaryUse::try_new(self.entity.id.clone(), self.range, self.reversed)
    }

    fn point_at(&self, parameter: f64) -> Point2 {
        match self.curve {
            LoopCurve::Line { start, end } => Point2::new(
                parameter.mul_add(end.u - start.u, start.u),
                parameter.mul_add(end.v - start.v, start.v),
            ),
            LoopCurve::Arc { .. } | LoopCurve::Circle { .. } => polar_point(self.curve, parameter),
        }
    }
}

fn orient(pieces: &mut [Piece<'_>]) -> Option<()> {
    let count = pieces.len();
    if count < 2 {
        return None;
    }
    let ends: Vec<_> = pieces.iter().map(|piece| piece.ends).collect();
    let run = runs(&ends, near).find(|run| closes(run, near))?;
    for (piece, ends) in pieces.iter_mut().zip(run) {
        piece.ends = ends;
    }
    for piece in pieces.iter_mut() {
        let [low, high] = piece.range;
        let start = piece.ends[0];
        piece.reversed =
            distance(start, piece.point_at(high)) < distance(start, piece.point_at(low));
    }
    Some(())
}

fn ascending(first: f64, second: f64, tolerance: f64) -> Option<[f64; 2]> {
    let range = [first.min(second), first.max(second)];
    (range[1] - range[0] > tolerance).then_some(range)
}

fn on_circle(point: Point2, center: Point2, radius: PositiveLength) -> Option<()> {
    ((distance(point, center) - radius.get()).abs() <= EPS_PROFILE_WIRE_POINT_MM).then_some(())
}

fn polar_point(curve: LoopCurve, angle: f64) -> Point2 {
    match curve {
        LoopCurve::Arc { center, radius, .. } | LoopCurve::Circle { center, radius } => {
            segment::on_circle(center, radius.get(), angle)
        }
        LoopCurve::Line { start, .. } => start,
    }
}

fn chain(curves: &[&ReadEntity]) -> Option<Vec<CurveUse>> {
    let use_ = |entity: &ReadEntity, reversed| CurveUse {
        entity: entity.id.clone(),
        reversed,
    };
    let (first, rest) = curves.split_first()?;
    if rest.is_empty() {
        let closed = match &first.curve.planar {
            Some(PlanarCurve::Circle { .. } | PlanarCurve::Ellipse { range: None, .. }) => true,
            Some(PlanarCurve::Nurbs(curve)) => {
                curve.periodic()
                    && curve
                        .control_points()
                        .first()
                        .is_some_and(|point| Some(point) == curve.control_points().last())
            }
            _ => false,
        };
        return closed.then(|| vec![use_(first, false)]);
    }
    let ends = curves
        .iter()
        .map(|entity| Some(LoopCurve::new(entity, false)?.ends()))
        .collect::<Option<Vec<_>>>()?;
    let joints = PointGrid::<_, 2>::of(EPS_PROFILE_WIRE_POINT_MM, ends.into_iter().flatten());
    let ends: Vec<_> = joints
        .joints()
        .chunks_exact(2)
        .map(|joint| [joint[0], joint[1]])
        .collect();
    let [Chain::Closed(links)] = &chains(&ends)[..] else {
        return None;
    };
    Some(
        links
            .iter()
            .map(|link| use_(curves[link.curve], link.reversed))
            .collect(),
    )
}

fn open_chain(curves: &[&ReadEntity]) -> bool {
    curves
        .iter()
        .map(|entity| Some(LoopCurve::new(entity, false)?.ends()))
        .collect::<Option<Vec<_>>>()
        .is_some_and(|ends| runs(&ends, near).any(|run| !closes(&run, near)))
}

fn runs<P: Copy>(
    curves: &[[P; 2]],
    near: fn(P, P) -> bool,
) -> impl Iterator<Item = Vec<[P; 2]>> + '_ {
    let first = curves.first().copied();
    first.into_iter().flatten().filter_map(move |from| {
        let mut at = from;
        curves
            .iter()
            .map(|&[start, end]| {
                let ends = if near(at, start) {
                    [start, end]
                } else if near(at, end) {
                    [end, start]
                } else {
                    return None;
                };
                at = ends[1];
                Some(ends)
            })
            .collect()
    })
}

fn closes<P: Copy>(run: &[[P; 2]], near: fn(P, P) -> bool) -> bool {
    run.first()
        .zip(run.last())
        .is_some_and(|(first, last)| near(last[1], first[0]))
}

fn near(left: Point2, right: Point2) -> bool {
    distance(left, right) <= EPS_PROFILE_WIRE_POINT_MM
}

struct SketchFrame {
    origin: Point3,
    normal: Vector3,
    u_axis: Vector3,
    v_axis: Vector3,
}

impl SketchFrame {
    fn new(sketch: &ReadSketch) -> Self {
        let axes = &sketch.axes;
        let normal = *axes.normal.as_raw();
        let u_axis = *axes.u_axis.as_raw();
        Self {
            origin: *axes.origin.as_raw(),
            normal,
            u_axis,
            v_axis: normal.cross(u_axis),
        }
    }

    fn point(&self, uv: Point2) -> Point3 {
        Point3::new(
            self.origin.x + uv.u * self.u_axis.x + uv.v * self.v_axis.x,
            self.origin.y + uv.u * self.u_axis.y + uv.v * self.v_axis.y,
            self.origin.z + uv.u * self.u_axis.z + uv.v * self.v_axis.z,
        )
    }

    fn uv(&self, point: Point3) -> Option<Point2> {
        let offset = Vector3::new(
            point.x - self.origin.x,
            point.y - self.origin.y,
            point.z - self.origin.z,
        );
        (offset.dot(self.normal).abs() <= EPS_PROFILE_WIRE_POINT_MM)
            .then(|| Point2::new(offset.dot(self.u_axis), offset.dot(self.v_axis)))
    }
}

#[derive(Debug, Clone, Copy)]
enum LoopCurve {
    Line {
        start: Point2,
        end: Point2,
    },
    Arc {
        center: Point2,
        radius: PositiveLength,
        start_angle: f64,
        sweep: f64,
    },
    Circle {
        center: Point2,
        radius: PositiveLength,
    },
}

impl LoopCurve {
    fn new(entity: &ReadEntity, reversed: bool) -> Option<Self> {
        Self::of(&entity.curve, reversed)
    }

    fn of(curve: &ReadCurve, reversed: bool) -> Option<Self> {
        Some(match *curve.planar.as_ref()? {
            PlanarCurve::Line { start, end } => {
                let (start, end) = (start.get(), end.get());
                if reversed {
                    Self::Line {
                        start: end,
                        end: start,
                    }
                } else {
                    Self::Line { start, end }
                }
            }
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let sweep = end.get() - start.get();
                if reversed {
                    Self::Arc {
                        center: center.get(),
                        radius,
                        start_angle: end.get(),
                        sweep: -sweep,
                    }
                } else {
                    Self::Arc {
                        center: center.get(),
                        radius,
                        start_angle: start.get(),
                        sweep,
                    }
                }
            }
            PlanarCurve::Circle { center, radius } => Self::Circle {
                center: center.get(),
                radius,
            },
            _ => return None,
        })
    }

    fn segment(self) -> PlanarSegment {
        match self {
            Self::Line { start, end } => PlanarSegment::Line { start, end },
            Self::Arc {
                center,
                radius,
                start_angle,
                sweep,
            } => PlanarSegment::Arc {
                center,
                radius,
                start_angle,
                end_angle: start_angle + sweep,
            },
            Self::Circle { center, radius } => PlanarSegment::Arc {
                center,
                radius,
                start_angle: 0.0,
                end_angle: TAU,
            },
        }
    }

    fn ends(self) -> [Point2; 2] {
        self.segment().ends().into()
    }

    fn middle(self) -> Point2 {
        match self {
            Self::Circle { center, radius } => segment::on_circle(center, radius.get(), 0.0),
            _ => self.sample(0.5),
        }
    }

    fn sample(self, t: f64) -> Point2 {
        match self {
            Self::Line { start, end } => Point2::new(
                t.mul_add(end.u - start.u, start.u),
                t.mul_add(end.v - start.v, start.v),
            ),
            Self::Arc {
                center,
                radius,
                start_angle,
                sweep,
            } => segment::on_circle(center, radius.get(), sweep.mul_add(t, start_angle)),
            Self::Circle { center, radius } => segment::on_circle(center, radius.get(), TAU * t),
        }
    }

    fn touches(self, point: Point2) -> bool {
        self.segment().distance(point) <= EPS_PROFILE_WIRE_POINT_MM
    }
}

fn distance(left: Point2, right: Point2) -> f64 {
    (left.u - right.u).portable_hypot(left.v - right.v)
}

fn encloses(curves: &[LoopCurve], point: Point2) -> bool {
    loop_winding(point, curves.iter().map(|curve| curve.segment())) != 0
}

#[cfg(test)]
mod tests;
