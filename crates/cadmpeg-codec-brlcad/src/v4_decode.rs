// SPDX-License-Identifier: Apache-2.0
//! Bounded BRL-CAD v4 (`.g`) 128-byte granule body decoding and CADIR
//! lowering for `ID_SOLID`, `ID_COMB` + `ID_MEMB`, and `ID_P_HEAD` + `ID_P_DATA`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_ir::tessellation::fan_indices;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::UnitSystem;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use crate::csg::{ParsedArb8, ParsedCsgPrimitive, ParsedEll, ParsedTgc, ParsedTor};
use crate::csg_brep::{self, LoweredCsg};
use crate::csg_geom::{convert_brlcad_matrix, v_len, would_create_cycle, MIN_GEOM_EPS};
use crate::ids;
use crate::loss::BrlcadLossCode;
use crate::v4::{V4GranuleKind, GRANULE_LEN};

/// Maximum v4 objects (solids, combinations, polysolids) decoded per file.
// resource-cap: MAX_V4_OBJECTS = 2
const MAX_V4_OBJECTS: usize = 65_536;

/// Maximum `ID_MEMB` entries admitted under a single v4 `ID_COMB`.
// resource-cap: MAX_V4_COMB_MEMBERS = 2
const MAX_V4_COMB_MEMBERS: usize = 65_536;

/// Maximum `ID_P_DATA` polygon granules admitted per v4 `ID_P_HEAD`.
// resource-cap: MAX_V4_POLY_GRANULES = 2
const MAX_V4_POLY_GRANULES: usize = 65_536;

const V4_SOLID_TOR: u8 = 1;
const V4_SOLID_GENTGC: u8 = 2;
const V4_SOLID_GENELL: u8 = 3;
const V4_SOLID_GENARB8: u8 = 4;
const V4_SOLID_REC: u8 = 7;
const V4_SOLID_SPH: u8 = 10;

const V4_CGTYPE_ARB4: i16 = 4;
const V4_CGTYPE_SPH: i16 = 11;
const V4_CGTYPE_REC: i16 = 13;

/// Parsed v4 `ID_COMB` member record.
#[derive(Debug, Clone)]
pub(crate) struct V4Member {
    pub(crate) relation: u8,
    pub(crate) name: String,
    pub(crate) matrix: [f64; 16],
}

/// Parsed v4 `ID_COMB` combination header plus its following `ID_MEMB` records.
#[derive(Debug, Clone)]
pub(crate) struct V4Combination {
    pub(crate) name: String,
    pub(crate) is_region: bool,
    pub(crate) region_id: i16,
    pub(crate) aircode: i16,
    pub(crate) material_id: i16,
    pub(crate) los: i16,
    pub(crate) rgb: Option<[u8; 3]>,
    pub(crate) members: Vec<V4Member>,
    pub(crate) has_non_union_ops: bool,
}

/// Parsed v4 `ID_P_HEAD` + `ID_P_DATA` polysolid mesh.
#[derive(Debug, Clone)]
pub(crate) struct V4Polysolid {
    pub(crate) name: String,
    pub(crate) vertices: Vec<[f64; 3]>,
    pub(crate) faces: Vec<[u32; 3]>,
}

/// Decoded v4 object entry.
#[derive(Debug, Clone)]
pub(crate) enum V4Object {
    Solid {
        name: String,
        primitive: ParsedCsgPrimitive,
    },
    Combination(V4Combination),
    Polysolid(V4Polysolid),
}

impl V4Object {
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Solid { name, .. } => name.as_str(),
            Self::Combination(c) => c.name.as_str(),
            Self::Polysolid(p) => p.name.as_str(),
        }
    }
}

/// Result of decoding v4 body granules into structured objects.
#[derive(Debug, Clone, Default)]
pub(crate) struct DecodedV4Bodies {
    pub(crate) objects: Vec<V4Object>,
    pub(crate) pending_granules: usize,
}

/// Decodes BRL-CAD v4 body granules following the initial 128-byte `ID_IDENT`
/// header under `budget`.
pub(crate) fn decode_v4_bodies(
    mut root: View<'_>,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> DecodedV4Bodies {
    let mut out = DecodedV4Bodies::default();
    // Skip granule 0 (ID_IDENT).
    if root.skip(GRANULE_LEN).is_none() {
        return out;
    }

    while root.remaining() >= GRANULE_LEN {
        if out.objects.len() >= MAX_V4_OBJECTS || !budget.charge() {
            break;
        }
        let Some(granule) = root.take(GRANULE_LEN) else {
            break;
        };
        let Some(&kind_byte) = granule.first() else {
            break;
        };
        let kind = V4GranuleKind::from_id(kind_byte);
        match kind {
            V4GranuleKind::Free | V4GranuleKind::Empty | V4GranuleKind::Ident => {}
            V4GranuleKind::Solid => {
                if let Some(obj) = parse_v4_solid(granule) {
                    out.objects.push(obj);
                } else {
                    add_pending(&mut out.pending_granules);
                }
            }
            V4GranuleKind::Combination => {
                let (comb_opt, consumed_pending) =
                    parse_v4_combination(granule, &mut root, budget, losses);
                if let Some(comb) = comb_opt {
                    out.objects.push(V4Object::Combination(comb));
                } else {
                    add_pending(&mut out.pending_granules);
                }
                if let Some(next) = out.pending_granules.checked_add(consumed_pending) {
                    out.pending_granules = next;
                }
            }
            V4GranuleKind::PolyHeader => {
                if let Some(poly) = parse_v4_polysolid(granule, &mut root, budget) {
                    out.objects.push(V4Object::Polysolid(poly));
                } else {
                    add_pending(&mut out.pending_granules);
                }
            }
            _ => {
                add_pending(&mut out.pending_granules);
            }
        }
    }

    out
}

fn add_pending(counter: &mut usize) {
    if let Some(next) = counter.checked_add(1) {
        *counter = next;
    }
}

fn decode_c_str(slice: &[u8]) -> String {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    let prefix = slice.get(..end).unwrap_or_default();
    String::from_utf8_lossy(prefix).trim().to_owned()
}

fn read_i16_be(slice: &[u8], offset: usize) -> Option<i16> {
    let end = offset.checked_add(2)?;
    let mut v = View::over_retained(slice.get(offset..end)?);
    v.i16_be()
}

fn read_f32_be(slice: &[u8], offset: usize) -> Option<f64> {
    let end = offset.checked_add(4)?;
    let mut v = View::over_retained(slice.get(offset..end)?);
    let val = f64::from(v.f32_be()?);
    val.is_finite().then_some(val)
}

fn read_f32_vec3(values: &[f64; 24], start: usize) -> Option<[f64; 3]> {
    Some([
        *values.get(start)?,
        *values.get(start.checked_add(1)?)?,
        *values.get(start.checked_add(2)?)?,
    ])
}

fn parse_v4_solid(granule: &[u8]) -> Option<V4Object> {
    let s_type = *granule.get(1)?;
    let name = decode_c_str(granule.get(2..18)?);
    let s_cgtype = read_i16_be(granule, 18)?;

    let mut values = [0.0_f64; 24];
    for (idx, slot) in values.iter_mut().enumerate() {
        let off = 20_usize.checked_add(idx.checked_mul(4)?)?;
        *slot = read_f32_be(granule, off)?;
    }

    let primitive = match s_type {
        V4_SOLID_TOR => {
            let center = read_f32_vec3(&values, 0)?;
            let h = read_f32_vec3(&values, 3)?;
            let a = read_f32_vec3(&values, 6)?;
            let major_radius = v_len(a);
            let minor_radius = v_len(h);
            if major_radius <= MIN_GEOM_EPS
                || minor_radius <= MIN_GEOM_EPS
                || minor_radius >= major_radius
            {
                return None;
            }
            ParsedCsgPrimitive::Tor(ParsedTor {
                center,
                normal: h,
                major_radius,
                minor_radius,
            })
        }
        V4_SOLID_GENTGC | V4_SOLID_REC => {
            let base = read_f32_vec3(&values, 0)?;
            let height = read_f32_vec3(&values, 3)?;
            let a = read_f32_vec3(&values, 6)?;
            let b = read_f32_vec3(&values, 9)?;
            let c = read_f32_vec3(&values, 12)?;
            let d = read_f32_vec3(&values, 15)?;
            ParsedCsgPrimitive::Tgc(ParsedTgc {
                base,
                height,
                a,
                b,
                c,
                d,
                is_rec: s_type == V4_SOLID_REC || s_cgtype == V4_CGTYPE_REC,
            })
        }
        V4_SOLID_GENELL | V4_SOLID_SPH => {
            let center = read_f32_vec3(&values, 0)?;
            let a = read_f32_vec3(&values, 3)?;
            let b = read_f32_vec3(&values, 6)?;
            let c = read_f32_vec3(&values, 9)?;
            ParsedCsgPrimitive::Ell(ParsedEll {
                center,
                a,
                b,
                c,
                is_sph: s_type == V4_SOLID_SPH || s_cgtype == V4_CGTYPE_SPH,
            })
        }
        V4_SOLID_GENARB8 => {
            let v0 = read_f32_vec3(&values, 0)?;
            let mut vertices = [v0; 8];
            for (i, slot) in vertices.iter_mut().enumerate().skip(1) {
                let delta = read_f32_vec3(&values, i.checked_mul(3)?)?;
                let [v0x, v0y, v0z] = v0;
                let [dx, dy, dz] = delta;
                let px = v0x + dx;
                let py = v0y + dy;
                let pz = v0z + dz;
                if !px.is_finite() || !py.is_finite() || !pz.is_finite() {
                    return None;
                }
                *slot = [px, py, pz];
            }
            if s_cgtype == V4_CGTYPE_ARB4 {
                // Canonical ARB4 collapse: repeat vertices if trailing slots stayed zero.
                if let [v0a, v1, v2, v3, v4, v5, v6, v7] = vertices {
                    if [v4, v5, v6, v7].iter().all(|&p| p == v0) {
                        vertices = [v0a, v1, v2, v3, v3, v3, v3, v3];
                    }
                }
            }
            ParsedCsgPrimitive::Arb8(ParsedArb8 { vertices })
        }
        _ => return None,
    };

    Some(V4Object::Solid { name, primitive })
}

fn parse_v4_combination(
    g: &[u8],
    root: &mut View<'_>,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> (Option<V4Combination>, usize) {
    let Some(&c_flags) = g.get(1) else {
        return (None, 0);
    };
    let name = decode_c_str(g.get(2..18).unwrap_or_default());
    let region_id = read_i16_be(g, 18).unwrap_or(0);
    let aircode = read_i16_be(g, 20).unwrap_or(0);
    let c_length_raw = read_i16_be(g, 22).unwrap_or(0);
    let material_id = read_i16_be(g, 26).unwrap_or(0);
    let los = read_i16_be(g, 28).unwrap_or(0);
    let c_override = g.get(30).copied().unwrap_or(0);
    let rgb = if c_override != 0 {
        g.get(31..34).and_then(|s| <[u8; 3]>::try_from(s).ok())
    } else {
        None
    };

    if c_length_raw < 0 {
        losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
            "BRL-CAD v4 ID_COMB `{name}` declares negative member count {c_length_raw}"
        )));
        return (None, 0);
    }
    let member_count = usize::try_from(c_length_raw).unwrap_or(0);
    if member_count > MAX_V4_COMB_MEMBERS {
        losses.push(BrlcadLossCode::ScanCapped.note(format!(
            "BRL-CAD v4 ID_COMB `{name}` member count ({member_count}) exceeds cap ({MAX_V4_COMB_MEMBERS})"
        )));
        return (None, 0);
    }

    let mut members = Vec::new();
    if members.try_reserve_exact(member_count).is_err() {
        return (None, 0);
    }
    let mut has_non_union_ops = false;
    let mut pending = 0_usize;

    for _ in 0..member_count {
        if !budget.charge() {
            add_pending(&mut pending);
            break;
        }
        if root.remaining() < GRANULE_LEN {
            losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
                "BRL-CAD v4 ID_COMB `{name}` truncated before reading all {member_count} member(s)"
            )));
            break;
        }
        // Peek record id before consuming so unexpected granules aren't swallowed silently.
        if root.unread().first().copied() != Some(b'M') {
            losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
                "BRL-CAD v4 ID_COMB `{name}` expected ID_MEMB granule"
            )));
            break;
        }
        let Some(mg) = root.take(GRANULE_LEN) else {
            break;
        };
        let relation = mg.get(1).copied().unwrap_or(b'u');
        if relation != b'u' {
            has_non_union_ops = true;
        }
        let inst_name = decode_c_str(mg.get(18..34).unwrap_or_default());
        let memb_name = if inst_name.is_empty() {
            decode_c_str(mg.get(2..18).unwrap_or_default())
        } else {
            inst_name
        };
        let mut matrix = [
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ];
        let mut mat_ok = true;
        for (idx, slot) in matrix.iter_mut().enumerate() {
            let Some(off) = idx.checked_mul(4).and_then(|o| o.checked_add(36)) else {
                mat_ok = false;
                break;
            };
            if let Some(val) = read_f32_be(mg, off) {
                *slot = val;
            } else {
                mat_ok = false;
                break;
            }
        }
        if !mat_ok {
            add_pending(&mut pending);
            continue;
        }
        members.push(V4Member {
            relation,
            name: memb_name,
            matrix,
        });
    }

    let comb = V4Combination {
        name,
        is_region: c_flags == b'R',
        region_id,
        aircode,
        material_id,
        los,
        rgb,
        members,
        has_non_union_ops,
    };
    (Some(comb), pending)
}

fn parse_v4_polysolid(g: &[u8], root: &mut View<'_>, budget: &WorkBudget) -> Option<V4Polysolid> {
    let name = decode_c_str(g.get(2..18)?);
    let mut vertices: Vec<[f64; 3]> = Vec::new();
    let mut vert_map: BTreeMap<[u64; 3], u32> = BTreeMap::new();
    let mut faces: Vec<[u32; 3]> = Vec::new();
    let mut poly_count = 0_usize;

    while root.remaining() >= GRANULE_LEN && root.unread().first().copied() == Some(b'Q') {
        if poly_count >= MAX_V4_POLY_GRANULES || !budget.charge() {
            break;
        }
        let Some(pg) = root.take(GRANULE_LEN) else {
            break;
        };
        poly_count = poly_count.checked_add(1)?;
        let q_count = usize::from(pg.get(1).copied().unwrap_or(0));
        if !(3..=5).contains(&q_count) {
            continue;
        }
        let mut ring = Vec::new();
        if ring.try_reserve_exact(q_count).is_err() {
            return None;
        }
        let mut ok = true;
        for vi in 0..q_count {
            let Some(base) = vi.checked_mul(12).and_then(|o| o.checked_add(4)) else {
                ok = false;
                break;
            };
            let (Some(x), Some(y), Some(z)) = (
                read_f32_be(pg, base),
                read_f32_be(pg, base.checked_add(4)?),
                read_f32_be(pg, base.checked_add(8)?),
            ) else {
                ok = false;
                break;
            };
            let key = [x.to_bits(), y.to_bits(), z.to_bits()];
            let idx = if let Some(&existing) = vert_map.get(&key) {
                existing
            } else {
                let Ok(new_idx) = u32::try_from(vertices.len()) else {
                    ok = false;
                    break;
                };
                vertices.push([x, y, z]);
                vert_map.insert(key, new_idx);
                new_idx
            };
            ring.push(idx);
        }
        if !ok || ring.len() < 3 {
            continue;
        }
        faces.extend(
            fan_indices(ring.iter().copied()).filter(|&[a, b, c]| a != b && b != c && a != c),
        );
    }

    if vertices.is_empty() || faces.is_empty() {
        return None;
    }
    Some(V4Polysolid {
        name,
        vertices,
        faces,
    })
}

/// Lowers decoded v4 objects into CADIR `ProductDefinition`s, `Occurrence`s,
/// exact B-rep solids, and polysolid tessellations.
///
/// Returns the count of pending granules.
pub(crate) fn lower_v4_model(
    ctx: &DecodeContext<'_>,
    title: &str,
    unit_system: Option<&UnitSystem>,
    bodies: &DecodedV4Bodies,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<usize, CodecError> {
    let mut root_def =
        ProductDefinition::root(ids::document(), cadmpeg_ir::ExternalDocument::default());
    root_def.kind = Some(ProductDefinitionKind::Assembly);
    if !title.is_empty() {
        root_def.source_name = Some(title.to_owned());
    }
    root_def.units = unit_system.cloned();

    let mut index_by_name: BTreeMap<&str, usize> = BTreeMap::new();
    let mut object_defs: Vec<ProductDefinition> = Vec::new();
    if object_defs.try_reserve_exact(bodies.objects.len()).is_err() {
        return Err(CodecError::malformed(
            "BRL-CAD v4 product definition allocation failed",
        ));
    }

    for (obj_idx, obj) in bodies.objects.iter().enumerate() {
        let name = obj.name();
        if !name.is_empty() {
            index_by_name.entry(name).or_insert(obj_idx);
        }
        let mut def = ProductDefinition::new(ids::object(obj_idx), Storage::Embedded);
        if !name.is_empty() {
            def.source_name = Some(name.to_owned());
        }
        def.units = unit_system.cloned();
        match obj {
            V4Object::Solid { .. } => {
                def.kind = Some(ProductDefinitionKind::Part);
                def.bom_properties.insert(
                    cadmpeg_core::nonblank_const!("brlcad.type"),
                    "ID_SOLID".to_owned(),
                );
            }
            V4Object::Polysolid(_) => {
                def.kind = Some(ProductDefinitionKind::Part);
                def.bom_properties.insert(
                    cadmpeg_core::nonblank_const!("brlcad.type"),
                    "ID_POLY".to_owned(),
                );
            }
            V4Object::Combination(c) => {
                def.kind = Some(if c.is_region {
                    ProductDefinitionKind::Part
                } else {
                    ProductDefinitionKind::Assembly
                });
                def.bom_properties.insert(
                    cadmpeg_core::nonblank_const!("brlcad.type"),
                    "ID_COMB".to_owned(),
                );
                if c.is_region {
                    def.bom_properties.insert(
                        cadmpeg_core::nonblank_const!("brlcad.region"),
                        "true".to_owned(),
                    );
                    def.bom_properties.insert(
                        cadmpeg_core::nonblank_const!("brlcad.region_id"),
                        c.region_id.to_string(),
                    );
                    def.bom_properties.insert(
                        cadmpeg_core::nonblank_const!("brlcad.aircode"),
                        c.aircode.to_string(),
                    );
                    def.bom_properties.insert(
                        cadmpeg_core::nonblank_const!("brlcad.material_id"),
                        c.material_id.to_string(),
                    );
                    def.bom_properties.insert(
                        cadmpeg_core::nonblank_const!("brlcad.los"),
                        c.los.to_string(),
                    );
                }
                if let Some([r, g, b]) = c.rgb {
                    def.bom_properties.insert(
                        cadmpeg_core::nonblank_const!("brlcad.rgb"),
                        format!("{r}/{g}/{b}"),
                    );
                }
            }
        }
        object_defs.push(def);
    }

    // Collect region RGB colors inherited by pure-union member solids (when unique).
    let mut member_colors: BTreeMap<usize, Color> = BTreeMap::new();
    let mut dag_edges: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut placed_children: BTreeSet<usize> = BTreeSet::new();

    for (parent_idx, obj) in bodies.objects.iter().enumerate() {
        let V4Object::Combination(comb) = obj else {
            continue;
        };
        if comb.has_non_union_ops {
            let intersect_count = comb.members.iter().filter(|m| m.relation == b'+').count();
            let subtract_count = comb.members.iter().filter(|m| m.relation == b'-').count();
            losses.push(BrlcadLossCode::CsgBooleanUnlowered.note(format!(
                "BRL-CAD v4 ID_COMB `{}` uses non-union CSG boolean operators (intersect={intersect_count}, subtract={subtract_count}); boolean evaluation is not yet lowered",
                comb.name
            )));
            if let Some(parent_def) = object_defs.get_mut(parent_idx) {
                parent_def.bom_properties.insert(
                    cadmpeg_core::nonblank_const!("brlcad.csg_boolean"),
                    "true".to_owned(),
                );
                parent_def.bom_properties.insert(
                    cadmpeg_core::nonblank_const!("brlcad.member_count"),
                    comb.members.len().to_string(),
                );
            }
            continue;
        }
        for (memb_idx, memb) in comb.members.iter().enumerate() {
            let Some(&child_idx) = index_by_name.get(memb.name.as_str()) else {
                losses.push(BrlcadLossCode::CombinationReferenceUnresolved.note(format!(
                    "BRL-CAD v4 ID_COMB `{}` references missing object `{}`",
                    comb.name, memb.name
                )));
                continue;
            };
            if would_create_cycle(&dag_edges, parent_idx, child_idx) {
                losses.push(BrlcadLossCode::CombinationCycleBroken.note(format!(
                    "BRL-CAD v4 ID_COMB `{}` -> `{}` introduces a cycle and was omitted",
                    comb.name, memb.name
                )));
                continue;
            }
            let transform = convert_brlcad_matrix(memb.matrix);
            if transform.is_none() {
                losses.push(BrlcadLossCode::CombinationUnreadable.note(format!(
                    "BRL-CAD v4 ID_COMB `{}` member `{}` has non-affine or non-finite 4x4 matrix; using identity",
                    comb.name, memb.name
                )));
            }
            let occ_id = ids::occurrence(parent_idx, memb_idx);
            let mut occ = Occurrence::new(occ_id.clone(), ids::object(child_idx), transform);
            if !memb.name.is_empty() {
                occ.name = Some(memb.name.clone());
            }
            ctx.charge_entities(1, "BRL-CAD v4 combination occurrence")?;
            ir.model.occurrences.push(occ);
            if let Some(parent_def) = object_defs.get_mut(parent_idx) {
                parent_def.occurrences.push(occ_id);
            }
            if let Some([r, g, b]) = comb.rgb {
                member_colors
                    .entry(child_idx)
                    .or_insert_with(|| Color::from_rgba8(r, g, b, 255));
            }
            dag_edges.entry(parent_idx).or_default().push(child_idx);
            placed_children.insert(child_idx);
        }
    }

    for (obj_idx, obj) in bodies.objects.iter().enumerate() {
        if placed_children.contains(&obj_idx) {
            continue;
        }
        let occ_id = ids::root_occurrence(obj_idx);
        let mut occ = Occurrence::new(occ_id.clone(), ids::object(obj_idx), None);
        if !obj.name().is_empty() {
            occ.name = Some(obj.name().to_owned());
        }
        ctx.charge_entities(1, "BRL-CAD v4 root occurrence")?;
        ir.model.occurrences.push(occ);
        root_def.occurrences.push(occ_id);
    }

    let mut pending = bodies.pending_granules;

    for (obj_idx, obj) in bodies.objects.iter().enumerate() {
        match obj {
            V4Object::Solid { name, primitive } => {
                let color = member_colors.get(&obj_idx).copied();
                match csg_brep::lower_csg_primitive(ctx, obj_idx, name, color, primitive, ir)? {
                    Some(LoweredCsg::Brep(body_id)) => {
                        if let Some(def) = object_defs.get_mut(obj_idx) {
                            def.bodies.push(body_id);
                        }
                    }
                    Some(LoweredCsg::Tessellated) => {}
                    None => add_pending(&mut pending),
                }
            }
            V4Object::Polysolid(poly) => {
                let color = member_colors.get(&obj_idx).copied();
                if !emit_v4_polysolid(ctx, obj_idx, poly, color, ir)? {
                    add_pending(&mut pending);
                }
            }
            V4Object::Combination(_) => {}
        }
    }

    ctx.charge_entities(1, "BRL-CAD v4 document product definition")?;
    ir.model.product_definitions.push(root_def);
    for def in object_defs {
        ctx.charge_entities(1, "BRL-CAD v4 object product definition")?;
        ir.model.product_definitions.push(def);
    }

    Ok(pending)
}

fn emit_v4_polysolid(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    poly: &V4Polysolid,
    color: Option<Color>,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    let mut vertices = Vec::new();
    if vertices.try_reserve_exact(poly.vertices.len()).is_err() {
        return Ok(false);
    }
    for &[x, y, z] in &poly.vertices {
        let Some(fp) = FinitePoint3::new(Point3::new(x, y, z)) else {
            return Ok(false);
        };
        vertices.push(fp);
    }
    let retained_bytes = vertices
        .len()
        .checked_mul(std::mem::size_of::<FinitePoint3>())
        .and_then(|v| {
            poly.faces
                .len()
                .checked_mul(std::mem::size_of::<[u32; 3]>())
                .and_then(|f| v.checked_add(f))
        })
        .ok_or_else(|| CodecError::Malformed("BRL-CAD v4 polysolid byte overflow".into()))?;
    ctx.retain_bytes(
        u64_from_index(retained_bytes),
        "retain BRL-CAD v4 polysolid",
    )?;
    let mesh = TessellationMesh::List {
        vertices,
        triangles: poly.faces.clone(),
    };
    let name = if poly.name.is_empty() {
        None
    } else {
        NonBlankString::new(poly.name.clone())
    };
    let Ok(tess) = Tessellation::from_parts(ids::bot_tessellation(obj_idx), mesh, Vec::new())
    else {
        return Ok(false);
    };
    let tess = tess.with_of(Meshed::Definition {
        definition: ids::object(obj_idx),
        name,
        color,
        visible: None,
    });
    ctx.charge_entities(1, "BRL-CAD v4 polysolid tessellation")?;
    ir.model.tessellations.push(tess);
    Ok(true)
}
