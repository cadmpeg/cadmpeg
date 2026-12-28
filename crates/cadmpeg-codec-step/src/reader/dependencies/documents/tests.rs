// SPDX-License-Identifier: Apache-2.0
//! Document links of product definitions.

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

use crate::loss::StepLossCode;
use crate::test_support::exchange::{decode_inline, decode_source};
use crate::test_support::external_part::assembly;
use crate::test_support::validated_part::{part, PartBody};
use crate::test_support::{assert_valid, retains_record_number};

/// A file linked to the component by an applied document reference.
const REFERENCE: &str = "#100=DOCUMENT_TYPE('geometry');
#101=DOCUMENT_FILE('ref-id','',$,#100,'',$);
#102=APPLIED_DOCUMENT_REFERENCE(#101,'',(#32));
";

/// A file linked to the shape representation of the component.
const DEFINITION: &str = "#110=DOCUMENT_TYPE('geometry');
#111=DOCUMENT_FILE('def-id','',$,#110,'',$);
#112=PROPERTY_DEFINITION('external definition',$,#111);
#113=PROPERTY_DEFINITION_REPRESENTATION(#112,#35);
";

/// A document product with one file, linked to the component by its version.
const EQUIVALENCE: &str = "#120=DOCUMENT_TYPE('geometry');
#121=DOCUMENT_FILE('master-file','',$,#120,'',$);
#122=PRODUCT('master-number','master-name','',(#2));
#123=PRODUCT_DEFINITION_FORMATION('master-version','',#122);
#124=PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS('design','',#123,#3,(#121));
#125=DOCUMENT_TYPE('configuration controlled document version');
#126=DOCUMENT('','',$,#125);
#127=DOCUMENT_PRODUCT_EQUIVALENCE('equivalence',$,#126,#123);
#128=APPLIED_DOCUMENT_REFERENCE(#126,'',(#32));
";

fn component(ir: &CadIr) -> &ProductDefinition {
    ir.model
        .product_definitions
        .iter()
        .find(|definition| definition.part_number.as_deref() == Some("C"))
        .expect("the component")
}

fn external(ir: &CadIr) -> Option<ExternalDocument> {
    match &component(ir).storage {
        Storage::External(document) => Some(document.clone()),
        _ => None,
    }
}

fn external_path(ir: &CadIr) -> Option<String> {
    Some(external(ir)?.path?.to_string())
}

fn decode_assembly(links: &str) -> DecodeResult {
    let result = decode_inline(&assembly(links));
    assert_valid(result.ir());
    result
}

fn charges(result: &DecodeResult, code: StepLossCode) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .count()
}

/// The values of each `document_reference` attribute of `definition`.
fn references(ir: &CadIr, definition: &ProductDefinition) -> Vec<Vec<Option<String>>> {
    let target = AttributeTarget::ProductDefinition(definition.id.clone()).into();
    ir.model
        .attributes
        .iter()
        .filter(|attribute| attribute.name == "document_reference" && attribute.target == target)
        .map(|attribute| {
            attribute
                .values
                .iter()
                .map(|value| {
                    value.as_ref().map(|value| match value {
                        AttributeValue::String(text) => text.clone(),
                        other => panic!("a text value, not {other:?}"),
                    })
                })
                .collect()
        })
        .collect()
}

#[test]
fn the_file_of_a_part_is_chosen_by_the_kind_of_its_link() {
    let role = "#103=OBJECT_ROLE('informative',$);\n#104=ROLE_ASSOCIATION(#103,#102);\n";
    for (case, links, path) in [
        ("no link", String::new(), None),
        ("reference", REFERENCE.to_owned(), Some("ref-id")),
        ("definition", DEFINITION.to_owned(), Some("def-id")),
        ("equivalence", EQUIVALENCE.to_owned(), Some("master-file")),
        (
            "definition before reference",
            [REFERENCE, DEFINITION].concat(),
            Some("def-id"),
        ),
        (
            "reference before equivalence",
            [EQUIVALENCE, REFERENCE].concat(),
            Some("ref-id"),
        ),
        ("informative", [REFERENCE, role].concat(), None),
        (
            "equivalence beside informative",
            [REFERENCE, role, EQUIVALENCE].concat(),
            Some("master-file"),
        ),
        (
            "drawing",
            REFERENCE.replace("'geometry'", "'Drawing'"),
            None,
        ),
        (
            "specification",
            REFERENCE.replace("'geometry'", "'product specification'"),
            None,
        ),
        (
            "hardcopy",
            format!("{REFERENCE}#103=DOCUMENT_REPRESENTATION_TYPE('physical',#101);\n"),
            None,
        ),
        (
            "document that is no file",
            REFERENCE.replace(
                "DOCUMENT_FILE('ref-id','',$,#100,'',$)",
                "DOCUMENT('ref-id','',$,#100)",
            ),
            None,
        ),
        (
            "document of the product",
            REFERENCE.replace("(#32)", "(#30)"),
            None,
        ),
    ] {
        let result = decode_assembly(&links);
        let ir = result.ir();
        assert_eq!(external_path(ir).as_deref(), path, "{case}");
        if path.is_none() {
            assert_eq!(component(ir).storage, Storage::Embedded, "{case}");
            let links = usize::from(!links.is_empty());
            assert_eq!(references(ir, component(ir)).len(), links, "{case}");
        }
    }
}

#[test]
fn a_document_product_gives_its_version_to_the_link() {
    let result = decode_assembly(EQUIVALENCE);
    let document = external(result.ir()).expect("an external part");
    assert_eq!(
        document.version.map(|version| version.to_string()),
        Some("master-version".to_owned())
    );
}

#[test]
fn the_path_is_read_from_the_file_name_and_its_source() {
    for (name, source, id, path, own_id) in [
        ("child.stp", "''", "child.stp", "child.stp", None),
        (
            "child.stp",
            "IDENTIFIER('')",
            "4711",
            "child.stp",
            Some("4711"),
        ),
        (
            "child.stp",
            "'./parts/'",
            "child.stp",
            "./parts/child.stp",
            None,
        ),
        ("child.stp", "'parts'", "", "parts/child.stp", None),
        (
            "child.stp",
            "'..\\\\parts'",
            "",
            "..\\parts\\child.stp",
            None,
        ),
        (
            "child.stp",
            "'parts/child.stp'",
            "",
            "parts/child.stp",
            None,
        ),
        ("/data/child.stp", "'parts/'", "", "/data/child.stp", None),
        (
            "",
            "'parts/child.stp'",
            "4711",
            "parts/child.stp",
            Some("4711"),
        ),
        ("", "''", "child.stp", "child.stp", None),
        ("/NULL", "'/NULL'", "child.stp", "child.stp", None),
    ] {
        let result = decode_assembly(&format!(
            "#100=DOCUMENT_TYPE('');
#101=DOCUMENT_FILE('{id}','',$,#100,'',$);
#102=APPLIED_DOCUMENT_REFERENCE(#101,'',(#32));
#103=EXTERNAL_SOURCE({source});
#104=IDENTIFICATION_ROLE('external document id and location',$);
#105=APPLIED_EXTERNAL_IDENTIFICATION_ASSIGNMENT('{name}',#104,#103,(#101));
"
        ));
        let mut expected = ExternalDocument::path(path);
        expected.document_id = own_id.and_then(|id| ExternalDocument::document_id(id).document_id);
        assert_eq!(
            external(result.ir()),
            Some(expected),
            "{name} {source} {id}"
        );
    }
}

#[test]
fn a_link_with_no_file_name_leaves_the_part_embedded() {
    let result = decode_assembly(&REFERENCE.replace("'ref-id'", "''"));
    assert_eq!(component(result.ir()).storage, Storage::Embedded);
}

#[test]
fn a_document_beside_the_part_file_is_an_attribute_of_the_part() {
    let result = decode_assembly(&format!(
        "{DEFINITION}#130=DOCUMENT_TYPE('drawing');
#131=DOCUMENT_FILE('D-7','sheet one','the drawing',#130,'',$);
#132=APPLIED_DOCUMENT_REFERENCE(#131,'vault',(#32));
#133=OBJECT_ROLE('informative',$);
#134=ROLE_ASSOCIATION(#133,#132);
#135=DOCUMENT_REPRESENTATION_TYPE('digital',#131);
#136=IDENTIFICATION_ROLE('version',$);
#137=APPLIED_IDENTIFICATION_ASSIGNMENT('B',#136,(#131));
#138=EXTERNAL_SOURCE('drawings/');
#139=IDENTIFICATION_ROLE('external document id and location',$);
#140=APPLIED_EXTERNAL_IDENTIFICATION_ASSIGNMENT('sheet.pdf',#139,#138,(#131));
"
    ));
    let ir = result.ir();
    assert_eq!(external_path(ir).as_deref(), Some("def-id"));
    let values = [
        "D-7",
        "sheet one",
        "the drawing",
        "drawing",
        "digital",
        "drawings/sheet.pdf",
        "B",
        "vault",
        "informative",
    ]
    .map(|value| Some(value.to_owned()));
    assert_eq!(references(ir, component(ir)), [values.to_vec()]);
}

#[test]
fn a_part_with_components_keeps_them_and_reports_its_link() {
    let result = decode_assembly(&REFERENCE.replace("(#32)", "(#12)"));
    let ir = result.ir();
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .expect("the assembly");
    assert_eq!(root.occurrences.len(), 2);
    assert_eq!(references(ir, root).len(), 1);
    let losses = &result.report().losses;
    assert!(losses.iter().any(|loss| {
        loss.code == StepLossCode::ExternalLinkBesideComponents.kind()
            && loss.message.contains("'ref-id'")
    }));
}

#[test]
fn a_part_with_a_body_keeps_it_and_its_link() {
    let body = part(&[PartBody::Solid {
        min: [0.0; 3],
        max: [10.0; 3],
    }]);
    let result = decode_inline(&format!(
        "{}#9000=DOCUMENT_TYPE('geometry');
#9001=DOCUMENT_FILE('native.prt','',$,#9000,'',$);
#9002=APPLIED_DOCUMENT_REFERENCE(#9001,'',(#6));
",
        body.records
    ));
    let ir = result.ir();
    assert_valid(ir);
    let [part] = ir.model.product_definitions.as_slice() else {
        panic!("one part: {:#?}", ir.model.product_definitions);
    };
    assert!(part.is_root());
    assert_eq!(part.bodies.len(), 1);
    assert_eq!(references(ir, part)[0][0].as_deref(), Some("native.prt"));
}

#[test]
fn a_lone_external_part_is_a_component_of_the_document() {
    let result = decode_inline(
        "#1=APPLICATION_CONTEXT('mechanical design');
#2=PRODUCT_CONTEXT('',#1,'mechanical');
#3=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#30=PRODUCT('C','component','',(#2));
#31=PRODUCT_DEFINITION_FORMATION('','',#30);
#32=PRODUCT_DEFINITION('design','',#31,#3);
#100=DOCUMENT_TYPE('geometry');
#101=DOCUMENT_FILE('child.stp','',$,#100,'',$);
#102=APPLIED_DOCUMENT_REFERENCE(#101,(#32));",
    );
    let ir = result.ir();
    assert_valid(ir);
    assert_eq!(external(ir), Some(ExternalDocument::path("child.stp")));
    let [occurrence] = ir.model.occurrences.as_slice() else {
        panic!("one occurrence: {:#?}", ir.model.occurrences);
    };
    assert_eq!(occurrence.prototype, component(ir).id);
    assert!(ir.model.product_definitions.iter().any(
        |definition| definition.is_root() && definition.occurrences == [occurrence.id.clone()]
    ));
}

#[test]
fn an_external_part_is_not_reported_as_a_part_without_a_body() {
    let without = |links: &str| charges(&decode_assembly(links), StepLossCode::DecodeWarning);
    assert_eq!(without(""), 1);
    assert_eq!(without(REFERENCE), 0);
}

#[test]
fn complex_document_records_state_an_external_part() {
    let result = decode_assembly(
        "#100=DOCUMENT_TYPE('geometry');
#101=(CHARACTERIZED_OBJECT('',$) DOCUMENT('4711','',$,#100) DOCUMENT_FILE());
#102=(APPLIED_DOCUMENT_REFERENCE((#32)) DOCUMENT_REFERENCE(#101,''));
#103=EXTERNAL_SOURCE('parts/');
#104=IDENTIFICATION_ROLE('external document id and location',$);
#105=(APPLIED_EXTERNAL_IDENTIFICATION_ASSIGNMENT((#101)) EXTERNAL_IDENTIFICATION_ASSIGNMENT(#103) IDENTIFICATION_ASSIGNMENT('child.stp',#104));
#106=IDENTIFICATION_ROLE('version',$);
#107=(APPLIED_IDENTIFICATION_ASSIGNMENT((#101)) IDENTIFICATION_ASSIGNMENT('3',#106));
",
    );
    let mut expected = ExternalDocument::path("parts/child.stp");
    expected.document_id = ExternalDocument::document_id("4711").document_id;
    expected.version = ExternalDocument::path("3").path;
    assert_eq!(external(result.ir()), Some(expected));
}

/// The texts of a record, but for the words that name the use of the record.
fn stated_texts(record: &str) -> Vec<&str> {
    const WORDS: [&str; 8] = [
        "geometry",
        "digital",
        "mandatory",
        "version",
        "equivalence",
        "configuration controlled document version",
        "external definition",
        "external document id and location",
    ];
    record
        .split('\'')
        .skip(1)
        .step_by(2)
        .filter(|text| !text.is_empty() && !WORDS.contains(text))
        .collect()
}

#[test]
fn each_document_record_has_a_carrier_or_a_loss() {
    let location = "#140=EXTERNAL_SOURCE('folder-text');
#141=IDENTIFICATION_ROLE('external document id and location',$);
#142=APPLIED_EXTERNAL_IDENTIFICATION_ASSIGNMENT('name-text',#141,#140,(#101));
#143=IDENTIFICATION_ROLE('version',$);
#144=APPLIED_IDENTIFICATION_ASSIGNMENT('version-text',#143,(#101));
#145=DOCUMENT_REPRESENTATION_TYPE('digital',#101);
#146=OBJECT_ROLE('mandatory',$);
#147=ROLE_ASSOCIATION(#146,#102);
";
    let described = REFERENCE
        .replace("'ref-id','',$", "'ref-id','name-of-file','text-of-file'")
        .replace("'geometry'", "'type-text'")
        .replace("(#101,'',", "(#101,'source-text',");
    let cases = [
        [REFERENCE, location].concat(),
        [&described, location].concat(),
        [&described, location].concat().replace("(#32)", "(#12)"),
        [&described, location].concat().replace("(#32)", "(#3)"),
        [&described, location]
            .concat()
            .replace("(#32)", "(#32,#40)"),
        [REFERENCE, location]
            .concat()
            .replace("location',$)", "location','role-text')")
            .replace("'mandatory',$", "'role-name','role-note'"),
        [REFERENCE, location]
            .concat()
            .replace("'external document id and location'", "'URL'")
            .replace("'name-text'", "'/data/name-text'"),
        [
            REFERENCE,
            location,
            "#150=DOCUMENT_FILE('spare-id','',$,#100,'',$);\n",
        ]
        .concat()
        .replace("(#101));", "(#101,#150));"),
        [REFERENCE, DEFINITION, EQUIVALENCE, location].concat(),
        EQUIVALENCE.to_owned(),
        EQUIVALENCE.replace("DOCUMENT('','',$", "DOCUMENT('master-id','',$"),
        EQUIVALENCE.replace(",(#121)", ",()"),
        EQUIVALENCE
            .replace("'equivalence',$", "'equal-name','equal-text'")
            .replace(
                "'configuration controlled document version'",
                "'stand-in-type'",
            ),
        DEFINITION.replace("definition',$", "definition','property-text'"),
        "#160=EXTERNAL_SOURCE('library-text');
#161=EXTERNALLY_DEFINED_ITEM('item-text',#160);
"
        .to_owned(),
        "#160=DOCUMENT_TYPE('type-text');\n#161=DOCUMENT_FILE('spare-id','',$,#160,'',$);\n"
            .to_owned(),
    ];
    for links in cases {
        let result = decode_assembly(&links);
        let ir = result.ir();
        let mut carriers = format!(
            "{:?}{:?}",
            ir.model.product_definitions, ir.model.attributes
        );
        for loss in &result.report().losses {
            carriers.push_str(&loss.message);
        }
        for record in links.lines().filter(|line| !line.contains("=PRODUCT")) {
            let number = record[1..record.find('=').expect("a record")]
                .parse()
                .expect("a record number");
            if retains_record_number(ir, number) {
                continue;
            }
            for text in stated_texts(record) {
                assert!(carriers.contains(text), "'{text}' of {record}\nin\n{links}");
            }
        }
    }
}

#[test]
fn a_document_of_a_definition_context_gives_no_external_part() {
    let result = decode_source(include_bytes!(
        "../../../../tests/fixtures/ap242_external_documents.p21"
    ));
    assert!(!result
        .ir()
        .model
        .product_definitions
        .iter()
        .any(|definition| matches!(definition.storage, Storage::External(_))));
    let losses = &result.report().losses;
    for text in ["SPEC-42", "fastener-table"] {
        assert!(losses.iter().any(|loss| {
            loss.code == StepLossCode::DocumentLinkNotRepresented.kind()
                && loss.message.contains(text)
        }));
    }
}
