// SPDX-License-Identifier: Apache-2.0
//! The constraints of a product as joints, rigid groups, and grounded
//! occurrences of the design scope (`docs/formats/catia.md` §3.7.9).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    AxisValue, Construction, ConstructionInput, ConstructionKind, FrameValue, InputReference,
    PlaneValue,
};
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::names::{Base64Bytes, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::assembly::RigidGroup;
use cadmpeg_ir::design::ops::shared::{
    Alignment, Joint, JointConnector, JointKind, JointMotion, JointOffset,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::{DesignScope, OccurrenceDesign};
use cadmpeg_ir::design::selection::{
    Anchor, Members, OccurrencePath, OrderedSelection, PathStep, PickContext, PickTarget, Picked,
    Picks, Selection, StepRef, Witness,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{Identity, ProductDefinitionId};
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::constraints::{
    Attribute, Constraint, Element, ElementName, Geometry, Pair, PairKind, Relation,
};
use super::occurrence_id;
use super::paths::Step;
use super::structure::Structure;
use crate::families::named_carrier::NamedCarrier;
use crate::wire::stored_identity::StoredIdentity;

/// Write the constraints of `structure` into the scope of the root definition.
/// `definitions` holds the product definition of each stored definition.
pub(super) fn emit(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    structure: &Structure,
    definitions: &HashMap<u32, ProductDefinitionId>,
) -> Result<(), CodecError> {
    let Some(root) = structure
        .definitions
        .first()
        .and_then(|root| definitions.get(&root.entity_id))
    else {
        return Ok(());
    };
    let several = ir.spanned_definitions(root).len() > 1;
    let mut features = Vec::new();
    let mut grounded = BTreeSet::new();
    let mut flexible = BTreeSet::new();
    for constraint in &structure.constraints.stated {
        if let [Step::Stored(instance)] = constraint.within.as_slice() {
            flexible.insert(occurrence_id(*instance));
        }
        let operation = match &constraint.relation {
            Relation::Fix(instance) => {
                grounded.insert(occurrence_id(*instance));
                continue;
            }
            Relation::Pair(pair) => FeatureOperation::Joint(Box::new(joint(pair)?)),
            Relation::Held { path, reference } => {
                FeatureOperation::Joint(Box::new(held(&constraint.within, path, *reference)))
            }
            Relation::Together(members) => FeatureOperation::RigidGroup(Box::new(RigidGroup {
                members: members.iter().map(|path| occurrence_path(path)).collect(),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })),
        };
        ctx.charge_entities(1, "catia product constraint")?;
        let component = several
            .then(|| definitions.get(&constraint.definition).cloned())
            .flatten();
        features.push(feature(constraint, operation, component));
    }
    if features.is_empty() && grounded.is_empty() {
        return Ok(());
    }
    let scope = scope(ctx, ir, root)?;
    let occurrences = &mut ir.design.scopes[scope].occurrences;
    for occurrence in grounded {
        ctx.charge_entities(1, "catia grounded occurrence")?;
        occurrences
            .entry(occurrence)
            .or_insert_with(unstated)
            .grounded = Some(true);
    }
    for occurrence in flexible {
        ctx.charge_entities(1, "catia flexible occurrence")?;
        occurrences
            .entry(occurrence)
            .or_insert_with(unstated)
            .flexible = Some(true);
    }
    if features.is_empty() {
        return Ok(());
    }
    ctx.charge_entities(1, "catia product constraint group")?;
    let group = ContainerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("catia", "product", "container"),
        cadmpeg_ir::identity_key!("constraints"),
    ));
    ir.design.containers.push(Container::Unordered {
        name: None,
        id: group.clone(),
        kind: UnorderedKind::Group,
        members: features
            .iter()
            .map(|feature| Member::Feature(feature.id.clone()))
            .collect(),
    });
    ir.design.features.extend(features);
    ir.design.scopes[scope].roots.push(group);
    Ok(())
}

/// The index of the design scope of `definition`, stated here where the
/// decode states none.
fn scope(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    definition: &ProductDefinitionId,
) -> Result<usize, CodecError> {
    let stored = ir
        .design
        .scopes
        .iter()
        .position(|scope| scope.definition == *definition);
    if let Some(index) = stored {
        return Ok(index);
    }
    ctx.charge_entities(1, "catia product design scope")?;
    ir.design.scopes.push(DesignScope {
        definition: definition.clone(),
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::default(),
        occurrences: BTreeMap::default(),
        current: Vec::new(),
        unproduced: crate::design_v11::unproduced_bodies(ir, definition, &BTreeSet::new()),
        unstated: None,
    });
    Ok(ir.design.scopes.len() - 1)
}

fn unstated() -> OccurrenceDesign {
    OccurrenceDesign {
        configuration: None,
        arrangements: Vec::new(),
        grounded: None,
        flexible: None,
        parameters: BTreeMap::new(),
    }
}

fn feature(
    constraint: &Constraint,
    operation: FeatureOperation,
    component: Option<ProductDefinitionId>,
) -> Feature {
    Feature {
        id: FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("catia", "product", "constraint"),
            constraint.entity_id,
        ),
        name: constraint.name.clone(),
        suppressed: (!constraint.is_active()).then_some(Dimension::Literal(true)),
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component,
        driven_by: None,
        unstated: None,
        native_ref: None,
    }
}

fn joint(pair: &Pair) -> Result<Joint, CodecError> {
    let [first, second] = &pair.elements;
    let planes = first.is_plane() && second.is_plane();
    let unsided = |element: &Element| matches!(element.geometry, Geometry::Unsided(_));
    let mut connectors = pair.elements.each_ref().map(|element| {
        if pair.kind == PairKind::Tangency && !element.is_plane() {
            JointConnector::Entity(picked(element))
        } else {
            connector(element)
        }
    });
    let kind = match pair.kind {
        PairKind::Coincidence if first.is_line() && second.is_line() => JointKind::Concentric,
        PairKind::Coincidence | PairKind::Contact => JointKind::Coincident { offset: None },
        PairKind::Tangency => JointKind::Tangent { contact: None },
        PairKind::Offset(offset) => {
            let length = |offset| {
                Length::new(offset)
                    .map(Dimension::Literal)
                    .ok_or_else(|| CodecError::malformed("CATIA constraint offset is not finite"))
            };
            let signed = pair.elements.each_ref().map(Element::may_be_plane);
            let base = if signed == [false, true] {
                connectors.reverse();
                second
            } else {
                first
            };
            if signed != [false, false] && !unsided(base) {
                JointKind::Coincident {
                    offset: Some(length(offset)?),
                }
            } else {
                JointKind::Distance {
                    distance: Some(length(offset.abs())?),
                    limits: None,
                }
            }
        }
        PairKind::Angle(degrees) => JointKind::Angle {
            angle: Some(
                Angle::new(degrees.to_radians())
                    .map(Dimension::Literal)
                    .ok_or_else(|| CodecError::malformed("CATIA constraint angle is not finite"))?,
            ),
            limits: None,
        },
        PairKind::Parallelism => JointKind::Parallel,
        PairKind::Perpendicularity => JointKind::Perpendicular,
    };
    let sided = (planes || pair.kind == PairKind::Contact) && !pair.elements.iter().any(unsided);
    let alignment = match pair.kind {
        PairKind::Angle(_) => None,
        _ => pair
            .orientation
            .integer()
            .and_then(|orientation| alignment(orientation, sided)),
    };
    let mut native_options = NativeOptions::new();
    if let Some(mode) = pair.mode.integer() {
        native_options.insert(cadmpeg_ir::codec_name!("catia:mode"), number(mode));
    }
    if let Some(stored) = pair.assumed_type {
        let name = cadmpeg_ir::codec_name!("catia:constraint-type");
        native_options.insert(name, number(stored));
    }
    Ok(Joint {
        connectors,
        kind,
        alignment,
        native_options,
        source_settings: NativeOptions::new(),
    })
}

fn number(value: impl Into<i64>) -> NativeOption {
    NativeOption::Integer(Dimension::Literal(value.into()))
}

/// The component at `path` fixed to the frame of the assembly, or to the
/// component `within` that is the assembly at its place.
fn held(within: &[Step], path: &[Step], reference: Attribute) -> Joint {
    let base = if within.is_empty() {
        JointConnector::Frame(Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(FrameValue {
                origin: FinitePoint3::ZERO,
                x_axis: UnitVector3::X_AXIS,
                y_axis: UnitVector3::Y_AXIS,
                z_axis: UnitVector3::Z_AXIS,
            }),
            resolved_in: BTreeMap::new(),
        })
    } else {
        JointConnector::Entity(component(within))
    };
    Joint {
        connectors: [base, JointConnector::Entity(component(path))],
        kind: JointKind::Motion {
            motion: JointMotion::Rigid,
            axes: None,
            offset: JointOffset {
                x: None,
                y: None,
                z: None,
                angle: None,
            },
            limits: Vec::new(),
            drives: Vec::new(),
        },
        alignment: None,
        native_options: reference
            .integer()
            .map(|reference| {
                (
                    cadmpeg_ir::codec_name!("catia:reference"),
                    number(reference),
                )
            })
            .into_iter()
            .collect(),
        source_settings: NativeOptions::new(),
    }
}

/// The selection of the component at `path`, or of nothing for a component
/// that the constraint has lost.
fn component(path: &[Step]) -> OrderedSelection {
    let pick = (!path.is_empty()).then(|| Picked {
        target: PickTarget::Component,
        context: Some(PickContext::Occurrence(occurrence_path(path))),
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    });
    selection(pick)
}

/// The sense that the orientation number states between two elements. `sided`
/// states that both are planes and that no outward normal is unknown.
fn alignment(orientation: i32, sided: bool) -> Option<Alignment> {
    match orientation {
        1 if sided => Some(Alignment::Aligned),
        2 if sided => Some(Alignment::Opposed),
        3 => Some(Alignment::Nearest),
        other => NonBlankString::new(other.to_string()).map(Alignment::Native),
    }
}

fn connector(element: &Element) -> JointConnector {
    let (carrier, reversed) = match element.geometry {
        Geometry::Read { carrier, reversed } => (carrier, reversed),
        Geometry::Unsided(carrier) => (carrier, false),
        Geometry::Unread | Geometry::Unstated => return JointConnector::Entity(picked(element)),
    };
    let pick = picked(element);
    match carrier {
        NamedCarrier::Plane(plane) => {
            let normal = *plane.frame().axis();
            JointConnector::Plane(construction(
                pick,
                PlaneValue {
                    origin: plane.origin(),
                    normal: if reversed { normal.negated() } else { normal },
                    x_axis: *plane.frame().reference(),
                },
            ))
        }
        NamedCarrier::Line { origin, direction } => {
            JointConnector::Axis(construction(pick, AxisValue { origin, direction }))
        }
        NamedCarrier::Point(point) => JointConnector::Point(construction(pick, point)),
    }
}

fn construction<K: ConstructionKind>(
    pick: OrderedSelection,
    resolved: K::Value,
) -> Construction<K> {
    Construction {
        inputs: vec![ConstructionInput {
            role: None,
            reference: Some(InputReference::Picks(pick)),
            value: None,
            reversed: None,
        }],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: Some(resolved),
        resolved_in: BTreeMap::new(),
    }
}

/// The selection of `element`, or of nothing where the constraint has lost it.
fn picked(element: &Element) -> OrderedSelection {
    let pick = (!element.path.is_empty()).then(|| Picked {
        target: PickTarget::Native { within: None },
        context: Some(PickContext::Occurrence(occurrence_path(&element.path))),
        native: element.name.as_ref().map(native_name),
        domain: None,
        witness: witness(element),
        resolved: None,
        resolution: None,
    });
    selection(pick)
}

fn selection(pick: Option<Picked>) -> OrderedSelection {
    Selection {
        at: Anchor::Current,
        picks: Members::new(pick.into_iter().collect()).map_or(Picks::Unread, Picks::Named),
        native: None,
    }
}

fn native_name(name: &ElementName) -> NativeName {
    NativeName {
        codec: cadmpeg_ir::codec_id!("catia"),
        value: match name {
            ElementName::Identity(identity) => element_name(identity),
            ElementName::Connector(entity_id) => {
                NativeNameValue::Integers(vec![i64::from(*entity_id)])
            }
            ElementName::OwnConnector(entity_id) => {
                NativeNameValue::Text(cadmpeg_core::nonblank_literal!("connector#{}", entity_id))
            }
            ElementName::Publication(name) => NativeNameValue::Text(name.clone()),
        },
    }
}

/// The point that the document stores on a picked element, and the direction of
/// the element.
fn witness(element: &Element) -> Option<Witness> {
    Some(Witness {
        point: Some(element.point?),
        direction: match element.carrier() {
            Some(NamedCarrier::Plane(plane)) => Some(*plane.frame().axis()),
            Some(NamedCarrier::Line { direction, .. }) => Some(*direction),
            Some(NamedCarrier::Point(_)) | None => None,
        },
        ..Witness::default()
    })
}

/// The element that an element identity names: an entity of the component
/// document, or the label of a boundary cell after the entity that owns it.
pub(super) fn element_name(identity: &[u8]) -> NativeNameValue {
    let stored = StoredIdentity::read(identity);
    if let Some(entity_id) = stored.and_then(|stored| stored.entity()) {
        return NativeNameValue::Integers(vec![i64::from(entity_id)]);
    }
    stored
        .and_then(|stored| boundary_label(stored.name()?))
        .map_or_else(
            || NativeNameValue::Bytes(Base64Bytes(identity.to_vec())),
            NativeNameValue::Text,
        )
}

/// The ASCII label of the name `<owner:u32le> <label>`.
fn boundary_label(name: &[u8]) -> Option<NonBlankString> {
    let label = std::str::from_utf8(name.get(4..)?).ok()?;
    label
        .bytes()
        .all(|byte| byte.is_ascii_graphic())
        .then_some(())?;
    NonBlankString::new(label)
}

pub(super) fn occurrence_path(path: &[Step]) -> OccurrencePath {
    OccurrencePath(
        path.iter()
            .map(|step| PathStep {
                occurrence: match step {
                    Step::Stored(instance) => StepRef::Occurrence(occurrence_id(*instance)),
                    Step::Linked(entity_id) => StepRef::Native(NativeName {
                        codec: cadmpeg_ir::codec_id!("catia"),
                        value: NativeNameValue::Integers(vec![i64::from(*entity_id)]),
                    }),
                    Step::Named(name) => StepRef::Native(NativeName {
                        codec: cadmpeg_ir::codec_id!("catia"),
                        value: NativeNameValue::Text(name.clone()),
                    }),
                },
                configuration: None,
            })
            .collect(),
    )
}
