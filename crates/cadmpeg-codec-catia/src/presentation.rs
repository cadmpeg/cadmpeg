// SPDX-License-Identifier: Apache-2.0
//! The `CATPrtCont` record that each transferred body is, and the name, the
//! visibility and the material that the record gives to the body (`catia.md`
//! §3.6, §7.3.2 and §7.4).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{MassPropertiesId, PhysicalMaterialId, ProductDefinitionId};
use cadmpeg_ir::physics::{MassProperties, PhysicalMaterial, PhysicsTarget};
use cadmpeg_ir::topology::{Body, BodyKind};
use cadmpeg_ir::{AnnotationBuilder, CadIr};

use crate::appearance::bind_material;
use crate::container::scene_tree::{SceneNode, SceneTree};
use crate::decode::ModelingGraphScope;
use crate::design_v11::current::body_of_one_solid;
use crate::native::display::{display_name, BlockDisplay};
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::feature_tree::{part_root, CatiaFeatureContainer};
use crate::native::material::{
    stored_name, Described, StoredDensity, StoredName, StoredRendering, MATERIAL_FIELD,
};
use crate::native::{CatiaCatalog, CatiaNative};

/// The records of the part's object graph.
pub(crate) struct Part<'n> {
    catalog: Option<&'n CatiaCatalog>,
    entities: BTreeMap<u32, &'n CatiaEntityRecord>,
    containers: BTreeMap<u32, &'n CatiaFeatureContainer>,
    /// The container that lists each member.
    parents: BTreeMap<u32, u32>,
    root: Option<u32>,
    display: Option<&'n BlockDisplay<'n>>,
}

impl<'n> Part<'n> {
    /// The part of the modeling scope. `None` where the scope selects no
    /// graph.
    pub(crate) fn read(
        native: &'n CatiaNative,
        displays: &'n [BlockDisplay<'n>],
        scope: &ModelingGraphScope,
    ) -> Option<Self> {
        let root = part_root(
            native
                .feature_containers
                .iter()
                .filter(|container| scope.contains(&container.object_graph)),
        );
        let graph = match (scope, root) {
            (ModelingGraphScope::Scoped(graph), _) => graph.as_str(),
            (_, Some(root)) => root.object_graph.as_str(),
            (_, None) => return None,
        };
        let catalog = native
            .object_graphs
            .iter()
            .find(|candidate| candidate.id == graph)
            .and_then(|graph| graph.catalog.as_ref());
        let containers = native
            .feature_containers
            .iter()
            .filter(|container| container.object_graph == graph)
            .map(|container| (container.entity_id, container))
            .collect::<BTreeMap<_, _>>();
        let mut parents = BTreeMap::new();
        for (entity, container) in &containers {
            for member in container.members().unwrap_or_default() {
                parents.entry(member.entity_id).or_insert(*entity);
            }
        }
        Some(Self {
            catalog: native
                .catalogs
                .iter()
                .find(|candidate| Some(&candidate.id) == catalog),
            entities: native
                .entity_records
                .iter()
                .filter(|entity| entity.object_graph == graph)
                .map(|entity| (entity.entity_id, entity))
                .collect(),
            containers,
            parents,
            root: root.map(|root| root.entity_id),
            display: displays
                .iter()
                .find(|display| display.graph.is_some_and(|owner| owner.id == graph)),
        })
    }

    /// The display properties of the part's records.
    pub(crate) fn display(&self) -> Option<&'n BlockDisplay<'n>> {
        self.display
    }

    fn is_set(&self, entity: u32) -> bool {
        self.containers
            .get(&entity)
            .is_some_and(|container| container.is_body_or_set())
    }

    fn name(&self, entity: u32) -> Option<&'n str> {
        display_name(self.entities.get(&entity)?, self.catalog?)
    }

    /// `entity` and the containers that enclose it below the part root,
    /// innermost first.
    fn enclosing(&self, entity: u32) -> Vec<u32> {
        let mut records = Vec::new();
        let mut entered = BTreeSet::new();
        let mut at = Some(entity);
        while let Some(record) = at {
            if Some(record) == self.root || !entered.insert(record) {
                break;
            }
            records.push(record);
            at = self.parents.get(&record).copied();
        }
        records
    }

    /// Whether `entity` or a container that encloses it is hidden. `None`
    /// where the display properties of the graph are unread.
    fn hidden(&self, entity: u32) -> Option<bool> {
        let display = self.display.filter(|display| display.names_entities())?;
        Some(self.enclosing(entity).into_iter().any(|record| {
            display
                .record(record)
                .is_some_and(|properties| properties.shown == Some(false))
        }))
    }
}

/// Where one transferred body stands in the scene tree and in the part.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    /// The scene nodes above the body's face rows, root first. Empty where
    /// the body has no face rows or the tree is unread.
    pub(crate) chain: Vec<SceneNode>,
    /// The body, the set or the feature that the scene tree gives for the
    /// body.
    pub(crate) owner: Option<u32>,
    /// The body or the set that the transferred body is.
    set: Option<u32>,
}

/// The place of each transferred body, in body order.
///
/// `face_starts` holds the start of the face rows of each standard
/// population in `MainDataStream`. A solid or a sheet outside the populations
/// is in the one body or set that the scene tree displays. The one solid of a
/// part that has no owner is the body that the design gives it to, where the
/// scene tree displays no other body or set.
pub(crate) fn places(
    ir: &CadIr,
    tree: Option<&SceneTree>,
    part: Option<&Part<'_>>,
    face_starts: &[usize],
) -> Vec<Place> {
    let Some(part) = part else {
        return ir
            .geometry
            .bodies
            .iter()
            .map(|_| Place::default())
            .collect();
    };
    let features = ir
        .design
        .features
        .iter()
        .filter_map(|feature| feature.id.as_str().rsplit_once('-')?.1.parse().ok())
        .collect::<BTreeSet<u32>>();
    let displayed = tree.map_or_else(BTreeSet::new, |tree| {
        tree.chains()
            .filter_map(|chain| set_of_chain(part, &chain))
            .collect()
    });
    let only_displayed = match displayed.first() {
        Some(set) if displayed.len() == 1 => Some(*set),
        _ => None,
    };
    let hybrid = only_displayed.filter(|set| {
        part.containers
            .get(set)
            .is_some_and(|container| container.class.name == "HybridBody")
    });
    let solids = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Solid)
        .count();
    let body_of_solid = part
        .root
        .filter(|_| solids == 1)
        .and_then(|root| body_of_one_solid(ir, &part.containers, part.containers.get(&root)?))
        .filter(|body| displayed.iter().all(|set| set == body));
    ir.geometry
        .bodies
        .iter()
        .map(|body| {
            let chain = standard_population_index(body.id.as_str())
                .and_then(|population| tree?.chain_at(*face_starts.get(population)?))
                .unwrap_or_default();
            let outside = is_outside_populations(body);
            let set = set_of_chain(part, &chain);
            let owner = set.or_else(|| hybrid.filter(|_| outside)).or_else(|| {
                chain.iter().map(|node| node.entity_id).find(|entity| {
                    Some(*entity) != part.root
                        && (part.containers.contains_key(entity) || features.contains(entity))
                })
            });
            let unowned_solid = body.kind == BodyKind::Solid && owner.is_none();
            Place {
                set: set
                    .or_else(|| only_displayed.filter(|_| outside))
                    .or_else(|| body_of_solid.filter(|_| unowned_solid)),
                owner,
                chain,
            }
        })
        .collect()
}

/// The deepest body or set of a chain.
fn set_of_chain(part: &Part<'_>, chain: &[SceneNode]) -> Option<u32> {
    chain
        .iter()
        .rev()
        .map(|node| node.entity_id)
        .find(|entity| part.is_set(*entity))
}

/// Whether the body is a solid or a sheet that no standard population holds.
fn is_outside_populations(body: &Body) -> bool {
    !body.id.as_str().starts_with("catia:standard:")
        && matches!(body.kind, BodyKind::Solid | BodyKind::Sheet)
}

fn standard_population_index(id: &str) -> Option<usize> {
    let rest = id.strip_prefix("catia:standard:")?;
    if rest == "body#unbound-points" {
        return None;
    }
    if let Some(rest) = rest.strip_prefix("population-") {
        rest.split('/').next()?.parse().ok()
    } else {
        Some(0)
    }
}

/// State the name and the visibility of each transferred body.
pub(crate) fn state_bodies(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    part: &Part<'_>,
    places: &[Place],
) -> Result<(), CodecError> {
    for (body, place) in ir.geometry.bodies.iter_mut().zip(places) {
        if body.name.is_none() {
            if let Some(name) = body_name(part, place) {
                ctx.retain_bytes(u64_from_index(name.len()), "retain CATIA body name")?;
                body.name = Some(name.to_owned());
                annotations.derived(&body.id, "name")?;
            }
        }
        if body.visible != Some(false) {
            if let Some(visible) = body_visible(part, place) {
                body.visible = Some(visible);
                annotations.derived(&body.id, "visible")?;
            }
        }
    }
    Ok(())
}

/// The name of a body: the name of the body or set that it is, or else of an
/// imported solid in that set. A body in no set has the name of the first
/// named record above it.
fn body_name<'n>(part: &Part<'n>, place: &Place) -> Option<&'n str> {
    let mut records = place
        .chain
        .iter()
        .map(|node| node.entity_id)
        .filter(|entity| Some(*entity) != part.root);
    match place.set {
        Some(set) => part.name(set).or_else(|| {
            records
                .filter(|entity| {
                    part.entities.get(entity).is_some_and(|record| {
                        record
                            .compact_class
                            .as_ref()
                            .is_some_and(|class| class.name == "Solid")
                    })
                })
                .find_map(|entity| part.name(entity))
        }),
        None => records.find_map(|entity| part.name(entity)),
    }
}

/// Whether a body is shown: each scene node above it shows its children, or,
/// for a body that has no scene node, no record that holds it is hidden.
fn body_visible(part: &Part<'_>, place: &Place) -> Option<bool> {
    if place.chain.is_empty() {
        part.hidden(place.set?).map(|hidden| !hidden)
    } else {
        Some(place.chain.iter().all(|node| node.shown))
    }
}

/// The color of the surfaces of each body and the record that stores it: the
/// innermost record above the body that stores one.
pub(crate) fn body_colors(part: &Part<'_>, places: &[Place]) -> Vec<Option<(u32, [u8; 4])>> {
    let Some(display) = part.display else {
        return vec![None; places.len()];
    };
    places
        .iter()
        .map(|place| {
            let records = if place.chain.is_empty() {
                place.set.map_or_else(Vec::new, |set| part.enclosing(set))
            } else {
                place
                    .chain
                    .iter()
                    .rev()
                    .map(|node| node.entity_id)
                    .filter(|entity| Some(*entity) != part.root)
                    .collect()
            };
            records
                .into_iter()
                .find_map(|entity| Some((entity, display.record(entity)?.surface_color()?)))
        })
        .collect()
}

/// The materials that the part names, by the target that has each.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Materials<'n> {
    /// The material of the part.
    pub(crate) part: Option<&'n str>,
    /// The material of each body, by body position.
    pub(crate) bodies: BTreeMap<usize, &'n str>,
    /// Stored material names that no target has.
    pub(crate) untransferred: usize,
}

/// Select the target of each stored material name.
pub(crate) fn materials<'n>(part: &Part<'n>, places: &[Place]) -> Materials<'n> {
    let Some(catalog) = part.catalog else {
        return Materials::default();
    };
    let names = part
        .entities
        .iter()
        .filter_map(|(entity, record)| Some((*entity, stored_name(record, catalog)?)))
        .collect::<BTreeMap<_, _>>();
    let assigned = |owner: u32| {
        let record = part.containers.get(&owner)?.entity_field(MATERIAL_FIELD)?;
        match names.get(&record)? {
            StoredName::Text(name) => Some((record, *name)),
            StoredName::Unread => None,
        }
    };
    let mut transferred = BTreeSet::new();
    let mut materials = Materials::default();
    if let Some((record, name)) = part.root.and_then(assigned) {
        transferred.insert(record);
        materials.part = Some(name);
    }
    for (index, place) in places.iter().enumerate() {
        let own = place
            .set
            .and_then(|set| part.enclosing(set).into_iter().find_map(assigned));
        if let Some((record, name)) = own {
            transferred.insert(record);
            materials.bodies.insert(index, name);
        }
    }
    materials.untransferred = names.len() - transferred.len();
    materials
}

/// The stated materials that lack a part of their stored description.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Lacking {
    pub(crate) density: usize,
    pub(crate) rendering: usize,
    /// Materials whose rendering stores a value without a reading beside the
    /// values that transfer.
    pub(crate) values: usize,
    /// Materials whose rendering names a texture image.
    pub(crate) texture: usize,
}

/// State each named material, its rendering, and the bodies or the definition
/// that have it.
///
/// `described` holds the description of each material that the file describes.
pub(crate) fn state_materials(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    definition: ProductDefinitionId,
    materials: &Materials<'_>,
    described: &BTreeMap<&str, Described>,
) -> Result<Lacking, CodecError> {
    let mut stated = BTreeMap::<&str, PhysicalMaterialId>::new();
    let mut lacking = Lacking::default();
    let targets = materials
        .part
        .map(|name| {
            (
                "definition".to_owned(),
                PhysicsTarget::Definition { definition },
                name,
            )
        })
        .into_iter()
        .chain(materials.bodies.iter().map(|(index, name)| {
            let body = ir.geometry.bodies[*index].id.clone();
            (format!("body-{index}"), PhysicsTarget::Body { body }, *name)
        }))
        .collect::<Vec<_>>();
    for (key, target, name) in targets {
        ctx.charge_entities(1, "admit CATIA material target")?;
        let material = if let Some(id) = stated.get(name) {
            id.clone()
        } else {
            ctx.charge_entities(1, "admit CATIA material")?;
            let index = stated.len();
            let id = format!("catia:physics:material#{index}");
            let id = PhysicalMaterialId::mint(id).map_err(CodecError::malformed)?;
            let description = described.get(name);
            let density = match description.map(|description| description.density) {
                Some(StoredDensity::Stated(density)) => Some(density),
                Some(StoredDensity::Unread) => {
                    lacking.density += 1;
                    None
                }
                Some(StoredDensity::Absent) | None => None,
            };
            let physical = PhysicalMaterial {
                id: id.clone(),
                name: Some(name.to_owned()),
                density,
                static_friction: None,
                dynamic_friction: None,
                restitution: None,
            };
            match description.map(|description| &description.rendering) {
                Some(StoredRendering::Stated(rendering)) => {
                    bind_material(ctx, ir, index, &physical, rendering)?;
                    lacking.values += usize::from(rendering.unread);
                    lacking.texture += usize::from(rendering.textured);
                }
                Some(StoredRendering::Unread) => lacking.rendering += 1,
                Some(StoredRendering::Absent) | None => {}
            }
            ir.model.physical_materials.push(physical);
            stated.insert(name, id.clone());
            id
        };
        let id = format!("catia:physics:mass-properties#{key}");
        ir.model.mass_properties.push(MassProperties {
            id: MassPropertiesId::mint(id).map_err(CodecError::malformed)?,
            target: target.into(),
            mass: None,
            density: None,
            center_of_mass: None,
            inertia: None,
            material: Some(material),
        });
    }
    Ok(lacking)
}

#[cfg(test)]
mod tests;
