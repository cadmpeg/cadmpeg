// SPDX-License-Identifier: Apache-2.0
//! The v11 design layer of a `FreeCAD` document.
//!
//! The document is one scope at its root definition. Each `PartDesign::Body`
//! is an ordered `Body` container, a root of the scope, whose `Tip` is its
//! rollback, and each of its members is one feature, except the stages a
//! `MultiTransform` lists, which are its layout (§6.5). Each design object
//! outside every Body is one feature, a member of the scope's root unordered
//! `Group` (§5.2), whose own result is its current state (§5.3), and each
//! `App::Link` and each `Draft` array is a `Place` or `PlaceSet` feature in
//! that `Group`, or a `ComponentPattern` where the numbers of the array give
//! its copies (§6.7). Each `Spreadsheet::Sheet` is a `Spreadsheet` feature
//! whose cells are its parameters (§5.12). A document with no design object,
//! no link, and no parameter has no scope (§5.1).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use cadmpeg_core::decode::{DecodeContext, Product};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{kinds, Construction, FrameValue, PostStep};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{
    Feature, FeatureDefinition, FeatureOperation, FuzzyTolerance, OperationFamily, StoredOrigin,
};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::assembly::{Place, PlaceSet, PlacementBase};
use cadmpeg_ir::design::ops::body::ScaleFactors;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::spreadsheet::Spreadsheet;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::NonZeroReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

use crate::design::curve::ReadCurve;
use crate::design::feature::{ReadFeature, ReadFuzzy};
use crate::design::operation::ReadOperation;
use crate::loss::FreecadLossCode;
use crate::native::frame::FiniteFrame;
use crate::native::joint::JointRecord;
use crate::native::{ObjectRecord, ProductNode, ProductNodeRecord, PropertyRecord};
use crate::product::{ProductNodes, UnresolvedLink};

mod bindings;
mod build_order;
mod component_mirror;
mod component_pattern;
mod joints;
mod native_values;
pub(crate) mod omissions;
mod operations;
mod ownership;
pub(crate) mod parameters;
pub(crate) mod sketches;
pub(crate) mod states;
mod text_outlines;

/// The link records of a document, its joint records, and the decoded
/// topology the joints' element names select.
pub(crate) struct Assembly<'a> {
    pub(crate) nodes: &'a ProductNodes,
    pub(crate) joints: &'a [JointRecord],
    pub(crate) topology: &'a [crate::topology_transfer::TopologyOccurrence],
}

pub(crate) struct Document<'a> {
    pub(crate) graph: &'a crate::persistence::Graph,
    /// Parameters and sheets read from the document's properties.
    pub(crate) read: &'a crate::design::FileParameters,
    /// The design objects as their properties store them.
    pub(crate) features: &'a [ReadFeature],
}

/// What the projection found that decides which losses the caller charges.
pub(crate) struct Projection {
    /// The features that the design states and that were read as native ones:
    /// the texts whose outline is a sketch.
    pub(crate) texts: BTreeSet<FeatureId>,
    /// The loss of each object with a binding that no design parameter holds, by
    /// the object. The caller charges it where the process records do not read
    /// the object's bindings either.
    pub(crate) unheld: Vec<(String, LossNote)>,
}

/// Project the decoded design of `ir` into its v11 design layer, a scope of
/// the root definition `definition`. A record the projection cannot state in
/// full is stated as far as it is read, with a loss in `losses` (§3.3). The
/// scope's `unproduced` bodies are stated once the root owns its bodies
/// ([`state_unproduced`]).
///
/// Returns what the caller needs to charge the losses of native objects and
/// of bindings.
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
) -> Result<Projection, CodecError> {
    let objects = &document.graph.objects;
    let properties = &document.graph.properties;
    let source = Source::of(objects, properties);
    let history = History::of(document.features, &source);
    let sheets = sheets(&document.read.sheets, &history);
    let mut features = history
        .features
        .values()
        .map(|read| feature(read, &source, &sheets))
        .collect::<Vec<_>>();
    ownership::assign(
        &mut features,
        objects,
        properties,
        &assembly.nodes.records,
        &ir.model.product_definitions,
        losses,
    );
    let mut grouped = history
        .features
        .keys()
        .filter(|id| !history.contained.contains(**id))
        .map(|id| Member::Feature((*id).clone()))
        .collect::<BTreeSet<_>>();
    let mut places = places(ir, &definition, &source, assembly.nodes, losses);
    places.extend(unresolved_places(&source, &assembly.nodes.unresolved));
    grouped.extend(places.iter().map(|place| Member::Feature(place.id.clone())));
    features.extend(places);
    let joints = joints::project(
        ir,
        &definition,
        assembly,
        &source,
        objects,
        properties,
        losses,
    );
    grouped.extend(joints.loose);
    features.extend(joints.features);
    let mirrors = component_mirror::project(ir, &definition, assembly.nodes);
    let mut containers = Vec::new();
    let mut body_containers = BTreeMap::new();
    let mut body_objects = HashMap::new();
    let mut roots = Vec::new();
    let mut current = Vec::new();
    for body in &history.bodies {
        let id = own_container(&body.read.id);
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
        let empty_tip = source.property(&body.read.object, "Tip").is_some_and(|property| {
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
            bodies: body.read.outputs.clone(),
            poses: BTreeMap::default(),
            status: source.status(&body.read.object),
            native_ref: native_record_id(body.read.object.clone()),
        });
        roots.push(id.clone());
        body_containers.insert(body.read.id.clone(), id.clone());
        body_objects.insert(body.read.object.as_str(), id.clone());
        containers.push(Container::Ordered {
            name: source.label(&body.read.object),
            id,
            kind: OrderedKind::Body,
            members,
            folders: Vec::new(),
            rollback,
            placement: source.placement(&body.read.object),
        });
    }
    for flat in &history.flat_patterns {
        let id = own_container(flat);
        roots.push(id.clone());
        containers.push(Container::Ordered {
            name: None,
            id,
            kind: OrderedKind::Timeline,
            members: vec![Member::Feature(flat.clone())],
            folders: Vec::new(),
            rollback: Some(Rollback::End),
            placement: None,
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
            name: None,
            id,
            kind: UnorderedKind::Group,
            members: grouped.clone(),
        });
    }
    containers.sort_by(|a, b| a.id().cmp(b.id()));
    features.sort_by(|a, b| a.id.cmp(&b.id));
    let mut minted = joints.parameters;
    minted.extend(component_pattern::parameters(
        &assembly.nodes.patterns,
        objects,
        &source,
        losses,
    )?);
    let parameters = parameters::project(
        [&document.read.parameters, &minted],
        &definition,
        &body_containers,
        &features,
        objects,
        properties,
        losses,
    );
    component_pattern::project(
        ir,
        &assembly.nodes.patterns,
        &mut features,
        &operations::index(&parameters, &document.read.parameters),
        losses,
    );
    let unheld = bindings::unheld([&document.read.parameters, &minted], objects, properties);
    let design_scope = |current| DesignScope {
        definition,
        roots,
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: joints.grounded,
        current,
        unproduced: BTreeSet::new(),
        unstated: None,
    };
    if !ctx.wants(Product::ModelingHistory) {
        if features.is_empty() && parameters.is_empty() {
            return Ok(Projection {
                texts: BTreeSet::new(),
                unheld,
            });
        }
        ir.design.containers = containers;
        ir.design.features = features;
        ir.design.parameters = parameters;
        ir.design.scopes.push(design_scope(current));
        return Ok(Projection {
            texts: BTreeSet::new(),
            unheld,
        });
    }
    let bodies = objects
        .iter()
        .filter(|object| super::is_body(&object.type_name))
        .map(|object| object.id().as_str())
        .collect::<BTreeSet<_>>();
    let bindings = properties
        .iter()
        .filter(|property| {
            bodies.contains(property.owner.as_str()) && property.name == "ExpressionEngine"
        })
        .flat_map(|engine| {
            engine.values().iter().filter_map(move |value| {
                if value.tag != "Expression" || !value.attributes.contains_key("expression") {
                    return None;
                }
                let path = value.attributes.get("path")?;
                let name = path
                    .strip_prefix('.')
                    .unwrap_or(path)
                    .strip_suffix(".Enum")?;
                Some((engine.owner.as_str(), name))
            })
        })
        .collect::<BTreeSet<_>>();
    for property in properties.iter().filter(|property| {
        property.type_name == "App::PropertyEnumeration"
            && matches!(
                property.body,
                crate::native::PropertyBody::Persisted {
                    dynamic: Some(_),
                    ..
                }
            )
            && bindings.contains(&(property.owner.as_str(), property.name.as_str()))
    }) {
        losses.push(
            FreecadLossCode::ParameterConfigurationTableNotTransferred.note(format!(
                "{}: configuration table is not stated as configurations",
                property.id
            )),
        );
    }
    if features.is_empty() && parameters.is_empty() {
        return Ok(Projection {
            texts: BTreeSet::new(),
            unheld,
        });
    }
    let scope = sketches::Scope {
        ctx,
        parameters: document
            .read
            .parameters
            .iter()
            .rev()
            .filter_map(|p| Some(((p.owner.as_ref()?, p.name.as_str()), p)))
            .collect(),
        by_object: objects.iter().rev().map(|o| (o.id().as_str(), o)).collect(),
        stored: stored_sketches,
        source: &source,
        objects,
        bodies: body_objects,
        grouped: &grouped,
        containers: &containers,
    };
    let mut texts = text_outlines::read(ctx, ir, &source, &history, losses)?;
    let mut sketches = sketches::project(&scope, &mut texts, &mut features, losses)?;
    let stated_features = features
        .iter()
        .map(|feature| feature.id.clone())
        .collect::<BTreeSet<_>>();
    // The features whose own result is in the current state: each Body, and
    // each member of the Group that changes state and stores a body.
    let current_features = features
        .iter()
        .filter(|feature| {
            let read = history.features.get(&feature.id);
            grouped.contains(&Member::Feature(feature.id.clone()))
                && read.is_some_and(|read| !read.outputs.is_empty())
                && !matches!(feature.suppressed, Some(Dimension::Literal(true)))
                && !feature.definition.operation.cannot_change_state()
        })
        .map(|feature| &feature.id)
        .chain(body_containers.keys())
        .cloned()
        .collect::<BTreeSet<_>>();
    // Top-level sketches outside every Body keep their shapes in `ir.geometry`
    // as unproduced scope bodies, which `Anchor::Current` holds (§5.5).
    let unproduced_features = features
        .iter()
        .filter(|feature| {
            let read = history.features.get(&feature.id);
            grouped.contains(&Member::Feature(feature.id.clone()))
                && matches!(feature.definition.operation, FeatureOperation::Sketch(_))
                && read.is_some_and(|read| !read.outputs.is_empty())
        })
        .map(|feature| feature.id.clone())
        .collect::<BTreeSet<_>>();
    let operation_context = operations::Context {
        parameters: &operations::index(&parameters, &document.read.parameters),
        sketches: sketches
            .sketches
            .iter()
            .rev()
            .map(|s| (s.id.as_str(), s))
            .collect(),
        source: &source,
        features: &history.features,
        stated_features: &stated_features,
        current_features: &current_features,
        unproduced_features: &unproduced_features,
        bodies: &body_containers,
        scope: &scope,
        targets: &sketches.targets,
        texts: &texts,
        geometry: &ir.geometry,
    };
    for feature in &mut features {
        let Some(read) = history.features.get(&feature.id) else {
            continue;
        };
        if let Some(operation) = mirrors.get(read.object.as_str()) {
            feature.definition.operation = operation.clone();
            feature.placement = None;
            continue;
        }
        if let Some((operation, unstated)) = operations::project(
            read,
            history.contained.contains(&feature.id),
            &operation_context,
            losses,
        ) {
            feature.definition.operation = operation;
            if unstated {
                feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            }
        }
    }
    native_values::project(
        &mut features,
        &mut sketches.sketches,
        &history.features,
        &parameters,
        &document.read.parameters,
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
        let Some(read) = history.features.get(id) else {
            continue;
        };
        if read.outputs.is_empty() || ir.is_stateless(id, None).unwrap_or(true) {
            continue;
        }
        current.push(CurrentState {
            at: Position::After(member.clone()),
            bodies: read.outputs.clone(),
            poses: BTreeMap::default(),
            status: source.status(&read.object),
            native_ref: native_record_id(read.object.clone()),
        });
    }
    ir.design.scopes.push(design_scope(current));
    Ok(Projection {
        texts: texts.outlines.into_keys().collect(),
        unheld,
    })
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
    let unproduced = ir.unproduced_bodies(scope, |definition| spanned.contains(definition));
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
    let by_id = definitions
        .iter()
        .rev()
        .map(|row| (&row.id, row))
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
        let Some(definition) = by_id.get(id) else {
            continue;
        };
        for occurrence in &definition.occurrences {
            let Some(prototype) = prototypes
                .get(occurrence)
                .and_then(|prototype| by_id.get(*prototype).copied())
            else {
                continue;
            };
            if embedded(prototype) && spanned.insert(&prototype.id) {
                pending.push(&prototype.id);
            }
        }
    }
    spanned
}

/// The `Place` or `PlaceSet` feature of each `App::Link` and each array of
/// `nodes` (§6.7): the feature places the occurrences of the link, or the
/// copies of the array, that a definition of the scope of `definition` owns. A
/// mirrored product has its own feature.
fn places(
    ir: &CadIr,
    definition: &ProductDefinitionId,
    source: &Source<'_>,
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
        if let Some(object) = occurrence.native_ref.as_ref().map(Identity::as_str) {
            by_object.entry(object).or_default().push(occurrence);
        }
    }
    let objects_of = ir
        .model
        .product_definitions
        .iter()
        .filter_map(|definition| Some((&definition.id, definition.native_ref.as_ref()?.as_str())))
        .collect::<HashMap<_, _>>();
    let mut features = Vec::new();
    for link in nodes.records.iter().filter(|link| match link.node {
        ProductNode::Occurrence(_) => true,
        ProductNode::Array(_) => !nodes
            .mirrors
            .iter()
            .any(|mirror| mirror.object == link.object),
        ProductNode::Group(_) | ProductNode::Part(_) | ProductNode::LinkGroup { .. } => false,
    }) {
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
            name: source.label(&link.object),
            suppressed: None,
            definition: FeatureDefinition {
                operation,
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            native_ref: native_record_id(link.object.clone()),
        });
    }
    features
}

/// The feature of each link given up for a member or element list
/// stored in a form the decoder cannot read: a `Place` whose operation is
/// unresolved, at the placement the link stores (§3.3).
fn unresolved_places(source: &Source<'_>, unresolved: &[UnresolvedLink]) -> Vec<Feature> {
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
            name: source.label(&link.object),
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::unresolved(OperationFamily::Place),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: link.placement.and_then(fixed).map(Box::new),
            component: None,
            driven_by: None,
            native_ref: native_record_id(link.object.clone()),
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

/// The container of the Body `feature`, or the timeline of the flat pattern
/// `feature`.
pub(super) fn own_container(feature: &FeatureId) -> ContainerId {
    ContainerId::from(
        Identity::from(feature.clone()).with_kind(&cadmpeg_ir::identity_component!("container")),
    )
}

/// What the projection reads from the document's object records beside the
/// decoded features.
pub(super) struct Source<'a> {
    /// The objects `FreeCAD` marks `Touched`, out of date.
    touched: BTreeSet<&'a str>,
    /// The properties each object stores, by object and name.
    properties: HashMap<(&'a str, &'a str), &'a PropertyRecord>,
    /// The objects a `MultiTransform` lists in `Transformations`.
    stages: BTreeSet<&'a str>,
}

impl<'a> Source<'a> {
    pub(super) fn of(objects: &'a [ObjectRecord], properties: &'a [PropertyRecord]) -> Self {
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

    /// The property `name` that object `object` stores.
    fn property(&self, object: &str, name: &str) -> Option<&'a PropertyRecord> {
        self.properties.get(&(object, name)).copied()
    }

    /// The `Label` that object `object` stores, its user-visible name.
    fn label(&self, object: &str) -> Option<String> {
        self.property(object, "Label")?.label().map(str::to_owned)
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

    fn is_stage(&self, object: &str) -> bool {
        self.stages.contains(object)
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

/// A stage of a `MultiTransform`, as the owner of its parameters.
struct Stage<'a> {
    /// The feature that the parameters are listed under.
    owner: FeatureId,
    /// The object's name, which its parameters' names start with.
    name: &'a str,
}

/// The stages of the document's `MultiTransform` objects, by the feature
/// identity of the object. A stage is no feature, so the first of `features`
/// that lists it, in document order, owns its parameters. A `MultiTransform`
/// that is a stage itself passes its own stages on to the one that lists it.
fn stage_owners<'a>(
    objects: &'a [ObjectRecord],
    properties: &[PropertyRecord],
    features: &BTreeSet<&FeatureId>,
) -> BTreeMap<FeatureId, Stage<'a>> {
    let mut lists = BTreeMap::<&str, Vec<&str>>::new();
    for property in properties {
        if property.name == "Transformations" {
            lists.entry(property.owner.as_str()).or_default().extend(
                property
                    .links()
                    .iter()
                    .filter_map(|link| link.as_ref()?.object()),
            );
        }
    }
    let mut listing = BTreeMap::<&str, Vec<&ObjectRecord>>::new();
    for transform in objects
        .iter()
        .filter(|object| object.type_name.ends_with("MultiTransform"))
    {
        for stage in lists.get(transform.id().as_str()).into_iter().flatten() {
            listing.entry(*stage).or_default().push(transform);
        }
    }
    let owner = |stage: &ObjectRecord| {
        let mut seen = BTreeSet::from([stage.id().as_str()]);
        let mut pending = VecDeque::from([stage.id().as_str()]);
        while let Some(id) = pending.pop_front() {
            for transform in listing.get(id).into_iter().flatten() {
                let feature = super::feature_id(transform).ok()?;
                if features.contains(&feature) {
                    return Some(feature);
                }
                if seen.insert(transform.id().as_str()) {
                    pending.push_back(transform.id().as_str());
                }
            }
        }
        None
    };
    objects
        .iter()
        .filter(|object| listing.contains_key(object.id().as_str()))
        .filter_map(|object| {
            let stage = Stage {
                owner: owner(object)?,
                name: object.name(),
            };
            Some((super::feature_id(object).ok()?, stage))
        })
        .collect()
}

/// The design objects of the document and the `PartDesign::Body` objects among
/// them.
pub(super) struct History<'a> {
    features: BTreeMap<&'a FeatureId, &'a ReadFeature>,
    pub(super) bodies: Vec<BodyHistory<'a>>,
    /// The flat patterns that Bodies hold. A flat pattern is a result beside
    /// its Body, so no Body has it as a member.
    flat_patterns: Vec<FeatureId>,
    contained: BTreeSet<FeatureId>,
}

/// A `PartDesign::Body`: its members in the order it builds them and its `Tip`.
pub(super) struct BodyHistory<'a> {
    pub(super) read: &'a ReadFeature,
    pub(super) members: Vec<FeatureId>,
    pub(super) tip: Option<FeatureId>,
}

impl<'a> History<'a> {
    pub(super) fn of(read: &'a [ReadFeature], source: &Source<'_>) -> Self {
        let build_order = build_order::BuildOrder::of(read);
        let mut ordered = read.iter().collect::<Vec<_>>();
        ordered.sort_by_key(|feature| (feature.ordinal, &feature.id));
        let mut features = BTreeMap::new();
        let mut trees = Vec::new();
        for feature in ordered {
            if let ReadOperation::Body(tree) = &feature.operation {
                trees.push((feature, tree));
            } else if !source.is_stage(&feature.object) {
                features.insert(&feature.id, feature);
            }
        }
        let mut bodies = Vec::new();
        let mut contained = BTreeSet::new();
        let mut flat_patterns = Vec::new();
        for (feature, tree) in trees {
            let mut members = Vec::new();
            for child in &tree.children {
                let Some(read) = features.get(child) else {
                    continue;
                };
                if contained.insert(child.clone()) {
                    if read.operation.unfolded().is_some() {
                        flat_patterns.push(child.clone());
                    } else {
                        members.push(child.clone());
                    }
                }
            }
            let tip = tree.tip.clone().filter(|tip| members.contains(tip));
            bodies.push(BodyHistory {
                read: feature,
                members: build_order.members(&feature.id, &members, tip.as_ref()),
                tip,
            });
        }
        Self {
            features,
            bodies,
            flat_patterns,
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

/// The feature of `read`. A Part workbench feature that applies its
/// `Placement` after its operation states it as its `placement` (§5.10); a
/// primitive or a curve primitive places its own local frame.
fn feature(
    read: &ReadFeature,
    source: &Source<'_>,
    sheets: &BTreeMap<&FeatureId, Spreadsheet>,
) -> Feature {
    let operation = match sheets.get(&read.id) {
        Some(sheet) => FeatureOperation::Spreadsheet(sheet.id.clone()),
        None => operation(read),
    };
    let placed = read.kind.starts_with("Part::")
        && !matches!(
            read.operation,
            ReadOperation::Stored
                | ReadOperation::Primitive(_)
                | ReadOperation::Plane(_)
                | ReadOperation::Datum(_)
                | ReadOperation::Sketch(_)
                | ReadOperation::Curve(
                    ReadCurve::Vertex(_)
                        | ReadCurve::Line { .. }
                        | ReadCurve::Circle { .. }
                        | ReadCurve::RegularPolygon { .. }
                )
                | ReadOperation::Helix(_)
                | ReadOperation::Import(_)
                | ReadOperation::Reverse(_)
        );
    Feature {
        unstated: None,
        id: read.id.clone(),
        name: read.name.clone(),
        suppressed: read.suppressed.map(Dimension::Literal),
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: match read.operation {
                ReadOperation::Refine(_) => Some(true),
                _ => read.refine,
            },
            fuzzy_tolerance: read.fuzzy.map(|fuzzy| match fuzzy {
                ReadFuzzy::KernelDefault => FuzzyTolerance::KernelDefault,
                ReadFuzzy::Automatic => FuzzyTolerance::Automatic,
                ReadFuzzy::Explicit(value) => FuzzyTolerance::Explicit(Dimension::Literal(value)),
            }),
        },
        placement: if placed {
            source.placement(&read.object)
        } else {
            None
        },
        component: None,
        driven_by: None,
        native_ref: native_record_id(read.object.clone()),
    }
}

fn native(kind: &str) -> FeatureOperation {
    FeatureOperation::native(
        CodecName::new(&cadmpeg_ir::codec_id!("fcstd"), kind)
            .unwrap_or_else(|| cadmpeg_ir::codec_name!("fcstd:feature")),
    )
}

/// The feature's operation before its operands are stated: its family where
/// the operation is read, and the source's kind where it is not.
fn operation(read: &ReadFeature) -> FeatureOperation {
    let family = match &read.operation {
        ReadOperation::Stored | ReadOperation::Import(_) | ReadOperation::Binder(_) => {
            return FeatureOperation::Stored {
                bodies: Some(read.outputs.clone()),
                tessellations: Vec::new(),
                origin: StoredOrigin::Base {},
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            };
        }
        ReadOperation::Native(_)
        | ReadOperation::Spreadsheet
        | ReadOperation::Body(_)
        | ReadOperation::BaseWall(_)
        | ReadOperation::Fold(_) => {
            return native(&read.kind);
        }
        ReadOperation::FeatureBase(_) | ReadOperation::Refine(_) | ReadOperation::Reverse(_) => {
            OperationFamily::Extract
        }
        ReadOperation::Sketch(_) => OperationFamily::Sketch,
        ReadOperation::Datum(_) => OperationFamily::Datum,
        ReadOperation::Extrude(_) => OperationFamily::Extrude,
        ReadOperation::Revolve(_) => OperationFamily::Revolve,
        ReadOperation::Loft(_) | ReadOperation::Ruled(_) => OperationFamily::Loft,
        ReadOperation::Pipe(_) => OperationFamily::Sweep,
        ReadOperation::HelicalSweep(_) => OperationFamily::HelicalSweep,
        ReadOperation::Primitive(_) | ReadOperation::Plane(_) => OperationFamily::Primitive,
        ReadOperation::Hole(_) => OperationFamily::Hole,
        ReadOperation::Fillet(_) => OperationFamily::Fillet,
        ReadOperation::Chamfer(_) => OperationFamily::Chamfer,
        ReadOperation::Thickness(_) => OperationFamily::Shell,
        ReadOperation::Draft(_) => OperationFamily::Draft,
        ReadOperation::Combine(_) | ReadOperation::Compound(_) => OperationFamily::Combine,
        ReadOperation::Pattern(_) | ReadOperation::Mirror(_) => OperationFamily::Pattern,
        ReadOperation::Scale(_) => OperationFamily::TransformBodies,
        ReadOperation::Offset(_) => OperationFamily::Offset,
        ReadOperation::Face(_) => OperationFamily::Patch,
        ReadOperation::Curve(_)
        | ReadOperation::Helix(_)
        | ReadOperation::Section(_)
        | ReadOperation::Projection(_) => OperationFamily::Curve,
        ReadOperation::BendWall(_) | ReadOperation::CornerRelief(_) | ReadOperation::Unfold(_) => {
            if read.operation.refusal().is_some() {
                return native(&read.kind);
            }
            OperationFamily::SheetMetal
        }
    };
    FeatureOperation::unresolved(family)
}

#[cfg(test)]
mod tests;
