// SPDX-License-Identifier: Apache-2.0
//! Assembly presentation records.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::json;
use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::shared::{AxisLimits, Bounds, Joint};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::transform::Transform;
use serde_json::{Map, Value};

use super::lower::LoweredFeature;
use crate::loss::SolidcraftLossCode;

// resource-cap: MAX_OCCURRENCE_PATH_DEPTH = N
const MAX_OCCURRENCE_PATH_DEPTH: usize = 64;
// resource-cap: MAX_OCCURRENCE_PATHS = N
const MAX_OCCURRENCE_PATHS: usize = 100_000;

struct OccurrenceEdge {
    id: u64,
    component: u64,
    hidden: bool,
}

pub(super) struct AssemblyPlan {
    pub components: BTreeMap<cadmpeg_ir::ids::ProductDefinitionId, u64>,
    pub occurrences: BTreeMap<cadmpeg_ir::ids::OccurrenceId, u64>,
    pub component_records: Vec<Value>,
    pub occurrence_records: Vec<Value>,
    pub has_grounded_occurrence: bool,
    pub hidden_occurrences: Vec<Vec<u64>>,
    /// Suppressed occurrences, and the occurrences inside omitted components.
    pub omitted_occurrences: BTreeSet<OccurrenceId>,
    /// Components that only suppressed occurrences reach. Each keeps its id in
    /// `components`.
    pub omitted_components: BTreeSet<ProductDefinitionId>,
}

/// Refuses an occurrence whose active configuration or arrangement states
/// another suppression than the occurrence.
fn refuse_configured_suppression(ir: &CadIr) -> Result<(), cadmpeg_core::CodecError> {
    for scope in &ir.design.scopes {
        if scope.active_configuration.is_none() && scope.active_arrangements.is_empty() {
            continue;
        }
        let states = ir
            .configured_occurrence_states(&scope.definition, scope.active_configuration.as_ref())
            .map_err(|error| cadmpeg_core::CodecError::NotImplemented(error.to_string()))?;
        for occurrence in &ir.model.occurrences {
            let Some(state) = states.get(&occurrence.id) else {
                continue;
            };
            if state.suppressed.unwrap_or(false) != occurrence.suppressed.unwrap_or(false) {
                return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                    "the active configuration or arrangement changes the suppression of occurrence {}",
                    occurrence.id
                )));
            }
        }
    }
    Ok(())
}

/// The definitions that the root and the unplaced definitions reach.
fn reached<'a>(
    ir: &'a CadIr,
    root: Option<&'a ProductDefinitionId>,
    follow: impl Fn(&Occurrence) -> bool,
) -> BTreeSet<&'a ProductDefinitionId> {
    let definitions: BTreeMap<_, _> = ir
        .model
        .product_definitions
        .iter()
        .map(|product| (&product.id, product))
        .collect();
    let occurrences: BTreeMap<_, _> = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, occurrence))
        .collect();
    let placed: BTreeSet<_> = occurrences
        .values()
        .map(|occurrence| &occurrence.prototype)
        .collect();
    let mut pending: Vec<_> = definitions
        .keys()
        .copied()
        .filter(|id| Some(*id) == root || !placed.contains(id))
        .collect();
    let mut found = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !found.insert(id) {
            continue;
        }
        let children = definitions
            .get(id)
            .into_iter()
            .flat_map(|product| &product.occurrences)
            .filter_map(|child| occurrences.get(child).copied())
            .filter(|child| follow(child));
        pending.extend(children.map(|child| &child.prototype));
    }
    found
}

fn hidden_occurrence_paths(
    edges_by_parent: &BTreeMap<u64, Vec<OccurrenceEdge>>,
    hidden_count: usize,
) -> Result<Vec<Vec<u64>>, cadmpeg_core::CodecError> {
    if hidden_count == 0 {
        return Ok(Vec::new());
    }
    let mut found = std::collections::BTreeSet::new();
    let mut paths = Vec::new();
    let mut stack = vec![(0_u64, Vec::new())];
    let mut placements = 0;
    while let Some((parent, path)) = stack.pop() {
        for edge in edges_by_parent.get(&parent).into_iter().flatten().rev() {
            if path.len() == MAX_OCCURRENCE_PATH_DEPTH {
                return Err(cadmpeg_core::CodecError::NotImplemented(
                    "hidden occurrence path exceeds the placement depth limit".into(),
                ));
            }
            placements += 1;
            if placements > MAX_OCCURRENCE_PATHS {
                return Err(cadmpeg_core::CodecError::NotImplemented(
                    "hidden occurrence paths exceed the placement count limit".into(),
                ));
            }
            if path.contains(&edge.id) {
                return Err(cadmpeg_core::CodecError::NotImplemented(
                    "hidden occurrence paths contain a component cycle".into(),
                ));
            }
            let mut child_path = path.clone();
            child_path.push(edge.id);
            if edge.hidden {
                found.insert(edge.id);
                paths.push(child_path.clone());
            }
            if edges_by_parent.contains_key(&edge.component) {
                stack.push((edge.component, child_path));
            }
        }
    }
    if found.len() != hidden_count {
        return Err(cadmpeg_core::CodecError::NotImplemented(
            "hidden occurrence is unreachable from the assembly root".into(),
        ));
    }
    paths.sort_unstable();
    Ok(paths)
}

impl AssemblyPlan {
    pub(super) fn build(ir: &CadIr) -> Result<Self, cadmpeg_core::CodecError> {
        let root = ir
            .model
            .product_definitions
            .iter()
            .find(|product| product.is_root())
            .map(|product| &product.id)
            .or_else(|| ir.design.scopes.first().map(|scope| &scope.definition))
            .or_else(|| {
                ir.model
                    .product_definitions
                    .first()
                    .map(|product| &product.id)
            });
        let mut components = BTreeMap::new();
        if let Some(root) = root {
            components.insert(root.clone(), 0);
        }
        for product in &ir.model.product_definitions {
            if product.active == Some(false) || !product.instance_bodies.is_empty() {
                return Err(cadmpeg_core::CodecError::NotImplemented(format!(
                    "unsupported assembly state for product {}",
                    product.id
                )));
            }
            if Some(&product.id) != root {
                components.insert(
                    product.id.clone(),
                    cadmpeg_core::decode::u64_from_index(components.len()),
                );
            }
        }
        let mut owners = BTreeMap::new();
        for product in &ir.model.product_definitions {
            let Some(&owner) = components.get(&product.id) else {
                continue;
            };
            for occurrence in &product.occurrences {
                if owners.insert(occurrence.clone(), owner).is_some() {
                    return Err(cadmpeg_core::CodecError::NotImplemented(
                        "occurrence has multiple owners".into(),
                    ));
                }
            }
        }
        refuse_configured_suppression(ir)?;
        let omitted_components: BTreeSet<_> = reached(ir, root, |_| true)
            .difference(&reached(ir, root, |occurrence| {
                occurrence.suppressed != Some(true)
            }))
            .map(|id| (*id).clone())
            .collect();
        let omitted_owners: BTreeSet<_> = omitted_components
            .iter()
            .filter_map(|id| components.get(id).copied())
            .collect();
        let omitted_occurrences: BTreeSet<_> = ir
            .model
            .occurrences
            .iter()
            .filter(|occurrence| {
                owners.get(&occurrence.id).is_some_and(|owner| {
                    occurrence.suppressed == Some(true) || omitted_owners.contains(owner)
                })
            })
            .map(|occurrence| occurrence.id.clone())
            .collect();
        let written = || {
            ir.model
                .occurrences
                .iter()
                .filter(|occurrence| !omitted_occurrences.contains(&occurrence.id))
        };
        let mut occurrences = BTreeMap::new();
        let mut occurrence_records = Vec::new();
        let grounded_ids: BTreeSet<_> = ir
            .design
            .scopes
            .iter()
            .flat_map(|scope| scope.occurrences.iter())
            .filter_map(|(id, state)| (state.grounded == Some(true)).then_some(id))
            .collect();
        let mut first_parent = BTreeMap::new();
        for occurrence in written() {
            first_parent
                .entry(&occurrence.prototype)
                .or_insert_with(|| owners.get(&occurrence.id).copied().unwrap_or(0));
        }
        let mut has_grounded_occurrence = false;
        let mut edges_by_parent = BTreeMap::<u64, Vec<OccurrenceEdge>>::new();
        for occurrence in written() {
            if occurrence.suppressed == Some(true) || !occurrence.overrides.is_empty() {
                return Err(cadmpeg_core::CodecError::NotImplemented(
                    "unsupported occurrence state".into(),
                ));
            }
            let Some(&parent) = owners.get(&occurrence.id) else {
                if Some(&occurrence.prototype) == root {
                    continue;
                }
                return Err(cadmpeg_core::CodecError::NotImplemented(
                    "occurrence has no owner".into(),
                ));
            };
            let component = *components.get(&occurrence.prototype).ok_or_else(|| {
                cadmpeg_core::CodecError::NotImplemented("occurrence prototype missing".into())
            })?;
            let id = cadmpeg_core::decode::u64_from_index(occurrences.len() + 1);
            if occurrences.insert(occurrence.id.clone(), id).is_some() {
                return Err(cadmpeg_core::CodecError::NotImplemented(
                    "occurrence identity is ambiguous".into(),
                ));
            }
            edges_by_parent
                .entry(parent)
                .or_default()
                .push(OccurrenceEdge {
                    id,
                    component,
                    hidden: occurrence.visible == Some(false),
                });
            let rows = occurrence.transform.unwrap_or_default().affine_rows();
            let matrix = [0, 1, 2, 3].map(|column| {
                [
                    rows[0][column],
                    rows[1][column],
                    rows[2][column],
                    if column == 3 { 1.0 } else { 0.0 },
                ]
            });
            let grounded = grounded_ids.contains(&occurrence.id);
            has_grounded_occurrence |= grounded;
            occurrence_records.push(json!({"id": id, "component": component, "parent": parent, "name": occurrence.name.as_deref().unwrap_or("Occurrence"), "transform": matrix, "grounded": grounded}));
        }
        let hidden_count = written()
            .filter(|occurrence| occurrence.visible == Some(false))
            .count();
        let hidden_occurrences = hidden_occurrence_paths(&edges_by_parent, hidden_count)?;
        let component_records = ir.model.product_definitions.iter().filter_map(|product| {
            let id = *components.get(&product.id)?;
            if id == 0 || omitted_components.contains(&product.id) { return None; }
            let parent=first_parent.get(&product.id).copied().unwrap_or(0);
            Some(json!({"id": id, "name": product.label.as_deref().or(product.source_name.as_deref()).unwrap_or("Component"), "parent": parent}))
        }).collect();
        Ok(Self {
            components,
            occurrences,
            component_records,
            occurrence_records,
            has_grounded_occurrence,
            hidden_occurrences,
            omitted_occurrences,
            omitted_components,
        })
    }

    pub(super) fn has_omissions(&self) -> bool {
        !self.omitted_occurrences.is_empty()
    }

    /// Whether the document holds the component of `product`.
    pub(super) fn writes(&self, product: &ProductDefinition) -> bool {
        !self.omitted_components.contains(&product.id)
    }

    /// Whether a component that the document holds owns a body.
    pub(super) fn holds_bodies(&self, ir: &CadIr) -> bool {
        ir.model
            .product_definitions
            .iter()
            .any(|product| self.writes(product) && !product.bodies.is_empty())
    }

    /// The omitted occurrence that `feature` places or connects.
    pub(super) fn omitted_operand(
        &self,
        feature: &Feature,
    ) -> Result<Option<&OccurrenceId>, cadmpeg_core::CodecError> {
        if !self.has_omissions() {
            return Ok(None);
        }
        match &feature.definition.operation {
            FeatureOperation::Place(place) => Ok(self.omitted_occurrences.get(&place.occurrence)),
            FeatureOperation::MirrorComponents(mirror) => Ok(mirror
                .results
                .iter()
                .find_map(|result| self.omitted_occurrences.get(&result.occurrence))),
            FeatureOperation::Joint(joint) => {
                let joint = cadmpeg_core::serde_erase::json::to_value(joint)
                    .map_err(|error| cadmpeg_core::CodecError::NotImplemented(error.to_string()))?;
                let mut named = BTreeSet::new();
                strings(&joint, &mut named);
                Ok(self
                    .omitted_occurrences
                    .iter()
                    .find(|id| named.contains(id.as_str())))
            }
            _ => Ok(None),
        }
    }

    /// One loss for each occurrence and each component that the document
    /// leaves out.
    pub(super) fn omission_losses(&self, ir: &CadIr, features: &[LoweredFeature]) -> Vec<LossNote> {
        let mut losses = Vec::new();
        for occurrence in &ir.model.occurrences {
            if !self.omitted_occurrences.contains(&occurrence.id) {
                continue;
            }
            let id = &occurrence.id;
            let name = occurrence
                .name
                .as_deref()
                .map_or_else(String::new, |name| format!(" ({name})"));
            let reason = if occurrence.suppressed == Some(true) {
                "It is suppressed"
            } else {
                "It is inside a component that only suppressed occurrences reach"
            };
            losses.push(
                SolidcraftLossCode::WriterSuppressedOccurrenceOmitted.note(format!(
                    "The writer leaves out occurrence {id}{name}. {reason}."
                )),
            );
        }
        for product in &ir.model.product_definitions {
            if self.writes(product) {
                continue;
            }
            let id = &product.id;
            let bodies = product
                .bodies
                .iter()
                .map(BodyId::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            let features = features
                .iter()
                .filter(|item| item.feature.component.as_ref() == Some(id))
                .map(|item| item.feature.id.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            losses.push(
                SolidcraftLossCode::WriterSuppressedComponentOmitted.note(format!(
                    "The writer leaves out component {id}. Only suppressed occurrences reach it. Its bodies: [{bodies}]. Its features: [{features}]."
                )),
            );
        }
        losses
    }
}

/// Every string in `value`.
pub(super) fn strings<'a>(value: &'a Value, found: &mut BTreeSet<&'a str>) {
    match value {
        Value::String(value) => {
            found.insert(value);
        }
        Value::Object(fields) => fields.values().for_each(|child| strings(child, found)),
        Value::Array(items) => items.iter().for_each(|child| strings(child, found)),
        _ => {}
    }
}

/// A freedom of a joint. A record holds a value and a limit for each, the turn
/// first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Freedom {
    Turn,
    Slide,
}

/// The freedom that `limit` bounds, and its range: `null`, or a minimum and a
/// maximum. A record measures a turn from `angle` and a slide from `offset`. A
/// range with one side has no record form.
fn limit_record(limit: &AxisLimits, offset: f64, angle: f64) -> Option<(Freedom, Value)> {
    fn range<Q: Copy>(
        limits: Option<&Bounds<Q>>,
        number: fn(Q) -> f64,
        zero: f64,
    ) -> Option<Value> {
        let Some(limits) = limits else {
            return Some(Value::Null);
        };
        let (Some(Dimension::Literal(minimum)), Some(Dimension::Literal(maximum))) =
            (&limits.min, &limits.max)
        else {
            return None;
        };
        Some(json!([number(*minimum) - zero, number(*maximum) - zero]))
    }
    match limit {
        AxisLimits::Rotation {
            axis: FrameAxis::Z,
            limits,
            rest: None,
        } => Some((Freedom::Turn, range(limits.as_ref(), Angle::get, angle)?)),
        AxisLimits::Translation {
            axis: FrameAxis::Z,
            limits,
            rest: None,
        } => Some((Freedom::Slide, range(limits.as_ref(), Length::get, offset)?)),
        _ => None,
    }
}

/// The current value of `freedom`, which this codec's reader states as a native
/// option.
fn coordinate(joint: &Joint, freedom: Freedom) -> Option<f64> {
    let name = match freedom {
        Freedom::Turn => "angle",
        Freedom::Slide => "distance",
    };
    let name = CodecName::new(&cadmpeg_ir::codec_id!("solidcraft"), name)?;
    match joint.native_options.get(&name)? {
        NativeOption::Angle(Dimension::Literal(angle)) => Some(angle.get()),
        NativeOption::Length(Dimension::Literal(length)) => Some(length.get()),
        _ => None,
    }
}

/// The record of `joint`, with the transform of an occurrence by `placement`.
/// The z axes of a joint record oppose, and `flip` makes them agree.
pub(super) fn joint_record(
    joint: &Joint,
    id: u64,
    name: &str,
    plan: &AssemblyPlan,
    placement: impl Fn(&OccurrenceId) -> Option<Transform>,
) -> Result<Value, cadmpeg_core::CodecError> {
    use cadmpeg_ir::design::ops::shared::{JointConnector, JointKind, JointMotion};
    use cadmpeg_ir::design::selection::StepRef;
    let fail = || cadmpeg_core::CodecError::NotImplemented("unsupported joint".into());
    let JointKind::Motion {
        motion,
        axes,
        limits,
        drives,
        offset,
    } = &joint.kind
    else {
        return Err(fail());
    };
    if axes.is_some() || !drives.is_empty() {
        return Err(fail());
    }
    let (kind, freedoms): (_, &[Freedom]) = match motion {
        JointMotion::Rigid => ("rigid", &[]),
        JointMotion::Ball => ("ball", &[]),
        JointMotion::Revolute { axis: FrameAxis::Z } => ("revolute", &[Freedom::Turn]),
        JointMotion::Slider { axis: FrameAxis::Z } => ("slider", &[Freedom::Slide]),
        JointMotion::Cylindrical { axis: FrameAxis::Z } => {
            ("cylindrical", &[Freedom::Turn, Freedom::Slide])
        }
        _ => return Err(fail()),
    };
    let length = |v: &Option<Dimension<Length>>| match v {
        None => Ok(0.0),
        Some(Dimension::Literal(v)) => Ok(v.get()),
        _ => Err(fail()),
    };
    let along = length(&offset.z)?;
    let angle = match &offset.angle {
        None if joint.half_turned(&placement) => std::f64::consts::PI,
        None => 0.0,
        Some(Dimension::Literal(v)) => v.get(),
        _ => return Err(fail()),
    };
    let mut ranges = limits
        .iter()
        .map(|limit| limit_record(limit, along, angle))
        .collect::<Option<BTreeMap<_, _>>>()
        .ok_or_else(fail)?;
    let limits: Vec<_> = freedoms
        .iter()
        .map(|freedom| ranges.remove(freedom).unwrap_or(Value::Null))
        .collect();
    if !ranges.is_empty() {
        return Err(fail());
    }
    let connector = |connector: &JointConnector| -> Result<Value, cadmpeg_core::CodecError> {
        let (path, frame) = connector.component_frame().ok_or_else(fail)?;
        let component = path.and_then(|path| path.0.last()).ok_or_else(fail)?;
        let StepRef::Occurrence(component) = &component.occurrence else {
            return Err(fail());
        };
        let occurrence = plan.occurrences.get(component).ok_or_else(fail)?;
        let rows = frame.affine_rows();
        let [x, z, origin] = [0, 2, 3].map(|column| rows.map(|row| row[column]));
        Ok(
            json!({"occurrence": occurrence, "snap": {"type": "frame", "origin": origin, "x": x, "z": z}}),
        )
    };
    let mut record = json!({"id": id, "name": name, "kind": kind, "a": connector(&joint.connectors[0])?, "b": connector(&joint.connectors[1])?, "offset_xy": [length(&offset.x)?, length(&offset.y)?], "offset": along, "angle": angle, "flip": joint.opposed(&placement) != Some(true)});
    if !freedoms.is_empty() {
        record["limits"] = json!(limits);
        let values = freedoms.iter().map(|freedom| coordinate(joint, *freedom));
        if let Some(values) = values.collect::<Option<Vec<_>>>() {
            record["values"] = json!(values);
        }
    }
    Ok(record)
}

pub(super) fn body_appearances(ir: &CadIr, bodies: &BTreeMap<BodyId, String>) -> Value {
    let display = DisplayIndex::of(ir);
    let mut looks = Map::new();
    for (id, name) in bodies {
        let Some(look) = display.look(id) else {
            continue;
        };
        let Some(color) = look.color else { continue };
        let channels = [color.r.get(), color.g.get(), color.b.get()]
            .map(|c| cadmpeg_core::convert::truncate_f64_to_u8((c * 255.0).round()));
        let [Some(r), Some(g), Some(b)] = channels else {
            continue;
        };
        let appearance = look
            .appearance
            .and_then(|appearance| appearance.name.as_deref())
            .unwrap_or("Custom");
        looks.insert(
            name.clone(),
            json!({"name": appearance, "color": [r, g, b], "opacity": color.a.get()}),
        );
    }
    json!({"bodies": looks})
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::appearance::AppearanceTarget;
    use cadmpeg_ir::design::ops::shared::JointKind;
    use cadmpeg_ir::topology::Color;

    fn assembly_ir() -> CadIr {
        displaced_ir(false, [0.0, 0.0], 0.0, 0.0)
    }

    fn displaced_ir(flip: bool, offset_xy: [f64; 2], offset: f64, angle: f64) -> CadIr {
        crate::test_support::design_ir(&json!({
            "format": "solidcraft/87", "name": "Assembly", "units": "mm",
            "params": [], "features": [],
            "components": [{"id": 1, "name": "Part", "parent": 0}],
            "occurrences": [
                {"id": 1, "component": 1, "parent": 0},
                {"id": 2, "component": 1, "parent": 0}
            ],
            "assembly": {"joints": [{
                "id": 1, "name": "Joint", "kind": "rigid",
                "flip": flip, "offset_xy": offset_xy, "offset": offset, "angle": angle,
                "a": {"occurrence": 1, "snap": {"type": "frame", "origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]}},
                "b": {"occurrence": 2, "snap": {"type": "frame", "origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]}}
            }]}
        }))
    }

    /// The record of the one joint of `ir`, whose parts lie at the origin.
    fn joint_of(ir: &CadIr) -> Result<Value, cadmpeg_core::CodecError> {
        joint_placed(ir, |_| Some(Transform::identity()))
    }

    /// The record of the one joint of `ir`, whose parts `placement` places.
    fn joint_placed(
        ir: &CadIr,
        placement: impl Fn(&OccurrenceId) -> Option<Transform>,
    ) -> Result<Value, cadmpeg_core::CodecError> {
        let plan = AssemblyPlan::build(ir).unwrap();
        let [feature] = ir.design.features.as_slice() else {
            panic!("one feature")
        };
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            panic!("a joint")
        };
        joint_record(joint, 1, "Joint", &plan, placement)
    }

    #[test]
    fn the_flip_of_a_joint_record_states_the_sense_of_its_frames() {
        use cadmpeg_ir::design::ops::shared::Alignment;

        let mut ir = assembly_ir();
        for (alignment, flip) in [
            (None, true),
            (Some(Alignment::Aligned), true),
            (Some(Alignment::Opposed), false),
            (Some(Alignment::Nearest), true),
        ] {
            let FeatureOperation::Joint(joint) = &mut ir.design.features[0].definition.operation
            else {
                panic!("a joint")
            };
            joint.alignment = alignment;
            assert_eq!(joint_of(&ir).unwrap()["flip"], flip);
        }
    }

    #[test]
    fn a_displaced_joint_record_is_written_as_it_was_read() {
        for flip in [false, true] {
            let record = joint_of(&displaced_ir(flip, [1.0, 2.0], 10.0, 0.5)).unwrap();
            assert_eq!(record["flip"], flip);
            assert_eq!(record["offset_xy"], json!([1.0, 2.0]));
            assert_eq!(record["offset"], 10.0);
            assert_eq!(record["angle"], 0.5);
        }
    }

    /// The second part lies turned by a half turn about x, y or z.
    #[test]
    fn a_joint_without_a_stated_sense_takes_it_from_the_placed_parts() {
        use std::f64::consts::PI;

        let mut ir = assembly_ir();
        let FeatureOperation::Joint(joint) = &mut ir.design.features[0].definition.operation else {
            panic!("a joint")
        };
        joint.alignment = None;
        let JointKind::Motion { offset, .. } = &mut joint.kind else {
            panic!("a motion")
        };
        offset.angle = None;
        for ([x, y, z], flip, angle) in [
            ([1.0, 1.0, 1.0], true, 0.0),
            ([1.0, -1.0, -1.0], false, 0.0),
            ([-1.0, 1.0, -1.0], false, PI),
            ([-1.0, -1.0, 1.0], true, PI),
        ] {
            let record = joint_placed(&ir, |id| {
                if id.as_str().ends_with("#1") {
                    return Some(Transform::identity());
                }
                Transform::affine([[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0]])
            })
            .unwrap();
            assert_eq!(record["flip"], flip, "{record}");
            assert_eq!(record["angle"], angle, "{record}");
        }
    }

    #[test]
    fn a_joint_side_without_a_resolved_frame_is_written_from_its_steps() {
        use cadmpeg_ir::design::ops::shared::JointConnector;

        let mut ir = assembly_ir();
        let stated = joint_of(&ir).unwrap();
        let FeatureOperation::Joint(joint) = &mut ir.design.features[0].definition.operation else {
            panic!("a joint")
        };
        for connector in &mut joint.connectors {
            let JointConnector::Frame(frame) = connector else {
                panic!("a frame")
            };
            frame.resolved = None;
        }
        assert_eq!(joint_of(&ir).unwrap(), stated);
    }

    #[test]
    fn root_product_definition_precedes_scope_order() {
        let mut ir = assembly_ir();
        let root = ir
            .model
            .product_definitions
            .iter()
            .find(|product| product.is_root())
            .unwrap()
            .id
            .clone();
        let component = ir
            .model
            .product_definitions
            .iter()
            .find(|product| !product.is_root())
            .unwrap()
            .id
            .clone();
        let mut component_scope = ir.design.scopes[0].clone();
        component_scope.definition = component.clone();
        ir.design.scopes.insert(0, component_scope);

        let plan = AssemblyPlan::build(&ir).unwrap();
        assert_eq!(plan.components[&root], 0);
        assert_ne!(plan.components[&component], 0);
    }

    #[test]
    fn suppressed_occurrence_leaves_the_shared_component() {
        let mut ir = assembly_ir();
        ir.model.occurrences[0].suppressed = Some(true);
        ir.model.occurrences[0].visible = Some(false);
        let plan = AssemblyPlan::build(&ir).unwrap();
        assert_eq!(
            plan.omitted_occurrences,
            BTreeSet::from([ir.model.occurrences[0].id.clone()])
        );
        assert!(plan.omitted_components.is_empty());
        assert_eq!(plan.component_records.len(), 1);
        assert_eq!(plan.occurrence_records.len(), 1);
        assert!(plan.hidden_occurrences.is_empty());
        assert!(!plan.occurrences.contains_key(&ir.model.occurrences[0].id));
    }

    #[test]
    fn refuses_a_suppressed_root_occurrence() {
        let mut ir = assembly_ir();
        let root = ir
            .model
            .product_definitions
            .iter()
            .find(|product| product.is_root())
            .unwrap()
            .id
            .clone();
        let mut occurrence = Occurrence::new(
            "test:model:occurrence#root".try_into().unwrap(),
            root,
            Some(cadmpeg_ir::transform::Transform::default()),
        );
        ir.model.occurrences.push(occurrence.clone());
        assert!(AssemblyPlan::build(&ir).is_ok());
        ir.model.occurrences.pop();
        occurrence.suppressed = Some(true);
        ir.model.occurrences.push(occurrence);
        let Err(cadmpeg_core::CodecError::NotImplemented(reason)) = AssemblyPlan::build(&ir) else {
            panic!("a suppressed root occurrence is refused");
        };
        assert_eq!(reason, "unsupported occurrence state");
    }

    #[test]
    fn refuses_overridden_occurrences_and_maps_hidden_paths() {
        let mut ir = assembly_ir();
        ir.model.occurrences[0].visible = Some(false);
        let plan = AssemblyPlan::build(&ir).unwrap();
        assert_eq!(plan.hidden_occurrences, [vec![1]]);

        let mut ir = assembly_ir();
        ir.model.occurrences[0]
            .overrides
            .push(cadmpeg_ir::products::NestedOverride {
                path: cadmpeg_ir::design::selection::OccurrencePath(Vec::new()),
                transform: None,
                suppressed: None,
                visible: None,
                representation: None,
            });
        assert!(matches!(
            AssemblyPlan::build(&ir),
            Err(cadmpeg_core::CodecError::NotImplemented(_))
        ));
    }

    #[test]
    fn writes_body_color_and_opacity() {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let body = ir.geometry.bodies[0].id.clone();
        ir.geometry.bodies[0].color = None;
        cadmpeg_test_support::appearance::bind_color(
            &mut ir,
            AppearanceTarget::Body(body.clone()),
            "Red",
            Color::new(1.0, 0.0, 0.5, 0.75),
        );
        let bodies = BTreeMap::from([(body, "Body1".into())]);
        assert_eq!(
            body_appearances(&ir, &bodies),
            json!({"bodies": {"Body1": {"name": "Red", "color": [255, 0, 128], "opacity": 0.75}}})
        );
        ir.geometry.bodies[0].color = Color::new(0.0, 0.0, 1.0, 1.0);
        assert_eq!(
            body_appearances(&ir, &bodies),
            json!({"bodies": {"Body1": {"name": "Custom", "color": [0, 0, 255], "opacity": 1.0}}})
        );
    }
}
