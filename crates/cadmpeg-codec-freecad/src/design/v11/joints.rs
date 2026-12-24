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
    Construction, ConstructionInput, FrameAxis, InputReference, InputRole, PostStep, Relation,
    Subject,
};
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::shared::{
    Alignment, AxisLimits, Bounds, Coupling, Joint, JointConnector, JointKind, JointMotion,
    JointOffset,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::OccurrenceDesign;
use cadmpeg_ir::design::selection::{
    Anchor, Members, OccurrencePath, PathStep, PickContext, PickTarget, Picked, Picks, Selection,
    StepRef,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::transform::Transform;

use crate::loss::FreecadLossCode;
use crate::native::frame::FiniteFrame;
use crate::native::joint::{JointBody, JointConnectorRecord, JointParameter, JointParameters};
use crate::native::{LinkTarget, ObjectRecord, PropertyRecord};

mod distance;
mod saved;

/// The joint records of a document as design records.
pub(super) struct Joints {
    /// One `Joint` feature for each paired joint.
    pub(super) features: Vec<Feature>,
    /// One unordered `Group` for each `JointGroup` that lists a joint feature.
    pub(super) groups: Vec<Container>,
    /// The joint features no `JointGroup` lists.
    pub(super) loose: BTreeSet<Member>,
    /// The occurrences a grounded joint fixes.
    pub(super) grounded: BTreeMap<OccurrenceId, OccurrenceDesign>,
    /// One parameter, owned by the joint feature, for each length or angle
    /// property of a joint that an `ExpressionEngine` entry drives.
    pub(super) parameters: Vec<StoredParameter>,
}

/// The design records of the joint records of `assembly` in the scope of
/// definition `root`. A joint whose operand the scope cannot name is stated by
/// no record, with a loss in `losses`.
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
    let mut shapes = None;
    let mut joints = Joints {
        features: Vec::new(),
        groups: Vec::new(),
        loose: BTreeSet::new(),
        grounded: BTreeMap::new(),
        parameters: Vec::new(),
    };
    let by_id = objects
        .iter()
        .map(|object| (object.id().as_str(), object))
        .collect::<HashMap<_, _>>();
    let mut grouped = BTreeMap::<&str, BTreeSet<Member>>::new();
    let mut by_owner = std::collections::HashMap::<_, Vec<_>>::new();
    for property in properties {
        by_owner
            .entry(property.owner.as_str())
            .or_default()
            .push(property);
    }
    for record in assembly.joints {
        let definition = products.definition(record.object()).unwrap_or(root);
        match &record.body {
            JointBody::Grounded { reference, .. } => {
                let occurrence = reference
                    .as_ref()
                    .filter(|reference| reference.document().is_none())
                    .and_then(LinkTarget::object)
                    .and_then(|object| products.resolve(definition, object, "").0.pop());
                match occurrence {
                    Some(occurrence) => {
                        joints.grounded.insert(
                            occurrence,
                            OccurrenceDesign {
                                configuration: None,
                                arrangements: Vec::new(),
                                grounded: Some(true),
                                flexible: None,
                                parameters: BTreeMap::new(),
                            },
                        );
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
                let owned =
                    |name: &str| held.iter().copied().find(|property| property.name == name);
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
                                 element types allow at the saved positions",
                                record.object()
                            ),
                        ));
                    }
                    None => {}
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
                    unstated: None,
                    id,
                    name: source.label(record.object()),
                    suppressed: record.parameters().suppressed().map(Dimension::Literal),
                    definition: FeatureDefinition {
                        operation: FeatureOperation::Joint(Box::new(joint)),
                        assembly: None,
                        refine: None,
                        fuzzy_tolerance: None,
                    },
                    placement: None,
                    component: (definition != root).then(|| definition.clone()),
                    driven_by: None,
                    native_ref: native_record_id(record.object().to_owned()),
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

/// The joint of family `label` with parameters `parameters` between
/// connectors `connectors`, whose detached connectors keep `native_options`.
/// `bindings` names the parameter of each driven length or angle.
/// `float_distance` states that the joint stores `Distance` as a float, the
/// form in which an Angle joint stores its angle there in degrees.
/// `classified` is the form of a `Distance` joint, whose connectors are
/// already in the order `FreeCAD` solves them. Each parameter the joint does not hold is a source setting
/// under its own name, and a native option of a family the decoder does not
/// read. The code is the loss a `Distance` joint charges, and the set holds
/// each property whose stated value binds its parameter. `None` where the
/// family is blank.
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
        offset: JointOffset {
            x: None,
            y: None,
            z: None,
            angle: None,
        },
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
                    // A restated value other than the stored one leaves the
                    // stored one a source setting.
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
            connectors,
            kind,
            alignment,
            native_options,
            source_settings,
        },
        charge,
        bound,
    ))
}

/// The properties from which a joint states its connectors.
const CONNECTOR_PROPERTIES: [&str; 7] = [
    "JointType",
    "Reference1",
    "Reference2",
    "Placement1",
    "Placement2",
    "Offset1",
    "Offset2",
];

/// The names of the properties that the `ExpressionEngine` of `held`, the
/// properties of one object, drives: the first component of each entry's
/// path.
fn driven(held: &[&PropertyRecord]) -> BTreeSet<String> {
    held.iter()
        .filter(|property| property.name == "ExpressionEngine")
        .flat_map(|engine| engine.values())
        .filter(|value| value.tag == "Expression")
        .filter_map(|value| value.attributes.get("path"))
        .filter_map(|path| path.trim_start_matches('.').split('.').next())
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
            matches!(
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
                Some(engine),
            )
            .ok()
        })
        .collect()
}

/// Frame `placement`, which `FreeCAD` built with offset `from`, rebuilt with
/// offset `to` (`updateJCSPlacements` after `swapJCS`).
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

/// `Precision::Confusion()`, the tolerance of `FreeCAD`'s joint cases: an
/// Angle joint within it of a multiple of a full turn is a parallel joint, and
/// a point-to-point distance below it is a coincidence.
const CONFUSION: f64 = 1e-7;

/// The option key `fcstd:<name>`.
fn key(name: &str) -> Option<CodecName> {
    CodecName::new(&cadmpeg_ir::codec_id!("fcstd"), name)
}

/// The parameters of one joint, with the names a typed field holds.
struct Read<'a> {
    parameters: &'a JointParameters,
    /// The parameter of each driven length and angle.
    bindings: &'a BTreeMap<&'a str, &'a ParameterId>,
    /// The names whose stated value binds their parameter.
    bound: BTreeSet<String>,
    /// The names from which the joint derives a value it states as a
    /// literal.
    derived: BTreeSet<&'static str>,
    used: BTreeSet<&'static str>,
    /// The parameters the joint stores in degrees.
    degrees: &'static [&'static str],
}

impl Read<'_> {
    /// Value `value` of `name`, bound to the parameter of `name` where it
    /// has one.
    fn bind<T>(&mut self, name: &str, value: T) -> Dimension<T> {
        match self.bindings.get(name) {
            Some(parameter) => {
                self.bound.insert(name.to_owned());
                Dimension::Parameter((*parameter).clone())
            }
            None => Dimension::Literal(value),
        }
    }

    /// Length `name`, in millimetres.
    fn length(&mut self, name: &'static str) -> Option<Dimension<Length>> {
        let value = Length::new(self.parameters.scalar_value(name)?.get())?;
        self.used.insert(name);
        Some(self.bind(name, value))
    }

    /// The angle `FreeCAD` solves for from angle `name`, stored in degrees
    /// ([`crate::joint::solved_angle`]). A stored value outside a half turn
    /// stays a parameter the joint does not hold.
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

    /// Bound `name` where flag `enable` is true.
    fn bound(&mut self, name: &'static str, enable: &'static str) -> Option<f64> {
        if self.parameters.bool_value(enable) != Some(true) {
            return None;
        }
        let value = self.parameters.scalar_value(name)?.get();
        self.used.extend([name, enable]);
        Some(value)
    }

    /// The enabled limits of the rotation about z, stored in degrees.
    fn rotation(&mut self) -> Option<AxisLimits> {
        let mut bound = |name, enable| {
            let value = Angle::new(self.bound(name, enable)?.to_radians())?;
            Some(self.bind(name, value))
        };
        let min = bound("AngleMin", "EnableAngleMin");
        let max = bound("AngleMax", "EnableAngleMax");
        (min.is_some() || max.is_some()).then_some(AxisLimits::Rotation {
            axis: FrameAxis::Z,
            limits: Some(Bounds { min, max }),
            rest: None,
        })
    }

    /// The enabled limits of the translation along z, in millimetres.
    fn translation(&mut self) -> Option<AxisLimits> {
        let mut bound = |name, enable| {
            let value = Length::new(self.bound(name, enable)?)?;
            Some(self.bind(name, value))
        };
        let min = bound("LengthMin", "EnableLengthMin");
        let max = bound("LengthMax", "EnableLengthMax");
        (min.is_some() || max.is_some()).then_some(AxisLimits::Translation {
            axis: FrameAxis::Z,
            limits: Some(Bounds { min, max }),
            rest: None,
        })
    }

    /// Each parameter no typed field holds, as an option: an angle in
    /// radians, a length in millimetres, a flag, or the stored text.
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

/// What the joint projection reads from the product structure.
struct Products<'a> {
    definitions: HashMap<&'a ProductDefinitionId, &'a ProductDefinition>,
    native: HashMap<&'a str, &'a ProductDefinitionId>,
    parents: HashMap<&'a OccurrenceId, &'a ProductDefinition>,
    placements: HashMap<&'a ProductDefinitionId, Vec<&'a Occurrence>>,
    primary: HashMap<&'a str, Vec<&'a Occurrence>>,
    children: HashMap<(&'a ProductDefinitionId, &'a str), Vec<&'a Occurrence>>,
    /// The name of each object, by id.
    names: HashMap<&'a str, &'a str>,
    /// The id of each object, by name.
    ids: HashMap<&'a str, &'a str>,
    /// The `Assembly` or `JointGroup` whose `Group` lists each object.
    owners: HashMap<&'a str, &'a str>,
    /// The `JointGroup` objects.
    joint_groups: BTreeSet<&'a str>,
}

impl<'a> Products<'a> {
    fn of(ir: &'a CadIr, objects: &'a [ObjectRecord], properties: &'a [PropertyRecord]) -> Self {
        let owners_kind = objects
            .iter()
            .filter(|object| {
                matches!(
                    object.type_name.as_str(),
                    "Assembly::AssemblyObject" | "Assembly::JointGroup"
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
        let mut definitions = HashMap::new();
        let mut native = HashMap::new();
        let mut parents = HashMap::new();
        let mut placements = HashMap::<_, Vec<_>>::new();
        let mut primary = HashMap::<_, Vec<_>>::new();
        let mut children = HashMap::<_, Vec<_>>::new();
        let mut occurrences = HashMap::new();
        for o in &ir.model.occurrences {
            occurrences.entry(&o.id).or_insert(o);
            if !crate::product::is_listing_copy(o.id.as_str()) {
                placements.entry(&o.prototype).or_default().push(o);
                if let Some(id) = &o.native_ref {
                    primary.entry(id.as_str()).or_default().push(o);
                }
            }
        }
        // A joint that names an array names its own occurrence, not a copy
        // its definition places.
        let mut copies = BTreeSet::new();
        for d in &ir.model.product_definitions {
            definitions.entry(&d.id).or_insert(d);
            if let Some(id) = &d.native_ref {
                native.entry(id.as_str()).or_insert(&d.id);
            }
            for id in &d.occurrences {
                parents.entry(id).or_insert(d);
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
            parents,
            placements,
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
            joint_groups: owners_kind
                .into_iter()
                .filter(|(_, kind)| *kind == "Assembly::JointGroup")
                .map(|(object, _)| object)
                .collect(),
        }
    }

    /// The `JointGroup` that lists object `object`.
    fn group_of(&self, object: &str) -> Option<&'a str> {
        self.owners
            .get(object)
            .copied()
            .filter(|owner| self.joint_groups.contains(owner))
    }

    /// The definition of the `Assembly` that lists joint `object`, directly
    /// or in its `JointGroup`.
    fn definition(&self, object: &str) -> Option<&'a ProductDefinitionId> {
        let owner = self.owners.get(object)?;
        let assembly = match self.group_of(object) {
            Some(group) => self.owners.get(group)?,
            None => owner,
        };
        self.native.get(*assembly).copied()
    }

    /// The one occurrence of object `object` among `candidates`: an
    /// occurrence a link places before a `:container` occurrence.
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

    /// The occurrence path from definition `root` to occurrence `occurrence`.
    fn path_to(
        &self,
        root: &ProductDefinitionId,
        occurrence: &'a Occurrence,
    ) -> Option<Vec<&'a Occurrence>> {
        let mut route = vec![occurrence];
        for _ in 0..=self.parents.len() {
            let last = route.last()?;
            let owner = self.parents.get(&last.id)?;
            if &owner.id == root {
                route.reverse();
                return Some(route);
            }
            let mut placements = self.placements.get(&owner.id)?.iter().copied();
            let placement = placements.next()?;
            if placements.next().is_some() {
                return None;
            }
            route.push(placement);
        }
        None
    }

    /// The occurrences from definition `root` that object `object` and
    /// sub-name `sub` name, with the rest of `sub`, the element. The object of
    /// `root` itself names the empty path. Each leading segment of `sub` that
    /// names an object placed in the prototype reached extends the path.
    /// `None` where the object has no occurrence.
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
        let mut path: Vec<&'s Occurrence> = if own {
            Vec::new()
        } else {
            let occurrence = Self::sole(
                object,
                self.primary.get(object).into_iter().flatten().copied(),
            )?;
            self.path_to(root, occurrence)?
        };
        let mut rest = sub;
        while let Some((segment, tail)) = rest.split_once('.') {
            let prototype = path.last().map_or(root, |last| &last.prototype);
            let Some(next) = self.ids.get(segment).and_then(|segment| {
                let children = self.children.get(&(prototype, *segment))?.iter().copied();
                Self::sole(segment, children)
            }) else {
                break;
            };
            path.push(next);
            rest = tail;
        }
        Some((path, rest))
    }

    /// The occurrence path of [`Self::route`] and the element. An object with
    /// no occurrence names an element of `root` by `object.sub`.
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

    /// The saved placement in definition `root` of the occurrence that
    /// reference `reference` and its first sub-name reach. `None` where they
    /// reach no occurrence or a placement on the path is unread or no rigid
    /// motion.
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

    /// The saved frames of `connectors`, the slots of one joint in definition
    /// `root`, for each order of the references. `detached` holds the detach
    /// flag of each slot.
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

    /// The connector of reference `reference`, whose frame is `placement`
    /// after `offset`, in the coordinates of the definition its picks resolve
    /// in. `None` where the reference names no object.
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

/// The pick of element `element` in the occurrence at `path`, which picks the
/// whole occurrence where `element` is empty.
pub(super) fn pick(path: Vec<OccurrenceId>, element: String) -> Picked {
    let context = (!path.is_empty()).then(|| {
        PickContext::Occurrence(OccurrencePath(
            path.into_iter()
                .map(|occurrence| PathStep {
                    occurrence: StepRef::Occurrence(occurrence),
                    configuration: None,
                })
                .collect(),
        ))
    });
    match NonBlankString::new(element) {
        None => Picked {
            target: PickTarget::Component,
            context,
            native: None,
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        },
        Some(element) => Picked {
            target: PickTarget::Native { within: None },
            context,
            native: Some(NativeName {
                codec: cadmpeg_ir::codec_id!("fcstd"),
                value: NativeNameValue::Text(element),
            }),
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        },
    }
}

/// The frame connector on `picks`, moved by `step`, whose frame is
/// `placement`.
fn frame(picks: Vec<Picked>, step: Transform, placement: FiniteFrame) -> JointConnector {
    let role = picks
        .iter()
        .all(|pick| matches!(pick.target, PickTarget::Component))
        .then_some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        });
    let selection = Members::new(picks).ok().map(|members| Selection {
        at: Anchor::Current,
        picks: Picks::Named(members),
        native: None,
    });
    JointConnector::Frame(Construction {
        inputs: vec![ConstructionInput {
            role,
            reference: selection.map(InputReference::Picks),
            value: None,
            reversed: None,
        }],
        after: (step != Transform::identity())
            .then_some(PostStep::Fixed(step))
            .into_iter()
            .collect(),
        solution: None,
        mode: None,
        resolved: super::frame_value(placement),
        resolved_in: BTreeMap::new(),
    })
}
