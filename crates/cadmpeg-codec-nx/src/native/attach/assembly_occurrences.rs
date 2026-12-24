// SPDX-License-Identifier: Apache-2.0
//! Neutral assembly occurrences from placement frames whose child part the
//! part establishes.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::products::{
    ExternalDocument, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::decode::ids::IdScope;
use crate::loss::NxLossCode;
use crate::native::assembly_children::AssemblyChildren;
use crate::native::assembly_placement::AssemblyPlacement;
use crate::native::model::NativeModel;
use crate::native::om::{ExpressionUnit, ExternalReference, ParameterFormula};
use crate::native::structure::FastLoadComponentOccurrence;

/// Length unit of the part's numeric expressions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PartLengthUnit {
    Millimeter,
    Inch,
    Mixed,
    Undeclared,
}

fn part_length_unit<'a>(units: impl IntoIterator<Item = &'a ExpressionUnit>) -> PartLengthUnit {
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
        use_count += 1;
        if index >= prototype_count || prototype.is_some_and(|known| known != index) {
            return None;
        }
        prototype = Some(index);
    }
    (use_count == placement_count)
        .then_some(prototype)
        .flatten()
}

fn unique_external_filename<'a>(
    prototype_name: &str,
    paths: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let mut matching = None;
    for path in paths {
        let Some(filename) = path.rsplit(['/', '\\']).next() else {
            continue;
        };
        let Some((stem, extension)) = filename.rsplit_once('.') else {
            continue;
        };
        if !extension.eq_ignore_ascii_case("prt") || !stem.eq_ignore_ascii_case(prototype_name) {
            continue;
        }
        if matching.is_some_and(|known| known != filename) {
            return None;
        }
        matching = Some(filename);
    }
    matching
}

fn external_document(filename: Option<&str>) -> ExternalDocument {
    filename.map_or_else(ExternalDocument::default, ExternalDocument::path)
}

/// Rotation rows with the translation divided by the frame weight.
fn placement_transform(placement: &AssemblyPlacement) -> Result<Transform, CodecError> {
    let m = placement.matrix;
    let w = placement.weight;
    Transform::affine([
        [m[0], m[1], m[2], m[3] / w],
        [m[4], m[5], m[6], m[7] / w],
        [m[8], m[9], m[10], m[11] / w],
    ])
    .ok_or_else(|| CodecError::malformed("NX assembly placement transform is not finite"))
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

/// Child part selected by each distinct part reference: the k-th reference in
/// ascending order selects the k-th ordered child when both counts agree.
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

/// Whether any placement that both rules select gets another child file from
/// the part-reference order than the roster prototype joins.
fn order_contradicts_roster<'a>(
    selections: impl IntoIterator<Item = (Option<&'a str>, &'a str)>,
) -> bool {
    selections.into_iter().any(|(roster_file, ordered_child)| {
        roster_file
            .is_some_and(|file| !file_name(file).eq_ignore_ascii_case(file_name(ordered_child)))
    })
}

/// Source of the child part that a placement places.
#[derive(Debug, Clone, Copy)]
enum PlacedChild<'a> {
    /// Prototype index of the `FastLoad` roster.
    Roster(usize),
    /// Child-part name of the external-reference entries.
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
    let mut uuid_ids_by_text = BTreeMap::<&str, Vec<&str>>::new();
    for uuid in &model.structure.uuids {
        uuid_ids_by_text
            .entry(uuid.uuid.as_str())
            .or_default()
            .push(uuid.id.as_str());
    }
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
        let Some([uuid_id]) = uuid_ids_by_text.get(uuid_text).map(Vec::as_slice) else {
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
    model: &NativeModel,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let placements = &model.om.assembly_placements;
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
    let reason = match unit {
        PartLengthUnit::Millimeter | PartLengthUnit::Undeclared => None,
        PartLengthUnit::Inch => Some("its length expressions declare inches"),
        PartLengthUnit::Mixed => Some("its length expressions declare both millimeters and inches"),
    };
    if let Some(reason) = reason {
        losses.push(NxLossCode::AssemblyPlacementFrameUnresolved.note(format!(
            "Withheld {} NX placement(s) and {use_count} FastLoad component use(s) from neutral output because the part does not establish the placement translation unit: {reason}. Their placement frames and component uses remain in the NX native namespace.",
            placements.len()
        )));
        return Ok(());
    }

    let roster_prototypes = placement_prototypes(ctx, model)?;
    let named_children = reference_children(placements, &model.om.assembly_children);
    let external_paths = || {
        model
            .om
            .external_references
            .iter()
            .map(|reference| reference.path.as_str())
    };
    let contradicted =
        order_contradicts_roster(placements.iter().zip(&roster_prototypes).filter_map(
            |(placement, roster)| {
                let prototype = model.structure.prototypes.get((*roster)?)?;
                let ordered_child = named_children.get(&placement.part_reference)?;
                Some((
                    unique_external_filename(&prototype.name, external_paths()),
                    *ordered_child,
                ))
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
    let unresolved = placements.len() - resolved;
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

    let external_references: &[ExternalReference] = &model.om.external_references;
    let mut filenames = BTreeMap::<usize, Option<&str>>::new();
    let mut prototypes = BTreeMap::<String, ProductDefinition>::new();
    let (mut joined_filenames, mut missing_documents, mut named) = (0_usize, 0_usize, 0_usize);
    for (placement, child) in placements.iter().zip(&children) {
        let (key, filename, name) = match *child {
            None => continue,
            Some(PlacedChild::Roster(prototype_index)) => {
                let prototype = &model.structure.prototypes[prototype_index];
                let filename = *filenames.entry(prototype_index).or_insert_with(|| {
                    unique_external_filename(
                        &prototype.name,
                        external_references
                            .iter()
                            .map(|reference| reference.path.as_str()),
                    )
                });
                match filename {
                    Some(filename) => {
                        joined_filenames += 1;
                        ctx.retain_bytes(
                            u64_from_index(filename.len()),
                            "NX external component filename",
                        )?;
                    }
                    None => missing_documents += 1,
                }
                let name = (!prototype.name.trim().is_empty()).then(|| prototype.name.clone());
                if let Some(name) = &name {
                    ctx.retain_bytes(u64_from_index(name.len()), "NX occurrence prototype name")?;
                }
                (format!("prototype-{prototype_index}"), filename, name)
            }
            Some(PlacedChild::Named(filename)) => {
                named += 1;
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
                if filename.is_none() {
                    external.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                }
                entry.insert(external).id.clone()
            }
        };
        let id = occurrence_id(&scope, &format!("placement-{}", placement.source_offset))?;
        let mut occurrence = Occurrence::new(
            id.clone(),
            definition,
            Some(placement_transform(placement)?),
        );
        occurrence.name = name;
        occurrence.native_ref = native_record_id(placement.id.clone());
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

    losses.push(if unit == PartLengthUnit::Millimeter {
        NxLossCode::AssemblyPlacementUnitFromExpressions.note(format!(
            "The {resolved} emitted NX placement translation(s) use millimeters, the length unit that every numeric expression of the part declares."
        ))
    } else {
        NxLossCode::AssemblyPlacementUnitAssumed.note(format!(
            "The {resolved} emitted NX placement translation(s) use millimeters by assumption; the part declares no length expression."
        ))
    });
    losses.push(NxLossCode::AssemblyPlacementParentAssumed.note(format!(
        "The {resolved} emitted NX placement(s) are attached to the assembly root by assumption; the serialized parent relation of a placement is unresolved."
    )));
    if named != 0 && model.om.assembly_children.restricted {
        losses.push(NxLossCode::AssemblyPlacementPrototypeOrderAssumed.note(format!(
            "{named} NX component occurrence(s) take their child part from the part-reference order after external-reference children without an `R` entry leave that order."
        )));
    }
    if joined_filenames != 0 {
        losses.push(NxLossCode::AssemblyExternalFilenameAssumed.note(format!(
            "{joined_filenames} NX component occurrence(s) join an external reference by a unique case-insensitive filename stem; the source directory remains unresolved."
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

#[cfg(test)]
mod tests {
    use super::{
        external_document, order_contradicts_roster, part_length_unit, unique_external_filename,
        unique_prototype, PartLengthUnit,
    };
    use crate::native::om::ExpressionUnit;
    use cadmpeg_ir::products::ExternalDocument;

    #[test]
    fn repeated_uses_of_one_prototype_resolve_without_an_ordinal_join() {
        assert_eq!(unique_prototype(3, [0, 0, 0], 1), Some(0));
    }

    #[test]
    fn part_reference_order_contradicts_a_roster_join_to_another_file() {
        assert!(!order_contradicts_roster([
            (Some("PLATE.prt"), "dir/plate.prt"),
            (None, "bolt.prt"),
        ]));
        assert!(order_contradicts_roster([
            (Some("plate.prt"), "plate.prt"),
            (Some("bolt.prt"), "nut.prt"),
        ]));
        assert!(!order_contradicts_roster(std::iter::empty()));
    }

    #[test]
    fn unequal_counts_or_several_prototypes_remain_unresolved() {
        assert_eq!(unique_prototype(3, [0, 0], 1), None);
        assert_eq!(unique_prototype(2, [0, 1], 2), None);
        assert_eq!(unique_prototype(1, [1], 1), None);
        assert_eq!(unique_prototype(1, [], 1), None);
    }

    #[test]
    fn only_millimeter_length_expressions_establish_millimeters() {
        let mm = ExpressionUnit::Millimeter;
        let inch = ExpressionUnit::Inch;
        let degree = ExpressionUnit::Degree;
        assert_eq!(part_length_unit([&mm, &degree]), PartLengthUnit::Millimeter);
        assert_eq!(part_length_unit([&inch]), PartLengthUnit::Inch);
        assert_eq!(part_length_unit([&mm, &inch]), PartLengthUnit::Mixed);
        assert_eq!(part_length_unit([&degree]), PartLengthUnit::Undeclared);
    }

    #[test]
    fn repeated_directories_resolve_by_one_exact_basename() {
        let paths = [
            "C:\\source\\widget.prt",
            "D:\\backup\\widget.prt",
            "C:\\source\\other.prt",
        ];
        assert_eq!(
            unique_external_filename("Widget", paths),
            Some("widget.prt")
        );
        assert_eq!(
            unique_external_filename("Widget", ["one/widget.prt", "two/WIDGET.prt"]),
            None
        );
        assert_eq!(unique_external_filename("Widget", ["widget.step"]), None);
    }

    #[test]
    fn missing_external_document_has_no_object_identity() {
        assert_eq!(external_document(None), ExternalDocument::default());
    }
}
