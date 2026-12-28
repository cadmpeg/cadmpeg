// SPDX-License-Identifier: Apache-2.0
//! Sketch-history links and generated surface identity helpers.

use super::super::sketch_ids::{model_sketch_id, section_owner_feature_id};
use super::super::uniqueness::{
    unique_feature_definition_for_transform, unique_section_transforms,
};
use crate::container::ContainerScan;
use crate::decode::feature_record::FeatureRecord;
use crate::decode::section::{SectionGeometry, SectionUse};
use crate::uniqueness::exactly_one;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId as IrFeatureId;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use std::collections::{BTreeMap, BTreeSet};

pub(in super::super) fn link_feature_sketch_history(
    scan: &ContainerScan,
    feature_ids: &BTreeSet<IrFeatureId>,
    features: &mut [FeatureRecord],
) -> Result<(), CodecError> {
    for transform in unique_section_transforms(&scan.features.section_transforms) {
        let Some(feature_id) = transform.feature_id else {
            continue;
        };
        let owner = crate::identity::compose_checked::<IrFeatureId>(
            &crate::identity::MODEL_FEATURE,
            feature_id,
        )?;
        let Some(definition) =
            unique_feature_definition_for_transform(&scan.features.definitions, transform)
        else {
            continue;
        };
        let Some(sketch) = model_sketch_id(scan, definition) else {
            continue;
        };
        let Some(sketch_feature) = section_owner_feature_id(scan, transform.definition_id, &sketch)
        else {
            continue;
        };
        if !feature_ids.contains(&sketch_feature) {
            continue;
        }
        let Some(feature) = exactly_one(features.iter_mut().filter(|feature| feature.id == owner))
        else {
            continue;
        };
        if !feature.dependencies.contains(&sketch_feature) {
            feature.dependencies.push(sketch_feature);
        }
    }
    Ok(())
}

pub(in super::super) fn surface_kind_for_geometry(
    geometry: &SurfaceGeometry,
) -> Option<crate::surface::SurfaceKind> {
    solved_surface_kind(geometry.solved()?)
}

fn solved_surface_kind(geometry: &SolvedSurfaceGeometry) -> Option<crate::surface::SurfaceKind> {
    match geometry {
        SolvedSurfaceGeometry::Plane(_) => Some(crate::surface::SurfaceKind::Plane),
        SolvedSurfaceGeometry::Cylinder(_) => Some(crate::surface::SurfaceKind::Cylinder),
        SolvedSurfaceGeometry::Cone(_) => Some(crate::surface::SurfaceKind::Cone),
        SolvedSurfaceGeometry::Sphere(_) => Some(crate::surface::SurfaceKind::TorusOrSphere),
        SolvedSurfaceGeometry::Torus(_) => Some(crate::surface::SurfaceKind::TorusOrSphere),
        SolvedSurfaceGeometry::Nurbs(_) => Some(crate::surface::SurfaceKind::Spline),
        SolvedSurfaceGeometry::Transformed(placed) => solved_surface_kind(placed.basis()),
        SolvedSurfaceGeometry::Polygonal(_) | SolvedSurfaceGeometry::Unknown { .. } => None,
    }
}

pub(in super::super) fn generated_surface_id_for_feature(
    tables: &[crate::feature::entity::FeatureEntityTable],
    feature_id: u32,
    source_entity_id: u32,
) -> Option<u32> {
    let mut matches = tables
        .iter()
        .filter(|table| table.feature_id == feature_id)
        .flat_map(|table| {
            table
                .entries
                .iter()
                .filter(|entry| entry.source_entity_id() == Some(source_entity_id))
                .filter(|entry| table.contains_surface_id(entry.entity_id))
                .map(|entry| entry.entity_id)
        });
    let surface_id = matches.next()?;
    matches.next().is_none().then_some(surface_id)
}

pub(in super::super) fn generated_profile_entry_is_admissible(
    feature_id: u32,
    table: &crate::feature::entity::FeatureEntityTable,
    entry: &crate::feature::entity::FeatureEntityTableEntry,
    expected_kinds: &[crate::surface::SurfaceKind],
    rows: &[crate::surface::SurfaceRow],
) -> bool {
    if entry.source_entity_id().is_none() {
        return false;
    }
    if table.contains_surface_id(entry.entity_id) {
        return crate::surface::unique_surface_row(rows, entry.entity_id).is_some_and(|row| {
            row.feature_id == feature_id
                && expected_kinds.iter().any(|kind| kind.same_family(row.kind))
        });
    }
    table.contains_non_surface_entity_id(entry.entity_id)
        && generated_profile_table_shape(table)
        && table.entries.iter().skip(2).any(|candidate| {
            table.contains_surface_id(candidate.entity_id)
                && crate::surface::unique_surface_row(rows, candidate.entity_id).is_some_and(
                    |row| {
                        row.feature_id == feature_id
                            && expected_kinds.iter().any(|kind| kind.same_family(row.kind))
                    },
                )
        })
}

pub(in super::super) fn retained_table_circle_profile_source(
    segment_table_complete: bool,
    definition: &crate::feature::definitions::FeatureDefinition,
    tables: &[crate::feature::entity::FeatureEntityTable],
    rows: &[crate::surface::SurfaceRow],
) -> Option<u32> {
    if !segment_table_complete {
        return None;
    }
    let feature_id = definition.identity.owner_feature_id()?;
    let section_ids = definition
        .segments
        .iter()
        .flat_map(|table| table.rows.ids())
        .chain(
            definition
                .order_table
                .iter()
                .flat_map(|order| order.rows.iter().map(|row| row.external_id)),
        )
        .collect::<BTreeSet<_>>();
    retained_table_circle_source(feature_id, &section_ids, tables, rows)
}

fn retained_table_circle_source(
    feature_id: u32,
    section_ids: &BTreeSet<u32>,
    tables: &[crate::feature::entity::FeatureEntityTable],
    rows: &[crate::surface::SurfaceRow],
) -> Option<u32> {
    let table = exactly_one(tables.iter().filter(|table| {
        table.feature_id == feature_id && table.surface_ids_iter().next().is_some()
    }))?;
    let [first, second, rest @ ..] = table.entries.as_slice() else {
        return None;
    };
    let cylinder = exactly_one(
        rest.iter()
            .filter(|entry| entry.source_entity_id().is_none()),
    )?;
    let profile = exactly_one(rest.iter().filter(|entry| {
        entry
            .source_entity_id()
            .is_some_and(|source| section_ids.contains(&source))
    }))?;
    if table.table_class_id != 29
        || first.class_id() != 204
        || second.class_id() != 203
        || first.source_entity_id().is_some()
        || second.source_entity_id().is_some()
        || !rest.iter().all(|entry| entry.class_id() == 200)
        || !rest
            .iter()
            .filter(|entry| entry.source_entity_id().is_some())
            .all(|entry| table.contains_non_surface_entity_id(entry.entity_id))
        || table.surface_ids_iter().count() != 3
        || table.entries.iter().enumerate().any(|(index, entry)| {
            table.entries[..index]
                .iter()
                .any(|prior| prior.entity_id == entry.entity_id)
        })
    {
        return None;
    }
    let owned = [
        (first, crate::surface::SurfaceKind::Plane),
        (second, crate::surface::SurfaceKind::Plane),
        (cylinder, crate::surface::SurfaceKind::Cylinder),
    ]
    .into_iter()
    .all(|(entry, kind)| {
        table.contains_surface_id(entry.entity_id)
            && crate::surface::unique_surface_row(rows, entry.entity_id)
                .is_some_and(|row| row.feature_id == feature_id && row.kind == kind)
    });
    owned.then(|| profile.source_entity_id()).flatten()
}

pub(in super::super) fn section_entity_is_generated_profile(
    segment_table_complete: bool,
    feature_id: Option<u32>,
    source_entity_id: u32,
    expected_kinds: &[crate::surface::SurfaceKind],
    tables: &[crate::feature::entity::FeatureEntityTable],
    rows: &[crate::surface::SurfaceRow],
) -> bool {
    if !segment_table_complete {
        return false;
    }
    let Some(feature_id) = feature_id else {
        return false;
    };
    let direct = generated_surface_id_for_feature(tables, feature_id, source_entity_id)
        .is_some_and(|surface_id| {
            crate::surface::unique_surface_row(rows, surface_id).is_some_and(|row| {
                row.feature_id == feature_id
                    && expected_kinds.iter().any(|kind| kind.same_family(row.kind))
            })
        });
    if direct {
        return true;
    }
    let rowless_matches = tables
        .iter()
        .filter(|table| table.feature_id == feature_id)
        .filter_map(|table| {
            let entry = exactly_one(
                table
                    .entries
                    .iter()
                    .filter(|entry| entry.source_entity_id() == Some(source_entity_id)),
            )?;
            (!table.contains_surface_id(entry.entity_id)
                && generated_profile_entry_is_admissible(
                    feature_id,
                    table,
                    entry,
                    expected_kinds,
                    rows,
                ))
            .then_some(())
        })
        .count();
    if rowless_matches == 1 {
        return true;
    }
    if !expected_kinds.contains(&crate::surface::SurfaceKind::Cylinder) {
        return false;
    }
    if two_cap_circular_profile_source(feature_id, source_entity_id, tables, rows) {
        return true;
    }
    let mut blind_cylinders = tables
        .iter()
        .filter(|table| table.feature_id == feature_id)
        .filter_map(|table| {
            let [rowless_cap, cap, profile, cylinder] = table.entries.as_slice() else {
                return None;
            };
            ([
                rowless_cap.class_id(),
                cap.class_id(),
                profile.class_id(),
                cylinder.class_id(),
            ] == [204, 203, 200, 200]
                && profile.source_entity_id() == Some(source_entity_id)
                && cylinder.source_entity_id().is_none()
                && table.contains_surface_id(cap.entity_id)
                && table.contains_surface_id(cylinder.entity_id)
                && table.contains_non_surface_entity_id(rowless_cap.entity_id)
                && table.contains_non_surface_entity_id(profile.entity_id)
                && crate::surface::unique_surface_row(rows, cylinder.entity_id).is_some_and(
                    |row| {
                        row.feature_id == feature_id
                            && row.kind == crate::surface::SurfaceKind::Cylinder
                    },
                ))
            .then_some(cylinder.entity_id)
        });
    blind_cylinders.next().is_some() && blind_cylinders.next().is_none()
}

fn two_cap_circular_profile_source(
    feature_id: u32,
    source_entity_id: u32,
    tables: &[crate::feature::entity::FeatureEntityTable],
    rows: &[crate::surface::SurfaceRow],
) -> bool {
    let Some(table) = exactly_one(tables.iter().filter(|table| {
        table.feature_id == feature_id && table.surface_ids_iter().next().is_some()
    })) else {
        return false;
    };
    let [first, second, profile, cylinder] = table.entries.as_slice() else {
        return false;
    };
    if table.table_class_id != 29
        || [
            first.class_id(),
            second.class_id(),
            profile.class_id(),
            cylinder.class_id(),
        ] != [204, 203, 200, 200]
        || first.source_entity_id().is_some()
        || second.source_entity_id().is_some()
        || profile.source_entity_id() != Some(source_entity_id)
        || cylinder.source_entity_id().is_some()
        || !table.contains_non_surface_entity_id(profile.entity_id)
        || table.contains_surface_id(profile.entity_id)
        || table.surface_ids_iter().count() != 3
        || table.entries.iter().enumerate().any(|(index, entry)| {
            table.entries[..index]
                .iter()
                .any(|prior| prior.entity_id == entry.entity_id)
        })
    {
        return false;
    }
    [
        (first, crate::surface::SurfaceKind::Plane),
        (second, crate::surface::SurfaceKind::Plane),
        (cylinder, crate::surface::SurfaceKind::Cylinder),
    ]
    .into_iter()
    .all(|(entry, kind)| {
        table.contains_surface_id(entry.entity_id)
            && crate::surface::unique_surface_row(rows, entry.entity_id)
                .is_some_and(|row| row.feature_id == feature_id && row.kind == kind)
    })
}

fn generated_profile_table_shape(table: &crate::feature::entity::FeatureEntityTable) -> bool {
    let [first, second, rest @ ..] = table.entries.as_slice() else {
        return false;
    };
    if table.table_class_id != 29
        || first.class_id() != 204
        || second.class_id() != 203
        || rest.is_empty()
        || !rest.iter().all(|entry| entry.source_entity_id().is_some())
    {
        return false;
    }
    table.entries.iter().enumerate().all(|(index, entry)| {
        table.entries[..index]
            .iter()
            .all(|prior| prior.entity_id != entry.entity_id)
    })
}

pub(in super::super) fn section_generated_profile_surface_kinds(
    geometry: &SectionGeometry,
) -> Option<&'static [crate::surface::SurfaceKind]> {
    match geometry {
        SectionGeometry::Line { .. } => Some(&[crate::surface::SurfaceKind::Plane]),
        SectionGeometry::Arc { .. } | SectionGeometry::Circle { .. } => {
            Some(&[crate::surface::SurfaceKind::Cylinder])
        }
        SectionGeometry::Nurbs { .. } => Some(&[
            crate::surface::SurfaceKind::Spline,
            crate::surface::SurfaceKind::Extrusion(crate::surface::ExtrusionVariant::Linear),
        ]),
        _ => None,
    }
}

pub(in super::super) fn ordered_analytic_surface_id_for_feature(
    surface_rows: &[crate::surface::SurfaceRow],
    tables: &[crate::feature::entity::FeatureEntityTable],
    feature_id: u32,
    order: &crate::feature::definitions::FeatureOrderTable,
    external_id: u32,
    geometry: &SurfaceGeometry,
) -> Option<u32> {
    order.internal_id(external_id)?;
    analytic_surface_id_for_feature(surface_rows, tables, feature_id, external_id, geometry)
}

#[cfg(test)]
mod tests {
    use super::section_entity_is_generated_profile;
    use crate::feature::entity::{entry_payload, FeatureEntityTable, FeatureEntityTableEntry};
    use crate::surface::SurfaceKind;
    use crate::test_support::surface_row;
    use std::collections::BTreeSet;

    fn entry(id: u32, class_id: u32, source: Option<u32>) -> FeatureEntityTableEntry {
        FeatureEntityTableEntry {
            entity_id: id,
            payload: entry_payload(class_id, source, None, None),
            prefixed: false,
            offset: 0,
            end_offset: 1,
        }
    }

    #[test]
    fn blind_cylinder_profile_requires_class_29_and_owned_plane_cap() {
        let entries = vec![
            entry(1, 204, None),
            entry(2, 203, None),
            entry(3, 200, Some(77)),
            entry(4, 200, None),
        ];
        let surface_ids = BTreeSet::from([2, 4]);
        let wrong_class = [FeatureEntityTable::new(
            10,
            99,
            entries.clone(),
            &surface_ids,
            0,
        )];
        let rows = [
            surface_row(2, SurfaceKind::Plane, 10, 1),
            surface_row(4, SurfaceKind::Cylinder, 10, 2),
        ];
        assert!(!section_entity_is_generated_profile(
            true,
            Some(10),
            77,
            &[SurfaceKind::Cylinder],
            &wrong_class,
            &rows,
        ));
        let valid_class = [FeatureEntityTable::new(10, 29, entries, &surface_ids, 0)];
        let non_plane_cap = [
            surface_row(2, SurfaceKind::Cylinder, 10, 1),
            surface_row(4, SurfaceKind::Cylinder, 10, 2),
        ];
        assert!(!section_entity_is_generated_profile(
            true,
            Some(10),
            77,
            &[SurfaceKind::Cylinder],
            &valid_class,
            &non_plane_cap,
        ));
        assert!(section_entity_is_generated_profile(
            true,
            Some(10),
            77,
            &[SurfaceKind::Cylinder],
            &valid_class,
            &rows,
        ));
    }
}

pub(in super::super) fn analytic_surface_id_for_feature(
    surface_rows: &[crate::surface::SurfaceRow],
    tables: &[crate::feature::entity::FeatureEntityTable],
    feature_id: u32,
    external_id: u32,
    geometry: &SurfaceGeometry,
) -> Option<u32> {
    let surface_id = generated_surface_id_for_feature(tables, feature_id, external_id)?;
    let expected_kind = surface_kind_for_geometry(geometry)?;
    crate::surface::unique_surface_row(surface_rows, surface_id)
        .is_some_and(|row| row.feature_id == feature_id && row.kind.same_family(expected_kind))
        .then_some(surface_id)
}

pub(in super::super) fn ordered_family_surface_bindings_for_feature(
    surface_rows: &[crate::surface::SurfaceRow],
    feature_id: u32,
    tables: &[crate::feature::entity::FeatureEntityTable],
    order: &crate::feature::definitions::FeatureOrderTable,
    external_ids: impl IntoIterator<Item = u32>,
    expected_kind: crate::surface::SurfaceKind,
) -> BTreeMap<u32, u32> {
    let mut bindings = BTreeMap::new();
    let mut bound_surfaces = BTreeSet::new();
    for external_id in external_ids {
        if order.internal_id(external_id).is_none() {
            return BTreeMap::new();
        }
        let Some(surface_id) = generated_surface_id_for_feature(tables, feature_id, external_id)
        else {
            return BTreeMap::new();
        };
        if !crate::surface::unique_surface_row(surface_rows, surface_id)
            .is_some_and(|row| row.feature_id == feature_id && row.kind.same_family(expected_kind))
            || bound_surfaces.contains(&surface_id)
        {
            return BTreeMap::new();
        }
        bound_surfaces.insert(surface_id);
        bindings.insert(external_id, surface_id);
    }
    bindings
}

pub(in super::super) fn profile_segment_ids(
    definition_id: u32,
    segments: &[&crate::feature::definitions::FeatureSegment],
    profiles: &[Vec<SectionUse>],
) -> BTreeSet<u32> {
    let mut ids = BTreeSet::new();
    for segment in segments {
        let matches = profiles.iter().flatten().any(|entity_use| {
            let Some(suffix) = entity_use
                .entity
                .as_str()
                .strip_prefix("creo:featdefs:sketch_entity#")
            else {
                return false;
            };
            let Some((scope, external)) = suffix.split_once(':') else {
                return false;
            };
            crate::identity::matches_numbered_identity(scope, "", definition_id)
                && crate::identity::matches_numbered_identity(external, "", segment.external_id)
        });
        if matches {
            ids.insert(segment.external_id);
        }
    }
    ids
}
