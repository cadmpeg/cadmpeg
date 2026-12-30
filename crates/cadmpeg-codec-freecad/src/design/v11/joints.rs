// SPDX-License-Identifier: Apache-2.0
//! The joints of a `FreeCAD` Assembly (§6.7). Each paired joint is a `Joint`
//! feature whose connectors are frames on the picked elements, and each
//! grounded object is occurrence state. A `JointGroup` is an unordered
//! `Group` of its joints.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::TAU;

use crate::design::stored::StoredParameter;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, FrameAxis, InputReference, PostStep,
};
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::shared::{
    Alignment, AxisLimits, Bounds, Coupling, Joint, JointConnector, JointKind, JointMotion,
    JointOffset,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::OccurrenceDesign;
use cadmpeg_ir::design::selection::{
    Anchor, OccurrencePath, PickContext, PickTarget, Picked, Selection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::products::{sole, Occurrence, Placements, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::transform::Transform;

use crate::loss::FreecadLossCode;
use crate::native::frame::FiniteFrame;
use crate::native::joint::{JointBody, JointConnectorRecord, JointParameter, JointParameters};
use crate::native::{LinkTarget, ObjectRecord, PropertyRecord};

mod distance;
mod saved;

pub(super) struct Joints {
    pub(super) features: Vec<Feature>,
    pub(super) groups: Vec<Container>,
    pub(super) loose: BTreeSet<Member>,
    pub(super) occurrences: BTreeMap<OccurrenceId, OccurrenceDesign>,
    pub(super) parameters: Vec<StoredParameter>,
}

pub(super) fn project(
    ir: &CadIr,
    root: &ProductDefinitionId,
    assembly: &super::Assembly<'_>,
    source: &super::Source<'_>,
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    losses: &mut Vec<LossNote>,
) -> Joints {
    let products = Products::of(ir, objects, properties);
    let spanned = ir.spanned_definitions(root);
    let mut shapes = None;
    let mut joints = Joints {
        features: Vec::new(),
        groups: Vec::new(),
        loose: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        parameters: Vec::new(),
    };
    let by_id = objects
        .iter()
        .map(|object| (object.id().as_str(), object))
        .collect::<HashMap<_, _>>();
    let mut grouped = BTreeMap::<&str, BTreeSet<Member>>::new();
    let by_owner = crate::native::properties_by_owner(properties);
    for record in assembly.joints {
        let assembly_of = products.definition(record.object());
        let definition = assembly_of.unwrap_or(root);
        match &record.body {
            JointBody::Grounded { reference, .. } => {
                let occurrence = reference
                    .as_ref()
                    .filter(|reference| reference.document().is_none())
                    .and_then(LinkTarget::object)
                    .and_then(|object| products.resolve(definition, object, "").0.pop());
                match occurrence {
                    Some(occurrence) => {
                        joints.occurrences.entry(occurrence).or_default().grounded = Some(true);
                    }
                    None => losses.push(FreecadLossCode::FeatureJointUnresolved.note(format!(
                        "grounded joint {} fixes an object that the scope holds no \
                             occurrence of; the grounding stays in its native record",
                        record.object()
                    ))),
                }
            }
            JointBody::Pair { kind, connectors } => {
                let held = by_owner.get(record.object()).map_or(&[][..], Vec::as_slice);
                let owned = |name: &str| crate::native::property(held, name);
                let [first, second] = connectors.as_ref();
                let float_distance = owned("Distance")
                    .is_some_and(|property| property.type_name == "App::PropertyFloat");
                let detached = ["Detach1", "Detach2"]
                    .map(|name| record.parameters().bool_value(name) == Some(true));
                let mut assumed = false;
                let mut refusal = None;
                let classified = kind.as_str().eq_ignore_ascii_case("distance").then(|| {
                    let shapes = shapes.get_or_insert_with(|| {
                        distance::Shapes::of(ir, objects, properties, assembly.topology)
                    });
                    let [Some(first_side), Some(second_side)] =
                        [(first, "Reference1"), (second, "Reference2")].map(|(connector, name)| {
                            connector
                                .reference
                                .as_ref()
                                .map(|reference| shapes.side(reference, owned(name)))
                        })
                    else {
                        return Err(distance::Unresolved);
                    };
                    let sides = [&first_side, &second_side];
                    distance::classify(sides).or_else(|unresolved| {
                        let Some(frames) = products.saved(definition, [first, second], detached)
                        else {
                            refusal = Some("its saved positions are not read");
                            return Err(unresolved);
                        };
                        let stored = record
                            .parameters()
                            .scalar_value("Distance")
                            .map_or(0.0, FiniteReal::get);
                        match saved::settle(sides, &frames, stored) {
                            Ok(settled) => {
                                assumed = true;
                                Ok(settled)
                            }
                            Err(reason) => {
                                refusal = Some(reason.text());
                                Err(unresolved)
                            }
                        }
                    })
                });
                // `swapJCS` exchanges the references and placements of the two
                // slots; each slot keeps its offset and detach flag, and an
                // attached slot's placement is rebuilt with its own offset.
                let placed = match classified {
                    Some(Ok((true, _))) => [second, first],
                    _ => [first, second],
                };
                let mut native_options = NativeOptions::new();
                let connectors = [
                    ("1", first, placed[0], detached[0]),
                    ("2", second, placed[1], detached[1]),
                ]
                .map(|(index, slot, placed, detached)| {
                    let reference = placed.reference.as_ref()?;
                    if !detached {
                        return products.connector(
                            definition,
                            reference,
                            reslotted(placed.placement, placed.offset, slot.offset),
                            slot.offset,
                        );
                    }
                    let offset = (slot.offset.transform() != Transform::identity())
                        .then(|| owned(&format!("Offset{index}")))
                        .flatten()
                        .and_then(crate::placement::placement_values);
                    let (connector, options) = products.detached(
                        definition,
                        reference,
                        placed.placement,
                        index,
                        offset,
                    )?;
                    native_options.extend(options);
                    Some(connector)
                });
                let [Some(first), Some(second)] = connectors else {
                    losses.push(FreecadLossCode::FeatureJointUnresolved.note(format!(
                        "joint {} names no object for a connector; the joint stays in its \
                         native record",
                        record.object()
                    )));
                    continue;
                };
                let Ok(id) = FeatureId::mint(crate::native::model_id(
                    "joint",
                    record.object(),
                    "constraint",
                )) else {
                    losses.push(FreecadLossCode::FeatureJointUnresolved.note(format!(
                        "joint {} has an object name that mints no feature id; the joint \
                         stays in its native record",
                        record.object()
                    )));
                    continue;
                };
                let driven = driven(held);
                let minted = by_id
                    .get(record.object())
                    .map(|object| mint(object, &id, held, record.parameters()))
                    .unwrap_or_default();
                let bindings = minted
                    .iter()
                    .map(|parameter| (parameter.name.as_str(), &parameter.id))
                    .collect::<BTreeMap<_, _>>();
                let Some((joint, charge, bound)) = joint(
                    kind.as_str(),
                    record.parameters(),
                    &bindings,
                    [first, second],
                    native_options,
                    float_distance,
                    classified.map(|classified| classified.map(|(_, form)| form)),
                ) else {
                    losses.push(FreecadLossCode::FeatureJointUnresolved.note(format!(
                        "joint {} stores a blank joint type; the joint stays in its native \
                         record",
                        record.object()
                    )));
                    continue;
                };
                let (stated, unstated) = driven
                    .iter()
                    .filter(|name| !bound.contains(*name))
                    .map(String::as_str)
                    .partition::<Vec<_>, _>(|name| {
                        CONNECTOR_PROPERTIES.contains(name)
                            || record
                                .parameters()
                                .iter()
                                .any(|(stored, _)| stored == *name)
                    });
                if !stated.is_empty() {
                    losses.push(FreecadLossCode::FeatureJointValueUnbound.note(format!(
                        "joint {} states {} with values that bind no parameter, although an \
                         ExpressionEngine entry drives them; each states its stored value or one \
                         derived from it",
                        record.object(),
                        stated.join(", ")
                    )));
                }
                if !unstated.is_empty() {
                    losses.push(FreecadLossCode::FeatureJointValueUnbound.note(format!(
                        "joint {} has ExpressionEngine entries on {}, which the joint does not \
                         state; they stay in the joint's native ExpressionEngine record",
                        record.object(),
                        unstated.join(", ")
                    )));
                }
                joints.parameters.extend(minted);
                match charge {
                    Some(code @ FreecadLossCode::FeatureJointDistanceUnresolved) => {
                        losses.push(code.note(match refusal {
                            Some(reason) => format!(
                                "distance joint {} names an element whose shape is in another \
                                 document or is not decoded, and {reason}; its distance stays \
                                 the native option fcstd:Distance",
                                record.object()
                            ),
                            None => format!(
                                "distance joint {} has a distance and radii with no finite sum; \
                                 its distance stays the native option fcstd:Distance",
                                record.object()
                            ),
                        }));
                    }
                    Some(code) => losses.push(code.note(format!(
                        "distance joint {} states a negative separation of two points, which \
                         the solver cannot satisfy; it stays the native option fcstd:Distance",
                        record.object()
                    ))),
                    None if assumed => {
                        losses.push(FreecadLossCode::FeatureJointDistanceFormAssumed.note(
                            format!(
                                "distance joint {} names an element whose shape is in another \
                                 document or is not decoded; the joint has the one form that the \
                                 element types allow at the saved positions, with the radius that \
                                 the positions give a cylinder",
                                record.object()
                            ),
                        ));
                    }
                    None => {}
                }
                for connector in &joint.connectors {
                    // A path from the document starts at an assembly that the
                    // solver does not move.
                    let path = assembly_of.and_then(|_| connector.component_path());
                    if let Some(whole) = path.and_then(|path| products.whole(path)) {
                        joints.occurrences.entry(whole).or_default().flexible = Some(false);
                    }
                }
                let member = Member::Feature(id.clone());
                match products.group_of(record.object()) {
                    Some(group) => {
                        grouped.entry(group).or_default().insert(member);
                    }
                    None => {
                        joints.loose.insert(member);
                    }
                }
                joints.features.push(Feature {
                    name: source.label(record.object()),
                    suppressed: record.parameters().suppressed().map(Dimension::Literal),
                    component: (definition != root
                        && spanned.len() > 1
                        && spanned.contains(definition.as_str()))
                    .then(|| definition.clone()),
                    native_ref: native_record_id(record.object().to_owned()),
                    ..Feature::new(
                        id,
                        FeatureDefinition::new(FeatureOperation::Joint(Box::new(joint))),
                    )
                });
            }
        }
    }
    for (group, members) in grouped {
        let Ok(id) = ContainerId::mint(format!(
            "fcstd:design:container#{}",
            crate::native::id_key(group)
        )) else {
            joints.loose.extend(members);
            continue;
        };
        joints.groups.push(Container::Unordered {
            name: source.label(group),
            id,
            kind: UnorderedKind::Group,
            members,
        });
    }
    joints
}

fn joint(
    label: &str,
    parameters: &JointParameters,
    bindings: &BTreeMap<&str, &ParameterId>,
    mut connectors: [JointConnector; 2],
    mut native_options: NativeOptions,
    float_distance: bool,
    classified: Option<Result<distance::Form, distance::Unresolved>>,
) -> Option<(Joint, Option<FreecadLossCode>, BTreeSet<String>)> {
    let family = label.to_ascii_lowercase();
    let mut charge = None;
    let old_angle = family == "angle" && float_distance;
    let mut read = Read {
        parameters,
        bindings,
        bound: BTreeSet::new(),
        derived: BTreeSet::new(),
        used: BTreeSet::from(["Suppressed", "Activated"]),
        degrees: if old_angle {
            &["Angle", "AngleMin", "AngleMax", "Distance"]
        } else {
            &["Angle", "AngleMin", "AngleMax"]
        },
    };
    let motion = |motion, limits| JointKind::Motion {
        motion,
        axes: None,
        offset: JointOffset::new(),
        limits,
        drives: Vec::new(),
    };
    let coupling = |coupling| JointKind::Coupling {
        coupling,
        joints: None,
    };
    let mut alignment = matches!(
        family.as_str(),
        "fixed" | "revolute" | "cylindrical" | "slider" | "parallel"
    )
    .then_some(Alignment::Nearest);
    let kind = match family.as_str() {
        "fixed" => motion(JointMotion::Rigid, Vec::new()),
        "revolute" => motion(
            JointMotion::Revolute { axis: FrameAxis::Z },
            read.rotation().into_iter().collect(),
        ),
        "cylindrical" => motion(
            JointMotion::Cylindrical { axis: FrameAxis::Z },
            read.rotation()
                .into_iter()
                .chain(read.translation())
                .collect(),
        ),
        "slider" => motion(
            JointMotion::Slider { axis: FrameAxis::Z },
            read.translation().into_iter().collect(),
        ),
        "ball" => motion(JointMotion::Ball, Vec::new()),
        "distance" => {
            let stored = parameters.scalar_value("Distance").map(FiniteReal::get);
            let restated = classified
                .unwrap_or(Err(distance::Unresolved))
                .map_err(|_| FreecadLossCode::FeatureJointDistanceUnresolved)
                .and_then(|form| {
                    distance::restatement(
                        form,
                        stored.unwrap_or(0.0),
                        bindings.get("Distance").copied(),
                    )
                });
            match restated {
                Ok(restatement) => {
                    if restatement.exact {
                        read.used.insert("Distance");
                        if bindings.contains_key("Distance") {
                            read.bound.insert("Distance".to_owned());
                        }
                    } else {
                        read.derived.insert("Distance");
                    }
                    let [first, second] = connectors;
                    let [first_shape, second_shape] = restatement.shapes;
                    connectors = [
                        distance::connector(first, first_shape),
                        distance::connector(second, second_shape),
                    ];
                    if restatement.reversed {
                        connectors.reverse();
                    }
                    alignment = restatement.alignment;
                    if restatement.parallel {
                        native_options.extend(
                            key("parallelAxes")
                                .map(|key| (key, NativeOption::Bool(Dimension::Literal(true)))),
                        );
                    }
                    restatement.kind
                }
                Err(code) => {
                    charge = Some(code);
                    read.used.insert("Distance");
                    if let Some((key, length)) = key("Distance").zip(stored.and_then(Length::new)) {
                        native_options
                            .insert(key, NativeOption::Length(read.bind("Distance", length)));
                    }
                    JointKind::Distance {
                        distance: None,
                        limits: None,
                    }
                }
            }
        }
        "parallel" => JointKind::Parallel,
        "perpendicular" => JointKind::Perpendicular,
        "angle" => {
            let name = if old_angle { "Distance" } else { "Angle" };
            match parameters.scalar_value(name) {
                Some(angle) if (angle.get().to_radians().abs() % TAU) < CONFUSION => {
                    alignment = Some(Alignment::Nearest);
                    read.derived.insert(name);
                    JointKind::Parallel
                }
                _ => JointKind::Angle {
                    angle: read.magnitude(name),
                    limits: None,
                },
            }
        }
        "rackpinion" => coupling(Coupling::RackPinion {
            ratio: None,
            pitch_radius: read.length("Distance"),
        }),
        "screw" => coupling(Coupling::Screw {
            pitch: read.length("Distance"),
        }),
        "gears" => coupling(Coupling::Gear {
            ratio: None,
            radii: [read.length("Distance"), read.length("Distance2")],
        }),
        "belt" => coupling(Coupling::Belt {
            ratio: None,
            radii: [read.length("Distance"), read.length("Distance2")],
        }),
        _ => JointKind::Native(NonBlankString::new(label.to_owned())?),
    };
    let rest = read.rest();
    let bound = read
        .bound
        .into_iter()
        .filter(|name| !read.derived.contains(name.as_str()))
        .collect();
    let source_settings = if matches!(kind, JointKind::Native(_)) {
        native_options.extend(rest);
        NativeOptions::new()
    } else {
        rest
    };
    Some((
        Joint {
            alignment,
            native_options,
            source_settings,
            ..Joint::new(connectors, kind)
        },
        charge,
        bound,
    ))
}

const CONNECTOR_PROPERTIES: [&str; 7] = [
    "JointType",
    "Reference1",
    "Reference2",
    "Placement1",
    "Placement2",
    "Offset1",
    "Offset2",
];

fn driven(held: &[&PropertyRecord]) -> BTreeSet<String> {
    held.iter()
        .filter(|property| property.name == "ExpressionEngine")
        .flat_map(|engine| engine.bindings())
        .filter_map(|binding| binding.path.split('.').next())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The parameter, owned by joint feature `owner`, of each length and angle
/// property of joint object `object` that an `ExpressionEngine` entry
/// binds, as `FreeCAD` features mint theirs (§5.12, Minted parameters).
fn mint(
    object: &ObjectRecord,
    owner: &FeatureId,
    held: &[&PropertyRecord],
    parameters: &JointParameters,
) -> Vec<StoredParameter> {
    held.iter()
        .copied()
        .filter(|property| {
            crate::native::joint::ParameterKind::of(&property.name).is_some_and(|kind| {
                matches!(
                    kind,
                    crate::native::joint::ParameterKind::Length
                        | crate::native::joint::ParameterKind::Angle
                )
            }) && matches!(
                property.type_name.as_str(),
                "App::PropertyLength" | "App::PropertyAngle"
            )
        })
        .filter_map(|property| {
            let (engine, expression) = crate::design::expression_binding(held, &property.name)?;
            let value = parameters.scalar_value(&property.name)?;
            crate::design::property_parameter(
                object,
                owner.clone(),
                property,
                value,
                expression,
                Some(engine.as_str()),
            )
            .ok()
        })
        .collect()
}

fn reslotted(placement: FiniteFrame, from: FiniteFrame, to: FiniteFrame) -> FiniteFrame {
    if from == to {
        return placement;
    }
    from.transform()
        .try_inverse_affine()
        .and_then(|inverse| placement.transform().compose(inverse))
        .and_then(|base| base.compose(to.transform()))
        .ok()
        .and_then(|frame| FiniteFrame::try_from(frame.rows()).ok())
        .unwrap_or(placement)
}

use crate::native::CONFUSION_MM as CONFUSION;

fn key(name: &str) -> Option<CodecName> {
    CodecName::new(&cadmpeg_ir::codec_id!("fcstd"), name)
}

struct Read<'a> {
    parameters: &'a JointParameters,
    bindings: &'a BTreeMap<&'a str, &'a ParameterId>,
    bound: BTreeSet<String>,
    derived: BTreeSet<&'static str>,
    used: BTreeSet<&'static str>,
    degrees: &'static [&'static str],
}

impl Read<'_> {
    fn bind<T>(&mut self, name: &str, value: T) -> Dimension<T> {
        match self.bindings.get(name) {
            Some(parameter) => {
                self.bound.insert(name.to_owned());
                Dimension::Parameter((*parameter).clone())
            }
            None => Dimension::Literal(value),
        }
    }

    fn length(&mut self, name: &'static str) -> Option<Dimension<Length>> {
        let value = Length::new(self.parameters.scalar_value(name)?.get())?;
        self.used.insert(name);
        Some(self.bind(name, value))
    }

    fn magnitude(&mut self, name: &'static str) -> Option<Dimension<Angle>> {
        let stored = self.parameters.scalar_value(name)?.get();
        let value = Angle::new(crate::joint::solved_angle(stored))?;
        if (0.0..=180.0).contains(&stored) {
            self.used.insert(name);
            return Some(self.bind(name, value));
        }
        self.derived.insert(name);
        Some(Dimension::Literal(value))
    }

    fn range<Q: Copy + PartialOrd>(
        &mut self,
        names: [(&'static str, &'static str); 2],
        value: impl Fn(f64) -> Option<Q>,
    ) -> Option<Bounds<Q>> {
        let mut limits = names.map(|(name, enable)| {
            if self.parameters.bool_value(enable) != Some(true) {
                return None;
            }
            let value = value(self.parameters.scalar_value(name)?.get())?;
            self.used.extend([name, enable]);
            Some((name, value))
        });
        if let [Some((_, min)), Some((_, max))] = limits {
            if min > max {
                limits.reverse();
            }
        }
        let [min, max] = limits.map(|limit| limit.map(|(name, value)| self.bind(name, value)));
        (min.is_some() || max.is_some()).then_some(Bounds {
            min,
            max,
            ..Bounds::new()
        })
    }

    fn rotation(&mut self) -> Option<AxisLimits> {
        let limits = self.range(
            [
                ("AngleMin", "EnableAngleMin"),
                ("AngleMax", "EnableAngleMax"),
            ],
            |degrees| Angle::new(degrees.to_radians()),
        )?;
        Some(AxisLimits::Rotation {
            axis: FrameAxis::Z,
            limits: Some(limits),
            rest: None,
        })
    }

    fn translation(&mut self) -> Option<AxisLimits> {
        let limits = self.range(
            [
                ("LengthMin", "EnableLengthMin"),
                ("LengthMax", "EnableLengthMax"),
            ],
            Length::new,
        )?;
        Some(AxisLimits::Translation {
            axis: FrameAxis::Z,
            limits: Some(limits),
            rest: None,
        })
    }

    fn rest(&mut self) -> NativeOptions {
        let parameters = self.parameters;
        let unused = parameters
            .iter()
            .filter(|(name, _)| !self.used.contains(name))
            .collect::<Vec<_>>();
        unused
            .into_iter()
            .filter_map(|(name, parameter)| {
                let option = match parameter {
                    JointParameter::Scalar { value, .. } if self.degrees.contains(&name) => {
                        NativeOption::Angle(self.bind(name, Angle::new(value.get().to_radians())?))
                    }
                    JointParameter::Scalar { value, .. } => {
                        NativeOption::Length(self.bind(name, Length::new(value.get())?))
                    }
                    JointParameter::Boolean { value, .. } => {
                        NativeOption::Bool(Dimension::Literal(*value))
                    }
                    JointParameter::Native { raw } => {
                        NativeOption::Text(Dimension::Literal(NonBlankString::new(raw.clone())?))
                    }
                };
                Some((key(name)?, option))
            })
            .collect()
    }
}

struct Products<'a> {
    definitions: HashMap<&'a ProductDefinitionId, &'a ProductDefinition>,
    native: HashMap<&'a str, &'a ProductDefinitionId>,
    placements: Placements<'a>,
    primary: HashMap<&'a str, Vec<&'a Occurrence>>,
    children: HashMap<(&'a ProductDefinitionId, &'a str), Vec<&'a Occurrence>>,
    names: HashMap<&'a str, &'a str>,
    ids: HashMap<&'a str, &'a str>,
    owners: HashMap<&'a str, &'a str>,
    joint_groups: BTreeSet<&'a str>,
    occurrences: HashMap<&'a OccurrenceId, &'a Occurrence>,
    /// The objects whose members the solver moves apart.
    groups: BTreeSet<&'a str>,
    /// The link array of each element object, and the index of the element.
    elements: HashMap<&'a str, (&'a str, usize)>,
}

impl<'a> Products<'a> {
    fn of(ir: &'a CadIr, objects: &'a [ObjectRecord], properties: &'a [PropertyRecord]) -> Self {
        let owners_kind = objects
            .iter()
            .filter(|object| {
                matches!(
                    object.type_name.as_str(),
                    "Assembly::AssemblyObject" | "Assembly::AssemblyLink" | "Assembly::JointGroup"
                )
            })
            .map(|object| (object.id().as_str(), object.type_name.as_str()))
            .collect::<HashMap<_, _>>();
        let mut owners = HashMap::new();
        for property in properties
            .iter()
            .filter(|property| property.name == "Group")
            .filter(|property| owners_kind.contains_key(property.owner.as_str()))
        {
            for object in property
                .links()
                .iter()
                .flatten()
                .filter_map(LinkTarget::object)
            {
                owners.entry(object).or_insert(property.owner.as_str());
            }
        }
        let arrays = properties
            .iter()
            .filter(|property| property.name == "ElementList");
        let elements = arrays
            .flat_map(|property| {
                let listed = property.links().iter().flatten().enumerate();
                listed.filter_map(|(index, element)| {
                    Some((element.object()?, (property.owner.as_str(), index)))
                })
            })
            .collect();
        let flexible: BTreeSet<&str> = properties
            .iter()
            .filter(|property| property.name == "Rigid" && property.sole_flag() == Some(false))
            .map(|property| property.owner.as_str())
            .collect();
        let mut definitions = HashMap::new();
        let mut native = HashMap::new();
        let mut primary = HashMap::<_, Vec<_>>::new();
        let mut children = HashMap::<_, Vec<_>>::new();
        let mut occurrences = HashMap::new();
        for o in &ir.model.occurrences {
            occurrences.entry(&o.id).or_insert(o);
            if !crate::product::is_listing_copy(o.id.as_str()) {
                if let Some(id) = &o.native_ref {
                    primary.entry(id.as_str()).or_default().push(o);
                }
            }
        }
        let mut copies = BTreeSet::new();
        for d in &ir.model.product_definitions {
            definitions.entry(&d.id).or_insert(d);
            if let Some(id) = &d.native_ref {
                native.entry(id.as_str()).or_insert(&d.id);
            }
            for id in &d.occurrences {
                if let Some(&o) = occurrences.get(id) {
                    if let Some(key) = &o.native_ref {
                        if d.native_ref.as_ref() == Some(key) {
                            copies.insert(id);
                        }
                        children.entry((&d.id, key.as_str())).or_default().push(o);
                    }
                }
            }
        }
        for occurrences in primary.values_mut() {
            occurrences.retain(|occurrence| !copies.contains(&occurrence.id));
        }
        Self {
            definitions,
            native,
            placements: Placements::new(
                &ir.model.product_definitions,
                ir.model
                    .occurrences
                    .iter()
                    .filter(|o| !crate::product::is_listing_copy(o.id.as_str())),
            ),
            primary,
            children,
            names: objects
                .iter()
                .map(|object| (object.id().as_str(), object.name().as_str()))
                .collect(),
            ids: objects
                .iter()
                .map(|object| (object.name().as_str(), object.id().as_str()))
                .collect(),
            owners,
            occurrences,
            elements,
            groups: objects
                .iter()
                .map(|object| (object.id().as_str(), object.type_name.as_str()))
                .filter(|(object, kind)| match *kind {
                    "Assembly::AssemblyLink" => flexible.contains(object),
                    kind => matches!(kind, "App::LinkGroup" | "App::DocumentObjectGroup"),
                })
                .map(|(object, _)| object)
                .collect(),
            joint_groups: owners_kind
                .into_iter()
                .filter(|(_, kind)| *kind == "Assembly::JointGroup")
                .map(|(object, _)| object)
                .collect(),
        }
    }

    /// The occurrence on `path` that the solver moves with all that it holds:
    /// the first one that is no group. `None` where the path ends at it.
    fn whole(&self, path: &OccurrencePath) -> Option<OccurrenceId> {
        let (_, holders) = path.0.split_last()?;
        let mut holders = holders
            .iter()
            .filter_map(|step| step.occurrence.occurrence_id());
        let moves = holders.find(|id| {
            let occurrence = self.occurrences.get(id);
            let shown = occurrence.and_then(|occurrence| {
                let prototype = self.definitions.get(&occurrence.prototype)?;
                Some([&occurrence.native_ref, &prototype.native_ref])
            });
            let mut objects = shown.into_iter().flatten().flatten();
            !objects.any(|object| self.groups.contains(object.as_str()))
        })?;
        Some(moves.clone())
    }

    fn group_of(&self, object: &str) -> Option<&'a str> {
        self.owners
            .get(object)
            .copied()
            .filter(|owner| self.joint_groups.contains(owner))
    }

    fn definition(&self, object: &str) -> Option<&'a ProductDefinitionId> {
        let owner = self.owners.get(object)?;
        let assembly = match self.group_of(object) {
            Some(group) => self.owners.get(group)?,
            None => owner,
        };
        self.native.get(*assembly).copied()
    }

    fn sole<'o>(
        object: &str,
        candidates: impl Iterator<Item = &'o Occurrence>,
    ) -> Option<&'o Occurrence> {
        let matches = candidates
            .filter(|occurrence| {
                occurrence
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(object)
            })
            .collect::<Vec<_>>();
        if let [occurrence] = matches.as_slice() {
            return Some(*occurrence);
        }
        let container = crate::native::model_id("occurrence", object, "container");
        let mut placed = matches
            .into_iter()
            .filter(|occurrence| occurrence.id.as_str() != container);
        let occurrence = placed.next()?;
        placed.next().is_none().then_some(occurrence)
    }

    /// The one occurrence that shows `object` among those that `showing` gives
    /// for an object, and the rest of `sub`. An element of a link array is named
    /// by itself, or by the array and by the name or the index of the element in
    /// `sub`.
    fn shown<'s>(
        &'s self,
        object: &'s str,
        sub: &'s str,
        showing: impl Fn(&'s str) -> &'s [&'a Occurrence],
    ) -> Option<(&'a Occurrence, &'s str)> {
        if let Some(only) = Self::sole(object, showing(object).iter().copied()) {
            return Some((only, sub));
        }
        let (array, index, rest) = match self.elements.get(object) {
            Some(&(array, index)) => (array, index, sub),
            None => {
                let (segment, rest) = sub.split_once('.').unwrap_or((sub, ""));
                let element = self.ids.get(segment).and_then(|id| self.elements.get(id));
                let index = match element {
                    Some(&(array, index)) => (array == object).then_some(index)?,
                    None => segment.parse().ok()?,
                };
                (object, index, rest)
            }
        };
        let id = crate::native::model_id("occurrence", array, index.to_string());
        let mut placed = showing(array).iter().copied();
        let element = placed.find(|occurrence| occurrence.id.as_str() == id)?;
        Some((element, rest))
    }

    fn route<'s>(
        &'s self,
        root: &'s ProductDefinitionId,
        object: &'s str,
        sub: &'s str,
    ) -> Option<(Vec<&'s Occurrence>, &'s str)> {
        let own = self
            .definitions
            .get(root)
            .and_then(|d| d.native_ref.as_ref())
            .is_some_and(|id| id.as_str() == object);
        let mut rest = sub;
        let mut path: Vec<&'s Occurrence> = if own {
            Vec::new()
        } else {
            let showing = |object: &'s str| self.primary.get(object).map_or(&[][..], Vec::as_slice);
            let (occurrence, tail) = self.shown(object, sub, showing)?;
            rest = tail;
            self.placements
                .path_to(occurrence, |owner| owner.id == *root, sole)?
        };
        while let Some((segment, tail)) = rest.split_once('.') {
            let prototype = path.last().map_or(root, |last| &last.prototype);
            let showing = |object: &'s str| {
                let children = self.children.get(&(prototype, object));
                children.map_or(&[][..], Vec::as_slice)
            };
            let Some((next, tail)) = self
                .ids
                .get(segment)
                .and_then(|segment| self.shown(segment, tail, showing))
            else {
                break;
            };
            path.push(next);
            rest = tail;
        }
        Some((path, rest))
    }

    fn resolve(
        &self,
        root: &ProductDefinitionId,
        object: &str,
        sub: &str,
    ) -> (Vec<OccurrenceId>, String) {
        let Some((path, element)) = self.route(root, object, sub) else {
            let name = self.names.get(object).copied().unwrap_or(object);
            let element = if sub.is_empty() {
                name.to_owned()
            } else {
                format!("{name}.{sub}")
            };
            return (Vec::new(), element);
        };
        (
            path.into_iter()
                .map(|occurrence| occurrence.id.clone())
                .collect(),
            element.to_owned(),
        )
    }

    fn pose(&self, root: &ProductDefinitionId, reference: &LinkTarget) -> Option<Transform> {
        if reference.document().is_some() {
            return None;
        }
        let sub = reference
            .subelements()
            .first()
            .map(String::as_str)
            .unwrap_or_default();
        let (path, _) = self.route(root, reference.object()?, sub)?;
        if path.is_empty() {
            return None;
        }
        path.into_iter()
            .try_fold(Transform::identity(), |pose, occurrence| {
                pose.compose(occurrence.transform?).ok()
            })
            .filter(Transform::is_proper_rigid)
    }

    fn saved(
        &self,
        root: &ProductDefinitionId,
        connectors: [&JointConnectorRecord; 2],
        detached: [bool; 2],
    ) -> Option<saved::Frames> {
        let [first, second] = connectors;
        let first_pose = self.pose(root, first.reference.as_ref()?)?;
        let second_pose = self.pose(root, second.reference.as_ref()?)?;
        let frame = |pose: Transform, placed: &JointConnectorRecord, slot: usize| {
            let placement = if detached[slot] {
                placed.placement
            } else {
                reslotted(placed.placement, placed.offset, connectors[slot].offset)
            };
            pose.compose(placement.transform()).ok()
        };
        Some(saved::Frames {
            stored: [frame(first_pose, first, 0)?, frame(second_pose, second, 1)?],
            exchanged: [frame(second_pose, second, 0)?, frame(first_pose, first, 1)?],
            symmetric: detached[0] == detached[1] && (detached[0] || first.offset == second.offset),
        })
    }

    fn connector(
        &self,
        root: &ProductDefinitionId,
        reference: &LinkTarget,
        placement: FiniteFrame,
        offset: FiniteFrame,
    ) -> Option<JointConnector> {
        let object = reference.object()?;
        let subs = reference
            .subelements()
            .iter()
            .map(String::as_str)
            .filter(|sub| !sub.is_empty())
            .collect::<Vec<_>>();
        let subs = if subs.is_empty() { vec![""] } else { subs };
        let mut picks = Vec::<Picked>::new();
        for sub in subs {
            let (path, element) = match reference.document() {
                Some(document) => {
                    let element = if sub.is_empty() {
                        format!("{}#{object}", document.as_str())
                    } else {
                        format!("{}#{object}.{sub}", document.as_str())
                    };
                    (Vec::new(), element)
                }
                None => self.resolve(root, object, sub),
            };
            let pick = pick(path, element);
            if !picks.contains(&pick) {
                picks.push(pick);
            }
        }
        Some(frame(picks, offset.transform(), placement))
    }

    /// The connector of reference `reference` that the source detaches from
    /// it (`DetachN`): a pick of the occurrence the reference names, moved by
    /// its stored frame `placement` (§6.7, Frames). Each element the
    /// reference names is the native option `fcstd:Reference<index>.sub<i>`,
    /// and each of the components `offset` of its inert offset the native
    /// option `fcstd:Offset<index>.<component>`. `None` where the reference
    /// names no object.
    fn detached(
        &self,
        root: &ProductDefinitionId,
        reference: &LinkTarget,
        placement: FiniteFrame,
        index: &str,
        offset: Option<[FiniteReal; 7]>,
    ) -> Option<(JointConnector, NativeOptions)> {
        let object = reference.object()?;
        let subs = reference
            .subelements()
            .iter()
            .map(String::as_str)
            .filter(|sub| !sub.is_empty())
            .collect::<Vec<_>>();
        let (path, element) = match reference.document() {
            Some(document) => (Vec::new(), format!("{}#{object}", document.as_str())),
            None => {
                let (path, _) =
                    self.resolve(root, object, subs.first().copied().unwrap_or_default());
                if path.is_empty() {
                    self.resolve(root, object, "")
                } else {
                    (path, String::new())
                }
            }
        };
        let mut options = NativeOptions::new();
        for (position, sub) in subs.into_iter().enumerate() {
            if let (Some(key), Some(text)) = (
                key(&format!("Reference{index}.sub{position}")),
                NonBlankString::new(sub.to_owned()),
            ) {
                options.insert(key, NativeOption::Text(Dimension::Literal(text)));
            }
        }
        let components = ["px", "py", "pz", "qx", "qy", "qz", "qw"];
        for (component, value) in components.into_iter().zip(offset.into_iter().flatten()) {
            if let Some(key) = key(&format!("Offset{index}.{component}")) {
                options.insert(key, NativeOption::Real(Dimension::Literal(value)));
            }
        }
        Some((
            frame(vec![pick(path, element)], placement.transform(), placement),
            options,
        ))
    }
}

pub(super) fn pick(path: Vec<OccurrenceId>, element: String) -> Picked {
    let context = (!path.is_empty()).then(|| PickContext::Occurrence(path.into_iter().collect()));
    match crate::facts::native_name(element) {
        None => Picked {
            context,
            ..Picked::new(PickTarget::Component)
        },
        native => Picked {
            context,
            native,
            ..Picked::new(PickTarget::Native { within: None })
        },
    }
}

fn frame(picks: Vec<Picked>, step: Transform, placement: FiniteFrame) -> JointConnector {
    let whole = picks
        .iter()
        .all(|pick| matches!(pick.target, PickTarget::Component));
    let input = match Selection::named(Anchor::Current, picks).ok() {
        Some(components) if whole => ConstructionInput::coincident(components),
        elements => ConstructionInput {
            role: None,
            reference: elements.map(InputReference::Picks),
            value: None,
            reversed: None,
        },
    };
    JointConnector::Frame(Construction {
        inputs: vec![input],
        after: (step != Transform::identity())
            .then_some(PostStep::Fixed(step))
            .into_iter()
            .collect(),
        resolved: super::frame_value(placement),
        ..Construction::default()
    })
}
