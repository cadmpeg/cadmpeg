// SPDX-License-Identifier: Apache-2.0
//! Standalone AP242 Domain Model XML reader, validator, and deterministic
//! writer for electrical wire harness product structures (`#5573`).
//!
//! Uses the existing `roxmltree` dependency and the published ISO/TS 10303-4442
//! Domain Model namespaces in [`crate::encodings`]. Kept separate from the
//! Part 21 profile so both exchange encodings declare and validate their own
//! schema version independently.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::fmt::Write as _;

use cadmpeg_core::CodecError;
use roxmltree::{Document, Node};

use crate::encodings::{
    DOMAIN_MODEL_ED1_NS, DOMAIN_MODEL_ED3_NS, DOMAIN_MODEL_ED4_NS, DOMAIN_MODEL_ED5_NS,
};
use crate::harness::{
    canonicalize_record, harness_identity, validate_harness, StepConnectorDefinition,
    StepConnectorOccurrence, StepContactDefinition, StepContactInstance, StepHarnessGroupKind,
    StepHarnessGrouping, StepHarnessRecord, StepHarnessWire, StepRouteNode, StepRouteNodeKind,
    StepRouteSegment, StepRouteSegmentRole, StepWireEndpoint,
};
use crate::options::Ap242XmlSchemaVersion;
use crate::stpx::xml;

const DEFAULT_TIMESTAMP: &str = "1970-01-01T00:00:00";

/// Maps a Domain Model XML namespace URI to its canonical `Ap242XmlSchemaVersion`.
#[must_use]
pub(crate) fn schema_version_from_namespace(ns: &str) -> Option<Ap242XmlSchemaVersion> {
    match ns {
        DOMAIN_MODEL_ED1_NS => Some(Ap242XmlSchemaVersion::DomainModelEd1),
        DOMAIN_MODEL_ED3_NS => Some(Ap242XmlSchemaVersion::DomainModelEd3),
        DOMAIN_MODEL_ED4_NS => Some(Ap242XmlSchemaVersion::DomainModelEd4),
        DOMAIN_MODEL_ED5_NS => Some(Ap242XmlSchemaVersion::DomainModelEd5),
        _ => None,
    }
}

fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn fmt_f64(v: f64) -> String {
    v.to_string()
}

fn fmt_mat4(m: &[f64; 16]) -> String {
    m.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

fn fmt_err(err: std::fmt::Error) -> CodecError {
    CodecError::InvalidInput(format!("harness XML formatting failed: {err}"))
}

fn parse_attr_f64(node: Node<'_, '_>, name: &str) -> Option<f64> {
    node.attribute(name)?
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn parse_attr_u32(node: Node<'_, '_>, name: &str) -> Option<u32> {
    node.attribute(name)?.trim().parse::<u32>().ok()
}

fn parse_attr_vec3(node: Node<'_, '_>) -> Option<[f64; 3]> {
    Some([
        parse_attr_f64(node, "x")?,
        parse_attr_f64(node, "y")?,
        parse_attr_f64(node, "z")?,
    ])
}

fn parse_mat4_csv(raw: &str) -> Option<[f64; 16]> {
    let mut vals = Vec::with_capacity(16);
    for part in raw.split(',') {
        let v = part.trim().parse::<f64>().ok()?;
        if !v.is_finite() {
            return None;
        }
        vals.push(v);
    }
    if vals.len() != 16 {
        return None;
    }
    let mut out = [0.0_f64; 16];
    for (dst, src) in out.iter_mut().zip(vals) {
        *dst = src;
    }
    Some(out)
}

fn child_text<'a>(parent: Node<'a, 'a>, name: &str) -> Option<&'a str> {
    xml::child(parent, name)
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

/// Writes a deterministic AP242 Domain Model XML document describing `record`,
/// explicitly declaring `schema_version`'s namespace and version identifier.
pub(crate) fn write_harness_xml(
    record: &StepHarnessRecord,
    schema_version: Ap242XmlSchemaVersion,
) -> Result<Vec<u8>, CodecError> {
    if !schema_version.is_domain_model() {
        return Err(CodecError::InvalidInput(format!(
            "electrical harness XML requires an AP242 Domain Model schema version, got '{}'",
            schema_version.version_id()
        )));
    }
    let ns = schema_version.namespace();
    let version_id = schema_version.version_id();
    let mut out = String::new();
    writeln!(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>").map_err(fmt_err)?;
    writeln!(out, "<Uos xmlns=\"{ns}\" xmlns:xsi=\"{}\">", xml::XSI_NS).map_err(fmt_err)?;
    writeln!(out, "  <Header>").map_err(fmt_err)?;
    writeln!(out, "    <Name>{}</Name>", xml_escape(&record.scope)).map_err(fmt_err)?;
    writeln!(out, "    <TimeStamp>{DEFAULT_TIMESTAMP}</TimeStamp>").map_err(fmt_err)?;
    writeln!(out, "    <OriginatingSystem>cadmpeg</OriginatingSystem>").map_err(fmt_err)?;
    writeln!(
        out,
        "    <SchemaVersion>{}</SchemaVersion>",
        xml_escape(version_id)
    )
    .map_err(fmt_err)?;
    writeln!(out, "  </Header>").map_err(fmt_err)?;
    writeln!(
        out,
        "  <DataContainer xsi:type=\"AP242ElectricalHarnessDataContainer\">"
    )
    .map_err(fmt_err)?;

    writeln!(out, "    <ConnectorDefinitions>").map_err(fmt_err)?;
    for def in &record.connector_definitions {
        writeln!(
            out,
            "      <ConnectorDefinition uid=\"cdef-{}\" id=\"{}\" name=\"{}\">",
            xml_escape(&def.definition_id),
            xml_escape(&def.definition_id),
            xml_escape(&def.name)
        )
        .map_err(fmt_err)?;
        for contact in &def.contacts {
            let cavity_attr = contact
                .cavity_index
                .map_or_else(String::new, |idx| format!(" cavityIndex=\"{idx}\""));
            writeln!(
                out,
                "        <Contact id=\"{}\" label=\"{}\" x=\"{}\" y=\"{}\" z=\"{}\"{cavity_attr}/>",
                xml_escape(&contact.local_id),
                xml_escape(&contact.label),
                fmt_f64(contact.local_position_mm[0]),
                fmt_f64(contact.local_position_mm[1]),
                fmt_f64(contact.local_position_mm[2]),
            )
            .map_err(fmt_err)?;
        }
        writeln!(out, "      </ConnectorDefinition>").map_err(fmt_err)?;
    }
    writeln!(out, "    </ConnectorDefinitions>").map_err(fmt_err)?;

    writeln!(out, "    <ConnectorOccurrences>").map_err(fmt_err)?;
    for occ in &record.connector_occurrences {
        writeln!(
            out,
            "      <ConnectorOccurrence uid=\"cocc-{}\" id=\"{}\" definitionRef=\"{}\" path=\"{}\" label=\"{}\" matrix=\"{}\">",
            xml_escape(&occ.occurrence_id),
            xml_escape(&occ.occurrence_id),
            xml_escape(&occ.definition_id),
            xml_escape(&occ.occurrence_path),
            xml_escape(&occ.label),
            fmt_mat4(&occ.placement)
        )
        .map_err(fmt_err)?;
        for contact in &occ.contacts {
            let def_attr = contact
                .definition_contact_id
                .as_deref()
                .map_or_else(String::new, |id| {
                    format!(" defContactId=\"{}\"", xml_escape(id))
                });
            writeln!(
                out,
                "        <ContactInstance localId=\"{}\" label=\"{}\" x=\"{}\" y=\"{}\" z=\"{}\"{def_attr}/>",
                xml_escape(&contact.local_id),
                xml_escape(&contact.label),
                fmt_f64(contact.local_position_mm[0]),
                fmt_f64(contact.local_position_mm[1]),
                fmt_f64(contact.local_position_mm[2]),
            )
            .map_err(fmt_err)?;
        }
        writeln!(out, "      </ConnectorOccurrence>").map_err(fmt_err)?;
    }
    writeln!(out, "    </ConnectorOccurrences>").map_err(fmt_err)?;

    writeln!(out, "    <RouteNodes>").map_err(fmt_err)?;
    for node in &record.route_nodes {
        writeln!(
            out,
            "      <RouteNode uid=\"rnode-{}\" id=\"{}\" label=\"{}\" kind=\"{}\" x=\"{}\" y=\"{}\" z=\"{}\"/>",
            xml_escape(&node.node_id),
            xml_escape(&node.node_id),
            xml_escape(&node.label),
            xml_escape(node.node_kind.label()),
            fmt_f64(node.position_mm[0]),
            fmt_f64(node.position_mm[1]),
            fmt_f64(node.position_mm[2]),
        )
        .map_err(fmt_err)?;
    }
    writeln!(out, "    </RouteNodes>").map_err(fmt_err)?;

    writeln!(out, "    <RouteSegments>").map_err(fmt_err)?;
    for seg in &record.route_segments {
        let start_attr = seg.start_node_id.as_deref().map_or_else(String::new, |id| {
            format!(" startNodeRef=\"{}\"", xml_escape(id))
        });
        let end_attr = seg.end_node_id.as_deref().map_or_else(String::new, |id| {
            format!(" endNodeRef=\"{}\"", xml_escape(id))
        });
        writeln!(
            out,
            "      <RouteSegment uid=\"rseg-{}\" id=\"{}\" label=\"{}\" role=\"{}\"{start_attr}{end_attr}>",
            xml_escape(&seg.segment_id),
            xml_escape(&seg.segment_id),
            xml_escape(&seg.label),
            xml_escape(seg.role.label()),
        )
        .map_err(fmt_err)?;
        for pt in &seg.polyline_mm {
            writeln!(
                out,
                "        <Point x=\"{}\" y=\"{}\" z=\"{}\"/>",
                fmt_f64(pt[0]),
                fmt_f64(pt[1]),
                fmt_f64(pt[2]),
            )
            .map_err(fmt_err)?;
        }
        writeln!(out, "      </RouteSegment>").map_err(fmt_err)?;
    }
    writeln!(out, "    </RouteSegments>").map_err(fmt_err)?;

    writeln!(out, "    <Wires>").map_err(fmt_err)?;
    for wire in &record.wires {
        let mut attrs = String::new();
        if let Some(cut) = wire.supplied_cut_length_mm {
            write!(attrs, " suppliedCutLengthMm=\"{}\"", fmt_f64(cut)).map_err(fmt_err)?;
        }
        if let Some(signal) = wire.signal_name.as_deref() {
            write!(attrs, " signal=\"{}\"", xml_escape(signal)).map_err(fmt_err)?;
        }
        if let Some(gauge) = wire.gauge_mm2 {
            write!(attrs, " gaugeMm2=\"{}\"", fmt_f64(gauge)).map_err(fmt_err)?;
        }
        if let Some(color) = wire.color.as_deref() {
            write!(attrs, " color=\"{}\"", xml_escape(color)).map_err(fmt_err)?;
        }
        writeln!(
            out,
            "      <Wire uid=\"wire-{}\" id=\"{}\" label=\"{}\"{attrs}>",
            xml_escape(&wire.wire_id),
            xml_escape(&wire.wire_id),
            xml_escape(&wire.label),
        )
        .map_err(fmt_err)?;
        writeln!(
            out,
            "        <From occurrenceId=\"{}\" contactLocalId=\"{}\"/>",
            xml_escape(&wire.from.connector_occurrence_id),
            xml_escape(&wire.from.contact_local_id),
        )
        .map_err(fmt_err)?;
        writeln!(
            out,
            "        <To occurrenceId=\"{}\" contactLocalId=\"{}\"/>",
            xml_escape(&wire.to.connector_occurrence_id),
            xml_escape(&wire.to.contact_local_id),
        )
        .map_err(fmt_err)?;
        writeln!(out, "        <Route>").map_err(fmt_err)?;
        for seg_id in &wire.route_segment_ids {
            writeln!(out, "          <SegmentRef id=\"{}\"/>", xml_escape(seg_id))
                .map_err(fmt_err)?;
        }
        writeln!(out, "        </Route>").map_err(fmt_err)?;
        writeln!(out, "      </Wire>").map_err(fmt_err)?;
    }
    writeln!(out, "    </Wires>").map_err(fmt_err)?;

    writeln!(out, "    <Groupings>").map_err(fmt_err)?;
    for group in &record.groupings {
        writeln!(
            out,
            "      <Grouping uid=\"grp-{}\" id=\"{}\" label=\"{}\" kind=\"{}\">",
            xml_escape(&group.group_id),
            xml_escape(&group.group_id),
            xml_escape(&group.label),
            xml_escape(group.kind.label()),
        )
        .map_err(fmt_err)?;
        for seg_id in &group.member_segment_ids {
            writeln!(
                out,
                "        <MemberSegment id=\"{}\"/>",
                xml_escape(seg_id)
            )
            .map_err(fmt_err)?;
        }
        for wire_id in &group.member_wire_ids {
            writeln!(out, "        <MemberWire id=\"{}\"/>", xml_escape(wire_id))
                .map_err(fmt_err)?;
        }
        for occ_id in &group.member_occurrence_ids {
            writeln!(
                out,
                "        <MemberOccurrence id=\"{}\"/>",
                xml_escape(occ_id)
            )
            .map_err(fmt_err)?;
        }
        writeln!(out, "      </Grouping>").map_err(fmt_err)?;
    }
    writeln!(out, "    </Groupings>").map_err(fmt_err)?;

    writeln!(out, "  </DataContainer>").map_err(fmt_err)?;
    writeln!(out, "</Uos>").map_err(fmt_err)?;
    Ok(out.into_bytes())
}

/// Parses and validates an AP242 Domain Model electrical wire harness XML document.
///
/// Requires a recognized ISO/TS 10303-4442 Domain Model namespace on `<Uos>` and
/// verifies that any explicit `<Header><SchemaVersion>` matches that namespace.
pub(crate) fn read_harness_xml(bytes: &[u8]) -> Result<StepHarnessRecord, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|err| CodecError::InvalidInput(format!("harness XML is not UTF-8: {err}")))?;
    let doc = Document::parse(text)
        .map_err(|err| CodecError::InvalidInput(format!("harness XML parse failed: {err}")))?;
    let root = doc.root_element();
    if root.tag_name().name() != "Uos" {
        return Err(CodecError::InvalidInput(format!(
            "harness XML root must be <Uos>, got <{}>",
            root.tag_name().name()
        )));
    }
    let Some(ns) = xml::root_ap242_namespace(root) else {
        return Err(CodecError::InvalidInput(
            "harness XML root <Uos> is missing an ISO/TS 10303-4442 Domain Model namespace"
                .to_owned(),
        ));
    };
    let Some(ns_version) = schema_version_from_namespace(ns) else {
        return Err(CodecError::InvalidInput(format!(
            "harness XML declares unrecognized AP242 Domain Model namespace '{ns}'"
        )));
    };

    let header = xml::child(root, "Header");
    let scope = header
        .and_then(|h| child_text(h, "Name"))
        .unwrap_or("harness")
        .to_owned();
    let header_version = header.and_then(|h| child_text(h, "SchemaVersion"));
    if let Some(declared) = header_version {
        if declared != ns_version.version_id() {
            return Err(CodecError::InvalidInput(format!(
                "harness XML SchemaVersion '{declared}' does not match namespace '{}' ('{}')",
                ns,
                ns_version.version_id()
            )));
        }
    }

    let container = xml::child(root, "DataContainer").ok_or_else(|| {
        CodecError::InvalidInput("harness XML missing <DataContainer>".to_owned())
    })?;

    let mut connector_definitions = Vec::new();
    if let Some(defs_el) = xml::child(container, "ConnectorDefinitions") {
        for def_el in xml::children(defs_el, "ConnectorDefinition") {
            let Some(definition_id) = def_el
                .attribute("id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let name = def_el
                .attribute("name")
                .map_or_else(|| definition_id.to_owned(), str::to_owned);
            let mut contacts = Vec::new();
            for c_el in xml::children(def_el, "Contact") {
                let Some(local_id) = c_el
                    .attribute("id")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let label = c_el
                    .attribute("label")
                    .map_or_else(|| local_id.to_owned(), str::to_owned);
                let local_position_mm = parse_attr_vec3(c_el).unwrap_or([0.0, 0.0, 0.0]);
                contacts.push(StepContactDefinition {
                    local_id: local_id.to_owned(),
                    label,
                    local_position_mm,
                    cavity_index: parse_attr_u32(c_el, "cavityIndex"),
                });
            }
            connector_definitions.push(StepConnectorDefinition {
                definition_id: definition_id.to_owned(),
                name,
                contacts,
            });
        }
    }

    let mut connector_occurrences = Vec::new();
    if let Some(occs_el) = xml::child(container, "ConnectorOccurrences") {
        for occ_el in xml::children(occs_el, "ConnectorOccurrence") {
            let Some(occurrence_id) = occ_el
                .attribute("id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let definition_id = occ_el
                .attribute("definitionRef")
                .unwrap_or_default()
                .trim()
                .to_owned();
            let occurrence_path = occ_el
                .attribute("path")
                .map_or_else(|| format!("{scope}/{occurrence_id}"), str::to_owned);
            let label = occ_el
                .attribute("label")
                .map_or_else(|| occurrence_id.to_owned(), str::to_owned);
            let placement = occ_el
                .attribute("matrix")
                .and_then(parse_mat4_csv)
                .unwrap_or_else(crate::harness::mat4_identity);
            let mut contacts = Vec::new();
            for c_el in xml::children(occ_el, "ContactInstance") {
                let Some(local_id) = c_el
                    .attribute("localId")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let label = c_el
                    .attribute("label")
                    .map_or_else(|| local_id.to_owned(), str::to_owned);
                let local_position_mm = parse_attr_vec3(c_el).unwrap_or([0.0, 0.0, 0.0]);
                let definition_contact_id = c_el
                    .attribute("defContactId")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                contacts.push(StepContactInstance {
                    local_id: local_id.to_owned(),
                    definition_contact_id,
                    label,
                    local_position_mm,
                });
            }
            connector_occurrences.push(StepConnectorOccurrence {
                occurrence_id: occurrence_id.to_owned(),
                definition_id,
                occurrence_path,
                label,
                placement,
                contacts,
            });
        }
    }

    let mut route_nodes = Vec::new();
    if let Some(nodes_el) = xml::child(container, "RouteNodes") {
        for n_el in xml::children(nodes_el, "RouteNode") {
            let Some(node_id) = n_el
                .attribute("id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let label = n_el
                .attribute("label")
                .map_or_else(|| node_id.to_owned(), str::to_owned);
            let node_kind = n_el
                .attribute("kind")
                .map_or(StepRouteNodeKind::Branch, StepRouteNodeKind::from_label);
            let position_mm = parse_attr_vec3(n_el).unwrap_or([0.0, 0.0, 0.0]);
            route_nodes.push(StepRouteNode {
                node_id: node_id.to_owned(),
                label,
                position_mm,
                node_kind,
            });
        }
    }

    let mut route_segments = Vec::new();
    if let Some(segs_el) = xml::child(container, "RouteSegments") {
        for s_el in xml::children(segs_el, "RouteSegment") {
            let Some(segment_id) = s_el
                .attribute("id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let label = s_el
                .attribute("label")
                .map_or_else(|| segment_id.to_owned(), str::to_owned);
            let role = s_el.attribute("role").map_or(
                StepRouteSegmentRole::Trunk,
                StepRouteSegmentRole::from_label,
            );
            let start_node_id = s_el
                .attribute("startNodeRef")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let end_node_id = s_el
                .attribute("endNodeRef")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let mut polyline_mm = Vec::new();
            for p_el in xml::children(s_el, "Point") {
                if let Some(pt) = parse_attr_vec3(p_el) {
                    polyline_mm.push(pt);
                }
            }
            route_segments.push(StepRouteSegment {
                segment_id: segment_id.to_owned(),
                label,
                start_node_id,
                end_node_id,
                role,
                polyline_mm,
            });
        }
    }

    let mut wires = Vec::new();
    if let Some(wires_el) = xml::child(container, "Wires") {
        for w_el in xml::children(wires_el, "Wire") {
            let Some(wire_id) = w_el
                .attribute("id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let label = w_el
                .attribute("label")
                .map_or_else(|| wire_id.to_owned(), str::to_owned);
            let from_el = xml::child(w_el, "From");
            let to_el = xml::child(w_el, "To");
            let from = StepWireEndpoint {
                connector_occurrence_id: from_el
                    .and_then(|e| e.attribute("occurrenceId"))
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
                contact_local_id: from_el
                    .and_then(|e| e.attribute("contactLocalId"))
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
            };
            let to = StepWireEndpoint {
                connector_occurrence_id: to_el
                    .and_then(|e| e.attribute("occurrenceId"))
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
                contact_local_id: to_el
                    .and_then(|e| e.attribute("contactLocalId"))
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
            };
            let mut route_segment_ids = Vec::new();
            if let Some(route_el) = xml::child(w_el, "Route") {
                for seg_ref in xml::children(route_el, "SegmentRef") {
                    if let Some(id) = seg_ref
                        .attribute("id")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        route_segment_ids.push(id.to_owned());
                    }
                }
            }
            wires.push(StepHarnessWire {
                wire_id: wire_id.to_owned(),
                label,
                from,
                to,
                route_segment_ids,
                supplied_cut_length_mm: parse_attr_f64(w_el, "suppliedCutLengthMm"),
                signal_name: w_el
                    .attribute("signal")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                gauge_mm2: parse_attr_f64(w_el, "gaugeMm2"),
                color: w_el
                    .attribute("color")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
            });
        }
    }

    let mut groupings = Vec::new();
    if let Some(groups_el) = xml::child(container, "Groupings") {
        for g_el in xml::children(groups_el, "Grouping") {
            let Some(group_id) = g_el
                .attribute("id")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let label = g_el
                .attribute("label")
                .map_or_else(|| group_id.to_owned(), str::to_owned);
            let kind = g_el.attribute("kind").map_or(
                StepHarnessGroupKind::Bundle,
                StepHarnessGroupKind::from_label,
            );
            let member_segment_ids = xml::children(g_el, "MemberSegment")
                .filter_map(|e| e.attribute("id").map(str::trim).filter(|s| !s.is_empty()))
                .map(str::to_owned)
                .collect();
            let member_wire_ids = xml::children(g_el, "MemberWire")
                .filter_map(|e| e.attribute("id").map(str::trim).filter(|s| !s.is_empty()))
                .map(str::to_owned)
                .collect();
            let member_occurrence_ids = xml::children(g_el, "MemberOccurrence")
                .filter_map(|e| e.attribute("id").map(str::trim).filter(|s| !s.is_empty()))
                .map(str::to_owned)
                .collect();
            groupings.push(StepHarnessGrouping {
                group_id: group_id.to_owned(),
                label,
                kind,
                member_segment_ids,
                member_wire_ids,
                member_occurrence_ids,
            });
        }
    }

    let mut record = StepHarnessRecord {
        id: harness_identity(&scope),
        scope,
        xml_schema_version: Some(ns_version.version_id().to_owned()),
        xml_namespace: Some(ns.to_owned()),
        connector_definitions,
        connector_occurrences,
        route_nodes,
        route_segments,
        wires,
        groupings,
        diagnostics: Vec::new(),
    };
    record.diagnostics = validate_harness(&record);
    canonicalize_record(&mut record);
    Ok(record)
}

/// Validates an AP242 electrical wire harness XML document against an optional
/// expected Domain Model schema version.
#[must_use]
pub(crate) fn validate_harness_xml(
    bytes: &[u8],
    expected_schema: Option<Ap242XmlSchemaVersion>,
) -> Vec<crate::harness::StepHarnessDiagnostic> {
    let record = match read_harness_xml(bytes) {
        Ok(rec) => rec,
        Err(err) => {
            return vec![crate::harness::StepHarnessDiagnostic {
                code: "harness.schema-mismatch".to_owned(),
                affected_path: "xml:Uos".to_owned(),
                message: err.to_string(),
            }];
        }
    };
    let mut diags = validate_harness(&record);
    if let Some(expected) = expected_schema {
        if record.xml_schema_version.as_deref() != Some(expected.version_id()) {
            diags.push(crate::harness::StepHarnessDiagnostic {
                code: "harness.schema-mismatch".to_owned(),
                affected_path: "xml:Header/SchemaVersion".to_owned(),
                message: format!(
                    "expected XML schema version '{}', got '{}'",
                    expected.version_id(),
                    record.xml_schema_version.as_deref().unwrap_or("<none>")
                ),
            });
        }
    }
    diags
}
