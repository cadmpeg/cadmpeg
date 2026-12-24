// SPDX-License-Identifier: Apache-2.0
//! The face materials of a Body's Tip on the faces of the Body.
//!
//! A Body can store one material while its visible Tip stores one for each
//! face. The Tip's face index applies to the Body only where both stored shapes
//! list the same faces in the same order, so the two shapes are compared.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;

use super::lists::GuiMaterial;
use super::plan::{binding_id, provider_identity_key, tip_material_appearance_id, AppearancePlan};
use super::shape_appearance::material_appearance;
use super::shape_index::{displayed_shape_topology, GuiLookups};
use super::{property_record_provenance, push_gui_appearance_loss, Graph, GuiSources};
use crate::brep::location_identity::{LocationIdentity, LocationIdentityError};
use crate::brep::{Tables, TextShapeKind, TextTShapeGeometry};
use crate::loss::FreecadLossCode;
use crate::native::{parse_bool, GuiPropertyRecord, ObjectRecord, PropertyRecord};

pub(super) struct Request<'a, 's, 'b, 'i> {
    pub(super) graph: &'a Graph,
    pub(super) material_lists: &'a HashMap<String, Vec<GuiMaterial>>,
    pub(super) sources: &'a GuiSources<'s, 'b>,
    pub(super) lookups: &'a GuiLookups<'s, 'i>,
}

/// A view provider with its properties by name.
struct Provider<'g> {
    name: &'g str,
    properties: HashMap<&'g str, &'g GuiPropertyRecord>,
}

impl<'g> Provider<'g> {
    fn value(&self, name: &str, type_name: &str) -> Option<&'g str> {
        self.properties
            .get(name)
            .filter(|property| property.type_name == type_name)?
            .values
            .first()?
            .attributes
            .get("value")
            .map(String::as_str)
    }

    fn visible(&self) -> bool {
        self.value("Visibility", "App::PropertyBool")
            .and_then(parse_bool)
            == Some(true)
    }

    fn materials<'m>(
        &self,
        lists: &'m HashMap<String, Vec<GuiMaterial>>,
    ) -> Option<(&'g GuiPropertyRecord, &'m [GuiMaterial])> {
        let property = self
            .properties
            .get("ShapeAppearance")
            .copied()
            .filter(|property| property.type_name == "App::PropertyMaterialList")?;
        Some((property, lists.get(&property.id)?))
    }
}

/// The names of the shape entries that [`bind`] can read: those of each Body
/// and of its Tip, where the GUI document stores a material list.
pub(crate) fn compared_shape_entries<'p>(
    gui: &[u8],
    objects: &[ObjectRecord],
    properties: &'p [PropertyRecord],
) -> HashSet<&'p str> {
    if !cadmpeg_core::bytes::contains(gui, b"App::PropertyMaterialList") {
        return HashSet::new();
    }
    let application = application_properties(properties);
    objects
        .iter()
        .filter(|object| object.type_name == "PartDesign::Body")
        .filter_map(|body| {
            let body = body.id().as_str();
            let tip = application
                .get(&(body, "Tip"))?
                .links()
                .first()?
                .as_ref()?
                .object()?;
            Some([body, tip])
        })
        .flatten()
        .filter_map(|object| application.get(&(object, "Shape")))
        .flat_map(|shape| shape.side_entries())
        .map(String::as_str)
        .collect()
}

/// Binds the face materials of the visible Tip of each Body that
/// stores one material to the faces of the Body.
pub(super) fn bind(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    plan: &mut AppearancePlan,
    request: &Request<'_, '_, '_, '_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let bodies = request
        .sources
        .objects
        .iter()
        .filter(|object| object.type_name == "PartDesign::Body")
        .collect::<Vec<_>>();
    if bodies.is_empty() || !request.material_lists.values().any(|list| list.len() > 1) {
        return Ok(());
    }
    let providers = providers_by_object(request.graph);
    let application = application_properties(request.sources.properties);
    for body in bodies {
        let body = body.id().as_str();
        let Some(provider) = providers.get(body).filter(|provider| {
            provider
                .materials(request.material_lists)
                .is_some_and(|(_, materials)| materials.len() == 1)
        }) else {
            continue;
        };
        let Some(tip) = application
            .get(&(body, "Tip"))
            .and_then(|property| property.links().first()?.as_ref()?.object())
        else {
            continue;
        };
        let Some(tip_provider) = providers.get(tip).filter(|provider| provider.visible()) else {
            continue;
        };
        let Some((property, materials)) = tip_provider
            .materials(request.material_lists)
            .filter(|(_, materials)| materials.len() > 1)
        else {
            continue;
        };
        let faces = displayed_shape_topology(body, &request.lookups.shapes, "Face")?;
        if faces.is_empty() {
            continue;
        }
        let mode = provider.value("DisplayModeBody", "App::PropertyEnumeration");
        if mode != Some("0") {
            push_gui_appearance_loss(
                losses,
                FreecadLossCode::AppearanceStateNotTransferred,
                format_args!(
                    "FCStd Body {} stores {} as its DisplayModeBody; the {} face materials of its visible Tip {} are not read as those of the Body",
                    provider.name,
                    mode.unwrap_or("no value"),
                    materials.len(),
                    tip_provider.name
                ),
                property_record_provenance(property),
            );
            continue;
        }
        let shapes = (
            application.get(&(body, "Shape")),
            application.get(&(tip, "Shape")),
        );
        let agree = match shapes {
            (Some(body_shape), Some(tip_shape)) if faces.len() == materials.len() => {
                // The Body's root location is its placement, which the Tip's
                // shape does not contain.
                let body_faces =
                    placed_faces(ctx, request.sources, body_shape, RootLocation::Omitted)?;
                let tip_faces =
                    placed_faces(ctx, request.sources, tip_shape, RootLocation::Applied)?;
                body_faces.zip(tip_faces).is_some_and(|(body, tip)| {
                    body.len() == materials.len() && same_faces(&body, &tip)
                })
            }
            _ => false,
        };
        if !agree {
            push_gui_appearance_loss(
                losses,
                FreecadLossCode::AppearanceStateNotTransferred,
                format_args!(
                    "FCStd Body {} has {} faces that do not agree in order with the {} face materials of its visible Tip {}; the list stays native",
                    provider.name,
                    faces.len(),
                    materials.len(),
                    tip_provider.name
                ),
                property_record_provenance(property),
            );
            continue;
        }

        let body_key = provider_identity_key(provider.name);
        let mut binding_index = 0;
        for (index, (material, topology_ids)) in materials.iter().zip(&faces).enumerate() {
            // The Body has its own appearances: its physical material can be
            // another one than that of the Tip.
            let appearance = tip_material_appearance_id(&body_key, index)?;
            plan.appearances.push(material_appearance(
                appearance.clone(),
                tip_provider.name,
                index,
                material,
            )?);
            for topology_id in topology_ids.iter().collect::<BTreeSet<_>>() {
                let Some(position) = request.lookups.topology.faces.position(topology_id) else {
                    continue;
                };
                plan.bindings.push(AppearanceBinding {
                    id: binding_id(format_args!(
                        "fcstd:appearance:binding#tip-material:{body_key}:{binding_index}"
                    ))?,
                    target: AppearanceTarget::Face(ir.geometry.faces[position].id.clone()).into(),
                    appearance: appearance.clone(),
                    precedence: None,
                    source_entity_id: Some(tip.to_owned()),
                    visible: None,
                    channels: BTreeMap::new(),
                    native_ref: None,
                });
                binding_index += 1;
            }
        }
        if binding_index > 0 {
            push_gui_appearance_loss(
                losses,
                FreecadLossCode::AppearanceTipFaceColorsAssumed,
                format_args!(
                    "FCStd Body {} stores one material and its visible Tip {} stores {}, one for each face; the faces of the two shapes agree in order, and the Body is taken to show the materials of the Tip",
                    provider.name,
                    tip_provider.name,
                    materials.len()
                ),
                property_record_provenance(property),
            );
        }
    }
    Ok(())
}

fn providers_by_object(graph: &Graph) -> HashMap<&str, Provider<'_>> {
    let mut properties = HashMap::<&str, HashMap<&str, &GuiPropertyRecord>>::new();
    for property in &graph.properties {
        properties
            .entry(property.owner.as_str())
            .or_default()
            .entry(property.name.as_str())
            .or_insert(property);
    }
    graph
        .providers
        .iter()
        .filter_map(|provider| {
            Some((
                provider.object.as_ref()?.as_str(),
                Provider {
                    name: provider.name.as_str(),
                    properties: properties.remove(provider.id.as_str())?,
                },
            ))
        })
        .collect()
}

fn application_properties(properties: &[PropertyRecord]) -> HashMap<(&str, &str), &PropertyRecord> {
    let mut named = HashMap::new();
    for property in properties
        .iter()
        .filter(|property| matches!(property.name.as_str(), "Tip" | "Shape"))
    {
        named
            .entry((property.owner.as_str(), property.name.as_str()))
            .or_insert(property);
    }
    named
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RootLocation {
    Applied,
    Omitted,
}

/// A vertex position with its stored tolerance.
struct Corner {
    point: Point3,
    tolerance: f64,
}

/// The corners of each placed face of a stored shape, in face-index order.
/// `None` is a shape without a readable text topology.
fn placed_faces(
    ctx: &DecodeContext<'_>,
    sources: &GuiSources<'_, '_>,
    property: &PropertyRecord,
    root: RootLocation,
) -> Result<Option<Vec<Vec<Corner>>>, CodecError> {
    let read = || -> Result<Option<Vec<Vec<Corner>>>, LocationIdentityError> {
        let Some(name) = crate::brep::direct_shape_entry(ctx, property)? else {
            return Ok(None);
        };
        let Some(bytes) = sources
            .entries
            .get(&name)
            .map(|view| view.window())
            .or_else(|| sources.shapes.get(&name).map(Vec::as_slice))
        else {
            return Ok(None);
        };
        let payload = crate::brep::parse_shape_payload(&name, bytes)?;
        let Some(tables) = Tables::from_shape(&payload) else {
            return Ok(None);
        };
        face_corners(ctx, tables, root)
    };
    match read() {
        Ok(faces) => Ok(faces),
        Err(LocationIdentityError::Bounded) => Ok(None),
        Err(LocationIdentityError::Decode(error))
            if crate::brep::pipeline::costs_one_shape(&error) =>
        {
            Ok(None)
        }
        Err(LocationIdentityError::Decode(error)) => Err(error),
    }
}

/// Walks the placed shapes in the order that gives a face its index: a shape
/// before its children, and each shape once at each location.
fn face_corners(
    ctx: &DecodeContext<'_>,
    tables: Tables<'_>,
    root: RootLocation,
) -> Result<Option<Vec<Vec<Corner>>>, LocationIdentityError> {
    let locations = tables.location_identities(ctx)?;
    let mut visited = HashSet::new();
    let mut faces = Vec::<Vec<Corner>>::new();
    // The depth of the face whose children the walk is in.
    let mut open_face = None;
    let mut stack = vec![(tables.roots.iter(), Rc::new(LocationIdentity::identity()))];
    while let Some((uses, parent)) = stack.last_mut() {
        let Some(child) = uses.next() else {
            stack.pop();
            if open_face == Some(stack.len()) {
                open_face = None;
            }
            continue;
        };
        let parent = Rc::clone(parent);
        let local = locations
            .get(usize::from(child.location))
            .ok_or_else(|| CodecError::malformed("missing display location"))?;
        let at_root = stack.len() == 1;
        let placement = if local.term_count() == 0 || (at_root && root == RootLocation::Omitted) {
            parent
        } else {
            Rc::new(parent.compose(ctx, local)?)
        };
        // A vertex or an edge belongs to each face that uses it.
        let face = open_face.map(|_| faces.len());
        if !visited.insert((face, child.shape, Rc::clone(&placement))) {
            continue;
        }
        ctx.charge_entities(1, "compare FreeCAD display faces")?;
        let shape = tables.tshapes.resolve(child.shape)?;
        match &shape.geometry {
            TextTShapeGeometry::Vertex {
                point, tolerance, ..
            } => {
                let Some(face) = open_face.and_then(|_| faces.last_mut()) else {
                    continue;
                };
                let transform = placement.transform(tables.locations)?;
                let Some(point) = transform.apply_point(point.get()) else {
                    return Ok(None);
                };
                face.push(Corner {
                    point: point.get(),
                    tolerance: tolerance.get(),
                });
                continue;
            }
            _ if shape.kind() == TextShapeKind::Face && open_face.is_none() => {
                faces.push(Vec::new());
                open_face = Some(stack.len());
            }
            _ => {}
        }
        stack.push((shape.children.iter(), placement));
    }
    Ok(Some(faces))
}

/// Whether two shapes list the same faces in the same order: each pair has the
/// same corners in the same order, within the stored vertex tolerances.
fn same_faces(left: &[Vec<Corner>], right: &[Vec<Corner>]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| {
            !left.is_empty()
                && left.len() == right.len()
                && left.iter().zip(right).all(|(left, right)| {
                    left.point.distance(right.point) <= left.tolerance + right.tolerance
                })
        })
}
