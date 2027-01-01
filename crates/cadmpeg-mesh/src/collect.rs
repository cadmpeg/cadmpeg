// SPDX-License-Identifier: Apache-2.0
//! The placed triangle meshes of a document.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{BodyId, FaceId, ProductDefinitionId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::queries::placed::{placed_instances, Visited};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{Meshed, Tessellation};
use cadmpeg_ir::topology::{Body, BodyKind};
use cadmpeg_ir::transform::Transform;
use cadmpeg_tessellate::{Options, Tessellator};

use crate::loss::MeshLossCode;
use crate::mesh::Mesh;

const CHORD_RATIO: f64 = 1.0e-3;
const FINEST_CHORD_RATIO: f64 = 2.0e-5;
const CHORD_LIMIT: f64 = 0.1;
const CHORD_TOLERANCES: f64 = 10.0;
const ANGLE: f64 = 0.261_8;
// resource-cap: MAX_FACE_VERTICES = N
const MAX_FACE_VERTICES: usize = 200_000;
const JOIN_RATIO: f64 = 0.1;

pub(crate) struct Collected {
    pub(crate) meshes: Vec<Mesh>,
    pub(crate) losses: Vec<LossNote>,
}

struct Bounds {
    low: [f64; 3],
    high: [f64; 3],
}

impl Bounds {
    const fn empty() -> Self {
        Self {
            low: [f64::INFINITY; 3],
            high: [f64::NEG_INFINITY; 3],
        }
    }

    fn grow(&mut self, point: Point3, by: f64) {
        for (axis, value) in [point.x, point.y, point.z].into_iter().enumerate() {
            self.low[axis] = self.low[axis].min(value - by);
            self.high[axis] = self.high[axis].max(value + by);
        }
    }

    fn diagonal(&self) -> Option<f64> {
        let square: f64 = (0..3)
            .map(|axis| (self.high[axis] - self.low[axis]).powi(2))
            .sum();
        Some(square.sqrt()).filter(|length| length.is_finite() && *length > 0.0)
    }
}

fn body_faces<'ir>(index: &ModelIndex<'ir>, body: &Body) -> Vec<&'ir FaceId> {
    let lists = index.child_lists();
    lists
        .stated_body_regions(&body.id)
        .iter()
        .flat_map(|region| region.stated_shells())
        .flat_map(|shell| lists.stated_shell_faces(shell))
        .map(|face| &face.id)
        .collect()
}

fn options(index: &ModelIndex<'_>, faces: &[&FaceId]) -> Options {
    let query = StandardIndex;
    let mut bounds = Bounds::empty();
    for face in faces
        .iter()
        .filter_map(|face| index.faces(face.as_str(), query))
    {
        match index
            .surfaces(face.surface.as_str(), query)
            .and_then(|surface| surface.geometry.solved())
        {
            Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                for pole in nurbs.poles() {
                    bounds.grow(pole.get(), 0.0);
                }
            }
            Some(SolvedSurfaceGeometry::Sphere(sphere)) => {
                bounds.grow(sphere.center().get(), sphere.radius().get().abs());
            }
            _ => {}
        }
        let vertices = face
            .loops
            .stated()
            .filter_map(|id| index.loops(id.as_str(), query))
            .flat_map(|ring| ring.coedges().iter())
            .filter_map(|id| index.coedges(id.as_str(), query))
            .filter_map(|coedge| index.edges(coedge.edge.as_str(), query))
            .flat_map(cadmpeg_ir::topology::Edge::vertices);
        for vertex in vertices {
            if let Some(point) = index
                .vertices(vertex.as_str(), query)
                .and_then(|vertex| index.points(vertex.point.as_str(), query))
            {
                bounds.grow(point.position().get(), 0.0);
            }
        }
    }
    let tolerance = index.ir().tolerances.linear.get();
    let chord = bounds.diagonal().map_or(CHORD_LIMIT, |diagonal| {
        (diagonal * CHORD_RATIO)
            .min(CHORD_LIMIT)
            .max(diagonal * FINEST_CHORD_RATIO)
            .max(tolerance * CHORD_TOLERANCES)
    });
    Options {
        chord,
        angle: ANGLE,
        pcurve_tolerance: None,
        max_vertices: MAX_FACE_VERTICES,
    }
}

fn stored(tessellation: &Tessellation, name: Option<String>) -> Mesh {
    let mut mesh = Mesh::named(name);
    mesh.positions = tessellation
        .vertices()
        .into_iter()
        .map(cadmpeg_ir::scalar::FinitePoint3::get)
        .collect();
    mesh.triangles = tessellation.triangles();
    mesh.drop_invalid();
    mesh.weld_equal();
    mesh
}

#[derive(Default)]
struct Faults {
    unmeshed: Vec<String>,
    coarse: Vec<String>,
    open: Vec<String>,
}

fn exact(
    options: Options,
    tessellator: &mut Tessellator<'_>,
    body: &Body,
    faces: &[&FaceId],
    faults: &mut Faults,
) -> Result<Mesh, CodecError> {
    let chord = options.chord;
    tessellator.set_options(options);
    let mut mesh = Mesh::named(body.name.clone());
    for (face, result) in faces.iter().zip(tessellator.faces(faces)) {
        let part = match result {
            Ok(part) => part,
            Err(refusal) => {
                faults.unmeshed.push(format!("{face}: {refusal}"));
                continue;
            }
        };
        if part.refinement_exhausted {
            faults.coarse.push(face.to_string());
        }
        let mut own = Mesh {
            name: None,
            positions: part.positions,
            triangles: part
                .triangles
                .iter()
                .filter_map(|corners| {
                    let [a, b, c] = corners.map(|at| u32::try_from(at).ok());
                    Some([a?, b?, c?])
                })
                .collect(),
        };
        own.drop_invalid();
        mesh.append(&own)?;
    }
    mesh.weld_equal();
    mesh.weld_open(chord * JOIN_RATIO);
    if body.kind == BodyKind::Solid && !mesh.triangles.is_empty() && !mesh.open_sides().is_empty() {
        faults.open.push(body.id.to_string());
    }
    Ok(mesh)
}

impl Faults {
    fn losses(&self) -> Vec<LossNote> {
        [
            (
                MeshLossCode::WriterFaceUnmeshed,
                &self.unmeshed,
                "face(s) do not mesh and are not written",
            ),
            (
                MeshLossCode::WriterFaceCoarse,
                &self.coarse,
                "face(s) are coarser than the chord and angle limits",
            ),
            (
                MeshLossCode::WriterMeshOpen,
                &self.open,
                "solid(s) give a mesh that is not closed",
            ),
        ]
        .into_iter()
        .filter_map(|(code, records, text)| {
            let first = records.first()?;
            Some(code.note(format!("{} {text}, first {first}", records.len())))
        })
        .collect()
    }
}

fn definition_name(ir: &CadIr, id: &ProductDefinitionId) -> Option<String> {
    ir.model
        .product_definitions
        .iter()
        .find(|definition| definition.id == *id)
        .and_then(|definition| definition.label.clone().or(definition.source_name.clone()))
}

/// Records with the placement of each of their instances.
type At<'ir, Id> = Vec<(&'ir Id, Transform)>;

/// The instances of the bodies and of the definitions in the current state of
/// `ir`, with a loss for each place that the document does not state.
fn placements<'ir>(
    ir: &'ir CadIr,
    losses: &mut Vec<LossNote>,
) -> (At<'ir, BodyId>, At<'ir, ProductDefinitionId>) {
    let mut definitions = Vec::new();
    let mut unresolved = Vec::new();
    let mut unstated = BTreeSet::new();
    let instances = placed_instances(ir, &mut |visited| match visited {
        Visited::Placed(placed) => {
            unstated.extend(placed.placement.unstated());
            if placed.held {
                definitions.push((placed.definition, placed.placement.or_from_origins()));
            }
        }
        Visited::Unresolved { error, .. } => unresolved.push(error.to_string()),
        Visited::Absent { .. } => {}
    });
    for error in unresolved {
        losses.push(MeshLossCode::WriterPlacementUnresolved.note(format!(
            "a part of the current state does not resolve and is not written: {error}"
        )));
    }
    match instances {
        Ok(instances) => {
            for occurrence in unstated {
                losses.push(MeshLossCode::WriterPlacementAssumed.note(format!(
                    "{occurrence} states no placement and is written at the origin of its owner"
                )));
            }
            let bodies = (instances.iter())
                .map(|instance| (instance.body, instance.placement.or_from_origins()))
                .collect();
            (bodies, definitions)
        }
        Err(failure) => {
            losses.push(MeshLossCode::WriterPlacementUnresolved.note(format!(
                "{}; each body is written once, without the placement of an occurrence",
                failure.refusal.message()
            )));
            let bodies = (ir.geometry.bodies.iter())
                .map(|body| (&body.id, Transform::identity()))
                .collect();
            let roots = (ir.model.product_definitions.iter())
                .filter(|definition| definition.is_root())
                .map(|definition| (&definition.id, Transform::identity()))
                .collect();
            (bodies, roots)
        }
    }
}

/// The meshes that `ir` shows, each in the space of the document.
///
/// A body is meshed from its exact faces. A body without exact faces, or with
/// a face that does not mesh, is shown by its stored tessellation where the
/// document holds one. The display mesh of a definition stands in only where
/// the document shows nothing else.
pub(crate) fn collect(ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<Collected, CodecError> {
    let mut losses = Vec::new();
    let (bodies_at, definitions_at) = placements(ir, &mut losses);
    let display = DisplayIndex::of(ir);
    let index = ModelIndex::new_model_only(ir);
    let mut tessellator =
        Tessellator::new(ir, Options::default()).within(EvaluationAdmission::Write(ctx));
    let mut displays: BTreeMap<&BodyId, Vec<&Tessellation>> = BTreeMap::new();
    let mut owned: BTreeMap<&ProductDefinitionId, Vec<&Tessellation>> = BTreeMap::new();
    let mut shown: BTreeMap<&ProductDefinitionId, Vec<&Tessellation>> = BTreeMap::new();
    let mut unresolved = Vec::new();
    for tessellation in ir
        .model
        .tessellations
        .iter()
        .filter(|tessellation| tessellation.state.is_none())
    {
        match &tessellation.of {
            Meshed::Body { body, .. } => displays.entry(body).or_default().push(tessellation),
            Meshed::Definition { definition, .. } => {
                owned.entry(definition).or_default().push(tessellation);
            }
            Meshed::Display { definition } => {
                shown.entry(definition).or_default().push(tessellation);
            }
            Meshed::Unresolved => unresolved.push(tessellation),
            Meshed::Presentation { .. } => {}
        }
    }
    let bodies: BTreeMap<&BodyId, &Body> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| (&body.id, body))
        .collect();
    let mut faults = Faults::default();
    let mut local: BTreeMap<&BodyId, Mesh> = BTreeMap::new();
    let mut meshes = Vec::new();
    let lost = || CodecError::InvalidInput("a placement leaves the finite range".to_owned());
    for (id, placement) in &bodies_at {
        let Some((id, body)) = bodies.get_key_value(id) else {
            continue;
        };
        if !display.is_shown(*id) {
            continue;
        }
        if !local.contains_key(*id) {
            let faces = body_faces(&index, body);
            let mut found = Faults::default();
            let mut mesh = exact(
                options(&index, &faces),
                &mut tessellator,
                body,
                &faces,
                &mut found,
            )?;
            if mesh.triangles.is_empty() || !found.unmeshed.is_empty() {
                let mut display = Mesh::named(body.name.clone());
                for tessellation in displays.get(*id).into_iter().flatten() {
                    display.append(&stored(tessellation, None))?;
                }
                if !display.triangles.is_empty() {
                    display.weld_equal();
                    mesh = display;
                    found = Faults::default();
                }
            }
            if let Some(transform) = body.transform {
                mesh = mesh.placed(transform).ok_or_else(lost)?;
            }
            faults.unmeshed.append(&mut found.unmeshed);
            faults.coarse.append(&mut found.coarse);
            faults.open.append(&mut found.open);
            local.insert(*id, mesh);
        }
        let mesh = &local[*id];
        if !mesh.triangles.is_empty() {
            meshes.push(mesh.placed(*placement).ok_or_else(lost)?);
        }
    }
    let place = |stock: &BTreeMap<&ProductDefinitionId, Vec<&Tessellation>>,
                 meshes: &mut Vec<Mesh>|
     -> Result<(), CodecError> {
        for (definition, placement) in &definitions_at {
            for tessellation in stock.get(definition).into_iter().flatten() {
                let name = match &tessellation.of {
                    Meshed::Definition {
                        visible: Some(false),
                        ..
                    } => continue,
                    Meshed::Definition {
                        name: Some(name), ..
                    } => Some(name.to_string()),
                    _ => definition_name(ir, definition),
                };
                let mesh = stored(tessellation, name);
                if !mesh.triangles.is_empty() {
                    meshes.push(mesh.placed(*placement).ok_or_else(lost)?);
                }
            }
        }
        Ok(())
    };
    place(&owned, &mut meshes)?;
    if meshes.is_empty() {
        place(&shown, &mut meshes)?;
    }
    if meshes.is_empty() {
        meshes.extend(
            unresolved
                .into_iter()
                .map(|tessellation| stored(tessellation, None))
                .filter(|mesh| !mesh.triangles.is_empty()),
        );
    }
    losses.extend(faults.losses());
    Ok(Collected { meshes, losses })
}

#[cfg(test)]
mod tests;
