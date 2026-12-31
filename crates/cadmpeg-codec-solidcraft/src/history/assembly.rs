// SPDX-License-Identifier: Apache-2.0
//! Components, occurrences, and joints.
//!
//! The design is its root component, product 0, the definition of the root
//! file. Each other component is a product definition that owns the bodies
//! that were authored in its frame. An occurrence places a component with a
//! rigid transform and belongs to the definition of the component it sits
//! in, in source order. One occurrence stands for each placement, however
//! many times the component that holds it is itself placed. A placement of or
//! in a component the document does not hold, or one that would make a
//! component contain itself, is not placed. A hidden path of occurrences hides the
//! outermost occurrence, or overrides the nested one.
//!
//! A joint mates a frame of one occurrence to a frame of another. An
//! explicit frame or point snap is a connector frame; a snap on geometry
//! (the centre of a face or of a circular edge) has no frame without
//! evaluating the model, so its joint stays in the retained document. A joint
//! names no copy of an occurrence inside a repeated component, and is stated
//! on the first placement of that component. A
//! grounded occurrence is grounded in the design scope.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::graph::reached;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::construction::{FrameAxis, FrameValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::design::ops::joint::bounds_reversed;
use cadmpeg_ir::design::ops::shared::{
    Alignment, AxisLimits, Bounds, Joint, JointConnector, JointKind, JointMotion, JointOffset,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, OccurrencePath};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, OccurrenceId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::products::{Occurrence, Placements, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::reference::ReferenceRule;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;
use serde_json::{Map, Value};

use super::make;
use super::motion::{self, KnownJoint, Mechanism, Motions};
use super::records::Records;
use super::routes;
use super::sketch::{self, AxisLine, V3};
use crate::document::list;
use crate::loss::SolidcraftLossCode;

const AXIS_EPSILON: f64 = 1.0e-12;

#[derive(Default)]
pub(super) struct ResolvedAxes {
    by_id: BTreeMap<u64, (u64, AxisLine)>,
    by_name: BTreeMap<(u64, String), Option<AxisLine>>,
}

impl ResolvedAxes {
    pub(super) fn insert(
        &mut self,
        feature_id: u64,
        component: u64,
        name: Option<&str>,
        line: AxisLine,
    ) {
        self.by_id.insert(feature_id, (component, line));
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            cadmpeg_core::decode::insert_unique(
                &mut self.by_name,
                (component, name.to_owned()),
                line,
            );
        }
    }

    fn by_id(&self, feature_id: u64, component: u64) -> Option<AxisLine> {
        self.by_id
            .get(&feature_id)
            .filter(|(owner, _)| *owner == component)
            .map(|(_, line)| *line)
    }

    fn by_name(&self, component: u64, name: &str) -> Option<AxisLine> {
        *self.by_name.get(&(component, name.to_owned()))?
    }
}

#[derive(Debug, Default)]
pub(super) struct StructureOutcome {
    pub(super) losses: Vec<LossNote>,
    /// Whether an occurrence record is not stated in full.
    pub(super) unread_occurrences: bool,
}

#[derive(Debug, Default)]
pub(super) struct Outcome {
    pub(super) losses: Vec<LossNote>,
    pub(super) joints: Vec<Feature>,
    /// Whether the `assembly` section is not stated in full.
    pub(super) unread_joints: bool,
    pub(super) grounded: BTreeSet<OccurrenceId>,
    pub(super) motions: Motions,
}

/// The transform of a column-major 4×4 matrix. It is absent where the shape, a
/// value or the last row of the matrix is not that of an affine map.
fn matrix_transform(matrix: &Value) -> Option<Transform> {
    let columns = make::matrix(matrix)?;
    make::affine([0, 1, 2, 3].map(|row| columns.map(|column| column[row])))
}

fn unit(v: Vector3) -> Option<UnitVector3> {
    (v.norm() > AXIS_EPSILON)
        .then(|| UnitVector3::normalized(v))
        .flatten()
}

fn frame(origin: V3, z: V3, x: Option<V3>) -> Option<FrameValue> {
    let vector = |[x, y, z]: V3| Vector3::new(x, y, z);
    let z = unit(vector(z))?;
    let x = match x.map(vector).filter(|x| unit(*x).is_some()) {
        Some(x) => z.perpendicular_direction(x)?,
        None => ReferenceRule::SOLIDCRAFT_AXIS.direction(z),
    };
    FrameValue::from_axes(make::point3(origin)?, z, x)
}

fn snap_frame(origin: &Value, component: u64, axes: &ResolvedAxes) -> Option<FrameValue> {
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
        "axis" => {
            let axis = snap.get("axis")?;
            let line = match axis.get("type")?.as_str()? {
                "construction" => {
                    if let Some(feature) = axis.get("feature").and_then(Value::as_u64) {
                        axes.by_id(feature, component)?
                    } else {
                        let name = axis.get("name").and_then(Value::as_str)?;
                        axes.by_name(component, name)?
                    }
                }
                _ => return None,
            };
            frame(line.origin, line.direction, sketch::numbers3(snap.get("x")))
        }
        _ => None,
    }
}

fn is_datum_snap(origin: &Value) -> bool {
    matches!(
        origin
            .get("snap")
            .and_then(|snap| snap.get("type"))
            .and_then(Value::as_str),
        Some("axis" | "plane")
    )
}

struct Relation {
    kind: JointKind,
    coordinates: NativeOptions,
    limits_unread: bool,
    limits_inverted: bool,
}

fn relation(record: &Value) -> Option<Relation> {
    let value = |index: usize| {
        record
            .get("values")
            .and_then(Value::as_array)
            .and_then(|values| values.get(index))
            .and_then(Value::as_f64)
    };
    let number = |key: &str| record.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    let limits_value = record.get("limits").filter(|limits| !limits.is_null());
    let limits_unread = Cell::new(limits_value.is_some_and(|limits| !limits.is_array()));
    let limits_inverted = Cell::new(false);
    let limit = |index: usize| {
        limits_value
            .and_then(|limits| limits.as_array()?.get(index))
            .filter(|range| !range.is_null())
    };
    let rotation = |index: usize| {
        let parsed = bounds(limit(index)?, number("angle"), Angle::new);
        limits_unread.set(limits_unread.get() || parsed.is_none());
        let (limits, inverted) = parsed?;
        limits_inverted.set(limits_inverted.get() || inverted);
        Some(AxisLimits::Rotation {
            axis: FrameAxis::Z,
            limits: Some(limits),
            rest: None,
        })
    };
    let translation = |index: usize| {
        let parsed = bounds(limit(index)?, number("offset"), Length::new);
        limits_unread.set(limits_unread.get() || parsed.is_none());
        let (limits, inverted) = parsed?;
        limits_inverted.set(limits_inverted.get() || inverted);
        Some(AxisLimits::Translation {
            axis: FrameAxis::Z,
            limits: Some(limits),
            rest: None,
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
                ..JointOffset::new()
            },
            limits,
            drives: Vec::new(),
        })
    };
    let axis = FrameAxis::Z;
    let (kind, active_dofs) = match record.get("kind")?.as_str()? {
        "rigid" => (motion(JointMotion::Rigid, Vec::new())?, 0),
        "revolute" => {
            coordinate("angle", turned(0));
            (
                motion(
                    JointMotion::Revolute { axis },
                    rotation(0).into_iter().collect(),
                )?,
                1,
            )
        }
        "slider" => {
            coordinate("distance", slid(0));
            (
                motion(
                    JointMotion::Slider { axis },
                    translation(0).into_iter().collect(),
                )?,
                1,
            )
        }
        "cylindrical" => {
            coordinate("angle", turned(0));
            coordinate("distance", slid(1));
            (
                motion(
                    JointMotion::Cylindrical { axis },
                    rotation(0).into_iter().chain(translation(1)).collect(),
                )?,
                2,
            )
        }
        "ball" => (motion(JointMotion::Ball, Vec::new())?, 0),
        "parallel" => (JointKind::Parallel, 0),
        "perpendicular" => (JointKind::Perpendicular, 0),
        "angle" => (
            JointKind::Angle {
                angle: record
                    .get("angle")
                    .and_then(Value::as_f64)
                    .and_then(make::angle),
                limits: None,
            },
            0,
        ),
        _ => return None,
    };
    if let Some(Value::Array(items)) = limits_value {
        if items.iter().skip(active_dofs).any(|item| !item.is_null()) {
            limits_unread.set(true);
        }
    }
    Some(Relation {
        kind,
        coordinates,
        limits_unread: limits_unread.get(),
        limits_inverted: limits_inverted.get(),
    })
}

fn bounds<Q: Copy + PartialOrd>(
    range: &Value,
    zero: f64,
    value: impl Fn(f64) -> Option<Q>,
) -> Option<(Bounds<Q>, bool)> {
    let [first, second] = range.as_array()?.as_slice() else {
        return None;
    };
    let (first, second) = (first.as_f64()?, second.as_f64()?);
    let inverted = bounds_reversed(&first, &second);
    let minimum = value(zero + first.min(second))?;
    let maximum = value(zero + first.max(second))?;
    Some((
        Bounds::literal(Some(minimum), Some(maximum)).ok()??,
        inverted,
    ))
}

/// The decode of the product structure into `ir`.
pub(super) struct Assembly<'w, 'c> {
    pub(super) ctx: &'w DecodeContext<'c>,
    pub(super) ir: &'w mut CadIr,
}

impl Assembly<'_, '_> {
    pub(super) fn decode_structure(
        &mut self,
        document: &Map<String, Value>,
        bodies: &BTreeMap<u64, Vec<BodyId>>,
    ) -> Result<StructureOutcome, CodecError> {
        let mut outcome = StructureOutcome::default();
        let components = list(document, "components");
        let occurrences = list(document, "occurrences");
        let mut known = BTreeSet::from([0_u64]);
        known.extend(components.iter().filter_map(|c| c.get("id")?.as_u64()));
        self.ctx
            .charge_entities(u64_from_index(components.len()), "solidcraft components")?;
        self.definitions(document, components, &known, bodies);
        self.occurrences(document, occurrences, &known, &mut outcome)?;
        Ok(outcome)
    }

    pub(super) fn decode_joints(
        &mut self,
        document: &Map<String, Value>,
        axes: &ResolvedAxes,
        records: Option<&Records<'_>>,
    ) -> Result<Outcome, CodecError> {
        let mut outcome = Outcome::default();
        self.joints(document, axes, records, &mut outcome)?;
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
            let storage = if component_id == 0 {
                Storage::File {
                    document: ExternalDocument::new(),
                    source: None,
                }
            } else {
                Storage::Embedded
            };
            let key = component_id.to_string();
            let id = make::product_id(&key);
            if let Some(color) = color {
                self.ir.model.attributes.push(SourceAttribute {
                    values: vec![Some(AttributeValue::Integer(color))],
                    ..SourceAttribute::new(
                        make::attribute_id(&key),
                        AttributeTarget::ProductDefinition(id.clone()).into(),
                        "identification_color_index".to_owned(),
                    )
                });
            }
            self.ir.model.product_definitions.push(ProductDefinition {
                id,
                kind: None,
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

    fn occurrences(
        &mut self,
        document: &Map<String, Value>,
        occurrences: &[Value],
        known: &BTreeSet<u64>,
        outcome: &mut StructureOutcome,
    ) -> Result<(), CodecError> {
        let mut lost_paths = 0_usize;
        let hidden: Vec<Vec<u64>> = match document
            .get("visibility")
            .and_then(|visibility| visibility.get("hidden_occurrences"))
            .filter(|paths| !paths.is_null())
        {
            None => Vec::new(),
            Some(Value::Array(paths)) => {
                let mut parsed_paths = Vec::new();
                for path in paths {
                    match path
                        .as_array()
                        .and_then(|steps| steps.iter().map(Value::as_u64).collect())
                    {
                        Some(parsed) => parsed_paths.push(parsed),
                        None => {
                            lost_paths = lost_paths.checked_add(1).ok_or_else(|| {
                                CodecError::malformed("solidcraft lost path count overflow")
                            })?;
                        }
                    }
                }
                parsed_paths
            }
            Some(_) => {
                lost_paths = lost_paths
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("solidcraft lost path count overflow"))?;
                Vec::new()
            }
        };
        self.ctx
            .charge_entities(u64_from_index(occurrences.len()), "solidcraft occurrences")?;
        // The place of each occurrence in the model, and the component in which
        // it stands and that it places.
        let mut placed = BTreeMap::new();
        let mut owner: BTreeMap<u64, Vec<OccurrenceId>> = BTreeMap::new();
        let mut places: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
        let mut nameless = 0_usize;
        let mut unplaced = 0_usize;
        let mut repeated = 0_usize;
        let mut unread = 0_usize;
        for occurrence in occurrences {
            let Some(occurrence_id) = occurrence.get("id").and_then(Value::as_u64) else {
                nameless = nameless.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("solidcraft nameless occurrence count overflow")
                })?;
                continue;
            };
            let parent = occurrence
                .get("parent")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let target = occurrence
                .get("component")
                .and_then(Value::as_u64)
                .filter(|target| {
                    [*target, parent].iter().all(|id| known.contains(id))
                        && !reached([*target], |id| {
                            places.get(&id).into_iter().flatten().copied()
                        })
                        .contains(&parent)
                });
            let Some(target) = target else {
                unplaced = unplaced.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("solidcraft unplaced occurrence count overflow")
                })?;
                continue;
            };
            if placed.contains_key(&occurrence_id) {
                repeated = repeated.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("solidcraft repeated occurrence count overflow")
                })?;
                continue;
            }
            placed.insert(
                occurrence_id,
                (self.ir.model.occurrences.len(), parent, target),
            );
            let id = make::occurrence_id(&occurrence_id.to_string());
            let transform = occurrence.get("transform").and_then(matrix_transform);
            if transform.is_none() {
                unread = unread.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("solidcraft unread occurrence count overflow")
                })?;
            }
            self.ir.model.occurrences.push(Occurrence {
                name: occurrence
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                ..Occurrence::new(id.clone(), make::product_id(&target.to_string()), transform)
            });
            places.entry(parent).or_default().insert(target);
            owner.entry(parent).or_default().push(id);
        }
        for path in &hidden {
            let steps: Option<Vec<_>> = path.iter().map(|step| placed.get(step)).collect();
            let Some((&&(root, ..), inner)) = steps
                .as_deref()
                .filter(|steps| {
                    steps.first().is_some_and(|first| first.1 == 0)
                        && steps.windows(2).all(|pair| pair[0].2 == pair[1].1)
                })
                .and_then(<[_]>::split_first)
            else {
                lost_paths = lost_paths
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("solidcraft lost path count overflow"))?;
                continue;
            };
            let root = &mut self.ir.model.occurrences[root];
            if inner.is_empty() {
                root.visible = Some(false);
            } else {
                root.overrides.push(NestedOverride {
                    visible: Some(false),
                    ..NestedOverride::new(
                        path[1..]
                            .iter()
                            .map(|step| make::occurrence_id(&step.to_string()))
                            .collect(),
                    )
                });
            }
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
        outcome.unread_occurrences =
            nameless > 0 || unplaced > 0 || repeated > 0 || unread > 0 || lost_paths > 0;
        if lost_paths > 0 {
            outcome
                .losses
                .push(SolidcraftLossCode::AssemblyOccurrenceUnplaced.note(format!(
                    "{lost_paths} hidden occurrences have a path that names no placed \
                     occurrence, so they are not hidden"
                )));
        }
        if nameless > 0 {
            outcome
                .losses
                .push(SolidcraftLossCode::AssemblyOccurrenceUnplaced.note(format!(
                    "{nameless} placements have no id that reads, so they are not placed"
                )));
        }
        if unplaced > 0 {
            outcome
                .losses
                .push(SolidcraftLossCode::AssemblyOccurrenceUnplaced.note(format!(
                    "{unplaced} placements name no component the document holds, or would make a \
                     component contain itself, so they are not placed"
                )));
        }
        if repeated > 0 {
            outcome
                .losses
                .push(SolidcraftLossCode::AssemblyOccurrenceUnplaced.note(format!(
                    "{repeated} placements repeat the id of an earlier placement, so they are \
                     not placed"
                )));
        }
        if unread > 0 {
            outcome
                .losses
                .push(SolidcraftLossCode::AssemblyPlacementUnread.note(format!(
                    "{unread} occurrences have no transform that reads, so they state no placement"
                )));
        }
        Ok(())
    }

    fn joints(
        &mut self,
        document: &Map<String, Value>,
        axes: &ResolvedAxes,
        records: Option<&Records<'_>>,
        outcome: &mut Outcome,
    ) -> Result<(), CodecError> {
        let assembly = document.get("assembly");
        let joints = assembly
            .and_then(|assembly| assembly.get("joints"))
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        self.ctx
            .charge_entities(u64_from_index(joints.len()), "solidcraft joints")?;
        let model = &self.ir.model;
        let placements = Placements::new(&model.product_definitions, &model.occurrences);
        let placed: BTreeMap<_, _> = model
            .occurrences
            .iter()
            .map(|occurrence| (&occurrence.id, occurrence))
            .collect();
        let components: BTreeMap<u64, u64> = list(document, "occurrences")
            .iter()
            .filter_map(|occurrence| {
                Some((
                    occurrence.get("id")?.as_u64()?,
                    occurrence.get("component")?.as_u64()?,
                ))
            })
            .collect();
        let first_path = |occurrence_id: u64| -> Option<(OccurrencePath, bool)> {
            let occurrence = placed.get(&make::occurrence_id(&occurrence_id.to_string()))?;
            let mut repeated = false;
            let path =
                placements.path_to(occurrence, ProductDefinition::is_root, |placements| {
                    repeated |= placements.len() > 1;
                    placements.first().copied()
                })?;
            Some((
                path.into_iter().map(|step| step.id.clone()).collect(),
                repeated,
            ))
        };
        let operand = |origin: &Value| -> Option<(JointConnector, bool)> {
            let occurrence_id = origin.get("occurrence")?.as_u64()?;
            let component = *components.get(&occurrence_id)?;
            let (path, repeated) = first_path(occurrence_id)?;
            let connector = JointConnector::on_component(
                Some(path),
                Anchor::Current,
                snap_frame(origin, component, axes)?.to_transform(),
            );
            Some((connector, repeated))
        };
        let mut copies_assumed = 0_usize;
        let mut limits_unread = 0_usize;
        let mut limits_reordered = 0_usize;
        let mut unresolved = 0_usize;
        let mut unnamed_kind = BTreeSet::new();
        let mut stated = BTreeMap::new();
        for joint in joints {
            let Some(joint_id) = joint.get("id").and_then(Value::as_u64) else {
                unresolved = unresolved.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("solidcraft unresolved joint count overflow")
                })?;
                continue;
            };
            let connectors = ["a", "b"].map(|side| joint.get(side).and_then(operand));
            let relation = relation(joint);
            let unnamed = relation.is_none();
            let (Some(relation), [Some((a, a_repeated)), Some((b, b_repeated))]) =
                (relation, connectors)
            else {
                unresolved = unresolved.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("solidcraft unresolved joint count overflow")
                })?;
                if unnamed {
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
            copies_assumed = copies_assumed
                .checked_add(usize::from(a_repeated || b_repeated))
                .ok_or_else(|| CodecError::malformed("solidcraft copies assumed count overflow"))?;
            limits_unread = limits_unread
                .checked_add(usize::from(relation.limits_unread))
                .ok_or_else(|| CodecError::malformed("solidcraft limits unread count overflow"))?;
            limits_reordered = limits_reordered
                .checked_add(usize::from(relation.limits_inverted))
                .ok_or_else(|| {
                    CodecError::malformed("solidcraft limits reordered count overflow")
                })?;
            let both_datum = joint.get("a").is_some_and(is_datum_snap)
                && joint.get("b").is_some_and(is_datum_snap);
            let flip = joint.get("flip").and_then(Value::as_bool) == Some(true);
            let alignment = if flip == both_datum {
                Alignment::Opposed
            } else {
                Alignment::Aligned
            };
            stated.insert(
                joint_id,
                KnownJoint {
                    record: joint,
                    connectors: [a.clone(), b.clone()],
                },
            );
            outcome.joints.push(Feature {
                name: joint
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned),
                suppressed: Some(Dimension::Literal(
                    joint.get("suppressed").and_then(Value::as_bool) == Some(true),
                )),
                ..Feature::new(
                    make::feature_id(&format!("joint:{joint_id}")),
                    FeatureDefinition::new(FeatureOperation::Joint(Box::new(Joint {
                        alignment: Some(alignment),
                        native_options: relation.coordinates,
                        ..Joint::new([a, b], relation.kind)
                    }))),
                )
            });
        }
        for occurrence in list(document, "occurrences") {
            if occurrence.get("grounded").and_then(Value::as_bool) != Some(true) {
                continue;
            }
            if let Some(id) = occurrence
                .get("id")
                .and_then(Value::as_u64)
                .map(|id| make::occurrence_id(&id.to_string()))
                .filter(|id| placed.contains_key(id))
            {
                outcome.grounded.insert(id);
            }
        }
        if copies_assumed > 0 {
            outcome
                .losses
                .push(SolidcraftLossCode::AssemblyJointCopyAssumed.note(format!(
                    "{copies_assumed} joints name an occurrence inside a component that is placed \
                     several times, and no copy; each is stated on the first placement"
                )));
        }
        if limits_reordered > 0 {
            outcome.losses.push(
                SolidcraftLossCode::AssemblyJointLimitsReordered.note(format!(
                    "{limits_reordered} joints have a limit range with minimum above maximum; \
                     the ordered range is kept"
                )),
            );
        }
        if limits_unread > 0 {
            outcome
                .losses
                .push(SolidcraftLossCode::AssemblyJointLimitsUnread.note(format!(
                    "{limits_unread} joints have a limit that is no range of two numbers, so \
                     they are stated without it"
                )));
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
        if let (Some(records), Some(assembly)) = (records, assembly.and_then(Value::as_object)) {
            outcome.motions = Mechanism {
                records,
                joints: stated,
                connector: &|origin| Some(operand(origin)?.0),
                path: &|occurrence| Some(first_path(occurrence)?.0),
                wire: &|sketch, curve| {
                    let is = |record: &&Value, name: &Value| record.get("id") == Some(name);
                    let feature = list(document, "features")
                        .iter()
                        .find(|feature| is(feature, &sketch.into()))?;
                    let wires = feature.get("sketch")?.get("wires")?.as_array()?;
                    let wire = wires.iter().find(|wire| is(wire, &curve.into()))?;
                    let of_part = wire.get("space").and_then(Value::as_str) == Some("component");
                    let part = feature.get("component").and_then(Value::as_u64);
                    if of_part && part.is_some_and(|part| part != 0) {
                        return None;
                    }
                    routes::points(wire.get("fit")?).filter(|points| !points.is_empty())
                },
            }
            .decode(assembly);
        }
        let undecoded: Vec<&str> = assembly
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(name, value)| {
                let read = name.as_str() == "joints"
                    || (records.is_some() && motion::MEMBERS.contains(&name.as_str()));
                !read && value.as_array().is_some_and(|records| !records.is_empty())
            })
            .map(|(name, _)| name.as_str())
            .collect();
        outcome.unread_joints = limits_unread > 0 || unresolved > 0 || !undecoded.is_empty();
        if !undecoded.is_empty() {
            outcome
                .losses
                .push(SolidcraftLossCode::AssemblyLinksUndecoded.note(format!(
                    "assembly records are retained without decoding: {}",
                    undecoded.join(", ")
                )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::frame;

    #[test]
    fn a_joint_frame_is_perpendicular_for_the_near_parallel_pair() {
        let s = 1.0 / 3.0_f64.sqrt();
        let z = [s, s, s];
        let mut failures = Vec::new();
        for (name, tilt) in [("cited", 1.0e-12), ("above the floor", 1.3e-12)] {
            let x = [s + tilt, s, s];
            match frame([0.0; 3], z, Some(x)) {
                None => failures.push(format!("{name}: refused")),
                Some(built) => {
                    let dot = built.z_axis.as_raw().dot(*built.x_axis.as_raw()).abs();
                    if dot > 1.0e-15 {
                        failures.push(format!("{name}: |dot| = {dot}"));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{failures:?}");
    }
}
