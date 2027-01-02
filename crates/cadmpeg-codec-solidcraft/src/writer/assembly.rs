// SPDX-License-Identifier: Apache-2.0
//! Assembly presentation records.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::appearance::AppearanceBinding;
use cadmpeg_ir::codec::write::ArenaDisposition;
use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::design::ops::shared::{AxisLimits, Bounds, Joint, JointConnector};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickTarget, Picked, StepRef, Witness};
use cadmpeg_ir::display::{DisplayIndex, Look};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::queries::presence::Presence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::string_values::string_values;
use cadmpeg_ir::topology::Face;
use cadmpeg_ir::transform::Transform;
use serde_json::{Map, Value};

use super::lower::{Lineage, LoweredFeature};
use super::references::ResolvedFace;
use crate::loss::SolidcraftLossCode;

// resource-cap: MAX_OCCURRENCE_PATH_DEPTH = N
const MAX_OCCURRENCE_PATH_DEPTH: usize = 64;
// resource-cap: MAX_OCCURRENCE_PATHS = N
const MAX_OCCURRENCE_PATHS: usize = 100_000;

struct OccurrenceEdge {
    id: u64,
    component: u64,
}

pub(super) struct AssemblyPlan {
    /// The name of the part that is the design of the document, where the
    /// root definition only places that part.
    pub document_name: Option<String>,
    pub components: BTreeMap<cadmpeg_ir::ids::ProductDefinitionId, u64>,
    pub occurrences: BTreeMap<cadmpeg_ir::ids::OccurrenceId, u64>,
    pub component_records: Vec<Value>,
    pub occurrence_records: Vec<Value>,
    pub has_grounded_occurrence: bool,
    pub hidden_occurrences: Vec<Vec<u64>>,
    /// The occurrence of each hidden state whose path has a step without a record.
    pub unwritten_hides: Vec<OccurrenceId>,
    /// Occurrences that state no placement transform and were placed at the origin.
    pub unplaced_occurrences: Vec<OccurrenceId>,
    /// Suppressed occurrences, and the occurrences inside omitted components.
    pub omitted_occurrences: BTreeSet<OccurrenceId>,
    /// Components that only suppressed occurrences reach. Each keeps its id in
    /// `components`.
    pub omitted_components: BTreeSet<ProductDefinitionId>,
}

fn refuse_configured_suppression(ir: &CadIr) -> Result<(), CodecError> {
    for scope in &ir.design.scopes {
        if scope.active_configuration.is_none() && scope.active_arrangements.is_empty() {
            continue;
        }
        let states = ir
            .configured_occurrence_states(&scope.definition, scope.active_configuration.as_ref())
            .map_err(|error| CodecError::NotImplemented(error.to_string()))?;
        for occurrence in &ir.model.occurrences {
            let Some(state) = states.get(&occurrence.id) else {
                continue;
            };
            if state.suppressed.unwrap_or(false) != occurrence.suppressed.unwrap_or(false) {
                return Err(CodecError::NotImplemented(format!(
                    "the active configuration or arrangement changes the suppression of occurrence {}",
                    occurrence.id
                )));
            }
        }
    }
    Ok(())
}

/// The paths from the root of what the occurrences in `hides` hide. Each hides
/// what the paths below it say, itself where such a path is empty, and does so
/// in each placement of the component that holds it.
fn hidden_occurrence_paths(
    edges_by_parent: &BTreeMap<u64, Vec<OccurrenceEdge>>,
    hides: &BTreeMap<u64, Vec<Vec<u64>>>,
) -> Result<Vec<Vec<u64>>, CodecError> {
    if hides.is_empty() {
        return Ok(Vec::new());
    }
    let depth_limit = MAX_OCCURRENCE_PATH_DEPTH.checked_add(1).ok_or_else(|| {
        CodecError::NotImplemented(
            "hidden occurrence path exceeds the placement depth limit".into(),
        )
    })?;
    let mut descent =
        cadmpeg_core::graph::Descent::new(cadmpeg_core::decode::u64_from_index(depth_limit));
    descent.start(0_u64);
    while let Some((parent, index)) =
        descent.next_edge(|parent| edges_by_parent.get(&parent).map_or(0, Vec::len))
    {
        let edge = &edges_by_parent[&parent][index];
        if edges_by_parent.contains_key(&edge.component) {
            if let Err(refusal) = descent.enter(edge.component) {
                return Err(CodecError::NotImplemented(match refusal {
                    cadmpeg_core::graph::Refusal::Cycle => {
                        "hidden occurrence paths contain a component cycle".into()
                    }
                    cadmpeg_core::graph::Refusal::Depth => {
                        "hidden occurrence path exceeds the placement depth limit".into()
                    }
                }));
            }
        }
    }
    let mut found = BTreeSet::new();
    let mut paths = BTreeSet::new();
    let mut stack = vec![(0_u64, Vec::new())];
    let mut placements = 0;
    while let Some((parent, path)) = stack.pop() {
        for edge in edges_by_parent.get(&parent).into_iter().flatten().rev() {
            if path.len() == MAX_OCCURRENCE_PATH_DEPTH {
                return Err(CodecError::NotImplemented(
                    "hidden occurrence path exceeds the placement depth limit".into(),
                ));
            }
            placements += 1;
            if placements > MAX_OCCURRENCE_PATHS {
                return Err(CodecError::NotImplemented(
                    "hidden occurrence paths exceed the placement count limit".into(),
                ));
            }
            let mut child_path = path.clone();
            child_path.push(edge.id);
            for below in hides.get(&edge.id).into_iter().flatten() {
                found.insert(edge.id);
                if child_path.len() + below.len() > MAX_OCCURRENCE_PATH_DEPTH
                    || paths.len() == MAX_OCCURRENCE_PATHS
                {
                    return Err(CodecError::NotImplemented(
                        "hidden occurrence paths exceed the placement limits".into(),
                    ));
                }
                paths.insert([child_path.as_slice(), below].concat());
            }
            if edges_by_parent.contains_key(&edge.component) {
                stack.push((edge.component, child_path));
            }
        }
    }
    if found.len() != hides.len() {
        return Err(CodecError::NotImplemented(
            "hidden occurrence is unreachable from the assembly root".into(),
        ));
    }
    Ok(paths.into_iter().collect())
}

/// Whether `placed` puts its definition where the definition is, and changes
/// nothing of it.
fn places_plainly(placed: &cadmpeg_ir::products::Occurrence) -> bool {
    let identity = cadmpeg_ir::transform::Transform::default().affine_rows();
    placed.transform.unwrap_or_default().affine_rows() == identity
        && placed.suppressed != Some(true)
        && placed.visible != Some(false)
        && placed.overrides.is_empty()
}

/// `ir` with the bodies of a design in the definition of that design.
///
/// A format that gives each body a place of its own states a body of a
/// design as a definition that holds only the body, placed once and plainly
/// in the definition of the design. The body is one that the design makes
/// when a current state of the design names it.
pub(super) fn with_own_bodies(ir: &CadIr) -> std::borrow::Cow<'_, CadIr> {
    let mut held = Vec::new();
    for holder in &ir.model.product_definitions {
        let holds_only_bodies = !holder.is_root()
            && !holder.bodies.is_empty()
            && holder.occurrences.is_empty()
            && holder.instance_bodies.is_empty()
            && holder.active != Some(false)
            && !ir
                .design
                .scopes
                .iter()
                .any(|scope| scope.definition == holder.id);
        if !holds_only_bodies {
            continue;
        }
        let mut places = ir
            .model
            .occurrences
            .iter()
            .filter(|occurrence| occurrence.prototype == holder.id);
        let (Some(placed), None) = (places.next(), places.next()) else {
            continue;
        };
        let scope = ir
            .model
            .product_definitions
            .iter()
            .find(|owner| owner.occurrences.contains(&placed.id))
            .and_then(|owner| {
                ir.design
                    .scopes
                    .iter()
                    .find(|scope| scope.definition == owner.id)
            });
        let Some(scope) = scope else {
            continue;
        };
        let makes = |body| {
            scope
                .current
                .iter()
                .any(|state| state.bodies.contains(body))
        };
        if places_plainly(placed)
            && !scope.occurrences.contains_key(&placed.id)
            && holder.bodies.iter().all(makes)
        {
            held.push((
                holder.id.clone(),
                placed.id.clone(),
                scope.definition.clone(),
            ));
        }
    }
    if held.is_empty() {
        return std::borrow::Cow::Borrowed(ir);
    }
    let mut own = ir.clone();
    for (holder, placed, owner) in held {
        let position = own
            .model
            .product_definitions
            .iter()
            .position(|product| product.id == holder);
        let Some(position) = position else {
            continue;
        };
        let bodies = own.model.product_definitions.remove(position).bodies;
        own.model
            .occurrences
            .retain(|occurrence| occurrence.id != placed);
        for product in &mut own.model.product_definitions {
            if product.id == owner {
                product
                    .occurrences
                    .retain(|occurrence| *occurrence != placed);
                product.bodies.extend(bodies.iter().cloned());
                product.bodies.sort();
            }
        }
    }
    std::borrow::Cow::Owned(own)
}

/// The one part of a document whose root definition holds nothing and only
/// places that part, once and where the part is. A format that has a stage
/// above its parts states a part in this way, and the part is then the
/// design of the document.
fn sole_part<'a>(
    ir: &'a CadIr,
    root: &ProductDefinitionId,
) -> Option<(
    &'a cadmpeg_ir::products::ProductDefinition,
    &'a cadmpeg_ir::products::Occurrence,
)> {
    let [first, second] = ir.model.product_definitions.as_slice() else {
        return None;
    };
    let (holder, part) = if &first.id == root {
        (first, second)
    } else {
        (second, first)
    };
    let [placed] = ir.model.occurrences.as_slice() else {
        return None;
    };
    let plain = placed.prototype == part.id && places_plainly(placed);
    let holds_nothing = &holder.id == root
        && holder.bodies.is_empty()
        && holder.occurrences.as_slice() == [placed.id.clone()]
        && !ir
            .design
            .scopes
            .iter()
            .any(|scope| &scope.definition == root);
    (plain && holds_nothing && part.occurrences.is_empty()).then_some((part, placed))
}

impl AssemblyPlan {
    pub(super) fn build(ir: &CadIr) -> Result<Self, CodecError> {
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
        let sole = root.and_then(|root| sole_part(ir, root));
        if let Some((part, _)) = sole {
            components.insert(part.id.clone(), 0);
        }
        for product in &ir.model.product_definitions {
            if product.active == Some(false) || !product.instance_bodies.is_empty() {
                return Err(CodecError::NotImplemented(format!(
                    "unsupported assembly state for product {}",
                    product.id
                )));
            }
            if !components.contains_key(&product.id) {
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
                    return Err(CodecError::NotImplemented(
                        "occurrence has multiple owners".into(),
                    ));
                }
            }
        }
        refuse_configured_suppression(ir)?;
        let omitted_components: BTreeSet<_> = Presence::new(ir)
            .absent_parts()
            .definitions
            .into_iter()
            .cloned()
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
                .filter(|occurrence| sole.is_none_or(|(_, placed)| placed.id != occurrence.id))
        };
        let mut occurrences = BTreeMap::new();
        let mut occurrence_records = Vec::new();
        let mut unplaced_occurrences = Vec::new();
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
            let only_hides = |nested: &NestedOverride| {
                *nested
                    == NestedOverride {
                        visible: Some(false),
                        ..NestedOverride::new(nested.path.clone())
                    }
            };
            if occurrence.suppressed == Some(true) || !occurrence.overrides.iter().all(only_hides) {
                return Err(CodecError::NotImplemented(
                    "unsupported occurrence state".into(),
                ));
            }
            let Some(&parent) = owners.get(&occurrence.id) else {
                if Some(&occurrence.prototype) == root {
                    continue;
                }
                return Err(CodecError::NotImplemented("occurrence has no owner".into()));
            };
            let component = *components
                .get(&occurrence.prototype)
                .ok_or_else(|| CodecError::NotImplemented("occurrence prototype missing".into()))?;
            let id = cadmpeg_core::decode::u64_from_index(occurrences.len() + 1);
            if occurrences.insert(occurrence.id.clone(), id).is_some() {
                return Err(CodecError::NotImplemented(
                    "occurrence identity is ambiguous".into(),
                ));
            }
            edges_by_parent
                .entry(parent)
                .or_default()
                .push(OccurrenceEdge { id, component });
            if occurrence.transform.is_none() {
                unplaced_occurrences.push(occurrence.id.clone());
            }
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
        let mut hides = BTreeMap::<u64, Vec<Vec<u64>>>::new();
        let mut unwritten_hides = Vec::new();
        for occurrence in written() {
            let mut hide =
                |below: Option<Vec<u64>>| match occurrences.get(&occurrence.id).copied().zip(below)
                {
                    Some((id, below)) => hides.entry(id).or_default().push(below),
                    None => unwritten_hides.push(occurrence.id.clone()),
                };
            if occurrence.visible == Some(false) {
                hide(Some(Vec::new()));
            }
            for nested in &occurrence.overrides {
                let steps = nested.path.0.iter().map(|step| match &step.occurrence {
                    StepRef::Occurrence(step) => occurrences.get(step).copied(),
                    StepRef::Native(_) => None,
                });
                hide(steps.collect());
            }
        }
        let hidden_occurrences = hidden_occurrence_paths(&edges_by_parent, &hides)?;
        let component_records = ir.model.product_definitions.iter().filter_map(|product| {
            let id = *components.get(&product.id)?;
            if id == 0 || omitted_components.contains(&product.id) { return None; }
            let parent=first_parent.get(&product.id).copied().unwrap_or(0);
            Some(json!({"id": id, "name": product.name().unwrap_or("Component"), "parent": parent}))
        }).collect();
        Ok(Self {
            document_name: sole.and_then(|(part, _)| part.name().map(str::to_owned)),
            components,
            occurrences,
            component_records,
            occurrence_records,
            has_grounded_occurrence,
            hidden_occurrences,
            unwritten_hides,
            unplaced_occurrences,
            omitted_occurrences,
            omitted_components,
        })
    }

    /// Whether the design is one part: each definition but the root is an
    /// external document that no occurrence places and that holds no body and
    /// no feature.
    pub(super) fn is_part(&self, ir: &CadIr) -> bool {
        let is_root = |id| self.components.get(id) == Some(&0);
        ir.model.occurrences.is_empty()
            && ir.model.product_definitions.iter().all(|product| {
                is_root(&product.id)
                    || (matches!(product.storage, Storage::External(_))
                        && product.bodies.is_empty())
            })
            && ir
                .design
                .features
                .iter()
                .all(|feature| feature.component.as_ref().is_none_or(is_root))
    }

    pub(super) fn has_omissions(&self) -> bool {
        !self.omitted_occurrences.is_empty()
    }

    pub(super) fn writes(&self, product: &ProductDefinition) -> bool {
        !self.omitted_components.contains(&product.id)
    }

    pub(super) fn holds_bodies(&self, ir: &CadIr) -> bool {
        ir.model
            .product_definitions
            .iter()
            .any(|product| self.writes(product) && !product.bodies.is_empty())
    }

    pub(super) fn omitted_operand(
        &self,
        feature: &Feature,
    ) -> Result<Option<&OccurrenceId>, CodecError> {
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
                let mut named = BTreeSet::new();
                string_values(&**joint, &mut |name| {
                    named.insert(name.to_owned());
                })?;
                let mut omitted = self.omitted_occurrences.iter();
                Ok(omitted.find(|id| named.contains(id.as_str())))
            }
            _ => Ok(None),
        }
    }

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
        losses.extend(self.unwritten_hides.iter().map(|id| {
            SolidcraftLossCode::WriterHiddenOccurrenceOmitted.note(format!(
                "The document does not state a hidden state that occurrence {id} gives. A step of its path has no record or is not resolved."
            ))
            .with_entity(id.as_str())
        }));
        losses.extend(
            cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
                "SolidCraft",
                "places occurrences without a stated placement at the origin",
                self.unplaced_occurrences.iter().map(OccurrenceId::as_str),
            ),
        );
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

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Freedom {
    Turn,
    Slide,
}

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

fn coordinate(joint: &Joint, freedom: Freedom) -> Option<(CodecName, f64)> {
    let name = match freedom {
        Freedom::Turn => "angle",
        Freedom::Slide => "distance",
    };
    let name = CodecName::new(&cadmpeg_ir::codec_id!("solidcraft"), name)?;
    let value = match joint.native_options.get(&name)? {
        NativeOption::Angle(Dimension::Literal(angle)) => angle.get(),
        NativeOption::Length(Dimension::Literal(length)) => length.get(),
        _ => return None,
    };
    Some((name, value))
}

/// The joint origin of `connector`, a frame on an occurrence.
pub(super) fn joint_origin(
    connector: &JointConnector,
    plan: &AssemblyPlan,
) -> Result<Value, &'static str> {
    let (path, frame) = connector
        .component_frame()
        .ok_or("has a connector without a frame, which has no snap")?;
    let Some(StepRef::Occurrence(component)) = path
        .and_then(|path| path.0.last())
        .map(|step| &step.occurrence)
    else {
        return Err("has a connector on no occurrence, which has no snap");
    };
    let occurrence = plan
        .occurrences
        .get(component)
        .ok_or("names an occurrence that has no record")?;
    let rows = frame.affine_rows();
    let [x, z, origin] = [0, 2, 3].map(|column| rows.map(|row| row[column]));
    Ok(
        json!({"occurrence": occurrence, "snap": {"type": "frame", "origin": origin, "x": x, "z": z}}),
    )
}

pub(super) fn joint_record(
    joint: &Joint,
    id: u64,
    name: &str,
    plan: &AssemblyPlan,
    placement: impl Fn(&OccurrenceId) -> Option<Transform>,
) -> Result<(Value, Option<LossNote>), CodecError> {
    use cadmpeg_ir::design::ops::shared::{JointKind, JointMotion};
    let refuse =
        |reason: &str| CodecError::NotImplemented(format!("joint {name} {reason} in SolidCraft"));
    let connector = |connector: &JointConnector| joint_origin(connector, plan).map_err(&refuse);
    let [a, b] = [&joint.connectors[0], &joint.connectors[1]].map(connector);
    let flip = joint.opposed(&placement) != Some(true);
    let mut record = json!({"id": id, "name": name, "a": a?, "b": b?, "flip": flip});
    let mut unwritten = joint.native_options.clone();
    let mut unwritten_limits = 0_usize;
    match &joint.kind {
        JointKind::Parallel => record["kind"] = json!("parallel"),
        JointKind::Perpendicular => record["kind"] = json!("perpendicular"),
        JointKind::Angle {
            angle: Some(Dimension::Literal(angle)),
            limits: None,
        } => {
            record["kind"] = json!("angle");
            record["angle"] = json!(angle.get());
        }
        JointKind::Angle { .. } => {
            return Err(refuse(
                "has a limited, bound, or unread angle, which has no record",
            ));
        }
        JointKind::Motion {
            motion,
            axes,
            limits,
            drives,
            offset,
        } => {
            if axes.is_some() {
                return Err(refuse(
                    "moves along axes of a frame of its own, which has no record",
                ));
            }
            if !drives.is_empty() {
                return Err(refuse("has a drive, which has no record"));
            }
            let (kind, freedoms): (_, &[Freedom]) = match motion {
                JointMotion::Rigid => ("rigid", &[]),
                JointMotion::Ball => ("ball", &[]),
                JointMotion::Revolute { axis: FrameAxis::Z } => ("revolute", &[Freedom::Turn]),
                JointMotion::Slider { axis: FrameAxis::Z } => ("slider", &[Freedom::Slide]),
                JointMotion::Cylindrical { axis: FrameAxis::Z } => {
                    ("cylindrical", &[Freedom::Turn, Freedom::Slide])
                }
                _ => return Err(refuse("has a motion that has no record")),
            };
            let bound = || refuse("has a displacement that a parameter gives, which has no record");
            let length = |v: &Option<Dimension<Length>>| match v {
                None => Ok(0.0),
                Some(Dimension::Literal(v)) => Ok(v.get()),
                _ => Err(bound()),
            };
            let along = length(&offset.z)?;
            let angle = match &offset.angle {
                None if joint.half_turned(&placement) => std::f64::consts::PI,
                None => 0.0,
                Some(Dimension::Literal(v)) => v.get(),
                _ => return Err(bound()),
            };
            let mut ranges = BTreeMap::new();
            for limit in limits {
                match limit_record(limit, along, angle) {
                    Some((freedom, range)) if freedoms.contains(&freedom) => {
                        ranges.insert(freedom, range);
                    }
                    _ => unwritten_limits += 1,
                }
            }
            let limits: Vec<_> = freedoms
                .iter()
                .map(|freedom| ranges.remove(freedom).unwrap_or(Value::Null))
                .collect();
            record["kind"] = json!(kind);
            record["offset_xy"] = json!([length(&offset.x)?, length(&offset.y)?]);
            record["offset"] = json!(along);
            record["angle"] = json!(angle);
            if !freedoms.is_empty() {
                record["limits"] = json!(limits);
                let values = freedoms.iter().map(|freedom| coordinate(joint, *freedom));
                if let Some(values) = values.collect::<Option<Vec<_>>>() {
                    let (names, values): (Vec<_>, Vec<_>) = values.into_iter().unzip();
                    record["values"] = json!(values);
                    unwritten.retain(|option, _| !names.contains(option));
                }
            }
        }
        _ => return Err(refuse("is of a kind that has no record")),
    }
    let loss = (!unwritten.is_empty() || unwritten_limits > 0).then(|| {
        let mut omitted: Vec<_> = unwritten.keys().map(CodecName::to_string).collect();
        if unwritten_limits > 0 {
            omitted.push(format!("{unwritten_limits} limits"));
        }
        SolidcraftLossCode::WriterJointOptionOmitted.note(format!(
            "The writer omits {} of joint {name}. No joint record states them.",
            omitted.join(", ")
        ))
    });
    Ok((record, loss))
}

/// The looks that the document states, and what stays behind.
pub(super) struct Appearances {
    pub record: Value,
    /// The written names of the hidden bodies.
    pub hidden_bodies: Vec<String>,
    pub losses: Vec<LossNote>,
    pub coverage: ArenaDisposition,
}

/// The looks of the bodies that `lineage` names, and of the faces that the
/// name table names after a feature that `lineage` holds.
pub(super) fn appearances(ir: &CadIr, lineage: &Lineage) -> Appearances {
    let display = DisplayIndex::of(ir);
    let look_record = |look: &Look<'_>| {
        let color = look.color?;
        let [r, g, b, _] = color.to_rgba8();
        let name = look
            .appearance
            .and_then(|appearance| appearance.name.as_deref())
            .unwrap_or("Custom");
        Some(json!({"name": name, "color": [r, g, b], "opacity": color.a.get()}))
    };
    let mut omitted = Vec::new();
    // Whether the written look of the record says all that is bound to it.
    let says_all = |bindings: &[&AppearanceBinding]| match bindings {
        [] => true,
        [only] => {
            display.shows(only)
                && only.channels.is_empty()
                && only.visible.is_none()
                && only.precedence.is_none()
        }
        _ => false,
    };
    let mut bindings = 0;
    let mut complete = true;
    let mut bodies = Map::new();
    let mut hidden_bodies = Vec::new();
    for body in &ir.geometry.bodies {
        let bound = display.bindings(&body.id);
        bindings += bound.len();
        complete &= says_all(bound);
        let look = display.look(&body.id).and_then(|look| look_record(&look));
        let hidden = body.visible == Some(false);
        match lineage.body_ids.get(&body.id) {
            Some(name) => {
                if hidden {
                    hidden_bodies.push(name.clone());
                }
                if let Some(look) = look {
                    bodies.insert(name.clone(), look);
                }
            }
            None if hidden || look.is_some() => omitted.push(body.id.as_str()),
            None => {}
        }
    }
    let records = TopologyRecords::new(&ir.geometry);
    let mut faces = Vec::new();
    for face in &ir.geometry.faces {
        let bound = display.bindings(&face.id);
        bindings += bound.len();
        complete &= says_all(bound);
        let Some(look) = display.stated(&face.id).and_then(|look| look_record(&look)) else {
            continue;
        };
        match named_face(ir, lineage, &records, face) {
            Some(named) => faces.push(
                json!({"body": named.body, "point": named.point, "name": named.name, "look": look}),
            ),
            None => omitted.push(face.id.as_str()),
        }
    }
    let mut record = json!({"bodies": bodies});
    if !faces.is_empty() {
        record["faces"] = json!(faces);
    }
    let used: BTreeSet<_> = (ir.model.appearance_bindings.iter())
        .map(|binding| &binding.appearance)
        .collect();
    let reduced_appearances: Vec<&str> = ir
        .model
        .appearances
        .iter()
        .filter(|look| {
            !look.properties.is_empty()
                || !look.textures.is_empty()
                || look.physical_token.is_some()
                || look.library_id.is_some()
                || look.asset_guid.is_some()
                || look.visual_guid.is_some()
                || look.category.is_some()
        })
        .map(|look| look.id.as_str())
        .collect();
    let precedence_bindings: Vec<&str> = ir
        .model
        .appearance_bindings
        .iter()
        .filter(|binding| binding.precedence.is_some())
        .map(|binding| binding.id.as_str())
        .collect();
    complete &= bindings == ir.model.appearance_bindings.len()
        && reduced_appearances.is_empty()
        && precedence_bindings.is_empty()
        && ir
            .model
            .appearances
            .iter()
            .all(|look| used.contains(&look.id));
    let mut losses = Vec::new();
    if let Some(first) = omitted.first() {
        losses.push(SolidcraftLossCode::WriterLookOmitted.note(format!(
            "The writer omits the looks of {} bodies and faces, {first} first. No written feature names them.",
            omitted.len()
        )));
    }
    losses.extend(
        cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
            "SolidCraft",
            "omits appearance metadata fields that the format does not hold",
            reduced_appearances,
        ),
    );
    losses.extend(
        cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
            "SolidCraft",
            "does not represent appearance binding precedence",
            precedence_bindings,
        ),
    );
    let coverage = if !complete {
        ArenaDisposition::Omitted
    } else if !omitted.is_empty() {
        ArenaDisposition::Reported
    } else {
        ArenaDisposition::Written
    };
    Appearances {
        record,
        hidden_bodies,
        losses,
        coverage,
    }
}

fn named_face(
    ir: &CadIr,
    lineage: &Lineage,
    records: &TopologyRecords<'_>,
    face: &Face,
) -> Option<ResolvedFace> {
    let entry = ir
        .design
        .names
        .entries()
        .get(&EntityRef::Face(face.id.clone()))?;
    let mut pick = Picked::new(PickTarget::Entity(entry.name.clone()?));
    let surface = records.surfaces(face.surface.as_str())?;
    pick.witness = Some(Witness::of_face(face, &surface.geometry));
    super::references::resolve_face(ir, lineage, &pick, None).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::ops::shared::JointKind;
    use cadmpeg_ir::products::Occurrence;
    use cadmpeg_ir::ExternalDocument;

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

    fn joint_of(ir: &CadIr) -> Result<Value, CodecError> {
        joint_placed(ir, |_| Some(Transform::identity()))
    }

    fn joint_placed(
        ir: &CadIr,
        placement: impl Fn(&OccurrenceId) -> Option<Transform>,
    ) -> Result<Value, CodecError> {
        let plan = AssemblyPlan::build(ir).unwrap();
        let [feature] = ir.design.features.as_slice() else {
            panic!("one feature")
        };
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            panic!("a joint")
        };
        joint_record(joint, 1, "Joint", &plan, placement).map(|(record, _)| record)
    }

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

    /// Only external documents that no occurrence places and that hold no body
    /// leave a part one part.
    #[test]
    fn a_placed_or_an_embedded_definition_makes_a_part_an_assembly() {
        let is_part = |ir: &CadIr| AssemblyPlan::build(ir).unwrap().is_part(ir);
        let definition = |storage| {
            ProductDefinition::new("test:model:definition#other".try_into().unwrap(), storage)
        };
        let assembly = assembly_ir();
        assert!(!is_part(&assembly));
        let mut part = assembly.clone();
        part.model.occurrences.clear();
        part.model
            .product_definitions
            .retain(ProductDefinition::is_root);
        part.model.product_definitions[0].occurrences.clear();
        assert!(is_part(&part));
        let mut embedded = part.clone();
        let mut external = part;
        embedded
            .model
            .product_definitions
            .push(definition(Storage::Embedded));
        assert!(!is_part(&embedded));
        let source = definition(Storage::External(ExternalDocument::default()));
        let placed = Occurrence::new(
            "test:model:occurrence#other".try_into().unwrap(),
            source.id.clone(),
            Some(cadmpeg_ir::transform::Transform::default()),
        );
        external.model.product_definitions.push(source);
        assert!(is_part(&external));
        let mut with_body = external.clone();
        let source = with_body.model.product_definitions.last_mut().unwrap();
        source
            .bodies
            .push("test:model:body#other".try_into().unwrap());
        assert!(!is_part(&with_body));
        let mut with_feature = external.clone();
        let mut features = cadmpeg_test_support::design::cube_with_extrusion()
            .design
            .features;
        assert!(features.iter().all(|feature| feature.component.is_none()));
        with_feature.design.features.clone_from(&features);
        assert!(is_part(&with_feature));
        features[0].component = Some("test:model:definition#other".try_into().unwrap());
        with_feature.design.features = features;
        assert!(!is_part(&with_feature));
        external.model.product_definitions[0]
            .occurrences
            .push(placed.id.clone());
        external.model.occurrences.push(placed);
        assert!(!is_part(&external));
    }

    #[test]
    fn a_body_that_a_definition_only_holds_is_a_body_of_the_design_that_makes_it() {
        let ir = crate::test_support::design_ir(&json!({
            "format": "solidcraft/57", "name": "Held", "units": "mm", "params": [],
            "features": [{"id": 1, "name": "A", "type": "box", "corner": [0, 0, 0],
                "length": "10 mm", "width": "10 mm", "height": "5 mm", "operation": "new_body"}]
        }));
        assert!(matches!(
            with_own_bodies(&ir),
            std::borrow::Cow::Borrowed(_)
        ));
        let design = ir.design.scopes[0].definition.clone();
        let body: BodyId = "test:model:body#held".try_into().unwrap();
        let mut held = ir;
        let holder = ProductDefinition::new(
            "test:model:definition#holder".try_into().unwrap(),
            Storage::Embedded,
        );
        let placed = Occurrence::new(
            "test:model:occurrence#holder".try_into().unwrap(),
            holder.id.clone(),
            Some(cadmpeg_ir::transform::Transform::default()),
        );
        for product in &mut held.model.product_definitions {
            if product.id == design {
                product.occurrences.push(placed.id.clone());
            }
        }
        held.model.product_definitions.push(holder);
        held.model
            .product_definitions
            .last_mut()
            .unwrap()
            .bodies
            .push(body.clone());
        held.model.occurrences.push(placed);
        // No state of the design names the body: the definition is a part.
        assert!(matches!(
            with_own_bodies(&held),
            std::borrow::Cow::Borrowed(_)
        ));
        let root = held.design.scopes[0].roots[0].clone();
        let mut state = cadmpeg_ir::design::evaluation::CurrentState::new(
            cadmpeg_ir::design::refs::Position::Start(root),
            cadmpeg_ir::design::evaluation::EvaluationStatus::Current,
        );
        state.bodies.push(body.clone());
        held.design.scopes[0].current = vec![state];
        let own = with_own_bodies(&held);
        assert!(own.model.occurrences.is_empty());
        let [product] = own.model.product_definitions.as_slice() else {
            panic!("{:?}", own.model.product_definitions);
        };
        assert_eq!(
            (&product.id, product.bodies.as_slice()),
            (&design, &[body][..])
        );
        assert!(product.occurrences.is_empty());
        // A definition that its place hides stays a part.
        held.model.occurrences[0].visible = Some(false);
        assert!(matches!(
            with_own_bodies(&held),
            std::borrow::Cow::Borrowed(_)
        ));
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
        let Err(CodecError::NotImplemented(reason)) = AssemblyPlan::build(&ir) else {
            panic!("a suppressed root occurrence is refused");
        };
        assert_eq!(reason, "unsupported occurrence state");
    }

    #[test]
    fn unplaced_occurrence_and_appearance_metadata_charge_losses() {
        use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
        use cadmpeg_ir::design::configuration::AppearancePrecedence;
        use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId};
        use cadmpeg_ir::topology::Color;

        let mut ir = assembly_ir();
        let root_index = ir
            .model
            .product_definitions
            .iter()
            .position(ProductDefinition::is_root)
            .unwrap();
        let part_id = ir
            .model
            .product_definitions
            .iter()
            .find(|product| !product.is_root())
            .unwrap()
            .id
            .clone();
        let occ_id: OccurrenceId = "test:model:occurrence#unplaced".try_into().unwrap();
        ir.model.product_definitions[root_index]
            .occurrences
            .push(occ_id.clone());
        ir.model
            .occurrences
            .push(Occurrence::new(occ_id.clone(), part_id, None));
        let plan = AssemblyPlan::build(&ir).expect("plan");
        let losses = plan.omission_losses(&ir, &[]);
        assert!(
            losses
                .iter()
                .any(|loss| loss.message.contains(occ_id.as_str())),
            "{losses:?}"
        );

        let mut cube = cadmpeg_ir::examples::unit_cube().unwrap();
        let body_id = cube.geometry.bodies[0].id.clone();
        let app_id = AppearanceId::mint("test:model:appearance#meta").unwrap();
        cube.model.appearances.push(Appearance {
            base_color: Some(Color::new(0.2, 0.4, 0.6, 1.0).unwrap()),
            library_id: Some("lib".to_owned()),
            ..Appearance::new(app_id.clone())
        });
        let binding_id = AppearanceBindingId::mint("test:model:binding#prec").unwrap();
        cube.model.appearance_bindings.push(AppearanceBinding {
            precedence: Some(AppearancePrecedence::Outer),
            ..AppearanceBinding::new(binding_id.clone(), AppearanceTarget::Body(body_id), app_id)
        });
        let looked = super::appearances(&cube, &super::Lineage::default());
        assert_eq!(looked.coverage, super::ArenaDisposition::Omitted);
        assert!(looked
            .losses
            .iter()
            .any(|loss| loss.message.contains("test:model:appearance#meta")));
        assert!(looked
            .losses
            .iter()
            .any(|loss| loss.message.contains(binding_id.as_str())));
    }
}
