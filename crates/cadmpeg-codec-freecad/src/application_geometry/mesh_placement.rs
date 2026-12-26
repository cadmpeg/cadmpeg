// SPDX-License-Identifier: Apache-2.0
//! Model-space placement of application meshes and their link uses.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{Tessellation, TessellationId};
use cadmpeg_ir::transform::Transform;

use crate::loss::FreecadLossCode;
use crate::native::{ProductNode, ProductNodeRecord, PropertyRecord};

// resource-cap: MAX_MESH_PLACEMENT_WORK = 4
const MAX_MESH_PLACEMENT_WORK: usize = 65_536;

/// `parents` names the container occurrence each occurrence sits in.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    parents: &HashMap<OccurrenceId, OccurrenceId>,
    properties: &[PropertyRecord],
    records: &[ProductNodeRecord],
    losses: &mut Vec<LossNote>,
    admitted_entities: &mut u64,
) -> Result<(), CodecError> {
    let mesh_properties = properties
        .iter()
        .filter(|property| property.type_name == "Mesh::PropertyMeshKernel")
        .map(|property| (format!("{}:mesh", property.id), property))
        .collect::<HashMap<_, _>>();
    let mut meshes = HashMap::<&str, Vec<&Tessellation>>::new();
    for mesh in &ir.model.tessellations {
        if let Some(property) = mesh_properties.get(mesh.id.as_str()) {
            meshes.entry(&property.owner).or_default().push(mesh);
        }
    }
    if meshes.is_empty() {
        return Ok(());
    }
    let definitions: HashMap<&str, &str> = ir
        .model
        .product_definitions
        .iter()
        .filter_map(|definition| {
            definition
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                .map(|object| (definition.id.as_str(), object))
        })
        .collect();
    let mut own_occurrences = HashMap::new();
    let mut children = HashMap::<&str, Vec<&Occurrence>>::new();
    for occurrence in &ir.model.occurrences {
        if let Some(parent) = parents.get(&occurrence.id) {
            children
                .entry(parent.as_str())
                .or_default()
                .push(occurrence);
        }
        if let Some(object) = occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
        {
            if definitions.get(occurrence.prototype.as_str()).copied() == Some(object) {
                own_occurrences.entry(object).or_insert(occurrence);
            }
        }
    }
    let mut owners = HashMap::<&str, Vec<&str>>::new();
    for record in records {
        for member in record.members() {
            owners.entry(member).or_default().push(&record.object);
        }
        if record.external_document().is_none() {
            if let Some(prototype) = record.prototype() {
                owners.entry(prototype).or_default().push(&record.object);
            }
        }
    }
    let mut reachable = meshes.keys().copied().collect::<HashSet<_>>();
    let mut pending = reachable.iter().copied().collect::<Vec<_>>();
    while let Some(object) = pending.pop() {
        for owner in owners.get(object).into_iter().flatten() {
            if reachable.insert(owner) {
                pending.push(owner);
            }
        }
    }
    for children in children.values_mut() {
        children.retain(|child| {
            definitions
                .get(child.prototype.as_str())
                .is_some_and(|object| reachable.contains(object))
        });
    }
    let placements = properties
        .iter()
        .filter(|property| property.name == "Placement")
        .map(|property| (property.owner.as_str(), property))
        .collect::<HashMap<_, _>>();
    let shape_owners = properties
        .iter()
        .filter(|property| property.name == "Shape")
        .map(|property| property.owner.as_str())
        .collect::<HashSet<_>>();
    let allowance = records
        .len()
        .checked_add(ir.model.occurrences.len())
        .and_then(|count| count.checked_mul(64))
        .ok_or_else(|| CodecError::malformed("mesh placement work allowance overflows"))?
        .max(MAX_MESH_PLACEMENT_WORK);
    let scene = Scene {
        ctx,
        meshes,
        records: records
            .iter()
            .map(|record| (record.object.as_str(), record))
            .collect(),
        occurrences: &ir.model.occurrences,
        definitions,
        own_occurrences,
        children,
        reachable,
        work: WorkBudget::new(allowance),
    };
    let occurrence_index = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (occurrence.id.as_str(), occurrence))
        .collect::<HashMap<_, _>>();
    let mut world = HashMap::new();
    let mut output = Vec::new();
    for mesh in &ir.model.tessellations {
        let Some(property) = mesh_properties.get(mesh.id.as_str()) else {
            output.push(mesh.clone());
            continue;
        };
        // `FreeCAD` applies a mesh object's `Placement` to its kernel.
        let own_placement = match placements.get(property.owner.as_str()).copied() {
            None => Some(Transform::identity()),
            Some(placement) => {
                crate::placement::placement_matrix(placement)
                    .ok()
                    .and_then(|frame| match frame {
                        Some(frame) => Some(frame.transform()),
                        None if !shape_owners.contains(property.owner.as_str()) => {
                            Some(Transform::identity())
                        }
                        None => scene
                            .own_occurrences
                            .get(property.owner.as_str())
                            .and_then(|occurrence| occurrence.transform),
                    })
            }
        };
        let transform = match scene.own_occurrences.get(property.owner.as_str()).copied() {
            Some(occurrence) => world_transform(
                ctx,
                occurrence,
                &occurrence_index,
                parents,
                &mut world,
                &mut HashSet::new(),
            )?,
            None => own_placement,
        };
        // A mesh whose model-space placement is unknown is stated at its own
        // placement, or at its stored coordinates where that is unknown too.
        if transform.is_none() {
            unplaced_loss(ctx, losses, mesh.id.as_str())?;
        }
        output.push(placed_mesh(
            mesh,
            transform.or(own_placement).unwrap_or_default(),
            None,
        )?);
    }
    let mut population = u64_from_index(ir.entity_count());
    for occurrence in scene.occurrences {
        let Some(record) = occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .and_then(|object| scene.records.get(object))
            .filter(|record| {
                matches!(
                    record.node,
                    ProductNode::Occurrence(_) | ProductNode::Array(_)
                )
            })
        else {
            continue;
        };
        // The copies of an array place its meshes; its own occurrence repeats
        // them.
        let Some(prototype) = scene
            .prototype(occurrence)
            .filter(|prototype| *prototype != record.object)
        else {
            continue;
        };
        if !scene.reachable.contains(prototype) {
            continue;
        }
        let Some(transform) = world_transform(
            ctx,
            occurrence,
            &occurrence_index,
            parents,
            &mut world,
            &mut HashSet::new(),
        )?
        else {
            unplaced_loss(ctx, losses, occurrence.id.as_str())?;
            continue;
        };
        let first_mesh = output.len();
        let mut sink = Sink {
            output: &mut output,
            losses,
            population: &mut population,
            admitted_entities,
            path: vec![occurrence.id.as_str().to_owned()],
        };
        if record.linked_subelements().is_empty() {
            scene.expand(prototype, transform, &mut Vec::new(), &mut sink)?;
        } else if scene.reachable.contains(prototype) {
            sink.loss(ctx, prototype)?;
        }
        if scene.work.exhausted() {
            sink.output.truncate(first_mesh);
            let message = format!("mesh occurrence {} and subsequent uses are withheld because placement expansion reached its local work bound", occurrence.id);
            ctx.retain_bytes(
                u64_from_index(message.len()),
                "retain FCStd mesh placement loss",
            )?;
            sink.losses
                .push(FreecadLossCode::MeshPlacementBounded.note(message));
            break;
        }
    }
    ir.model.tessellations = output;
    Ok(())
}

struct Scene<'a, 'ctx> {
    ctx: &'a DecodeContext<'ctx>,
    meshes: HashMap<&'a str, Vec<&'a Tessellation>>,
    records: HashMap<&'a str, &'a ProductNodeRecord>,
    occurrences: &'a [Occurrence],
    definitions: HashMap<&'a str, &'a str>,
    own_occurrences: HashMap<&'a str, &'a Occurrence>,
    children: HashMap<&'a str, Vec<&'a Occurrence>>,
    reachable: HashSet<&'a str>,
    work: WorkBudget,
}

struct Sink<'a> {
    output: &'a mut Vec<Tessellation>,
    losses: &'a mut Vec<LossNote>,
    population: &'a mut u64,
    admitted_entities: &'a mut u64,
    path: Vec<String>,
}

impl Sink<'_> {
    fn loss(&mut self, ctx: &DecodeContext<'_>, object: &str) -> Result<(), CodecError> {
        let message = format!(
            "mesh use {} through {object} has unsupported prototype or subelement placement",
            self.path.join("/")
        );
        push_loss(ctx, self.losses, message)
    }
}

impl Scene<'_, '_> {
    fn prototype<'a>(&'a self, occurrence: &Occurrence) -> Option<&'a str> {
        self.definitions.get(occurrence.prototype.as_str()).copied()
    }

    fn expand(
        &self,
        object: &str,
        transform: Transform,
        stack: &mut Vec<String>,
        sink: &mut Sink<'_>,
    ) -> Result<(), CodecError> {
        if !self.reachable.contains(object) || !self.work.charge() {
            return Ok(());
        }
        let _depth = self.ctx.enter_nested("expand FCStd mesh placement")?;
        if stack.iter().any(|entry| entry == object) {
            return Err(CodecError::malformed("mesh prototype cycle"));
        }
        if let Some(meshes) = self.meshes.get(object) {
            for mesh in meshes {
                *sink.population = sink
                    .population
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("FCStd mesh population overflows"))?;
                self.ctx.admit_entities(
                    *sink.population,
                    sink.admitted_entities,
                    "admit FCStd placed meshes",
                )?;
                let vertex_bytes = u64_from_index(mesh.vertex_count()).checked_mul(24);
                let triangle_bytes = u64_from_index(mesh.triangle_count()).checked_mul(12);
                let bytes = vertex_bytes
                    .zip(triangle_bytes)
                    .and_then(|(vertices, triangles)| vertices.checked_add(triangles))
                    .ok_or_else(|| CodecError::malformed("FCStd placed mesh extent overflows"))?;
                self.ctx.retain_bytes(bytes, "retain FCStd placed mesh")?;
                sink.output
                    .push(placed_mesh(mesh, transform, Some(&sink.path))?);
            }
        }
        let Some(record) = self.records.get(object) else {
            return Ok(());
        };
        if !matches!(
            record.node,
            ProductNode::Part(_) | ProductNode::LinkGroup { .. } | ProductNode::Array(_)
        ) {
            sink.loss(self.ctx, object)?;
            return Ok(());
        }
        stack.push(object.to_owned());
        let children = self
            .own_occurrences
            .get(object)
            .and_then(|parent| self.children.get(parent.id.as_str()))
            .map_or(&[][..], Vec::as_slice);
        for child in children {
            let Some(prototype) = self.prototype(child) else {
                continue;
            };
            sink.path.push(child.id.as_str().to_owned());
            let subelements = child
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                .and_then(|object| self.records.get(object))
                .is_some_and(|record| !record.linked_subelements().is_empty());
            if subelements {
                if !self.work.charge() {
                    sink.path.pop();
                    break;
                }
                if self.reachable.contains(prototype) {
                    sink.loss(self.ctx, prototype)?;
                }
                sink.path.pop();
                continue;
            }
            let Some(child_transform) = child.transform else {
                unplaced_loss(self.ctx, sink.losses, &sink.path.join("/"))?;
                sink.path.pop();
                continue;
            };
            self.expand(
                prototype,
                transform
                    .compose(child_transform)
                    .map_err(CodecError::malformed)?,
                stack,
                sink,
            )?;
            sink.path.pop();
            if self.work.exhausted() {
                break;
            }
        }
        stack.pop();
        Ok(())
    }
}

/// Reports that the mesh or mesh use `subject` has no model-space placement
/// because a placement on its path is stored in a form the decoder cannot read.
fn unplaced_loss(
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<LossNote>,
    subject: &str,
) -> Result<(), CodecError> {
    let message = format!(
        "mesh {subject} has an unreadable placement on its path; its use is withheld, \
         and an own mesh is stated at its own Placement, or at its stored coordinates \
         where that Placement is unreadable"
    );
    push_loss(ctx, losses, message)
}

fn push_loss(
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<LossNote>,
    message: String,
) -> Result<(), CodecError> {
    ctx.retain_bytes(
        u64_from_index(message.len()),
        "retain FCStd mesh placement loss",
    )?;
    losses.push(FreecadLossCode::MeshPlacementNotTransferred.note(message));
    Ok(())
}

/// The model-space transform of `occurrence`: `None` where an occurrence on
/// its path states no transform.
fn world_transform(
    ctx: &DecodeContext<'_>,
    occurrence: &Occurrence,
    index: &HashMap<&str, &Occurrence>,
    parents: &HashMap<OccurrenceId, OccurrenceId>,
    cache: &mut HashMap<String, Option<Transform>>,
    active: &mut HashSet<String>,
) -> Result<Option<Transform>, CodecError> {
    let _depth = ctx.enter_nested("compose FCStd mesh placement")?;
    if let Some(transform) = cache.get(occurrence.id.as_str()) {
        return Ok(*transform);
    }
    if !active.insert(occurrence.id.as_str().to_owned()) {
        return Err(CodecError::malformed("mesh occurrence parent cycle"));
    }
    let parent = match parents.get(&occurrence.id) {
        None => Some(Transform::identity()),
        Some(parent) => world_transform(
            ctx,
            index
                .get(parent.as_str())
                .ok_or_else(|| CodecError::malformed("mesh occurrence parent is absent"))?,
            index,
            parents,
            cache,
            active,
        )?,
    };
    let transform = match parent.zip(occurrence.transform) {
        Some((parent, own)) => Some(parent.compose(own).map_err(CodecError::malformed)?),
        None => None,
    };
    active.remove(occurrence.id.as_str());
    cache.insert(occurrence.id.as_str().to_owned(), transform);
    Ok(transform)
}

fn placed_mesh(
    mesh: &Tessellation,
    transform: Transform,
    path: Option<&[String]>,
) -> Result<Tessellation, CodecError> {
    let mut output = mesh
        .clone()
        .placed(transform)
        .map_err(CodecError::malformed)?;
    if let Some(path) = path {
        output.id = TessellationId::mint(crate::native::model_id(
            "tessellation",
            mesh.id.as_str(),
            path.join("/"),
        ))
        .map_err(CodecError::malformed)?;
        if let Some(source) = &mut output.source_object {
            source.instance_path = path.to_vec();
        }
    }
    Ok(output)
}
