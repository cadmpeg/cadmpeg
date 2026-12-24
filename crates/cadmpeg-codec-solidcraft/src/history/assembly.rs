// SPDX-License-Identifier: Apache-2.0
//! Components, occurrences, and joints.
//!
//! The design is its root component, product 0, the definition of the root
//! file. Each other component is a product definition that owns the bodies
//! that were authored in its frame. An occurrence places a component with a
//! rigid transform and belongs to the definition of the component it sits
//! in, in source order. One occurrence stands for each placement, however
//! many times the component that holds it is itself placed. A placement of a
//! component the document does not hold, or one that would make a component
//! contain itself, is not placed. A hidden path of occurrences hides the
//! outermost occurrence, or overrides the nested one.
//!
//! A joint mates a frame of one occurrence to a frame of another. An
//! explicit frame or point snap is a connector frame; a snap on geometry
//! (the centre of a face or of a circular edge) has no frame without
//! evaluating the model, so its joint stays in the retained document. A
//! grounded occurrence is grounded in the design scope.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, FrameAxis, FrameValue, PostStep,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{
    Alignment, AxisLimits, Bounds, Joint, JointConnector, JointKind, JointMotion, JointOffset,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{
    Anchor, OccurrencePath, PathStep, PickContext, PickTarget, StepRef,
};
use cadmpeg_ir::ids::{BodyId, OccurrenceId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::products::{
    ExternalDocument, NestedOverride, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::reference::ReferenceRule;
use cadmpeg_ir::units::UnitVector3;
use serde_json::{Map, Value};

use super::make;
use super::malformed;
use super::sketch::{self, V3};
use crate::loss::SolidcraftLossCode;

/// How far from zero a frame axis may be and still be absent.
const AXIS_EPSILON: f64 = 1.0e-12;
/// How far from 0, 0, 0, 1 the last row of a transform may be.
const AFFINE_EPSILON: f64 = 1.0e-9;

/// What the assembly decode gave.
#[derive(Debug, Default)]
pub(super) struct Outcome {
    /// The losses of the assembly.
    pub(super) losses: Vec<LossNote>,
    /// The joint features, in source order.
    pub(super) joints: Vec<Feature>,
    /// The grounded occurrences.
    pub(super) grounded: BTreeSet<OccurrenceId>,
}

/// One placement of a component.
#[derive(Debug, Clone, Copy)]
struct Placement {
    parent: u64,
    target: u64,
}

/// Whether `from` places `to`, directly or through the components it places.
fn reaches(places: &BTreeMap<u64, BTreeSet<u64>>, from: u64, to: u64) -> bool {
    let mut seen = BTreeSet::new();
    let mut pending = vec![from];
    while let Some(component) = pending.pop() {
        if component == to {
            return true;
        }
        if seen.insert(component) {
            pending.extend(places.get(&component).into_iter().flatten().copied());
        }
    }
    false
}

/// The path from the root definition to the placement `occurrence`, through
/// the first placement of each component above it.
fn path_to(
    parents: &BTreeMap<u64, (u64, u64)>,
    placed: &BTreeMap<u64, Placement>,
    occurrence: u64,
) -> Option<OccurrencePath> {
    let mut steps = vec![occurrence];
    let mut component = placed.get(&occurrence)?.parent;
    while component != 0 {
        let &(above, parent) = parents.get(&component)?;
        steps.push(above);
        component = parent;
    }
    Some(OccurrencePath(
        steps
            .into_iter()
            .rev()
            .map(|step| PathStep {
                occurrence: StepRef::Occurrence(make::occurrence_id(&step.to_string())),
                configuration: None,
            })
            .collect(),
    ))
}

/// The transform of a column-major 4×4 matrix. It is absent where the shape, a
/// value or the last row of the matrix is not that of an affine map.
fn matrix_transform(matrix: &Value) -> Option<Transform> {
    let columns: Vec<Vec<f64>> = matrix
        .as_array()?
        .iter()
        .map(|column| column.as_array()?.iter().map(Value::as_f64).collect())
        .collect::<Option<_>>()?;
    let [x, y, z, t] = columns.as_slice() else {
        return None;
    };
    if [x, y, z, t].iter().any(|column| column.len() != 4)
        || [x[3], y[3], z[3], t[3] - 1.0]
            .iter()
            .any(|v| v.abs() > AFFINE_EPSILON)
    {
        return None;
    }
    Transform::affine([0, 1, 2].map(|row| [x[row], y[row], z[row], t[row]]))
}

fn unit(v: Vector3) -> Option<UnitVector3> {
    (v.norm() > AXIS_EPSILON)
        .then(|| UnitVector3::normalized(v))
        .flatten()
}

/// The connector frame at `origin` whose z axis is `z` and whose x axis is
/// `x` laid square to z, or the axis of [`ReferenceRule::SOLIDCRAFT_AXIS`].
fn frame(origin: V3, z: V3, x: Option<V3>) -> Option<FrameValue> {
    let vector = |[x, y, z]: V3| Vector3::new(x, y, z);
    let z = unit(vector(z))?;
    let x = match x.map(vector).filter(|x| unit(*x).is_some()) {
        Some(x) => unit(z.perpendicular_part(x))?,
        None => ReferenceRule::SOLIDCRAFT_AXIS.direction(z),
    };
    FrameValue::from_axes(make::point3(origin)?, z, x)
}

/// The frame a joint origin's snap names, in component coordinates.
fn snap_frame(origin: &Value) -> Option<FrameValue> {
    let snap = origin.get("snap")?;
    match snap.get("type")?.as_str()? {
        "frame" => frame(
            sketch::numbers3(snap.get("origin"))?,
            sketch::numbers3(snap.get("z"))?,
            sketch::numbers3(snap.get("x")),
        ),
        "point" => frame(
            sketch::numbers3(snap.get("point"))?,
            sketch::numbers3(snap.get("z")).unwrap_or([0.0, 0.0, 1.0]),
            sketch::numbers3(snap.get("x")),
        ),
        _ => None,
    }
}

/// The connector at `snap` in the component at the end of `path`.
fn connector(snap: FrameValue, path: OccurrencePath) -> Option<JointConnector> {
    let mut component = make::picked(PickTarget::Component);
    component.context = Some(PickContext::Occurrence(path));
    let mut reference = make::selection(vec![component])?;
    reference.at = Anchor::Current;
    let (x, y, z) = (
        snap.x_axis.as_raw(),
        snap.y_axis.as_raw(),
        snap.z_axis.as_raw(),
    );
    let origin = snap.origin.get();
    let placed = Transform::affine([
        [x.x, y.x, z.x, origin.x],
        [x.y, y.y, z.y, origin.y],
        [x.z, y.z, z.z, origin.z],
    ])?;
    let input: ConstructionInput = ConstructionInput::coincident(reference);
    Some(JointConnector::Frame(Construction {
        inputs: vec![input],
        after: vec![PostStep::Fixed(placed)],
        resolved: Some(snap),
        ..Construction::default()
    }))
}

/// The kind of a joint record, with its current coordinates as native
/// options; `None` for a kind that has no neutral family.
fn kind(record: &Value) -> Option<(JointKind, NativeOptions)> {
    let value = |index: usize| {
        record
            .get("values")
            .and_then(Value::as_array)
            .and_then(|values| values.get(index))
            .and_then(Value::as_f64)
    };
    let range = |index: usize| -> Option<(f64, f64)> {
        let range = record.get("limits")?.as_array()?.get(index)?.as_array()?;
        let [minimum, maximum] = range.as_slice() else {
            return None;
        };
        let (minimum, maximum) = (minimum.as_f64()?, maximum.as_f64()?);
        (minimum <= maximum).then_some((minimum, maximum))
    };
    let rotation = |index: usize| {
        range(index).and_then(|(minimum, maximum)| {
            Some(AxisLimits::Rotation {
                axis: FrameAxis::Z,
                limits: Some(Bounds {
                    min: Some(make::angle(minimum)?),
                    max: Some(make::angle(maximum)?),
                }),
                rest: None,
            })
        })
    };
    let translation = |index: usize| {
        range(index).and_then(|(minimum, maximum)| {
            Some(AxisLimits::Translation {
                axis: FrameAxis::Z,
                limits: Some(Bounds {
                    min: Some(make::length(minimum)?),
                    max: Some(make::length(maximum)?),
                }),
                rest: None,
            })
        })
    };
    let mut coordinates = NativeOptions::new();
    let mut coordinate = |name: &str, option: Option<NativeOption>| {
        if let (Some(name), Some(option)) = (make::codec_name(name), option) {
            coordinates.insert(name, option);
        }
    };
    let turned = |index: usize| value(index).and_then(make::angle).map(NativeOption::Angle);
    let slid = |index: usize| {
        value(index)
            .and_then(make::length)
            .map(NativeOption::Length)
    };
    let motion = |motion: JointMotion, limits: Vec<AxisLimits>| {
        let number = |key: &str| record.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        let lateral = record
            .get("offset_xy")
            .and_then(Value::as_array)
            .and_then(|xy| Some([xy.first()?.as_f64()?, xy.get(1)?.as_f64()?]))
            .unwrap_or([0.0; 2]);
        Some(JointKind::Motion {
            motion,
            axes: None,
            offset: JointOffset {
                x: Some(make::length(lateral[0])?),
                y: Some(make::length(lateral[1])?),
                z: Some(make::length(number("offset"))?),
                angle: Some(make::angle(number("angle"))?),
            },
            limits,
            drives: Vec::new(),
        })
    };
    let axis = FrameAxis::Z;
    let kind = match record.get("kind")?.as_str()? {
        "rigid" => motion(JointMotion::Rigid, Vec::new())?,
        "revolute" => {
            coordinate("angle", turned(0));
            motion(
                JointMotion::Revolute { axis },
                rotation(0).into_iter().collect(),
            )?
        }
        "slider" => {
            coordinate("distance", slid(0));
            motion(
                JointMotion::Slider { axis },
                translation(0).into_iter().collect(),
            )?
        }
        "cylindrical" => {
            coordinate("angle", turned(0));
            coordinate("distance", slid(1));
            motion(
                JointMotion::Cylindrical { axis },
                rotation(0).into_iter().chain(translation(1)).collect(),
            )?
        }
        "ball" => motion(JointMotion::Ball, Vec::new())?,
        "parallel" => JointKind::Parallel,
        "perpendicular" => JointKind::Perpendicular,
        // The tilt of B's z from the mated position, about their common x.
        "angle" => JointKind::Angle {
            angle: record
                .get("angle")
                .and_then(Value::as_f64)
                .and_then(make::angle),
            limits: None,
        },
        _ => return None,
    };
    Some((kind, coordinates))
}

fn array<'a>(document: &'a Map<String, Value>, key: &str) -> &'a [Value] {
    document
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

impl super::Walk<'_, '_> {
    /// Decodes the components, occurrences, and joints of `document`.
    /// `bodies` holds the bodies each component owns.
    pub(super) fn assembly(
        &mut self,
        document: &Map<String, Value>,
        bodies: &BTreeMap<u64, Vec<BodyId>>,
    ) -> Result<Outcome, CodecError> {
        let mut outcome = Outcome::default();
        let components = array(document, "components");
        let occurrences = array(document, "occurrences");
        let mut known = BTreeSet::from([0_u64]);
        known.extend(components.iter().filter_map(|c| c.get("id")?.as_u64()));
        self.ctx.charge_entities(
            u64_from_index(components.len() + occurrences.len()),
            "solidcraft components",
        )?;
        self.definitions(document, components, &known, bodies);
        let placed = self.occurrences(document, occurrences, &known, &mut outcome)?;
        self.joints(document, &placed, &mut outcome)?;
        Ok(outcome)
    }

    fn definitions(
        &mut self,
        document: &Map<String, Value>,
        components: &[Value],
        known: &BTreeSet<u64>,
        bodies: &BTreeMap<u64, Vec<BodyId>>,
    ) {
        let name = document.get("name").and_then(Value::as_str);
        let mut records = vec![(0_u64, name, None)];
        for component in components {
            let Some(component_id) = component.get("id").and_then(Value::as_u64) else {
                continue;
            };
            records.push((
                component_id,
                component.get("name").and_then(Value::as_str),
                component
                    .get("identification_color_index")
                    .and_then(Value::as_i64),
            ));
        }
        let mut seen = BTreeSet::new();
        for (component_id, label, color) in records {
            if !known.contains(&component_id) || !seen.insert(component_id) {
                continue;
            }
            // The design is the root file's definition, which holds no
            // identity of its own; a component is stored in that file.
            let storage = if component_id == 0 {
                Storage::File {
                    document: ExternalDocument {
                        path: None,
                        document_id: None,
                        version: None,
                        stamp: None,
                        object: None,
                    },
                    source: None,
                }
            } else {
                Storage::Embedded
            };
            let key = component_id.to_string();
            let id = make::product_id(&key);
            if let Some(color) = color {
                self.ir.model.attributes.push(SourceAttribute {
                    id: make::attribute_id(&key),
                    target: AttributeTarget::ProductDefinition(id.clone()).into(),
                    name: "identification_color_index".to_owned(),
                    values: vec![Some(AttributeValue::Integer(color))],
                });
            }
            self.ir.model.product_definitions.push(ProductDefinition {
                id,
                kind: Some(ProductDefinitionKind::Part),
                source_name: label.map(str::to_owned),
                label: label.map(str::to_owned),
                description: None,
                part_number: None,
                title: None,
                bom_properties: BTreeMap::new(),
                generated_from: None,
                storage,
                bodies: bodies.get(&component_id).cloned().unwrap_or_default(),
                occurrences: Vec::new(),
                instance_bodies: Vec::new(),
                representations: None,
                default_representation: None,
                units: None,
                general_tolerance: None,
                unstated: None,
                active: None,
                native_ref: None,
            });
        }
    }

    /// Places the occurrences. Each placement is one occurrence, owned by the
    /// definition of the component it sits in, in source order.
    fn occurrences(
        &mut self,
        document: &Map<String, Value>,
        occurrences: &[Value],
        known: &BTreeSet<u64>,
        outcome: &mut Outcome,
    ) -> Result<BTreeMap<u64, Placement>, CodecError> {
        // The occurrence ids along each hidden path, outermost first.
        let hidden: Vec<Vec<u64>> = document
            .get("visibility")
            .and_then(|visibility| visibility.get("hidden_occurrences"))
            .and_then(Value::as_array)
            .map(|paths| {
                paths
                    .iter()
                    .filter_map(|path| {
                        path.as_array()?
                            .iter()
                            .map(Value::as_u64)
                            .collect::<Option<Vec<u64>>>()
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.ctx
            .charge_entities(u64_from_index(occurrences.len()), "solidcraft occurrences")?;
        let mut hidden_by_root = BTreeMap::new();
        for path in &hidden {
            if let Some(&root) = path.first() {
                hidden_by_root
                    .entry(root)
                    .or_insert_with(Vec::new)
                    .push(path);
            }
        }
        let mut placed: BTreeMap<u64, Placement> = BTreeMap::new();
        let mut owner: BTreeMap<u64, Vec<OccurrenceId>> = BTreeMap::new();
        // The components each component places, to refuse a cycle.
        let mut places: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
        let mut unplaced = 0_usize;
        let mut unread = 0_usize;
        for occurrence in occurrences {
            let Some(occurrence_id) = occurrence.get("id").and_then(Value::as_u64) else {
                continue;
            };
            let parent = occurrence
                .get("parent")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let target = occurrence
                .get("component")
                .and_then(Value::as_u64)
                .filter(|target| known.contains(target));
            let Some(target) = target.filter(|target| !reaches(&places, *target, parent)) else {
                unplaced += 1;
                continue;
            };
            if placed.contains_key(&occurrence_id) {
                return Err(malformed(format_args!(
                    "two occurrences have the id {occurrence_id}"
                )));
            }
            let id = make::occurrence_id(&occurrence_id.to_string());
            let transform = occurrence.get("transform").and_then(matrix_transform);
            if transform.is_none() {
                unread += 1;
            }
            let mut visible = None;
            let mut overrides = Vec::new();
            for path in hidden_by_root.get(&occurrence_id).into_iter().flatten() {
                if path.len() == 1 {
                    visible = Some(false);
                } else {
                    overrides.push(NestedOverride {
                        path: OccurrencePath(
                            path[1..]
                                .iter()
                                .map(|step| PathStep {
                                    occurrence: StepRef::Occurrence(make::occurrence_id(
                                        &step.to_string(),
                                    )),
                                    configuration: None,
                                })
                                .collect(),
                        ),
                        transform: None,
                        suppressed: None,
                        visible: Some(false),
                        representation: None,
                    });
                }
            }
            self.ir.model.occurrences.push(Occurrence {
                id: id.clone(),
                prototype: make::product_id(&target.to_string()),
                transform,
                suppressed: None,
                visible,
                excluded_from_bom: None,
                representation: None,
                overrides,
                name: occurrence
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                native_ref: None,
            });
            placed.insert(occurrence_id, Placement { parent, target });
            places.entry(parent).or_default().insert(target);
            owner.entry(parent).or_default().push(id);
        }
        let owners: BTreeMap<_, _> = owner
            .into_iter()
            .map(|(component, ids)| (make::product_id(&component.to_string()), ids))
            .collect();
        for definition in &mut self.ir.model.product_definitions {
            if let Some(ids) = owners.get(&definition.id) {
                definition.occurrences.clone_from(ids);
            }
        }
        if unplaced > 0 {
            outcome
                .losses
                .push(SolidcraftLossCode::AssemblyOccurrenceUnplaced.note(format!(
                    "{unplaced} placements name no component the document holds, or would make a \
                     component contain itself, so they are not placed"
                )));
        }
        if unread > 0 {
            outcome
                .losses
                .push(SolidcraftLossCode::AssemblyPlacementUnread.note(format!(
                    "{unread} occurrences have no transform that reads, so they state no placement"
                )));
        }
        Ok(placed)
    }

    fn joints(
        &mut self,
        document: &Map<String, Value>,
        placed: &BTreeMap<u64, Placement>,
        outcome: &mut Outcome,
    ) -> Result<(), CodecError> {
        let assembly = document.get("assembly");
        let joints = assembly
            .and_then(|assembly| assembly.get("joints"))
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        self.ctx
            .charge_entities(u64_from_index(joints.len()), "solidcraft joints")?;
        let mut parents = BTreeMap::new();
        for (&id, p) in placed {
            parents.entry(p.target).or_insert((id, p.parent));
        }
        let operand = |origin: &Value| -> Option<JointConnector> {
            let occurrence = origin.get("occurrence")?.as_u64()?;
            connector(snap_frame(origin)?, path_to(&parents, placed, occurrence)?)
        };
        let mut unresolved = 0_usize;
        let mut unnamed_kind = BTreeSet::new();
        for joint in joints {
            let Some(joint_id) = joint.get("id").and_then(Value::as_u64) else {
                unresolved += 1;
                continue;
            };
            let connectors = ["a", "b"].map(|side| joint.get(side).and_then(operand));
            let pair = kind(joint);
            let (Some((pair, native_options)), [Some(a), Some(b)]) = (pair.clone(), connectors)
            else {
                unresolved += 1;
                if pair.is_none() {
                    unnamed_kind.insert(
                        joint
                            .get("kind")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_owned(),
                    );
                }
                continue;
            };
            let alignment = if joint.get("flip").and_then(Value::as_bool) == Some(true) {
                Alignment::Aligned
            } else {
                Alignment::Opposed
            };
            outcome.joints.push(Feature {
                id: make::feature_id(&format!("joint:{joint_id}")),
                name: joint
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned),
                suppressed: Some(Dimension::Literal(
                    joint.get("suppressed").and_then(Value::as_bool) == Some(true),
                )),
                definition: FeatureDefinition {
                    operation: FeatureOperation::Joint(Box::new(Joint {
                        connectors: [a, b],
                        kind: pair,
                        alignment: Some(alignment),
                        native_options,
                        source_settings: NativeOptions::new(),
                    })),
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                driven_by: None,
                unstated: None,
                native_ref: None,
            });
        }
        for occurrence in array(document, "occurrences") {
            if occurrence.get("grounded").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            if let Some(id) = occurrence
                .get("id")
                .and_then(Value::as_u64)
                .filter(|id| placed.contains_key(id))
            {
                outcome
                    .grounded
                    .insert(make::occurrence_id(&id.to_string()));
            }
        }
        if unresolved > 0 {
            outcome
                .losses
                .push(SolidcraftLossCode::AssemblyJointUnresolved.note(format!(
                    "{unresolved} joints have no neutral form and stay in the retained document: \
                 their snap is on geometry, or their kind has no neutral family{}",
                    if unnamed_kind.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " ({})",
                            unnamed_kind.into_iter().collect::<Vec<_>>().join(", ")
                        )
                    }
                )));
        }
        let links = assembly
            .and_then(|assembly| assembly.get("links"))
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let studies = assembly
            .and_then(|assembly| assembly.get("studies"))
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        if links + studies > 0 {
            outcome
                .losses
                .push(SolidcraftLossCode::AssemblyLinksUndecoded.note(format!(
                "{links} joint links and {studies} motion studies are retained without decoding"
            )));
        }
        Ok(())
    }
}
