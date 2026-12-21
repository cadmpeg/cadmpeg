// SPDX-License-Identifier: Apache-2.0
//! Resolve feature lineage to `SolidCraft` face references.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

use super::lower::{Lineage, ProducerMeta};
use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::names::{GenerationRole, Generator, NameKind, SplitSide, TopoName};
use cadmpeg_ir::design::selection::{PickTarget, Picked};
use cadmpeg_ir::document::CadIr;
use serde_json::Value;

const FACE_ALIGNMENT_TOLERANCE: f64 = 1e-6;
const FRAME_DEGENERACY_TOLERANCE: f64 = 1e-12;
const SPLIT_SIDE_SEPARATION: f64 = 1e-6;

pub(super) struct ResolvedFace {
    pub body: String,
    pub origin_feature: u64,
    pub name: String,
    pub normal: [f64; 3],
    pub point: [f64; 3],
}

pub(super) struct ResolvedEdge {
    pub body: Option<String>,
    pub name: Option<String>,
    pub point: [f64; 3],
    pub edge_ref: Option<Value>,
}

pub(super) fn edge_resolver<'a>(
    ir: &'a CadIr,
    lineage: &'a Lineage,
) -> impl Fn(&Picked) -> Result<ResolvedEdge, CodecError> + 'a {
    let edges = OnceCell::new();
    let curves = OnceCell::new();
    let vertices = OnceCell::new();
    let points = OnceCell::new();
    move |pick| {
        use cadmpeg_ir::design::names::NativeNameValue;
        use cadmpeg_ir::design::selection::PickDomain;
        use cadmpeg_ir::geometry::InlineCurve;
        let named = resolve_edge_name(ir, lineage, pick)?;
        let bounded = matches!(&pick.target, PickTarget::Entity(name) if matches!(unwrap_modified(name), TopoName::Bounded { .. }));
        let name = named.as_ref().map(|(_, name)| name.clone()).or_else(|| {
            (!bounded)
                .then(|| {
                    pick.native.as_ref().and_then(|native| match &native.value {
                        NativeNameValue::Text(name) if native.codec.as_str() == "solidcraft" => {
                            Some(name.as_str().to_owned())
                        }
                        _ => None,
                    })
                })
                .flatten()
        });
        let interval = match &pick.domain {
            Some(PickDomain::EdgeInterval { start, end }) => Some(start.get().midpoint(end.get())),
            _ => None,
        };
        let witness = pick.witness.as_ref();
        let location = witness.and_then(|w| {
            w.point
                .map(point)
                .or_else(|| {
                    w.curves.first().and_then(|curve| match curve {
                        InlineCurve::Line(line) => interval.map(|t| {
                            let origin = point(line.origin());
                            let direction = vec3(line.direction());
                            std::array::from_fn(|i| origin[i] + direction[i] * t)
                        }),
                        InlineCurve::Circle(circle) => {
                            let angle = interval.unwrap_or(0.0);
                            let origin = point(circle.center());
                            let x = vec3(*circle.frame().reference());
                            let y = cross(vec3(*circle.frame().axis()), x);
                            Some(std::array::from_fn(|i| {
                                origin[i]
                                    + circle.radius().get()
                                        * (x[i] * angle.cos() + y[i] * angle.sin())
                            }))
                        }
                        _ => None,
                    })
                })
                .or_else(|| w.frame.as_ref().map(|frame| point(frame.origin)))
        });
        let location = location.or_else(|| {
            use cadmpeg_ir::design::refs::EntityRef;
            use cadmpeg_ir::geometry::SolvedCurveGeometry;
            use cadmpeg_ir::topology::EdgeCarrier;
            let edge_id = pick.resolved.as_ref()?.iter().find_map(|id| match id {
                EntityRef::Edge(id) => Some(id),
                _ => None,
            })?;
            let edge = edges
                .get_or_init(|| {
                    ir.geometry
                        .edges
                        .iter()
                        .rev()
                        .map(|x| (&x.id, x))
                        .collect::<BTreeMap<_, _>>()
                })
                .get(edge_id)
                .copied()?;
            let (curve_id, interval) = match &edge.carrier {
                EdgeCarrier::Bounded(id, range) => (id, Some(range.endpoints())),
                EdgeCarrier::Curve(id) => (id, None),
                _ => return None,
            };
            let curve = curves
                .get_or_init(|| {
                    ir.geometry
                        .curves
                        .iter()
                        .rev()
                        .map(|x| (&x.id, x))
                        .collect::<BTreeMap<_, _>>()
                })
                .get(curve_id)
                .copied()?;
            let interval = interval.or_else(|| curve.parameter_range.map(Into::into));
            match curve.geometry.solved()? {
                SolvedCurveGeometry::Line(line) => {
                    let Some([a, b]) = interval else {
                        let ends = edge.ends.as_ref()?;
                        let vertex_point = |id| {
                            let vertex = vertices
                                .get_or_init(|| {
                                    ir.geometry
                                        .vertices
                                        .iter()
                                        .rev()
                                        .map(|x| (&x.id, x))
                                        .collect::<BTreeMap<_, _>>()
                                })
                                .get(id)
                                .copied()?;
                            let position = points
                                .get_or_init(|| {
                                    ir.geometry
                                        .points
                                        .iter()
                                        .rev()
                                        .map(|x| (&x.id, x))
                                        .collect::<BTreeMap<_, _>>()
                                })
                                .get(&vertex.point)
                                .copied()?;
                            Some(point(position.position()))
                        };
                        let start = vertex_point(&ends.start)?;
                        let end = vertex_point(&ends.end)?;
                        return (start != end)
                            .then(|| std::array::from_fn(|i| start[i].midpoint(end[i])));
                    };
                    if a >= b {
                        return None;
                    }
                    let t = a.midpoint(b);
                    let origin = point(line.origin());
                    let direction = vec3(line.direction());
                    Some(std::array::from_fn(|i| origin[i] + direction[i] * t))
                }
                SolvedCurveGeometry::Circle(circle) => {
                    let t = match interval {
                        Some([a, b]) if a < b => a.midpoint(b),
                        Some(_) => return None,
                        None if edge.ends.is_none() => 0.0,
                        None => return None,
                    };
                    let center = point(circle.center());
                    let x = vec3(*circle.frame().reference());
                    let y = cross(vec3(*circle.frame().axis()), x);
                    Some(std::array::from_fn(|i| {
                        center[i] + circle.radius().get() * (x[i] * t.cos() + y[i] * t.sin())
                    }))
                }
                _ => None,
            }
        });
        let point = location
            .filter(|p| p.iter().all(|v| v.is_finite()))
            .ok_or_else(|| {
                CodecError::NotImplemented("SolidCraft edge has no interior witness point".into())
            })?;
        Ok(ResolvedEdge {
            body: named.map(|(body, _)| body),
            name,
            point,
            edge_ref: None,
        })
    }
}

fn fail() -> CodecError {
    CodecError::NotImplemented("SolidCraft face reference cannot be resolved".into())
}
fn vec3(v: cadmpeg_ir::units::UnitVector3) -> [f64; 3] {
    let v = cadmpeg_ir::math::Vector3::from(v);
    [v.x, v.y, v.z]
}
fn point(p: cadmpeg_ir::units::FinitePoint3) -> [f64; 3] {
    let p = p.get();
    [p.x, p.y, p.z]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
fn scale(a: [f64; 3], k: f64) -> [f64; 3] {
    a.map(|x| x * k)
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn box_face_normal(corner: [f64; 3], size: [f64; 3], p: [f64; 3]) -> Option<[f64; 3]> {
    if corner
        .into_iter()
        .chain(size)
        .chain(p)
        .any(|value| !value.is_finite())
        || size.into_iter().any(|value| value <= 0.0)
    {
        return None;
    }
    let max: [f64; 3] = std::array::from_fn(|axis| corner[axis] + size[axis]);
    let tolerance = size.into_iter().fold(1.0_f64, f64::max) * FACE_ALIGNMENT_TOLERANCE;
    if (0..3).any(|axis| p[axis] < corner[axis] - tolerance || p[axis] > max[axis] + tolerance) {
        return None;
    }
    let faces = [
        (0, corner[0], [-1.0, 0.0, 0.0]),
        (0, max[0], [1.0, 0.0, 0.0]),
        (1, corner[1], [0.0, -1.0, 0.0]),
        (1, max[1], [0.0, 1.0, 0.0]),
        (2, corner[2], [0.0, 0.0, -1.0]),
        (2, max[2], [0.0, 0.0, 1.0]),
    ];
    let mut matches = faces
        .into_iter()
        .filter(|(axis, coordinate, _)| (p[*axis] - *coordinate).abs() <= tolerance)
        .map(|(_, _, normal)| normal);
    let normal = matches.next()?;
    matches.next().is_none().then_some(normal)
}
fn unit(a: [f64; 3]) -> Result<[f64; 3], CodecError> {
    let len = dot(a, a).sqrt();
    if !len.is_finite() || len < FRAME_DEGENERACY_TOLERANCE {
        Err(fail())
    } else {
        Ok(scale(a, 1.0 / len))
    }
}
fn unwrap_modified(mut name: &TopoName) -> &TopoName {
    while let TopoName::Modified { from, .. } = name {
        name = from;
    }
    name
}

fn contains_split(name: &TopoName) -> bool {
    match name {
        TopoName::Split { .. } => true,
        TopoName::Modified { from, .. } | TopoName::Instance { of: from, .. } => {
            contains_split(from)
        }
        TopoName::Blend { between, .. } => between.iter().any(contains_split),
        TopoName::Meeting { faces, .. } => faces.iter().any(contains_split),
        TopoName::Bounded { faces, ends, .. } => {
            faces.iter().chain(ends.iter()).any(contains_split)
        }
        TopoName::Merged { from, .. } => from.iter().any(contains_split),
        TopoName::Generated { .. } | TopoName::Root { .. } => false,
    }
}

pub(super) fn resolve_face(
    ir: &CadIr,
    lineage: &Lineage,
    pick: &Picked,
    fallback_plane: Option<&FrameValue>,
) -> Result<ResolvedFace, CodecError> {
    if matches!(&pick.target, PickTarget::Entity(name) if matches!(unwrap_modified(name), TopoName::Bounded { .. }))
    {
        if let Some((_, name)) = resolve_edge_name(ir, lineage, pick)? {
            return Err(CodecError::NotImplemented(format!(
                "SolidCraft sketch cannot attach to edge {name}"
            )));
        }
    }
    resolve_face_inner(lineage, pick, fallback_plane, false)
}

fn resolve_face_inner(
    lineage: &Lineage,
    pick: &Picked,
    fallback_plane: Option<&FrameValue>,
    name_only: bool,
) -> Result<ResolvedFace, CodecError> {
    let PickTarget::Entity(topo) = &pick.target else {
        return Err(fail());
    };
    let topo = unwrap_modified(topo);
    if let TopoName::Split { .. } = topo {
        return resolve_split_face(lineage, pick, topo, fallback_plane, name_only);
    }
    let TopoName::Generated {
        kind: NameKind::Face,
        feature,
        role,
        generator,
        ..
    } = topo
    else {
        return Err(fail());
    };
    lineage.require_feature(feature)?;
    let witness = pick.witness.as_ref();
    let witness_point = witness.and_then(|w| {
        w.point
            .map(point)
            .or_else(|| w.frame.as_ref().map(|f| point(f.origin)))
            .or_else(|| match &w.surface {
                Some(cadmpeg_ir::geometry::InlineSurface::Plane(p)) => Some(point(p.origin())),
                _ => None,
            })
    });
    let witness_normal = witness
        .and_then(|w| w.frame.as_ref().map(|frame| vec3(frame.z_axis)))
        .or_else(|| witness.and_then(|w| w.direction.map(vec3)))
        .or_else(|| {
            witness.and_then(|w| match &w.surface {
                Some(cadmpeg_ir::geometry::InlineSurface::Plane(p)) => {
                    Some(vec3(*p.frame().axis()))
                }
                _ => None,
            })
        });
    let normal_hint = witness_normal.or_else(|| fallback_plane.map(|f| vec3(f.z_axis)));
    let (id, body, name, normal, default_point) =
        match lineage.producers.get(feature).ok_or_else(fail)? {
            ProducerMeta::Extrude {
                target_id,
                sketch,
                body,
                plane_origin,
                plane_normal,
                reversed,
                symmetric,
                start_offset,
                two_sided,
            } => {
                if name_only && *start_offset {
                    return Err(CodecError::NotImplemented(
                        "SolidCraft edge names for offset extrudes are not resolved".into(),
                    ));
                }
                let (name, normal) = match role {
                    Some(GenerationRole::Start) => {
                        let positive = if *symmetric && !*start_offset {
                            false
                        } else {
                            *reversed
                        };
                        let role = if *start_offset {
                            if *reversed {
                                "cap:high"
                            } else {
                                "cap:low"
                            }
                        } else if *symmetric {
                            "bottom"
                        } else if *two_sided {
                            if *reversed {
                                "top"
                            } else {
                                "bottom"
                            }
                        } else {
                            "start"
                        };
                        (
                            role.to_owned(),
                            scale(*plane_normal, if positive { 1.0 } else { -1.0 }),
                        )
                    }
                    Some(GenerationRole::End) => {
                        let role = if *start_offset {
                            if *reversed {
                                "cap:low"
                            } else {
                                "cap:high"
                            }
                        } else if *reversed {
                            "bottom"
                        } else {
                            "top"
                        };
                        (
                            role.to_owned(),
                            scale(*plane_normal, if *reversed { -1.0 } else { 1.0 }),
                        )
                    }
                    Some(GenerationRole::Side) => {
                        let Some(Generator::SketchEntity(entity)) = generator else {
                            return Err(fail());
                        };
                        let curve = lineage
                            .sketches
                            .get(sketch)
                            .and_then(|m| m.0.get(entity))
                            .and_then(|e| e.curve_id.as_ref())
                            .ok_or_else(fail)?;
                        (
                            format!("side:{curve}"),
                            normal_hint
                                .or_else(|| name_only.then_some([1.0, 0.0, 0.0]))
                                .ok_or_else(fail)?,
                        )
                    }
                    _ => return Err(fail()),
                };
                (*target_id, body, name, normal, *plane_origin)
            }
            ProducerMeta::PrimitiveBox {
                target_id,
                body,
                corner,
                size,
            } => {
                let point_hint = witness_point.or_else(|| fallback_plane.map(|f| point(f.origin)));
                let n = witness_normal
                    .or_else(|| {
                        size.and_then(|size| {
                            point_hint.and_then(|p| box_face_normal(*corner, size, p))
                        })
                    })
                    .or_else(|| fallback_plane.map(|f| vec3(f.z_axis)))
                    .ok_or_else(fail)?;
                let axes = [
                    ([1., 0., 0.], "+x"),
                    ([-1., 0., 0.], "-x"),
                    ([0., 1., 0.], "+y"),
                    ([0., -1., 0.], "-y"),
                    ([0., 0., 1.], "+z"),
                    ([0., 0., -1.], "-z"),
                ];
                let (axis, name) = axes
                    .into_iter()
                    .find(|(axis, _)| dot(*axis, n) >= 1.0 - FACE_ALIGNMENT_TOLERANCE)
                    .ok_or_else(fail)?;
                (*target_id, body, name.to_owned(), axis, [0.; 3])
            }
            ProducerMeta::PrimitiveCylinder {
                target_id,
                body,
                base,
                axis,
            } => {
                let (name, n) = match role {
                    Some(GenerationRole::Start) => ("bottom", scale(*axis, -1.)),
                    Some(GenerationRole::End) => ("top", *axis),
                    Some(GenerationRole::Side) => (
                        "side",
                        normal_hint
                            .or_else(|| name_only.then_some([1.0, 0.0, 0.0]))
                            .ok_or_else(fail)?,
                    ),
                    _ => return Err(fail()),
                };
                (*target_id, body, name.to_owned(), n, *base)
            }
        };
    lineage.require_body(body)?;
    Ok(ResolvedFace {
        body: body.clone(),
        origin_feature: id,
        name: format!("F{id}:{name}"),
        normal: unit(normal)?,
        point: witness_point
            .or_else(|| fallback_plane.map(|f| point(f.origin)))
            .unwrap_or(default_point),
    })
}

fn resolve_split_face(
    lineage: &Lineage,
    pick: &Picked,
    name: &TopoName,
    fallback_plane: Option<&FrameValue>,
    name_only: bool,
) -> Result<ResolvedFace, CodecError> {
    let TopoName::Split {
        feature,
        from,
        piece,
        side,
    } = name
    else {
        return Err(fail());
    };
    let mut parent_pick = pick.clone();
    parent_pick.target = PickTarget::Entity(from.as_ref().clone());
    let mut parent = resolve_face_inner(lineage, &parent_pick, fallback_plane, name_only)?;
    let Some(feature) = feature.as_ref() else {
        return Err(CodecError::NotImplemented(
            "SolidCraft split face has no splitting feature".into(),
        ));
    };
    lineage.require_feature(feature)?;
    let Some(meta) = lineage.splits.get(feature) else {
        return Err(CodecError::NotImplemented(
            "SolidCraft split face names a split that was not written".into(),
        ));
    };
    lineage.require_body(&meta.body)?;
    if meta.body != parent.body {
        return Err(CodecError::NotImplemented(
            "SolidCraft split face belongs to another body".into(),
        ));
    }
    if !meta.faces.iter().any(|face| face == &parent.name) {
        return Err(CodecError::NotImplemented(
            "SolidCraft split face was not a target of that split".into(),
        ));
    }
    let role = split_role(lineage, pick, *piece, *side, meta, name_only)?;
    let marker = format!("F{}:split:{role}", meta.target_id);
    parent.name = qualify_piece(&parent.name, &marker)?;
    Ok(parent)
}

fn split_role(
    lineage: &Lineage,
    pick: &Picked,
    piece: Option<u32>,
    side: Option<SplitSide>,
    meta: &super::lower::SplitFaceMeta,
    name_only: bool,
) -> Result<String, CodecError> {
    if let Some(side) = side {
        let role = match side {
            SplitSide::Positive => "+",
            SplitSide::Negative => "-",
            SplitSide::Inside | SplitSide::Outside | SplitSide::Left | SplitSide::Right => {
                return Err(CodecError::NotImplemented(
                    "SolidCraft plane split has no inside, outside, left, or right piece".into(),
                ));
            }
        };
        return Ok(role.to_owned());
    }
    if piece.is_none() {
        return Err(CodecError::NotImplemented(
            "SolidCraft split side is not stated".into(),
        ));
    }
    let Some(witness) = pick.witness.as_ref().and_then(|witness| witness.point) else {
        return Err(CodecError::NotImplemented(
            "SolidCraft split side is not stated and the pick has no witness point".into(),
        ));
    };
    let witness = point(witness);
    let signed = dot(sub(witness, meta.plane_origin), meta.plane_normal);
    if !signed.is_finite() || signed.abs() <= SPLIT_SIDE_SEPARATION {
        return Err(CodecError::NotImplemented(
            "SolidCraft split witness lies on the splitting plane".into(),
        ));
    }
    if !name_only {
        lineage.losses.borrow_mut().push(
            crate::loss::SolidcraftLossCode::SplitSideInferred
                .note("the split side was inferred from the saved witness point"),
        );
    }
    Ok(if signed > 0.0 { "+" } else { "-" }.to_owned())
}

fn qualify_piece(parent: &str, marker: &str) -> Result<String, CodecError> {
    let (body, tie) = trailing_tie(parent);
    let qualified = match piece_qualifiers(body)? {
        Some((stem, existing)) => {
            let mut names: BTreeSet<String> = existing.into_iter().map(str::to_owned).collect();
            names.insert(marker.to_owned());
            format!(
                "{stem}#[{}]",
                names.into_iter().collect::<Vec<_>>().join(",")
            )
        }
        None => format!("{body}#[{marker}]"),
    };
    Ok(match tie {
        Some(tie) => format!("{qualified}#{tie}"),
        None => qualified,
    })
}

fn trailing_tie(name: &str) -> (&str, Option<&str>) {
    let Some(index) = name.rfind('#') else {
        return (name, None);
    };
    let digits = &name[index + 1..];
    if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
        (&name[..index], Some(digits))
    } else {
        (name, None)
    }
}

fn piece_qualifiers(name: &str) -> Result<Option<(&str, Vec<&str>)>, CodecError> {
    let Some(close) = name.len().checked_sub(1).filter(|_| name.ends_with(']')) else {
        return Ok(None);
    };
    let Some(open) = name[..close].rfind("#[") else {
        return Ok(None);
    };
    let Some(stem) = name.get(..open).filter(|stem| !stem.is_empty()) else {
        return Ok(None);
    };
    Ok(Some((stem, qualifier_items(&name[open + 2..close])?)))
}

fn qualifier_items(inner: &str) -> Result<Vec<&str>, CodecError> {
    let mut items = Vec::new();
    let (mut depth, mut parens, mut start) = (0usize, 0usize, 0usize);
    for (index, byte) in inner.bytes().enumerate() {
        match byte {
            b'[' => depth = depth.checked_add(1).ok_or_else(unbalanced_piece)?,
            b']' => depth = depth.checked_sub(1).ok_or_else(unbalanced_piece)?,
            b'(' => parens = parens.checked_add(1).ok_or_else(unbalanced_piece)?,
            b')' => parens = parens.checked_sub(1).ok_or_else(unbalanced_piece)?,
            b',' if depth == 0 && parens == 0 => {
                if let Some(item) = inner.get(start..index).filter(|item| !item.is_empty()) {
                    items.push(item);
                }
                start = index.checked_add(1).ok_or_else(unbalanced_piece)?;
            }
            _ => {}
        }
    }
    if depth != 0 || parens != 0 {
        return Err(unbalanced_piece());
    }
    if let Some(item) = inner.get(start..).filter(|item| !item.is_empty()) {
        items.push(item);
    }
    Ok(items)
}

fn unbalanced_piece() -> CodecError {
    CodecError::NotImplemented("SolidCraft split face name has unbalanced piece qualifiers".into())
}

pub(super) fn face_plane_ref(face: &ResolvedFace, frame: &FrameValue) -> Result<Value, CodecError> {
    let n = unit(face.normal)?;
    let z = vec3(frame.z_axis);
    let x = vec3(frame.x_axis);
    let y = vec3(frame.y_axis);
    let alignment = dot(z, n);
    let flipped = if alignment >= 1.0 - FACE_ALIGNMENT_TOLERANCE {
        false
    } else if alignment <= -1.0 + FACE_ALIGNMENT_TOLERANCE {
        true
    } else {
        return Err(fail());
    };
    let y = if flipped { scale(y, -1.) } else { y };
    let axis = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]
        .into_iter()
        .find(|a| dot(*a, n).abs() < 0.6)
        .ok_or_else(fail)?;
    let cx = unit(sub(axis, scale(n, dot(axis, n))))?;
    let cy = cross(n, cx);
    let origin = point(frame.origin);
    let delta = sub(origin, scale(n, dot(origin, n)));
    let raw = [dot(x, cx), dot(x, cy)];
    let length = (raw[0] * raw[0] + raw[1] * raw[1]).sqrt();
    if length < FRAME_DEGENERACY_TOLERANCE {
        return Err(fail());
    }
    let base = json!({"type":"face", "plane":{"origin":origin,"x_dir":x,"y_dir":y}, "at":face.point,"name":face.name, "anchor":{"target":{"body":face.body,"origin_feature":face.origin_feature,"name":face.name,"point":face.point,"certificate":{"kind":"lineage"}},"component":0,"path":[],"author_path":[],"coordinates":[dot(delta,cx),dot(delta,cy)],"x_axis":[raw[0]/length,raw[1]/length]}});
    Ok(if flipped {
        json!({"type":"flipped","base":base})
    } else {
        base
    })
}

pub(super) fn edge_name(a: &str, b: &str) -> String {
    if a <= b {
        format!("{a}|{b}")
    } else {
        format!("{b}|{a}")
    }
}
pub(super) fn resolve_edge_name(
    _ir: &CadIr,
    lineage: &Lineage,
    pick: &Picked,
) -> Result<Option<(String, String)>, CodecError> {
    let PickTarget::Entity(name) = &pick.target else {
        return Ok(None);
    };
    if contains_split(name) {
        return Err(CodecError::NotImplemented(
            "SolidCraft edge names on split faces are not resolved".into(),
        ));
    }
    let TopoName::Bounded { faces, .. } = unwrap_modified(name) else {
        return Ok(None);
    };
    if faces.len() != 2 {
        return Ok(None);
    }
    let mut resolved = Vec::new();
    for face in faces {
        let mut p = pick.clone();
        p.target = PickTarget::Entity(face.clone());
        resolved.push(resolve_face_inner(lineage, &p, None, true)?);
    }
    if resolved[0].body != resolved[1].body {
        return Err(fail());
    }
    Ok(Some((
        resolved[0].body.clone(),
        edge_name(&resolved[0].name, &resolved[1].name),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(z: f64) -> FrameValue {
        cadmpeg_core::serde_erase::json::from_value(json!({"origin":{"x":2.0,"y":3.0,"z":4.0},"x_axis":{"x":1.0,"y":0.0,"z":0.0},"y_axis":{"x":0.0,"y":z,"z":0.0},"z_axis":{"x":0.0,"y":0.0,"z":z}})).unwrap()
    }

    #[test]
    fn sorted_edge_name_has_no_wrapper() {
        assert_eq!(edge_name("F2:top", "F2:side:c1"), "F2:side:c1|F2:top");
    }

    #[test]
    fn lineage_axes_skip_the_normal_axis() {
        let frame = FrameValue {
            origin: cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                4.0, 2.0, 3.0,
            ))
            .unwrap(),
            x_axis: cadmpeg_ir::units::UnitVector3::Y_AXIS,
            y_axis: cadmpeg_ir::units::UnitVector3::Z_AXIS,
            z_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
        };
        let face = ResolvedFace {
            body: "Body1".into(),
            origin_feature: 1,
            name: "F1:+x".into(),
            normal: [1.0, 0.0, 0.0],
            point: [4.0, 2.0, 3.0],
        };
        let plane = face_plane_ref(&face, &frame).unwrap();
        assert_eq!(plane["anchor"]["coordinates"], json!([2.0, 3.0]));
        assert_eq!(plane["anchor"]["x_axis"], json!([1.0, 0.0]));
    }

    #[test]
    fn upright_and_flipped_face_planes_use_lineage_axes() {
        let face = ResolvedFace {
            body: "Body1".into(),
            origin_feature: 2,
            name: "F2:top".into(),
            normal: [0.0, 0.0, 1.0],
            point: [2.0, 3.0, 4.0],
        };
        let upright = face_plane_ref(&face, &frame(1.0)).unwrap();
        assert_eq!(upright["anchor"]["coordinates"], json!([2.0, 3.0]));
        assert_eq!(upright["anchor"]["x_axis"], json!([1.0, 0.0]));
        let flipped = face_plane_ref(&face, &frame(-1.0)).unwrap();
        assert_eq!(flipped["type"], "flipped");
        assert_eq!(flipped["base"]["plane"]["y_dir"], json!([0.0, 1.0, 0.0]));
    }

    #[test]
    fn box_face_uses_witness_normal_before_flipped_sketch_plane() {
        use cadmpeg_ir::design::ids::FeatureId;
        use cadmpeg_ir::design::names::{NameKind, TopoName};
        use cadmpeg_ir::design::selection::{PickTarget, Picked, Witness};

        let feature = FeatureId::mint("synthetic:test:feature#box").unwrap();
        let mut lineage = Lineage::default();
        lineage.producers.insert(
            feature.clone(),
            ProducerMeta::PrimitiveBox {
                target_id: 1,
                body: "Body1".to_owned(),
                corner: [0.0; 3],
                size: Some([4.0, 6.0, 8.0]),
            },
        );
        let pick = Picked {
            target: PickTarget::Entity(TopoName::Generated {
                kind: NameKind::Face,
                feature,
                role: None,
                generator: None,
                index: None,
            }),
            context: None,
            native: None,
            domain: None,
            witness: Some(Witness {
                point: Some(
                    cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                        2.0, 3.0, 4.0,
                    ))
                    .unwrap(),
                ),
                direction: Some(cadmpeg_ir::units::UnitVector3::Z_AXIS),
                ..Witness::default()
            }),
            resolved: None,
            resolution: None,
        };

        let face = resolve_face_inner(&lineage, &pick, Some(&frame(-1.0)), false).unwrap();
        assert_eq!(face.name, "F1:+z");
        let plane = face_plane_ref(&face, &frame(-1.0)).unwrap();
        assert_eq!(plane["type"], "flipped");
        assert_eq!(plane["base"]["name"], "F1:+z");

        let mut point_only_pick = pick;
        let witness = point_only_pick.witness.as_mut().unwrap();
        witness.point = Some(
            cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(2.0, 3.0, 8.0))
                .unwrap(),
        );
        witness.direction = None;
        let face =
            resolve_face_inner(&lineage, &point_only_pick, Some(&frame(-1.0)), false).unwrap();
        assert_eq!(face.name, "F1:+z");
        let plane = face_plane_ref(&face, &frame(-1.0)).unwrap();
        assert_eq!(plane["type"], "flipped");
        assert_eq!(plane["base"]["name"], "F1:+z");
    }

    #[test]
    fn nested_split_qualifiers_stay_sorted_and_keep_a_tie() {
        assert_eq!(
            qualify_piece("F2:top", "F4:split:+").unwrap(),
            "F2:top#[F4:split:+]"
        );
        assert_eq!(
            qualify_piece("F2:top#[F6:split:-]#2", "F4:split:+").unwrap(),
            "F2:top#[F4:split:+,F6:split:-]#2"
        );
    }

    #[test]
    fn a_plane_split_rejects_a_non_plane_side() {
        use cadmpeg_core::CodecError;
        use cadmpeg_ir::design::ids::FeatureId;
        use cadmpeg_ir::design::names::{GenerationRole, NameKind, SplitSide, TopoName};
        use cadmpeg_ir::design::selection::{PickTarget, Picked};

        let lineage = Lineage::default();
        let pick = Picked {
            target: PickTarget::Entity(TopoName::Generated {
                kind: NameKind::Face,
                feature: FeatureId::mint("synthetic:test:feature#Extrude1").unwrap(),
                role: Some(GenerationRole::End),
                generator: None,
                index: None,
            }),
            context: None,
            native: None,
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        };
        let meta = super::super::lower::SplitFaceMeta {
            target_id: 4,
            body: "Body1".to_owned(),
            plane_origin: [0.0; 3],
            plane_normal: [0.0, 1.0, 0.0],
            faces: vec!["F2:top".to_owned()],
        };
        for side in [
            SplitSide::Inside,
            SplitSide::Outside,
            SplitSide::Left,
            SplitSide::Right,
        ] {
            let CodecError::NotImplemented(reason) =
                split_role(&lineage, &pick, None, Some(side), &meta, true).unwrap_err()
            else {
                panic!("side {side:?} was accepted");
            };
            assert!(reason.contains("plane split"), "{reason}");
        }
    }

    #[test]
    fn split_face_edge_is_refused() {
        use std::collections::BTreeSet;

        use cadmpeg_core::CodecError;
        use cadmpeg_ir::design::ids::{FeatureId, SketchId};
        use cadmpeg_ir::design::names::{GenerationRole, NameKind, SplitSide, TopoName};
        use cadmpeg_ir::design::selection::{PickTarget, Picked};
        use cadmpeg_ir::document::CadIr;

        let feature = FeatureId::mint("synthetic:test:feature#Extrude1").unwrap();
        let mut lineage = Lineage::default();
        lineage.producers.insert(
            feature.clone(),
            ProducerMeta::Extrude {
                target_id: 2,
                sketch: SketchId::mint("synthetic:test:sketch#Sketch1").unwrap(),
                body: "Body1".to_owned(),
                plane_origin: [0.0; 3],
                plane_normal: [0.0, 0.0, 1.0],
                reversed: false,
                symmetric: false,
                start_offset: false,
                two_sided: false,
            },
        );
        let generated = |role| TopoName::Generated {
            kind: NameKind::Face,
            feature: feature.clone(),
            role: Some(role),
            generator: None,
            index: None,
        };
        let pick = Picked {
            target: PickTarget::Entity(TopoName::Bounded {
                faces: BTreeSet::from([
                    TopoName::Split {
                        feature: Some(
                            FeatureId::mint("synthetic:test:feature#SplitFace1").unwrap(),
                        ),
                        from: Box::new(generated(GenerationRole::End)),
                        piece: None,
                        side: Some(SplitSide::Positive),
                    },
                    generated(GenerationRole::Start),
                ]),
                ends: BTreeSet::new(),
                index: None,
            }),
            context: None,
            native: None,
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        };
        let error = resolve_edge_name(&CadIr::empty(), &lineage, &pick).unwrap_err();
        let CodecError::NotImplemented(reason) = error else {
            panic!("expected a refusal");
        };
        assert!(reason.contains("split"));
    }
}
