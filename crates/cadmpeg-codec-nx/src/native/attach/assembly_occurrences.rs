// SPDX-License-Identifier: Apache-2.0
//! Neutral assembly occurrences from placement frames whose child part the
//! part establishes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::{u64_from_index, unique_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::names::NativeName;
use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

use crate::ids::IdScope;
use crate::loss::NxLossCode;
use crate::native::assembly_children::AssemblyChildren;
use crate::native::assembly_placement::AssemblyPlacement;
use crate::native::model::NativeModel;
use crate::native::om::{ExpressionUnit, ParameterFormula};
use crate::native::part_occurrences::PartOccurrences;
use crate::native::structure::FastLoadComponentOccurrence;
use crate::om::occurrences::Component;
use crate::scan::Scan;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PartLengthUnit {
    Millimeter,
    Inch,
    Mixed,
    Undeclared,
}

pub(super) fn part_length_unit<'a>(
    units: impl IntoIterator<Item = &'a ExpressionUnit>,
) -> PartLengthUnit {
    let (mut millimeter, mut inch) = (false, false);
    for unit in units {
        match unit {
            ExpressionUnit::Millimeter => millimeter = true,
            ExpressionUnit::Inch => inch = true,
            ExpressionUnit::Degree | ExpressionUnit::Native(_) => {}
        }
    }
    match (millimeter, inch) {
        (true, false) => PartLengthUnit::Millimeter,
        (false, true) => PartLengthUnit::Inch,
        (true, true) => PartLengthUnit::Mixed,
        (false, false) => PartLengthUnit::Undeclared,
    }
}

/// The one prototype named by every use of a placement UUID group whose use
/// count equals its placement count.
fn unique_prototype(
    placement_count: usize,
    prototype_indices: impl IntoIterator<Item = usize>,
    prototype_count: usize,
) -> Option<usize> {
    let mut prototype = None;
    let mut use_count = 0_usize;
    for index in prototype_indices {
        use_count = use_count.checked_add(1)?;
        if index >= prototype_count || prototype.is_some_and(|known| known != index) {
            return None;
        }
        prototype = Some(index);
    }
    (use_count == placement_count)
        .then_some(prototype)
        .flatten()
}

/// File name of the one part file that the external references name for each
/// stem in ASCII lower case; `None` where they name several.
struct ExternalFilenames<'a>(HashMap<String, Option<&'a str>>);

impl<'a> ExternalFilenames<'a> {
    fn new(paths: impl IntoIterator<Item = &'a str>) -> Self {
        let mut by_stem = HashMap::new();
        for filename in paths.into_iter().map(file_name) {
            let Some((stem, extension)) = filename.rsplit_once('.') else {
                continue;
            };
            if extension.eq_ignore_ascii_case("prt") {
                insert_consistent(&mut by_stem, stem.to_ascii_lowercase(), filename);
            }
        }
        Self(by_stem)
    }

    fn of(&self, prototype_name: &str) -> Option<&'a str> {
        *self.0.get(&prototype_name.to_ascii_lowercase())?
    }
}

fn external_document(filename: Option<&str>) -> ExternalDocument {
    filename.map_or_else(ExternalDocument::default, ExternalDocument::path)
}

fn product_definition_id(scope: &IdScope, key: &str) -> Result<ProductDefinitionId, CodecError> {
    scope
        .try_id(&cadmpeg_ir::identity_component!("product-definition"), key)
        .ok_or_else(|| {
            CodecError::malformed("NX assembly product definition key is not identity key text")
        })
}

fn occurrence_id(scope: &IdScope, key: &str) -> Result<OccurrenceId, CodecError> {
    scope
        .try_id(&cadmpeg_ir::identity_component!("occurrence"), key)
        .ok_or_else(|| CodecError::malformed("NX assembly occurrence key is not identity key text"))
}

fn reference_children<'a>(
    placements: &[AssemblyPlacement],
    children: &'a AssemblyChildren,
) -> BTreeMap<u32, &'a str> {
    let references = placements
        .iter()
        .map(|placement| placement.part_reference)
        .collect::<std::collections::BTreeSet<_>>();
    if references.len() != children.names.len() {
        return BTreeMap::new();
    }
    references
        .into_iter()
        .zip(children.names.iter().map(String::as_str))
        .collect()
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn order_contradicts_roster<'a>(
    selections: impl IntoIterator<Item = (Option<&'a str>, &'a str)>,
) -> bool {
    selections.into_iter().any(|(roster_file, ordered_child)| {
        roster_file
            .is_some_and(|file| !file_name(file).eq_ignore_ascii_case(file_name(ordered_child)))
    })
}

#[derive(Debug, Clone, Copy)]
enum PlacedChild<'a> {
    Roster(usize),
    Named(&'a str),
}

/// Prototype index of each placement whose UUID group names one prototype.
fn placement_prototypes(
    ctx: &DecodeContext<'_>,
    model: &NativeModel,
) -> Result<Vec<Option<usize>>, CodecError> {
    let placements = &model.om.assembly_placements;
    let mut placements_by_uuid = BTreeMap::<&str, Vec<usize>>::new();
    for (index, placement) in placements.iter().enumerate() {
        placements_by_uuid
            .entry(placement.identity.as_str())
            .or_default()
            .push(index);
    }
    let uuid_ids_by_text = unique_index(
        model
            .structure
            .uuids
            .iter()
            .map(|uuid| (uuid.uuid.as_str(), uuid.id.as_str())),
    );
    let mut uses_by_uuid_id = BTreeMap::<&str, Vec<&FastLoadComponentOccurrence>>::new();
    for use_record in model.structure.occurrences.as_slice() {
        uses_by_uuid_id
            .entry(use_record.component_uuid.as_str())
            .or_default()
            .push(use_record);
    }
    let mut prototypes = ctx.alloc_filled(
        placements.len(),
        None,
        "NX assembly placement prototype joins",
    )?;
    for (uuid_text, placement_indices) in &placements_by_uuid {
        let Some(Some(uuid_id)) = uuid_ids_by_text.get(uuid_text) else {
            continue;
        };
        let uses = uses_by_uuid_id.get(uuid_id).map_or(&[][..], Vec::as_slice);
        let Some(prototype) = unique_prototype(
            placement_indices.len(),
            uses.iter().map(|use_record| use_record.prototype_index()),
            model.structure.prototypes.len(),
        ) else {
            continue;
        };
        for &index in placement_indices {
            prototypes[index] = Some(prototype);
        }
    }
    Ok(prototypes)
}

pub(super) fn attach(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    (model, scan): (&NativeModel, &Scan<'_>),
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if let Some((cause, why)) = model.structure.roster_loss {
        losses.push(cause.note(why));
    }
    let placements = &model.om.assembly_placements;
    let refused = &model.om.refused_assembly_placements;
    if !refused.is_empty() {
        let offsets = refused
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(NxLossCode::AssemblyPlacementFrameUnresolved.note(format!(
            "Refused {} NX assembly placement frame(s) with a mirrored, non-rigid, or non-positive weight matrix at offset(s): {offsets}.",
            refused.len()
        )));
    }
    let use_count = model.structure.occurrences.as_slice().len();
    if placements.is_empty() {
        if use_count != 0 {
            losses.push(NxLossCode::AssemblyOccurrencesUnresolved.note(format!(
                "No NX placement frame is available for {use_count} FastLoad component use(s); their native roster records remain in the NX namespace."
            )));
        }
        return Ok(());
    }
    let unit = part_length_unit(
        model
            .om
            .expressions
            .iter()
            .map(|expression: &ParameterFormula| &expression.unit),
    );
    let length_scale = match unit {
        PartLengthUnit::Millimeter | PartLengthUnit::Undeclared => 1.0,
        PartLengthUnit::Inch => cadmpeg_ir::design::units::UnitSymbol::In.canonical().0,
        PartLengthUnit::Mixed => {
            losses.push(NxLossCode::AssemblyPlacementFrameUnresolved.note(format!(
                "Withheld {} NX placement(s) and {use_count} FastLoad component use(s) from neutral output because the part does not establish the placement translation unit: its length expressions declare both millimeters and inches. Their placement frames and component uses remain in the NX native namespace.",
                placements.len()
            )));
            return Ok(());
        }
    };

    let roster_prototypes = placement_prototypes(ctx, model)?;
    let named_children = reference_children(placements, &model.om.assembly_children);
    let filenames = ExternalFilenames::new(
        model
            .om
            .external_references
            .iter()
            .map(|reference| reference.path.as_str()),
    );
    let contradicted =
        order_contradicts_roster(placements.iter().zip(&roster_prototypes).filter_map(
            |(placement, roster)| {
                let prototype = model.structure.prototypes.get((*roster)?)?;
                let ordered_child = named_children.get(&placement.part_reference)?;
                Some((filenames.of(&prototype.name), *ordered_child))
            },
        ));
    if contradicted {
        losses.push(NxLossCode::AssemblyPlacementOrderContradicted.note(
            "For a placement that the FastLoad roster also places, the NX part-reference child order names another child part. That placement takes the roster child; placements that the roster does not place keep the child that the order names.".to_owned(),
        ));
    }
    let mut children =
        ctx.alloc_filled(placements.len(), None, "NX assembly placement children")?;
    for ((child, placement), roster) in children.iter_mut().zip(placements).zip(&roster_prototypes)
    {
        *child = roster.map(PlacedChild::Roster).or_else(|| {
            named_children
                .get(&placement.part_reference)
                .map(|name| PlacedChild::Named(name))
        });
    }
    let resolved = children.iter().flatten().count();
    let roster_resolved = roster_prototypes.iter().flatten().count();
    let unresolved = placements
        .len()
        .checked_sub(resolved)
        .ok_or_else(|| CodecError::malformed("NX resolved placements exceed placement count"))?;
    if unresolved != 0 {
        losses.push(NxLossCode::AssemblyPlacementFrameUnresolved.note(format!(
            "Withheld {unresolved} of {} NX placement(s) because neither a FastLoad UUID group nor the part-reference order selects one child part. Their placement frames remain in the NX native namespace.",
            placements.len()
        )));
    }
    if resolved == 0 {
        return Ok(());
    }

    let scope = IdScope::native(cadmpeg_ir::identity_component!("assembly"));
    let root_definition = product_definition_id(&scope, "root")?;
    ctx.charge_entities(
        u64_from_index(
            resolved
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("NX assembly occurrence count overflows"))?,
        ),
        "NX assembly occurrence graph",
    )?;
    let mut root = ProductDefinition::root(root_definition, ExternalDocument::default());
    root.kind = Some(ProductDefinitionKind::Assembly);

    let states = component_states(scan, losses)?;
    let mut prototypes = BTreeMap::<String, ProductDefinition>::new();
    let (mut joined_filenames, mut named) = (Vec::new(), Vec::new());
    let mut missing_documents = 0_usize;
    let mut without_state = 0_usize;
    for (placement, child) in placements.iter().zip(&children) {
        let Some(child) = *child else { continue };
        let id = occurrence_id(&scope, &format!("placement-{}", placement.source_offset))?;
        let (key, filename, name) = match child {
            PlacedChild::Roster(prototype_index) => {
                let prototype = &model.structure.prototypes[prototype_index];
                let filename = filenames.of(&prototype.name);
                match filename {
                    Some(filename) => ctx.retain_bytes(
                        u64_from_index(filename.len()),
                        "NX external component filename",
                    )?,
                    None => {
                        missing_documents = missing_documents.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("NX missing document count overflow")
                        })?;
                    }
                }
                let name = (!prototype.name.trim().is_empty()).then(|| prototype.name.clone());
                if let Some(name) = &name {
                    ctx.retain_bytes(u64_from_index(name.len()), "NX occurrence prototype name")?;
                }
                (format!("prototype-{prototype_index}"), filename, name)
            }
            PlacedChild::Named(filename) => {
                named.push(id.clone());
                ctx.retain_bytes(
                    u64_from_index(filename.len()),
                    "NX external component filename",
                )?;
                (
                    format!("reference-{}", placement.part_reference),
                    Some(filename),
                    None,
                )
            }
        };
        let definition = match prototypes.entry(key) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.get().id.clone(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                ctx.charge_entities(1, "NX assembly component definitions")?;
                let mut external = ProductDefinition::new(
                    product_definition_id(&scope, entry.key())?,
                    Storage::External(external_document(filename)),
                );
                external.source_name.clone_from(&name);
                if filename.is_some() && matches!(child, PlacedChild::Roster(_)) {
                    joined_filenames.push(external.id.clone());
                }
                if filename.is_none() {
                    external.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                }
                entry.insert(external).id.clone()
            }
        };
        let transform =
            scale_placement_transform(&placement.id, placement.transform(), length_scale, losses);
        let mut occurrence = Occurrence::new(id.clone(), definition, transform);
        occurrence.name = name;
        occurrence.native_ref = native_record_id(placement.id.clone());
        if let Some(states) = &states {
            if let Some(component) = component_at(states, placement.source_offset) {
                occurrence.suppressed = Some(component.suppressed);
                occurrence.overrides = suppressed_below(ctx, component)?;
            } else {
                without_state = without_state.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("NX components without a state exceed the count range")
                })?;
            }
        }
        ir.model.occurrences.push(occurrence);
        root.occurrences.push(id);
    }
    ir.model.product_definitions.push(root);
    ir.model
        .product_definitions
        .extend(prototypes.into_values());
    ir.model
        .product_definitions
        .sort_by(|left, right| left.id.cmp(&right.id));
    ir.model
        .occurrences
        .sort_by(|left, right| left.id.cmp(&right.id));

    losses.push(match unit {
        PartLengthUnit::Millimeter => NxLossCode::AssemblyPlacementUnitFromExpressions.note(format!(
            "The {resolved} emitted NX placement translation(s) use millimeters, the length unit that every numeric expression of the part declares."
        )),
        PartLengthUnit::Inch => NxLossCode::AssemblyPlacementUnitFromExpressions.note(format!(
            "The {resolved} emitted NX placement translation(s) convert inches to millimeters, the length unit that every numeric expression of the part declares."
        )),
        PartLengthUnit::Undeclared | PartLengthUnit::Mixed => {
            NxLossCode::AssemblyPlacementUnitAssumed.note(format!(
                "The {resolved} emitted NX placement translation(s) use millimeters by assumption; the part declares no length expression."
            ))
        }
    });
    losses.push(NxLossCode::AssemblyPlacementParentAssumed.note(format!(
        "The {resolved} emitted NX placement(s) are attached to the assembly root by assumption; the serialized parent relation of a placement is unresolved."
    )));
    if model.om.assembly_children.restricted {
        losses.extend(named.iter().map(|occurrence| {
            NxLossCode::AssemblyPlacementPrototypeOrderAssumed.note(format!(
                "{occurrence}: the NX component occurrence takes its child part from the part-reference order after external-reference children without an `R` entry leave that order."
            )).with_entity(occurrence.as_str())
        }));
    }
    losses.extend(joined_filenames.iter().map(|definition| {
        NxLossCode::AssemblyExternalFilenameAssumed.note(format!(
            "{definition}: the NX component takes the file name of the external reference whose stem is its part name, without regard to case; the source directory remains unresolved."
        )).with_entity(definition.as_str())
    }));
    if without_state != 0 {
        losses.push(NxLossCode::AssemblySuppressionUnread.note(format!(
            "{without_state} of {resolved} emitted NX component occurrence(s) have no occurrence record with one state; whether they are suppressed is not stated."
        )));
    }
    if missing_documents != 0 {
        losses.push(NxLossCode::AssemblyExternalDocumentUnresolved.note(format!(
            "{missing_documents} NX component occurrence(s) keep their part names with no uniquely named external document."
        )));
    }
    let unplaced_uses = use_count.checked_sub(roster_resolved).ok_or_else(|| {
        CodecError::malformed("NX roster-bound placements exceed their FastLoad uses")
    })?;
    if unplaced_uses != 0 {
        losses.push(NxLossCode::AssemblyOccurrencesUnresolved.note(format!(
            "{unplaced_uses} of {use_count} FastLoad component use(s) have no emitted placement."
        )));
    }
    Ok(())
}

/// The component whose instance holds the byte `offset`. The instances stand in
/// the order of the file.
fn component_at(components: &[Component], offset: u64) -> Option<&Component> {
    let next = components.partition_point(|component| component.instance.end <= offset);
    let component = components.get(next)?;
    component.instance.contains(&offset).then_some(component)
}

/// The states of the components of the part. `None` for a part without a
/// section of occurrences.
fn component_states(
    scan: &Scan<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<Vec<Component>>, CodecError> {
    let Some(found) = PartOccurrences::read(&scan.container)? else {
        return Ok(None);
    };
    let stated = found.stated;
    if !stated.complete || stated.unread != 0 {
        losses.push(NxLossCode::AssemblySuppressionUnread.note(format!(
            "{} NX occurrence record(s) do not read{}; whether their components are suppressed is not stated.",
            stated.unread,
            if stated.complete {
                ""
            } else {
                ", and the list of the records does not read to its end"
            }
        )));
    }
    if stated.unread_overrides != 0 {
        losses.push(NxLossCode::AssemblyOverrideNotTransferred.note(format!(
            "{} change(s) or suppression(s) of components of a sub-assembly in the NX assembly are not transferred.",
            stated.unread_overrides
        )));
    }
    Ok(Some(stated.components))
}

/// The instances below a component that the assembly suppresses. The files
/// that hold them are not read, so each step is the object ID of the instance
/// in its own file.
fn suppressed_below(
    ctx: &DecodeContext<'_>,
    component: &Component,
) -> Result<Vec<NestedOverride>, CodecError> {
    let mut overrides = Vec::new();
    for path in &component.suppressed_below {
        ctx.charge_entities(1, "NX suppression in a sub-assembly")?;
        let steps = path.iter().map(|step| {
            let name = NonBlankString::new(step.object_id.to_string())?;
            let name = NativeName::text(cadmpeg_ir::codec_id!("nx"), name);
            Some(PathStep::new(StepRef::Native(name)))
        });
        let steps = steps
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| CodecError::malformed("NX instance number is blank"))?;
        overrides.push(NestedOverride {
            suppressed: Some(true),
            ..NestedOverride::new(OccurrencePath(steps))
        });
    }
    Ok(overrides)
}

fn scale_placement_transform(
    placement_id: &str,
    transform: Option<Transform>,
    length_scale: f64,
    losses: &mut Vec<LossNote>,
) -> Option<Transform> {
    let transform = transform?;
    if length_scale == 1.0 {
        return Some(transform);
    }
    let scaled = cadmpeg_ir::scalar::PositiveReal::new(length_scale)
        .and_then(|scale| transform.scaled_translation(scale));
    if scaled.is_none() {
        losses.push(NxLossCode::AssemblyPlacementFrameUnresolved.note(format!(
            "Dropped transform of NX placement {placement_id}: scaling translation by {length_scale} overflowed finite coordinates."
        )));
    }
    scaled
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::transform::Transform;

    use super::{scale_placement_transform, ExternalFilenames, NxLossCode};

    #[test]
    fn repeated_directories_resolve_by_one_exact_basename() {
        let paths = [
            "C:\\source\\widget.prt",
            "D:\\backup\\widget.prt",
            "C:\\source\\other.prt",
        ];
        assert_eq!(
            ExternalFilenames::new(paths).of("Widget"),
            Some("widget.prt")
        );
        assert_eq!(
            ExternalFilenames::new(["one/widget.prt", "two/WIDGET.prt"]).of("Widget"),
            None
        );
        assert_eq!(ExternalFilenames::new(["widget.step"]).of("Widget"), None);
    }

    #[test]
    fn scaled_translation_overflow_records_a_loss() {
        let huge = Transform::affine([
            [1.0, 0.0, 0.0, f64::MAX / 2.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap();
        let mut losses = Vec::new();
        assert_eq!(
            scale_placement_transform("nx:assembly:placement#42", Some(huge), 25.4, &mut losses),
            None
        );
        assert!(losses.iter().any(|loss| {
            loss.code == NxLossCode::AssemblyPlacementFrameUnresolved.kind()
                && loss.message.contains("nx:assembly:placement#42")
        }));
    }
}
