// SPDX-License-Identifier: Apache-2.0
//! Admit straight edge endpoint bounds and cache-first spring support relations.

use crate::history_records::fast_map::FastMap;
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::curve_payloads::SpringCurvePayload;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::surface_curves::SpringLayout;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

/// What the admission of one record leaves unstated.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Note {
    /// A support side of the procedural curve `curve` keeps its native
    /// support fields without a neutral surface chart.
    SupportChart { curve: String, side: usize },
    /// The spring curve `curve` keeps native support pcurves whose endpoint
    /// relation is unresolved.
    SpringPcurve { curve: String },
    /// The vertex at end `end` of the edge `edge` lies off the edge's line.
    /// `retained` states that the end keeps its stored parameter rather than
    /// the vertex's projection onto the line.
    LineEndpointOffCarrier {
        edge: String,
        end: usize,
        retained: bool,
    },
}

impl Note {
    /// The record the note names.
    pub(crate) fn record(&self) -> &str {
        match self {
            Self::LineEndpointOffCarrier { edge, .. } => edge,
            Self::SupportChart { curve, .. } | Self::SpringPcurve { curve } => curve,
        }
    }

    /// The loss of the note for the record whose key is `key`.
    pub(crate) fn loss(&self, key: &str) -> LossNote {
        match self {
            Self::LineEndpointOffCarrier { end, retained, .. } => {
                let parameter = if *retained {
                    "its stored parameter is retained"
                } else {
                    "its parameter is its vertex's projection onto the line"
                };
                F3dLossCode::LineEndpointOffCarrier
                    .note(format!("Edge {key} endpoint {end} is off its line carrier; {parameter}"))
            }
            Self::SupportChart { side, .. } => F3dLossCode::ProceduralSupportChartUnresolved.note(
                format!("Curve {key} support side {side} retains its native support fields without a neutral surface chart"),
            ),
            Self::SpringPcurve { .. } => F3dLossCode::SpringSupportPcurveUnresolved.note(format!(
                "Curve {key} retains native support pcurves whose endpoint relation is unresolved"
            )),
        }
    }
}

/// Admits the geometry of `ir`, and pushes to `losses` one loss per note.
pub(crate) fn admit(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<usize, CodecError> {
    let mut notes = Vec::new();
    let projected = admit_noted(ctx, ir, &mut notes)?;
    losses.extend(notes.iter().map(|note| note.loss(note.record())));
    Ok(projected)
}

/// Admits the geometry of `ir`, and pushes to `notes` what the admission of
/// each record leaves unstated.
pub(crate) fn admit_noted(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    notes: &mut Vec<Note>,
) -> Result<usize, CodecError> {
    let admission = admit_parts(ctx, ir)?;
    let mut projected = 0;
    for edge in admission.edges {
        projected += edge.projected;
        notes.extend(edge.notes);
    }
    notes.extend(admission.supports.into_iter().flatten());
    notes.extend(
        admission
            .replaced
            .into_iter()
            .map(|slot| Note::SpringPcurve {
                curve: ir.geometry.procedural_curves[slot].id.as_str().to_owned(),
            }),
    );
    Ok(projected)
}

/// What the admission of the geometry of a model gives: the projection of
/// each edge, in edge order, the support notes of each procedural curve, in
/// order, and the procedural curves whose spring definition a support check
/// replaces.
pub(crate) struct Admission {
    pub(crate) edges: Vec<Projection>,
    pub(crate) supports: Vec<Vec<Note>>,
    /// The slots of the replaced spring definitions, in order.
    pub(crate) replaced: Vec<usize>,
}

/// What the projection of the endpoints of one edge onto its line gives.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Projection {
    /// The number of its endpoints that the projection moves.
    pub(crate) projected: usize,
    pub(crate) notes: Vec<Note>,
}

/// Admits the geometry of `ir`, as [`admit_noted`] does, by part.
pub(crate) fn admit_parts(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
) -> Result<Admission, CodecError> {
    let edges = project_edges(ir)?;
    let supports = ir
        .geometry
        .procedural_curves
        .iter()
        .map(|curve| {
            let mut notes = Vec::new();
            support_notes(curve, &mut notes);
            notes
        })
        .collect();
    if !ir.geometry.procedural_curves.iter().any(cache_first) {
        return Ok(Admission {
            edges,
            supports,
            replaced: Vec::new(),
        });
    }
    let mut replaced = Vec::new();
    for (slot, replacement) in spring_supports(ctx, ir)? {
        ir.geometry.procedural_curves[slot]
            .replace_definition(ProceduralCurveDefinition::Spring(replacement));
        replaced.push(slot);
    }
    Ok(Admission {
        edges,
        supports,
        replaced,
    })
}

/// Whether `curve` is a spring whose cache comes first.
pub(crate) fn cache_first(curve: &cadmpeg_ir::geometry::ProceduralCurve) -> bool {
    matches!(curve.definition(), ProceduralCurveDefinition::Spring(spring)
        if matches!(spring.layout(), SpringLayout::CacheFirst { .. }))
}

/// Pushes to `notes` each support side of `curve` that keeps its native
/// support fields without a neutral surface chart.
pub(crate) fn support_notes(curve: &cadmpeg_ir::geometry::ProceduralCurve, notes: &mut Vec<Note>) {
    let context = match curve.definition() {
        ProceduralCurveDefinition::Intersection { context, .. } => context,
        ProceduralCurveDefinition::SurfaceCurve { family, .. } => family.context(),
        ProceduralCurveDefinition::SurfaceOffset(offset) => offset.context(),
        ProceduralCurveDefinition::Deformable(deformable) => deformable.context(),
        ProceduralCurveDefinition::Spring(spring) => spring.support_context(),
        _ => return,
    };
    for (side, support) in context.sides().iter().enumerate() {
        if support.surface.is_none() && support.pcurve.is_some() {
            notes.push(Note::SupportChart {
                curve: curve.id.as_str().to_owned(),
                side,
            });
        }
    }
}

fn check_spring_candidate(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    slot: usize,
    curve: &cadmpeg_ir::geometry::ProceduralCurve,
    owner: &cadmpeg_ir::geometry::Curve,
) -> Result<Option<(usize, SpringCurvePayload)>, CodecError> {
    let ProceduralCurveDefinition::Spring(spring) = curve.definition() else {
        return Ok(None);
    };
    let sides = cadmpeg_ir::validate::geometry_consistency::cache_support_endpoint_failures(
        ctx,
        index,
        owner,
        spring.support_context(),
        curve
            .cache_fit_tolerance()
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
    )?;
    if sides.is_empty() {
        return Ok(None);
    }
    let mut layout = spring.layout().to_raw();
    let SpringLayout::CacheFirst { context, .. } = &mut layout else {
        return Ok(None);
    };
    for side in sides {
        context.set_unmapped_pcurve(side, None);
    }
    let replacement =
        SpringCurvePayload::try_new(layout, *spring.direction()).map_err(CodecError::malformed)?;
    Ok(Some((slot, replacement)))
}

/// The slot and the replacement definition of each cache-first spring of
/// `ir` whose support pcurves do not meet its cache endpoints.
pub(crate) fn spring_supports(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<Vec<(usize, SpringCurvePayload)>, CodecError> {
    let index = ModelIndex::new_model_only(ir);
    let mut owners = FastMap::default();
    for curve in &ir.geometry.curves {
        if let Some(construction) = curve.geometry.procedural_construction() {
            owners
                .entry(construction)
                .and_modify(|owner| *owner = None)
                .or_insert(Some(curve));
        }
    }
    let mut candidates = Vec::new();
    for (slot, curve) in ir.geometry.procedural_curves.iter().enumerate() {
        let ProceduralCurveDefinition::Spring(spring) = curve.definition() else {
            continue;
        };
        if !matches!(spring.layout(), SpringLayout::CacheFirst { .. }) {
            continue;
        }
        let Some(owner) = owners.get(&curve.id).copied().flatten() else {
            continue;
        };
        candidates.push((slot, curve, owner));
    }
    let mut replacements = Vec::new();
    let workers = cadmpeg_core::parallelism().min(candidates.len());
    let mut done = 0;
    if workers > 1 && candidates.len() >= 2 {
        let forks = ctx.fork_each(workers, &candidates, |local, &(slot, curve, owner)| {
            Some(check_spring_candidate(local, &index, slot, curve, owner))
        });
        for forked in forks {
            if !ctx.commit_fork(&forked) {
                break;
            }
            done += 1;
            if let Some(replacement) = forked.value? {
                replacements.push(replacement);
            }
        }
    }
    for &(slot, curve, owner) in &candidates[done..] {
        if let Some(replacement) = check_spring_candidate(ctx, &index, slot, curve, owner)? {
            replacements.push(replacement);
        }
    }
    Ok(replacements)
}

#[cfg(test)]
mod tests;

pub(crate) fn project_line_endpoints(
    ir: &mut CadIr,
    notes: &mut Vec<Note>,
) -> Result<usize, CodecError> {
    let mut projected = 0;
    for edge in project_edges(ir)? {
        projected += edge.projected;
        notes.extend(edge.notes);
    }
    Ok(projected)
}

/// Projects the endpoints of each edge of `ir` onto its line carrier, and
/// gives the projection of each edge, in edge order.
fn project_edges(ir: &mut CadIr) -> Result<Vec<Projection>, CodecError> {
    let curves = ir
        .geometry
        .curves
        .iter()
        .filter_map(|curve| line(curve).map(|line| (curve.id.as_str(), line)))
        .collect::<FastMap<_, _>>();
    let vertices = ir
        .geometry
        .vertices
        .iter()
        .map(|vertex| (vertex.id.as_str(), vertex))
        .collect::<FastMap<_, _>>();
    let points = ir
        .geometry
        .points
        .iter()
        .map(|point| (point.id.as_str(), point))
        .collect::<FastMap<_, _>>();
    let linear = ir.tolerances.linear.get();
    let project_one = |edge: &cadmpeg_ir::topology::Edge| {
        let line = edge.curve().and_then(|id| curves.get(id.as_str()).copied());
        let ends = edge.ends.as_ref().map(|ends| {
            [&ends.start, &ends.end].map(|id| {
                vertices
                    .get(id.as_str())
                    .map(|vertex| (*vertex, points.get(vertex.point.as_str()).copied()))
            })
        });
        compute_edge_projection(edge, linear, line, ends.unwrap_or_default())
    };
    let computed = if ir.geometry.edges.len() >= 256 && cadmpeg_core::parallelism() > 1 {
        crate::scoped::ordered(ir.geometry.edges.len(), |idx| {
            project_one(&ir.geometry.edges[idx])
        })
    } else {
        ir.geometry.edges.iter().map(project_one).collect()
    };
    let mut projections = Vec::with_capacity(computed.len());
    for (edge, (parameters, projection)) in ir.geometry.edges.iter_mut().zip(computed) {
        if let Some(parameters) = parameters {
            edge.carrier =
                cadmpeg_ir::topology::EdgeCarrier::new(edge.curve().cloned(), Some(parameters))
                    .map_err(CodecError::malformed)?;
        }
        projections.push(projection);
    }
    Ok(projections)
}

/// The line of `curve`, where it is a solved line.
pub(crate) fn line(
    curve: &cadmpeg_ir::geometry::Curve,
) -> Option<&cadmpeg_ir::geometry::analytic::LineCurve> {
    match &curve.geometry {
        cadmpeg_ir::geometry::CurveGeometry::Solved(
            cadmpeg_ir::geometry::SolvedCurveGeometry::Line(line),
        ) => Some(line),
        _ => None,
    }
}

/// An end of an edge: its vertex, and the point of the vertex.
pub(crate) type End<'a> = Option<(
    &'a cadmpeg_ir::topology::Vertex,
    Option<&'a cadmpeg_ir::topology::Point>,
)>;

/// A stored line point farther from its vertex than this many times the
/// vertex's distance from the line is off along the line: the stored range,
/// not the vertex, misses (CADIR §2.3).
const OFF_RANGE_FACTOR: f64 = 2.0;

/// Projects the endpoints of `edge` onto `line`, the line of its curve,
/// where `ends` holds its start and end and `linear` is the linear
/// tolerance of the model. A stored parameter whose line point misses the
/// end's vertex beyond the tolerance in force gives way to the vertex's
/// orthogonal projection onto the line where the vertex lies on the line
/// within that tolerance, or where the stored point misses the vertex by more
/// than [`OFF_RANGE_FACTOR`] times the vertex's distance from the line. Where
/// the projections would leave the range unordered, every stored parameter is
/// kept. Each end whose vertex lies off the line beyond the tolerance is
/// noted.
fn compute_edge_projection(
    edge: &cadmpeg_ir::topology::Edge,
    linear: f64,
    line: Option<&cadmpeg_ir::geometry::analytic::LineCurve>,
    ends: [End<'_>; 2],
) -> (Option<[f64; 2]>, Projection) {
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::PositiveLength;
    let mut out = Projection::default();
    let (Some(line), Some(range), Some(_)) = (line, edge.param_range(), edge.ends.as_ref()) else {
        return (None, out);
    };
    let origin = line.origin().get();
    let d = *line.direction().as_raw();
    let at = |t: f64| Point3::new(origin.x + t * d.x, origin.y + t * d.y, origin.z + t * d.z);
    let stored = range.get();
    let mut parameters = stored;
    let mut projected = 0;
    // Each end off the line, and whether its projection supersedes it.
    let mut off = Vec::new();
    for (end, found) in ends.into_iter().enumerate() {
        let Some((vertex, point)) = found else {
            continue;
        };
        let Some(point) = point.map(|point| point.position().get()) else {
            continue;
        };
        let tolerance = edge
            .tolerance
            .map_or(linear, PositiveLength::get)
            .max(vertex.tolerance.map_or(linear, PositiveLength::get));
        let miss = point.distance(at(parameters[end]));
        if miss <= tolerance {
            continue;
        }
        let t =
            (point.x - origin.x) * d.x + (point.y - origin.y) * d.y + (point.z - origin.z) * d.z;
        let from_line = point.distance(at(t));
        if from_line > tolerance {
            let supersedes = miss > OFF_RANGE_FACTOR * from_line;
            off.push((end, supersedes));
            if !supersedes {
                continue;
            }
        }
        parameters[end] = t;
        projected += 1;
    }
    let ordered = parameters.iter().all(|t| t.is_finite()) && parameters[0] <= parameters[1];
    if ordered {
        out.projected = projected;
    } else {
        parameters = stored;
    }
    out.notes.extend(
        off.into_iter()
            .map(|(end, supersedes)| Note::LineEndpointOffCarrier {
                edge: edge.id.as_str().to_owned(),
                end,
                retained: !(supersedes && ordered),
            }),
    );
    (Some(parameters), out)
}

pub(crate) fn project_edge(
    edge: &mut cadmpeg_ir::topology::Edge,
    linear: f64,
    line: Option<&cadmpeg_ir::geometry::analytic::LineCurve>,
    ends: [End<'_>; 2],
) -> Result<Projection, CodecError> {
    let (parameters, out) = compute_edge_projection(edge, linear, line, ends);
    if let Some(parameters) = parameters {
        edge.carrier =
            cadmpeg_ir::topology::EdgeCarrier::new(edge.curve().cloned(), Some(parameters))
                .map_err(CodecError::malformed)?;
    }
    Ok(out)
}

pub(crate) fn record_projected(coverage: &mut cadmpeg_ir::report::decode::Coverage, count: usize) {
    if count != 0 {
        let key =
            cadmpeg_ir::report::decode::CoverageKey::new("geometry.line-edge-endpoints-projected");
        let total = coverage.get(key.as_str()).copied().unwrap_or(0) + count;
        coverage.record(key, total);
    }
}
