// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::node::{Node, Nodes};
use crate::feature::operation::{operands::FaceRead, Operation};
use crate::feature::tests::{test_feature, test_property};
use crate::pmdc::{PmDcListMetadata, PmDcReferenceList, PmDcU32List};
use crate::test_support::context;
use crate::test_support::records::entity_head;
use crate::test_support::reference_list::counted_list;
use crate::test_support::selector::{DirectSelector, SELECTOR_KEY, SELECTOR_SOURCE};
use cadmpeg_asm::test_support::sab::record;

mod extrusion;

#[derive(Clone)]
struct Feature {
    node: Node,
    operation: Operation,
}

fn operations(features: &[Feature]) -> Operations {
    features
        .iter()
        .map(|feature| (feature.node.record.clone(), feature.operation.clone()))
        .collect()
}
fn thicken_losses(feature: &Feature) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let operations = operations(std::slice::from_ref(feature));
    crate::feature::thicken_operand_losses(Nodes {
        nodes: std::slice::from_ref(&feature.node),
        operations: &operations,
    })
}
fn project(
    ctx: &DecodeContext<'_>,
    features: &mut [Feature],
    inventory: &crate::feature::FeatureInventory,
) -> Result<Vec<FaceRead>, CodecError> {
    let mut operations = operations(features);
    let nodes = features
        .iter()
        .map(|feature| feature.node.clone())
        .collect::<Vec<_>>();
    super::project(ctx, &nodes, &mut operations, inventory)?;
    let mut selections = Vec::new();
    for feature in features {
        feature.operation = operations.remove(&feature.node.record).expect("operation");
        if let Some(selection @ FaceRead::Historical { .. }) = feature.operation.faces() {
            selections.push(selection.clone());
        }
    }
    Ok(selections)
}
fn native_losses(features: &[Feature]) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    super::native_losses(&operations(features))
}
fn assumption_losses(
    features: &[Feature],
    inventory: &crate::feature::FeatureInventory,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    super::assumption_losses(&operations(features), inventory)
}
fn selected_count(selection: &FaceRead) -> usize {
    match selection {
        FaceRead::Historical { faces, .. } => faces.len(),
        _ => 0,
    }
}

struct Fields {
    state: u32,
    form: u8,
    topology: u32,
    qualifier: u32,
    naming: u32,
    generators: Vec<u32>,
    secondary: Vec<u32>,
    suffix: u8,
    context: u32,
    key: u32,
    entities: Vec<(u32, u32)>,
    count: u32,
}

impl Fields {
    fn new() -> Self {
        Self {
            state: 0,
            form: 5,
            topology: 2,
            qualifier: 0,
            naming: 2,
            generators: vec![31, 37],
            secondary: vec![3],
            suffix: 0,
            context: 0x8000_0004,
            key: SELECTOR_KEY,
            entities: vec![(0x8000_0004, 11), (0x8000_0004, 13)],
            count: 2,
        }
    }

    fn bytes(&self, version: u8) -> Vec<u8> {
        let mut bytes = DirectSelector {
            state: self.state,
            form: self.form,
            topology: self.topology,
            qualifier: self.qualifier,
            naming: self.naming,
            generators: self.generators.clone(),
            secondary: self.secondary.clone(),
            suffix: self.suffix,
        }
        .head(version);
        for word in [self.context, self.key, self.count] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        for (context, entity) in &self.entities {
            bytes.extend_from_slice(&context.to_le_bytes());
            bytes.extend_from_slice(&entity.to_le_bytes());
        }
        bytes.extend_from_slice(&0x8000_0008_u32.to_le_bytes());
        bytes
    }
}

fn parse_bytes(bytes: &[u8], version: u8) -> Result<Option<FaceSelector>, CodecError> {
    parse(&context(), View::over_retained(bytes), version)
}

fn naming_record(
    index: usize,
    owner: i64,
    schema: u32,
    tag: &str,
    class: &str,
    values: &[i64],
) -> Record {
    let mut tokens = entity_head(owner);
    let name = if schema == 44 {
        tokens.extend([Token::Str(tag.into()), Token::Long(1), Token::Long(44)]);
        "ATTRIB_CUSTOM-attrib"
    } else {
        tokens.push(Token::Long(i64::from(schema)));
        class
    };
    tokens.extend(values.iter().copied().map(Token::Long));
    record(index, name, tokens)
}

fn matched(index: usize, owner: i64, schema: u32, source: i64, key: i64, qualifier: i64) -> Record {
    naming_record(
        index,
        owner,
        schema,
        "INV_NMX_MATCHED_ATTRIB",
        "NMx_Matched_Entity-NamingMatching-attrib",
        &[1, source, -1, key, qualifier],
    )
}

fn generated(index: usize, owner: i64, schema: u32, generator: i64) -> Record {
    naming_record(
        index,
        owner,
        schema,
        "INV_NMX_GEN_TAG",
        "NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib",
        &[1, generator, -1, 23, 0, 20],
    )
}

fn face(index: usize) -> Record {
    record(index, "face", vec![Token::Ref(-1), Token::Long(-1)])
}

fn selector() -> FaceSelector {
    parse_bytes(&Fields::new().bytes(19), 19)
        .expect("framed")
        .expect("face selector")
}

fn archive(schema: u32) -> Vec<Record> {
    vec![
        face(1),
        matched(10, 1, schema, 9, 7, 1),
        generated(11, 1, schema, 31),
    ]
}

fn run(records: &[Record], schema: u32) -> Option<SelectedFace> {
    let by_index = super::super::edge_selection::records_by_index(records);
    selected(records, &by_index, &[selector()], schema).remove(&SELECTOR_SOURCE)
}

#[test]
fn a_matched_face_owner_with_the_face_qualifier_and_a_shared_generator_is_selected() {
    for schema in [38, 40, 42, 44] {
        let selected = run(&archive(schema), schema).expect("selected face");
        assert_eq!((selected.owner, selected.item), (1, 7));
        let mut bare = archive(schema);
        bare.pop();
        assert_eq!(run(&bare, schema).expect("selected").owner, 1);
        let mut second = archive(schema);
        second[2] = generated(11, 1, schema, 37);
        assert!(run(&second, schema).is_some());
        let mut snapshot = archive(schema);
        snapshot[0] = record(
            1,
            "End-of-ASM-History-Section",
            vec![Token::Ident("face".into()), Token::Ref(-1)],
        );
        assert!(run(&snapshot, schema).is_some());
    }
}

fn blend(index: usize, owner: i64, schema: u32, generator: i64) -> Record {
    naming_record(
        index,
        owner,
        schema,
        "INV_NMX_BLEND_TAG",
        "NMx_blend_tag-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib",
        &[1, generator, -1, 1, 2, 3, 4, 5, 6, 7],
    )
}

#[test]
fn a_repeated_attribute_on_one_owner_selects_it_and_states_the_repeat() {
    for schema in [38, 44] {
        let mut copies = archive(schema);
        copies.push(matched(12, 1, schema, 9, 7, 1));
        let face = run(&copies, schema).expect("selected");
        assert_eq!(face.owner, 1);
        assert!(face.repeated_attribute && !face.unshared_family);
        let mut owners = archive(schema);
        owners.push(face_record_with_attribute(schema));
        assert!(run(&owners, schema).is_none());
    }
}

fn face_record_with_attribute(schema: u32) -> Record {
    matched(12, 2, schema, 9, 7, 1)
}

#[test]
fn a_family_that_shares_no_generator_selects_through_another_and_states_it() {
    for schema in [38, 44] {
        let mut mixed = archive(schema);
        mixed.push(blend(12, 1, schema, 99));
        let face = run(&mixed, schema).expect("selected");
        assert_eq!(face.owner, 1);
        assert!(face.unshared_family && !face.repeated_attribute);
        let mut none = archive(schema);
        none[2] = generated(11, 1, schema, 98);
        none.push(blend(12, 1, schema, 99));
        assert!(run(&none, schema).is_none());
    }
}

#[test]
fn assumption_losses_count_the_features_that_use_the_face() {
    let ctx = context();
    let (mut inventory, mut feature) = fixture(&ctx, [&[41], &[43]]);
    assert!(assumption_losses(std::slice::from_ref(&feature), &inventory).is_empty());
    {
        let face = inventory
            .edge_inputs
            .faces
            .get_mut(&(TOKEN.to_owned(), 41))
            .expect("first face");
        face.repeated_attribute = true;
        face.unshared_family = true;
    }
    assert!(assumption_losses(std::slice::from_ref(&feature), &inventory).is_empty());
    project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("project");
    let notes = assumption_losses(std::slice::from_ref(&feature), &inventory);
    assert_eq!(notes.len(), 3);
    assert_eq!(
        notes[0].code.local_code(),
        crate::loss::InventorLossCode::FeatureFaceJoinInputRevisionAssumed.code()
    );
}

#[test]
fn a_face_join_refuses_other_owners_keys_names_and_schemas() {
    for schema in [38, 44] {
        let base = archive(schema);
        let mut cases: Vec<(&str, Vec<Record>)> = Vec::new();
        let mut edge_owner = base.clone();
        edge_owner[0] = record(1, "edge", vec![Token::Ref(-1)]);
        cases.push(("edge owner", edge_owner));
        let mut key = base.clone();
        key[1] = matched(10, 1, schema, 9, 8, 1);
        cases.push(("key", key));
        let mut source = base.clone();
        source[1] = matched(10, 1, schema, 10, 7, 1);
        cases.push(("source", source));
        let mut disjoint = base.clone();
        disjoint[2] = generated(11, 1, schema, 99);
        cases.push(("disjoint generated name", disjoint));
        let mut second = base.clone();
        second.insert(1, face(2));
        second.push(matched(12, 2, schema, 9, 7, 1));
        cases.push(("two owners", second));
        let mut missing = base.clone();
        missing.remove(0);
        cases.push(("owner absent", missing));
        let mut unmatched = base.clone();
        unmatched.remove(1);
        cases.push(("no matching attribute", unmatched));
        for (name, records) in cases {
            assert!(run(&records, schema).is_none(), "{name} at schema {schema}");
        }
        let other = if schema == 44 { 38 } else { 44 };
        assert!(run(&base, other).is_none(), "carrier schema {other}");
    }
}

#[test]
fn a_face_join_reads_any_qualifier_and_states_the_assumption() {
    for schema in [38, 44] {
        for qualifier in [0, 2] {
            let mut records = archive(schema);
            records[1] = matched(10, 1, schema, 9, 7, qualifier);
            let face = run(&records, schema).expect("selected");
            assert_eq!(face.owner, 1);
            assert!(face.qualifier_assumed && !face.repeated_attribute);
        }
        let mut mixed = archive(schema);
        mixed.push(matched(12, 1, schema, 9, 7, 0));
        let face = run(&mixed, schema).expect("selected");
        assert!(face.qualifier_assumed && face.repeated_attribute);
        let mut owners = two_owners(schema, cone(4, 0.0, 0.25), false);
        owners.pop();
        owners.push(matched(12, 2, schema, 9, 7, 0));
        let face = run(&owners, schema).expect("selected");
        assert_eq!(face.owner, 1);
        assert!(face.owners.len() > 1 && face.qualifier_assumed);
    }
}

const TOKEN: &str = "generated";

fn reference(index: u32) -> PmDcReference {
    PmDcReference::new(index, true).expect("valid synthetic reference")
}

fn reference_list(ordinals: &[u32]) -> PmDcReferenceList {
    counted_list(
        2,
        ordinals
            .iter()
            .map(|ordinal| reference(ordinal + 1))
            .collect(),
    )
}

fn face_item(ordinal: u32, sources: &[u32]) -> PmDcFeatureProperty {
    test_property(
        ordinal,
        PmDcFeaturePropertyKind::FaceItem {
            index_references: PmDcU32List::new(
                2,
                (!sources.is_empty()).then_some(PmDcListMetadata::U32([
                    u32::try_from(sources.len()).expect("small list"),
                    0,
                ])),
                sources.to_vec(),
            )
            .expect("valid synthetic list"),
        },
    )
}

fn fixture(
    _ctx: &DecodeContext<'_>,
    sources: [&[u32]; 2],
) -> (crate::feature::FeatureInventory, Feature) {
    let source = test_feature(10, 1, &[(0, 20)]);
    let properties = vec![
        test_property(
            20,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FaceCollection,
                items: reference_list(&[21, 22]),
            },
        ),
        face_item(21, sources[0]),
        face_item(22, sources[1]),
    ];
    let feature = Feature {
        node: Node::feature(&source.identity, source.id(), 0, None).expect("node"),
        operation: Operation::MoveFaces {
            faces: FaceRead::Native(properties[0].id()),
            direction: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
            distance: cadmpeg_ir::scalar::Length::new(2.0).expect("length"),
        },
    };
    let mut inventory = crate::feature::FeatureInventory {
        features: vec![source],
        properties,
        ..crate::feature::FeatureInventory::default()
    };
    let token = inventory.features[0]
        .identity
        .segment_token
        .as_str()
        .to_owned();
    for (selector, item, owner) in [(41, 21, 5), (43, 22, 6)] {
        inventory.edge_inputs.faces.insert(
            (token.clone(), selector),
            selected_face(owner, item, Surface::Other),
        );
    }
    (inventory, feature)
}

fn selected_face(owner: i64, item: u32, surface: Surface) -> SelectedFace {
    SelectedFace {
        schema: 42,
        owner,
        owners: vec![owner],
        generators: 1,
        item,
        repeated_attribute: false,
        qualifier_assumed: false,
        unshared_family: false,
        form: SelectorForm::Naming,
        surface,
        sample: None,
        state: 0,
        feature_sources: Vec::new(),
    }
}

fn faces(feature: &Feature) -> &FaceRead {
    feature.operation.faces().expect("face-selecting feature")
}

#[test]
fn every_joined_face_operand_replaces_the_native_collection_in_one_input_state() {
    let ctx = context();
    let (inventory, mut feature) = fixture(&ctx, [&[41], &[43]]);
    let states = project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("project");
    assert_eq!(states.len(), 1);
    assert_eq!(selected_count(&states[0]), 2);
    let FaceRead::Historical {
        faces: selected,
        native,
        ..
    } = faces(&feature)
    else {
        panic!("historical faces")
    };
    assert_eq!(&states[0], faces(&feature));
    assert_eq!(native.as_str(), inventory.properties[0].id());
    assert_eq!(
        selected
            .as_slice()
            .iter()
            .map(|face| face.id.as_str())
            .collect::<Vec<_>>(),
        [
            format!("inventor:input-face#{TOKEN}-41"),
            format!("inventor:input-face#{TOKEN}-43")
        ]
    );
    assert!(native_losses(std::slice::from_ref(&feature)).is_empty());
}

#[test]
fn a_partly_joined_collection_keeps_its_unresolved_items_native() {
    let ctx = context();
    for missing in [41, 43] {
        let (mut inventory, mut feature) = fixture(&ctx, [&[41], &[43]]);
        inventory
            .edge_inputs
            .faces
            .remove(&(TOKEN.to_owned(), missing));
        let states =
            project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("project");
        assert_eq!(states.len(), 1);
        let FaceRead::Historical {
            faces: selected,
            unresolved,
            ..
        } = faces(&feature)
        else {
            panic!("partial faces")
        };
        assert_eq!(selected.len(), 1);
        let item = if missing == 41 { 1 } else { 2 };
        assert_eq!(unresolved.as_slice(), [inventory.properties[item].id()]);
        assert_eq!(native_losses(std::slice::from_ref(&feature)).len(), 1);
    }
}

fn retarget(feature: &mut Feature, _tag: &str, operation: Operation) {
    feature.operation = operation;
}
fn shell(native: String) -> Operation {
    Operation::Shell {
        direction: None,
        overrides: Vec::new(),
        removed: FaceRead::Native(native),
        thickness: cadmpeg_ir::scalar::PositiveLength::new(2.0).expect("thickness"),
    }
}

#[test]
fn shell_removed_faces_join_like_a_face_collection_and_keep_no_partial_selection() {
    let ctx = context();
    let (inventory, mut feature) = fixture(&ctx, [&[41], &[43]]);
    retarget(&mut feature, "shell", shell(inventory.properties[0].id()));
    let states = project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("project");
    assert_eq!(states.len(), 1);
    assert_eq!(selected_count(&states[0]), 2);
    assert!(matches!(
        faces(&feature),
        FaceRead::Historical { native, .. } if native.as_str() == inventory.properties[0].id()
    ));
    let (mut inventory, mut feature) = fixture(&ctx, [&[41], &[43]]);
    retarget(&mut feature, "shell", shell(inventory.properties[0].id()));
    inventory.edge_inputs.faces.remove(&(TOKEN.to_owned(), 43));
    assert_faces_stay_native(&ctx, &inventory, &mut feature);
}

fn thread(native: String, diameter: Option<f64>) -> Operation {
    Operation::Thread {
        face: FaceRead::Native(native),
        standard: None,
        designation: None,
        diameter: diameter.and_then(cadmpeg_ir::scalar::PositiveLength::new),
        pitch: None,
        decimal_comma_assumed: false,
    }
}

fn thread_fixture(
    ctx: &DecodeContext<'_>,
    surface: Surface,
    diameter: Option<f64>,
) -> (crate::feature::FeatureInventory, Feature) {
    let (mut inventory, mut feature) = fixture(ctx, [&[41], &[]]);
    retarget(
        &mut feature,
        "thread",
        thread(inventory.properties[0].id(), diameter),
    );
    inventory
        .edge_inputs
        .faces
        .insert((TOKEN.to_owned(), 41), selected_face(5, 21, surface));
    (inventory, feature)
}

#[test]
fn a_thread_face_within_a_tolerance_states_the_assumption() {
    let ctx = context();
    let surface = |ratio, sine| Surface::Cone {
        ratio,
        sine,
        radius: 0.25,
    };
    for (face, diameter, assumed) in [
        (surface(1.0, 0.0), Some(5.0), false),
        (surface(1.0, 0.0), None, false),
        (surface(1.0, 0.1), Some(9.0), false),
        (surface(1.000_000_000_5, 0.0), Some(5.0), true),
        (surface(1.0, 5e-10), Some(5.0), true),
        (surface(1.0, 0.0), Some(5.000_000_5), true),
    ] {
        let (inventory, mut feature) = thread_fixture(&ctx, face, diameter);
        let before = assumption_losses(std::slice::from_ref(&feature), &inventory);
        assert!(before.is_empty(), "a native selection uses no face");
        project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("project");
        let notes = assumption_losses(std::slice::from_ref(&feature), &inventory);
        assert_eq!(
            notes
                .iter()
                .any(|note| note.code.local_code() == "feature.face-join-thread-tolerance-assumed"),
            assumed,
            "{face:?} {diameter:?}"
        );
    }
}

#[test]
fn a_thread_face_with_a_non_finite_cone_ratio_names_it() {
    let mut records = archive(44);
    records[0] = face_on(1, 3, false);
    let mut nan_cone = cone(3, 0.0, 0.25);
    let mut tokens = nan_cone.tokens.to_vec();
    tokens[6] = Token::Double(f64::NAN);
    nan_cone.tokens = tokens.into();
    records.push(nan_cone);
    let selected = run(&records, 44).expect("selected");
    assert!(matches!(selected.surface, Surface::Cone { ratio, .. } if ratio.is_nan()));
    let mut far = records.clone();
    let mut wide = cone(3, 0.0, 0.25);
    let mut tokens = wide.tokens.to_vec();
    tokens[6] = Token::Double(1.1);
    wide.tokens = tokens.into();
    let last = far.len() - 1;
    far[last] = wide;
    assert_eq!(run(&far, 44).expect("selected").surface, Surface::Other);
    let ctx = context();
    for ratio in [f64::NAN, f64::INFINITY] {
        let surface = Surface::Cone {
            ratio,
            sine: 0.0,
            radius: 0.25,
        };
        let (inventory, mut feature) = thread_fixture(&ctx, surface, Some(5.0));
        project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("project");
        let notes = assumption_losses(std::slice::from_ref(&feature), &inventory);
        let codes = notes
            .iter()
            .map(|note| note.code.local_code())
            .collect::<Vec<_>>();
        assert!(codes.contains(&"feature.face-join-thread-ratio-nonfinite"));
        assert!(!codes.contains(&"feature.face-join-thread-tolerance-assumed"));
    }
}

#[test]
fn a_thread_joins_one_cylinder_or_cone_of_the_stated_size() {
    let ctx = context();
    let cylinder = Surface::Cone {
        ratio: 1.0,
        sine: 0.0,
        radius: 0.25,
    };
    let taper = Surface::Cone {
        ratio: 1.0,
        sine: 0.1,
        radius: 0.25,
    };
    for (surface, diameter, joins) in [
        (cylinder, Some(5.0), true),
        (cylinder, None, true),
        (cylinder, Some(5.5), false),
        (cylinder, Some(2.5), false),
        (taper, Some(9.0), true),
        (Surface::Plane, Some(5.0), false),
        (Surface::Other, None, false),
    ] {
        let (inventory, mut feature) = thread_fixture(&ctx, surface, diameter);
        let states =
            project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("project");
        assert_eq!(states.len(), usize::from(joins), "{surface:?} {diameter:?}");
        assert_eq!(
            matches!(faces(&feature), FaceRead::Historical { .. }),
            joins
        );
    }
}

fn thicken_fixture(_ctx: &DecodeContext<'_>) -> (crate::feature::FeatureInventory, Feature) {
    let source = test_feature(10, 1, &[(0, 30)]);
    let properties = vec![
        test_property(
            30,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::SelectionList,
                items: reference_list(&[31, 33]),
            },
        ),
        test_property(
            31,
            PmDcFeaturePropertyKind::ThickenSelection {
                faces: reference(33),
                parameter: reference(60),
            },
        ),
        test_property(
            32,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FaceCollection,
                items: reference_list(&[34]),
            },
        ),
        test_property(
            33,
            PmDcFeaturePropertyKind::ThickenSelection {
                faces: reference(37),
                parameter: reference(60),
            },
        ),
        face_item(34, &[41]),
        test_property(
            36,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FaceCollection,
                items: reference_list(&[37]),
            },
        ),
        face_item(37, &[43]),
    ];
    let feature = Feature {
        node: Node::feature(&source.identity, source.id(), 0, None).expect("node"),
        operation: Operation::Thicken {
            controls: None,
            faces: FaceRead::Native(properties[0].id()),
            thickness: cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("thickness"),
        },
    };
    let mut inventory = crate::feature::FeatureInventory {
        features: vec![source],
        properties,
        ..crate::feature::FeatureInventory::default()
    };
    for (selector, item, owner) in [(41, 34, 5), (43, 37, 6)] {
        inventory.edge_inputs.faces.insert(
            (TOKEN.to_owned(), selector),
            selected_face(owner, item, Surface::Other),
        );
    }
    (inventory, feature)
}

#[track_caller]
fn assert_joined_faces(inventory: &crate::feature::FeatureInventory, feature: &Feature) {
    let FaceRead::Historical {
        faces: selected,
        native,
        ..
    } = faces(feature)
    else {
        panic!("historical faces")
    };
    assert_eq!(native.as_str(), inventory.properties[0].id());
    assert_eq!(
        selected
            .as_slice()
            .iter()
            .map(|face| face.id.as_str())
            .collect::<Vec<_>>(),
        [
            format!("inventor:input-face#{TOKEN}-41"),
            format!("inventor:input-face#{TOKEN}-43")
        ]
    );
}

#[track_caller]
fn assert_faces_stay_native(
    ctx: &DecodeContext<'_>,
    inventory: &crate::feature::FeatureInventory,
    feature: &mut Feature,
) {
    assert!(project(ctx, std::slice::from_mut(feature), inventory)
        .expect("project")
        .is_empty());
    assert!(matches!(faces(feature), FaceRead::Native(_)));
}

fn offset_thicken_fixture(ctx: &DecodeContext<'_>) -> (crate::feature::FeatureInventory, Feature) {
    let (inventory, mut feature) = thicken_fixture(ctx);
    retarget(
        &mut feature,
        "thicken",
        Operation::OffsetFaces {
            unread_controls: false,
            faces: FaceRead::Native(inventory.properties[0].id()),
            distance: cadmpeg_ir::scalar::Length::new(2.0).expect("length"),
        },
    );
    (inventory, feature)
}

#[test]
fn a_thicken_face_offset_joins_the_faces_of_every_wrapper_and_keeps_no_partial_selection() {
    let ctx = context();
    let (inventory, mut feature) = offset_thicken_fixture(&ctx);
    feature.node.record = inventory.features[0].id();
    assert_eq!(thicken_losses(&feature).len(), 1);
    let states = project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("project");
    assert_eq!(states.len(), 1);
    assert_joined_faces(&inventory, &feature);
    assert!(thicken_losses(&feature).is_empty());
    assert_eq!(
        assumption_losses(std::slice::from_ref(&feature), &inventory).len(),
        1
    );
    let (mut inventory, mut feature) = offset_thicken_fixture(&ctx);
    inventory.edge_inputs.faces.remove(&(TOKEN.to_owned(), 43));
    assert_faces_stay_native(&ctx, &inventory, &mut feature);
    let (mut inventory, mut feature) = offset_thicken_fixture(&ctx);
    inventory
        .edge_inputs
        .faces
        .insert((TOKEN.to_owned(), 43), selected_face(5, 37, Surface::Other));
    assert_faces_stay_native(&ctx, &inventory, &mut feature);
}

fn cone(index: usize, sine: f64, radius: f64) -> Record {
    record(
        index,
        "cone-surface",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position([0.0, 0.0, 0.0]),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::Vector3([radius, 0.0, 0.0]),
            Token::Double(1.0),
            Token::False,
            Token::False,
            Token::Double(sine),
            Token::Double(1.0),
            Token::Double(radius),
        ],
    )
}

fn plane(index: usize) -> Record {
    record(
        index,
        "plane-surface",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position([0.0, 0.0, 1.0]),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::Vector3([1.0, 0.0, 0.0]),
        ],
    )
}

fn face_on(index: usize, surface: usize, reversed: bool) -> Record {
    let mut tokens = vec![Token::Ref(-1), Token::Long(-1)];
    tokens.extend(std::iter::repeat_n(Token::Ref(-1), 5));
    tokens.push(Token::Ref(i64::try_from(surface).expect("small index")));
    tokens.push(if reversed { Token::True } else { Token::False });
    record(index, "face", tokens)
}

fn two_owners(schema: u32, second: Record, reversed: bool) -> Vec<Record> {
    let mut records = archive(schema);
    records[0] = face_on(1, 3, false);
    records.push(cone(3, 0.0, 0.25));
    records.push(face_on(2, 4, reversed));
    records.push(second);
    records.push(matched(12, 2, schema, 9, 7, 1));
    records
}

#[test]
fn several_owners_of_identical_surface_geometry_select_the_lowest_entity_index() {
    for schema in [38, 44] {
        let face = run(&two_owners(schema, cone(4, 0.0, 0.25), false), schema).expect("selected");
        assert_eq!(face.owner, 1);
        assert!(face.owners.len() > 1);
        let mut reordered = two_owners(schema, cone(4, 0.0, 0.25), false);
        reordered.reverse();
        let face = run(&reordered, schema).expect("selected");
        assert_eq!(face.owner, 1);
        assert_eq!(
            run(&archive(schema), schema)
                .expect("selected")
                .owners
                .len(),
            1
        );
    }
}

#[test]
fn a_state_two_selector_requires_one_owner_and_outside_shell_its_feature_tag() {
    let face = |state| SelectedFace {
        state,
        feature_sources: vec![4],
        ..selected_face(5, 6, Surface::Other)
    };
    for kind in [
        Kind::MoveFace,
        Kind::Shell,
        Kind::Thread,
        Kind::Thicken,
        Kind::ThickenOffset,
    ] {
        assert!(state_admitted(kind, &face(0), 4), "{kind:?}");
        assert_eq!(state_admitted(kind, &face(2), 4), kind != Kind::Thread);
        assert_eq!(
            state_admitted(kind, &face(2), 5),
            kind == Kind::Shell,
            "{kind:?}"
        );
        assert!(!state_admitted(kind, &face(-1), 4), "{kind:?}");
        let several = SelectedFace {
            owners: vec![5, 6],
            ..face(2)
        };
        assert!(!state_admitted(kind, &several, 4), "{kind:?}");
    }
}

#[test]
fn modified_untagged_operands_keep_move_face_partial_and_offset_native() {
    let ctx = context();
    for offset in [false, true] {
        let (mut inventory, mut feature) = if offset {
            offset_thicken_fixture(&ctx)
        } else {
            fixture(&ctx, [&[41], &[43]])
        };
        let own = inventory.features[0].header.source_index;
        for ((_, selector), face) in &mut inventory.edge_inputs.faces {
            face.state = 2;
            face.feature_sources = if *selector == 41 {
                vec![own]
            } else {
                Vec::new()
            };
        }
        let states =
            project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("project");
        if offset {
            assert!(states.is_empty());
            assert!(matches!(faces(&feature), FaceRead::Native(_)));
        } else {
            assert_eq!(states.len(), 1);
            assert_eq!(selected_count(&states[0]), 1);
            assert!(matches!(faces(&feature), FaceRead::Historical { .. }));
        }
    }
}

fn snapshot(surface: &Record) -> Record {
    let mut tokens = vec![
        Token::Ident(surface.head().into()),
        Token::Ident("surface".into()),
    ];
    tokens.extend(surface.tokens.iter().cloned());
    record(surface.index, "End-of-ASM-History-Section", tokens)
}

fn sample_of(surface: Record, reversed: bool) -> Option<InlineSurface> {
    let mut records = archive(44);
    records[0] = face_on(1, 3, reversed);
    records.push(surface);
    run(&records, 44).expect("selected").sample
}

#[test]
fn a_plane_sample_points_along_the_face_sense() {
    for surface in [plane(3), snapshot(&plane(3))] {
        for (reversed, normal) in [(false, 1.0), (true, -1.0)] {
            let Some(InlineSurface::Plane(sample)) = sample_of(surface.clone(), reversed) else {
                panic!("plane sample");
            };
            assert_eq!(
                *sample.origin().as_raw(),
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 10.0)
            );
            assert_eq!(sample.frame().axis().as_raw().z, normal);
        }
    }
}

#[test]
fn only_an_exact_circular_cylinder_among_cones_has_a_sample() {
    for surface in [cone(3, 0.0, 0.25), snapshot(&cone(3, 0.0, 0.25))] {
        let Some(InlineSurface::Cylinder(sample)) = sample_of(surface, true) else {
            panic!("cylinder sample");
        };
        assert_eq!(sample.radius().get(), 2.5);
    }
    assert_eq!(sample_of(cone(3, 0.1, 0.25), false), None);
    assert_eq!(sample_of(cone(3, 5e-10, 0.25), false), None);
    assert_eq!(
        sample_of(record(3, "torus-surface", vec![Token::Ref(-1)]), false),
        None
    );
}

#[test]
fn a_shell_that_joins_a_state_two_face_states_the_assumption() {
    let ctx = context();
    for (state, override_only) in [(0, false), (2, false), (0, true), (2, true)] {
        let (mut inventory, mut feature) = fixture(&ctx, [&[41], &[43]]);
        let native = inventory.properties[0].id();
        let mut operation = shell(native.clone());
        if override_only {
            let Operation::Shell {
                removed, overrides, ..
            } = &mut operation
            else {
                panic!("shell");
            };
            *removed = FaceRead::Empty;
            overrides.push((
                FaceRead::Native(native),
                cadmpeg_ir::scalar::PositiveLength::new(3.0).expect("thickness"),
                String::new(),
            ));
        }
        retarget(&mut feature, "shell", operation);
        for face in inventory.edge_inputs.faces.values_mut() {
            face.state = state;
        }
        project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("project");
        let notes = assumption_losses(std::slice::from_ref(&feature), &inventory);
        let stated = notes
            .iter()
            .find(|note| note.code.local_code() == "feature.face-join-state-assumed");
        assert_eq!(stated.is_some(), state == 2, "{state} {override_only}");
        if let Some(note) = stated {
            assert!(note
                .message
                .contains("1 face-selecting feature(s) select a face"));
        }
    }
}

#[test]
fn surface_signature_matches_live_and_wrapped_history_plane() {
    let mut live_records = archive(44);
    live_records[0] = face_on(1, 3, false);
    live_records.push(plane(3));
    let mut wrapped_records = live_records.clone();
    let last = wrapped_records.len() - 1;
    wrapped_records[last] = snapshot(&plane(3));
    let live_index = super::super::edge_selection::records_by_index(&live_records);
    let wrapped_index = super::super::edge_selection::records_by_index(&wrapped_records);
    let live = surface_signature(&live_records[0], &live_index);
    let wrapped = surface_signature(&wrapped_records[0], &wrapped_index);
    assert_eq!(live, wrapped);
}

#[test]
fn shell_with_native_faces_emits_loss() {
    let ctx = context();
    let (inventory, mut feature) = fixture(&ctx, [&[41], &[43]]);
    let native = inventory.properties[0].id();
    retarget(&mut feature, "shell", shell(native));
    let notes = native_losses(std::slice::from_ref(&feature));
    assert!(!notes.is_empty());
}

#[test]
fn delete_faces_with_native_faces_emits_loss() {
    let ctx = context();
    let (inventory, mut feature) = fixture(&ctx, [&[41], &[43]]);
    let native = inventory.properties[0].id();
    retarget(
        &mut feature,
        "delete_face",
        Operation::DeleteFaces {
            faces: FaceRead::Native(native),
        },
    );
    let notes = native_losses(std::slice::from_ref(&feature));
    assert_eq!(notes.len(), 1);
    assert_eq!(
        notes[0].code.local_code(),
        "feature.delete-face-operands-native"
    );
}

#[test]
fn wrapped_subident_surface_and_face_are_recognized() {
    let mut live_records = archive(44);
    live_records[0] = face_on(1, 3, false);
    live_records.push(plane(3));
    let live_index = super::super::edge_selection::records_by_index(&live_records);
    let mut wrapped_surface_tokens = vec![Token::SubIdent("plane-surface".into())];
    wrapped_surface_tokens.extend(plane(3).tokens.iter().cloned());
    let wrapped_surface = record(3, "End-of-ASM-History-Section", wrapped_surface_tokens);
    let mut wrapped_records = live_records.clone();
    let last = wrapped_records.len() - 1;
    wrapped_records[last] = wrapped_surface.clone();
    let wrapped_index = super::super::edge_selection::records_by_index(&wrapped_records);
    assert!(is_surface(&wrapped_surface, "plane"));
    assert_eq!(
        surface_signature(&live_records[0], &live_index),
        surface_signature(&wrapped_records[0], &wrapped_index)
    );
    let wrapped_face = record(
        1,
        "End-of-ASM-History-Section",
        vec![Token::SubIdent("face".into())],
    );
    assert!(is_face(&wrapped_face));
}

#[test]
fn thread_with_native_or_unresolved_faces_emits_loss() {
    let ctx = context();
    let (_, mut feature) = fixture(&ctx, [&[41], &[43]]);
    let cases = [
        (FaceRead::Native("native".to_owned()), true),
        (
            FaceRead::Historical {
                faces: Vec::new(),
                unresolved: vec!["missing".to_owned()],
                native: "native".to_owned(),
            },
            true,
        ),
        (
            FaceRead::Historical {
                faces: Vec::new(),
                unresolved: Vec::new(),
                native: "native".to_owned(),
            },
            false,
        ),
    ];
    for (face, expected) in cases {
        retarget(
            &mut feature,
            "thread",
            Operation::Thread {
                face,
                standard: None,
                designation: None,
                diameter: None,
                pitch: None,
                decimal_comma_assumed: false,
            },
        );
        let notes = native_losses(std::slice::from_ref(&feature));
        assert_eq!(notes.len(), usize::from(expected));
        if let Some(note) = notes.first() {
            assert_eq!(note.code.local_code(), "feature.thread-definition-partial");
        }
    }
}
