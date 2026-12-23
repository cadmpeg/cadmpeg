// SPDX-License-Identifier: Apache-2.0
//! Named and referenced feature definitions.

use super::super::uniqueness::unique_feature_profile_ref;
use super::axes::feature_revolution_axis_for_transfer;
use super::draft::{
    linear_extrusion_extent_and_direction, numbered_feature_name_has_family, schema_operation,
    section_sweep_boolean_operation, thicken_operation,
};
use super::knit::{fill_operation, merge_operation};
use super::outputs::{feature_reference_name, sweep_output_kind, sweep_solid};
use cadmpeg_core::CodecError;

use crate::container::ContainerScan;
use crate::decode::operation::{
    Effect, Extrude, Faces, Operation, Revolve, Thicken, Travel, TreeNode,
};
use crate::decode::sketch_transfer::recipe::{
    current_feature_operation, feature_recipe, feature_recipe_effect, feature_revolution_extent,
    feature_section_sweep_semantics_conflict, FeatureSchemaClasses,
};
use crate::feature::schema::SchemaClass;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::scalar::PositiveAngle;

pub(in super::super) fn named_operation(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    kind: &str,
) -> Result<Option<Operation>, CodecError> {
    named_operation_with(
        ctx,
        scan,
        ir,
        source_carriers,
        feature_id,
        kind,
        &FeatureSchemaClasses::new(scan),
    )
}

pub(in super::super) fn named_operation_with(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    kind: &str,
    schema_classes: &FeatureSchemaClasses,
) -> Result<Option<Operation>, CodecError> {
    if let Some(definition) = name_only_operation(
        ctx,
        scan,
        ir,
        source_carriers,
        feature_id,
        kind,
        schema_classes,
    )? {
        return Ok(Some(definition));
    }
    let schema_class = match kind {
        "Datum Plane" | "Bezugsebene" => SchemaClass::DatumPlane,
        "Hole" => SchemaClass::Hole,
        "Round" | "Rundung" => SchemaClass::Round,
        "Chamfer" => SchemaClass::Chamfer,
        "Draft" | "Schräge" => SchemaClass::Draft,
        _ => return Ok(None),
    };
    schema_operation(
        ctx,
        scan,
        ir,
        source_carriers,
        feature_id,
        Some(schema_class),
        kind,
    )
    .map(Some)
}

/// Resolve a named definition before consulting its schema class.
/// Generic material labels also require an admitted procedural family.
///
/// Every answer here comes from the name and the scan, so the function has no
/// failure of its own; `None` means the name establishes nothing.
fn name_only_operation(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    kind: &str,
    schema_classes: &FeatureSchemaClasses,
) -> Result<Option<Operation>, CodecError> {
    if feature_section_sweep_semantics_conflict(scan, feature_id)
        && (matches!(kind, "Protrusion" | "Cut" | "Extrude" | "Revolve")
            || numbered_feature_name_has_family(kind, "Extrude")
            || numbered_feature_name_has_family(kind, "Revolve"))
    {
        return Ok(None);
    }
    if numbered_feature_name_has_family(kind, "Fill") {
        return Ok(Some(fill_operation(scan, source_carriers, feature_id)));
    }
    if numbered_feature_name_has_family(kind, "Thicken") {
        return Ok(Some(thicken_operation(scan, ir, feature_id)?));
    }
    if numbered_feature_name_has_family(kind, "Merge") {
        return Ok(Some(merge_operation(scan, feature_id)?));
    }
    if let Some(operation) = surface_intersect_operation(scan, feature_id, kind) {
        return Ok(Some(operation));
    }
    if let Some(operation) = reference_named_operation(kind) {
        return Ok(Some(operation));
    }
    if matches!(kind, "Protrusion" | "Cut") {
        let Some(recipe) = feature_recipe(scan, feature_id) else {
            return Ok(None);
        };
        let effect = section_sweep_boolean_operation(
            feature_recipe_effect(scan, feature_id),
            kind,
            false,
            source_carriers.prior_body(),
        );
        return match recipe {
            crate::feature::operations::FeatureRecipeKind::Extrude => {
                extrude_operation(scan, ir, source_carriers, feature_id, effect)
            }
            crate::feature::operations::FeatureRecipeKind::Revolve => {
                revolve_operation(ctx, scan, ir, source_carriers, feature_id, effect)
            }
        }
        .map(Some);
    }
    let tree_node_role = match kind {
        "Annotation Feature" => Some(TreeNode::Annotations),
        "Cross Section" | "Querschnitt" => Some(TreeNode::CrossSections),
        "Body" | "Körper"
            if feature_reference_name(scan, feature_id).is_none()
                && schema_classes.get(feature_id).is_none() =>
        {
            Some(TreeNode::SolidBodies)
        }
        "Surface"
            if feature_reference_name(scan, feature_id).is_none()
                && schema_classes.get(feature_id).is_none() =>
        {
            Some(TreeNode::SurfaceBodies)
        }
        _ => None,
    };
    if let Some(role) = tree_node_role {
        return Ok(Some(Operation::TreeNode(role)));
    }
    if kind == "Mirror" {
        return Ok(Some(Operation::Mirror));
    }
    if kind == "Extrude" || numbered_feature_name_has_family(kind, "Extrude") {
        let output_kind = sweep_output_kind(scan, ir, "extrusion", feature_id);
        let effect = section_sweep_boolean_operation(
            feature_recipe_effect(scan, feature_id),
            kind,
            output_kind.is_some(),
            source_carriers.prior_body(),
        );
        return Ok(Some(extrude_operation(
            scan,
            ir,
            source_carriers,
            feature_id,
            effect,
        )?));
    }
    if kind == "Revolve" || numbered_feature_name_has_family(kind, "Revolve") {
        let output_kind = sweep_output_kind(scan, ir, "revolution", feature_id);
        let effect = section_sweep_boolean_operation(
            feature_recipe_effect(scan, feature_id),
            kind,
            output_kind.is_some(),
            source_carriers.prior_body(),
        );
        return Ok(Some(revolve_operation(
            ctx,
            scan,
            ir,
            source_carriers,
            feature_id,
            effect,
        )?));
    }
    Ok(None)
}

pub(in super::super) fn named_or_referenced_operation(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    kind: &str,
) -> Result<Option<Operation>, CodecError> {
    if let Some(definition) = named_operation(ctx, scan, ir, source_carriers, feature_id, kind)? {
        return Ok(Some(definition));
    }
    if kind == "Native Feature"
        && current_feature_operation(&scan.features.operations, feature_id)
            .is_some_and(|operation| operation.display_state_conflict)
    {
        return Ok(None);
    }
    let Some(reference_name) = feature_reference_name(scan, feature_id) else {
        return Ok(None);
    };
    let reference_name = String::from_utf8_lossy(reference_name);
    if reference_name == kind {
        return Ok(None);
    }
    named_operation(ctx, scan, ir, source_carriers, feature_id, &reference_name)
}

pub(super) fn extrude_operation(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    effect: Effect,
) -> Result<Operation, CodecError> {
    let output_kind = sweep_output_kind(scan, ir, "extrusion", feature_id);
    let (travel, extent, measured_from_section) =
        linear_extrusion_extent_and_direction(scan, ir, source_carriers, feature_id)?.map_or(
            (Travel::Unread, None, false),
            |((extent, direction), measured)| (Travel::new(direction), extent, measured),
        );
    Ok(Operation::Extrude(Extrude {
        profile: unique_feature_profile_ref(scan, source_carriers, feature_id),
        travel,
        extent,
        measured_from_section,
        effect,
        solid: sweep_solid(output_kind),
    }))
}

pub(super) fn revolve_operation(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    feature_id: u32,
    effect: Effect,
) -> Result<Operation, CodecError> {
    let full_turn = feature_revolution_extent(scan, feature_id);
    let axis = feature_revolution_axis_for_transfer(
        ctx,
        scan,
        ir,
        source_carriers,
        feature_id,
        full_turn,
    )?;
    // A partial angle is stated only beside an unread axis: the sense of an
    // axis would fix the direction of the angle, which no record states.
    let angle = full_turn.or_else(|| {
        if axis.is_some() {
            return None;
        }
        crate::feature::rows::partial_revolution_degrees(
            &scan.features.rows,
            &scan.features.dimensions,
            feature_id,
        )
        .and_then(|degrees| PositiveAngle::new(degrees.to_radians()))
    });
    Ok(Operation::Revolve(Revolve {
        profile: unique_feature_profile_ref(scan, source_carriers, feature_id),
        axis,
        angle,
        effect,
        solid: sweep_solid(sweep_output_kind(scan, ir, "revolution", feature_id)),
    }))
}

fn surface_intersect_operation(
    scan: &ContainerScan,
    feature_id: u32,
    kind: &str,
) -> Option<Operation> {
    numbered_feature_name_has_family(kind, "Intersect").then_some(())?;
    let mut surface_tables = scan.features.entity_tables.iter().filter(|table| {
        table.feature_id == feature_id
            && table.table_class_id == 29
            && table.surface_ids_iter().next().is_some()
            && table.unique_surface_ids().len() == table.surface_ids_iter().count()
            && table.surface_ids_iter().all(|surface_id| {
                crate::surface::unique_surface_row(&scan.surfaces.rows, surface_id)
                    .is_some_and(|surface| surface.feature_id == feature_id)
            })
    });
    surface_tables.next()?;
    surface_tables.next().is_none().then_some(())?;
    Some(Operation::Intersect)
}

pub(in super::super) fn reference_named_operation(kind: &str) -> Option<Operation> {
    if numbered_feature_name_has_family(kind, "Boundary Blend") {
        return Some(Operation::BoundaryBlend);
    }
    if numbered_feature_name_has_family(kind, "Thicken") {
        return Some(Operation::Thicken(Thicken {
            faces: Faces::Unread,
            offset: None,
        }));
    }
    if numbered_feature_name_has_family(kind, "Merge") {
        return Some(Operation::Merge {
            faces: Faces::Unread,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{surface_intersect_operation, Operation};

    #[test]
    fn numbered_intersect_name_identifies_section_shape_feature() {
        let table = || {
            crate::feature::entity::FeatureEntityTable::new(
                50,
                29,
                vec![
                    crate::feature::entity::dummy_table_entry(61),
                    crate::feature::entity::dummy_table_entry(75),
                ],
                &std::collections::BTreeSet::new(),
                0,
            )
            .with_surface_ids([61, 75])
        };
        let surface = |id, feature_id| crate::surface::SurfaceRow {
            id,
            kind: crate::surface::SurfaceKind::Plane,
            feature_id,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: 0,
        };
        let valid_scan = || {
            let mut scan = crate::test_support::empty_container_scan();
            scan.features.entity_tables.push(table());
            scan.surfaces
                .rows
                .extend([surface(61, 50), surface(75, 50)]);
            scan
        };

        let mut scan = crate::test_support::empty_container_scan();
        assert_eq!(surface_intersect_operation(&scan, 50, "Intersect 1"), None);
        scan = valid_scan();
        assert_eq!(
            surface_intersect_operation(&scan, 50, "Intersect 1"),
            Some(Operation::Intersect)
        );
        scan.surfaces.rows.pop();
        assert_eq!(surface_intersect_operation(&scan, 50, "Intersect 1"), None);

        let mut duplicate_surface_row = valid_scan();
        duplicate_surface_row.surfaces.rows.push(surface(61, 50));
        assert_eq!(
            surface_intersect_operation(&duplicate_surface_row, 50, "Intersect 1"),
            None
        );

        let mut foreign_surface = valid_scan();
        foreign_surface.surfaces.rows[1].feature_id = 51;
        assert_eq!(
            surface_intersect_operation(&foreign_surface, 50, "Intersect 1"),
            None
        );

        let mut duplicate_surface_id = valid_scan();
        duplicate_surface_id.features.entity_tables[0]
            .entries
            .push(crate::feature::entity::dummy_table_entry(61));
        assert_eq!(
            surface_intersect_operation(&duplicate_surface_id, 50, "Intersect 1"),
            None
        );

        let mut multiple_materialized_tables = valid_scan();
        multiple_materialized_tables
            .features
            .entity_tables
            .push(table());
        assert_eq!(
            surface_intersect_operation(&multiple_materialized_tables, 50, "Intersect 1"),
            None
        );

        assert_eq!(surface_intersect_operation(&scan, 50, "Intersect"), None);
        assert_eq!(
            surface_intersect_operation(&scan, 50, "Intersect copy"),
            None
        );
    }
}

#[cfg(test)]
mod generic_sweep_tests;
