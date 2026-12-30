// SPDX-License-Identifier: Apache-2.0
//! Inventor-native validation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};

mod records;
mod sheet_metal;

use records::{check_records, StoredTypes};

use cadmpeg_asm::brep::records::{BodyNativeKey, FaceNativeKey};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::{
    report::{
        check::{Check, Finding, RuleName},
        Severity,
    },
    CadIr, NativeUnknownRecord,
};

use crate::design::{PmDcExpression, PmDcExpressionKind, PmDcParameter, PmDcUnit, PmDcUnitKind};
use crate::feature::{
    PmDcEntityStyleLink, PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeatureTerminator, PmDcKernelEntityLink, PmDcPatternFeature, PmDcWorkPlane,
};
use crate::label::PmDcFeatureLabel;
use crate::sketch::{
    PmDcDirection, PmDcSketch, PmDcSketchConstraint, PmDcSketchConstraintKind, PmDcSketchEntity,
    PmDcSketchEntityKind, PmDcTransform, PointTail,
};

use crate::native::protein::{ProteinAssetRecord, ProteinRecord, ProteinRejectionRecord};
use crate::native::ufrx::{ExternalReferenceRecord, FamilyMembers, UfrxRecord};
use crate::native::{
    ActiveCarrierRecord, AssemblyOccurrenceRecord, AssemblyPlacementRecord, DatabaseIssueRecord,
    DatabaseRecord, MetaSectionRecord, MetaTypeRecord, PmAppDefaultStyleRecord,
    PmAppRenderingStyleRecord, PmGraphicsFaceRecord, PmGraphicsPrimaryColorStyleRecord,
    PmGraphicsStyleCollectionRecord, PropertyRecord, PropertySectionRecord, PropertySetIssueRecord,
    PropertySetRecord, RevisionRecord, RseRecordRecord, SegmentBulkIssueRecord, SegmentBulkRecord,
    SegmentMetaIssueRecord, SegmentMetaRecord, SegmentPairRecord, SegmentRegistryRecord,
    StorageBandRecord, StructuralIssueRecord, UnpairedSegmentRecord,
};
use crate::pmdc::PmDcReference;
use crate::record_identity::RecordIdentity;
use crate::record_issue::RecordIssue;

const ARENAS: &[&str] = &[
    "active_carrier",
    "assembly_groundings",
    "assembly_occurrences",
    "assembly_placements",
    "assembly_record_issues",
    "body_native_keys",
    "database_issues",
    "databases",
    "design_record_issues",
    "design_view_representations",
    "design_view_visibility",
    "embedded_references",
    "external_references",
    "feature_record_issues",
    "edge_continuities",
    "edge_ownerships",
    "face_sidedness",
    "face_native_keys",
    "meta_sections",
    "meta_types",
    "mesh_surface_sentinels",
    "properties",
    "pm_app_default_styles",
    "pm_app_rendering_styles",
    "pm_dc_expressions",
    "pm_dc_feature_dimensions",
    "pm_dc_feature_labels",
    "pm_dc_feature_properties",
    "pm_dc_feature_terminators",
    "pm_dc_features",
    "pm_dc_kernel_entity_links",
    "pm_dc_model_roots",
    "pm_dc_parameter_tables",
    "pm_dc_pattern_features",
    "pm_dc_entity_style_links",
    "pm_dc_parameters",
    "pm_dc_directions",
    "pm_dc_sketch_entities",
    "pm_dc_sketch_constraints",
    "pm_dc_sketches",
    "pm_dc_transforms",
    "pm_dc_units",
    "pm_dc_work_planes",
    "pm_graphics_faces",
    "pm_graphics_style_collections",
    "pm_graphics_primary_color_styles",
    "presentation_record_issues",
    "property_sections",
    "property_set_issues",
    "property_sets",
    "protein",
    "protein_assets",
    "protein_entries",
    "protein_rejections",
    "revisions",
    "rse_records",
    "segment_bulk",
    "segment_bulk_issues",
    "segment_meta",
    "segment_meta_issues",
    "segment_pairs",
    "segment_registry",
    "sketch_record_issues",
    "storage_bands",
    "structural_issues",
    "tolerant_coedge_parameters",
    "tolerant_edge_tails",
    "tolerant_vertex_tails",
    "transform_hints",
    "ufrx",
    "ufrx_model_states",
    "ufrx_occurrences",
    "unknowns",
    "unpaired_segments",
    "vertex_ownerships",
    "wire_topologies",
];

const OPTIONAL_ARENAS: &[&str] = &[
    "component_instances",
    "database_references",
    "pm_dc_sketch_block_definitions",
    "pm_dc_spatial_sketches",
    "pm_dc_spatial_sketch_arcs",
    "pm_dc_spatial_sketch_constraints",
    "pm_dc_spatial_sketch_splines",
    "pm_dc_spatial_sketch_routes",
    "pm_dc_spatial_sketch_ellipse_arcs",
    "pm_dc_spatial_sketch_copied_curves",
    "pm_dc_thread_definitions",
    "body_wrapper_links",
    "composite_member_links",
    "feature_history_states",
    "history_states",
    "pm_dc_sheet_metal_styles",
    "pm_dc_sheet_metal_flanges",
    "pm_dc_sheet_metal_faces",
    "pm_app_sheet_metal_unfold_rules",
    "pm_app_sheet_metal_unfold_selections",
    "drawing_records",
    "drawing_metadata_references",
    "drawing_reference_tables",
    "drawing_record_issues",
    "pm_dc_pattern_operands",
    "am_dc_constraints",
    "am_dc_feature_items",
    "am_dc_work_axes",
    "am_dc_work_planes",
    "am_dc_work_points",
];

pub(crate) fn validate_native(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
) -> Result<Vec<Finding>, CodecError> {
    let Some(namespace) = ir.native.own(token) else {
        return Ok(Vec::new());
    };
    let actual_arenas = namespace
        .arenas()
        .keys()
        .map(cadmpeg_core::text::NonBlankString::as_str)
        .collect::<HashSet<_>>();
    let expected_arenas = ARENAS.iter().copied().collect::<HashSet<_>>();
    let allowed_arenas = ARENAS
        .iter()
        .chain(OPTIONAL_ARENAS)
        .copied()
        .collect::<HashSet<_>>();
    if !expected_arenas.is_subset(&actual_arenas) || !actual_arenas.is_subset(&allowed_arenas) {
        let mut missing = expected_arenas
            .difference(&actual_arenas)
            .copied()
            .collect::<Vec<_>>();
        let mut unexpected = actual_arenas
            .difference(&allowed_arenas)
            .copied()
            .collect::<Vec<_>>();
        missing.sort_unstable_by(Ord::cmp);
        unexpected.sort_unstable_by(Ord::cmp);
        return Ok(vec![finding_with_rule(
            NATIVE_ARENAS,
            Check::NativeLinks,
            format!(
                "Inventor native namespace has missing arenas {missing:?} and unexpected arenas {unexpected:?}"
            ),
            None,
        )]);
    }
    let data = match NativeData::load(ctx, namespace) {
        Ok(data) => data,
        Err(error) => {
            return Ok(vec![error.into_finding(
                NATIVE_ARENAS,
                "Inventor native arenas are invalid",
            )?]);
        }
    };

    let mut findings = Vec::new();
    validate_databases(&data, &mut findings);
    validate_segments(&data, &mut findings);
    crate::drawing::validate_native(
        ctx,
        namespace,
        &data.records,
        &data.metadata,
        &data.registry,
        &data.meta_sections,
        &mut findings,
    )?;
    validate_active_carrier(&data, &mut findings);
    for detail in crate::feature::history_states::validate(
        &data.feature_history_states,
        &data.pm_dc_features,
        &data.active_carrier,
    ) {
        findings.push(finding_with_rule(
            NATIVE_LINKS,
            Check::NativeLinks,
            detail,
            None,
        ));
    }
    let stored = StoredTypes::new(&data.records);
    validate_design(&data, &stored, &mut findings);
    validate_sketches(&data, &stored, &mut findings);
    validate_features(&data, &stored, &mut findings);
    unique(
        &mut findings,
        data.unknowns.iter().map(|record| record.id.as_str()),
        "ASM unknown-record id",
    );
    validate_properties(&data, &mut findings)?;
    validate_protein(&data, &mut findings);
    unique(
        &mut findings,
        data.protein_assets.iter().map(|record| record.id.as_str()),
        "Protein asset id",
    );
    validate_protein_assets(&data, &mut findings);
    validate_protein_rejections(&data, &mut findings);
    validate_protein_record_coverage(&data, &mut findings);
    validate_ufrx(ir, &data, &mut findings);
    validate_assembly(ctx, ir, &data, &mut findings)?;
    validate_presentation(ir, &data, &stored, &mut findings);
    for issue in &data.structural_issues {
        findings.push(finding(
            Check::NativeLinks,
            format!("Inventor {}: {}", issue.scope, issue.detail),
            Some(issue.id.clone()),
        ));
    }
    for issue in &data.property_issues {
        findings.push(Finding {
            severity: Severity::Warning,
            ..finding(
                Check::NativeLinks,
                format!("Inventor property set {:?}: {}", issue.path, issue.detail),
                Some(issue.id.clone()),
            )
        });
    }
    if document_kind(ir) == Some("part") && ir.scope().design {
        findings.extend(crate::design_v11::validate_states(ir, &ctx.policy().limits));
    }
    Ok(findings)
}

fn validate_design(data: &NativeData, stored: &StoredTypes<'_>, findings: &mut Vec<Finding>) {
    check_records(
        findings,
        stored,
        "parameter",
        &data.pm_dc_parameters,
        |parameter, references| {
            references.extend([
                parameter.header.next,
                parameter.header.context,
                parameter.unit,
                parameter.formula,
            ]);
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "expression",
        &data.pm_dc_expressions,
        |expression, references| {
            references.push(expression.unit);
            match &expression.kind {
                PmDcExpressionKind::Value { .. } => {}
                PmDcExpressionKind::ParameterReference { operand, .. }
                | PmDcExpressionKind::Unary { operand, .. } => references.push(*operand),
                PmDcExpressionKind::Binary { left, right, .. } => {
                    references.extend([*left, *right]);
                }
                PmDcExpressionKind::Function { arguments, .. } => {
                    references.extend(arguments.references());
                }
            }
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "unit",
        &data.pm_dc_units,
        |unit, references| match &unit.kind {
            PmDcUnitKind::Definition {
                numerators,
                denominators,
                derived,
                ..
            } => {
                references.extend(numerators.references());
                references.extend(denominators.references());
                references.push(*derived);
            }
            PmDcUnitKind::Base { .. } => {}
        },
        |_| true,
    );
    validate_parameter_scopes(data, stored, findings);
    for issue in &data.design_record_issues {
        findings.push(finding(
            Check::NativeLinks,
            format!("Inventor design record: {}", issue.detail),
            Some(crate::record_identity::record_id(
                "record",
                &issue.segment_token,
                issue.record_ordinal,
            )),
        ));
    }
}

fn validate_parameter_scopes(
    data: &NativeData,
    stored: &StoredTypes<'_>,
    findings: &mut Vec<Finding>,
) {
    let table_type = crate::pmdc::type_id_string(crate::design::scope::PARAMETER_TABLE_TYPE);
    let root_type = crate::pmdc::type_id_string(crate::design::scope::MODEL_ROOT_TYPE);
    let names_type = |identity: &RecordIdentity, reference: PmDcReference, expected: &str| {
        reference.record_ordinal().is_none()
            || stored.target(identity.segment_token.as_str(), reference) == Some(expected)
    };
    check_records(
        findings,
        stored,
        "parameter table",
        &data.pm_dc_parameter_tables,
        |table, references| {
            references.push(table.next);
            references.extend(table.members.references());
            references.extend(table.names.iter().map(|named| named.reference));
        },
        |table| {
            table.identity.type_id.as_str() == table_type
                && names_type(&table.identity, table.context, &root_type)
        },
    );
    check_records(
        findings,
        stored,
        "model root",
        &data.pm_dc_model_roots,
        |root, references| {
            references.push(root.next);
            references.extend(root.members.references());
        },
        |root| {
            root.identity.type_id.as_str() == root_type
                && names_type(&root.identity, root.parameter_table, &table_type)
        },
    );
}

fn validate_sketches(data: &NativeData, stored: &StoredTypes<'_>, findings: &mut Vec<Finding>) {
    let spatial_type = crate::pmdc::type_id_string(crate::sketch::spatial::TYPE);
    check_records(
        findings,
        stored,
        "spatial-sketch",
        &data.pm_dc_spatial_sketches,
        |record, references| {
            references.extend([record.header.next, record.header.context]);
            references.extend(record.entities.references());
        },
        |record| {
            // The flags extension word exists from segment major version 28.
            let extension = (record.save_version_major >= 28).then_some(0);
            matches!(record.save_version_major, 15..=31)
                && record.header.flags_extension == extension
                && record.entities.marker() == 8
                && record.header.stamps.is_empty()
                && record.identity.type_id.as_str() == spatial_type
        },
    );
    let names_spatial_sketch = |identity: &RecordIdentity, reference: PmDcReference| {
        stored.target(identity.segment_token.as_str(), reference) == Some(spatial_type.as_str())
    };
    check_records(
        findings,
        stored,
        "spatial-sketch arc",
        &data.pm_dc_spatial_sketch_arcs,
        |record, references| {
            references.extend([
                record.header.next,
                record.header.context,
                record.center_point,
            ]);
            references.extend(record.points.references());
        },
        |record| {
            matches!(record.save_version_major, 15..=31)
                && record.points.marker() == 2
                && names_spatial_sketch(&record.identity, named_sketch(&record.values))
        },
    );
    check_records(
        findings,
        stored,
        "spatial-sketch constraint",
        &data.pm_dc_spatial_sketch_constraints,
        |record, references| {
            references.extend([
                record.header.next,
                record.header.context,
                record.middle,
                record.sketch,
            ]);
            references.extend(record.entities.references());
            for list in &record.lists {
                references.extend(list.references());
            }
        },
        |record| {
            matches!(record.save_version_major, 15..=31)
                && record.state == -1
                && record.entities.marker() == 2
                && record.lists.iter().all(|list| list.marker() == 6)
                && names_spatial_sketch(&record.identity, record.sketch)
        },
    );
    validate_spatial_curve_members(
        findings,
        stored,
        &data.pm_dc_spatial_sketch_splines,
        "spline",
    );
    validate_spatial_curve_members(
        findings,
        stored,
        &data.pm_dc_spatial_sketch_routes,
        "route line",
    );
    validate_spatial_curve_members(
        findings,
        stored,
        &data.pm_dc_spatial_sketch_ellipse_arcs,
        "ellipse arc",
    );
    validate_spatial_curve_members(
        findings,
        stored,
        &data.pm_dc_spatial_sketch_copied_curves,
        "copied curve",
    );
    check_records(
        findings,
        stored,
        "sketch",
        &data.pm_dc_sketches,
        |sketch, references| {
            references.extend([
                sketch.header.next,
                sketch.header.context,
                sketch.transform,
                sketch.direction,
            ]);
            references.extend(sketch.entities.references());
            if let Some(list) = &sketch.auxiliary {
                references.extend(list.references());
            }
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "sketch-block-definition",
        &data.pm_dc_sketch_block_definitions,
        |definition, references| {
            references.extend([
                definition.header.next,
                definition.header.context,
                definition.transform,
                definition.direction,
                definition.insertion,
            ]);
            for list in [
                &definition.entities,
                &definition.auxiliary,
                &definition.instances,
            ] {
                references.extend(list.references());
            }
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "sketch-entity",
        &data.pm_dc_sketch_entities,
        add_entity_references,
        |_| true,
    );
    validate_point_tails(data, stored, findings);
    check_records(
        findings,
        stored,
        "transform",
        &data.pm_dc_transforms,
        |transform, references| {
            references.extend([transform.header.next, transform.header.context]);
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "sketch-constraint",
        &data.pm_dc_sketch_constraints,
        |constraint, references| references.extend(sketch_constraint_references(constraint)),
        |_| true,
    );
    check_records(
        findings,
        stored,
        "direction",
        &data.pm_dc_directions,
        |direction, references| {
            references.extend([direction.header.next, direction.header.context]);
        },
        |_| true,
    );
    for issue in &data.sketch_record_issues {
        findings.push(finding(
            Check::NativeLinks,
            format!("Inventor sketch record: {}", issue.detail),
            Some(issue.id()),
        ));
    }
}

fn validate_point_tails(data: &NativeData, stored: &StoredTypes<'_>, findings: &mut Vec<Finding>) {
    let entities = crate::record_identity::record_index(&data.pm_dc_sketch_entities);
    for entity in &data.pm_dc_sketch_entities {
        if !entity.tail_matches_version() {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor point tail form does not match save_version_major".into(),
                Some(entity.id()),
            ));
        }
        let PmDcSketchEntityKind::Point {
            tail: PointTail::Paired(paired),
            ..
        } = &entity.kind
        else {
            continue;
        };
        let token = entity.identity.segment_token.as_str();
        let resolves = paired.operands().iter().all(|reference| {
            reference
                .record_ordinal()
                .and_then(|ordinal| *entities.get(&(token, ordinal))?)
                .is_some_and(|operand| {
                    operand.identity.type_id.as_str()
                        == crate::pmdc::type_id_string(operand.kind.record_type_id())
                        && stored.stores(&operand.identity)
                })
        });
        if !resolves {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor point paired operand does not resolve to a sketch entity".into(),
                Some(entity.id()),
            ));
        }
    }
}

fn add_entity_references(
    entity: &crate::sketch::PmDcSketchEntityPayload,
    references: &mut Vec<PmDcReference>,
) {
    references.extend([entity.header.next, entity.header.context, entity.sketch]);
    match &entity.kind {
        PmDcSketchEntityKind::Point {
            endpoint_of,
            center_of,
            tail,
            ..
        } => {
            references.extend(endpoint_of.references());
            references.extend(center_of.references());
            match tail {
                PointTail::Absent => {}
                PointTail::Present {
                    associations,
                    links,
                    ..
                } => {
                    references.extend(associations.references());
                    if let Some(links) = links {
                        references.extend(links.references());
                    }
                }
                PointTail::Paired(paired) => references.extend(paired.operands()),
            }
        }
        PmDcSketchEntityKind::Spline { data } => {
            references.extend(data.points.references());
            for list in &data.auxiliary {
                references.extend(list.references());
            }
        }
        PmDcSketchEntityKind::MemberCurve { data } => {
            references.extend(data.points.references());
            for list in &data.auxiliary {
                references.extend(list.references());
            }
        }
        PmDcSketchEntityKind::Line {
            points, auxiliary, ..
        } => {
            references.extend(points.references());
            for list in auxiliary {
                references.extend(list.references());
            }
        }
        PmDcSketchEntityKind::Circle {
            points,
            auxiliary,
            center,
            ..
        }
        | PmDcSketchEntityKind::Ellipse {
            points,
            auxiliary,
            center,
            ..
        } => {
            references.extend(points.references());
            for list in auxiliary {
                references.extend(list.references());
            }
            references.push(*center);
        }
        PmDcSketchEntityKind::Polygon { reference, .. } => references.push(*reference),
        PmDcSketchEntityKind::BlockInstance {
            definition, group, ..
        } => references.extend([*definition, *group]),
        PmDcSketchEntityKind::BlockMember { instances, member } => {
            references.extend(instances.references());
            references.push(*member);
        }
    }
}

fn validate_features(data: &NativeData, stored: &StoredTypes<'_>, findings: &mut Vec<Finding>) {
    sheet_metal::records(data, stored, findings);
    check_records(
        findings,
        stored,
        "feature",
        &data.pm_dc_features,
        |feature, references| {
            references.extend([feature.header.next, feature.header.context]);
            references.extend(feature.properties.references());
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "pattern-feature",
        &data.pm_dc_pattern_features,
        |feature, references| {
            references.extend([feature.header.next, feature.header.context]);
            references.extend(feature.properties.references());
            references.extend(feature.participants.references());
            references.extend(crate::feature::circpat::record_words(feature));
        },
        |_| true,
    );
    let properties_by_record = crate::record_identity::record_index(&data.pm_dc_feature_properties);
    let selection_list_type = crate::pmdc::type_id_string(crate::feature::SELECTION_LIST_TYPE);
    let kernel_links = crate::record_identity::record_index(&data.pm_dc_kernel_entity_links);
    let dimension_type = crate::pmdc::type_id_string(crate::feature::revolve::DIMENSION_TYPE);
    check_records(
        findings,
        stored,
        "feature dimension",
        &data.pm_dc_feature_dimensions,
        |dimension, references| references.push(dimension.parameter),
        |dimension| dimension.identity.type_id.as_str() == dimension_type,
    );
    check_records(
        findings,
        stored,
        "feature-property",
        &data.pm_dc_feature_properties,
        add_property_references,
        |property| {
            crate::feature::thicken::property_kind_matches_class(
                property.identity.type_id.as_str(),
                &property.kind,
            ) && crate::feature::motion::property_is_valid(property, |reference| {
                stored.target(property.identity.segment_token.as_str(), reference)
            })
        },
    );
    for property in &data.pm_dc_feature_properties {
        let type_at = |ordinal| stored.type_at(property.identity.segment_token.as_str(), ordinal);
        if !face_property_is_admitted(property, |ordinal| {
            *properties_by_record.get(&(property.identity.segment_token.as_str(), ordinal))?
        }) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmDc face selection has an invalid record type, list, or member".into(),
                Some(property.id()),
            ));
        }
        if !crate::feature::sheet_metal::valid_references(property, type_at) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor sheet-metal property has an invalid record or operand type".into(),
                Some(property.id()),
            ));
        }
        if !crate::feature::loft_sweep::valid_references(property, type_at, |ordinal| {
            kernel_links
                .get(&(property.identity.segment_token.as_str(), ordinal))
                .and_then(Option::as_ref)
                .copied()
        }) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor loft section control or reference type is invalid".into(),
                Some(property.id()),
            ));
        }
        if let Some(message) = fillet_continuity_type_error(&property.kind, type_at) {
            findings.push(finding(
                Check::NativeLinks,
                message.into(),
                Some(property.id()),
            ));
        }
        if !fillet_option_is_admitted(&property.kind, type_at) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmDc fillet edge-set option is not a Boolean record".into(),
                Some(property.id()),
            ));
        }
        if matches!(
            property.kind,
            PmDcFeaturePropertyKind::References {
                family: crate::feature::PmDcFeatureReferenceFamily::SelectionList,
                ..
            }
        ) != (property.identity.type_id.as_str() == selection_list_type)
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor selection list has the wrong PmDc record type".into(),
                Some(property.id()),
            ));
        }
    }
    check_records(
        findings,
        stored,
        "entity-style-link",
        &data.pm_dc_entity_style_links,
        |link, references| {
            references.extend([link.header.owner, link.header.parent, link.header.next]);
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "thread-definition",
        &data.pm_dc_thread_definitions,
        |thread, references| {
            references.extend([
                thread.header.owner,
                thread.header.parent,
                thread.header.next,
            ]);
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "feature-label",
        &data.pm_dc_feature_labels,
        |label, references| {
            references.extend([label.header.owner, label.header.parent, label.header.next]);
            references.extend(label.participants.references());
        },
        |_| true,
    );
    check_records(
        findings,
        stored,
        "kernel entity link",
        &data.pm_dc_kernel_entity_links,
        |link, references| references.push(link.body),
        |_| true,
    );
    check_records(
        findings,
        stored,
        "work plane",
        &data.pm_dc_work_planes,
        |plane, references| references.extend([plane.header.next, plane.header.context]),
        |_| true,
    );
    check_records(
        findings,
        stored,
        "feature-terminator",
        &data.pm_dc_feature_terminators,
        |terminator, references| {
            references.extend([terminator.header.next, terminator.header.context]);
        },
        |_| true,
    );
    let labels = data
        .pm_dc_feature_labels
        .iter()
        .filter_map(|label| {
            Some((
                (
                    label.identity.segment_token.as_str(),
                    label.header.owner.index().checked_sub(1)?,
                ),
                label,
            ))
        })
        .collect::<HashMap<_, _>>();
    for source in &data.pm_dc_features {
        let token = source.identity.segment_token.as_str();
        let family = labels
            .get(&(token, source.identity.record_ordinal))
            .and_then(|label| {
                crate::feature::loft_sweep::slots::Family::from_class_id(label.class_id())
            });
        if family.is_some_and(|family| {
            !family.valid_slots(source, |ordinal| stored.type_at(token, ordinal))
        }) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor loft or sweep property slot has an invalid record type".into(),
                Some(source.id()),
            ));
        }
    }
    let pattern_operands = if data.pm_dc_pattern_operands.is_empty() {
        crate::feature::pattern::Operands::default()
    } else {
        crate::feature::pattern::Operands::from_native(&data.pm_dc_pattern_operands, &data.records)
    };
    for operand in &data.pm_dc_pattern_operands {
        if !pattern_operands.matches_record(operand) {
            findings.push(finding(Check::NativeLinks, "Inventor rectangular-pattern operand does not resolve to a unique typed RSe record".into(), Some(operand.id())));
        }
    }
    for source in data
        .pm_dc_pattern_features
        .iter()
        .filter(|source| source.is_rectangular())
    {
        if pattern_operands
            .validate_suppression(source, &data.pm_dc_feature_properties)
            .is_err()
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor rectangular-pattern suppression does not match its instance counts"
                    .into(),
                Some(source.id()),
            ));
        }
    }
    for issue in &data.feature_record_issues {
        findings.push(finding(
            Check::NativeLinks,
            format!("Inventor feature record: {}", issue.detail),
            Some(issue.id()),
        ));
    }
}

fn add_property_references(
    property: &crate::feature::PmDcFeaturePropertyPayload,
    references: &mut Vec<PmDcReference>,
) {
    references.extend([property.header.next, property.header.context]);
    match &property.kind {
        PmDcFeaturePropertyKind::Derived { definition } => {
            references.extend(definition.references());
        }
        PmDcFeaturePropertyKind::SheetMetal { definition } => {
            references.extend(definition.typed_references().into_iter().map(|(r, _)| r));
        }
        PmDcFeaturePropertyKind::References { items, .. } => {
            references.extend(items.references());
        }
        PmDcFeaturePropertyKind::BodySet { items, .. } => {
            references.extend(
                items
                    .references()
                    .iter()
                    .filter(|reference| reference.qualified()),
            );
        }
        PmDcFeaturePropertyKind::SurfaceBody { body } => {
            if body.qualified() {
                references.push(*body);
            }
        }
        PmDcFeaturePropertyKind::ThickenSelection { faces, parameter } => {
            references.extend([*faces, *parameter]);
        }
        PmDcFeaturePropertyKind::ProfileSelection { entity_link, .. } => {
            references.push(*entity_link);
        }
        PmDcFeaturePropertyKind::LoftSection {
            entity_link,
            condition,
            parameters,
            option,
            ..
        } => {
            references.extend([*entity_link, *condition, *option]);
            references.extend(parameters);
        }
        PmDcFeaturePropertyKind::LoftFaceLoopParticipant {
            face_item,
            edge_items,
            group,
            ..
        } => {
            references.extend([*face_item, *group]);
            references.extend(edge_items.references());
        }
        PmDcFeaturePropertyKind::LoftFaceLoopGroup { items, owner, .. } => {
            references.extend(items.references());
            references.push(*owner);
        }
        PmDcFeaturePropertyKind::MappedPoint { curve, .. } => references.push(*curve),
        PmDcFeaturePropertyKind::Placement {
            transform,
            point,
            value,
        } => references.extend([*transform, *point, *value]),
        PmDcFeaturePropertyKind::VariableFilletSet {
            edges,
            stations,
            control,
        } => references.extend([*edges, *stations, *control]),
        PmDcFeaturePropertyKind::FilletStation {
            point,
            radius,
            edge,
        } => references.extend([*point, *radius, *edge]),
        PmDcFeaturePropertyKind::FilletStations { items, extra } => {
            references.extend(items.references());
            references.extend(extra.references());
        }
        PmDcFeaturePropertyKind::FilletEdgeSet {
            edges,
            radius,
            selection,
            continuity,
            option,
        } => {
            references.extend([*edges, *radius, *selection, *continuity]);
            references.extend(option);
        }
        PmDcFeaturePropertyKind::Mirror { .. }
        | PmDcFeaturePropertyKind::Enumeration { .. }
        | PmDcFeaturePropertyKind::WideEnumeration { .. }
        | PmDcFeaturePropertyKind::CircularPatternMode { .. }
        | PmDcFeaturePropertyKind::Boolean { .. }
        | PmDcFeaturePropertyKind::RdxVariable { .. }
        | PmDcFeaturePropertyKind::EdgeItem { .. }
        | PmDcFeaturePropertyKind::FaceItem { .. }
        | PmDcFeaturePropertyKind::TerminationFlag { .. } => {}
        PmDcFeaturePropertyKind::WorkAxis {
            references: axis, ..
        } => {
            references.extend(axis.references());
        }
        PmDcFeaturePropertyKind::PlaneSurface {
            references: surface,
            ..
        }
        | PmDcFeaturePropertyKind::ParametricSurface {
            references: surface,
            ..
        } => {
            references.extend(surface);
        }
        PmDcFeaturePropertyKind::WorkPoint {
            references: point, ..
        } => {
            for list in point {
                references.extend(list.references());
            }
        }
    }
}

fn face_property_is_admitted<'a>(
    property: &PmDcFeatureProperty,
    property_at: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
) -> bool {
    use crate::feature::{FACE_COLLECTION_TYPE, FACE_ITEM_TYPE};
    use crate::pmdc::type_id_eq;
    let valid_item = |item: &PmDcFeatureProperty| {
        type_id_eq(item.identity.type_id.as_str(), FACE_ITEM_TYPE)
            && matches!(&item.kind, PmDcFeaturePropertyKind::FaceItem { index_references }
                if index_references.marker() == 2)
    };
    match &property.kind {
        PmDcFeaturePropertyKind::FaceItem { .. } => valid_item(property),
        PmDcFeaturePropertyKind::References {
            family: crate::feature::PmDcFeatureReferenceFamily::FaceCollection,
            items,
        } => {
            type_id_eq(property.identity.type_id.as_str(), FACE_COLLECTION_TYPE)
                && items.marker() == 2
                && items.references().iter().all(|reference| {
                    reference
                        .record_ordinal()
                        .and_then(&property_at)
                        .is_some_and(valid_item)
                })
        }
        _ => {
            !type_id_eq(property.identity.type_id.as_str(), FACE_ITEM_TYPE)
                && !type_id_eq(property.identity.type_id.as_str(), FACE_COLLECTION_TYPE)
        }
    }
}

fn validate_presentation(
    ir: &CadIr,
    data: &NativeData,
    stored: &StoredTypes<'_>,
    findings: &mut Vec<Finding>,
) {
    unique(
        findings,
        data.pm_app_default_styles
            .iter()
            .map(|record| record.id.as_str()),
        "PmApp default-style id",
    );
    unique(
        findings,
        data.pm_app_rendering_styles
            .iter()
            .map(|record| record.id.as_str()),
        "PmApp rendering-style id",
    );
    unique(
        findings,
        data.pm_app_default_styles
            .iter()
            .map(|record| (record.segment_token.as_str(), record.record_ordinal)),
        "PmApp default-style record key",
    );
    unique(
        findings,
        data.pm_app_rendering_styles
            .iter()
            .map(|record| (record.segment_token.as_str(), record.record_ordinal)),
        "PmApp rendering-style record key",
    );
    unique(
        findings,
        data.pm_graphics_faces
            .iter()
            .map(|record| record.id.as_str()),
        "PmGraphics face id",
    );
    unique(
        findings,
        data.pm_graphics_faces
            .iter()
            .map(|record| (record.segment_token.as_str(), record.record_ordinal)),
        "PmGraphics face record key",
    );
    unique(
        findings,
        data.pm_graphics_style_collections
            .iter()
            .map(PmGraphicsStyleCollectionRecord::id),
        "PmGraphics style-collection id",
    );
    unique(
        findings,
        data.pm_graphics_style_collections
            .iter()
            .map(|record| (record.segment_token(), record.record_ordinal())),
        "PmGraphics style-collection record key",
    );
    unique(
        findings,
        data.pm_graphics_primary_color_styles
            .iter()
            .map(|record| record.id.as_str()),
        "PmGraphics primary-color style id",
    );
    unique(
        findings,
        data.pm_graphics_primary_color_styles
            .iter()
            .map(|record| (record.segment_token.as_str(), record.record_ordinal)),
        "PmGraphics primary-color style record key",
    );
    unique(
        findings,
        data.face_native_keys
            .iter()
            .map(cadmpeg_asm::brep::records::FaceNativeKey::id),
        "ASM face-native-key id",
    );
    unique(
        findings,
        data.face_native_keys
            .iter()
            .filter_map(|record| record.asm_face_key),
        "ASM non-null face Design key",
    );
    let neutral_faces = ir
        .geometry
        .faces
        .iter()
        .map(|face| &face.id)
        .collect::<HashSet<_>>();
    for record in &data.face_native_keys {
        if !neutral_faces.contains(&record.face) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor ASM face-native-key record does not resolve to a neutral face".into(),
                Some(record.id()),
            ));
        }
    }

    let mut stored_ordinals = HashMap::<&str, Vec<u32>>::new();
    for record in &data.records {
        stored_ordinals
            .entry(record.token.as_str())
            .or_default()
            .push(record.ordinal);
    }
    let referencing_segments = data
        .pm_app_default_styles
        .iter()
        .map(|record| (record.segment_token.as_str(), record.segment_version_major))
        .chain(
            data.pm_graphics_faces
                .iter()
                .map(|record| (record.segment_token.as_str(), record.segment_version_major)),
        )
        .chain(
            data.pm_graphics_style_collections
                .iter()
                .map(|record| (record.segment_token(), record.segment_version_major)),
        )
        .collect::<HashMap<_, _>>();
    let mut reference_targets = crate::rse::RecordReferenceTargets::default();
    for (token, version) in referencing_segments {
        reference_targets.add_segment(
            token,
            version,
            stored_ordinals.get(token).into_iter().flatten().copied(),
        );
    }
    let target = |token: &str, index: u32| reference_targets.resolve(token, index);
    let rendering_keys = data
        .pm_app_rendering_styles
        .iter()
        .map(|record| (record.segment_token.as_str(), record.record_ordinal))
        .collect::<HashSet<_>>();
    for record in &data.pm_app_default_styles {
        let key = (record.segment_token.as_str(), record.record_ordinal);
        if !stored
            .type_at(key.0, key.1)
            .is_some_and(|t| crate::pmdc::type_id_eq(t, crate::presentation::DEFAULT_STYLE_TYPE))
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmApp default style does not resolve to its RSe record".into(),
                Some(record.id.clone()),
            ));
        }
        let resolves = matches!(
            target(
                record.segment_token.as_str(),
                record.rendering_style_reference,
            ),
            Some(ordinal) if rendering_keys.contains(&(record.segment_token.as_str(), ordinal))
        );
        if record.rendering_style_reference != 0 && !resolves {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmApp default rendering-style reference does not resolve".into(),
                Some(record.id.clone()),
            ));
        }
    }
    for record in &data.pm_app_rendering_styles {
        let key = (record.segment_token.as_str(), record.record_ordinal);
        if !stored
            .type_at(key.0, key.1)
            .is_some_and(|t| crate::pmdc::type_id_eq(t, crate::presentation::RENDERING_STYLE_TYPE))
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmApp rendering style does not resolve to its RSe record".into(),
                Some(record.id.clone()),
            ));
        }
    }
    for record in &data.pm_graphics_faces {
        let key = (record.segment_token.as_str(), record.record_ordinal);
        if !stored
            .type_at(key.0, key.1)
            .is_some_and(|t| crate::pmdc::type_id_eq(t, crate::presentation::GRAPHICS_FACE_TYPE))
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmGraphics face does not resolve to its RSe record".into(),
                Some(record.id.clone()),
            ));
        }
        for reference in std::iter::once(record.surface.index())
            .chain(std::iter::once(record.parent.index()))
            .chain(
                record
                    .edge_references
                    .references()
                    .iter()
                    .map(|reference| reference.index()),
            )
            .filter(|reference| *reference != 0)
        {
            let resolves =
                target(record.segment_token.as_str(), reference).is_some_and(|ordinal| {
                    stored
                        .type_at(record.segment_token.as_str(), ordinal)
                        .is_some()
                });
            if !resolves {
                findings.push(finding(
                    Check::NativeLinks,
                    format!("Inventor PmGraphics face reference {reference} does not resolve"),
                    Some(record.id.clone()),
                ));
            }
        }
        if record.styles.index() != 0 {
            let collection = target(record.segment_token.as_str(), record.styles.index())
                .and_then(|ordinal| stored.type_at(record.segment_token.as_str(), ordinal));
            if !collection.is_some_and(|t| {
                crate::pmdc::type_id_eq(t, crate::presentation::GRAPHICS_STYLE_COLLECTION_TYPE)
            }) {
                findings.push(finding(
                    Check::NativeLinks,
                    "Inventor PmGraphics face style reference does not resolve to a style collection"
                        .into(),
                    Some(record.id.clone()),
                ));
            }
        }
    }
    for record in &data.pm_graphics_style_collections {
        let key = (record.segment_token(), record.record_ordinal());
        if !stored.type_at(key.0, key.1).is_some_and(|t| {
            crate::pmdc::type_id_eq(t, crate::presentation::GRAPHICS_STYLE_COLLECTION_TYPE)
        }) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmGraphics style collection does not resolve to its RSe record".into(),
                Some(record.id().to_owned()),
            ));
        }
        for reference in record.style_references.references() {
            let resolves = target(record.segment_token(), reference.index())
                .is_some_and(|ordinal| stored.type_at(record.segment_token(), ordinal).is_some());
            if !resolves {
                findings.push(finding(
                    Check::NativeLinks,
                    format!(
                        "Inventor PmGraphics style-collection reference {} does not resolve",
                        reference.index()
                    ),
                    Some(record.id().to_owned()),
                ));
            }
        }
    }
    for record in &data.pm_graphics_primary_color_styles {
        let key = (record.segment_token.as_str(), record.record_ordinal);
        if !stored.type_at(key.0, key.1).is_some_and(|t| {
            crate::pmdc::type_id_eq(t, crate::presentation::GRAPHICS_PRIMARY_COLOR_STYLE_TYPE)
        }) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor PmGraphics primary-color style does not resolve to its RSe record".into(),
                Some(record.id.clone()),
            ));
        }
    }
    for issue in &data.presentation_record_issues {
        findings.push(finding(
            Check::NativeLinks,
            format!("Inventor presentation record: {}", issue.detail),
            Some(issue.id()),
        ));
    }
}

fn validate_active_carrier(data: &NativeData, findings: &mut Vec<Finding>) {
    let carrier = &data.active_carrier;
    if let ActiveCarrierRecord::Selected {
        id,
        segment_token,
        record_ordinal,
        ..
    } = carrier
    {
        let resolves = data.records.iter().any(|record| {
            record.token.as_str() == segment_token
                && record.ordinal == *record_ordinal
                && crate::pmdc::type_id_eq(
                    record.type_id.as_str(),
                    crate::kernel::KERNEL_RECORD_TYPE_ID,
                )
        });
        if !resolves {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor active carrier does not resolve to its typed RSe record".into(),
                Some(id.clone()),
            ));
        }
    }
}

struct NativeData {
    storage_bands: Vec<StorageBandRecord>,
    databases: Vec<DatabaseRecord>,
    database_issues: Vec<DatabaseIssueRecord>,
    registry: Vec<SegmentRegistryRecord>,
    revisions: Vec<RevisionRecord>,
    pairs: Vec<SegmentPairRecord>,
    metadata: Vec<SegmentMetaRecord>,
    meta_sections: Vec<MetaSectionRecord>,
    meta_types: Vec<MetaTypeRecord>,
    metadata_issues: Vec<SegmentMetaIssueRecord>,
    bulk: Vec<SegmentBulkRecord>,
    records: Vec<RseRecordRecord>,
    bulk_issues: Vec<SegmentBulkIssueRecord>,
    unpaired: Vec<UnpairedSegmentRecord>,
    structural_issues: Vec<StructuralIssueRecord>,
    property_sets: Vec<PropertySetRecord>,
    property_sections: Vec<PropertySectionRecord>,
    properties: Vec<PropertyRecord>,
    property_issues: Vec<PropertySetIssueRecord>,
    protein: ProteinRecord,
    protein_assets: Vec<ProteinAssetRecord>,
    protein_rejections: Vec<ProteinRejectionRecord>,
    ufrx: UfrxRecord,
    assembly_occurrences: Vec<AssemblyOccurrenceRecord>,
    assembly_placements: Vec<AssemblyPlacementRecord>,
    design_view_representations: Vec<crate::native::DesignViewRepresentationRecord>,
    design_view_visibility: Vec<crate::native::DesignViewVisibilityOffRecord>,
    assembly_groundings: Vec<crate::native::AssemblyGroundingRecord>,
    component_instances: Vec<crate::native::ComponentInstanceRecord>,
    database_references: Vec<crate::native::DatabaseReferenceRecord>,
    assembly_record_issues: Vec<RecordIssue>,
    pm_app_default_styles: Vec<PmAppDefaultStyleRecord>,
    pm_app_rendering_styles: Vec<PmAppRenderingStyleRecord>,
    pm_graphics_faces: Vec<PmGraphicsFaceRecord>,
    pm_graphics_style_collections: Vec<PmGraphicsStyleCollectionRecord>,
    pm_graphics_primary_color_styles: Vec<PmGraphicsPrimaryColorStyleRecord>,
    face_native_keys: Vec<FaceNativeKey>,
    feature_history_states: Vec<crate::feature::history_states::FeatureHistoryState>,
    presentation_record_issues: Vec<RecordIssue>,
    pm_dc_parameters: Vec<PmDcParameter>,
    pm_dc_expressions: Vec<PmDcExpression>,
    pm_dc_units: Vec<PmDcUnit>,
    pm_dc_parameter_tables: Vec<crate::design::scope::PmDcParameterTable>,
    pm_dc_model_roots: Vec<crate::design::scope::PmDcModelRoot>,
    design_record_issues: Vec<RecordIssue>,
    pm_dc_sketches: Vec<PmDcSketch>,
    pm_dc_sketch_block_definitions: Vec<crate::sketch::block::PmDcBlockDefinition>,
    pm_dc_spatial_sketches: Vec<crate::sketch::spatial::Record>,
    pm_dc_spatial_sketch_arcs: Vec<crate::sketch::spatial::LocatedArc>,
    pm_dc_spatial_sketch_constraints: Vec<crate::sketch::spatial::LocatedConstraint>,
    pm_dc_spatial_sketch_splines: Vec<crate::sketch::spatial::LocatedSpline>,
    pm_dc_spatial_sketch_routes: Vec<crate::sketch::spatial::LocatedRoute>,
    pm_dc_spatial_sketch_ellipse_arcs: Vec<crate::sketch::spatial::LocatedEllipseArc>,
    pm_dc_spatial_sketch_copied_curves: Vec<crate::sketch::spatial::LocatedCopiedCurve>,
    pm_dc_sketch_entities: Vec<PmDcSketchEntity>,
    pm_dc_sketch_constraints: Vec<PmDcSketchConstraint>,
    pm_dc_transforms: Vec<PmDcTransform>,
    pm_dc_directions: Vec<PmDcDirection>,
    sketch_record_issues: Vec<RecordIssue>,
    pm_dc_features: Vec<PmDcFeature>,
    pm_dc_pattern_features: Vec<PmDcPatternFeature>,
    pm_dc_pattern_operands: Vec<crate::feature::pattern::NativeOperand>,
    pm_dc_feature_terminators: Vec<PmDcFeatureTerminator>,
    pm_dc_feature_properties: Vec<PmDcFeatureProperty>,
    pm_dc_sheet_metal_styles: Vec<crate::feature::sheet_metal::style::Style>,
    pm_dc_sheet_metal_flanges: Vec<crate::feature::sheet_metal::flange::Flange>,
    pm_dc_sheet_metal_faces: Vec<crate::feature::sheet_metal::flange::Flange>,
    pm_app_sheet_metal_unfold_rules: Vec<crate::feature::sheet_metal::unfold::Rule>,
    pm_app_sheet_metal_unfold_selections: Vec<crate::feature::sheet_metal::unfold::Selection>,
    pm_dc_feature_dimensions: Vec<crate::feature::revolve::Dimension>,
    pm_dc_feature_labels: Vec<PmDcFeatureLabel>,
    pm_dc_thread_definitions: Vec<crate::feature::thread::Definition>,
    pm_dc_entity_style_links: Vec<PmDcEntityStyleLink>,
    pm_dc_kernel_entity_links: Vec<PmDcKernelEntityLink>,
    pm_dc_work_planes: Vec<PmDcWorkPlane>,
    feature_record_issues: Vec<RecordIssue>,
    active_carrier: ActiveCarrierRecord,
    unknowns: Vec<NativeUnknownRecord>,
}

impl NativeData {
    fn load(
        ctx: &DecodeContext<'_>,
        namespace: &cadmpeg_ir::native::NativeNamespace,
    ) -> Result<Self, cadmpeg_ir::native::NativeConvertError> {
        namespace.arena_as_for_decode::<BodyNativeKey>(ctx, "body_native_keys")?;
        namespace.arena_as_for_decode::<crate::feature::body_selection::WrapperLink>(
            ctx,
            "body_wrapper_links",
        )?;
        namespace.arena_as_for_decode::<crate::feature::composite::MemberLink>(
            ctx,
            "composite_member_links",
        )?;
        Ok(Self {
            storage_bands: namespace.arena_as_for_decode(ctx, "storage_bands")?,
            databases: namespace.arena_as_for_decode(ctx, "databases")?,
            database_issues: namespace.arena_as_for_decode(ctx, "database_issues")?,
            registry: namespace.arena_as_for_decode(ctx, "segment_registry")?,
            revisions: namespace.arena_as_for_decode(ctx, "revisions")?,
            pairs: namespace.arena_as_for_decode(ctx, "segment_pairs")?,
            metadata: namespace.arena_as_for_decode(ctx, "segment_meta")?,
            meta_sections: namespace.arena_as_for_decode(ctx, "meta_sections")?,
            meta_types: namespace.arena_as_for_decode(ctx, "meta_types")?,
            metadata_issues: namespace.arena_as_for_decode(ctx, "segment_meta_issues")?,
            bulk: namespace.arena_as_for_decode(ctx, "segment_bulk")?,
            records: namespace.arena_as_for_decode(ctx, "rse_records")?,
            bulk_issues: namespace.arena_as_for_decode(ctx, "segment_bulk_issues")?,
            unpaired: namespace.arena_as_for_decode(ctx, "unpaired_segments")?,
            structural_issues: namespace.arena_as_for_decode(ctx, "structural_issues")?,
            property_sets: namespace.arena_as_for_decode(ctx, "property_sets")?,
            property_sections: namespace.arena_as_for_decode(ctx, "property_sections")?,
            properties: namespace.arena_as_for_decode(ctx, "properties")?,
            property_issues: namespace.arena_as_for_decode(ctx, "property_set_issues")?,
            protein: ProteinRecord::read(ctx, namespace)?,
            protein_assets: namespace.arena_as_for_decode(ctx, "protein_assets")?,
            protein_rejections: namespace.arena_as_for_decode(ctx, "protein_rejections")?,
            ufrx: UfrxRecord::read(ctx, namespace)?,
            assembly_occurrences: namespace.arena_as_for_decode(ctx, "assembly_occurrences")?,
            assembly_placements: namespace.arena_as_for_decode(ctx, "assembly_placements")?,
            design_view_representations: namespace
                .arena_as_for_decode(ctx, "design_view_representations")?,
            design_view_visibility: namespace.arena_as_for_decode(ctx, "design_view_visibility")?,
            assembly_groundings: namespace.arena_as_for_decode(ctx, "assembly_groundings")?,
            component_instances: namespace.arena_as_for_decode(ctx, "component_instances")?,
            database_references: namespace.arena_as_for_decode(ctx, "database_references")?,
            assembly_record_issues: namespace.arena_as_for_decode(ctx, "assembly_record_issues")?,
            pm_app_default_styles: namespace.arena_as_for_decode(ctx, "pm_app_default_styles")?,
            pm_app_rendering_styles: namespace
                .arena_as_for_decode(ctx, "pm_app_rendering_styles")?,
            pm_graphics_faces: namespace.arena_as_for_decode(ctx, "pm_graphics_faces")?,
            pm_graphics_style_collections: namespace
                .arena_as_for_decode(ctx, "pm_graphics_style_collections")?,
            pm_graphics_primary_color_styles: namespace
                .arena_as_for_decode(ctx, "pm_graphics_primary_color_styles")?,
            face_native_keys: namespace.arena_as_for_decode(ctx, "face_native_keys")?,
            feature_history_states: namespace.arena_as_for_decode(ctx, "feature_history_states")?,
            presentation_record_issues: namespace
                .arena_as_for_decode(ctx, "presentation_record_issues")?,
            pm_dc_parameters: namespace.arena_as_for_decode(ctx, "pm_dc_parameters")?,
            pm_dc_expressions: namespace.arena_as_for_decode(ctx, "pm_dc_expressions")?,
            pm_dc_units: namespace.arena_as_for_decode(ctx, "pm_dc_units")?,
            pm_dc_parameter_tables: namespace.arena_as_for_decode(ctx, "pm_dc_parameter_tables")?,
            pm_dc_model_roots: namespace.arena_as_for_decode(ctx, "pm_dc_model_roots")?,
            design_record_issues: namespace.arena_as_for_decode(ctx, "design_record_issues")?,
            pm_dc_sketches: namespace.arena_as_for_decode(ctx, "pm_dc_sketches")?,
            pm_dc_sketch_block_definitions: namespace
                .arena_as_for_decode(ctx, "pm_dc_sketch_block_definitions")?,
            pm_dc_spatial_sketches: namespace.arena_as_for_decode(ctx, "pm_dc_spatial_sketches")?,
            pm_dc_spatial_sketch_arcs: namespace
                .arena_as_for_decode(ctx, "pm_dc_spatial_sketch_arcs")?,
            pm_dc_spatial_sketch_constraints: namespace
                .arena_as_for_decode(ctx, "pm_dc_spatial_sketch_constraints")?,
            pm_dc_spatial_sketch_splines: namespace
                .arena_as_for_decode(ctx, "pm_dc_spatial_sketch_splines")?,
            pm_dc_spatial_sketch_routes: namespace
                .arena_as_for_decode(ctx, "pm_dc_spatial_sketch_routes")?,
            pm_dc_spatial_sketch_ellipse_arcs: namespace
                .arena_as_for_decode(ctx, "pm_dc_spatial_sketch_ellipse_arcs")?,
            pm_dc_spatial_sketch_copied_curves: namespace
                .arena_as_for_decode(ctx, "pm_dc_spatial_sketch_copied_curves")?,
            pm_dc_sketch_entities: namespace.arena_as_for_decode(ctx, "pm_dc_sketch_entities")?,
            pm_dc_sketch_constraints: namespace
                .arena_as_for_decode(ctx, "pm_dc_sketch_constraints")?,
            pm_dc_transforms: namespace.arena_as_for_decode(ctx, "pm_dc_transforms")?,
            pm_dc_directions: namespace.arena_as_for_decode(ctx, "pm_dc_directions")?,
            sketch_record_issues: namespace.arena_as_for_decode(ctx, "sketch_record_issues")?,
            pm_dc_features: namespace.arena_as_for_decode(ctx, "pm_dc_features")?,
            pm_dc_pattern_features: namespace.arena_as_for_decode(ctx, "pm_dc_pattern_features")?,
            pm_dc_pattern_operands: namespace.arena_as_for_decode(ctx, "pm_dc_pattern_operands")?,
            pm_dc_feature_terminators: namespace
                .arena_as_for_decode(ctx, "pm_dc_feature_terminators")?,
            pm_dc_feature_properties: namespace
                .arena_as_for_decode(ctx, "pm_dc_feature_properties")?,
            pm_dc_sheet_metal_styles: namespace
                .arena_as_for_decode(ctx, "pm_dc_sheet_metal_styles")?,
            pm_dc_sheet_metal_flanges: namespace
                .arena_as_for_decode(ctx, "pm_dc_sheet_metal_flanges")?,
            pm_dc_sheet_metal_faces: namespace
                .arena_as_for_decode(ctx, "pm_dc_sheet_metal_faces")?,
            pm_app_sheet_metal_unfold_rules: namespace
                .arena_as_for_decode(ctx, "pm_app_sheet_metal_unfold_rules")?,
            pm_app_sheet_metal_unfold_selections: namespace
                .arena_as_for_decode(ctx, "pm_app_sheet_metal_unfold_selections")?,
            pm_dc_feature_dimensions: namespace
                .arena_as_for_decode(ctx, "pm_dc_feature_dimensions")?,
            pm_dc_feature_labels: namespace.arena_as_for_decode(ctx, "pm_dc_feature_labels")?,
            pm_dc_thread_definitions: namespace
                .arena_as_for_decode(ctx, "pm_dc_thread_definitions")?,
            pm_dc_entity_style_links: namespace
                .arena_as_for_decode(ctx, "pm_dc_entity_style_links")?,
            pm_dc_kernel_entity_links: namespace
                .arena_as_for_decode(ctx, "pm_dc_kernel_entity_links")?,
            pm_dc_work_planes: namespace.arena_as_for_decode(ctx, "pm_dc_work_planes")?,
            feature_record_issues: namespace.arena_as_for_decode(ctx, "feature_record_issues")?,
            active_carrier: ActiveCarrierRecord::read(namespace)?,
            unknowns: namespace.arena_as_for_decode(ctx, "unknowns")?,
        })
    }
}

fn validate_databases(data: &NativeData, findings: &mut Vec<Finding>) {
    unique(
        findings,
        data.storage_bands.iter().map(|record| record.band),
        "storage band",
    );
    unique(
        findings,
        data.storage_bands
            .iter()
            .map(|record| record.database_directory_id),
        "database directory id",
    );
    let storage = data
        .storage_bands
        .iter()
        .map(|record| record.band)
        .collect::<HashSet<_>>();
    let states = data
        .databases
        .iter()
        .map(|record| record.band)
        .chain(data.database_issues.iter().map(|record| record.band))
        .collect::<Vec<_>>();
    unique(findings, states.iter().copied(), "database state band");
    if storage != states.into_iter().collect() {
        findings.push(finding(
            Check::NativeLinks,
            "Inventor database states do not cover the storage bands exactly".into(),
            None,
        ));
    }
    for issue in &data.database_issues {
        findings.push(finding(
            Check::NativeLinks,
            format!(
                "Inventor database band {} is unavailable: {}",
                issue.band, issue.detail
            ),
            Some(issue.id.clone()),
        ));
    }
}

fn validate_segments(data: &NativeData, findings: &mut Vec<Finding>) {
    unique(
        findings,
        data.registry.iter().map(|record| record.ordinal),
        "registry ordinal",
    );
    unique(
        findings,
        data.registry
            .iter()
            .map(|record| record.segment_id.as_str()),
        "registry segment id",
    );
    unique(
        findings,
        data.revisions.iter().map(|record| record.ordinal),
        "revision ordinal",
    );
    unique(
        findings,
        data.pairs.iter().map(|record| record.token.as_str()),
        "segment token",
    );
    unique(
        findings,
        data.pairs.iter().map(|record| record.metadata_directory_id),
        "metadata directory id",
    );
    unique(
        findings,
        data.pairs.iter().map(|record| record.bulk_directory_id),
        "bulk directory id",
    );
    let registry_ids = data
        .registry
        .iter()
        .map(|record| record.segment_id.as_str())
        .collect::<HashSet<_>>();
    for meta in &data.metadata {
        if !registry_ids.contains(meta.segment_id.as_str()) {
            findings.push(finding(
                Check::NativeLinks,
                format!(
                    "Inventor segment metadata {} has no registry identity",
                    meta.id
                ),
                Some(meta.id.clone()),
            ));
        }
    }
    let pair_tokens = data
        .pairs
        .iter()
        .map(|record| record.token.as_str())
        .collect::<HashSet<_>>();
    validate_segment_states(
        findings,
        &pair_tokens,
        data.metadata.iter().map(|record| record.token.as_str()),
        data.metadata_issues
            .iter()
            .map(|record| record.token.as_str()),
        "metadata",
    );
    validate_segment_states(
        findings,
        &pair_tokens,
        data.bulk.iter().map(|record| record.token.as_str()),
        data.bulk_issues.iter().map(|record| record.token.as_str()),
        "bulk",
    );
    let metadata_by_token = data
        .metadata
        .iter()
        .map(|record| (record.token.as_str(), record))
        .collect::<BTreeMap<_, _>>();
    unique(
        findings,
        data.meta_sections
            .iter()
            .map(|record| (record.token.as_str(), record.number)),
        "metadata section number",
    );
    unique(
        findings,
        data.meta_types
            .iter()
            .map(|record| (record.token.as_str(), record.index)),
        "metadata type index",
    );
    for section in &data.meta_sections {
        if !section.long_references.is_empty()
            && (u8::from(section.number) != 7
                || usize::try_from(section.discriminator).ok()
                    != Some(section.long_references.len())
                || metadata_by_token
                    .get(section.token.as_str())
                    .is_none_or(|meta| crate::rse::meta_version_major(&meta.header_values) != 10))
        {
            findings.push(finding(Check::NativeLinks,
                "Long metadata references require section 7, segment major 10, and the declared entry count".into(),
                Some(section.id.clone())));
        }
    }
    let sections_by_token = data.meta_sections.iter().fold(
        HashMap::<&str, HashSet<u8>>::new(),
        |mut sections, record| {
            sections
                .entry(record.token.as_str())
                .or_default()
                .insert(u8::from(record.number));
            sections
        },
    );
    let types_by_token =
        data.meta_types
            .iter()
            .fold(HashMap::<&str, HashSet<u32>>::new(), |mut types, record| {
                types
                    .entry(record.token.as_str())
                    .or_default()
                    .insert(record.index);
                types
            });
    for (token, meta) in metadata_by_token {
        let expected_sections = (1_u8..=11).collect::<HashSet<_>>();
        if sections_by_token.get(token) != Some(&expected_sections)
            || cadmpeg_core::decode::u64_from_index(
                types_by_token.get(token).map_or(0, HashSet::len),
            ) != meta.type_count
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor metadata tables do not match their segment summary".into(),
                Some(meta.id.clone()),
            ));
        }
    }
    let type_keys = data
        .meta_types
        .iter()
        .map(|record| (record.token.as_str(), record.index, record.type_id.as_str()))
        .collect::<HashSet<_>>();
    let record_counts =
        data.records
            .iter()
            .fold(HashMap::<&str, u64>::new(), |mut counts, record| {
                let count = counts.entry(record.token.as_str()).or_default();
                if let Some(next) = count.checked_add(1) {
                    *count = next;
                } else {
                    findings.push(finding(
                        Check::NativeLinks,
                        "Inventor RSe record count overflows u64".into(),
                        Some(record.id.clone()),
                    ));
                }
                let type_count = types_by_token
                    .get(record.token.as_str())
                    .map_or(0, HashSet::len);
                if crate::records::selector_reading(record.selector(), type_count).index()
                    != record.type_index()
                {
                    findings.push(finding(
                        Check::NativeLinks,
                        "Inventor RSe record type index does not follow its selector".into(),
                        Some(record.id.clone()),
                    ));
                }
                if !type_keys.contains(&(
                    record.token.as_str(),
                    record.type_index(),
                    record.type_id.as_str(),
                )) {
                    findings.push(finding(
                        Check::NativeLinks,
                        "Inventor RSe record type does not resolve in its metadata table".into(),
                        Some(record.id.clone()),
                    ));
                }
                counts
            });
    unique(
        findings,
        data.records
            .iter()
            .map(|record| (record.token.as_str(), record.ordinal)),
        "segment record ordinal",
    );
    for bulk in &data.bulk {
        match &bulk.records {
            crate::native::SegmentBulkFrame::Framed { record_count, .. } => {
                if *record_count != record_counts.get(bulk.token.as_str()).copied().unwrap_or(0) {
                    findings.push(finding(
                        Check::NativeLinks,
                        "Inventor bulk record summary does not match its record arena".into(),
                        Some(bulk.id.clone()),
                    ));
                }
            }
            crate::native::SegmentBulkFrame::Unavailable { detail } => {
                findings.push(finding(
                    Check::NativeLinks,
                    format!("Inventor bulk records are unavailable: {detail}"),
                    Some(bulk.id.clone()),
                ));
            }
        }
    }
    let expanded_lengths = data
        .bulk
        .iter()
        .map(|bulk| (bulk.token.as_str(), bulk.expanded_len))
        .collect::<HashMap<_, _>>();
    for record in &data.records {
        let end = record.payload_offset.checked_add(record.payload_len());
        if end.is_none_or(|end| {
            end > expanded_lengths
                .get(record.token.as_str())
                .copied()
                .unwrap_or(0)
        }) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor RSe record payload range exceeds its bulk stream".into(),
                Some(record.id.clone()),
            ));
        }
    }
    for record in &data.unpaired {
        if pair_tokens.contains(record.token.as_str()) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor segment is both paired and unpaired".into(),
                Some(record.id.clone()),
            ));
        }
    }
}

fn validate_segment_states<'a>(
    findings: &mut Vec<Finding>,
    pairs: &HashSet<&'a str>,
    parsed: impl IntoIterator<Item = &'a str>,
    issues: impl IntoIterator<Item = &'a str>,
    member: &str,
) {
    let states = parsed.into_iter().chain(issues).collect::<Vec<_>>();
    unique(
        findings,
        states.iter().copied(),
        &format!("segment {member} state"),
    );
    if states.into_iter().collect::<HashSet<_>>() != *pairs {
        findings.push(finding(
            Check::NativeLinks,
            format!("Inventor segment {member} states do not cover paired segments exactly"),
            None,
        ));
    }
}

fn validate_properties(data: &NativeData, findings: &mut Vec<Finding>) -> Result<(), CodecError> {
    unique(
        findings,
        data.property_sets.iter().map(|record| record.path.as_str()),
        "property-set path",
    );
    let mut sections_by_set = HashMap::<&str, u64>::new();
    let mut properties_by_section = HashMap::<(&str, u32), u64>::new();
    for section in &data.property_sections {
        let count = sections_by_set.entry(&section.set_path).or_default();
        *count = count.checked_add(1).ok_or_else(|| {
            CodecError::malformed("Inventor property-set section count overflows")
        })?;
    }
    for property in &data.properties {
        let count = properties_by_section
            .entry((&property.set_path, property.section_ordinal))
            .or_default();
        *count = count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("Inventor property count overflows"))?;
    }
    for set in &data.property_sets {
        if sections_by_set.get(set.path.as_str()).copied().unwrap_or(0) != set.section_count {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor property-set section count does not match its section arena".into(),
                Some(set.id.clone()),
            ));
        }
    }
    let set_paths = data
        .property_sets
        .iter()
        .map(|record| record.path.as_str())
        .collect::<HashSet<_>>();
    for section in &data.property_sections {
        if !set_paths.contains(section.set_path.as_str())
            || properties_by_section
                .get(&(section.set_path.as_str(), section.ordinal))
                .copied()
                .unwrap_or(0)
                != section.property_count
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor property section does not match its set or property arena".into(),
                Some(section.id.clone()),
            ));
        }
    }
    Ok(())
}

fn validate_protein(data: &NativeData, findings: &mut Vec<Finding>) {
    unique(
        findings,
        data.protein.entries().iter().map(|record| record.ordinal),
        "Protein entry ordinal",
    );
    let record = &data.protein;
    if let ProteinRecord::Malformed { id, detail, .. } = record {
        findings.push(Finding {
            severity: Severity::Warning,
            ..finding(
                Check::NativeLinks,
                format!("Inventor Protein stream is malformed: {detail}"),
                Some(id.clone()),
            )
        });
    }
}

fn validate_protein_assets(data: &NativeData, findings: &mut Vec<Finding>) {
    unique(
        findings,
        data.protein_assets
            .iter()
            .map(|record| (record.entry_name.as_str(), record.ordinal())),
        "Protein decoded-record position",
    );
    let entry_names = data
        .protein
        .entries()
        .iter()
        .map(|entry| entry.name.as_str())
        .collect::<HashSet<_>>();
    for asset in &data.protein_assets {
        if !entry_names.contains(asset.entry_name.as_str()) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor Protein asset position is inconsistent or does not resolve to a package entry"
                    .into(),
                Some(asset.id.clone()),
            ));
        }
    }
}

fn validate_protein_rejections(data: &NativeData, findings: &mut Vec<Finding>) {
    unique(
        findings,
        data.protein_rejections
            .iter()
            .map(|record| record.id.as_str()),
        "Protein rejection id",
    );
    unique(
        findings,
        data.protein_rejections
            .iter()
            .map(|record| (record.entry_name.as_str(), record.ordinal)),
        "Protein rejected-record position",
    );
    let entry_names = data
        .protein
        .entries()
        .iter()
        .map(|entry| entry.name.as_str())
        .collect::<HashSet<_>>();
    let accepted_positions = data
        .protein_assets
        .iter()
        .map(|record| (record.entry_name.as_str(), record.ordinal()))
        .collect::<HashSet<_>>();
    for rejection in &data.protein_rejections {
        if !entry_names.contains(rejection.entry_name.as_str())
            || accepted_positions.contains(&(rejection.entry_name.as_str(), rejection.ordinal))
        {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor Protein rejection position overlaps an asset or does not resolve to a package entry and detail"
                    .into(),
                Some(rejection.id.clone()),
            ));
        }
    }
}

fn validate_protein_record_coverage(data: &NativeData, findings: &mut Vec<Finding>) {
    let mut positions = BTreeMap::<&str, HashSet<u64>>::new();
    for (entry_name, ordinal) in data
        .protein_assets
        .iter()
        .map(|record| (record.entry_name.as_str(), record.ordinal()))
        .chain(
            data.protein_rejections
                .iter()
                .map(|record| (record.entry_name.as_str(), record.ordinal)),
        )
    {
        positions.entry(entry_name).or_default().insert(ordinal);
    }
    for (entry_name, ordinals) in positions {
        let contiguous = ordinals
            .iter()
            .copied()
            .max()
            .and_then(|maximum| maximum.checked_add(1))
            .and_then(|count| usize::try_from(count).ok())
            == Some(ordinals.len());
        if !contiguous {
            findings.push(finding(
                Check::NativeLinks,
                format!(
                    "Inventor Protein logical-record positions are not contiguous for {entry_name:?}"
                ),
                None,
            ));
        }
    }
}

fn validate_ufrx(ir: &CadIr, data: &NativeData, findings: &mut Vec<Finding>) {
    unique(
        findings,
        data.ufrx
            .external_references()
            .iter()
            .map(ExternalReferenceRecord::ordinal),
        "external reference ordinal",
    );
    unique(
        findings,
        data.ufrx.model_states().iter().map(|record| record.ordinal),
        "UFRxDoc model-state ordinal",
    );
    unique(
        findings,
        data.ufrx
            .external_references()
            .iter()
            .map(|record| record.reference_id),
        "external reference id",
    );
    let record = &data.ufrx;
    if let UfrxRecord::Malformed { id, detail, .. } = record {
        findings.push(Finding {
            severity: Severity::Warning,
            ..finding(
                Check::NativeLinks,
                format!("Inventor UFRxDoc stream is malformed: {detail}"),
                Some(id.clone()),
            )
        });
    }
    let model_state_ordinals = data
        .ufrx
        .model_states()
        .iter()
        .map(|state| state.ordinal)
        .collect::<HashSet<_>>();
    if model_state_ordinals.len() != data.ufrx.model_states().len()
        || !u32::try_from(data.ufrx.model_states().len())
            .is_ok_and(|count| model_state_ordinals == (0..count).collect::<HashSet<_>>())
    {
        findings.push(finding(
            Check::NativeLinks,
            "Inventor UFRxDoc model-state ordinals are not contiguous".into(),
            None,
        ));
    }
    if let UfrxRecord::ParsedPrefix(payload) = record {
        if let Some(representation) = payload.representation.as_ref() {
            let representation_pair_present = representation.design_views.is_some();
            if !representation_pair_present
                && document_kind(ir).is_some_and(|kind| matches!(kind, "assembly" | "part"))
            {
                findings.push(finding(
                    Check::NativeLinks,
                    "Inventor UFRxDoc representation state is inconsistent".into(),
                    Some(payload.id.clone()),
                ));
            }
        }
    }
    unique(
        findings,
        data.ufrx
            .embedded_references()
            .iter()
            .map(|record| record.ordinal),
        "embedded reference ordinal",
    );
    unique(
        findings,
        data.ufrx
            .occurrences()
            .iter()
            .map(|occurrence| occurrence.occurrence_id),
        "UFRxDoc occurrence id",
    );
    let recorded = recorded_occurrences(data);
    let assembly_document = is_assembly_document(ir);
    let joined = match joined_occurrences(ir, data) {
        Ok(joined) => joined,
        Err(error) => {
            findings.push(finding(Check::NativeLinks, error.to_string(), None));
            return;
        }
    };
    let resolve = crate::native::ufrx::occurrence_resolver(data.ufrx.external_references());
    let members = FamilyMembers::of(data.ufrx.external_references());
    for occurrence in data
        .ufrx
        .occurrences()
        .iter()
        .filter(|occurrence| !occurrence.is_document_entry())
    {
        let resolved = resolve(occurrence).is_some_and(|reference| {
            !assembly_document
                || recorded.contains(&occurrence.occurrence_id)
                || members.allow_no_record(reference)
        });
        if !resolved {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor UFRxDoc occurrence does not resolve to its file and assembly records"
                    .into(),
                Some(occurrence.id.clone()),
            ));
        }
    }
    let gap_explained =
        missing_occurrence_count(data.ufrx.external_references(), &joined, &members)
            .is_some_and(|missing| missing <= data.ufrx.unread_occurrence_count());
    for reference in data.ufrx.external_references() {
        let agrees = match joined_to(reference, &joined).missing(reference, &members) {
            Some(missing) => missing == 0 || gap_explained,
            None => false,
        };
        if !agrees {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor external-reference occurrence count does not match its typed records"
                    .into(),
                Some(reference.id().clone()),
            ));
        }
    }
}

/// The `UFRxDoc` occurrences that join one external reference.
#[derive(Debug, Default, Clone, Copy)]
struct JoinedOccurrences {
    listed: u64,
    /// Those of `listed` that have an `AmDc` occurrence. A document that is not an assembly stores
    /// none and counts them all.
    recorded: u64,
}

impl JoinedOccurrences {
    /// The occurrences that `reference` declares and the document does not list, or `None` when
    /// it lists more than are declared.
    fn missing(self, reference: &ExternalReferenceRecord, members: &FamilyMembers) -> Option<u64> {
        declared_occurrences(reference, members)?.checked_sub(self.listed)
    }

    /// The number of `AmDc` occurrences that the declared count of `reference` calls for.
    fn declared_records(
        self,
        reference: &ExternalReferenceRecord,
        members: &FamilyMembers,
    ) -> Result<u64, CodecError> {
        let declared = declared_occurrences(reference, members).unwrap_or_default();
        if members.allow_no_record(reference) {
            let unrecorded = self.listed.checked_sub(self.recorded).ok_or_else(|| {
                CodecError::malformed("Inventor recorded occurrences exceed listed occurrences")
            })?;
            Ok(if declared >= unrecorded {
                declared.abs_diff(unrecorded)
            } else {
                0
            })
        } else {
            Ok(declared)
        }
    }
}

/// The occurrences that `reference` declares: its count without the member references that it
/// is the factory of. `None` when the count is below the number of these references.
fn declared_occurrences(
    reference: &ExternalReferenceRecord,
    members: &FamilyMembers,
) -> Option<u64> {
    u64::from(reference.occurrence_count).checked_sub(members.count(reference))
}

/// The ids of the occurrences that have an `AmDc` occurrence.
fn recorded_occurrences(data: &NativeData) -> HashSet<u32> {
    data.assembly_occurrences
        .iter()
        .map(|occurrence| occurrence.occurrence_id)
        .collect()
}

fn joined_occurrences(
    ir: &CadIr,
    data: &NativeData,
) -> Result<HashMap<u32, JoinedOccurrences>, CodecError> {
    let recorded = recorded_occurrences(data);
    let assembly_document = is_assembly_document(ir);
    let resolve = crate::native::ufrx::occurrence_resolver(data.ufrx.external_references());
    let mut joined = HashMap::<_, JoinedOccurrences>::new();
    for occurrence in data
        .ufrx
        .occurrences()
        .iter()
        .filter(|occurrence| !occurrence.is_document_entry())
    {
        if let Some(reference) = resolve(occurrence) {
            let counts = joined.entry(reference.reference_id).or_default();
            counts.listed = counts.listed.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor listed occurrence count overflows")
            })?;
            if !assembly_document || recorded.contains(&occurrence.occurrence_id) {
                counts.recorded = counts.recorded.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("Inventor recorded occurrence count overflows")
                })?;
            }
        }
    }
    Ok(joined)
}

/// The occurrences that the references declare and no table entry joins. Each unread table
/// entry joins at most one reference, so the unread entries explain them only when they
/// suffice for all references together.
fn missing_occurrence_count(
    references: &[ExternalReferenceRecord],
    joined: &HashMap<u32, JoinedOccurrences>,
    members: &FamilyMembers,
) -> Option<u64> {
    references
        .iter()
        .filter_map(|reference| joined_to(reference, joined).missing(reference, members))
        .try_fold(0_u64, u64::checked_add)
}

/// The most unread table entries that can lack an `AmDc` occurrence and that the declared
/// counts call for: the missing occurrences of the references that allow it.
fn unrecorded_unread_count(
    references: &[ExternalReferenceRecord],
    joined: &HashMap<u32, JoinedOccurrences>,
    members: &FamilyMembers,
    unread: u64,
) -> u64 {
    references
        .iter()
        .filter(|reference| members.allow_no_record(reference))
        .filter_map(|reference| joined_to(reference, joined).missing(reference, members))
        .sum::<u64>()
        .min(unread)
}

fn joined_to(
    reference: &ExternalReferenceRecord,
    joined: &HashMap<u32, JoinedOccurrences>,
) -> JoinedOccurrences {
    let found = joined.get(&reference.reference_id).copied();
    found.unwrap_or_default()
}

fn validate_assembly(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    data: &NativeData,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    unique(
        findings,
        data.assembly_occurrences
            .iter()
            .map(|record| record.occurrence_id),
        "assembly occurrence id",
    );
    unique(
        findings,
        data.assembly_placements
            .iter()
            .map(|record| record.occurrence_id),
        "assembly placement occurrence id",
    );
    unique(
        findings,
        data.component_instances
            .iter()
            .map(|record| record.occurrence_id),
        "component instance occurrence id",
    );
    let occurrence_ids = data
        .assembly_occurrences
        .iter()
        .map(|record| record.occurrence_id)
        .chain(
            data.component_instances
                .iter()
                .map(|record| record.occurrence_id),
        )
        .collect::<HashSet<_>>();
    for placement in &data.assembly_placements {
        if !occurrence_ids.contains(&placement.occurrence_id) {
            findings.push(finding(
                Check::NativeLinks,
                "Inventor assembly placement does not resolve to a finite occurrence".into(),
                Some(placement.id.clone()),
            ));
        }
    }
    if is_assembly_document(ir) && !data.ufrx.external_references().is_empty() {
        let joined = joined_occurrences(ir, data)?;
        let members = FamilyMembers::of(data.ufrx.external_references());
        // An occurrence that names no external reference is declared by none.
        let recorded = recorded_occurrences(data);
        let unreferenced = data
            .ufrx
            .occurrences()
            .iter()
            .filter(|occurrence| {
                occurrence.is_document_entry() && recorded.contains(&occurrence.occurrence_id)
            })
            .count();
        let references = data.ufrx.external_references();
        let declared = references
            .iter()
            .map(|reference| joined_to(reference, &joined).declared_records(reference, &members))
            .chain([Ok(cadmpeg_core::decode::u64_from_index(unreferenced))])
            .try_fold(0_u64, |total, item| {
                total.checked_add(item?).ok_or_else(|| {
                    CodecError::malformed("Inventor declared occurrence count overflows")
                })
            })?;
        let recorded = cadmpeg_core::decode::u64_from_index(data.assembly_occurrences.len());
        let unread = data.ufrx.unread_occurrence_count();
        let explained = recorded
            .checked_add(unrecorded_unread_count(
                references, &joined, &members, unread,
            ))
            .ok_or_else(|| {
                CodecError::malformed("Inventor explained occurrence count overflows")
            })?;
        if explained < declared || recorded > declared {
            findings.push(finding(
                Check::NativeLinks,
                format!(
                    "Inventor external references declare {declared} occurrences, but the typed assembly table contains {}",
                    data.assembly_occurrences.len()
                ),
                None,
            ));
        }
    }
    for issue in &data.assembly_record_issues {
        findings.push(finding(
            Check::NativeLinks,
            format!(
                "Inventor assembly record {}:{} is unavailable: {}",
                issue.segment_token, issue.record_ordinal, issue.detail
            ),
            Some(issue.id()),
        ));
    }
    let active_design_view = data.ufrx.active_design_view();
    let record_ordinals = crate::rse::RecordReferenceTargets::from_records(
        data.records
            .iter()
            .map(|record| (record.token.as_str(), record.ordinal)),
        &segment_majors(data),
    );
    let mut projected =
        if data.ufrx.occurrences().is_empty() && !data.component_instances.is_empty() {
            crate::assembly::project_component_instances(
                ctx,
                &data.component_instances,
                &data.database_references,
                &data.assembly_placements,
                &data.assembly_groundings,
            )?
        } else {
            crate::assembly::project_occurrences(
                ctx,
                data.ufrx.occurrences(),
                data.ufrx.external_references(),
                &data.assembly_occurrences,
                &data.assembly_placements,
                crate::assembly::OccurrenceStates {
                    active_design_view,
                    representations: &data.design_view_representations,
                    visibility_off: &data.design_view_visibility,
                    groundings: &data.assembly_groundings,
                    record_ordinals: Some(&record_ordinals),
                    // Decides only the cause of an occurrence that is left out.
                    every_record_read: false,
                    unread_entries: data.ufrx.unread_occurrence_count(),
                },
            )?
        };
    projected
        .occurrences
        .sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    if ir.model.occurrences != projected.occurrences {
        findings.push(finding(
            Check::NativeLinks,
            "Inventor neutral occurrences do not match the typed assembly records".into(),
            None,
        ));
    }
    if !ir.scope().design || !is_assembly_document(ir) {
        return Ok(());
    }
    findings.extend(assembly_scope_findings(ir, &projected.grounded));
    Ok(())
}

fn segment_majors(data: &NativeData) -> HashMap<&str, u8> {
    let unique_segments = cadmpeg_core::decode::unique_keys(
        data.registry.iter().map(|entry| entry.segment_id.as_str()),
    );
    data.metadata
        .iter()
        .filter(|meta| unique_segments.contains(meta.segment_id.as_str()))
        .map(|meta| {
            (
                meta.token.as_str(),
                crate::rse::meta_version_major(&meta.header_values),
            )
        })
        .collect()
}

pub(crate) fn assembly_scope_findings(
    ir: &CadIr,
    grounded: &std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
) -> Vec<Finding> {
    let authored = !ir.design.parameters.is_empty()
        || ir.design.scopes.iter().any(|scope| !scope.roots.is_empty());
    let matches = match (
        crate::design_v11::assembly::scope_for(ir, grounded, authored),
        ir.design.scopes.as_slice(),
    ) {
        (Ok(None), []) => true,
        (Ok(Some(expected)), [scope]) => {
            scope.definition == expected.definition
                && scope.occurrences == expected.occurrences
                && scope.unproduced == expected.unproduced
        }
        _ => false,
    };
    if matches {
        return Vec::new();
    }
    vec![finding(
        Check::NativeLinks,
        "Inventor assembly design scope does not match the typed assembly records".into(),
        None,
    )]
}

fn is_assembly_document(ir: &CadIr) -> bool {
    document_kind(ir) == Some("assembly")
}

fn document_kind(ir: &CadIr) -> Option<&str> {
    ir.source
        .as_ref()
        .and_then(|source| source.attributes.get("document_kind"))
        .map(String::as_str)
}

fn named_sketch(values: &[u32]) -> PmDcReference {
    PmDcReference::from_packed(values.get(1).copied().unwrap_or(0))
}

fn validate_spatial_curve_members<T>(
    findings: &mut Vec<Finding>,
    stored: &StoredTypes<'_>,
    records: &[crate::record_identity::Located<T>],
    kind: &str,
) where
    T: crate::sketch::spatial::SpatialCurveMember + crate::record_identity::RecordPayload,
{
    let spatial_type = crate::pmdc::type_id_string(crate::sketch::spatial::TYPE);
    check_records(
        findings,
        stored,
        &format!("spatial-sketch {kind}"),
        records,
        |member, references| {
            references.extend([member.header().next, member.header().context]);
            references.extend(member.points().references());
        },
        |record| {
            matches!(record.save_version_major(), 15..=31)
                && record.points().marker() == 2
                && stored.target(
                    record.identity.segment_token.as_str(),
                    named_sketch(record.values()),
                ) == Some(spatial_type.as_str())
        },
    );
}

const NATIVE_RECORDS: RuleName = cadmpeg_ir::rule_name!("inventor/validate.native-records");
const NATIVE_ARENAS: RuleName = cadmpeg_ir::rule_name!("inventor/validate.native-arenas");
const NATIVE_IDENTITY: RuleName = cadmpeg_ir::rule_name!("inventor/validate.native-identity");
const NATIVE_LINKS: RuleName = cadmpeg_ir::rule_name!("inventor/validate.native-links");

fn unique<T: Eq + std::hash::Hash>(
    findings: &mut Vec<Finding>,
    values: impl IntoIterator<Item = T>,
    field: &str,
) {
    let mut seen = HashSet::new();
    for value in values {
        if !seen.insert(value) {
            findings.push(finding_with_rule(
                NATIVE_IDENTITY,
                Check::NativeLinks,
                format!("Inventor native data repeats a {field}"),
                None,
            ));
        }
    }
}

fn finding_with_rule(
    rule: RuleName,
    check: Check,
    message: String,
    entity: Option<String>,
) -> Finding {
    Finding {
        entity,
        ..Finding::new(check, rule, Severity::Error, message)
    }
}

fn finding(check: Check, message: String, entity: Option<String>) -> Finding {
    finding_with_rule(NATIVE_RECORDS, check, message, entity)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_native_defects_emit_distinct_rule_names() {
        let mut identity_findings = Vec::new();
        unique(
            &mut identity_findings,
            ["dup-id", "dup-id"],
            "Protein asset id",
        );
        let record_finding = finding(
            Check::NativeLinks,
            "missing segment_registry".into(),
            Some("inventor:rse:structural-issue#segment_registry".into()),
        );
        let arena_finding = finding_with_rule(
            NATIVE_ARENAS,
            Check::NativeLinks,
            "missing arenas".into(),
            None,
        );
        assert_eq!(identity_findings.len(), 1);
        let identity_rule = identity_findings[0].rule.as_str();
        let arena_rule = arena_finding.rule.as_str();
        let record_rule = record_finding.rule.as_str();
        assert_ne!(identity_rule, arena_rule);
        assert_ne!(identity_rule, record_rule);
        assert_ne!(arena_rule, record_rule);
    }
}

pub(crate) fn sketch_constraint_references(
    constraint: &crate::sketch::PmDcSketchConstraintPayload,
) -> Vec<PmDcReference> {
    let header = &constraint.header;
    let mut references = vec![header.content.next, header.content.context, header.group];
    references.extend(header.parameter);
    for (key, _) in header.scalar_map.entries() {
        references.push(*key);
    }
    let hint_codes = matches!(
        constraint.kind,
        PmDcSketchConstraintKind::Coincident { .. }
            | PmDcSketchConstraintKind::Tangent { .. }
            | PmDcSketchConstraintKind::Perpendicular { .. }
    );
    for (key, value) in header.reference_map.entries() {
        references.push(*key);
        if !hint_codes {
            references.push(*value);
        }
    }
    match constraint.kind {
        PmDcSketchConstraintKind::Coincident { first, second }
        | PmDcSketchConstraintKind::Parallel { first, second, .. }
        | PmDcSketchConstraintKind::Perpendicular { first, second, .. }
        | PmDcSketchConstraintKind::Tangent { first, second, .. } => {
            references.extend([first, second]);
        }
        PmDcSketchConstraintKind::Horizontal { entity, .. }
        | PmDcSketchConstraintKind::Vertical { entity, .. } => {
            references.push(entity);
        }
        PmDcSketchConstraintKind::HorizontalDistance {
            first,
            second,
            parameter,
            ..
        }
        | PmDcSketchConstraintKind::VerticalDistance {
            first,
            second,
            parameter,
            ..
        } => references.extend([first, second, parameter]),
        PmDcSketchConstraintKind::Radius { entity, .. }
        | PmDcSketchConstraintKind::CircleParameter { entity, .. } => {
            references.push(entity);
        }
        PmDcSketchConstraintKind::Diameter {
            reference, entity, ..
        } => references.extend([reference, entity]),
        PmDcSketchConstraintKind::CircleCenter { entity, center } => {
            references.extend([entity, center]);
        }
        PmDcSketchConstraintKind::EqualRadius { first, second }
        | PmDcSketchConstraintKind::EqualLength { first, second }
        | PmDcSketchConstraintKind::Distance { first, second, .. }
        | PmDcSketchConstraintKind::Angle { first, second, .. }
        | PmDcSketchConstraintKind::HorizontalAlignment { first, second }
        | PmDcSketchConstraintKind::VerticalAlignment { first, second }
        | PmDcSketchConstraintKind::Collinear { first, second, .. } => {
            references.extend([first, second]);
        }
        PmDcSketchConstraintKind::SplinePoint { spline, point } => {
            references.extend([spline, point]);
        }
        PmDcSketchConstraintKind::Midpoint { entity, point, .. } => {
            references.extend([entity, point]);
        }
        PmDcSketchConstraintKind::Fix { entity } => references.push(entity),
        PmDcSketchConstraintKind::Symmetric {
            first,
            second,
            axis,
        } => references.extend([first, second, axis]),
        PmDcSketchConstraintKind::EqualDistance { first, second } => {
            references.extend(first.iter().chain(&second));
        }
        PmDcSketchConstraintKind::BlockGroup { ref members } => {
            references.extend(members.references());
        }
        PmDcSketchConstraintKind::PolygonControl {
            reference, vertex, ..
        } => references.extend([reference, vertex[0], vertex[1]]),
        PmDcSketchConstraintKind::PolygonRelation {
            first,
            second,
            reference,
            polygon,
            ..
        } => references.extend([first, second, reference, polygon[0], polygon[1]]),
    }
    references
}

pub(crate) fn fillet_option_is_admitted<'a>(
    kind: &PmDcFeaturePropertyKind,
    type_at: impl Fn(u32) -> Option<&'a str>,
) -> bool {
    let PmDcFeaturePropertyKind::FilletEdgeSet {
        option: Some(option),
        ..
    } = kind
    else {
        return true;
    };
    option
        .record_ordinal()
        .and_then(type_at)
        .is_none_or(|type_id| type_id == crate::pmdc::type_id_string(crate::feature::BOOLEAN_TYPE))
}

fn fillet_continuity_type_error<'a>(
    kind: &PmDcFeaturePropertyKind,
    type_at: impl Fn(u32) -> Option<&'a str>,
) -> Option<&'static str> {
    let PmDcFeaturePropertyKind::FilletEdgeSet { continuity, .. } = kind else {
        return None;
    };
    let boolean_type = crate::pmdc::type_id_string(crate::feature::BOOLEAN_TYPE);
    continuity
        .record_ordinal()
        .and_then(type_at)
        .is_some_and(|type_id| type_id != boolean_type)
        .then_some("Inventor PmDc fillet continuity is not a Boolean record")
}

#[cfg(test)]
impl NativeData {
    pub(crate) fn empty() -> Self {
        Self {
            storage_bands: Vec::new(),
            databases: Vec::new(),
            database_issues: Vec::new(),
            registry: Vec::new(),
            revisions: Vec::new(),
            pairs: Vec::new(),
            metadata: Vec::new(),
            meta_sections: Vec::new(),
            meta_types: Vec::new(),
            metadata_issues: Vec::new(),
            bulk: Vec::new(),
            records: Vec::new(),
            bulk_issues: Vec::new(),
            unpaired: Vec::new(),
            structural_issues: Vec::new(),
            property_sets: Vec::new(),
            property_sections: Vec::new(),
            pm_dc_spatial_sketches: Vec::new(),
            pm_dc_spatial_sketch_arcs: Vec::new(),
            pm_dc_spatial_sketch_constraints: Vec::new(),
            pm_dc_spatial_sketch_splines: Vec::new(),
            pm_dc_spatial_sketch_routes: Vec::new(),
            pm_dc_spatial_sketch_ellipse_arcs: Vec::new(),
            pm_dc_spatial_sketch_copied_curves: Vec::new(),
            properties: Vec::new(),
            property_issues: Vec::new(),
            protein: ProteinRecord::Absent { id: String::new() },
            protein_assets: Vec::new(),
            protein_rejections: Vec::new(),
            ufrx: UfrxRecord::Absent { id: String::new() },
            assembly_occurrences: Vec::new(),
            assembly_placements: Vec::new(),
            design_view_representations: Vec::new(),
            design_view_visibility: Vec::new(),
            assembly_groundings: Vec::new(),
            component_instances: Vec::new(),
            database_references: Vec::new(),
            assembly_record_issues: Vec::new(),
            pm_app_default_styles: Vec::new(),
            pm_app_rendering_styles: Vec::new(),
            pm_graphics_faces: Vec::new(),
            pm_graphics_style_collections: Vec::new(),
            pm_graphics_primary_color_styles: Vec::new(),
            face_native_keys: Vec::new(),
            feature_history_states: Vec::new(),
            presentation_record_issues: Vec::new(),
            pm_dc_parameters: Vec::new(),
            pm_dc_expressions: Vec::new(),
            pm_dc_units: Vec::new(),
            pm_dc_parameter_tables: Vec::new(),
            pm_dc_model_roots: Vec::new(),
            design_record_issues: Vec::new(),
            pm_dc_sketches: Vec::new(),
            pm_dc_sketch_block_definitions: Vec::new(),
            pm_dc_sketch_entities: Vec::new(),
            pm_dc_sketch_constraints: Vec::new(),
            pm_dc_transforms: Vec::new(),
            pm_dc_directions: Vec::new(),
            sketch_record_issues: Vec::new(),
            pm_dc_features: Vec::new(),
            pm_dc_pattern_features: Vec::new(),
            pm_dc_pattern_operands: Vec::new(),
            pm_dc_feature_terminators: Vec::new(),
            pm_dc_feature_properties: Vec::new(),
            pm_dc_sheet_metal_styles: Vec::new(),
            pm_dc_sheet_metal_flanges: Vec::new(),
            pm_dc_sheet_metal_faces: Vec::new(),
            pm_app_sheet_metal_unfold_rules: Vec::new(),
            pm_app_sheet_metal_unfold_selections: Vec::new(),
            pm_dc_feature_dimensions: Vec::new(),
            pm_dc_feature_labels: Vec::new(),
            pm_dc_thread_definitions: Vec::new(),
            pm_dc_entity_style_links: Vec::new(),
            pm_dc_kernel_entity_links: Vec::new(),
            pm_dc_work_planes: Vec::new(),
            feature_record_issues: Vec::new(),
            active_carrier: ActiveCarrierRecord::NotApplicable { id: String::new() },
            unknowns: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests;
