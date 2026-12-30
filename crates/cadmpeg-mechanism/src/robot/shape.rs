// SPDX-License-Identifier: Apache-2.0
//! The geometry of links as meshes and primitives.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::convert::f32_from_f64;
use cadmpeg_core::decode::index_from_u32;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId, TessellationId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{array, Point3, Vector3};
use cadmpeg_ir::physics::{Collider, ColliderShape, PhysicalMaterial};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    FiniteVector3, NonNegativeReal, OrthonormalFrame3, PositiveReal, UnitVector3,
};
use cadmpeg_ir::tessellation::{Meshed, Tessellation};
use cadmpeg_ir::topology::{Body, Color};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_tessellate::Tessellator;

use super::{Names, Pose, Upright, METRE, ROTATION_TOLERANCE};
use crate::loss::MechanismLossCode;
use crate::parts::{Assembly, Chain, Part};

/// The greatest thickness of a flat mesh per length.
const FLAT: f64 = 1e-6;

/// The largest deviation of the scale of a mesh from one.
const UNSCALED: f64 = 1e-9;

/// A mesh of triangles in metres.
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    /// A name of ASCII letters, digits, and underscores that no other mesh has.
    pub name: String,
    /// The vertices, each at a place of its own.
    pub vertices: Vec<[f32; 3]>,
    /// The vertices of each triangle, counterclockwise from outside.
    pub triangles: Vec<[u32; 3]>,
}

/// A piece of the geometry of a link.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    /// What it is.
    pub form: Form,
    /// Its place in the link.
    pub place: Pose,
    /// Its red, green, and blue in the encoding of sRGB and its opacity, where
    /// the source states them.
    pub color: Option<[f64; 4]>,
    /// Whether it is seen. A shape that is not only collides.
    pub shown: bool,
    /// How it collides. `None` for a shape that is only seen.
    pub contact: Option<Contact>,
}

/// The form of a shape about its place, in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Form {
    /// The mesh at an index. It collides as its convex hull.
    Mesh(usize),
    /// A ball of this radius.
    Ball(f64),
    /// A box of these sizes.
    Cuboid([f64; 3]),
    /// A cylinder along z with a half ball on each end.
    Capsule {
        /// The radius.
        radius: f64,
        /// The length of the cylinder.
        length: f64,
    },
}

/// What touches a shape.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Contact {
    /// The friction, where the source states one.
    pub friction: Option<f64>,
}

/// What a mesh is made from.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    Body(BodyId),
    Mesh(TessellationId),
}

/// The corners of triangles, in millimetres.
type Triangles = Vec<[Point3; 3]>;

pub(super) struct Shapes<'ir> {
    assembly: &'ir Assembly,
    display: DisplayIndex<'ir>,
    triangles: BTreeMap<Source, Triangles>,
    /// The meshes of a definition that show what no body of it does.
    loose: BTreeMap<&'ir ProductDefinitionId, Vec<&'ir Tessellation>>,
    colliders: BTreeMap<&'ir str, Vec<&'ir Collider>>,
    frictions: BTreeMap<&'ir str, f64>,
    bodies: BTreeMap<&'ir BodyId, &'ir Body>,
    names: Names,
    at: BTreeMap<Source, usize>,
    pub(super) meshes: Vec<Mesh>,
    /// The bodies that collide as their convex hulls, against their collider.
    pub(super) hulls: BTreeSet<&'ir str>,
    /// The bodies with a collider that enclose no volume.
    pub(super) flat: BTreeSet<&'ir str>,
    /// The primitive colliders that a placement stretches to another shape.
    pub(super) stretched: BTreeSet<&'ir str>,
    /// The bodies without a surface.
    pub(super) bare: BTreeSet<&'ir str>,
    /// The bodies with a face that has another color.
    pub(super) colored: BTreeSet<&'ir str>,
}

/// Whether a collider of `material` loses more than its friction states.
pub(super) fn loses_response(material: &PhysicalMaterial) -> bool {
    let bounces = material.restitution.is_some_and(|share| share.get() > 0.0);
    let frictions = [material.static_friction, material.dynamic_friction];
    bounces || matches!(frictions, [Some(still), Some(moving)] if still != moving)
}

impl<'ir> Shapes<'ir> {
    pub(super) fn new(ir: &'ir CadIr, assembly: &'ir Assembly, losses: &mut Vec<LossNote>) -> Self {
        let mut loose: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut shown: BTreeMap<&BodyId, Vec<&Tessellation>> = BTreeMap::new();
        for mesh in ir
            .model
            .tessellations
            .iter()
            .filter(|mesh| mesh.state.is_none())
        {
            match &mesh.of {
                Meshed::Body { body, .. } => shown.entry(body).or_default().push(mesh),
                Meshed::Definition { definition, .. } => {
                    loose.entry(definition).or_default().push(mesh);
                }
                Meshed::Display { definition } if assembly.meshed.contains(definition) => {
                    loose.entry(definition).or_default().push(mesh);
                }
                _ => {}
            }
        }
        let placed = assembly.parts.iter().flat_map(|part| &part.bodies);
        let bodies: BTreeSet<&BodyId> = placed.map(|placed| &placed.body).collect();
        let mut triangles = BTreeMap::new();
        let index = ModelIndex::new_model_only(ir);
        let mut tessellator = Tessellator::new(ir, cadmpeg_tessellate::Options::default());
        let mut unmeshed = BTreeSet::new();
        let display = DisplayIndex::of(ir);
        let mut bare = BTreeSet::new();
        let mut colored = BTreeSet::new();
        for body in bodies {
            let faces = index.child_lists().stated_body_faces(body);
            let faces: Vec<_> = faces.map(|face| &face.id).collect();
            tessellator.set_options(cadmpeg_tessellate::display_options(&index, body));
            let mut whole = Triangles::default();
            for (face, mesh) in faces.iter().zip(tessellator.faces(&faces)) {
                match mesh {
                    Ok(mesh) => {
                        let corners = mesh.triangles.iter();
                        whole.extend(corners.map(|corners| corners.map(|at| mesh.positions[at])));
                    }
                    Err(_) => {
                        unmeshed.insert(face.as_str());
                    }
                }
            }
            if whole.is_empty() {
                whole = shown
                    .get(body)
                    .into_iter()
                    .flatten()
                    .flat_map(|mesh| corners(mesh))
                    .collect();
            }
            if whole.is_empty() && faces.is_empty() {
                bare.insert(body.as_str());
            }
            let color = display.color(body);
            if faces.iter().any(|face| display.color(face) != color) {
                colored.insert(body.as_str());
            }
            triangles.insert(Source::Body(body.clone()), whole);
        }
        for mesh in loose.values().flatten() {
            triangles.insert(Source::Mesh(mesh.id.clone()), corners(mesh));
        }
        if !unmeshed.is_empty() {
            let faces: Vec<_> = unmeshed.into_iter().collect();
            losses.push(MechanismLossCode::FaceUnmeshed.note(format!(
                "{} face(s) have no mesh: {}",
                faces.len(),
                faces.join(", ")
            )));
        }
        let mut colliders: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for collider in &ir.model.colliders {
            colliders
                .entry(crate::name(&collider.target.entity))
                .or_default()
                .push(collider);
        }
        let materials = ir.model.physical_materials.iter();
        let frictions = materials.filter_map(|material| {
            let friction = material.dynamic_friction.or(material.static_friction)?;
            Some((material.id.as_str(), NonNegativeReal::get(friction)))
        });
        let bodies = ir.geometry.bodies.iter().map(|body| (&body.id, body));
        Self {
            assembly,
            display,
            triangles,
            loose,
            colliders,
            frictions: frictions.collect(),
            bodies: bodies.collect(),
            names: Names::default(),
            at: BTreeMap::new(),
            meshes: Vec::new(),
            hulls: BTreeSet::new(),
            flat: BTreeSet::new(),
            stretched: BTreeSet::new(),
            bare,
            colored,
        }
    }

    /// The shapes of `part` in the coordinates that `frame` places in the
    /// document.
    pub(super) fn of(&mut self, part: &Part, frame: Transform) -> Vec<Shape> {
        let Ok(inward) = frame.try_inverse_affine() else {
            return Vec::new();
        };
        let mut shapes = Vec::new();
        for placed in &part.bodies {
            let Ok(place) = inward.compose(placed.placement) else {
                continue;
            };
            let own = self.colliders.get(placed.body.as_str());
            let own: Vec<&Collider> = own.into_iter().flatten().copied().collect();
            let around = self.around(&placed.chain);
            let Some(body) = self.bodies.get(&placed.body).copied() else {
                continue;
            };
            let within = place.compose(body.transform.unwrap_or_default());
            let look = Look {
                of: body.id.as_str(),
                name: body.name.as_deref(),
                color: self.display.color(&placed.body).map(rgba),
                shown: self.display.is_shown(&placed.body) && self.shows(&placed.chain),
            };
            let source = Source::Body(placed.body.clone());
            let colliders = own.iter().chain(&around).copied();
            let mesh = within
                .ok()
                .and_then(|place| self.mesh(source, place, &look, colliders));
            shapes.extend(mesh);
            for collider in own {
                shapes.extend(self.primitive(collider, place));
            }
        }
        for chain in &part.components {
            let component = &self.assembly.components[chain];
            let Ok(place) = inward.compose(component.placement) else {
                continue;
            };
            let on = chain.last().map(OccurrenceId::as_str);
            let on = on.into_iter().chain([component.definition.as_str()]);
            let on = on.filter_map(|target| self.colliders.get(target));
            let on: Vec<_> = on.flatten().copied().collect();
            for collider in on {
                shapes.extend(self.primitive(collider, place));
            }
            let around = self.around(chain);
            let loose = self.loose.get(&component.definition).cloned();
            for mesh in loose.into_iter().flatten() {
                let (name, color, shown) = match &mesh.of {
                    Meshed::Definition {
                        name,
                        color,
                        visible,
                        ..
                    } => (name.as_ref(), *color, *visible != Some(false)),
                    _ => (None, None, true),
                };
                let look = Look {
                    of: component.definition.as_str(),
                    name: name.map(NonBlankString::as_str),
                    color: color.map(rgba),
                    shown: shown && self.shows(chain),
                };
                let source = Source::Mesh(mesh.id.clone());
                shapes.extend(self.mesh(source, place, &look, around.iter().copied()));
            }
        }
        shapes.retain(|shape| shape.shown || shape.contact.is_some());
        shapes
    }

    /// Whether no component of `chain` is hidden.
    fn shows(&self, chain: &Chain) -> bool {
        let component = self.assembly.components.get(chain);
        component.is_none_or(|component| component.shown)
            && chain.iter().all(|step| self.display.is_shown(step))
    }

    /// The colliders on the components of `chain` and on their definitions,
    /// the innermost first.
    fn around(&self, chain: &Chain) -> Vec<&'ir Collider> {
        let depths = (0..=chain.len()).rev().map(|depth| &chain[..depth]);
        let targets = depths.flat_map(|above| {
            let component = self.assembly.components.get(above);
            let placed = above.last().map(OccurrenceId::as_str);
            let definition = component.map(|component| component.definition.as_str());
            placed.into_iter().chain(definition)
        });
        targets
            .filter_map(|target| self.colliders.get(target))
            .flatten()
            .copied()
            .collect()
    }

    fn contact(&self, collider: &Collider) -> Contact {
        let material = collider.material.as_ref();
        let friction = material.and_then(|material| self.frictions.get(material.as_str()));
        Contact {
            friction: friction.copied(),
        }
    }

    /// The primitive shape of `collider`, whose target is at `place`.
    fn primitive(&mut self, collider: &'ir Collider, place: Transform) -> Option<Shape> {
        if !collider.enabled || !collider.shape.is_primitive() {
            return None;
        }
        let shape = primitive(&collider.shape, place);
        let Some((form, place)) = shape else {
            self.stretched.insert(collider.id.as_str());
            return None;
        };
        Some(Shape {
            form,
            place,
            color: None,
            shown: false,
            contact: Some(self.contact(collider)),
        })
    }

    /// The shape of the mesh of `source` at `place`, which the first mesh
    /// collider of `colliders` collides. A mesh holds the scale of its place
    /// itself.
    fn mesh(
        &mut self,
        source: Source,
        place: Transform,
        look: &Look<'ir, '_>,
        mut colliders: impl Iterator<Item = &'ir Collider>,
    ) -> Option<Shape> {
        let turned = place.scaled_rigid(ROTATION_TOLERANCE);
        let turned = turned.filter(|(_, scale)| (scale.get() - 1.0).abs() < UNSCALED);
        let (inside, outside) = match turned {
            Some((rigid, _)) => (Transform::identity(), Pose::of(rigid.into())),
            None => (place, Pose::default()),
        };
        let known = turned.and_then(|_| self.at.get(&source).copied());
        let index = if let Some(index) = known {
            index
        } else {
            let mesh = Mesh::of(self.triangles.get(&source)?, inside)?;
            self.meshes.push(Mesh {
                name: self.names.unique(look.name, "mesh"),
                ..mesh
            });
            let index = self.meshes.len() - 1;
            if turned.is_some() {
                self.at.insert(source, index);
            }
            index
        };
        let collider = colliders.find(|collider| !collider.shape.is_primitive());
        let mut collider = collider.filter(|collider| collider.enabled);
        if let Some(stated) = collider {
            if self.meshes[index].is_flat() {
                self.flat.insert(look.of);
                collider = None;
            } else if stated.shape != ColliderShape::ConvexHull {
                self.hulls.insert(look.of);
            }
        }
        Some(Shape {
            form: Form::Mesh(index),
            place: outside,
            color: look.color,
            shown: look.shown,
            contact: collider.map(|collider| self.contact(collider)),
        })
    }
}

/// How a mesh is seen.
struct Look<'ir, 'name> {
    /// The body or the definition of the mesh.
    of: &'ir str,
    name: Option<&'name str>,
    color: Option<[f64; 4]>,
    shown: bool,
}

/// The primitive `shape` of a target at `place`. A primitive is its own mirror
/// image. `None` where `place` stretches it to another shape.
fn primitive(shape: &ColliderShape, place: Transform) -> Option<(Form, Pose)> {
    let at = match shape {
        ColliderShape::Sphere { center, .. } => {
            let origin = Point3::new(0.0, 0.0, 0.0);
            let center = FiniteVector3::new(center.get().vector_from(origin))?;
            Transform::identity().with_translation(center)
        }
        ColliderShape::Cuboid { placement, .. } => *placement,
        ColliderShape::Capsule { start, end, .. } => {
            let (start, end) = (start.get(), end.get());
            let along = end.vector_from(start);
            upright(along, start.translated(along, 0.5))?
        }
        _ => return None,
    };
    let upright = Upright::of(place.compose(at).ok()?);
    let scale = upright.scale?.map(|scale| scale * METRE);
    let one = scale.iter().copied().fold(0.0, f64::max);
    let even = scale
        .iter()
        .all(|scale| one - scale <= ROTATION_TOLERANCE * one);
    let form = match shape {
        ColliderShape::Cuboid { size, .. } => {
            let mut sides = size.map(PositiveReal::get);
            for (side, scale) in sides.iter_mut().zip(scale) {
                *side *= scale;
            }
            Form::Cuboid(sides)
        }
        ColliderShape::Sphere { radius, .. } if even => Form::Ball(radius.get() * one),
        ColliderShape::Capsule { start, end, radius } if even => Form::Capsule {
            radius: radius.get() * one,
            length: end.get().vector_from(start.get()).norm() * one,
        },
        _ => return None,
    };
    Some((form, Pose::of(upright.place)))
}

fn rgba(color: Color) -> [f64; 4] {
    [color.r(), color.g(), color.b(), color.a()]
}

/// A frame at `middle` with z along `along`.
fn upright(along: Vector3, middle: Point3) -> Option<Transform> {
    let axis = UnitVector3::normalized(along)?;
    let frame = OrthonormalFrame3::from_units(axis, axis.derived_reference())?;
    let (x, z) = (*frame.reference().as_raw(), *frame.axis().as_raw());
    let turned = Transform::from_columns([x, z.cross(x), z])?;
    let origin = Point3::new(0.0, 0.0, 0.0);
    Some(turned.with_translation(FiniteVector3::new(middle.vector_from(origin))?))
}

/// The triangles of `mesh`.
fn corners(mesh: &Tessellation) -> Triangles {
    let vertices = mesh.vertices();
    let triangles = mesh.triangles().into_iter();
    triangles
        .map(|corners| corners.map(|corner| vertices[index_from_u32(corner)].get()))
        .collect()
}

impl Mesh {
    /// The mesh of `triangles` where `place` puts them. `None` where no
    /// triangle has an area.
    fn of(corners: &Triangles, place: Transform) -> Option<Self> {
        let mirrored = place
            .orientation()
            .is_some_and(|orientation| orientation < 0.0);
        let mut mesh = Self {
            name: String::new(),
            vertices: Vec::new(),
            triangles: Vec::new(),
        };
        let mut at: HashMap<[u32; 3], u32> = HashMap::new();
        for corners in corners {
            let mut found = [0; 3];
            for (found, corner) in found.iter_mut().zip(corners) {
                let corner = place.apply_point(*corner)?.get();
                // Simulators hold binary32 values. Adding zero gives both zeros
                // one representation.
                let mut vertex = [0.0; 3];
                for (value, coordinate) in vertex.iter_mut().zip([corner.x, corner.y, corner.z]) {
                    *value = f32_from_f64(coordinate * METRE)? + 0.0;
                }
                let next = u32::try_from(mesh.vertices.len()).ok()?;
                *found = *at.entry(vertex.map(f32::to_bits)).or_insert_with(|| {
                    mesh.vertices.push(vertex);
                    next
                });
            }
            if mirrored {
                found.swap(1, 2);
            }
            let [a, b, c] = found;
            if a != b && b != c && c != a {
                mesh.triangles.push(found);
            }
        }
        (!mesh.triangles.is_empty()).then_some(mesh)
    }

    /// Whether the mesh has no thickness, so that it has no convex hull with a
    /// volume.
    fn is_flat(&self) -> bool {
        let points = || self.vertices.iter().map(|vertex| vertex.map(f64::from));
        let Some(origin) = points().next() else {
            return true;
        };
        let from = |point: [f64; 3]| -> [f64; 3] { array::sub(point, origin) };
        let far = |size: &dyn Fn([f64; 3]) -> [f64; 3]| {
            points()
                .map(|point| size(from(point)))
                .max_by(|a, b| array::norm(*a).total_cmp(&array::norm(*b)))
                .unwrap_or_default()
        };
        let along = far(&|point| point);
        let normal = far(&|point| array::cross(along, point));
        let thick = points().map(|point| array::dot(from(point), normal).abs());
        thick.fold(0.0, f64::max) <= FLAT * array::norm(along) * array::norm(normal)
    }
}
