// SPDX-License-Identifier: Apache-2.0
//! The XML streams and fixed-form streams of a generated part
//! (`docs/formats/sldprt.md` §2 `KeyWords`, §8.2).

use cadmpeg_core::xml::{push_xml, XmlPlace};

use super::extrude::DEPTH_NAME;
use super::sketch::Dimension;
use super::{nodes, Facts, Feature, TIME_STAMP};
use crate::equation::Mark;
use crate::records::SketchRelationKind;
use crate::stored::NATIVE_TO_IR;

const KEYWORDS_LEAD: u8 = 0x86;

const XML_DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n";

const FEATURES_NAMESPACE: &str = "http://www.solidworks.com/sw2003/schema";

struct Record<'a> {
    tag: &'static str,
    id: u32,
    name: &'a str,
    label: &'a str,
    dissectable: bool,
    dimensions: Vec<(&'a str, String)>,
}

pub(super) fn keywords(facts: &Facts<'_>) -> (Vec<u8>, bool) {
    let numbered = facts.numbering.nodes();
    let mut records = nodes::DEFAULT
        .iter()
        .chain(&numbered)
        .map(|node| Record {
            tag: if *node == nodes::ORIGIN {
                "Sketch"
            } else {
                "Feature"
            },
            id: node.id,
            name: node.name,
            label: node.label,
            dissectable: false,
            dimensions: Vec::new(),
        })
        .collect::<Vec<_>>();
    for body in facts.bodies {
        records.push(Record {
            tag: "Feature",
            id: body.feature_id,
            name: &body.name,
            label: "Imported",
            dissectable: false,
            dimensions: Vec::new(),
        });
    }
    for feature in facts.features {
        records.push(match feature {
            Feature::Sketch(sketch) => Record {
                tag: "Sketch",
                id: sketch.feature_id,
                name: &sketch.name,
                label: "",
                dissectable: true,
                dimensions: sketch
                    .dimensions
                    .iter()
                    .map(|dimension| (dimension.name.as_str(), display(dimension)))
                    .collect(),
            },
            Feature::Extrusion(extrusion) => Record {
                tag: "Extrusion",
                id: extrusion.feature_id,
                name: &extrusion.name,
                label: "Boss-Extrude",
                dissectable: false,
                dimensions: vec![(DEPTH_NAME, millimetres(extrusion.depth))],
            },
        });
    }
    records.sort_by(|left, right| {
        (left.tag, left.id.to_string()).cmp(&(right.tag, right.id.to_string()))
    });
    let mut xml = String::from(XML_DECLARATION);
    let mut dropped = false;
    xml.push_str("<Keywords id=\"");
    xml.push_str(&TIME_STAMP.to_string());
    xml.push_str("\" Name=\"");
    dropped |= push_xml(&mut xml, facts.name, XmlPlace::Attribute);
    xml.push_str("\"><Configuration id=\"0\" Name=\"");
    dropped |= push_xml(&mut xml, facts.active, XmlPlace::Attribute);
    xml.push_str("\" Type=\"ConfigurationManager\" Material=\"");
    dropped |= push_xml(&mut xml, nodes::MATERIAL.name, XmlPlace::Attribute);
    xml.push_str("\"/>");
    for record in &records {
        xml.push('<');
        xml.push_str(record.tag);
        xml.push_str(" id=\"");
        xml.push_str(&record.id.to_string());
        xml.push_str("\" Name=\"");
        dropped |= push_xml(&mut xml, record.name, XmlPlace::Attribute);
        xml.push('"');
        if !record.label.is_empty() {
            xml.push_str(" Type=\"");
            dropped |= push_xml(&mut xml, record.label, XmlPlace::Attribute);
            xml.push('"');
        }
        if record.dissectable {
            xml.push_str(" Dissectable=\"true\"");
        }
        if record.dimensions.is_empty() {
            xml.push_str("/>");
            continue;
        }
        xml.push('>');
        for (name, text) in &record.dimensions {
            xml.push_str("<Dimension Name=\"");
            dropped |= push_xml(&mut xml, name, XmlPlace::Attribute);
            xml.push_str("\">");
            dropped |= push_xml(&mut xml, text, XmlPlace::Content);
            xml.push_str("</Dimension>");
        }
        xml.push_str("</");
        xml.push_str(record.tag);
        xml.push('>');
    }
    xml.push_str("</Keywords>");
    let mut payload = vec![KEYWORDS_LEAD];
    payload.extend_from_slice(xml.as_bytes());
    (payload, dropped)
}

fn millimetres(metres: f64) -> String {
    (metres * NATIVE_TO_IR).to_string()
}

/// The text of a dimension, whose sign states what it measures.
fn display(dimension: &Dimension) -> String {
    let sign = if dimension.code == SketchRelationKind::Radius.native_code() {
        "R"
    } else if dimension.code == SketchRelationKind::Diameter.native_code() {
        Mark::Diameter.tokens()[0]
    } else {
        ""
    };
    format!("{sign}{}", millimetres(dimension.value))
}

/// `swXmlContents/Features`: the `swSolidWorks` document listing the file,
/// its model and its configuration. The `swVersion` attribute is left out:
/// the writer's synthesis catalog is `sldprt:unknown`, which declares none.
pub(super) fn features(facts: &Facts<'_>) -> (Vec<u8>, bool) {
    let path = format!("{}.SLDPRT", facts.name);
    let mut xml = String::from(XML_DECLARATION);
    let mut dropped = false;
    xml.push_str("<swSolidWorks xmlns=\"");
    xml.push_str(FEATURES_NAMESPACE);
    xml.push_str("\" swObjCount=\"3\"><swHeader swObjCount=\"1\"><swFile id=\"3\" swDocType=\"PART\" swCreationTime=\"");
    xml.push_str(&TIME_STAMP.to_string());
    xml.push_str("\" swPath=\"");
    dropped |= push_xml(&mut xml, &path, XmlPlace::Attribute);
    xml.push_str("\"/></swHeader><swModelList swObjCount=\"1\"><swModel id=\"2\" swName=\"");
    dropped |= push_xml(&mut xml, &path, XmlPlace::Attribute);
    xml.push_str("\" swConfigurationName=\"");
    dropped |= push_xml(&mut xml, facts.active, XmlPlace::Attribute);
    xml.push_str("\" swConfigurationId=\"0\" swLastModifiedStamp=\"1\" swConfigurationFlags=\"0\" swFileRef=\"3\"/></swModelList><swConfigurationList swObjCount=\"1\"><swConfiguration id=\"1\" swName=\"");
    dropped |= push_xml(&mut xml, facts.active, XmlPlace::Attribute);
    xml.push_str("\" swID=\"0\" swReference=\"");
    dropped |= push_xml(&mut xml, facts.name, XmlPlace::Attribute);
    xml.push_str("\" swMostRecentConfiguration=\"YES\" swConfigurationNeedsUpdate=\"NO\" swModelRef=\"2\"/></swConfigurationList><swExtFeatureList swObjCount=\"0\"/></swSolidWorks>");
    (xml.into_bytes(), dropped)
}

pub(super) fn view_orientations() -> Vec<u8> {
    b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<VIEWS/>\n".to_vec()
}

/// `Contents/CnfgObjs` of a part with no configuration objects: u32 `0` and
/// an empty `CString`.
pub(super) fn configuration_objects() -> Vec<u8> {
    [&[0; 4][..], &cadmpeg_core::mfc_string::EMPTY].concat()
}
