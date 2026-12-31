use super::dimension_nominal;
use super::length;
use super::semantic_root;
use crate::swift::parse_unique_root;
use crate::swift::pmi_id;
use crate::swift::project;
use crate::swift::project_lower_profile_tier;
use crate::swift::Entity;
use crate::swift::FeatureIndex;
use crate::swift::ObjectSection;
use crate::swift::Reference;
use crate::test_support::carchive::declaration;
use crate::test_support::swift::put_pstr;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::pmi::modifiers::{DefinedAreaUnit, ToleranceModifier};
use cadmpeg_ir::pmi::PmiDefinition;
use cadmpeg_ir::pmi::PmiQuantity;
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::pmi::PmiValue;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

#[test]
fn lower_profile_tier_holds_an_admitted_nonnegative_magnitude() {
    let reference = Reference {
        id: "A42".into(),
        class: "GdtSurfaceProfile".into(),
    };
    let mut entity = Entity::default();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    entity.doubles.insert("ToleranceLowerTier".into(), 0.0);
    let projected = project_lower_profile_tier(
        &ctx,
        &reference,
        &entity,
        &FeatureIndex::new(BTreeMap::new()),
        None,
    )
    .expect("lower tier fits policy")
    .expect("zero is a valid lower tier");
    assert_eq!(projected.name, None);
    let PmiDefinition::GeometricTolerance {
        magnitude: Some(magnitude),
        composite_of,
        modifiers,
        ..
    } = projected.definition
    else {
        panic!("lower profile tier definition");
    };
    assert_eq!(magnitude.get(), length(0.0).expect("finite zero length"));
    assert_eq!(
        composite_of.as_ref().map(cadmpeg_ir::ids::PmiId::as_str),
        Some("sldprt:model:pmi#A42")
    );
    assert!(modifiers.is_empty());

    for unread in [-1.0, f64::INFINITY] {
        entity.doubles.insert("ToleranceLowerTier".into(), unread);
        let projected = project_lower_profile_tier(
            &ctx,
            &reference,
            &entity,
            &FeatureIndex::new(BTreeMap::new()),
            None,
        )
        .expect("lower tier fits policy")
        .expect("a lower tier keeps what is read");
        assert!(matches!(
            projected.definition,
            PmiDefinition::GeometricTolerance {
                magnitude: None,
                ..
            }
        ));
    }
    entity.doubles.remove("ToleranceLowerTier");
    assert!(project_lower_profile_tier(
        &ctx,
        &reference,
        &entity,
        &FeatureIndex::new(BTreeMap::new()),
        None
    )
    .expect("no lower tier fits policy")
    .is_none());
}

fn encode_entity(entity: &Entity, bytes: &mut Vec<u8>) {
    put_pstr(bytes, "Entity");
    put_pstr(bytes, &entity.class);
    put_pstr(bytes, "gdtanalysis.net");
    bytes.extend_from_slice(&1u32.to_le_bytes());
    if !entity.strings.is_empty() {
        put_pstr(bytes, "Strings");
        bytes.extend_from_slice(
            &u32::try_from(entity.strings.len())
                .expect("length fits u32")
                .to_le_bytes(),
        );
        for (key, value) in &entity.strings {
            put_pstr(bytes, key);
            put_pstr(bytes, value);
        }
        put_pstr(bytes, "EndStrings");
    }
    if !entity.integers.is_empty() {
        put_pstr(bytes, "Integers");
        bytes.extend_from_slice(
            &u32::try_from(entity.integers.len())
                .expect("length fits u32")
                .to_le_bytes(),
        );
        for (key, value) in &entity.integers {
            put_pstr(bytes, key);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        put_pstr(bytes, "EndIntegers");
    }
    if !entity.doubles.is_empty() {
        put_pstr(bytes, "Doubles");
        bytes.extend_from_slice(
            &u32::try_from(entity.doubles.len())
                .expect("length fits u32")
                .to_le_bytes(),
        );
        for (key, value) in &entity.doubles {
            put_pstr(bytes, key);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        put_pstr(bytes, "EndDoubles");
    }
    encode_objects("Features", "EndFeatures", &entity.features, bytes);
    encode_objects("Annotations", "EndAnnotations", &entity.annotations, bytes);
    if !entity.related.is_empty() {
        put_pstr(bytes, "RelatedObjects");
        bytes.extend_from_slice(
            &u32::try_from(entity.related.len())
                .expect("length fits u32")
                .to_le_bytes(),
        );
        for object in &entity.related {
            put_pstr(bytes, &object.name);
            put_pstr(bytes, &object.class);
        }
        for object in &entity.related {
            encode_entity(&object.entity, bytes);
        }
        put_pstr(bytes, "EndRelatedObjects");
    }
    put_pstr(bytes, "EndEntity");
}

fn encode_objects(name: &str, end: &str, section: &ObjectSection, bytes: &mut Vec<u8>) {
    if section.references.is_empty() && section.entities.is_empty() {
        return;
    }
    put_pstr(bytes, name);
    bytes.extend_from_slice(
        &u32::try_from(section.references.as_slice().len())
            .expect("length fits u32")
            .to_le_bytes(),
    );
    for reference in &section.references {
        put_pstr(bytes, &reference.id);
        put_pstr(bytes, &reference.class);
    }
    for entity in &section.entities {
        encode_entity(entity, bytes);
    }
    put_pstr(bytes, end);
}

fn encoded_root() -> Vec<u8> {
    let mut bytes = vec![0x11, 0x22, 0x33];
    encode_entity(&semantic_root(), &mut bytes);
    bytes
}

fn parse_root_with_service(payload: &[u8]) -> Option<Entity> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(payload, &arena, &DecodePolicy::service())
        .expect("payload fits service policy");
    parse_unique_root(&ctx, payload).expect("parse unique root")
}

fn swift_rendered_annotation_limit_error(
    set_limit: impl FnOnce(&mut cadmpeg_core::decode::ResourceLimits),
) -> CodecError {
    let mut payload = encoded_root();
    let literal = "<MOD-DIAM> .156";
    payload.extend_from_slice(&[0xff, 0xfe, 0xff]);
    payload.push(u8::try_from(literal.len()).expect("fixture length"));
    for unit in literal.encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    let mut source = crate::test_support::container::synthetic_sldprt();
    source.extend(crate::test_support::container::make_block(
        0x40,
        "SWIFT/Schema",
        &payload,
    ));
    let scan = crate::test_support::container::scan(&source);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    set_limit(&mut policy.limits);
    let (ctx, _) =
        DecodeContext::from_root_bytes(&source, &arena, &policy).expect("source fits policy");
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    crate::swift::annotations(
        &ctx,
        &scan,
        &mut annotations,
        None,
        &[],
        &[],
        &mut Vec::new(),
    )
    .expect_err("SWIFT annotations must refuse")
}

#[test]
fn swift_annotations_refuse_nesting_limit() {
    let CodecError::ResourceLimit(limit) =
        swift_rendered_annotation_limit_error(|limits| limits.max_recursion_depth = 0)
    else {
        panic!("expected nesting refusal")
    };
    assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
}

#[test]
fn parses_and_projects_semantic_graph() {
    let parsed = parse_root_with_service(&encoded_root()).expect("synthetic SWIFT root");
    let annotations = project(&parsed);
    assert_eq!(
        annotations
            .iter()
            .map(|annotation| annotation.id.clone())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([
            pmi_id("A10").unwrap(),
            pmi_id("A20").unwrap(),
            pmi_id("A20:datum-system").unwrap(),
            pmi_id("A30").unwrap(),
            pmi_id("A40").unwrap(),
        ])
    );
    assert_eq!(dimension_nominal(&annotations, "A30"), None);

    let position = annotations
        .iter()
        .find(|annotation| annotation.name.as_deref() == Some("Position 1"))
        .expect("position annotation");
    let PmiDefinition::GeometricTolerance {
        magnitude: Some(magnitude),
        datum_system,
        modifiers,
        ..
    } = &position.definition
    else {
        panic!("position definition");
    };
    assert_eq!(magnitude.get(), length(0.25).expect("finite length"));
    assert_eq!(
        datum_system.as_ref().map(cadmpeg_ir::ids::PmiId::as_str),
        Some("sldprt:model:pmi#A20:datum-system")
    );
    assert_eq!(
        modifiers,
        &[
            ToleranceModifier::MaximumMaterialRequirement,
            ToleranceModifier::ProjectedZone {
                length: cadmpeg_ir::scalar::PositiveLength::new(4.0)
            }
        ]
    );
    assert_eq!(
        position
            .targets
            .iter()
            .map(|target| target.entity.clone())
            .collect::<Vec<_>>(),
        [
            PmiTarget::unresolved(
                cadmpeg_ir::codec_id!("sldprt"),
                cadmpeg_core::text::NonBlankString::new("F20").expect("nonempty source identity")
            ),
            PmiTarget::unresolved(
                cadmpeg_ir::codec_id!("sldprt"),
                cadmpeg_core::text::NonBlankString::new("F21").expect("nonempty source identity")
            )
        ]
    );

    let system = annotations
        .iter()
        .find(|annotation| annotation.id.as_str().ends_with(":datum-system"))
        .expect("datum system");
    let PmiDefinition::DatumSystem { references } = &system.definition else {
        panic!("datum-system definition");
    };
    assert_eq!(references.as_slice().len(), 1);
    let datum_reference = references
        .as_slice()
        .first()
        .expect("primary datum reference");
    assert_eq!(datum_reference.precedence.get(), 1);
    assert_eq!(
        datum_reference.modifiers,
        [cadmpeg_ir::pmi::modifiers::DatumModifier::LeastMaterialRequirement]
    );

    assert_eq!(dimension_nominal(&annotations, "A30"), None);

    let angle = annotations
        .iter()
        .find(|annotation| annotation.id.as_str().ends_with("#A40"))
        .expect("angular annotation");
    let PmiDefinition::Dimension(relation) = &angle.definition else {
        panic!("angular definition");
    };
    let nominal = relation.literal_nominal().expect("angular nominal");
    assert_eq!(
        nominal,
        PmiValue::new(0.0, PmiQuantity::Angle).expect("finite angle")
    );
}

fn project_two_positions(edit: impl FnOnce(&mut Entity)) -> (usize, [Option<String>; 2]) {
    let mut root = semantic_root();
    let mut second_position = root
        .annotations
        .entities
        .get(1)
        .expect("position annotation")
        .clone();
    edit(&mut second_position);
    root.annotations
        .references
        .push(super::reference("A21", "GdtPosition"));
    root.annotations.entities.push(second_position);
    let projected = project(&root);
    let systems = projected
        .iter()
        .filter(|annotation| matches!(&annotation.definition, PmiDefinition::DatumSystem { .. }))
        .count();
    let datum_systems = ["A20", "A21"].map(|id| {
        let annotation = projected
            .iter()
            .find(|annotation| annotation.id == pmi_id(id).expect("valid PMI ID"))
            .expect("position tolerance");
        let PmiDefinition::GeometricTolerance { datum_system, .. } = &annotation.definition else {
            panic!("position tolerance definition")
        };
        datum_system
            .as_ref()
            .map(|system| system.as_str().to_owned())
    });
    (systems, datum_systems)
}

#[test]
fn repeated_swift_tolerances_share_one_datum_system() {
    let (systems, datum_systems) = project_two_positions(|_| {});
    assert_eq!(systems, 1);
    assert_eq!(
        datum_systems,
        ["A20", "A20"].map(|id| Some(format!("sldprt:model:pmi#{id}:datum-system")))
    );
}

#[test]
fn swift_tolerances_with_distinct_datum_modifiers_keep_distinct_systems() {
    let (systems, datum_systems) = project_two_positions(|second_position| {
        second_position
            .related
            .first_mut()
            .and_then(|collection| collection.entity.related.first_mut())
            .expect("applied datum")
            .entity
            .integers
            .insert("Modifier".into(), 1);
    });
    assert_eq!(systems, 2);
    assert_eq!(
        datum_systems,
        ["A20", "A21"].map(|id| Some(format!("sldprt:model:pmi#{id}:datum-system")))
    );
}

#[test]
fn rejects_ambiguous_root_and_impossible_count() {
    let encoded = encoded_root();
    let mut duplicate = encoded.clone();
    duplicate.extend_from_slice(&encoded);
    assert_eq!(parse_root_with_service(&duplicate), None);

    let mut malformed = encoded;
    let marker = b"\x0bAnnotations";
    let offset = malformed
        .windows(marker.len())
        .position(|window| window == marker)
        .expect("root annotations marker")
        + marker.len();
    malformed
        .get_mut(offset..offset + 4)
        .expect("count field")
        .copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(parse_root_with_service(&malformed), None);
}

#[test]
fn malformed_reference_identity_returns_decode_loss() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    for id in ["", "A 10"] {
        let mut root = semantic_root();
        root.annotations.references.first_mut().unwrap().id = id.into();
        let mut payload = Vec::new();
        encode_entity(&root, &mut payload);
        let parsed = parse_root_with_service(&payload).unwrap();
        assert_eq!(parsed.annotations.references.first().unwrap().id, id);
        let mut bytes = crate::test_support::container::synthetic_sldprt();
        bytes.extend(crate::test_support::container::make_block(
            0x40,
            "SWIFT/Schema",
            &payload,
        ));
        let decoded = crate::SldprtCodec
            .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code
                == crate::loss::SldprtLossCode::PmiSwiftAnnotationUnsupported.kind()));
        assert!(!project(&parsed)
            .iter()
            .any(|annotation| annotation.name.as_deref() == Some("Datum A")));
    }
}

#[test]
fn container_only_decode_retains_unsupported_swift_annotation_loss() {
    let mut root = semantic_root();
    root.annotations.references.first_mut().unwrap().id = "bad id".into();
    let mut payload = Vec::new();
    encode_entity(&root, &mut payload);
    let mut bytes = crate::test_support::container::synthetic_sldprt();
    bytes.extend(crate::test_support::container::make_block(
        0x40,
        "SWIFT/Schema",
        &payload,
    ));
    let options = cadmpeg_ir::codec::DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
        ..Default::default()
    };
    let decoded = crate::SldprtCodec
        .decode(&mut std::io::Cursor::new(bytes), &options)
        .unwrap();
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code
                == crate::loss::SldprtLossCode::PmiSwiftAnnotationUnsupported.kind())
    );
}

#[test]
fn swift_serialized_entity_depth_cap_leaves_the_root_unresolved() {
    let mut nested = Entity {
        class: "Leaf".into(),
        ..Default::default()
    };
    for _ in 0..crate::swift::MAX_DEPTH {
        nested = Entity {
            class: crate::swift::ROOT_CLASS.into(),
            related: vec![crate::swift::RelatedObject {
                name: "Child".into(),
                class: nested.class.clone(),
                entity: nested,
            }],
            ..Default::default()
        };
    }
    let mut payload = Vec::new();
    encode_entity(&nested, &mut payload);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    assert!(parse_unique_root(&ctx, &payload).unwrap().is_none());
    assert!(ctx.finish_session().is_ok());
}

#[test]
fn duplicate_swift_annotation_reference_ids_refuse_before_projection() {
    let mut annotation = super::entity("GdtFlatness");
    annotation.doubles.insert("Tolerance".into(), 0.25);
    let mut root = super::entity("GdtPart");
    root.class = crate::swift::ROOT_CLASS.into();
    root.annotations.references = vec![super::reference("A42", "GdtFlatness"); 2];
    root.annotations.entities = vec![annotation.clone(), annotation];
    let mut payload = Vec::new();
    encode_entity(&root, &mut payload);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let error = parse_unique_root(&ctx, &payload).unwrap_err();
    assert!(
        matches!(&error, CodecError::Malformed(message) if message == "duplicate SWIFT object reference ID A42")
    );
    let mut source = crate::test_support::container::synthetic_sldprt();
    source.extend(crate::test_support::container::make_block(
        0x40,
        "SWIFT/Schema",
        &payload,
    ));
    let error = crate::SldprtCodec
        .decode(
            &mut std::io::Cursor::new(source),
            &cadmpeg_ir::DecodeOptions::default(),
        )
        .unwrap_err();
    assert!(
        matches!(&error, cadmpeg_ir::DecodeFailure::Codec(CodecError::Malformed(message)) if message == "duplicate SWIFT object reference ID A42")
    );
}

#[test]
fn swift_roster_constructor_rejects_duplicate_ids_and_wrong_bindings() {
    let reference = super::reference("A42", "GdtFlatness");
    let entity = super::entity("GdtFlatness");
    assert!(matches!(
        ObjectSection::new(
            vec![reference.clone(), reference.clone()],
            vec![entity.clone(), entity.clone()]
        ),
        Err(CodecError::Malformed(_))
    ));
    assert!(matches!(
        ObjectSection::new(vec![reference.clone()], vec![super::entity("GdtDatum")]),
        Ok(None)
    ));
    assert!(matches!(
        ObjectSection::new(vec![], vec![entity.clone()]),
        Ok(None)
    ));
    assert!(ObjectSection::new(vec![reference], vec![entity])
        .unwrap()
        .is_some());
    assert!(ObjectSection::new(vec![], vec![]).unwrap().is_some());
}

fn source_with_swift_annotation(annotation: Entity) -> Vec<u8> {
    let mut root = Entity {
        class: crate::swift::ROOT_CLASS.into(),
        ..Entity::default()
    };
    root.annotations.references.push(Reference {
        id: "A42".into(),
        class: annotation.class.clone(),
    });
    root.annotations.entities.push(annotation);
    source_with_swift_root(&root)
}

fn source_with_swift_root(root: &Entity) -> Vec<u8> {
    let mut payload = Vec::new();
    encode_entity(root, &mut payload);
    let mut source = crate::test_support::container::outer_header();
    source.extend(crate::test_support::container::make_block(
        0x40,
        "SWIFT/Schema",
        &payload,
    ));
    source
}

#[test]
fn a_swift_tolerance_without_a_read_magnitude_keeps_the_rest() {
    let values = [
        None,
        Some(-1.0),
        Some(f64::NAN),
        Some(f64::INFINITY),
        Some(f64::NEG_INFINITY),
    ];
    for value in values {
        let mut root = semantic_root();
        let position = root.annotations.entities.get_mut(1).expect("position");
        match value {
            Some(value) => position.doubles.insert("Tolerance".into(), value),
            None => position.doubles.remove("Tolerance"),
        };
        let source = source_with_swift_root(&root);
        let scan = crate::test_support::container::scan(&source);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut provenance = cadmpeg_ir::annotations::Annotations::default();
        let mut losses = Vec::new();
        let projected =
            crate::swift::annotations(&ctx, &scan, &mut provenance, None, &[], &[], &mut losses)
                .expect("a tolerance without a magnitude decodes");
        let position = projected
            .iter()
            .find(|annotation| annotation.id == pmi_id("A20").unwrap())
            .expect("position annotation");
        assert!(
            matches!(
                &position.definition,
                PmiDefinition::GeometricTolerance {
                    magnitude: None,
                    datum_system: Some(_),
                    ..
                }
            ),
            "{value:?}"
        );
        assert!(!position.targets.is_empty(), "{value:?}");
        let code = crate::loss::SldprtLossCode::PmiSwiftToleranceMagnitudeUnread.kind();
        assert!(losses.iter().any(|loss| loss.code == code), "{value:?}");
        assert!(crate::swift::unsupported_annotation_classes(&ctx, &scan)
            .unwrap()
            .is_empty());
    }
}

fn datum_feature(root: &mut Entity) -> &mut Entity {
    root.annotations.entities.first_mut().expect("datum")
}

fn collections(root: &mut Entity) -> &mut Vec<super::RelatedObject> {
    let position = root.annotations.entities.get_mut(1).expect("position");
    &mut position.related
}

fn applied_datum(collection: &mut super::RelatedObject) -> &mut Entity {
    let applied = collection.entity.related.first_mut();
    &mut applied.expect("applied datum").entity
}

fn retarget(section: &mut ObjectSection, id: &str) {
    section.references.first_mut().expect("reference").id = id.into();
}

#[test]
fn a_swift_tolerance_with_an_unread_datum_transfers_without_a_datum_system() {
    type Change = fn(&mut Entity);
    let changes: [(&str, Change); 6] = [
        ("the datum has no target", |root| {
            retarget(&mut datum_feature(root).features, " ");
        }),
        ("the datum is suppressed", |root| {
            datum_feature(root)
                .integers
                .insert("IsSuppressed".into(), 1);
        }),
        ("no datum has the identity", |root| {
            let primary = collections(root).first_mut().expect("collection");
            retarget(&mut applied_datum(primary).annotations, "A99");
        }),
        ("one member of a common datum", |root| {
            let primary = collections(root).first_mut().expect("collection");
            let mut second = applied_datum(primary).clone();
            retarget(&mut second.annotations, "A99");
            primary.entity.related.push(super::RelatedObject {
                name: "SubAnnotation1".into(),
                class: "PrizMetrik.GdtAnalysis.GdtAppliedDatum".into(),
                entity: second,
            });
        }),
        ("two primary collections", |root| {
            let collections = collections(root);
            collections.extend_from_within(..1);
        }),
        ("the secondary datum", |root| {
            let collections = collections(root);
            collections.extend_from_within(..1);
            let secondary = collections.last_mut().expect("collection");
            secondary.name = "SecondaryDatums".into();
            retarget(&mut applied_datum(secondary).annotations, "A99");
        }),
    ];
    for (name, change) in changes {
        let mut root = semantic_root();
        change(&mut root);
        let source = source_with_swift_root(&root);
        let scan = crate::test_support::container::scan(&source);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut provenance = cadmpeg_ir::annotations::Annotations::default();
        let mut losses = Vec::new();
        let projected =
            crate::swift::annotations(&ctx, &scan, &mut provenance, None, &[], &[], &mut losses)
                .expect("a tolerance with an unread datum decodes");
        let position = projected
            .iter()
            .find(|annotation| annotation.id == pmi_id("A20").unwrap())
            .expect(name);
        assert!(
            matches!(
                &position.definition,
                PmiDefinition::GeometricTolerance {
                    datum_system: None,
                    ..
                }
            ),
            "{name}"
        );
        assert_eq!(
            position.unstated,
            Some(cadmpeg_ir::topology::Unstated::Members),
            "{name}"
        );
        assert!(
            !projected.iter().any(|annotation| matches!(
                annotation.definition,
                PmiDefinition::DatumSystem { .. }
            )),
            "{name}"
        );
        let code = crate::loss::SldprtLossCode::PmiSwiftDatumSystemUnresolved.kind();
        assert_eq!(
            losses.iter().filter(|loss| loss.code == code).count(),
            1,
            "{name}"
        );
    }
}

#[test]
fn swift_empty_datum_identifier_is_a_stated_datum() {
    let mut annotation = super::entity("GdtDatum");
    annotation
        .strings
        .insert("DatumIdentifier".into(), String::new());
    assert_stated_letterless_datum(annotation);
}

#[test]
fn swift_missing_datum_identifier_is_a_stated_datum() {
    assert_stated_letterless_datum(super::entity("GdtDatum"));
}

fn assert_stated_letterless_datum(annotation: Entity) {
    let source = source_with_swift_annotation(annotation);
    let scan = crate::test_support::container::scan(&source);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut provenance = cadmpeg_ir::annotations::Annotations::default();
    let projected = crate::swift::annotations(
        &ctx,
        &scan,
        &mut provenance,
        None,
        &[],
        &[],
        &mut Vec::new(),
    )
    .expect("a letterless datum decodes");
    assert_eq!(projected.len(), 1);
    let annotation = projected.first().expect("a letterless datum decodes");
    assert_eq!(annotation.id, pmi_id("A42").unwrap());
    assert!(annotation.unstated.is_none());
    let PmiDefinition::Datum { identification } = &annotation.definition else {
        panic!("expected a datum");
    };
    assert!(identification.is_none());
    assert!(crate::swift::unsupported_annotation_classes(&ctx, &scan)
        .unwrap()
        .is_empty());
    assert!(crate::SldprtCodec
        .decode(
            &mut std::io::Cursor::new(source),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .is_ok());
}

#[test]
fn swift_valid_and_suppressed_annotations_have_explicit_dispositions() {
    for value in [0.0, 0.25] {
        let mut annotation = super::entity("GdtFlatness");
        annotation.doubles.insert("Tolerance".into(), value);
        let source = source_with_swift_annotation(annotation);
        let scan = crate::test_support::container::scan(&source);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut provenance = cadmpeg_ir::annotations::Annotations::default();
        let projected = crate::swift::annotations(
            &ctx,
            &scan,
            &mut provenance,
            None,
            &[],
            &[],
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(projected.len(), 1);
        let annotation = projected.first().unwrap();
        assert_eq!(annotation.id, pmi_id("A42").unwrap());
        let PmiDefinition::GeometricTolerance {
            magnitude: Some(magnitude),
            ..
        } = &annotation.definition
        else {
            panic!("expected flatness tolerance");
        };
        assert_eq!(magnitude.get(), length(value).unwrap());
        assert!(crate::swift::unsupported_annotation_classes(&ctx, &scan)
            .unwrap()
            .is_empty());
    }
    for class in ["GdtFlatness", "GdtDatum", "GdtUnsupported"] {
        let mut annotation = super::entity(class);
        annotation.integers.insert("IsSuppressed".into(), 1);
        let source = source_with_swift_annotation(annotation);
        let scan = crate::test_support::container::scan(&source);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut provenance = cadmpeg_ir::annotations::Annotations::default();
        assert!(crate::swift::annotations(
            &ctx,
            &scan,
            &mut provenance,
            None,
            &[],
            &[],
            &mut Vec::new()
        )
        .unwrap()
        .is_empty());
        assert!(crate::swift::unsupported_annotation_classes(&ctx, &scan)
            .unwrap()
            .is_empty());
    }
}

#[test]
fn swift_recognized_unprojected_annotation_records_unsupported_loss() {
    let source = source_with_swift_annotation(super::entity("GdtWidth"));
    let scan = crate::test_support::container::scan(&source);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut provenance = cadmpeg_ir::annotations::Annotations::default();
    assert!(crate::swift::annotations(
        &ctx,
        &scan,
        &mut provenance,
        None,
        &[],
        &[],
        &mut Vec::new()
    )
    .unwrap()
    .is_empty());
    assert_eq!(
        crate::swift::unsupported_annotation_classes(&ctx, &scan).unwrap(),
        BTreeMap::from([("GdtWidth".into(), 1)])
    );
    let result = crate::SldprtCodec
        .decode(
            &mut std::io::Cursor::new(source),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .unwrap();
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("GdtWidth (1)")));
}

#[test]
fn swift_spherical_zone_type_is_scoped_to_position() {
    let mut root = super::semantic_root();
    root.annotations
        .entities
        .get_mut(1)
        .expect("position annotation")
        .integers
        .insert("ZoneType".into(), 2);
    let mut straightness = super::entity("GdtStraightness");
    straightness.doubles.insert("Tolerance".into(), 0.025);
    straightness.integers.insert("ZoneType".into(), 2);
    root.annotations
        .references
        .push(super::reference("A50", "GdtStraightness"));
    root.annotations.entities.push(straightness);

    let projected = project(&root);
    let position = projected
        .iter()
        .find(|annotation| annotation.id == pmi_id("A20").unwrap())
        .expect("position");
    let PmiDefinition::GeometricTolerance { zones, .. } = &position.definition else {
        panic!("position tolerance")
    };
    let [zone] = zones.as_slice() else {
        panic!("one spherical zone")
    };
    assert_eq!(
        zone.form,
        cadmpeg_ir::pmi::zones::ToleranceZoneForm::Spherical
    );

    let straightness = projected
        .iter()
        .find(|annotation| annotation.id == pmi_id("A50").unwrap())
        .expect("straightness");
    let PmiDefinition::GeometricTolerance { zones, .. } = &straightness.definition else {
        panic!("straightness tolerance")
    };
    assert!(zones.is_empty());
}

#[test]
fn a_declared_display_list_that_its_head_does_not_frame_reports_its_loss() {
    let mut payload = 11000u32.to_le_bytes().to_vec();
    payload.extend(declaration("moSwiftSchema_c"));
    payload.extend(declaration("moUnframedHead_c"));
    payload.extend_from_slice(&1u16.to_le_bytes());
    payload.extend(declaration("moDisplayGtol_c"));
    payload.extend(encoded_root());
    let mut source = crate::test_support::container::synthetic_sldprt();
    source.extend(crate::test_support::container::make_block(
        0x40,
        "SWIFT/Schema",
        &payload,
    ));
    let scan = crate::test_support::container::scan(&source);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut provenance = cadmpeg_ir::annotations::Annotations::default();
    let mut losses = Vec::new();
    crate::swift::annotations(&ctx, &scan, &mut provenance, None, &[], &[], &mut losses)
        .expect("SWIFT annotations");
    assert!(losses
        .iter()
        .any(|loss| loss.code.local_code() == "pmi.swift-presentation-unframed"));
}

#[test]
fn tolerance_maximum_uses_typed_field_only_when_valid() {
    for (value, expected_maximum) in [(2.0, Some(2.0)), (0.1, None)] {
        let mut root = semantic_root();
        let position = root
            .annotations
            .entities
            .get_mut(1)
            .expect("position fixture");
        position.integers.insert("IsMaxTolerance".into(), 1);
        position.doubles.insert("MaxTolerance".into(), value);
        let annotations = project(&root);
        let annotation = annotations
            .iter()
            .find(|annotation| annotation.name.as_deref() == Some("Position 1"))
            .unwrap();
        let PmiDefinition::GeometricTolerance {
            maximum_upper,
            modifiers,
            ..
        } = &annotation.definition
        else {
            panic!("position definition")
        };
        assert_eq!(
            maximum_upper.map(cadmpeg_ir::scalar::PositiveLength::get),
            expected_maximum
        );
        let named = ToleranceModifier::Native(NativeName::text(
            cadmpeg_ir::codec_id!("sldprt"),
            cadmpeg_core::nonblank_literal!("IsMaxTolerance"),
        ));
        assert_eq!(modifiers.contains(&named), expected_maximum.is_none());
        let stored = annotation.native_options.get("sldprt:MaxTolerance");
        assert_eq!(stored.is_some(), expected_maximum.is_none());
    }
}

#[test]
fn a_tolerance_word_without_an_arm_keeps_its_stored_form() {
    let mut root = semantic_root();
    let position = root
        .annotations
        .entities
        .get_mut(1)
        .expect("position fixture");
    for (key, value) in [
        ("Modifier", 7),
        ("IsToBeInspected", 1),
        ("ProjectedZoneEnabled", 1),
        ("PerUnitArea", 1),
        ("PerUnitAreaType", 5),
    ] {
        position.integers.insert(key.into(), value);
    }
    position.doubles.insert("ProjectedZoneValue".into(), 0.0);
    let integers = |value| NativeName {
        codec: cadmpeg_ir::codec_id!("sldprt"),
        value: NativeNameValue::Integers(vec![value]),
    };
    let inspected = NativeName::text(
        cadmpeg_ir::codec_id!("sldprt"),
        cadmpeg_core::nonblank_literal!("IsToBeInspected"),
    );
    for typed in [true, false] {
        if !typed {
            let position = root.annotations.entities.get_mut(1);
            let position = position.expect("position fixture");
            position.integers.remove("PerUnitAreaType");
        }
        let annotations = project(&root);
        let annotation = annotations
            .iter()
            .find(|annotation| annotation.name.as_deref() == Some("Position 1"))
            .expect("position annotation");
        let PmiDefinition::GeometricTolerance {
            modifiers,
            defined_area_unit,
            ..
        } = &annotation.definition
        else {
            panic!("position definition")
        };
        assert_eq!(
            modifiers,
            &[
                ToleranceModifier::Native(integers(7)),
                ToleranceModifier::Native(inspected.clone()),
                ToleranceModifier::ProjectedZone { length: None },
            ]
        );
        let unit = typed.then(|| DefinedAreaUnit::Native(integers(5)));
        assert_eq!(defined_area_unit, &unit);
        let options = &annotation.native_options;
        assert!(options.contains_key("sldprt:ProjectedZoneValue"));
        assert_eq!(options.contains_key("sldprt:PerUnitArea"), !typed);
    }
}
