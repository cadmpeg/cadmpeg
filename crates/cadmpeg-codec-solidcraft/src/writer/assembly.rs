// SPDX-License-Identifier: Apache-2.0
//! Assembly presentation records.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::json;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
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
    /// External documents that no occurrence places. Each has an empty
    /// component.
    pub unplaced_documents: BTreeSet<ProductDefinitionId>,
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
        let placed: BTreeSet<_> = ir
            .model
            .occurrences
            .iter()
            .map(|occurrence| &occurrence.prototype)
            .collect();
        let unplaced_documents = ir
            .model
            .product_definitions
            .iter()
            .filter(|product| {
                matches!(product.storage, Storage::External(_))
                    && !placed.contains(&product.id)
                    && Some(&product.id) != root
            })
            .map(|product| product.id.clone())
            .collect();
        Ok(Self {
            components,
            occurrences,
            component_records,
            occurrence_records,
            has_grounded_occurrence,
            hidden_occurrences,
            omitted_occurrences,
            omitted_components,
            unplaced_documents,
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

    /// Whether the design has an occurrence or a component beside the root and
    /// the components of `unplaced_documents`. The document can leave it out.
    pub(super) fn is_assembly(&self) -> bool {
        self.component_records.len() > self.unplaced_documents.len()
            || !self.occurrence_records.is_empty()
            || self.has_omissions()
    }

    /// One loss for each occurrence and each component that the document
    /// leaves out, and for each external document that it holds without a link.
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
            if !self.unplaced_documents.contains(&product.id) {
                continue;
            }
            let component = self.components[&product.id];
            let label = product.label.as_deref();
            let label = label.map_or_else(String::new, |label| format!(" ({label})"));
            losses.push(
                SolidcraftLossCode::WriterExternalDocumentUnlinked.note(format!(
                    "Component {component}{label} is an external document that no occurrence places. The writer makes it empty and writes no link to the document."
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

pub(super) fn joint_record(
    joint: &cadmpeg_ir::design::ops::shared::Joint,
    id: u64,
    name: &str,
    plan: &AssemblyPlan,
) -> Result<Value, cadmpeg_core::CodecError> {
    use cadmpeg_ir::design::construction::{FrameAxis, InputReference};
    use cadmpeg_ir::design::ops::shared::{JointConnector, JointKind, JointMotion};
    use cadmpeg_ir::design::selection::{PickContext, Picks, StepRef};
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
    if axes.is_some() || !limits.is_empty() || !drives.is_empty() {
        return Err(fail());
    }
    let kind = match motion {
        JointMotion::Rigid => "rigid",
        JointMotion::Ball => "ball",
        JointMotion::Revolute { axis: FrameAxis::Z } => "revolute",
        JointMotion::Slider { axis: FrameAxis::Z } => "slider",
        JointMotion::Cylindrical { axis: FrameAxis::Z } => "cylindrical",
        _ => return Err(fail()),
    };
    let length = |v: &Option<
        cadmpeg_ir::design::dimension::Dimension<cadmpeg_ir::scalar::Length>,
    >| match v {
        None => Ok(0.0),
        Some(cadmpeg_ir::design::dimension::Dimension::Literal(v)) => Ok(v.get()),
        _ => Err(fail()),
    };
    let angle = match &offset.angle {
        None => 0.0,
        Some(cadmpeg_ir::design::dimension::Dimension::Literal(v)) => v.get(),
        _ => return Err(fail()),
    };
    let connector = |connector: &JointConnector| -> Result<Value, cadmpeg_core::CodecError> {
        let JointConnector::Frame(frame) = connector else {
            return Err(fail());
        };
        let resolved = frame.resolved.as_ref().ok_or_else(fail)?;
        let occurrence = frame
            .inputs
            .iter()
            .find_map(|input| {
                let Some(InputReference::Picks(selection)) = &input.reference else {
                    return None;
                };
                let Picks::Named(picks) = &selection.picks else {
                    return None;
                };
                picks.as_slice().iter().find_map(|pick| {
                    let Some(PickContext::Occurrence(path)) = &pick.context else {
                        return None;
                    };
                    let StepRef::Occurrence(id) = &path.0.last()?.occurrence else {
                        return None;
                    };
                    plan.occurrences.get(id).copied()
                })
            })
            .ok_or_else(fail)?;
        let o = resolved.origin.get();
        let x = cadmpeg_ir::math::Vector3::from(resolved.x_axis);
        let z = cadmpeg_ir::math::Vector3::from(resolved.z_axis);
        Ok(
            json!({"occurrence": occurrence, "snap": {"type": "frame", "origin": [o.x,o.y,o.z], "x": [x.x,x.y,x.z], "z": [z.x,z.y,z.z]}}),
        )
    };
    Ok(
        json!({"id": id, "name": name, "kind": kind, "a": connector(&joint.connectors[0])?, "b": connector(&joint.connectors[1])?, "offset_xy": [length(&offset.x)?, length(&offset.y)?], "offset": length(&offset.z)?, "angle": angle, "flip": matches!(joint.alignment, Some(cadmpeg_ir::design::ops::shared::Alignment::Aligned))}),
    )
}

pub(super) fn body_appearances(ir: &CadIr, bodies: &BTreeMap<BodyId, String>) -> Value {
    let mut looks = Map::new();
    for binding in &ir.model.appearance_bindings {
        let AppearanceTarget::Body(id) = &binding.target.entity else {
            continue;
        };
        if binding.target.path.is_some() || binding.target.state.is_some() {
            continue;
        }
        let Some(name) = bodies.get(id) else { continue };
        let Some(appearance) = ir
            .model
            .appearances
            .iter()
            .find(|a| a.id == binding.appearance)
        else {
            continue;
        };
        let Some(color) = appearance.base_color else {
            continue;
        };
        let channels = [color.r.get(), color.g.get(), color.b.get()]
            .map(|c| cadmpeg_core::convert::truncate_f64_to_u8((c * 255.0).round()));
        let [Some(r), Some(g), Some(b)] = channels else {
            continue;
        };
        looks.insert(name.clone(), json!({"name": appearance.name.as_deref().unwrap_or("Custom"), "color": [r, g, b], "opacity": color.a.get()}));
    }
    json!({"bodies": looks})
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::appearance::{Appearance, AppearanceBinding};
    use cadmpeg_ir::products::ExternalDocument;
    use cadmpeg_ir::topology::Color;

    fn assembly_ir() -> CadIr {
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
                "a": {"occurrence": 1, "snap": {"type": "frame", "origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]}},
                "b": {"occurrence": 2, "snap": {"type": "frame", "origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]}}
            }]}
        }))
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

    /// An external document that no occurrence places is an empty component of
    /// the root. The loss names it by the component, because the id holds the
    /// folders of the stored path.
    #[test]
    fn an_external_document_that_no_occurrence_places_is_an_empty_component() {
        let base = assembly_ir();
        let mut ir = base.clone();
        let id: ProductDefinitionId = "test:xref:document#D%3A/stored-folder/Bracket.f3d"
            .try_into()
            .unwrap();
        let path = ExternalDocument::path("D:/stored-folder/Bracket.f3d");
        let mut source = ProductDefinition::new(id.clone(), Storage::External(path));
        source.label = Some("Bracket v3".to_owned());
        ir.model.product_definitions.push(source.clone());
        source.id = "test:xref:document#D%3A/stored-folder/Second.f3d"
            .try_into()
            .unwrap();
        source.label = None;
        ir.model.product_definitions.push(source);
        let expected = AssemblyPlan::build(&base).unwrap();
        assert!(expected.unplaced_documents.is_empty());
        let plan = AssemblyPlan::build(&ir).unwrap();
        let first = expected.components.len();
        let (records, added) = plan
            .component_records
            .split_at(expected.component_records.len());
        assert_eq!(records, expected.component_records);
        assert_eq!(
            added,
            [
                json!({"id": first, "name": "Bracket v3", "parent": 0}),
                json!({"id": first + 1, "name": "Component", "parent": 0}),
            ]
        );
        assert_eq!(plan.occurrence_records, expected.occurrence_records);
        let losses = plan.omission_losses(&ir, &[]);
        let unlinked = SolidcraftLossCode::WriterExternalDocumentUnlinked.kind();
        assert!(losses.iter().all(|loss| loss.code == unlinked));
        let texts = losses.iter().map(|loss| {
            let (subject, _) = loss.message.split_once(" is an external").unwrap();
            assert!(!loss.message.contains("stored-folder"), "{}", loss.message);
            subject.to_owned()
        });
        assert_eq!(
            texts.collect::<Vec<_>>(),
            [
                format!("Component {first} (Bracket v3)"),
                format!("Component {}", first + 1),
            ]
        );

        // An occurrence places the document.
        let placed = Occurrence::new(
            "test:model:occurrence#source".try_into().unwrap(),
            id,
            Some(cadmpeg_ir::transform::Transform::default()),
        );
        let mut definitions = ir.model.product_definitions.iter_mut();
        let root = definitions.find(|product| product.is_root()).unwrap();
        root.occurrences.push(placed.id.clone());
        ir.model.occurrences.push(placed);
        let plan = AssemblyPlan::build(&ir).unwrap();
        assert_eq!(plan.unplaced_documents.len(), 1);
    }

    /// A single part beside an external document is no assembly.
    #[test]
    fn a_component_or_an_omission_beside_an_external_document_is_an_assembly() {
        let source = |ir: &CadIr| {
            let mut ir = ir.clone();
            ir.model.product_definitions.push(ProductDefinition::new(
                "test:model:definition#source".try_into().unwrap(),
                Storage::External(ExternalDocument::default()),
            ));
            let plan = AssemblyPlan::build(&ir).unwrap();
            assert_eq!(plan.unplaced_documents.len(), 1);
            assert!(plan.occurrence_records.is_empty());
            plan.is_assembly()
        };
        let mut part = assembly_ir();
        part.model.occurrences.clear();
        part.model
            .product_definitions
            .retain(ProductDefinition::is_root);
        part.model.product_definitions[0].occurrences.clear();
        assert!(!source(&part));
        let mut component = part.clone();
        component
            .model
            .product_definitions
            .push(ProductDefinition::new(
                "test:model:definition#embedded".try_into().unwrap(),
                Storage::Embedded,
            ));
        assert!(source(&component));
        let mut omitted = assembly_ir();
        for occurrence in &mut omitted.model.occurrences {
            occurrence.suppressed = Some(true);
        }
        assert!(source(&omitted));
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
        let mut ir = CadIr::empty();
        let body: BodyId = "test:model:body#1".try_into().unwrap();
        let appearance = "test:model:appearance#1".try_into().unwrap();
        ir.model.appearances.push(Appearance {
            id: appearance,
            name: Some("Red".into()),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: Some(Color::new(1.0, 0.0, 0.5, 0.75).unwrap()),
            properties: BTreeMap::new(),
            textures: Vec::new(),
        });
        ir.model.appearance_bindings.push(AppearanceBinding {
            id: "test:model:appearance-binding#1".try_into().unwrap(),
            target: AppearanceTarget::Body(body.clone()).into(),
            appearance: ir.model.appearances[0].id.clone(),
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: BTreeMap::new(),
            native_ref: None,
        });
        assert_eq!(
            body_appearances(&ir, &BTreeMap::from([(body, "Body1".into())])),
            json!({"bodies": {"Body1": {"name": "Red", "color": [255, 0, 128], "opacity": 0.75}}})
        );
    }
}
