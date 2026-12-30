// SPDX-License-Identifier: Apache-2.0
//! Detailed QIF 3.0 XML extraction into [`crate::model::QifExchangeDocument`].

use std::collections::BTreeMap;

use roxmltree::Node;

use crate::model::{
    clean_finite, QifActionMethod, QifActualComponent, QifAssemblyPath, QifCalibrationRecord,
    QifCharacteristicDefinition, QifCharacteristicItem, QifCharacteristicMeasurement,
    QifCharacteristicNominal, QifComponentMeta, QifDatumDefinition, QifDatumReferenceFrame,
    QifDatumTarget, QifDeviceEvidence, QifDocumentContext, QifDrfDatumRef, QifExchangeDocument,
    QifExclusionById, QifExclusionByIndex, QifExternalDocRef, QifExternalEntityRef,
    QifExternalItemRef, QifFeatureDefinition, QifFeatureItem, QifFeatureNominal, QifFixture,
    QifMeasuredFeature, QifMeasurementDevice, QifMeasurementRef, QifMeasurementResults,
    QifNamedResource, QifNumericReading, QifOtherUnit, QifPlan, QifPlanActionKind, QifPlanElement,
    QifPlanRef, QifProductNodeMeta, QifReadingSet, QifRuleGroup, QifSignatureRecord,
    QifStandardRef, QifStatisticalStudy, QifSubgroup, QifVerificationState,
};
use crate::validate::{sha256_hex, XMLDSIG_NAMESPACE};

/// Extracts the typed QIF 3.0 exchange model from a parsed XML root element.
pub(crate) fn parse_exchange_document(root: Node<'_, '_>, raw_bytes: &[u8]) -> QifExchangeDocument {
    let mut doc = QifExchangeDocument::default();
    let digest = sha256_hex(raw_bytes);
    doc.context.original_bytes_sha256 = Some(digest.clone());
    doc.context.current_bytes_sha256 = Some(digest);
    doc.context.version_qif = attr_trimmed(root, "versionQIF");
    doc.context.namespace = root.tag_name().namespace().map(str::to_owned);
    doc.context.id_max = parse_u64_attr(root, "idMax");
    doc.context.revision = attr_trimmed(root, "revision");

    for attr in root.attributes() {
        if attr.name() == "schemaLocation" || attr.name() == "noNamespaceSchemaLocation" {
            for tok in attr.value().split_ascii_whitespace() {
                doc.context.schema_locations.push(tok.to_owned());
            }
        }
    }

    for section in root.children().filter(Node::is_element) {
        match section.tag_name().name() {
            "QPId" => doc.context.qpid = child_trimmed_self(section),
            "ReportNumber" => doc.context.report_number = child_trimmed_self(section),
            "Version" => parse_version(section, &mut doc.context),
            "Header" => parse_header(section, &mut doc.context),
            "StandardsDefinitions" => parse_standards(section, &mut doc.context),
            "FileUnits" => parse_file_units(section, &mut doc.context),
            "ExternalQIFDocumentReferences" | "ExternalFileReferences" => {
                parse_external_docs(section, &mut doc.context);
            }
            "Signature" => {
                let sig = parse_signature(section);
                doc.context.verification_state = sig.verification_state;
                doc.context.signature = Some(sig);
            }
            "Product" => parse_product_meta(section, &mut doc),
            "DatumDefinitions" => parse_datum_definitions(section, &mut doc),
            "DatumTargets" => parse_datum_targets(section, &mut doc),
            "DatumReferenceFrames" => parse_datum_reference_frames(section, &mut doc),
            "Features" => parse_features(section, &mut doc),
            "Characteristics" => parse_characteristics(section, &mut doc),
            "MeasurementResources" => parse_resources(section, &mut doc),
            "Rules" => parse_rules(section, &mut doc),
            "Plan" => parse_plan_section(section, &mut doc),
            "Results" => parse_results_section(section, &mut doc),
            "Statistics" => parse_statistics_section(section, &mut doc),
            _ => {}
        }
    }

    doc
}

fn parse_version(node: Node<'_, '_>, ctx: &mut QifDocumentContext) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "TimeCreated" => ctx.time_created = child_trimmed_self(child),
            "Revision" | "VersionNumber" if ctx.revision.is_none() => {
                ctx.revision = child_trimmed_self(child);
            }
            _ => {}
        }
    }
}

fn parse_header(node: Node<'_, '_>, ctx: &mut QifDocumentContext) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Name" => ctx.header_name = child_trimmed_self(child),
            "Description" => ctx.header_description = child_trimmed_self(child),
            "ModelNumber" | "PartNumber" => ctx.header_model_number = child_trimmed_self(child),
            "Scope" => ctx.header_scope = child_trimmed_self(child),
            "TimeStamp" | "TimeCreated" => ctx.header_timestamp = child_trimmed_self(child),
            "ReportNumber" => {
                if ctx.report_number.is_none() {
                    ctx.report_number = child_trimmed_self(child);
                }
            }
            "Revision" => {
                if ctx.revision.is_none() {
                    ctx.revision = child_trimmed_self(child);
                }
            }
            "Application" => {
                ctx.application_name = child_text(child, "Name");
                ctx.application_org = child_text(child, "Organization");
            }
            "Author" => {
                ctx.author_name = child_text(child, "Name");
                ctx.author_org = child_text(child, "Organization");
            }
            _ => {}
        }
    }
}

fn parse_standards(node: Node<'_, '_>, ctx: &mut QifDocumentContext) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() != "Standard" {
            continue;
        }
        let id = parse_u64_attr(child, "id").unwrap_or(0);
        let organization = child
            .children()
            .filter(Node::is_element)
            .find(|n| n.tag_name().name() == "Organization")
            .and_then(|org| {
                org.children()
                    .filter(Node::is_element)
                    .find_map(child_trimmed_self)
                    .or_else(|| child_trimmed_self(org))
            });
        let designator = child_text(child, "Designator");
        ctx.standards.push(QifStandardRef {
            id,
            organization,
            designator,
        });
    }
}

fn parse_file_units(node: Node<'_, '_>, ctx: &mut QifDocumentContext) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "PrimaryUnits" => {
                for unit in child.children().filter(Node::is_element) {
                    match unit.tag_name().name() {
                        "LinearUnit" => {
                            ctx.linear_si_unit_name = child_text(unit, "SIUnitName");
                            ctx.linear_unit_name = child_text(unit, "UnitName");
                            ctx.linear_conversion_factor = parse_unit_factor(unit);
                        }
                        "AngularUnit" => {
                            ctx.angular_unit_name = child_text(unit, "UnitName");
                            ctx.angular_conversion_factor = parse_unit_factor(unit);
                        }
                        _ => {}
                    }
                }
            }
            "OtherUnits" => {
                for unit in child.children().filter(Node::is_element) {
                    let id = parse_u64_attr(unit, "id").unwrap_or(0);
                    ctx.other_units.push(QifOtherUnit {
                        id,
                        kind: unit.tag_name().name().to_owned(),
                        unit_name: child_text(unit, "UnitName"),
                        si_unit_name: child_text(unit, "SIUnitName"),
                        conversion_factor: parse_unit_factor(unit),
                    });
                }
            }
            _ => {}
        }
    }
}

fn parse_unit_factor(node: Node<'_, '_>) -> Option<f64> {
    node.children()
        .filter(Node::is_element)
        .find(|c| c.tag_name().name() == "UnitConversion")
        .and_then(|conv| child_text(conv, "Factor"))
        .and_then(|s| parse_clean_f64(&s))
}

fn parse_external_docs(node: Node<'_, '_>, ctx: &mut QifDocumentContext) {
    for child in node.children().filter(Node::is_element) {
        let id = parse_u64_attr(child, "id").unwrap_or(0);
        ctx.external_documents.push(QifExternalDocRef {
            id,
            qpid: child_text(child, "QPId"),
            uri: child_text(child, "URI"),
            file_name: child_text(child, "FileName"),
            version: child_text(child, "Version"),
            description: child_text(child, "Description"),
            resolved_offline: false,
        });
    }
}

fn parse_signature(node: Node<'_, '_>) -> QifSignatureRecord {
    let mut sig = QifSignatureRecord {
        present: true,
        namespace: node
            .tag_name()
            .namespace()
            .map(str::to_owned)
            .or_else(|| Some(XMLDSIG_NAMESPACE.to_owned())),
        signature_id: attr_trimmed(node, "Id").or_else(|| attr_trimmed(node, "id")),
        reference_uris: Vec::new(),
        digest_method: None,
        signature_method: None,
        verification_state: QifVerificationState::StructurallySignedNotVerified,
    };
    for desc in node.descendants().filter(Node::is_element) {
        match desc.tag_name().name() {
            "Reference" => {
                if let Some(uri) = attr_trimmed(desc, "URI") {
                    sig.reference_uris.push(uri);
                }
            }
            "DigestMethod" => {
                sig.digest_method = attr_trimmed(desc, "Algorithm");
            }
            "SignatureMethod" => {
                sig.signature_method = attr_trimmed(desc, "Algorithm");
            }
            _ => {}
        }
    }
    sig
}

fn parse_product_meta(node: Node<'_, '_>, doc: &mut QifExchangeDocument) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "PartSet" => {
                for p in child.children().filter(Node::is_element) {
                    if p.tag_name().name() != "Part" {
                        continue;
                    }
                    let Some(id) = parse_u64_attr(p, "id") else {
                        continue;
                    };
                    let mut body_ids = Vec::new();
                    let mut external_ref = None;
                    for field in p.children().filter(Node::is_element) {
                        match field.tag_name().name() {
                            "DefinitionInternal" => {
                                if let Some(bids) = child_node(field, "BodyIds") {
                                    body_ids = collect_ids(bids);
                                }
                            }
                            "DefinitionExternal" => {
                                external_ref = child_node(field, "ExternalFileReference")
                                    .and_then(|e| {
                                        child_text(e, "URI").or_else(|| child_text(e, "FileName"))
                                    })
                                    .or_else(|| Some("external".to_owned()));
                            }
                            _ => {}
                        }
                    }
                    doc.product_meta.nodes.push(QifProductNodeMeta {
                        id,
                        is_assembly: false,
                        name: child_text(p, "Name"),
                        qpid: child_text(p, "QPId"),
                        model_number: child_text(p, "ModelNumber"),
                        revision: child_text(p, "Version")
                            .or_else(|| child_text(p, "Revision"))
                            .or_else(|| attr_trimmed(p, "revision")),
                        description: child_text(p, "Description"),
                        body_ids,
                        component_ids: Vec::new(),
                        external_ref,
                    });
                }
            }
            "AssemblySet" => {
                for a in child.children().filter(Node::is_element) {
                    if a.tag_name().name() != "Assembly" {
                        continue;
                    }
                    let Some(id) = parse_u64_attr(a, "id") else {
                        continue;
                    };
                    let mut body_ids = Vec::new();
                    let mut component_ids = Vec::new();
                    let mut external_ref = None;
                    for field in a.children().filter(Node::is_element) {
                        match field.tag_name().name() {
                            "DefinitionInternal" => {
                                if let Some(cids) = child_node(field, "ComponentIds") {
                                    component_ids = collect_ids(cids);
                                }
                                if let Some(bids) = child_node(field, "BodyIds") {
                                    body_ids = collect_ids(bids);
                                }
                            }
                            "DefinitionExternal" => {
                                external_ref = child_node(field, "ExternalFileReference")
                                    .and_then(|e| {
                                        child_text(e, "URI").or_else(|| child_text(e, "FileName"))
                                    })
                                    .or_else(|| Some("external".to_owned()));
                            }
                            _ => {}
                        }
                    }
                    doc.product_meta.nodes.push(QifProductNodeMeta {
                        id,
                        is_assembly: true,
                        name: child_text(a, "Name"),
                        qpid: child_text(a, "QPId"),
                        model_number: child_text(a, "ModelNumber"),
                        revision: child_text(a, "Version")
                            .or_else(|| child_text(a, "Revision"))
                            .or_else(|| attr_trimmed(a, "revision")),
                        description: child_text(a, "Description"),
                        body_ids,
                        component_ids,
                        external_ref,
                    });
                }
            }
            "ComponentSet" => {
                for c in child.children().filter(Node::is_element) {
                    if c.tag_name().name() != "Component" {
                        continue;
                    }
                    let Some(id) = parse_u64_attr(c, "id") else {
                        continue;
                    };
                    doc.product_meta.components.push(QifComponentMeta {
                        id,
                        name: child_text(c, "Name"),
                        qpid: child_text(c, "QPId"),
                        target_part_id: child_node(c, "Part").and_then(parse_id_ref),
                        target_assembly_id: child_node(c, "Assembly").and_then(parse_id_ref),
                        transform_id: child_node(c, "Transform").and_then(parse_id_ref),
                        hidden: child_text(c, "Hidden").and_then(|t| parse_bool(&t)),
                    });
                }
            }
            "ComponentPathSet" | "AssemblyPathSet" | "AsmPaths" => {
                for p in child.children().filter(Node::is_element) {
                    let Some(id) = parse_u64_attr(p, "id") else {
                        continue;
                    };
                    let component_ids = child_node(p, "ComponentIds")
                        .map(collect_ids)
                        .unwrap_or_default();
                    let component_qpids = child_node(p, "ComponentQPIds")
                        .map(|n| {
                            n.children()
                                .filter(Node::is_element)
                                .filter_map(child_trimmed_self)
                                .collect()
                        })
                        .unwrap_or_default();
                    doc.product_meta.assembly_paths.push(QifAssemblyPath {
                        id,
                        qpid: child_text(p, "QPId"),
                        name: child_text(p, "Name"),
                        component_ids,
                        component_qpids,
                    });
                }
            }
            _ => {}
        }
    }
}

fn parse_datum_definitions(node: Node<'_, '_>, doc: &mut QifExchangeDocument) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() != "DatumDefinition" {
            continue;
        }
        let id = parse_u64_attr(child, "id").unwrap_or(0);
        doc.datums.definitions.push(QifDatumDefinition {
            id,
            qpid: child_text(child, "QPId"),
            label: child_text(child, "DatumLabel"),
            feature_nominal_ids: child_node(child, "FeatureNominalIds")
                .map(collect_ids)
                .unwrap_or_default(),
            target_ids: child_node(child, "DatumTargetIds")
                .map(collect_ids)
                .unwrap_or_default(),
        });
    }
}

fn parse_datum_targets(node: Node<'_, '_>, doc: &mut QifExchangeDocument) {
    for child in node.children().filter(Node::is_element) {
        let id = parse_u64_attr(child, "id").unwrap_or(0);
        doc.datums.targets.push(QifDatumTarget {
            id,
            qpid: child_text(child, "QPId"),
            label: child_text(child, "DatumTargetLabel").or_else(|| child_text(child, "Name")),
            datum_id: child_node(child, "DatumDefinitionId")
                .or_else(|| child_node(child, "Datum"))
                .and_then(parse_id_ref),
            form: Some(child.tag_name().name().to_owned()),
            feature_nominal_id: child_node(child, "FeatureNominalId").and_then(parse_id_ref),
        });
    }
}

fn parse_datum_reference_frames(node: Node<'_, '_>, doc: &mut QifExchangeDocument) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() != "DatumReferenceFrame" {
            continue;
        }
        let id = parse_u64_attr(child, "id").unwrap_or(0);
        let mut datums = Vec::new();
        if let Some(dlist) = child_node(child, "Datums") {
            for (idx, dnode) in dlist.children().filter(Node::is_element).enumerate() {
                let precedence = child_text(dnode, "Precedence")
                    .and_then(|s| s.parse::<u32>().ok())
                    .or_else(|| {
                        child_node(dnode, "Precedence")
                            .and_then(|p| child_text(p, "PrecedenceEnum"))
                            .and_then(|e| match e.as_str() {
                                "PRIMARY" => Some(1),
                                "SECONDARY" => Some(2),
                                "TERTIARY" => Some(3),
                                _ => None,
                            })
                    })
                    .or_else(|| u32::try_from(idx).ok().and_then(|v| v.checked_add(1)));
                let Some(precedence) = precedence else {
                    continue;
                };
                let datum_id = child_node(dnode, "SimpleDatum")
                    .and_then(|sd| child_node(sd, "DatumDefinitionId").and_then(parse_id_ref))
                    .or_else(|| child_node(dnode, "DatumDefinitionId").and_then(parse_id_ref))
                    .or_else(|| child_node(dnode, "Datum").and_then(parse_id_ref))
                    .unwrap_or(0);
                let material_condition = child_node(dnode, "SimpleDatum")
                    .and_then(|sd| child_text(sd, "MaterialModifier"))
                    .or_else(|| child_text(dnode, "MaterialModifier"));
                let modifiers = dnode
                    .children()
                    .filter(|n| n.is_element() && n.tag_name().name() == "Modifier")
                    .filter_map(child_trimmed_self)
                    .collect();
                datums.push(QifDrfDatumRef {
                    precedence,
                    datum_id,
                    material_condition,
                    modifiers,
                });
            }
            datums.sort_by_key(|d| d.precedence);
        }
        doc.datums.reference_frames.push(QifDatumReferenceFrame {
            id,
            qpid: child_text(child, "QPId"),
            name: child_text(child, "Name"),
            datums,
        });
    }
}

fn parse_features(node: Node<'_, '_>, doc: &mut QifExchangeDocument) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "FeatureDefinitions" => {
                for item in child.children().filter(Node::is_element) {
                    let id = parse_u64_attr(item, "id").unwrap_or(0);
                    let (unit_id, unit_name) = parse_unit_ref(item);
                    doc.features.definitions.push(QifFeatureDefinition {
                        id,
                        qpid: child_text(item, "QPId"),
                        kind: item.tag_name().name().to_owned(),
                        size: child_text(item, "Diameter")
                            .or_else(|| child_text(item, "Size"))
                            .and_then(|s| parse_clean_f64(&s)),
                        unit_id,
                        unit_name,
                    });
                }
            }
            "FeatureNominals" => {
                for item in child.children().filter(Node::is_element) {
                    let id = parse_u64_attr(item, "id").unwrap_or(0);
                    doc.features.nominals.push(QifFeatureNominal {
                        id,
                        qpid: child_text(item, "QPId"),
                        kind: item.tag_name().name().to_owned(),
                        name: child_text(item, "Name"),
                        definition_id: child_node(item, "FeatureDefinitionId")
                            .and_then(parse_id_ref),
                        entity_internal_ids: child_node(item, "EntityInternalIds")
                            .map(collect_ids)
                            .unwrap_or_default(),
                        entity_external_ids: parse_external_entity_refs(item),
                    });
                }
            }
            "FeatureItems" => {
                for item in child.children().filter(Node::is_element) {
                    let id = parse_u64_attr(item, "id").unwrap_or(0);
                    doc.features.items.push(QifFeatureItem {
                        id,
                        qpid: child_text(item, "QPId"),
                        kind: item.tag_name().name().to_owned(),
                        name: child_text(item, "Name"),
                        definition_id: child_node(item, "FeatureDefinitionId")
                            .and_then(parse_id_ref),
                        nominal_id: child_node(item, "FeatureNominalId").and_then(parse_id_ref),
                        assembly_path_id: parse_assembly_path_id(item),
                        component_id: child_node(item, "ComponentId").and_then(parse_id_ref),
                        entity_internal_ids: child_node(item, "EntityInternalIds")
                            .map(collect_ids)
                            .unwrap_or_default(),
                        entity_external_ids: parse_external_entity_refs(item),
                    });
                }
            }
            _ => {}
        }
    }
}

fn parse_characteristics(node: Node<'_, '_>, doc: &mut QifExchangeDocument) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "FormalStandard" => {
                doc.characteristics.formal_standard_id =
                    child_node(child, "Standard").and_then(parse_id_ref);
                doc.characteristics.formal_standard = child
                    .children()
                    .filter(Node::is_element)
                    .find_map(child_trimmed_self)
                    .or_else(|| child_trimmed_self(child));
            }
            "CharacteristicDefinitions" => {
                for item in child.children().filter(Node::is_element) {
                    let id = parse_u64_attr(item, "id").unwrap_or(0);
                    let (unit_id, unit_name) = parse_unit_ref(item);
                    let tol_node = child_node(item, "ToleranceValue");
                    let tolerance_value = tol_node
                        .and_then(child_trimmed_self)
                        .and_then(|s| parse_clean_f64(&s));
                    let tol_unit_name = tol_node.and_then(|t| attr_trimmed(t, "linearUnit"));
                    doc.characteristics
                        .definitions
                        .push(QifCharacteristicDefinition {
                            id,
                            qpid: child_text(item, "QPId"),
                            kind: item.tag_name().name().to_owned(),
                            name: child_text(item, "Name"),
                            tolerance_value,
                            unit_id,
                            unit_name: unit_name.or(tol_unit_name),
                            zone_shape: child_node(item, "ZoneShape")
                                .and_then(|z| {
                                    z.children()
                                        .find(Node::is_element)
                                        .map(|e| e.tag_name().name().to_owned())
                                })
                                .or_else(|| child_text(item, "ZoneShape")),
                            material_condition: child_text(item, "MaterialCondition")
                                .or_else(|| child_text(item, "MaterialModifier")),
                            datum_reference_frame_id: child_node(item, "DatumReferenceFrameId")
                                .and_then(parse_id_ref),
                        });
                }
            }
            "CharacteristicNominals" => {
                for item in child.children().filter(Node::is_element) {
                    let id = parse_u64_attr(item, "id").unwrap_or(0);
                    let (unit_id, unit_name) = parse_unit_ref(item);
                    doc.characteristics.nominals.push(QifCharacteristicNominal {
                        id,
                        qpid: child_text(item, "QPId"),
                        kind: item.tag_name().name().to_owned(),
                        name: child_text(item, "Name"),
                        definition_id: child_node(item, "CharacteristicDefinitionId")
                            .and_then(parse_id_ref),
                        nominal_value: child_text(item, "TargetValue")
                            .or_else(|| child_text(item, "NominalValue"))
                            .and_then(|s| parse_clean_f64(&s)),
                        unit_id,
                        unit_name,
                        datum_reference_frame_id: child_node(item, "DatumReferenceFrameId")
                            .and_then(parse_id_ref),
                        feature_nominal_ids: child_node(item, "FeatureNominalIds")
                            .map(collect_ids)
                            .unwrap_or_default(),
                        external_entity_refs: parse_external_entity_refs(item),
                        revision: child_text(item, "Revision")
                            .or_else(|| attr_trimmed(item, "revision")),
                    });
                }
            }
            "CharacteristicItems" => {
                for item in child.children().filter(Node::is_element) {
                    let id = parse_u64_attr(item, "id").unwrap_or(0);
                    doc.characteristics.items.push(QifCharacteristicItem {
                        id,
                        qpid: child_text(item, "QPId"),
                        kind: item.tag_name().name().to_owned(),
                        name: child_text(item, "Name"),
                        definition_id: child_node(item, "CharacteristicDefinitionId")
                            .and_then(parse_id_ref),
                        nominal_id: child_node(item, "CharacteristicNominalId")
                            .and_then(parse_id_ref),
                        feature_item_ids: child_node(item, "FeatureItemIds")
                            .map(collect_ids)
                            .unwrap_or_default(),
                        assembly_path_id: parse_assembly_path_id(item),
                        component_id: child_node(item, "ComponentId").and_then(parse_id_ref),
                        revision: child_text(item, "Revision")
                            .or_else(|| attr_trimmed(item, "revision")),
                        key_characteristic: child_text(item, "KeyCharacteristic")
                            .and_then(|t| parse_bool(&t)),
                        external_item_ref: child_node(item, "ExternalItem")
                            .and_then(parse_external_item),
                    });
                }
            }
            _ => {}
        }
    }
}

fn parse_resources(node: Node<'_, '_>, doc: &mut QifExchangeDocument) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "MeasurementDevices" => {
                for dev in child.children().filter(Node::is_element) {
                    let id = parse_u64_attr(dev, "id").unwrap_or(0);
                    let mut calibrations = Vec::new();
                    if let Some(cals) = child_node(dev, "Calibrations") {
                        for cal in cals.children().filter(Node::is_element) {
                            calibrations.push(QifCalibrationRecord {
                                id: parse_u64_attr(cal, "id").unwrap_or(0),
                                date: child_text(cal, "Date")
                                    .or_else(|| child_text(cal, "CalibrationDate")),
                                valid_until: child_text(cal, "ValidUntil"),
                                is_current: child_text(cal, "IsCurrent")
                                    .or_else(|| attr_trimmed(cal, "isCurrent"))
                                    .and_then(|t| parse_bool(&t))
                                    .unwrap_or(false),
                                certificate_number: child_text(cal, "CertificateNumber"),
                                uncertainty: child_text(cal, "Uncertainty")
                                    .and_then(|s| parse_clean_f64(&s)),
                                status: child_text(cal, "Status"),
                            });
                        }
                    }
                    doc.resources.devices.push(QifMeasurementDevice {
                        id,
                        qpid: child_text(dev, "QPId"),
                        name: child_text(dev, "Name"),
                        manufacturer: child_text(dev, "Manufacturer"),
                        model_number: child_text(dev, "ModelNumber"),
                        serial_number: child_text(dev, "SerialNumber"),
                        description: child_text(dev, "Description"),
                        calibrations,
                    });
                }
            }
            "Fixtures" => {
                for fix in child.children().filter(Node::is_element) {
                    doc.resources.fixtures.push(QifFixture {
                        id: parse_u64_attr(fix, "id").unwrap_or(0),
                        qpid: child_text(fix, "QPId"),
                        name: child_text(fix, "Name"),
                        model_number: child_text(fix, "ModelNumber"),
                        serial_number: child_text(fix, "SerialNumber"),
                        description: child_text(fix, "Description"),
                    });
                }
            }
            "Sensors" => {
                for sensor in child.children().filter(Node::is_element) {
                    doc.resources.sensors.push(QifNamedResource {
                        id: parse_u64_attr(sensor, "id").unwrap_or(0),
                        kind: sensor.tag_name().name().to_owned(),
                        qpid: child_text(sensor, "QPId"),
                        name: child_text(sensor, "Name"),
                        model_number: child_text(sensor, "ModelNumber"),
                        serial_number: child_text(sensor, "SerialNumber"),
                    });
                }
            }
            "MeasurementRooms" => {
                for room in child.children().filter(Node::is_element) {
                    doc.resources.rooms.push(QifNamedResource {
                        id: parse_u64_attr(room, "id").unwrap_or(0),
                        kind: room.tag_name().name().to_owned(),
                        qpid: child_text(room, "QPId"),
                        name: child_text(room, "Name"),
                        model_number: child_text(room, "ModelNumber"),
                        serial_number: child_text(room, "SerialNumber"),
                    });
                }
            }
            _ => {}
        }
    }
}

fn parse_rules(node: Node<'_, '_>, doc: &mut QifExchangeDocument) {
    for child in node.children().filter(Node::is_element) {
        let name = child.tag_name().name();
        match name {
            "PlanCreationRules" | "CreationRules" => {
                for rg in child.children().filter(Node::is_element) {
                    doc.rules
                        .plan_creation_rules
                        .push(parse_rule_group(rg, false));
                }
            }
            "RefinementRules" | "PlanRefinementRules" => {
                for rg in child.children().filter(Node::is_element) {
                    doc.rules.refinement_rules.push(parse_rule_group(rg, true));
                }
            }
            _ => {
                let is_ref = name.to_ascii_lowercase().contains("refin");
                let group = parse_rule_group(child, is_ref);
                if is_ref {
                    doc.rules.refinement_rules.push(group);
                } else {
                    doc.rules.plan_creation_rules.push(group);
                }
            }
        }
    }
}

fn parse_rule_group(node: Node<'_, '_>, is_refinement: bool) -> QifRuleGroup {
    let rules_summary = node
        .children()
        .filter(|c| c.is_element() && matches!(c.tag_name().name(), "Rule" | "IfThenElseRule"))
        .map(|r| {
            child_text(r, "Name")
                .or_else(|| child_text(r, "Description"))
                .unwrap_or_else(|| r.tag_name().name().to_owned())
        })
        .collect();
    QifRuleGroup {
        id: parse_u64_attr(node, "id").unwrap_or(0),
        qpid: child_text(node, "QPId"),
        name: child_text(node, "Name"),
        kind: node.tag_name().name().to_owned(),
        is_refinement,
        description: child_text(node, "Description"),
        rules_summary,
    }
}

fn parse_plan_section(node: Node<'_, '_>, doc: &mut QifExchangeDocument) {
    let mut plan = QifPlan {
        id: parse_u64_attr(node, "id").unwrap_or(1),
        qpid: child_text(node, "QPId"),
        version: child_text(node, "Version")
            .or_else(|| child_text(node, "PlanVersion"))
            .or_else(|| attr_trimmed(node, "version")),
        name: child_text(node, "Name"),
        root_element_id: None,
        creation_rule_ids: Vec::new(),
        refinement_rule_ids: Vec::new(),
        elements: Vec::new(),
        action_methods: Vec::new(),
    };
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "PlanCreationRuleIds" => plan.creation_rule_ids = collect_ids(child),
            "RefinementRuleIds" => plan.refinement_rule_ids = collect_ids(child),
            "PlanRoot" => {
                plan.root_element_id = parse_u64_attr(child, "id").or_else(|| parse_id_ref(child));
                collect_plan_elements(child, &mut plan.elements, true);
            }
            "ActionMethods" => {
                for m in child.children().filter(Node::is_element) {
                    let is_preferred = child_text(m, "Preferred")
                        .or_else(|| attr_trimmed(m, "preferred"))
                        .and_then(|t| parse_bool(&t))
                        .unwrap_or(false);
                    let selected = child_text(m, "Selected")
                        .or_else(|| attr_trimmed(m, "selected"))
                        .and_then(|t| parse_bool(&t))
                        .unwrap_or(is_preferred);
                    plan.action_methods.push(QifActionMethod {
                        id: parse_u64_attr(m, "id").unwrap_or(0),
                        qpid: child_text(m, "QPId"),
                        name: child_text(m, "Name"),
                        is_preferred,
                        selected,
                        fixture_ids: child_node(m, "FixtureIds")
                            .map(collect_ids)
                            .or_else(|| {
                                child_node(m, "FixtureId")
                                    .and_then(parse_id_ref)
                                    .map(|id| vec![id])
                            })
                            .unwrap_or_default(),
                        device_ids: child_node(m, "MeasurementDeviceIds")
                            .or_else(|| child_node(m, "DeviceIds"))
                            .map(collect_ids)
                            .unwrap_or_default(),
                        sensor_ids: child_node(m, "SensorIds")
                            .map(collect_ids)
                            .unwrap_or_default(),
                        alternate_method_ids: child_node(m, "AlternateMethodIds")
                            .map(collect_ids)
                            .unwrap_or_default(),
                        description: child_text(m, "Description"),
                    });
                }
            }
            "OrderedPlanElement" | "UnorderedPlanElement" | "PlanElements" => {
                collect_plan_elements(child, &mut plan.elements, true);
            }
            _ => {}
        }
    }
    doc.plans.push(plan);
}

fn collect_plan_elements(node: Node<'_, '_>, out: &mut Vec<QifPlanElement>, default_ordered: bool) {
    let name = node.tag_name().name();
    let ordered = match name {
        "UnorderedPlanElement" => false,
        "OrderedPlanElement" => true,
        _ => attr_trimmed(node, "ordered")
            .and_then(|t| parse_bool(&t))
            .unwrap_or(default_ordered),
    };
    let action_kind = match name {
        "MeasureFeatureAction" => QifPlanActionKind::MeasureFeature,
        "EvaluateCharacteristicAction" => QifPlanActionKind::EvaluateCharacteristic,
        "ReEvaluateCharacteristicAction" => QifPlanActionKind::ReEvaluateCharacteristic,
        "MeasureEvaluateAll" => QifPlanActionKind::MeasureEvaluateAll,
        "MeasureEvaluateSpecified" => QifPlanActionKind::MeasureEvaluateSpecified,
        "ActionGroup" => QifPlanActionKind::ActionGroup,
        _ => QifPlanActionKind::Container,
    };
    let is_reevaluation = action_kind == QifPlanActionKind::ReEvaluateCharacteristic
        || child_text(node, "ReEvaluation")
            .or_else(|| attr_trimmed(node, "reEvaluation"))
            .and_then(|t| parse_bool(&t))
            .unwrap_or(false);

    let characteristic_item_ids = child_node(node, "CharacteristicItemIds")
        .map(collect_ids)
        .or_else(|| {
            child_node(node, "CharacteristicItemId")
                .and_then(parse_id_ref)
                .map(|id| vec![id])
        })
        .unwrap_or_default();
    let feature_item_ids = child_node(node, "FeatureItemIds")
        .map(collect_ids)
        .or_else(|| {
            child_node(node, "FeatureItemId")
                .and_then(parse_id_ref)
                .map(|id| vec![id])
        })
        .unwrap_or_default();
    let action_method_ids = child_node(node, "ActionMethodIds")
        .map(collect_ids)
        .or_else(|| {
            child_node(node, "ActionMethodId")
                .and_then(parse_id_ref)
                .map(|id| vec![id])
        })
        .unwrap_or_default();
    let plan_ref = parse_plan_ref(node);

    let mut child_element_ids = Vec::new();
    for step_holder in node.children().filter(Node::is_element) {
        match step_holder.tag_name().name() {
            "Steps" | "Elements" | "PlanElements" => {
                for step in step_holder.children().filter(Node::is_element) {
                    if let Some(cid) = parse_u64_attr(step, "id") {
                        child_element_ids.push(cid);
                    }
                    collect_plan_elements(step, out, ordered);
                }
            }
            "OrderedPlanElement"
            | "UnorderedPlanElement"
            | "MeasureFeatureAction"
            | "EvaluateCharacteristicAction"
            | "ReEvaluateCharacteristicAction"
            | "MeasureEvaluateAll"
            | "MeasureEvaluateSpecified"
            | "ActionGroup" => {
                if let Some(cid) = parse_u64_attr(step_holder, "id") {
                    child_element_ids.push(cid);
                }
                collect_plan_elements(step_holder, out, ordered);
            }
            _ => {}
        }
    }

    if let Some(id) = parse_u64_attr(node, "id") {
        out.push(QifPlanElement {
            id,
            qpid: child_text(node, "QPId"),
            name: child_text(node, "Name"),
            ordered,
            action_kind,
            is_reevaluation,
            characteristic_item_ids,
            feature_item_ids,
            child_element_ids,
            action_method_ids,
            plan_ref,
        });
    }
}

fn parse_results_section(node: Node<'_, '_>, doc: &mut QifExchangeDocument) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() == "MeasurementResultsSet" {
            for res_node in child.children().filter(Node::is_element) {
                doc.results.push(parse_measurement_results(res_node));
            }
        }
    }
}

fn parse_measurement_results(node: Node<'_, '_>) -> QifMeasurementResults {
    let mut results = QifMeasurementResults {
        id: parse_u64_attr(node, "id").unwrap_or(0),
        qpid: child_text(node, "QPId"),
        report_number: child_text(node, "ReportNumber"),
        plan_ref: parse_plan_ref(node),
        is_reevaluation: child_text(node, "ReEvaluation")
            .or_else(|| attr_trimmed(node, "reEvaluation"))
            .and_then(|t| parse_bool(&t))
            .unwrap_or(false),
        inspection_status: child_node(node, "InspectionStatus")
            .and_then(|s| child_text(s, "InspectionStatusEnum").or_else(|| child_trimmed_self(s))),
        actual_components: Vec::new(),
        measured_features: Vec::new(),
        characteristic_measurements: Vec::new(),
    };
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "ActualComponentSet" | "ActualComponents" => {
                for ac in child.children().filter(Node::is_element) {
                    results.actual_components.push(QifActualComponent {
                        id: parse_u64_attr(ac, "id").unwrap_or(0),
                        qpid: child_text(ac, "QPId"),
                        serial_number: child_text(ac, "SerialNumber"),
                        part_id: child_node(ac, "PartId").and_then(parse_id_ref),
                        component_id: child_node(ac, "ComponentId").and_then(parse_id_ref),
                        assembly_path_id: parse_assembly_path_id(ac),
                        revision: child_text(ac, "Revision"),
                        status: child_text(ac, "Status"),
                    });
                }
            }
            "MeasuredFeatures" => {
                for mf in child.children().filter(Node::is_element) {
                    results.measured_features.push(QifMeasuredFeature {
                        id: parse_u64_attr(mf, "id").unwrap_or(0),
                        qpid: child_text(mf, "QPId"),
                        kind: mf.tag_name().name().to_owned(),
                        feature_item_id: child_node(mf, "FeatureItemId").and_then(parse_id_ref),
                        external_item_ref: child_node(mf, "ExternalItem")
                            .and_then(parse_external_item),
                        assembly_path_id: parse_assembly_path_id(mf),
                        actual_component_id: child_node(mf, "ActualComponentId")
                            .and_then(parse_id_ref),
                        status: child_node(mf, "Status").and_then(|s| {
                            child_text(s, "CharacteristicStatusEnum")
                                .or_else(|| child_trimmed_self(s))
                        }),
                        measured_time: child_text(mf, "MeasuredTime"),
                        actual_device_ids: child_node(mf, "ActualDeviceIds")
                            .or_else(|| child_node(mf, "DeviceIds"))
                            .map(collect_ids)
                            .unwrap_or_default(),
                    });
                }
            }
            "MeasuredCharacteristics" => {
                for inner in child.children().filter(Node::is_element) {
                    if inner.tag_name().name() == "CharacteristicMeasurements" {
                        for cm in inner.children().filter(Node::is_element) {
                            results
                                .characteristic_measurements
                                .push(parse_characteristic_measurement(cm));
                        }
                    } else {
                        results
                            .characteristic_measurements
                            .push(parse_characteristic_measurement(inner));
                    }
                }
            }
            _ => {}
        }
    }
    results
}

fn parse_characteristic_measurement(node: Node<'_, '_>) -> QifCharacteristicMeasurement {
    let val_node = child_node(node, "Value");
    let value = val_node
        .and_then(child_trimmed_self)
        .and_then(|s| parse_clean_f64(&s));
    let (unit_id, unit_name) = parse_unit_ref(node);
    let attr_unit = val_node.and_then(|v| attr_trimmed(v, "linearUnit"));
    let reported_decision = child_node(node, "Status")
        .and_then(|s| child_text(s, "CharacteristicStatusEnum").or_else(|| child_trimmed_self(s)))
        .or_else(|| child_text(node, "ReportedDecision"));
    QifCharacteristicMeasurement {
        id: parse_u64_attr(node, "id").unwrap_or(0),
        qpid: child_text(node, "QPId"),
        kind: node.tag_name().name().to_owned(),
        characteristic_item_id: child_node(node, "CharacteristicItemId").and_then(parse_id_ref),
        external_item_ref: child_node(node, "ExternalItem").and_then(parse_external_item),
        assembly_path_id: parse_assembly_path_id(node),
        actual_component_id: child_node(node, "ActualComponentId").and_then(parse_id_ref),
        value,
        unit_id,
        unit_name: unit_name.or(attr_unit),
        reported_decision,
        is_reevaluation: child_text(node, "ReEvaluation")
            .or_else(|| attr_trimmed(node, "reEvaluation"))
            .and_then(|t| parse_bool(&t))
            .unwrap_or(false),
        acquisition_id: child_node(node, "AcquisitionId").and_then(parse_id_ref),
        measured_time: child_text(node, "MeasuredTime"),
        planned_device_ids: child_node(node, "PlannedDeviceIds")
            .map(collect_ids)
            .unwrap_or_default(),
        actual_device_ids: child_node(node, "ActualDeviceIds")
            .or_else(|| child_node(node, "DeviceIds"))
            .map(collect_ids)
            .unwrap_or_default(),
        fixture_ids: child_node(node, "FixtureIds")
            .map(collect_ids)
            .unwrap_or_default(),
        revision: child_text(node, "Revision").or_else(|| attr_trimmed(node, "revision")),
        feature_measurement_ids: child_node(node, "FeatureMeasurementIds")
            .map(collect_ids)
            .unwrap_or_default(),
    }
}

fn parse_statistics_section(node: Node<'_, '_>, doc: &mut QifExchangeDocument) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() == "StatisticalStudiesResults" {
            for study_node in child.children().filter(Node::is_element) {
                doc.statistics.push(parse_statistical_study(study_node));
            }
        } else {
            doc.statistics.push(parse_statistical_study(child));
        }
    }
}

fn parse_statistical_study(node: Node<'_, '_>) -> QifStatisticalStudy {
    let mut study = QifStatisticalStudy {
        id: parse_u64_attr(node, "id").unwrap_or(0),
        qpid: child_text(node, "QPId"),
        kind: node.tag_name().name().to_owned(),
        name: child_text(node, "Name"),
        plan_id: child_node(node, "PlanId").and_then(parse_id_ref),
        plan_version: child_text(node, "PlanVersion"),
        report_number: child_text(node, "ReportNumber"),
        characteristic_item_ids: child_node(node, "CharacteristicItemIds")
            .map(collect_ids)
            .unwrap_or_default(),
        planned_device_ids: child_node(node, "PlannedDeviceIds")
            .map(collect_ids)
            .unwrap_or_default(),
        actual_device_ids: child_node(node, "ActualDeviceIds")
            .or_else(|| child_node(node, "DeviceIds"))
            .map(collect_ids)
            .unwrap_or_default(),
        device_evidence: Vec::new(),
        reading_sets: Vec::new(),
        subgroups: Vec::new(),
        reported_statistics: BTreeMap::new(),
    };

    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "DeviceEvidence" => {
                for ev in child.children().filter(Node::is_element) {
                    let device_id = child_node(ev, "DeviceId").and_then(parse_id_ref);
                    let is_actual = child_text(ev, "IsActual")
                        .and_then(|t| parse_bool(&t))
                        .unwrap_or(true);
                    let is_unknown = device_id.is_none()
                        || child_text(ev, "IsUnknown")
                            .and_then(|t| parse_bool(&t))
                            .unwrap_or(false);
                    study.device_evidence.push(QifDeviceEvidence {
                        role: child_text(ev, "Role").unwrap_or_else(|| "gauge".to_owned()),
                        device_id,
                        device_qpid: child_text(ev, "DeviceQPId"),
                        calibration_id: child_node(ev, "CalibrationId").and_then(parse_id_ref),
                        calibration_date: child_text(ev, "CalibrationDate"),
                        is_actual,
                        is_unknown,
                    });
                }
            }
            "MeasuredValues" => {
                let mut values = Vec::new();
                let mut exclusions = Vec::new();
                for sub in child.children().filter(Node::is_element) {
                    match sub.tag_name().name() {
                        "Value" => {
                            if let Some(v) =
                                child_trimmed_self(sub).and_then(|s| parse_clean_f64(&s))
                            {
                                values.push(QifNumericReading {
                                    value: v,
                                    unit_name: attr_trimmed(sub, "linearUnit"),
                                    observation_tag: attr_trimmed(sub, "tag"),
                                });
                            }
                        }
                        "Values" => {
                            for tok in sub.text().unwrap_or("").split_ascii_whitespace() {
                                if let Some(v) = parse_clean_f64(tok) {
                                    values.push(QifNumericReading {
                                        value: v,
                                        unit_name: attr_trimmed(sub, "linearUnit"),
                                        observation_tag: None,
                                    });
                                }
                            }
                        }
                        "Exclusions" => {
                            for ex in sub.children().filter(Node::is_element) {
                                if let Some(index) = child_text(ex, "Index")
                                    .and_then(|s| s.parse::<u64>().ok())
                                    .or_else(|| parse_u64_attr(ex, "index"))
                                {
                                    exclusions.push(QifExclusionByIndex {
                                        index,
                                        reason: child_text(ex, "Reason"),
                                    });
                                }
                            }
                        }
                        _ => {}
                    }
                }
                study
                    .reading_sets
                    .push(QifReadingSet::MeasuredValues { values, exclusions });
            }
            "MeasuredIds" => {
                let mut measurements = Vec::new();
                let mut exclusions = Vec::new();
                for sub in child.children().filter(Node::is_element) {
                    match sub.tag_name().name() {
                        "Id" => {
                            if let Some(mid) =
                                child_trimmed_self(sub).and_then(|s| s.parse::<u64>().ok())
                            {
                                measurements.push(QifMeasurementRef {
                                    measurement_id: mid,
                                    measurement_qpid: attr_trimmed(sub, "qpid"),
                                    value: attr_trimmed(sub, "value")
                                        .and_then(|s| parse_clean_f64(&s)),
                                    unit_name: attr_trimmed(sub, "linearUnit"),
                                });
                            }
                        }
                        "Exclusions" => {
                            for ex in sub.children().filter(Node::is_element) {
                                if let Some(mid) = child_node(ex, "MeasurementId")
                                    .and_then(parse_id_ref)
                                    .or_else(|| parse_u64_attr(ex, "measurementId"))
                                {
                                    exclusions.push(QifExclusionById {
                                        measurement_id: mid,
                                        measurement_qpid: child_text(ex, "MeasurementQPId"),
                                        reason: child_text(ex, "Reason"),
                                    });
                                }
                            }
                        }
                        _ => {}
                    }
                }
                study.reading_sets.push(QifReadingSet::MeasuredIds {
                    measurements,
                    exclusions,
                });
            }
            "Subgroups" => {
                for sg in child.children().filter(Node::is_element) {
                    let mut excluded_ids = Vec::new();
                    let mut excluded_indices = Vec::new();
                    let mut sg_stats = BTreeMap::new();
                    if let Some(exs) = child_node(sg, "Exclusions") {
                        for ex in exs.children().filter(Node::is_element) {
                            if let Some(mid) = child_node(ex, "MeasurementId")
                                .and_then(parse_id_ref)
                                .or_else(|| parse_u64_attr(ex, "measurementId"))
                            {
                                excluded_ids.push(QifExclusionById {
                                    measurement_id: mid,
                                    measurement_qpid: child_text(ex, "MeasurementQPId"),
                                    reason: child_text(ex, "Reason"),
                                });
                            } else if let Some(idx) = child_text(ex, "Index")
                                .and_then(|s| s.parse::<u64>().ok())
                                .or_else(|| parse_u64_attr(ex, "index"))
                            {
                                excluded_indices.push(QifExclusionByIndex {
                                    index: idx,
                                    reason: child_text(ex, "Reason"),
                                });
                            }
                        }
                    }
                    if let Some(stats) = child_node(sg, "ReportedStatistics") {
                        parse_kv_map(stats, &mut sg_stats);
                    }
                    study.subgroups.push(QifSubgroup {
                        id: parse_u64_attr(sg, "id").unwrap_or(0),
                        qpid: child_text(sg, "QPId"),
                        name: child_text(sg, "Name"),
                        measurement_ids: child_node(sg, "MeasurementIds")
                            .map(collect_ids)
                            .unwrap_or_default(),
                        excluded_ids,
                        excluded_indices,
                        reported_statistics: sg_stats,
                    });
                }
            }
            "ReportedStatistics" => parse_kv_map(child, &mut study.reported_statistics),
            _ => {}
        }
    }

    study
}

fn parse_kv_map(node: Node<'_, '_>, out: &mut BTreeMap<String, String>) {
    for child in node.children().filter(Node::is_element) {
        if let Some(val) = child_trimmed_self(child) {
            out.insert(child.tag_name().name().to_owned(), val);
        }
    }
}

fn parse_plan_ref(node: Node<'_, '_>) -> Option<QifPlanRef> {
    if let Some(ext) = child_node(node, "ExternalPlanRef") {
        let document_ref_id = child_node(ext, "DocumentRefId")
            .or_else(|| child_node(ext, "ExternalDocumentId"))
            .and_then(parse_id_ref)
            .unwrap_or(0);
        return Some(QifPlanRef::External {
            document_ref_id,
            plan_qpid: child_text(ext, "PlanQPId").or_else(|| child_text(ext, "QPId")),
            plan_element_id: child_node(ext, "PlanElementId").and_then(parse_id_ref),
        });
    }
    child_node(node, "PlanId")
        .and_then(parse_id_ref)
        .map(|plan_id| QifPlanRef::Local {
            plan_id,
            plan_element_id: child_node(node, "PlanElementId").and_then(parse_id_ref),
        })
}

fn parse_external_item(node: Node<'_, '_>) -> Option<QifExternalItemRef> {
    let document_ref_id = child_node(node, "DocumentRefId")
        .or_else(|| child_node(node, "ExternalDocumentId"))
        .and_then(parse_id_ref)
        .or_else(|| parse_u64_attr(node, "docRefId"))?;
    let item_id = child_node(node, "ItemId")
        .or_else(|| child_node(node, "Id"))
        .and_then(parse_id_ref)
        .or_else(|| parse_u64_attr(node, "itemId"))?;
    Some(QifExternalItemRef {
        document_ref_id,
        item_id,
        item_qpid: child_text(node, "QPId"),
        expected_kind: attr_trimmed(node, "kind").or_else(|| child_text(node, "Kind")),
    })
}

fn parse_external_entity_refs(node: Node<'_, '_>) -> Vec<QifExternalEntityRef> {
    let mut out = Vec::new();
    let Some(container) = child_node(node, "EntityExternalIds") else {
        return out;
    };
    for child in container.children().filter(Node::is_element) {
        let Some(entity_id) = child_text(child, "EntityId").or_else(|| child_trimmed_self(child))
        else {
            continue;
        };
        out.push(QifExternalEntityRef {
            document_ref_id: child_node(child, "DocumentRefId")
                .and_then(parse_id_ref)
                .or_else(|| parse_u64_attr(child, "docRefId")),
            entity_id,
            schema_or_standard: attr_trimmed(child, "schema")
                .or_else(|| child_text(child, "Schema")),
            scope: attr_trimmed(child, "scope").or_else(|| child_text(child, "Scope")),
        });
    }
    out
}

fn parse_unit_ref(node: Node<'_, '_>) -> (Option<u64>, Option<String>) {
    let unit_id = child_node(node, "UnitId").and_then(parse_id_ref);
    let unit_name = child_text(node, "UnitName")
        .or_else(|| attr_trimmed(node, "unit"))
        .or_else(|| attr_trimmed(node, "linearUnit"));
    (unit_id, unit_name)
}

fn parse_assembly_path_id(node: Node<'_, '_>) -> Option<u64> {
    child_node(node, "AssemblyPathId")
        .or_else(|| child_node(node, "ComponentPathId"))
        .or_else(|| child_node(node, "AsmPathId"))
        .and_then(parse_id_ref)
}

fn child_node<'a, 'input>(node: Node<'a, 'input>, local: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|c| c.is_element() && c.tag_name().name() == local)
}

fn child_text(node: Node<'_, '_>, local: &str) -> Option<String> {
    child_node(node, local).and_then(child_trimmed_self)
}

fn child_trimmed_self(node: Node<'_, '_>) -> Option<String> {
    let text = node.text()?.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_owned())
    }
}

fn attr_trimmed(node: Node<'_, '_>, name: &str) -> Option<String> {
    let val = node.attribute(name)?.trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_owned())
    }
}

fn parse_u64_attr(node: Node<'_, '_>, name: &str) -> Option<u64> {
    node.attribute(name)?.trim().parse::<u64>().ok()
}

fn parse_id_ref(node: Node<'_, '_>) -> Option<u64> {
    if let Some(id_node) = child_node(node, "Id") {
        return child_trimmed_self(id_node)?.parse::<u64>().ok();
    }
    child_trimmed_self(node)?.parse::<u64>().ok()
}

fn collect_ids(node: Node<'_, '_>) -> Vec<u64> {
    let mut ids = Vec::new();
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() == "Id" {
            if let Some(id) = child_trimmed_self(child).and_then(|s| s.parse::<u64>().ok()) {
                ids.push(id);
            }
        }
    }
    ids
}

fn parse_clean_f64(raw: &str) -> Option<f64> {
    raw.trim().parse::<f64>().ok().and_then(clean_finite)
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}
