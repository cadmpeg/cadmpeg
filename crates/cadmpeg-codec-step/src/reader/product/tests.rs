// SPDX-License-Identifier: Apache-2.0
//! STEP product, occurrence, and assembly tests.

#![allow(clippy::default_trait_access)]

mod assembly_bodies;
mod occurrence_limits;

use cadmpeg_test_support::EditableDecodeResult;

use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::products::{self, Occurrence, ProductDefinition};
use cadmpeg_ir::CadIr;

use crate::loss::StepLossCode;
use crate::test_support::exchange::{
    decode_inline, decode_patched, decode_source, export, product_chain, written_record,
    written_step,
};
use crate::test_support::external_part::assembly;
use crate::test_support::{assert_valid, reports_loss, retains_record_number};
use crate::StepSchema;

fn owned_by_root(ir: &CadIr, occurrence: &Occurrence) -> bool {
    products::owner(&ir.model.product_definitions, &occurrence.id)
        .is_some_and(ProductDefinition::is_root)
}

#[track_caller]
fn occurrence_named<'a>(ir: &'a CadIr, name: &str) -> &'a Occurrence {
    ir.model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing occurrence {name:?}"))
}

const PRODUCT_STRING_LIMIT_SOURCE: &[u8] = b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#1=APPLICATION_CONTEXT('mechanical design');#2=PRODUCT_CONTEXT('',#1,'mechanical');#3=PRODUCT('P','Part name','',(#2));#4=PRODUCT_DEFINITION_FORMATION('','',#3);#5=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');#6=PRODUCT_DEFINITION('part','Description',#4,#5);#7=PRODUCT('C','Child name','',(#2));#8=PRODUCT_DEFINITION_FORMATION('','',#7);#9=PRODUCT_DEFINITION('child','',#8,#5);#10=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u','Child instance','',#6,#9,$);ENDSEC;END-ISO-10303-21;";

#[test]
fn the_relating_definition_of_a_usage_is_an_assembly() {
    use cadmpeg_ir::products::ProductDefinitionKind;

    let decoded = decode_source(PRODUCT_STRING_LIMIT_SOURCE);
    let definitions = &decoded.ir().model.product_definitions;
    let kinds = ["P", "C"].map(|number| {
        definitions
            .iter()
            .find(|definition| definition.part_number.as_deref() == Some(number))
            .expect("the definition of the product")
            .kind
    });
    assert_eq!(
        kinds,
        [
            Some(ProductDefinitionKind::Assembly),
            Some(ProductDefinitionKind::Part)
        ]
    );
}

#[test]
fn product_descriptions_transfer_from_product_and_definition() {
    let decoded = decode_inline(
        "#1=APPLICATION_CONTEXT('mechanical design');
#2=PRODUCT_CONTEXT('',#1,'mechanical');
#3=PRODUCT('P','Part','Product description',(#2));
#4=PRODUCT_DEFINITION_FORMATION('','',#3);
#5=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#6=PRODUCT_DEFINITION('part','Definition description',#4,#5);
#7=PRODUCT('Q','Second part','',(#2));
#8=PRODUCT_DEFINITION_FORMATION('','',#7);
#9=PRODUCT_DEFINITION('second','Fallback description',#8,#5);",
    );
    let descriptions = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .filter(|product| !product.is_root())
        .map(|product| product.description.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(
        descriptions,
        [Some("Product description"), Some("Fallback description")]
    );

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.model.product_definitions = vec![cadmpeg_ir::products::ProductDefinition {
        id: "test:model:product#described"
            .try_into()
            .expect("valid identity"),
        kind: Some(cadmpeg_ir::products::ProductDefinitionKind::Part),
        source_name: Some("Described part".into()),
        label: Some("Described part".into()),
        description: Some("Round-tripped description".into()),
        part_number: Some("DESCRIBED".into()),
        title: None,
        bom_properties: std::collections::BTreeMap::new(),
        generated_from: None,
        bodies: vec![ir.geometry.bodies[0].id.clone()],
        native_ref: None,
        storage: cadmpeg_ir::products::Storage::Embedded,
        occurrences: Vec::new(),
        instance_bodies: Vec::new(),
        representations: None,
        default_representation: None,
        units: None,
        general_tolerance: None,
        unstated: None,
        active: None,
    }];
    let output = written_step(&ir, StepSchema::Ap242Edition3).0;
    let roundtrip = decode_source(output);
    assert_eq!(
        roundtrip.ir().model.product_definitions[0]
            .description
            .as_deref(),
        Some("Round-tripped description")
    );
}

#[test]
fn product_definition_views_keep_distinct_prototypes_and_metadata() {
    let result = decode_inline(
        "#1=APPLICATION_CONTEXT('mechanical design');
#2=PRODUCT_CONTEXT('',#1,'mechanical');
#3=PRODUCT('P','Part','Product description',(#2));
#4=PRODUCT_DEFINITION_FORMATION('v1','',#3);
#5=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#6=PRODUCT_DEFINITION('design view','Design view description',#4,#5);
#7=PRODUCT_DEFINITION_FORMATION('v2','',#3);
#8=PRODUCT_DEFINITION('manufacturing view','Manufacturing view description',#7,#5);",
    );

    let model = &result.ir().model;
    let (roots, views): (Vec<_>, Vec<_>) = model
        .product_definitions
        .iter()
        .partition(|definition| definition.is_root());
    assert_eq!(roots.len(), 1);
    assert_eq!(
        views
            .iter()
            .map(|definition| definition.description.as_deref())
            .collect::<Vec<_>>(),
        [
            Some("Design view description"),
            Some("Manufacturing view description")
        ]
    );
    assert_eq!(model.occurrences.len(), 2);
    assert_eq!(
        roots[0].occurrences,
        model
            .occurrences
            .iter()
            .map(|occurrence| occurrence.id.clone())
            .collect::<Vec<_>>()
    );
    let prototypes = model
        .occurrences
        .iter()
        .map(|occurrence| occurrence.prototype.clone())
        .collect::<Vec<_>>();
    assert_ne!(prototypes[0], prototypes[1]);
    assert!(prototypes
        .iter()
        .all(|id| id.as_str().contains("-definition-")));
    assert_valid(result.ir());
}

#[test]
pub(crate) fn decode_builds_product_occurrences_with_relative_placement() {
    let bytes = include_bytes!("../../../tests/fixtures/ap242_assembly.p21");
    let result = decode_source(bytes);

    assert_eq!(result.ir().model.product_definitions.len(), 2);
    assert_eq!(result.ir().model.occurrences.len(), 1);
    let child = result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Placed child"))
        .unwrap();
    assert!(owned_by_root(result.ir(), child));
    assert_eq!(child.transform.unwrap().rows()[0][3], 25.0);
    assert_eq!(child.transform.unwrap().rows()[1][3], 0.0);
    assert_eq!(child.transform.unwrap().rows()[2][3], 0.0);
    assert_valid(result.ir());

    let output = written_step(result.ir(), StepSchema::Ap242Edition3).0;
    let roundtrip = decode_source(output);
    assert_eq!(roundtrip.ir().model.product_definitions.len(), 2);
    assert_eq!(roundtrip.ir().model.occurrences.len(), 1);
    let child = roundtrip
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Placed child"))
        .expect("round-tripped child occurrence");
    assert!(owned_by_root(roundtrip.ir(), child));
    assert_eq!(child.transform.unwrap().rows()[0][3], 25.0);
}

fn charges(result: &cadmpeg_ir::codec::DecodeResult, code: StepLossCode) -> bool {
    let kind = code.kind();
    result.report().losses.iter().any(|loss| loss.code == kind)
}

/// The x translation of the occurrence "Placed child", whose placement resolves.
#[track_caller]
fn stated_child_x(result: &cadmpeg_ir::codec::DecodeResult) -> f64 {
    assert!(!charges(result, StepLossCode::NauoPlacementUnresolved));
    occurrence_named(result.ir(), "Placed child")
        .transform
        .expect("a placement")
        .rows()[0][3]
}

const PS02_CHILD_TO_PARENT: &str = include_str!("tests/data/ps02_child_to_parent_transform.p21");
const PS02_PARENT_TO_CHILD: &str = include_str!("tests/data/ps02_parent_to_child_transform.p21");

/// `rep_1` takes `transform_item_1` and `rep_2` takes `transform_item_2`, except
/// where items are crossed and one item is the identity, where the other item
/// is taken as the pose of the component in the assembly. Item #34 is the
/// identity and item #35 is at x = 25; the child lists #34 and the root lists
/// #35.
#[test]
fn ps02_item_defined_transform_items_follow_relationship_endpoint_contexts() {
    let positional = "ITEM_DEFINED_TRANSFORMATION('','',#34,#35)";
    let reversed = "ITEM_DEFINED_TRANSFORMATION('','',#35,#34)";
    for (source, items, expected, crossed) in [
        (PS02_CHILD_TO_PARENT, positional, 25.0, false),
        (PS02_CHILD_TO_PARENT, reversed, 25.0, true),
        (PS02_PARENT_TO_CHILD, reversed, 25.0, false),
        (PS02_PARENT_TO_CHILD, positional, 25.0, true),
    ] {
        let result = decode_patched(source, &[(positional, items)], "");
        assert_eq!(stated_child_x(&result), expected);
        assert_eq!(
            charges(&result, StepLossCode::OccurrencePlacementInferred),
            crossed,
            "{expected}"
        );
    }
}

/// The items are crossed only where each representation lists the item of the
/// other one alone, and the reading matters only where the two items differ.
#[test]
fn ps02_items_that_no_reading_reverses_charge_no_loss() {
    let root = "SHAPE_REPRESENTATION('root shape',(#35),#21)";
    let child = "SHAPE_REPRESENTATION('child shape',(#34),#21)";
    for (root_items, child_items, target, expected) in [
        ("()", "()", "25.", -25.0),
        ("(#34,#35)", "()", "25.", -25.0),
        ("(#35)", "()", "25.", -25.0),
        ("(#35)", "(#34,#35)", "25.", -25.0),
        ("(#34,#35)", "(#34)", "25.", -25.0),
        ("()", "(#34)", "25.", -25.0),
        ("(#35)", "(#34)", "0.", 0.0),
    ] {
        let result = decode_patched(
            PS02_PARENT_TO_CHILD,
            &[
                (
                    root,
                    &format!("SHAPE_REPRESENTATION('root shape',{root_items},#21)"),
                ),
                (
                    child,
                    &format!("SHAPE_REPRESENTATION('child shape',{child_items},#21)"),
                ),
                (
                    "CARTESIAN_POINT('',(25.,0.,0.))",
                    &format!("CARTESIAN_POINT('',({target},0.,0.))"),
                ),
            ],
            "",
        );
        assert_eq!(stated_child_x(&result), expected);
        assert!(
            !charges(&result, StepLossCode::OccurrencePlacementInferred),
            "root {root_items}, child {child_items}"
        );
    }
}

const ASSEMBLY: &str = include_str!("../../../tests/fixtures/ap242_assembly.p21");

/// `ASSEMBLY` with the placement relation between `ends`, and `records` added.
fn decode_related(ends: &str, records: &str) -> cadmpeg_ir::codec::DecodeResult {
    decode_patched(
        ASSEMBLY,
        &[(
            "REPRESENTATION_RELATIONSHIP('','',#23,#22)",
            &format!("REPRESENTATION_RELATIONSHIP('','',{ends})"),
        )],
        records,
    )
}

/// ISO 10303-43: elements of representations with one context are related. The
/// child's own representation is #23 and the root's is #22, both in #21.
#[test]
fn an_occurrence_relation_reaches_a_definition_through_plain_shape_relationships() {
    for (case, ends, records) in [
        (
            "child",
            "#40,#22",
            "#40=SHAPE_REPRESENTATION('',(),#21);
#41=SHAPE_REPRESENTATION_RELATIONSHIP('','',#23,#40);",
        ),
        (
            "parent, two links",
            "#23,#40",
            "#40=SHAPE_REPRESENTATION('',(),#21);
#41=SHAPE_REPRESENTATION_RELATIONSHIP('','',#42,#40);
#42=SHAPE_REPRESENTATION('',(),#21);
#43=SHAPE_REPRESENTATION_RELATIONSHIP('','',#42,#22);",
        ),
        (
            "both",
            "#40,#42",
            "#40=SHAPE_REPRESENTATION('',(),#21);
#41=SHAPE_REPRESENTATION_RELATIONSHIP('','',#23,#40);
#42=SHAPE_REPRESENTATION('',(),#21);
#43=SHAPE_REPRESENTATION_RELATIONSHIP('','',#42,#22);",
        ),
    ] {
        let result = decode_related(ends, records);
        assert_eq!(stated_child_x(&result), 25.0, "{case}");
        assert!(
            !charges(&result, StepLossCode::OccurrencePlacementInferred),
            "{case}"
        );
    }
}

/// One end lists the pose #35 and the other end the origin #34, each the item of
/// the opposite position. `rep_1` is the parent and takes `transform_item_1`.
#[test]
fn crossed_items_of_an_end_that_stands_for_a_definition_follow_the_endpoint_order() {
    const CHILD_STAND_IN: &str = "#40=SHAPE_REPRESENTATION('',(#35),#21);
#41=SHAPE_REPRESENTATION_RELATIONSHIP('','',#40,#23);";
    const PARENT_STAND_IN: &str = "#42=SHAPE_REPRESENTATION('',(#34),#21);
#43=SHAPE_REPRESENTATION_RELATIONSHIP('','',#22,#42);";
    for (case, ends, records) in [
        ("child", "#22,#40", CHILD_STAND_IN.to_owned()),
        ("parent", "#42,#23", PARENT_STAND_IN.to_owned()),
        (
            "both",
            "#42,#40",
            format!("{CHILD_STAND_IN}\n{PARENT_STAND_IN}"),
        ),
    ] {
        let result = decode_patched(
            ASSEMBLY,
            &[
                (
                    "REPRESENTATION_RELATIONSHIP('','',#23,#22)",
                    &format!("REPRESENTATION_RELATIONSHIP('','',{ends})"),
                ),
                (
                    "ITEM_DEFINED_TRANSFORMATION('','',#34,#35)",
                    "ITEM_DEFINED_TRANSFORMATION('','',#35,#34)",
                ),
                (
                    "SHAPE_REPRESENTATION('root shape',()",
                    "SHAPE_REPRESENTATION('root shape',(#34)",
                ),
                (
                    "SHAPE_REPRESENTATION('child shape',()",
                    "SHAPE_REPRESENTATION('child shape',(#35)",
                ),
            ],
            &records,
        );
        assert_eq!(stated_child_x(&result), 25.0, "{case}");
        assert!(
            charges(&result, StepLossCode::OccurrencePlacementInferred),
            "{case}"
        );
    }
}

/// #40 stands for the child, and its relation with the root states -25.
const STAND_IN_AT_MINUS_25: &str = "#40=SHAPE_REPRESENTATION('',(),#21);
#41=SHAPE_REPRESENTATION_RELATIONSHIP('','',#23,#40);
#50=ITEM_DEFINED_TRANSFORMATION('','',#35,#34);
#51=(REPRESENTATION_RELATIONSHIP('','',#40,#22) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#50) SHAPE_REPRESENTATION_RELATIONSHIP());
#52=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#51,#13);";

#[test]
fn a_relation_between_the_products_own_representations_precedes_one_through_a_link() {
    let equal = STAND_IN_AT_MINUS_25.replace("'',#35,#34)", "'',#34,#35)");
    for records in [STAND_IN_AT_MINUS_25, &equal] {
        let result = decode_patched(ASSEMBLY, &[], records);
        assert_eq!(stated_child_x(&result), 25.0, "{records}");
    }
}

/// #33 is a direction, so the direct relation has no transformation.
#[test]
fn a_relation_through_a_link_places_a_usage_whose_direct_relation_does_not_resolve() {
    let result = decode_patched(
        ASSEMBLY,
        &[(
            "ITEM_DEFINED_TRANSFORMATION('','',#34,#35)",
            "ITEM_DEFINED_TRANSFORMATION('','',#34,#33)",
        )],
        STAND_IN_AT_MINUS_25,
    );
    assert_eq!(stated_child_x(&result), -25.0);
}

/// The mapped item #39 that the usage owns puts the first child at 25.
#[test]
fn an_occurrence_owned_mapped_item_precedes_a_relation_through_a_link() {
    let result = decode_patched(
        include_str!("../../../tests/fixtures/ap242_occurrence_mapped_assembly.p21"),
        &[],
        "#60=SHAPE_REPRESENTATION('',(),#21);
#61=SHAPE_REPRESENTATION_RELATIONSHIP('','',#23,#60);
#62=ITEM_DEFINED_TRANSFORMATION('','',#36,#35);
#63=(REPRESENTATION_RELATIONSHIP('','',#60,#22) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#62) SHAPE_REPRESENTATION_RELATIONSHIP());
#64=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#63,#41);",
    );
    assert!(!charges(&result, StepLossCode::NauoPlacementUnresolved));
    let child = occurrence_named(result.ir(), "First child");
    assert_eq!(child.transform.expect("a placement").rows()[0][3], 25.0);
}

/// Two relations through links state two placements, and neither precedes.
#[test]
fn several_relations_through_links_keep_the_occurrence_without_a_placement() {
    let result = decode_related(
        "#42,#22",
        &format!(
            "{STAND_IN_AT_MINUS_25}
#42=SHAPE_REPRESENTATION('',(),#21);
#43=SHAPE_REPRESENTATION_RELATIONSHIP('','',#23,#42);"
        ),
    );
    assert_eq!(
        occurrence_named(result.ir(), "Placed child").transform,
        None
    );
    assert!(charges(&result, StepLossCode::NauoPlacementUnresolved));
}

/// The child occurs twice, once through #40 and once through its own
/// representation. The two relations place the usages and do not relate the
/// frames of #23 and #40.
#[test]
fn the_relation_of_another_usage_states_no_transformation_between_linked_representations() {
    let result = decode_related(
        "#40,#22",
        "#40=SHAPE_REPRESENTATION('',(),#21);
#41=SHAPE_REPRESENTATION_RELATIONSHIP('','',#23,#40);
#50=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ-2','Second child','',#6,#10,$);
#51=PRODUCT_DEFINITION_SHAPE('','',#50);
#52=ITEM_DEFINED_TRANSFORMATION('','',#35,#34);
#53=(REPRESENTATION_RELATIONSHIP('','',#23,#22) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#52) SHAPE_REPRESENTATION_RELATIONSHIP());
#54=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#53,#51);",
    );
    assert_eq!(stated_child_x(&result), 25.0);
    let second = occurrence_named(result.ir(), "Second child");
    assert_eq!(second.transform.expect("a placement").rows()[0][3], -25.0);
}

/// A plain relationship between two contexts states no relation of their
/// frames, so the placement holds under the assumption that they agree.
#[test]
fn an_occurrence_relation_through_another_context_is_assumed() {
    let result = decode_related(
        "#40,#22",
        "#39=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#20)) REPRESENTATION_CONTEXT('other','3D'));
#40=SHAPE_REPRESENTATION('',(),#39);
#41=SHAPE_REPRESENTATION_RELATIONSHIP('','',#23,#40);",
    );
    assert_eq!(stated_child_x(&result), 25.0);
    assert!(charges(&result, StepLossCode::OccurrencePlacementInferred));
}

/// The plain link #41 puts the child #23 and #40 in one frame, and a
/// relationship with the transformation #36 puts them 25 apart.
#[test]
fn a_transformation_between_linked_representations_leaves_the_placement_unresolved() {
    let placed = [
        (
            "a transformation beside the plain link",
            "#42=(REPRESENTATION_RELATIONSHIP('','',#23,#40) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#36) SHAPE_REPRESENTATION_RELATIONSHIP());",
        ),
        (
            "a transformation beside the plain link, in a relationship of no shape subtype",
            "#42=(REPRESENTATION_RELATIONSHIP('','',#23,#40) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#36));",
        ),
        (
            "a transformed path over a third representation beside the plain link",
            "#42=SHAPE_REPRESENTATION('',(),#21);
#43=(REPRESENTATION_RELATIONSHIP('','',#23,#42) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#36) SHAPE_REPRESENTATION_RELATIONSHIP());
#44=(REPRESENTATION_RELATIONSHIP('','',#42,#40) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#36) SHAPE_REPRESENTATION_RELATIONSHIP());",
        ),
        (
            "a second transformation between child and parent",
            "#42=(REPRESENTATION_RELATIONSHIP('','',#23,#22) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#36) SHAPE_REPRESENTATION_RELATIONSHIP());",
        ),
    ]
    .into_iter()
    .filter(|(_, records)| {
        let result = decode_related(
            "#40,#22",
            &format!(
                "#40=SHAPE_REPRESENTATION('',(),#21);
#41=SHAPE_REPRESENTATION_RELATIONSHIP('','',#23,#40);
{records}"
            ),
        );
        occurrence_named(result.ir(), "Placed child").transform.is_some()
            || !charges(&result, StepLossCode::NauoPlacementUnresolved)
    })
    .map(|(case, _)| case)
    .collect::<Vec<_>>();
    assert_eq!(placed, [""; 0]);
}

#[test]
fn an_occurrence_relation_without_one_path_to_a_definition_is_unresolved() {
    for (case, ends, records) in [
        (
            "no link",
            "#40,#22",
            "#40=SHAPE_REPRESENTATION('',(),#21);",
        ),
        (
            "a generic relationship",
            "#40,#22",
            "#40=SHAPE_REPRESENTATION('',(),#21);
#41=REPRESENTATION_RELATIONSHIP('','',#23,#40);",
        ),
        (
            "a transformation on the path",
            "#40,#22",
            "#40=SHAPE_REPRESENTATION('',(),#21);
#41=(REPRESENTATION_RELATIONSHIP('','',#23,#40) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#36) SHAPE_REPRESENTATION_RELATIONSHIP());",
        ),
        (
            "a cycle",
            "#40,#22",
            "#40=SHAPE_REPRESENTATION('',(),#21);
#41=SHAPE_REPRESENTATION_RELATIONSHIP('','',#23,#40);
#42=SHAPE_REPRESENTATION('',(),#21);
#43=SHAPE_REPRESENTATION_RELATIONSHIP('','',#40,#42);
#44=SHAPE_REPRESENTATION_RELATIONSHIP('','',#42,#23);",
        ),
        (
            "another product on the path",
            "#40,#22",
            "#40=SHAPE_REPRESENTATION('',(),#21);
#41=SHAPE_REPRESENTATION_RELATIONSHIP('','',#56,#40);
#43=SHAPE_REPRESENTATION_RELATIONSHIP('','',#23,#56);
#51=PRODUCT('OTHER','Other','',(#2));
#52=PRODUCT_DEFINITION_FORMATION('','',#51);
#53=PRODUCT_DEFINITION('other','',#52,#5);
#54=PRODUCT_DEFINITION_SHAPE('','',#53);
#55=SHAPE_DEFINITION_REPRESENTATION(#54,#56);
#56=SHAPE_REPRESENTATION('other',(),#21);",
        ),
        (
            "child and parent in one group",
            "#40,#22",
            "#40=SHAPE_REPRESENTATION('',(),#21);
#41=SHAPE_REPRESENTATION_RELATIONSHIP('','',#23,#40);
#43=SHAPE_REPRESENTATION_RELATIONSHIP('','',#40,#22);",
        ),
    ] {
        let result = decode_related(ends, records);
        assert_eq!(
            occurrence_named(result.ir(), "Placed child").transform,
            None,
            "{case}"
        );
        assert!(
            charges(&result, StepLossCode::NauoPlacementUnresolved),
            "{case}"
        );
    }
}

#[test]
fn occurrence_transform_accepts_cartesian_operator_endpoints() {
    let result = decode_patched(
        include_str!("../../../tests/fixtures/ap242_assembly.p21"),
        &[
            (
                "#34=AXIS2_PLACEMENT_3D('',#30,#32,#33);",
                "#34=CARTESIAN_TRANSFORMATION_OPERATOR_3D('',#33,$,#30,1.,#32);",
            ),
            (
                "#35=AXIS2_PLACEMENT_3D('',#31,#32,#33);",
                "#35=CARTESIAN_TRANSFORMATION_OPERATOR_3D('',#33,$,#31,1.,#32);",
            ),
        ],
        "",
    );

    let child = occurrence_named(result.ir(), "Placed child");
    assert_eq!(child.transform.unwrap().rows()[0][3], 25.0);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::NauoPlacementUnresolved.kind()));
}

#[test]
fn a_component_linked_to_an_external_file_is_an_external_definition() {
    use cadmpeg_ir::products::Storage;
    use cadmpeg_ir::ExternalDocument;

    let result = decode_inline(&assembly(
        "#2300=DOCUMENT_TYPE('');
#2301=DOCUMENT_FILE('child.stp','','',#2300,'',$);
#2302=APPLIED_DOCUMENT_REFERENCE(#2301,'',(#32));
#2304=EXTERNAL_SOURCE(IDENTIFIER(''));
#2305=APPLIED_EXTERNAL_IDENTIFICATION_ASSIGNMENT('child.stp',#2306,#2304,(#2301));
#2306=IDENTIFICATION_ROLE('external document id and location',$);
",
    ));
    let model = &result.ir().model;
    let component = model
        .product_definitions
        .iter()
        .find(|definition| definition.part_number.as_deref() == Some("C"))
        .expect("the component");
    assert_eq!(
        component.storage,
        Storage::External(ExternalDocument::path("child.stp"))
    );
    let mut placed = model
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.prototype == component.id)
        .map(|occurrence| {
            let rows = occurrence.transform.expect("a placement").rows();
            (occurrence.name.as_deref(), rows.map(|row| row[3]))
        })
        .collect::<Vec<_>>();
    placed.sort_by_key(|(name, _)| *name);
    assert_eq!(
        placed,
        [
            (Some("first"), [10.0, 0.0, 0.0, 1.0]),
            (Some("second"), [0.0, 20.0, 0.0, 1.0])
        ]
    );
    for number in [2300, 2301, 2302, 2304, 2305, 2306] {
        assert!(!retains_record_number(result.ir(), number), "#{number}");
    }
    assert_valid(result.ir());
}

#[test]
fn unresolved_occurrence_transform_is_reported_as_error() {
    let result = decode_inline(
        "#1=APPLICATION_CONTEXT('mechanical design');
#2=PRODUCT_CONTEXT('',#1,'mechanical');
#3=PRODUCT('P','parent','',(#2));
#4=PRODUCT_DEFINITION_FORMATION('','',#3);
#5=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#6=PRODUCT_DEFINITION('parent','',#4,#5);
#7=PRODUCT('C','child','',(#2));
#8=FINAL_SOLUTION('','',#7,'complete');
#9=PRODUCT_DEFINITION('child','',#8,#5);
#10=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u','child instance','',#6,#9,$);",
    );

    assert!(result.report().losses.iter().any(|loss| {
        loss.code == StepLossCode::NauoPlacementUnresolved.kind()
            && loss.severity == cadmpeg_ir::report::Severity::Error
            && loss.message.contains("NAUO #10")
    }));
}

#[track_caller]
fn assert_placement_left_opaque(
    input: &[u8],
    usage: u32,
    named: &[&str],
    opaque: [&str; 3],
) -> EditableDecodeResult {
    let result = EditableDecodeResult::from(decode_source(input));
    let usage = format!("#{usage}");
    assert!(
        !result
            .ir()
            .model
            .occurrences
            .iter()
            .any(|occurrence| occurrence.id.as_str().contains(&usage)),
        "ambiguous occurrence must not be admitted"
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()
            && loss.severity == cadmpeg_ir::report::Severity::Warning
            && loss.message.contains(&format!("NAUO {usage}"))
            && named.iter().all(|text| loss.message.contains(text))
            && loss.message.contains("no neutral occurrence was admitted")
            && loss.message.contains("remain opaque")
    }));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::NauoPlacementUnresolved.kind()));

    let unknowns = result.ir().native_unknowns("step").unwrap();
    let (stubs, unknown_ids): (std::collections::BTreeSet<_>, std::collections::BTreeSet<_>) =
        unknowns
            .iter()
            .map(|record| record.id.as_str())
            .partition(|id| id.starts_with("step:source:part#"));
    assert_eq!(stubs.len(), 1);
    assert_eq!(unknown_ids, std::collections::BTreeSet::from(opaque));
    for id in &unknown_ids {
        let retained = result
            .source_fidelity()
            .retained_record(id)
            .expect("ambiguous placement source record is retained");
        assert_eq!(
            retained.data(),
            Some(
                &input[usize::try_from(retained.offset()).expect("retained offset fits memory")
                    ..usize::try_from(retained.offset() + retained.byte_len())
                        .expect("retained end fits memory")]
            )
        );
    }
    result
}

#[test]
fn ps07_duplicate_context_placements_remain_opaque_in_any_order() {
    for input in [
        include_bytes!("tests/data/ps07_duplicate_context_placement_first.p21").as_slice(),
        include_bytes!("tests/data/ps07_duplicate_context_placement_reordered.p21").as_slice(),
    ] {
        let result = assert_placement_left_opaque(
            input,
            12,
            &["#38", "#43"],
            [
                "step:data:context_dependent_shape_representation#38",
                "step:data:context_dependent_shape_representation#43",
                "step:data:next_assembly_usage_occurrence#12",
            ],
        );
        assert_valid(result.ir());
    }
}

#[test]
fn ps08_mixed_placement_mechanisms_remain_opaque_in_any_order() {
    for input in [
        include_bytes!("tests/data/ps08_mixed_placement_mechanisms_first.p21").as_slice(),
        include_bytes!("tests/data/ps08_mixed_placement_mechanisms_reordered.p21").as_slice(),
    ] {
        let result = assert_placement_left_opaque(
            input,
            12,
            &[
                "resolved context-dependent and occurrence-owned mapped placements",
                "#43",
                "#54",
            ],
            [
                "step:data:context_dependent_shape_representation#54",
                "step:data:next_assembly_usage_occurrence#12",
                "step:data:shape_definition_representation#43",
            ],
        );
        assert_valid(result.ir());
    }
}

#[test]
pub(crate) fn decode_builds_occurrence_placement_from_mapped_item() {
    let bytes = include_bytes!("../../../tests/fixtures/ap242_mapped_assembly.p21");
    let result = decode_source(bytes);

    let child = result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Mapped child"))
        .unwrap();
    assert_eq!(child.transform.unwrap().rows()[0][3], 40.0);
    assert_eq!(child.transform.unwrap().rows()[1][3], 5.0);
    assert_valid(result.ir());
}

#[test]
fn complex_product_relationships_preserve_mapped_occurrence_placement() {
    let source = include_str!("../../../tests/fixtures/ap242_mapped_assembly.p21")
    .replace(
        "#7=PRODUCT_DEFINITION_SHAPE('','',#6);",
        "#7=(PRODUCT_DEFINITION_SHAPE('','',#6) PROPERTY_DEFINITION());",
    )
    .replace(
        "#11=PRODUCT_DEFINITION_SHAPE('','',#10);",
        "#11=(PRODUCT_DEFINITION_SHAPE('','',#10) PROPERTY_DEFINITION());",
    )
    .replace(
        "#12=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ-1','Mapped child','',#6,#10,$);",
        "#12=(ASSEMBLY_COMPONENT_USAGE() NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ-1','Mapped child','',#6,#10,$));",
    )
    .replace(
        "#24=SHAPE_DEFINITION_REPRESENTATION(#7,#22);",
        "#24=(PROPERTY_DEFINITION_REPRESENTATION() SHAPE_DEFINITION_REPRESENTATION(#7,#22));",
    )
    .replace(
        "#25=SHAPE_DEFINITION_REPRESENTATION(#11,#23);",
        "#25=(PROPERTY_DEFINITION_REPRESENTATION() SHAPE_DEFINITION_REPRESENTATION(#11,#23));",
    )
    .replace(
        "#40=MAPPED_ITEM('Mapped child',#39,#35);",
        "#40=(MAPPED_ITEM(#39,#35) REPRESENTATION_ITEM('Mapped child'));",
    );
    let result = decode_source(source);

    let child = occurrence_named(result.ir(), "Mapped child");
    assert_eq!(child.transform.unwrap().rows()[0][3], 40.0);
    assert_eq!(child.transform.unwrap().rows()[1][3], 5.0);
}

#[test]
fn ps03_repeated_mapped_body_placements_require_one_cadir_transform() {
    let decode_fixture = |bytes: &[u8]| decode_source(bytes);

    let same_transform = decode_fixture(include_bytes!(
        "tests/data/ps03_repeated_mapped_placements_same_transform.p21"
    ));
    assert_eq!(same_transform.ir().geometry.bodies.len(), 1);
    assert_eq!(
        same_transform.ir().geometry.bodies[0]
            .transform
            .expect("one shared body transform")
            .rows()[0][3],
        20.0
    );
    assert!(!same_transform
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == StepLossCode::BodyConflictingMappedPlacements.kind() }));

    for bytes in [
        include_bytes!("tests/data/ps03_repeated_mapped_placements.p21").as_slice(),
        include_bytes!("tests/data/ps03_repeated_mapped_placements_reordered.p21").as_slice(),
    ] {
        let conflicting = decode_fixture(bytes);
        assert_eq!(conflicting.ir().geometry.bodies.len(), 1);
        assert!(conflicting.ir().geometry.bodies[0].transform.is_none());
        assert!(conflicting.report().losses.iter().any(|loss| {
            loss.code == StepLossCode::BodyConflictingMappedPlacements.kind()
                && loss.severity == cadmpeg_ir::report::Severity::Error
                && loss.message.contains("#39")
                && loss.message.contains("#40")
        }));
    }
}

#[test]
fn nested_drawing_mapped_items_do_not_place_exact_bodies() {
    let result = decode_patched(
        include_str!("../../../tests/fixtures/ap242_vertex_loop.p21"),
        &[],
        "#20=ITEM('camera mapping');\n#21=REPRESENTATION_MAP(#20,#19);\n#22=MAPPED_ITEM('',#21,#6);\n#23=GEOMETRIC_SET('Drawing items',(#22));\n#24=DRAUGHTING_MODEL('Drawing',(#23),#2);",
    );

    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert!(result.ir().geometry.bodies[0].transform.is_none());
    assert!(!reports_loss(
        result.report(),
        "MAPPED_ITEM #22 has no resolved body placement"
    ));
}

#[test]
fn two_dimensional_mapping_does_not_change_body_placement() {
    let mut source = export(&unit_cube().expect("unit cube fixture is admitted"));
    let (_, representation, next_id) =
        written_record(&source, "ADVANCED_BREP_SHAPE_REPRESENTATION");
    let origin_point = next_id;
    let origin_direction = next_id + 1;
    let origin = next_id + 2;
    let map = next_id + 3;
    let target_point = next_id + 4;
    let target = next_id + 5;
    let mapped_item = next_id + 6;
    let records = format!(
        "#{origin_point}=CARTESIAN_POINT('',(0.,0.));\n\
#{origin_direction}=DIRECTION('',(1.,0.));\n\
#{origin}=AXIS2_PLACEMENT_2D('',#{origin_point},#{origin_direction});\n\
#{map}=REPRESENTATION_MAP(#{origin},#{representation});\n\
#{target_point}=CARTESIAN_POINT('',(10.,0.));\n\
#{target}=AXIS2_PLACEMENT_2D('',#{target_point},#{origin_direction});\n\
#{mapped_item}=MAPPED_ITEM('',#{map},#{target});\n"
    );
    let end = source.rfind("ENDSEC;").expect("STEP data section end");
    source.insert_str(end, &records);

    let result = decode_source(source);

    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert!(result.ir().geometry.bodies[0].transform.is_none());
    assert!(!reports_loss(
        result.report(),
        "MAPPED_ITEM has no resolved body placement"
    ));
}

#[test]
fn decode_builds_mapped_item_placement_from_canonical_cartesian_operator() {
    let bytes = include_bytes!("../../../tests/fixtures/ap242_mapped_assembly.p21");
    let mut source = String::from_utf8(bytes.to_vec()).expect("fixture is UTF-8");
    source = source.replace(
        "#30=CARTESIAN_POINT('',(0.,0.,0.));",
        "#30=CARTESIAN_POINT('',(10.,0.,0.));",
    );
    source = source.replace(
        "#33=DIRECTION('',(1.,0.,0.));",
        "#33=DIRECTION('',(1.,0.,0.));\n#36=DIRECTION('',(0.,1.,0.));",
    );
    source = source.replace(
        "#35=AXIS2_PLACEMENT_3D('',#31,#32,#33);",
        "#35=CARTESIAN_TRANSFORMATION_OPERATOR_3D('','','',#33,#36,#31,2.,#32);",
    );
    let result = decode_source(source.into_bytes());

    let child = result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Mapped child"))
        .expect("mapped child occurrence");
    assert_eq!(child.transform.unwrap().rows()[0], [2.0, 0.0, 0.0, 20.0]);
    assert_eq!(child.transform.unwrap().rows()[1], [0.0, 2.0, 0.0, 5.0]);
    assert_eq!(child.transform.unwrap().rows()[2], [0.0, 0.0, 2.0, 0.0]);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::NauoPlacementUnresolved.kind()));
    assert_valid(result.ir());
}

#[test]
fn decode_builds_repeated_occurrence_placements_from_their_shape_representations() {
    let bytes = include_bytes!("../../../tests/fixtures/ap242_occurrence_mapped_assembly.p21");
    let result = decode_source(bytes);

    let mut children = result
        .ir()
        .model
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.name.is_some())
        .collect::<Vec<_>>();
    children.sort_by(|left, right| left.name.cmp(&right.name));
    assert_eq!(children.len(), 2);
    assert_eq!(children[0].name.as_deref(), Some("First child"));
    assert_eq!(children[0].transform.unwrap().rows()[0][3], 25.0);
    assert_eq!(children[0].transform.unwrap().rows()[1][3], 0.0);
    assert_eq!(children[1].name.as_deref(), Some("Second child"));
    assert_eq!(children[1].transform.unwrap().rows()[0][3], -10.0);
    assert_eq!(children[1].transform.unwrap().rows()[1][3], 4.0);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::NauoPlacementUnresolved.kind()));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::OccurrencePlacementInferred.kind()));
    assert_valid(result.ir());
}

#[test]
fn decode_infers_unlinked_occurrence_placements_from_parent_shape_items() {
    let result = decode_inline(
        "#1=APPLICATION_CONTEXT('mechanical design');
#2=PRODUCT_CONTEXT('',#1,'mechanical');
#3=PRODUCT('ROOT','Root assembly','',(#2));
#4=PRODUCT_DEFINITION_FORMATION('','',#3);
#5=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#6=PRODUCT_DEFINITION('root definition','',#4,#5);
#7=PRODUCT_DEFINITION_SHAPE('','',#6);
#8=PRODUCT('ONE','First child','',(#2));
#9=PRODUCT_DEFINITION_FORMATION('','',#8);
#10=PRODUCT_DEFINITION('first definition','',#9,#5);
#11=PRODUCT_DEFINITION_SHAPE('','',#10);
#12=PRODUCT('TWO','Second child','',(#2));
#13=PRODUCT_DEFINITION_FORMATION('','',#12);
#14=PRODUCT_DEFINITION('second definition','',#13,#5);
#15=PRODUCT_DEFINITION_SHAPE('','',#14);
#16=NEXT_ASSEMBLY_USAGE_OCCURRENCE('one','First child','',#6,#10,$);
#17=NEXT_ASSEMBLY_USAGE_OCCURRENCE('two','Second child','',#6,#14,$);
#20=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#21=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#20)) REPRESENTATION_CONTEXT('model','3D'));
#22=(CHARACTERIZED_REPRESENTATION() REPRESENTATION('root',(#39,#41),#21) SHAPE_REPRESENTATION());
#23=SHAPE_REPRESENTATION('first',(),#21);
#24=SHAPE_REPRESENTATION('second',(),#21);
#25=SHAPE_DEFINITION_REPRESENTATION(#7,#22);
#26=SHAPE_DEFINITION_REPRESENTATION(#11,#23);
#27=SHAPE_DEFINITION_REPRESENTATION(#15,#24);
#30=CARTESIAN_POINT('',(0.,0.,0.));
#31=CARTESIAN_POINT('',(25.,0.,0.));
#32=CARTESIAN_POINT('',(-10.,4.,0.));
#33=DIRECTION('',(0.,0.,1.));
#34=DIRECTION('',(1.,0.,0.));
#35=AXIS2_PLACEMENT_3D('',#30,#33,#34);
#36=AXIS2_PLACEMENT_3D('',#31,#33,#34);
#37=AXIS2_PLACEMENT_3D('',#32,#33,#34);
#38=REPRESENTATION_MAP(#35,#23);
#39=MAPPED_ITEM('First child',#38,#36);
#40=REPRESENTATION_MAP(#35,#24);
#41=MAPPED_ITEM('Second child',#40,#37);",
    );

    let mut children = result
        .ir()
        .model
        .occurrences
        .iter()
        .filter(|occurrence| {
            occurrence.id.as_str().contains("#16") || occurrence.id.as_str().contains("#17")
        })
        .collect::<Vec<_>>();
    children.sort_by_key(|occurrence| occurrence.id.clone());
    assert_eq!(children.len(), 2);
    assert_eq!(children[0].transform.unwrap().rows()[0][3], 25.0);
    assert_eq!(children[1].transform.unwrap().rows()[0][3], -10.0);
    assert_eq!(children[1].transform.unwrap().rows()[1][3], 4.0);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == StepLossCode::NauoPlacementUnresolved.kind() }));
    let inferred = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::OccurrencePlacementInferred.kind())
        .collect::<Vec<_>>();
    assert_eq!(inferred.len(), 1);
    assert_eq!(inferred[0].severity, cadmpeg_ir::report::Severity::Info);
    assert!(
        inferred[0].message.contains("#16, #17"),
        "{}",
        inferred[0].message
    );
    assert_valid(result.ir());
}

#[test]
fn ps09_parent_mapped_items_bind_by_child_definition_not_set_order() {
    for input in [
        include_bytes!("tests/data/ps09_unique_parent_items_first.p21").as_slice(),
        include_bytes!("tests/data/ps09_unique_parent_items_reordered.p21").as_slice(),
    ] {
        let result = decode_source(input);
        let first = result
            .ir()
            .model
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id.as_str().contains("#16"))
            .expect("first child occurrence");
        assert_eq!(first.transform.unwrap().rows()[0][3], 25.0);
        assert_eq!(first.transform.unwrap().rows()[1][3], 0.0);
        let second = result
            .ir()
            .model
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id.as_str().contains("#17"))
            .expect("second child occurrence");
        assert_eq!(second.transform.unwrap().rows()[0][3], -10.0);
        assert_eq!(second.transform.unwrap().rows()[1][3], 4.0);
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == StepLossCode::NauoPlacementUnresolved.kind()));
        assert_valid(result.ir());
    }
}

#[test]
fn ps09_ambiguous_occurrence_owned_placements_remain_opaque() {
    assert_placement_left_opaque(
        include_bytes!("tests/data/ps09_ambiguous_occurrence_items.p21"),
        16,
        &["occurrence-owned mapped", "#47", "#48"],
        [
            "step:data:next_assembly_usage_occurrence#16",
            "step:data:shape_definition_representation#47",
            "step:data:shape_definition_representation#48",
        ],
    );
}

#[test]
fn unrelated_representation_mapping_does_not_place_an_occurrence() {
    let result = decode_source(include_bytes!(
        "tests/data/ps05_unrelated_mapped_representation.p21"
    ));

    let occurrence = result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id.as_str().contains("#16"))
        .expect("child occurrence");
    assert_eq!(occurrence.transform, None);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == StepLossCode::NauoPlacementUnresolved.kind()
            && loss.severity == cadmpeg_ir::report::Severity::Error
            && loss.message.contains("NAUO #16")
    }));
}

#[test]
fn ps01_repeated_child_binding_requires_occurrence_identity() {
    let decode_fixture = |bytes: &[u8]| decode_source(bytes);

    let single = decode_fixture(include_bytes!(
        "tests/data/ps01_single_child_parent_mapping.p21"
    ));
    let single_child = single
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id.as_str().contains("#12"))
        .expect("single child occurrence");
    assert_eq!(single_child.transform.unwrap().rows()[0][3], 25.0);
    assert_eq!(single_child.transform.unwrap().rows()[1][3], 0.0);
    assert!(!single
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::NauoPlacementUnresolved.kind()));

    for bytes in [
        &include_bytes!("tests/data/ps01_repeated_child_parent_mapping.p21")[..],
        &include_bytes!("tests/data/ps01_repeated_child_parent_mapping_reordered.p21")[..],
    ] {
        let repeated = decode_fixture(bytes);
        let children = repeated
            .ir()
            .model
            .occurrences
            .iter()
            .filter(|occurrence| {
                occurrence.id.as_str().contains("#12") || occurrence.id.as_str().contains("#13")
            })
            .collect::<Vec<_>>();
        assert_eq!(children.len(), 2);
        assert!(children
            .iter()
            .all(|occurrence| occurrence.transform.is_none()));
        for usage_id in [12, 13] {
            assert!(repeated.report().losses.iter().any(|loss| {
                loss.code == StepLossCode::NauoPlacementUnresolved.kind()
                    && loss.message.contains(&format!("NAUO #{usage_id}"))
            }));
        }
    }

    let occurrence_owned = decode_fixture(include_bytes!(
        "tests/data/ps01_repeated_child_occurrence_mapping.p21"
    ));
    let mut children = occurrence_owned
        .ir()
        .model
        .occurrences
        .iter()
        .filter(|occurrence| {
            occurrence.id.as_str().contains("#12") || occurrence.id.as_str().contains("#13")
        })
        .collect::<Vec<_>>();
    children.sort_by_key(|occurrence| occurrence.id.clone());
    assert_eq!(children.len(), 2);
    assert_eq!(children[0].transform.unwrap().rows()[0][3], 25.0);
    assert_eq!(children[0].transform.unwrap().rows()[1][3], 0.0);
    assert_eq!(children[1].transform.unwrap().rows()[0][3], -10.0);
    assert_eq!(children[1].transform.unwrap().rows()[1][3], 4.0);
    assert!(!occurrence_owned
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::NauoPlacementUnresolved.kind()));
}

#[test]
fn mapped_child_unique_per_parent_uses_parent_local_uniqueness() {
    let result = decode_inline(
        "#1=APPLICATION_CONTEXT('mechanical design');
#2=PRODUCT_CONTEXT('',#1,'mechanical');
#3=PRODUCT('ROOT','Root assembly','',(#2));
#4=PRODUCT_DEFINITION_FORMATION('','',#3);
#5=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#6=PRODUCT_DEFINITION('root definition','',#4,#5);
#7=PRODUCT_DEFINITION_SHAPE('','',#6);
#8=PRODUCT('PARENT-A','Parent A','',(#2));
#9=PRODUCT_DEFINITION_FORMATION('','',#8);
#10=PRODUCT_DEFINITION('parent A definition','',#9,#5);
#11=PRODUCT_DEFINITION_SHAPE('','',#10);
#12=PRODUCT('PARENT-B','Parent B','',(#2));
#13=PRODUCT_DEFINITION_FORMATION('','',#12);
#14=PRODUCT_DEFINITION('parent B definition','',#13,#5);
#15=PRODUCT_DEFINITION_SHAPE('','',#14);
#16=PRODUCT('CHILD','Child','',(#2));
#17=PRODUCT_DEFINITION_FORMATION('','',#16);
#18=PRODUCT_DEFINITION('child definition','',#17,#5);
#19=PRODUCT_DEFINITION_SHAPE('','',#18);
#20=NEXT_ASSEMBLY_USAGE_OCCURRENCE('a','Child A','',#10,#18,$);
#21=NEXT_ASSEMBLY_USAGE_OCCURRENCE('b','Child B','',#14,#18,$);
#22=NEXT_ASSEMBLY_USAGE_OCCURRENCE('pa','Parent A','',#6,#10,$);
#23=NEXT_ASSEMBLY_USAGE_OCCURRENCE('pb','Parent B','',#6,#14,$);
#30=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#31=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#30)) REPRESENTATION_CONTEXT('model','3D'));
#32=SHAPE_REPRESENTATION('root',(#53,#55),#31);
#33=SHAPE_REPRESENTATION('parent A',(#57),#31);
#34=SHAPE_REPRESENTATION('parent B',(#59),#31);
#35=SHAPE_REPRESENTATION('child',(),#31);
#36=SHAPE_DEFINITION_REPRESENTATION(#7,#32);
#37=SHAPE_DEFINITION_REPRESENTATION(#11,#33);
#38=SHAPE_DEFINITION_REPRESENTATION(#15,#34);
#39=SHAPE_DEFINITION_REPRESENTATION(#19,#35);
#40=CARTESIAN_POINT('',(0.,0.,0.));
#41=CARTESIAN_POINT('',(100.,0.,0.));
#42=CARTESIAN_POINT('',(200.,0.,0.));
#43=CARTESIAN_POINT('',(10.,0.,0.));
#44=CARTESIAN_POINT('',(20.,0.,0.));
#45=DIRECTION('',(0.,0.,1.));
#46=DIRECTION('',(1.,0.,0.));
#47=AXIS2_PLACEMENT_3D('',#40,#45,#46);
#48=AXIS2_PLACEMENT_3D('',#41,#45,#46);
#49=AXIS2_PLACEMENT_3D('',#42,#45,#46);
#50=AXIS2_PLACEMENT_3D('',#43,#45,#46);
#51=AXIS2_PLACEMENT_3D('',#44,#45,#46);
#52=REPRESENTATION_MAP(#47,#33);
#53=MAPPED_ITEM('Parent A',#52,#48);
#54=REPRESENTATION_MAP(#47,#34);
#55=MAPPED_ITEM('Parent B',#54,#49);
#56=REPRESENTATION_MAP(#47,#35);
#57=MAPPED_ITEM('Child A',#56,#50);
#58=REPRESENTATION_MAP(#47,#35);
#59=MAPPED_ITEM('Child B',#58,#51);",
    );

    let children = result
        .ir()
        .model
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.name.is_some())
        .collect::<Vec<_>>();
    assert_eq!(children.len(), 4);
    assert!(children.iter().any(|occurrence| {
        occurrence.name.as_deref() == Some("Child A")
            && occurrence.transform.unwrap().rows()[0][3] == 10.0
    }));
    assert!(children.iter().any(|occurrence| {
        occurrence.name.as_deref() == Some("Child B")
            && occurrence.transform.unwrap().rows()[0][3] == 20.0
    }));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::NauoPlacementUnresolved.kind()));
}

#[test]
pub(crate) fn a_repeated_subassembly_states_its_children_once() {
    let result = decode_inline(
        "#1=APPLICATION_CONTEXT('mechanical design');
#2=PRODUCT_CONTEXT('',#1,'mechanical');
#3=PRODUCT('P','parent','',(#2));
#4=PRODUCT_DEFINITION_FORMATION('','',#3);
#5=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#6=PRODUCT_DEFINITION('parent','',#4,#5);
#7=PRODUCT('S','subassembly','',(#2));
#8=PRODUCT_DEFINITION_FORMATION('','',#7);
#9=PRODUCT_DEFINITION('subassembly','',#8,#5);
#10=PRODUCT('L','leaf','',(#2));
#11=PRODUCT_DEFINITION_FORMATION('','',#10);
#12=PRODUCT_DEFINITION('leaf','',#11,#5);
#20=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u1','sub one','',#6,#9,$);
#21=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u2','sub two','',#6,#9,$);
#22=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u3','leaf','',#9,#12,$);",
    );
    // One definition with two occurrences; its child is stated once, in it
    // (§8.1).
    let model = &result.ir().model;
    assert_eq!(model.occurrences.len(), 3);
    let subassemblies = model
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.prototype.as_str() == "step:product:product#7")
        .collect::<Vec<_>>();
    assert_eq!(subassemblies.len(), 2);
    assert!(subassemblies
        .iter()
        .all(|occurrence| owned_by_root(result.ir(), occurrence)));
    let subassembly = model
        .product_definitions
        .iter()
        .find(|definition| definition.id.as_str() == "step:product:product#7")
        .expect("subassembly definition");
    let [leaf] = subassembly.occurrences.as_slice() else {
        panic!("subassembly owns one occurrence: {subassembly:#?}");
    };
    let leaf = model
        .occurrences
        .iter()
        .find(|occurrence| &occurrence.id == leaf)
        .expect("leaf occurrence");
    assert_eq!(leaf.prototype.as_str(), "step:product:product#10");
}

#[test]
pub(crate) fn ap203_specified_source_formations_build_occurrence_tree() {
    let result = decode_inline(
        "#1=APPLICATION_CONTEXT('configuration controlled design');
#2=PRODUCT_CONTEXT('',#1,'mechanical');
#3=PRODUCT('A','assembly','',(#2));
#4=PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE('','',#3,.NOT_KNOWN.);
#5=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#6=PRODUCT_DEFINITION('assembly','',#4,#5);
#7=PRODUCT('P','part','',(#2));
#8=PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE('','',#7,.NOT_KNOWN.);
#9=PRODUCT_DEFINITION('part','',#8,#5);
#10=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u1','part instance','',#6,#9,$);",
    );

    assert_eq!(result.ir().model.product_definitions.len(), 2);
    assert_eq!(result.ir().model.occurrences.len(), 1);
    assert!(result
        .ir()
        .model
        .occurrences
        .iter()
        .any(
            |occurrence| occurrence.prototype.as_str() == "step:product:product#7"
                && owned_by_root(result.ir(), occurrence)
        ));
    assert!(!result
        .ir()
        .native_unknowns("step")
        .unwrap()
        .iter()
        .any(|record| {
            record.id.as_str().contains("product_definition_formation")
                || record
                    .id
                    .as_str()
                    .contains("next_assembly_usage_occurrence")
        }));
}

#[test]
fn product_definition_subtypes_preserve_assembly_occurrences() {
    let result = decode_inline(
        "#1=APPLICATION_CONTEXT('mechanical design');
#2=PRODUCT_CONTEXT('',#1,'mechanical');
#3=PRODUCT('ROOT','Root assembly','',(#2));
#4=PRODUCT_DEFINITION_FORMATION('','',#3);
#5=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#6=PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS('root definition','',#4,#5,(#15));
#7=PRODUCT('CHILD','Child part','',(#2));
#8=PRODUCT_DEFINITION_FORMATION('','',#7);
#9=PRODUCT_DEFINITION('child definition','',#8,#5);
#10=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ-1','Placed child','',#6,#9,$);
#15=DOCUMENT('manual','assembly manual','');",
    );

    assert_eq!(result.ir().model.product_definitions.len(), 2);
    assert_eq!(result.ir().model.occurrences.len(), 1);
    let child = result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Placed child"))
        .expect("subtype-backed child occurrence");
    assert!(owned_by_root(result.ir(), child));
    assert!(!reports_loss(
        result.report(),
        "NAUO #10 references an unresolved child definition"
    ));
}

#[test]
fn geometric_bounded_surface_representation_reaches_its_product() {
    let decoded = decode_patched(
        include_str!("../../../tests/fixtures/ap242_geometric_set.p21"),
        &[],
        &product_chain(20, "bounded part", 13),
    );

    assert_eq!(decoded.ir().model.product_definitions.len(), 1);
    assert_eq!(decoded.ir().model.product_definitions[0].bodies.len(), 1);
    assert_eq!(
        decoded.ir().model.product_definitions[0].bodies[0].as_str(),
        "step:data:body#13"
    );
}

#[test]
fn shape_representation_relationship_reaches_its_product_body() {
    let extra = format!(
        "{}\n#21=SHAPE_REPRESENTATION('',(),#2);\n#22=SHAPE_REPRESENTATION_RELATIONSHIP('','',#21,#13);",
        product_chain(14, "related shape part", 21)
    );
    let decoded = decode_patched(
        include_str!("../../../tests/fixtures/ap242_geometric_set.p21"),
        &[],
        &extra,
    );

    assert_eq!(decoded.ir().model.product_definitions.len(), 1);
    assert_eq!(decoded.ir().model.product_definitions[0].bodies.len(), 1);
    assert_eq!(
        decoded.ir().model.product_definitions[0].bodies[0].as_str(),
        "step:data:body#13"
    );
    assert!(!reports_loss(
        decoded.report(),
        "has a shape representation with no committed topology body"
    ));
    assert_valid(decoded.ir());
}

#[test]
fn complex_shape_representation_relationship_inherits_references() {
    let extra = format!(
        "{}\n#21=SHAPE_REPRESENTATION('',(),#2);\n#22=(REPRESENTATION_RELATIONSHIP('','',#21,#13) SHAPE_REPRESENTATION_RELATIONSHIP());",
        product_chain(14, "complex related shape part", 21)
    );
    let decoded = decode_patched(
        include_str!("../../../tests/fixtures/ap242_geometric_set.p21"),
        &[],
        &extra,
    );

    assert_eq!(decoded.ir().model.product_definitions.len(), 1);
    assert_eq!(decoded.ir().model.product_definitions[0].bodies.len(), 1);
    assert!(!reports_loss(
        decoded.report(),
        "has a shape representation with no committed topology body"
    ));
    assert_valid(decoded.ir());
}

#[test]
fn decode_applies_canonical_cartesian_operator_to_mapped_body() {
    let transform = cadmpeg_ir::transform::Transform::affine([
        [0.0, -1.0, 0.0, 15.0],
        [1.0, 0.0, 0.0, 4.0],
        [0.0, 0.0, 1.0, 2.0],
    ])
    .expect("affine transform");
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.bodies[0].transform = Some(transform);
    let output = written_step(&ir, StepSchema::Ap214).0;
    let mut source = output;

    let mapped_line = source
        .lines()
        .find(|line| line.contains("MAPPED_ITEM('cadmpeg body placement'"))
        .expect("mapped body item");
    let target = mapped_line
        .trim_end_matches(';')
        .trim_end_matches(')')
        .rsplit_once(',')
        .and_then(|(_, reference)| reference.strip_prefix('#'))
        .expect("mapped target reference")
        .parse::<u64>()
        .expect("mapped target id");
    let target_line = source
        .lines()
        .find(|line| {
            line.split_once('=')
                .is_some_and(|(id, _)| id.trim() == format!("#{target}"))
        })
        .expect("mapped target record");
    let parameters = target_line
        .split_once('(')
        .and_then(|(_, value)| value.strip_suffix(");"))
        .expect("mapped target parameters")
        .split(',')
        .collect::<Vec<_>>();
    assert_eq!(parameters.len(), 4, "unexpected placement target");
    let origin = parameters[1];
    let axis_z = parameters[2];
    let axis_x = parameters[3];
    let next_id = source
        .lines()
        .filter_map(|line| {
            line.strip_prefix('#')
                .and_then(|line| line.split_once('='))
                .and_then(|(id, _)| id.trim().parse::<u64>().ok())
        })
        .max()
        .expect("STEP entity ids")
        + 1;
    let axis_y = format!("#{next_id}");
    let replacement = format!(
        "#{target}=CARTESIAN_TRANSFORMATION_OPERATOR_3D('','','',{axis_x},{axis_y},{origin},1.,{axis_z});"
    );
    source = source.replace(target_line, &replacement);
    let insert_at = source.rfind("ENDSEC;").expect("data section terminator");
    source.insert_str(
        insert_at,
        &format!(
            "#{next_id}=DIRECTION('',({},{},{}));\n",
            transform.rows()[0][1],
            transform.rows()[1][1],
            transform.rows()[2][1]
        ),
    );

    let decoded = decode_source(source.into_bytes());
    assert_eq!(decoded.ir().geometry.bodies[0].transform, Some(transform));
}

#[test]
fn representation_relationships_and_mapped_children_do_not_duplicate_definition_bodies() {
    let sheet = std::str::from_utf8(include_bytes!("../../../tests/fixtures/ap214_sheet.p21"))
        .expect("sheet source");
    let products = "#100=APPLICATION_CONTEXT('design');#101=PRODUCT_CONTEXT('',#100,'mechanical');#102=PRODUCT('P','Parent','',(#101));#103=PRODUCT('C','Child','',(#101));#104=PRODUCT_DEFINITION_FORMATION('','',#102);#105=PRODUCT_DEFINITION_FORMATION('','',#103);#106=PRODUCT_DEFINITION_CONTEXT('',#100,'design');#107=PRODUCT_DEFINITION('','',#104,#106);#108=PRODUCT_DEFINITION('','',#105,#106);#109=PRODUCT_DEFINITION_SHAPE('','',#107);#110=PRODUCT_DEFINITION_SHAPE('','',#108);#111=SHAPE_REPRESENTATION('parent',(),#2);#112=SHAPE_DEFINITION_REPRESENTATION(#109,#111);#113=SHAPE_DEFINITION_REPRESENTATION(#110,#32);#114=NEXT_ASSEMBLY_USAGE_OCCURRENCE('child','','',#107,#108,$);";
    for relationship in [
        "#115=SHAPE_REPRESENTATION_RELATIONSHIP('','',#111,#32);",
        "#115=SHAPE_REPRESENTATION_RELATIONSHIP('','',#32,#111);",
        "#115=REPRESENTATION_MAP(#27,#32);#116=MAPPED_ITEM('',#115,#27);",
    ] {
        let mut source = sheet.replace(
            "ENDSEC;
END-ISO-10303-21;",
            &format!(
                "{products}{relationship}ENDSEC;
END-ISO-10303-21;"
            ),
        );
        if relationship.contains("MAPPED_ITEM") {
            source = source.replace(
                "SHAPE_REPRESENTATION('parent',(),#2)",
                "SHAPE_REPRESENTATION('parent',(#116),#2)",
            );
        }
        let decoded = decode_source(source);
        let parent = decoded
            .ir()
            .model
            .product_definitions
            .iter()
            .find(|p| p.source_name.as_deref() == Some("Parent"))
            .expect("parent");
        let child = decoded
            .ir()
            .model
            .product_definitions
            .iter()
            .find(|p| p.source_name.as_deref() == Some("Child"))
            .expect("child");
        assert!(
            parent.bodies.is_empty(),
            "parent owns the occurrence, not its child's body"
        );
        assert_eq!(child.bodies.len(), 1);
        assert_eq!(decoded.ir().geometry.faces.len(), 1);
    }
}

#[test]
fn an_assembly_shape_with_no_body_of_its_own_is_not_reported() {
    let bytes = include_bytes!("../../../tests/fixtures/ap242_assembly.p21");
    let result = decode_source(bytes);
    let reported = |owner: &str| {
        result.report().losses.iter().any(|loss| {
            loss.message
                == format!("{owner} has a shape representation with no committed topology body")
        })
    };
    assert!(!reported("PRODUCT_DEFINITION #6"));
    assert!(reported("PRODUCT_DEFINITION #10"));
}

#[test]
fn missing_product_identifier_does_not_become_a_part_number() {
    let decoded = decode_inline("#1=PRODUCT($,'Part','',());");
    let product = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|product| product.label.as_deref() == Some("Part"))
        .expect("product");
    assert_eq!(product.part_number, None);
}

#[test]
fn complex_mapped_item_with_two_own_attributes_places_occurrence() {
    let source = include_str!("../../../tests/fixtures/ap242_mapped_assembly.p21").replace(
        "#40=MAPPED_ITEM('Mapped child',#39,#35);",
        "#40=(GEOMETRIC_REPRESENTATION_ITEM() MAPPED_ITEM(#39,#35) REPRESENTATION_ITEM('Mapped child'));",
    );
    let result = decode_source(source);
    let child = occurrence_named(result.ir(), "Mapped child");
    let transform = child.transform.expect("complex MAPPED_ITEM placement");
    assert_eq!(transform.rows()[0][3], 40.0);
    assert_eq!(transform.rows()[1][3], 5.0);
}

#[test]
fn non_finite_mapped_item_placement_warns_instead_of_refusing_file() {
    let source = include_str!("../../../tests/fixtures/ap242_mapped_assembly.p21").replace(
        "#30=CARTESIAN_POINT('',(0.,0.,0.));\n#31=CARTESIAN_POINT('',(40.,5.,0.));",
        "#30=CARTESIAN_POINT('',(1.0E308,0.,0.));\n#31=CARTESIAN_POINT('',(-1.0E308,0.,0.));",
    );
    let result = <crate::StepCodec as cadmpeg_ir::codec::Codec>::decode(
        &crate::StepCodec::default(),
        &mut std::io::Cursor::new(source),
        &cadmpeg_ir::codec::DecodeOptions::default(),
    )
    .expect("non-finite MAPPED_ITEM placement should warn, not refuse the file");
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("MAPPED_ITEM #40")));
}

#[test]
fn shared_unowned_representation_chain_does_not_exhaust_entity_budget() {
    use std::fmt::Write as _;

    let defs = 30u64;
    let chain = 30u64;
    let mut data = String::from(
        "#1=APPLICATION_CONTEXT('mechanical design');\n\
         #2=PRODUCT_CONTEXT('',#1,'mechanical');\n\
         #3=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');\n\
         #4=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#4)) REPRESENTATION_CONTEXT('m','3D'));\n",
    );
    let unowned_start = 1000u64;
    for i in 0..chain {
        let id = unowned_start + i;
        writeln!(data, "#{id}=SHAPE_REPRESENTATION('',(),#5);").unwrap();
        if i + 1 < chain {
            let rel = 2000u64 + i;
            writeln!(
                data,
                "#{rel}=SHAPE_REPRESENTATION_RELATIONSHIP('','',#{id},#{});",
                id + 1
            )
            .unwrap();
        }
    }
    for i in 0..defs {
        let base = 3000u64 + i * 10;
        writeln!(
            data,
            "#{base}=PRODUCT('P{i}','P{i}','',(#2));\n\
             #{}=PRODUCT_DEFINITION_FORMATION('','',#{base});\n\
             #{}=PRODUCT_DEFINITION('d','',#{},#3);\n\
             #{}=PRODUCT_DEFINITION_SHAPE('','',#{});\n\
             #{}=SHAPE_REPRESENTATION('',(),#5);\n\
             #{}=SHAPE_DEFINITION_REPRESENTATION(#{},#{});\n\
             #{}=SHAPE_REPRESENTATION_RELATIONSHIP('','',#{},#{unowned_start});",
            base + 1,
            base + 2,
            base + 1,
            base + 3,
            base + 2,
            base + 4,
            base + 5,
            base + 3,
            base + 4,
            base + 6,
            base + 4,
        )
        .unwrap();
    }
    let source = format!(
        "ISO-10303-21;HEADER;FILE_DESCRIPTION(('t'),'2;1');FILE_NAME('t','2026-07-14T00:00:00',('c'),('c'),'c','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;{data}ENDSEC;END-ISO-10303-21;"
    );
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = 600;
    crate::test_support::with_policy_context(source.as_bytes(), &policy, |source, ctx| {
        let (exchange, _) = crate::parse::parse_inner(source, ctx).expect("parses");
        let mut ir = cadmpeg_ir::CadIr::empty();
        let (geometry, _) = crate::reader::geometry::decode(&exchange, &mut ir, ctx).unwrap();
        let index = crate::reader::index::CarrierIndex::from_ir(&ir);
        let topology = crate::reader::topology::decode(&exchange, &mut ir, &index, ctx).unwrap();
        let mut admitted = 0;
        super::decode(
            &exchange,
            &geometry.value,
            &topology.value,
            &mut ir,
            ctx,
            &mut admitted,
            super::MAX_OCCURRENCES,
        )
        .expect("shared unowned chain should not multiply entity charges");
    });
}

#[test]
fn ambiguous_nauo_keeps_valid_child_subtree() {
    let source = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('test'),'2;1');
FILE_NAME('t','2026-07-14T00:00:00',('c'),('c'),'c','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));
ENDSEC;
DATA;
#1=APPLICATION_CONTEXT('mechanical design');
#2=PRODUCT_CONTEXT('',#1,'mechanical');
#3=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#4=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#5=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#4)) REPRESENTATION_CONTEXT('m','3D'));
#10=PRODUCT('ROOT','Root','',(#2));
#11=PRODUCT_DEFINITION_FORMATION('','',#10);
#12=PRODUCT_DEFINITION('root','',#11,#3);
#13=PRODUCT_DEFINITION_SHAPE('','',#12);
#20=PRODUCT('SUB','Sub','',(#2));
#21=PRODUCT_DEFINITION_FORMATION('','',#20);
#22=PRODUCT_DEFINITION('sub','',#21,#3);
#23=PRODUCT_DEFINITION_SHAPE('','',#22);
#30=PRODUCT('PART','Part','',(#2));
#31=PRODUCT_DEFINITION_FORMATION('','',#30);
#32=PRODUCT_DEFINITION('part','',#31,#3);
#33=PRODUCT_DEFINITION_SHAPE('','',#32);
#40=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u1','sub-in-root','',#12,#22,$);
#41=PRODUCT_DEFINITION_SHAPE('','',#40);
#42=NEXT_ASSEMBLY_USAGE_OCCURRENCE('u2','part-in-sub','',#22,#32,$);
#43=PRODUCT_DEFINITION_SHAPE('','',#42);
#50=SHAPE_REPRESENTATION('r',(),#5);
#51=SHAPE_REPRESENTATION('s',(),#5);
#52=SHAPE_REPRESENTATION('p',(),#5);
#53=SHAPE_DEFINITION_REPRESENTATION(#13,#50);
#54=SHAPE_DEFINITION_REPRESENTATION(#23,#51);
#55=SHAPE_DEFINITION_REPRESENTATION(#33,#52);
#60=CARTESIAN_POINT('',(0.,0.,0.));
#61=CARTESIAN_POINT('',(10.,0.,0.));
#62=CARTESIAN_POINT('',(20.,0.,0.));
#63=DIRECTION('',(0.,0.,1.));
#64=DIRECTION('',(1.,0.,0.));
#65=AXIS2_PLACEMENT_3D('',#60,#63,#64);
#66=AXIS2_PLACEMENT_3D('',#61,#63,#64);
#67=AXIS2_PLACEMENT_3D('',#62,#63,#64);
#70=ITEM_DEFINED_TRANSFORMATION('','',#65,#66);
#71=(REPRESENTATION_RELATIONSHIP('','',#51,#50) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#70) SHAPE_REPRESENTATION_RELATIONSHIP());
#72=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#71,#41);
#73=ITEM_DEFINED_TRANSFORMATION('','',#65,#67);
#74=(REPRESENTATION_RELATIONSHIP('','',#51,#50) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#73) SHAPE_REPRESENTATION_RELATIONSHIP());
#75=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#74,#41);
#76=ITEM_DEFINED_TRANSFORMATION('','',#65,#66);
#77=(REPRESENTATION_RELATIONSHIP('','',#52,#51) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#76) SHAPE_REPRESENTATION_RELATIONSHIP());
#78=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#77,#43);
ENDSEC;
END-ISO-10303-21;";
    let result = decode_source(source.as_bytes());
    let occ_ids: Vec<_> = result
        .ir()
        .model
        .occurrences
        .iter()
        .map(|occ| occ.id.as_str())
        .collect();
    assert!(
        !occ_ids.iter().any(|id| id.ends_with("#40")),
        "ambiguous NAUO #40 must not be admitted: {occ_ids:?}"
    );
    assert!(
        occ_ids.iter().any(|id| id.ends_with("#42")),
        "valid child NAUO #42 under SubAssembly must still be emitted: {occ_ids:?}"
    );
}

#[test]
fn conflicting_standalone_mapped_items_remain_opaque() {
    let result = decode_source(include_bytes!(
        "tests/data/ps03_repeated_mapped_placements.p21"
    ));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == StepLossCode::BodyConflictingMappedPlacements.kind() }));
    for id in [39u64, 40] {
        assert!(
            crate::test_support::retains_record_number(result.ir(), id),
            "conflicting MAPPED_ITEM #{id} must remain preserved as an opaque record"
        );
    }
}
