// SPDX-License-Identifier: Apache-2.0
//! The v11 design layer of a `FreeCAD` document.
//!
//! The document is one scope at its root definition. Each `PartDesign::Body`
//! is an ordered `Body` container, a root of the scope, whose `Tip` is its
//! rollback, and each of its members is one feature, except the stages a
//! `MultiTransform` lists, which are its layout (§6.5). Each design object
//! outside every Body is one feature, a member of the scope's root unordered
//! `Group` (§5.2), whose own result is its current state (§5.3), and each
//! `App::Link` is a `Place` feature in that `Group` (§6.7). Each
//! `Spreadsheet::Sheet` is a `Spreadsheet` feature whose cells are its
//! parameters (§5.12). A document with
//! no design object, no link, and no parameter has no scope (§5.1).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{kinds, Construction, FrameValue, PostStep};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{
    Feature, FeatureDefinition, FeatureOperation, FuzzyTolerance, OperationFamily, StoredOrigin,
};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::assembly::{Place, PlaceSet, PlacementBase};
use cadmpeg_ir::design::ops::body::ScaleFactors;
use cadmpeg_ir::design::projection::restated::{
    restate_features, restate_tree_nodes, NodeStatement, Restater,
};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::spreadsheet::Spreadsheet;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::features::operation_settings::FuzzyTolerance as LegacyFuzzyTolerance;
use cadmpeg_ir::features::tree::FeatureTreeNodeRole;
use cadmpeg_ir::features::{
    Feature as LegacyFeature, FeatureDefinition as LegacyDefinition, FeatureId,
    FeatureOperation as LegacyOperation, UnresolvedFamily,
};
use cadmpeg_ir::ids::{BodyId, Identity, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::NonZeroReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::UnitVector3;

use crate::loss::FreecadLossCode;
use crate::native::frame::FiniteFrame;
use crate::native::joint::JointRecord;
use crate::native::{ObjectRecord, ProductNode, ProductNodeRecord, PropertyRecord};
use crate::product::{ProductNodes, UnresolvedLink};

mod joints;
mod native_values;
mod operations;
mod parameters;
pub(crate) mod sketches;
pub(crate) mod states;

/// The link records of a document, its joint records, and the decoded
/// topology the joints' element names select.
pub(crate) struct Assembly<'a> {
    pub(crate) nodes: &'a ProductNodes,
    pub(crate) joints: &'a [JointRecord],
    pub(crate) topology: &'a [crate::topology_transfer::TopologyOccurrence],
}

pub(crate) struct Document<'a> {
    pub(crate) graph: &'a crate::persistence::Graph,
    pub(crate) entries: &'a [crate::native::EntryRecord],
    /// Parameters and sheets read from the document's properties, before
    /// dependency ordering of the parameter arena.
    pub(crate) read: &'a crate::design::FileParameters,
    /// Pads, pockets, and part extrusions read from their properties.
    pub(crate) extrudes: &'a BTreeMap<FeatureId, crate::design::extrude::ReadExtrude>,
    /// Revolutions and grooves read from their properties.
    pub(crate) revolves: &'a BTreeMap<FeatureId, crate::design::revolve::ReadRevolve>,
    /// Lofts read from their properties.
    pub(crate) lofts: &'a BTreeMap<FeatureId, crate::design::loft::ReadLoft>,
    /// Pipes and sweeps read from their properties.
    pub(crate) pipes: &'a BTreeMap<FeatureId, crate::design::pipe::ReadPipe>,
}

/// Project the decoded design of `ir` into its v11 design layer, a scope of
/// the root definition `definition`. A record the projection cannot state in
/// full is stated as far as it is read, with a loss in `losses` (§3.3). The
/// scope's `unproduced` bodies are stated once the root owns its bodies
/// ([`state_unproduced`]). Each Body container restates the Body's model
/// feature, and each design feature the model feature of its id, without
/// the fields it does not hold.
///
/// # Errors
///
/// A resource refusal while the restatements are stated.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    definition: ProductDefinitionId,
    document: &Document<'_>,
    assembly: &Assembly<'_>,
    stored_sketches: &sketches::StoredSketches,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let objects = &document.graph.objects;
    let properties = &document.graph.properties;
    let source = Source::of(objects, properties);
    let history = History::of(&ir.model.features, &source);
    let sheets = sheets(&document.read.sheets, &history);
    let mut features = history
        .features
        .values()
        .map(|legacy| feature(legacy, &source, &sheets))
        .collect::<Vec<_>>();
    let mut grouped = history
        .features
        .keys()
        .filter(|id| !history.contained.contains(**id))
        .map(|id| Member::Feature((*id).clone()))
        .collect::<BTreeSet<_>>();
    let mut places = places(ir, &definition, objects, assembly.nodes, losses);
    places.extend(unresolved_places(objects, &assembly.nodes.unresolved));
    grouped.extend(places.iter().map(|place| Member::Feature(place.id.clone())));
    features.extend(places);
    let joints = joints::project(ir, &definition, assembly, objects, properties, losses);
    grouped.extend(joints.loose);
    features.extend(joints.features);
    let mut containers = Vec::new();
    let mut body_containers = BTreeMap::new();
    let mut body_objects = HashMap::new();
    let mut roots = Vec::new();
    let mut current = Vec::new();
    let mut nodes = Vec::new();
    for body in &history.bodies {
        let id = ContainerId::from(
            Identity::from(body.feature.clone())
                .with_kind(&cadmpeg_ir::identity_component!("container")),
        );
        let members = body
            .members
            .iter()
            .cloned()
            .map(Member::Feature)
            .collect::<Vec<_>>();
        let tip_position = body
            .tip
            .as_ref()
            .and_then(|tip| body.members.iter().position(|member| member == tip));
        let empty_tip = body.native_ref.as_deref().and_then(|object| source.properties.get(&(object, "Tip"))).is_some_and(|property| {
            property.type_name == "App::PropertyLink" && matches!(property.values(), [value] if value.tag == "Link" && value.attributes.get("value").is_some_and(String::is_empty))
        });
        let (rollback, at) = match tip_position {
            Some(index) => (
                Some(
                    members
                        .get(index + 1)
                        .map_or(Rollback::End, |next| Rollback::Before(next.clone())),
                ),
                Position::After(members[index].clone()),
            ),
            None if empty_tip => (
                Some(
                    members
                        .first()
                        .map_or(Rollback::End, |first| Rollback::Before(first.clone())),
                ),
                Position::Start(id.clone()),
            ),
            None => (None, Position::After(Member::Container(id.clone()))),
        };
        current.push(CurrentState {
            at,
            bodies: body.outputs.clone(),
            poses: BTreeMap::default(),
            status: body
                .native_ref
                .as_deref()
                .map_or(EvaluationStatus::Current, |object| source.status(object)),
            native_ref: body.native_ref.clone(),
        });
        nodes.push((
            body.feature.clone(),
            Restater::Record(id.as_str().to_owned()),
            NodeStatement {
                members: body.members.clone(),
                active: body.tip.clone(),
                name: None,
                suppressed: false,
                bodies: body.outputs.clone(),
            },
        ));
        roots.push(id.clone());
        body_containers.insert(body.feature.clone(), id.clone());
        if let Some(object) = body.native_ref.as_deref() {
            body_objects.insert(object, id.clone());
        }
        containers.push(Container::Ordered {
            id,
            kind: OrderedKind::Body,
            members,
            folders: Vec::new(),
            rollback,
            placement: body
                .native_ref
                .as_deref()
                .and_then(|object| source.placement(object)),
        });
    }
    roots.extend(joints.groups.iter().map(|group| group.id().clone()));
    containers.extend(joints.groups);
    if !grouped.is_empty() {
        let id = ContainerId::from(Identity::compose(
            &cadmpeg_ir::identity_namespace!("fcstd", "design", "container"),
            cadmpeg_ir::identity_key!("document:group"),
        ));
        roots.push(id.clone());
        containers.push(Container::Unordered {
            id,
            kind: UnorderedKind::Group,
            members: grouped.clone(),
        });
    }
    containers.sort_by(|a, b| a.id().cmp(b.id()));
    features.sort_by(|a, b| a.id.cmp(&b.id));
    let parameters = parameters::project(
        [&document.read.parameters, &joints.parameters],
        &definition,
        &body_containers,
        &features,
        objects,
        properties,
        losses,
    );
    if features.is_empty() && parameters.is_empty() {
        return Ok(());
    }
    let sketches = sketches::project(
        &sketches::Scope {
            ctx,
            parameters: &document.read.parameters,
            stored: stored_sketches,
            source: &source,
            objects,
            bodies: body_objects,
            grouped: &grouped,
            containers: &containers,
        },
        &mut features,
        losses,
    )?;
    let part_edges = history
        .features
        .values()
        .filter_map(|feature| {
            if !matches!(
                feature.source_tag.as_deref(),
                Some("Part::Fillet" | "Part::Chamfer")
            ) {
                return None;
            }
            let object = feature.native_ref.as_deref()?;
            let property = source.property(object, "Edges")?;
            Some((feature.id.clone(), property))
        })
        .map(|(id, property)| {
            crate::design::part_fillet_edge_values(ctx, &[property], document.entries)
                .map(|values| (id, values))
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let stated_features = features
        .iter()
        .map(|feature| feature.id.clone())
        .collect::<BTreeSet<_>>();
    let operation_context = operations::Context {
        parameters: &parameters,
        sketches: &sketches.sketches,
        source: &source,
        model_features: &ir.model.features,
        stated_features: &stated_features,
        part_edges: &part_edges,
        extrudes: document.extrudes,
        revolves: document.revolves,
        lofts: document.lofts,
        pipes: document.pipes,
    };
    for feature in &mut features {
        let Some(legacy) = history.features.get(&feature.id) else {
            continue;
        };
        let mut unstated = false;
        if let Some(operation) = operations::project(
            legacy,
            history.contained.contains(&feature.id),
            &operation_context,
            losses,
            &mut unstated,
        ) {
            feature.definition.operation = operation;
            if unstated {
                feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            }
        }
    }
    native_values::project(
        &mut features,
        &history.features,
        &sketches.targets,
        &parameters,
        &ir.model.parameters,
        &source,
        losses,
    );
    ir.design.sketches = sketches.sketches;
    ir.design.sketch_entities = sketches.entities;
    ir.design.sketch_constraints = sketches.constraints;
    ir.design.containers = containers;
    ir.design.features = features;
    ir.design.parameters = parameters;
    ir.design.spreadsheets = sheets.into_values().collect();
    // A member of the Group that changes state has its own result, the
    // bodies of its shape (§5.3).
    for member in grouped {
        let Member::Feature(id) = &member else {
            continue;
        };
        let Some(legacy) = history.features.get(id) else {
            continue;
        };
        let bodies = legacy.evaluation.outputs();
        if bodies.is_empty() || ir.is_stateless(id, None).unwrap_or(true) {
            continue;
        }
        current.push(CurrentState {
            at: Position::After(member.clone()),
            bodies: bodies.clone(),
            poses: BTreeMap::default(),
            status: legacy
                .native_ref
                .as_deref()
                .map_or(EvaluationStatus::Current, |object| source.status(object)),
            native_ref: legacy.native_ref.clone(),
        });
    }
    ir.design.scopes.push(DesignScope {
        definition,
        roots,
        active_configuration: None,
        active_arrangements: BTreeSet::default(),
        occurrences: joints.grounded,
        current,
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    restate_tree_nodes(ir, nodes);
    restate_features(ctx, ir)
}

/// List as unproduced each body that a definition the scope spans owns and
/// no current state holds (§5.5): the shape of an object outside every Body,
/// whose producing member the document does not hold, and of a Body that
/// states no container.
pub(crate) fn state_unproduced(ir: &mut CadIr) {
    let Some(scope) = ir.design.scopes.first() else {
        return;
    };
    let spanned = spanned_definitions(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        &scope.definition,
    );
    let current = scope
        .current
        .iter()
        .flat_map(|state| &state.bodies)
        .collect::<BTreeSet<_>>();
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .collect::<BTreeSet<_>>();
    let unproduced = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| spanned.contains(&definition.id))
        .flat_map(|definition| {
            definition.bodies.iter().chain(
                definition
                    .instance_bodies
                    .iter()
                    .flat_map(|instance| &instance.bodies),
            )
        })
        .filter(|body| bodies.contains(body) && !current.contains(body))
        .cloned()
        .collect::<BTreeSet<_>>();
    ir.design.scopes[0].unproduced = unproduced;
}

/// The root definition `root` and the definitions its scope spans (§5.1):
/// each `Embedded` definition that no occurrence places, and each `Embedded`
/// definition an occurrence of a spanned definition places.
fn spanned_definitions<'a>(
    definitions: &'a [ProductDefinition],
    occurrences: &[cadmpeg_ir::products::Occurrence],
    root: &'a ProductDefinitionId,
) -> BTreeSet<&'a ProductDefinitionId> {
    let embedded = |definition: &ProductDefinition| matches!(definition.storage, Storage::Embedded);
    let placed = occurrences
        .iter()
        .map(|occurrence| &occurrence.prototype)
        .collect::<BTreeSet<_>>();
    let prototypes = occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, &occurrence.prototype))
        .collect::<BTreeMap<_, _>>();
    let mut spanned = BTreeSet::from([root]);
    let mut pending = vec![root];
    for definition in definitions {
        if embedded(definition)
            && !placed.contains(&definition.id)
            && spanned.insert(&definition.id)
        {
            pending.push(&definition.id);
        }
    }
    while let Some(id) = pending.pop() {
        let Some(definition) = definitions.iter().find(|definition| &definition.id == id) else {
            continue;
        };
        for occurrence in &definition.occurrences {
            let Some(prototype) = prototypes.get(occurrence).and_then(|prototype| {
                definitions
                    .iter()
                    .find(|definition| &definition.id == *prototype)
            }) else {
                continue;
            };
            if embedded(prototype) && spanned.insert(&prototype.id) {
                pending.push(&prototype.id);
            }
        }
    }
    spanned
}

/// The `Place` or `PlaceSet` feature of each `App::Link` of `nodes` (§6.7):
/// the feature places the occurrences of the link that a definition of the
/// scope of `definition` owns.
fn places(
    ir: &CadIr,
    definition: &ProductDefinitionId,
    objects: &[ObjectRecord],
    nodes: &ProductNodes,
    losses: &mut Vec<LossNote>,
) -> Vec<Feature> {
    let spanned = spanned_definitions(
        &ir.model.product_definitions,
        &ir.model.occurrences,
        definition,
    );
    let owned = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| spanned.contains(&definition.id))
        .flat_map(|definition| &definition.occurrences)
        .collect::<BTreeSet<_>>();
    let mut by_object = HashMap::<&str, Vec<&Occurrence>>::new();
    for occurrence in ir
        .model
        .occurrences
        .iter()
        .filter(|occurrence| owned.contains(&occurrence.id))
    {
        if let Some(object) = occurrence.native_ref.as_deref() {
            by_object.entry(object).or_default().push(occurrence);
        }
    }
    let objects_of = ir
        .model
        .product_definitions
        .iter()
        .filter_map(|definition| Some((&definition.id, definition.native_ref.as_deref()?)))
        .collect::<HashMap<_, _>>();
    let names = objects
        .iter()
        .map(|object| (object.id().as_str(), object.name()))
        .collect::<HashMap<_, _>>();
    let mut features = Vec::new();
    for link in nodes
        .records
        .iter()
        .filter(|link| matches!(link.node, ProductNode::Occurrence(_)))
    {
        let container = crate::native::model_id("occurrence", &link.object, "container");
        // The occurrences of the link in its other containers repeat these.
        let placed = by_object
            .get(link.object.as_str())
            .into_iter()
            .flatten()
            .filter(|occurrence| {
                occurrence.id.as_str() != container
                    && !crate::product::is_listing_copy(occurrence.id.as_str())
            })
            .collect::<Vec<_>>();
        let operation = match placed.as_slice() {
            [] => continue,
            [occurrence] => {
                let own = objects_of.get(&occurrence.prototype).is_some_and(|object| {
                    by_object.get(object).is_some_and(|occurrences| {
                        let own = crate::native::model_id("occurrence", object, "container");
                        occurrences
                            .iter()
                            .any(|occurrence| occurrence.id.as_str() == own)
                    })
                });
                FeatureOperation::Place(Box::new(place(link, occurrence, own, losses)))
            }
            several => FeatureOperation::PlaceSet(Box::new(PlaceSet {
                occurrences: several
                    .iter()
                    .map(|occurrence| occurrence.id.clone())
                    .collect(),
                native_options: BTreeMap::default(),
                source_settings: BTreeMap::default(),
            })),
        };
        let Ok(id) = FeatureId::mint(format!(
            "fcstd:design:feature#{}",
            crate::native::id_key(&link.object)
        )) else {
            continue;
        };
        features.push(Feature {
            unstated: None,
            id,
            name: names
                .get(link.object.as_str())
                .map(|name| (*name).to_owned()),
            suppressed: None,
            definition: FeatureDefinition {
                operation,
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            native_ref: Some(link.object.clone()),
        });
    }
    features
}

/// The feature of each link given up for a member or element list
/// stored in a form the decoder cannot read: a `Place` whose operation is
/// unresolved, at the placement the link stores (§3.3).
fn unresolved_places(objects: &[ObjectRecord], unresolved: &[UnresolvedLink]) -> Vec<Feature> {
    let mut features = Vec::new();
    for link in unresolved {
        let Ok(id) = FeatureId::mint(format!(
            "fcstd:design:feature#{}",
            crate::native::id_key(&link.object)
        )) else {
            continue;
        };
        features.push(Feature {
            unstated: None,
            id,
            name: objects
                .iter()
                .find(|object| object.id() == &link.object)
                .map(|object| object.name().to_owned()),
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::unresolved(OperationFamily::Place),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: link.placement.and_then(fixed).map(Box::new),
            component: None,
            native_ref: Some(link.object.clone()),
        });
    }
    features
}

/// The `Place` of the one occurrence `occurrence` of link `link`. A link
/// that is no array states its `Placement` and its scale (§6.7): under its
/// parent where `LinkTransform` is false, and after the linked object's own
/// occurrence where it is true and the scope holds that occurrence (`own`).
/// Where it is true and the scope holds no such occurrence, the `Place`
/// states neither, with a design loss where the product occurrence
/// already states a transform. The identity is absent under `Parent` with no
/// scale (§2.4).
fn place(
    link: &ProductNodeRecord,
    occurrence: &Occurrence,
    own: bool,
    losses: &mut Vec<LossNote>,
) -> Place {
    let scalar = link.element_count().unwrap_or(0) == 0
        && link.element_objects().is_empty()
        && link.element_transforms().is_empty()
        && link.element_scales().is_empty();
    let base = if link.link_transform() == Some(true) {
        own.then_some(PlacementBase::OwnOccurrence)
    } else {
        Some(PlacementBase::Parent)
    };
    if scalar && base.is_none() && occurrence.transform.is_some() {
        losses.push(
            FreecadLossCode::FeatureLinkPlacementUnresolved.note(format!(
                "link {} composes its Placement after the linked object's own placement, \
             which the scope holds no occurrence of; its Place states no placement, and \
             its Placement and LinkTransform stay in its native record",
                link.object
            )),
        );
    }
    let scale = link.scale().and_then(scale_factors);
    let placement = link
        .local_transform()
        .filter(|frame| {
            scalar
                && base.is_some()
                && (frame.transform() != Transform::identity()
                    || base == Some(PlacementBase::OwnOccurrence)
                    || scale.is_some())
        })
        .and_then(fixed);
    Place {
        occurrence: occurrence.id.clone(),
        scale: placement.as_ref().and(scale),
        base: placement.as_ref().and(base),
        placement,
        constraints: Vec::new(),
        packaged: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    }
}

/// The scale of factors `factors`: `None` at one on every axis or with a
/// factor of zero (§6.7).
fn scale_factors(factors: [f64; 3]) -> Option<ScaleFactors> {
    if factors == [1.0; 3] {
        return None;
    }
    let [x, y, z] = factors.map(NonZeroReal::new);
    let (x, y, z) = (x?, y?, z?);
    Some(if factors[0] == factors[1] && factors[1] == factors[2] {
        ScaleFactors::Uniform(Dimension::Literal(x))
    } else {
        ScaleFactors::PerAxis {
            factors: [x, y, z].map(|factor| Some(Dimension::Literal(factor))),
            frame: None,
        }
    })
}

/// The frame `frame` a source stores as a placement: one fixed step
/// (§5.9).
fn fixed(frame: FiniteFrame) -> Option<Construction<kinds::Frame>> {
    Some(Construction {
        inputs: Vec::new(),
        after: vec![PostStep::Fixed(frame.transform())],
        solution: None,
        mode: None,
        resolved: Some(frame_value(frame)?),
        resolved_in: BTreeMap::new(),
    })
}

/// The origin and axes of frame `frame`.
fn frame_value(frame: FiniteFrame) -> Option<FrameValue> {
    let rows = frame.rows();
    let axis = |column: usize| {
        UnitVector3::new(Vector3::new(
            rows[0][column],
            rows[1][column],
            rows[2][column],
        ))
    };
    Some(FrameValue {
        origin: FinitePoint3::new(Point3::new(rows[0][3], rows[1][3], rows[2][3]))?,
        x_axis: axis(0)?,
        y_axis: axis(1)?,
        z_axis: axis(2)?,
    })
}

/// What the projection reads from the document's object records beside the
/// decoded features.
struct Source<'a> {
    /// The objects `FreeCAD` marks `Touched`, out of date.
    touched: BTreeSet<&'a str>,
    /// The properties each object stores, by object and name.
    properties: HashMap<(&'a str, &'a str), &'a PropertyRecord>,
    /// The objects a `MultiTransform` lists in `Transformations`.
    stages: BTreeSet<&'a str>,
}

impl<'a> Source<'a> {
    fn of(objects: &'a [ObjectRecord], properties: &'a [PropertyRecord]) -> Self {
        let touched = objects
            .iter()
            .filter(|object| object.attributes.get("Touched").map(String::as_str) == Some("1"))
            .map(|object| object.id().as_str())
            .collect();
        let mut stored = HashMap::new();
        for property in properties {
            stored
                .entry((property.owner.as_str(), property.name.as_str()))
                .or_insert(property);
        }
        Self {
            touched,
            properties: stored,
            stages: multi_transform_stages(objects, properties),
        }
    }

    /// Whether the object `legacy` was read from stores property `name`.
    fn stores(&self, legacy: &LegacyFeature, name: &str) -> bool {
        legacy
            .native_ref
            .as_deref()
            .is_some_and(|object| self.properties.contains_key(&(object, name)))
    }

    /// The property `name` that object `object` stores.
    fn property(&self, object: &str, name: &str) -> Option<&'a PropertyRecord> {
        self.properties.get(&(object, name)).copied()
    }

    /// The `Placement` that object `object` stores, as a construction: `None`
    /// where it stores none or the identity, which no binding of it is
    /// stated for (§2.4), and where the product layer reports it unreadable.
    fn placement(&self, object: &str) -> Option<Box<Construction<kinds::Frame>>> {
        let frame =
            crate::placement::placement_matrix_unreported(self.property(object, "Placement")?)?;
        if frame.transform() == Transform::identity() {
            return None;
        }
        fixed(frame).map(Box::new)
    }

    /// The status of a state object `object` stores: `Stale` where `FreeCAD`
    /// marks the object `Touched` (§5.4).
    fn status(&self, object: &str) -> EvaluationStatus {
        if self.touched.contains(object) {
            EvaluationStatus::Stale
        } else {
            EvaluationStatus::Current
        }
    }

    fn is_stage(&self, legacy: &LegacyFeature) -> bool {
        legacy
            .native_ref
            .as_deref()
            .is_some_and(|object| self.stages.contains(object))
    }
}

/// The objects a `PartDesign::MultiTransform` lists in `Transformations`: the
/// stages of its layout, which are no features of their own (§6.5).
fn multi_transform_stages<'a>(
    objects: &'a [ObjectRecord],
    properties: &'a [PropertyRecord],
) -> BTreeSet<&'a str> {
    let transforms = objects
        .iter()
        .filter(|object| object.type_name.ends_with("MultiTransform"))
        .map(|object| object.id().as_str())
        .collect::<BTreeSet<_>>();
    properties
        .iter()
        .filter(|property| {
            property.name == "Transformations" && transforms.contains(property.owner.as_str())
        })
        .flat_map(PropertyRecord::links)
        .filter_map(|link| link.as_ref()?.object())
        .collect()
}

/// The design objects of the document and the `PartDesign::Body` objects among
/// them.
struct History<'a> {
    features: BTreeMap<&'a FeatureId, &'a LegacyFeature>,
    bodies: Vec<BodyHistory<'a>>,
    contained: BTreeSet<FeatureId>,
}

/// A `PartDesign::Body`: its members in `Group` order and its `Tip`.
struct BodyHistory<'a> {
    feature: &'a FeatureId,
    members: Vec<FeatureId>,
    tip: Option<FeatureId>,
    outputs: Vec<BodyId>,
    native_ref: Option<String>,
}

impl<'a> History<'a> {
    fn of(legacy: &'a [LegacyFeature], source: &Source<'_>) -> Self {
        let mut ordered = legacy.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|feature| (feature.ordinal, &feature.id));
        let mut features = BTreeMap::new();
        let mut bodies = Vec::new();
        let mut contained = BTreeSet::new();
        let containers = ordered
            .iter()
            .filter_map(
                |feature| match feature.evaluation.definition().operation() {
                    LegacyOperation::TreeNode {
                        role: FeatureTreeNodeRole::SolidBodies,
                        children,
                    } => Some((*feature, children)),
                    _ => None,
                },
            )
            .collect::<Vec<_>>();
        let container_ids = containers
            .iter()
            .map(|(feature, _)| &feature.id)
            .collect::<BTreeSet<_>>();
        for feature in &ordered {
            if !container_ids.contains(&feature.id) && !source.is_stage(feature) {
                features.insert(&feature.id, *feature);
            }
        }
        for (feature, children) in containers {
            let mut members = Vec::new();
            for child in &**children {
                if features.contains_key(child) && contained.insert(child.clone()) {
                    members.push(child.clone());
                }
            }
            let tip = children
                .active_child()
                .as_ref()
                .filter(|tip| members.contains(tip))
                .cloned();
            bodies.push(BodyHistory {
                feature: &feature.id,
                members,
                tip,
                outputs: feature.evaluation.outputs().clone(),
                native_ref: feature.native_ref.clone(),
            });
        }
        Self {
            features,
            bodies,
            contained,
        }
    }
}

/// The sheet record of each spreadsheet feature of `history`, by its
/// feature (§5.12). `spreadsheets` is the sheets read from the document.
fn sheets<'a>(
    spreadsheets: &'a [crate::design::stored::StoredSheet],
    history: &History<'a>,
) -> BTreeMap<&'a FeatureId, Spreadsheet> {
    spreadsheets
        .iter()
        .filter_map(|stored| {
            let (feature, _) = history.features.get_key_value(&stored.feature)?;
            Some((*feature, stored.sheet.clone()))
        })
        .collect()
}

/// The feature of `legacy`. Its `refine` and `fuzzy_tolerance` are stated only
/// where the object stores `Refine` and `FuzzyTolerance` (§2.4): the decoded
/// definition fills the one the object lacks. A Part workbench feature that
/// applies its `Placement` after its operation states it as its `placement`
/// (§5.10); a primitive or a curve primitive places its own local frame.
fn feature(
    legacy: &LegacyFeature,
    source: &Source<'_>,
    sheets: &BTreeMap<&FeatureId, Spreadsheet>,
) -> Feature {
    let (operation, refine, fuzzy_tolerance) = match legacy.evaluation.definition() {
        LegacyDefinition::PostProcess {
            operation,
            refine,
            fuzzy_tolerance,
        } => (
            operation,
            source.stores(legacy, "Refine").then_some(*refine),
            source
                .stores(legacy, "FuzzyTolerance")
                .then_some(match fuzzy_tolerance {
                    LegacyFuzzyTolerance::KernelDefault => FuzzyTolerance::KernelDefault,
                    LegacyFuzzyTolerance::Automatic => FuzzyTolerance::Automatic,
                    LegacyFuzzyTolerance::Explicit(value) => {
                        FuzzyTolerance::Explicit(Dimension::Literal(*value))
                    }
                }),
        ),
        LegacyDefinition::Operation(operation) => (operation, None, None),
    };
    let operation = match sheets.get(&legacy.id) {
        Some(sheet) => FeatureOperation::Spreadsheet(sheet.id.clone()),
        None => self::operation(legacy, operation),
    };
    let kind = legacy.source_tag.as_deref();
    let placed = kind.is_some_and(|kind| kind.starts_with("Part::"))
        && match &operation {
            FeatureOperation::Stored { .. }
            | FeatureOperation::Unresolved {
                family:
                    OperationFamily::Primitive
                    | OperationFamily::Datum
                    | OperationFamily::Sketch
                    | OperationFamily::SpatialSketch,
                ..
            } => false,
            // A section (a `Part::Boolean`) and a projection on a surface
            // place their result; the other curves place their local frame.
            FeatureOperation::Unresolved {
                family: OperationFamily::Curve,
                ..
            } => matches!(kind, Some("Part::Section" | "Part::ProjectOnSurface")),
            _ => true,
        };
    let placement = legacy
        .native_ref
        .as_deref()
        .filter(|_| placed)
        .and_then(|object| source.placement(object));
    Feature {
        unstated: None,
        id: legacy.id.clone(),
        name: legacy.name.clone(),
        suppressed: legacy.suppressed.map(Dimension::Literal),
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine,
            fuzzy_tolerance,
        },
        placement,
        component: None,
        native_ref: legacy.native_ref.clone(),
    }
}

fn native(kind: &str) -> FeatureOperation {
    FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("fcstd"), kind)
            .unwrap_or_else(|| cadmpeg_ir::codec_name!("fcstd:feature")),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    }
}

/// The feature's operation: its family where the decoder reads the operation,
/// and the source's kind where it does not.
fn operation(legacy: &LegacyFeature, operation: &LegacyOperation) -> FeatureOperation {
    let kind = legacy.source_tag.as_deref().unwrap_or("feature");
    let family = match operation {
        LegacyOperation::StoredGeometry {} => {
            return FeatureOperation::Stored {
                bodies: Some(legacy.evaluation.outputs().clone()),
                tessellations: Vec::new(),
                origin: StoredOrigin::Base {},
            }
        }
        LegacyOperation::Sketch { .. } => OperationFamily::Sketch,
        LegacyOperation::SpatialSketch { .. } => OperationFamily::SpatialSketch,
        LegacyOperation::DatumPrincipalPlane { .. }
        | LegacyOperation::DatumPlane { .. }
        | LegacyOperation::DatumThreePointPlane { .. }
        | LegacyOperation::DatumOffsetPlane { .. }
        | LegacyOperation::DatumAxis { .. }
        | LegacyOperation::DatumPoint { .. }
        | LegacyOperation::DatumCoordinateSystem { .. }
        | LegacyOperation::Unresolved {
            family:
                UnresolvedFamily::DatumPlane
                | UnresolvedFamily::DatumAxis
                | UnresolvedFamily::DatumPoint
                | UnresolvedFamily::DatumCoordinateSystem,
        } => OperationFamily::Datum,
        LegacyOperation::Extrude { .. }
        | LegacyOperation::Unresolved {
            family: UnresolvedFamily::Extrude,
        } => OperationFamily::Extrude,
        LegacyOperation::Revolve { .. }
        | LegacyOperation::Unresolved {
            family: UnresolvedFamily::Revolve,
        } => OperationFamily::Revolve,
        LegacyOperation::Sweep { .. } => OperationFamily::Sweep,
        LegacyOperation::HelicalSweep { .. } | LegacyOperation::Coil { .. } => {
            OperationFamily::HelicalSweep
        }
        LegacyOperation::Loft { .. }
        | LegacyOperation::RuledSurface { .. }
        | LegacyOperation::RuledBetweenCurves { .. }
        | LegacyOperation::Unresolved {
            family: UnresolvedFamily::Loft,
        } => OperationFamily::Loft,
        LegacyOperation::Primitive { .. }
        | LegacyOperation::PlanarPatch { .. }
        | LegacyOperation::Block { .. }
        | LegacyOperation::Sphere { .. }
        | LegacyOperation::Torus { .. } => OperationFamily::Primitive,
        LegacyOperation::Fillet { .. }
        | LegacyOperation::Unresolved {
            family: UnresolvedFamily::Fillet,
        } => OperationFamily::Fillet,
        LegacyOperation::Chamfer { .. } => OperationFamily::Chamfer,
        LegacyOperation::Shell { .. } => OperationFamily::Shell,
        LegacyOperation::Thicken { .. } => OperationFamily::Thicken,
        LegacyOperation::OffsetShape { .. } | LegacyOperation::OffsetSurface { .. } => {
            OperationFamily::Offset
        }
        LegacyOperation::Draft { .. }
        | LegacyOperation::Unresolved {
            family: UnresolvedFamily::Draft,
        } => OperationFamily::Draft,
        LegacyOperation::Hole { .. } => OperationFamily::Hole,
        LegacyOperation::Pattern { .. } | LegacyOperation::MirrorShape { .. } => {
            OperationFamily::Pattern
        }
        LegacyOperation::Combine { .. }
        | LegacyOperation::Unresolved {
            family: UnresolvedFamily::Combine,
        } => OperationFamily::Combine,
        LegacyOperation::Scale { .. } | LegacyOperation::MoveBody { .. } => {
            OperationFamily::TransformBodies
        }
        LegacyOperation::Helix { .. }
        | LegacyOperation::HelixNativeAxis { .. }
        | LegacyOperation::SectionShape { .. }
        | LegacyOperation::ProjectOnSurface { .. }
        | LegacyOperation::ProjectedCurve { .. }
        | LegacyOperation::LineSegment { .. }
        | LegacyOperation::CircularArc { .. }
        | LegacyOperation::EllipticArc { .. }
        | LegacyOperation::Polyline { .. }
        | LegacyOperation::RegularPolygonCurve { .. }
        | LegacyOperation::EquationCurve { .. }
        | LegacyOperation::CompositeCurve { .. }
        | LegacyOperation::PointGeometry { .. } => OperationFamily::Curve,
        LegacyOperation::FaceFromShapes { .. } | LegacyOperation::FilledSurface { .. } => {
            OperationFamily::Patch
        }
        _ => return native(kind),
    };
    FeatureOperation::unresolved(family)
}

#[cfg(test)]
mod tests;
