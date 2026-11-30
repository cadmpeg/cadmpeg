// SPDX-License-Identifier: Apache-2.0
//! The CADIR writer drops and reports what it cannot write (CADIR v11 §3.4).

use super::*;
use cadmpeg_core::serde_erase::json;

/// Plans a CADIR write of `ir`, which must not refuse, and returns the
/// messages of its losses of `code` and the document its bytes read back as.
fn written_with_losses(ir: &CadIr, code: &str) -> (Vec<String>, CadIr) {
    let plan = CadirEncoder
        .plan(EncodeInput::new(ir, None))
        .expect("the CADIR writer drops what it cannot write and does not refuse");
    let messages = plan
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == code)
        .map(|loss| loss.message.clone())
        .collect();
    let mut written = Vec::new();
    plan.write_to(&mut written).unwrap();
    let read = CadIr::from_json(std::str::from_utf8(&written).unwrap())
        .expect("the written bytes read back");
    (messages, read)
}

/// The CADIR wire leaves out the legacy features and their parent relations
/// (§3.4): a relation the model refuses is content the writer does not
/// write, so it charges no `export:record.invalid`, a write under
/// `--reject-errors` admits it, and the bytes equal those of the document
/// without the features.
#[test]
fn the_cadir_writer_does_not_check_feature_parent_relations_it_omits() {
    use crate::features::tree::{FeatureTreeNodeRole, TreeChildren};
    use crate::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};

    const PARENT: &str = "test:writer:feature#0-parent";
    const CHILD: &str = "test:writer:feature#1-child";
    let feature = |id: &str, ordinal: u64, definition: FeatureDefinition| Feature {
        product_definition: None,
        id: FeatureId::mint(id).unwrap(),
        ordinal,
        name: None,
        suppressed: None,
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::default(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),
        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(definition),
        native_ref: None,
    };
    let stored = || FeatureDefinition::Operation(FeatureOperation::StoredGeometry {});
    let tree_node = || {
        FeatureDefinition::Operation(FeatureOperation::TreeNode {
            role: FeatureTreeNodeRole::History,
            children: TreeChildren::new(vec![FeatureId::mint(CHILD).unwrap()], None).unwrap(),
        })
    };
    let write = |ir: &CadIr| {
        let reject_errors = Strictness::default().with_code("export:record.invalid");
        let plan = CadirEncoder
            .plan(EncodeInput::new(ir, None).with_strictness(&reject_errors))
            .expect("the writer checks no relation it omits");
        let invalid = plan
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "record.invalid")
            .map(|loss| loss.message.clone())
            .collect::<Vec<_>>();
        let mut bytes = Vec::new();
        plan.write_to(&mut bytes).unwrap();
        (bytes, invalid)
    };
    let (without_features, _) = write(&unit_cube().unwrap());
    for mutation in [
        "valid",
        "missing parent",
        "missing child",
        "ordinal",
        "tree ownership",
        "two tree parents",
    ] {
        let mut ir = unit_cube().unwrap();
        ir.model.features.push(feature(PARENT, 0, stored()));
        ir.model.features.push(feature(CHILD, 1, stored()));
        ir.model
            .set_feature_regeneration_parent(
                &FeatureId::mint(CHILD).unwrap(),
                &FeatureId::mint(PARENT).unwrap(),
            )
            .unwrap();
        let unit_cube_features = ir.model.features.len() - 2;
        match mutation {
            "valid" => {}
            "missing parent" => {
                ir.model.features.remove(unit_cube_features);
            }
            "missing child" => {
                ir.model.features.remove(unit_cube_features + 1);
            }
            "ordinal" => ir.model.features[unit_cube_features + 1].ordinal = 0,
            "tree ownership" => ir.model.features[unit_cube_features]
                .evaluation
                .set_definition(tree_node()),
            "two tree parents" => {
                ir.model
                    .features
                    .push(feature("test:writer:feature#2-node", 2, tree_node()));
                ir.model
                    .features
                    .push(feature("test:writer:feature#3-node", 3, tree_node()));
            }
            _ => unreachable!(),
        }
        let (bytes, invalid) = write(&ir);
        assert!(invalid.is_empty(), "{mutation}: {invalid:?}");
        assert!(bytes == without_features, "{mutation}");
    }
}

/// A procedural construction has one owning carrier (§3.4). The writer keeps
/// a construction that two carriers name with the first of them in identity
/// order and states the other as its retained cache (§3.3); it drops a
/// construction that no carrier names. Each charges one
/// `export:record.invalid` that names the construction, and the shared one
/// names both carriers. The two cube lines read back as lines.
#[test]
fn the_cadir_writer_keeps_one_owner_of_a_procedural_construction() {
    use crate::geometry::procedural_curves::ProceduralCurveDefinition;
    use crate::geometry::{CurveGeometry, ProceduralCurve, SolvedCurveGeometry};
    use crate::ids::ProceduralCurveId;

    const ORPHAN: &str = "test:writer:curve-construction#orphan";
    const SHARED: &str = "test:writer:curve-construction#shared";
    let mut ir = unit_cube().unwrap();
    let mut carriers = Vec::new();
    for carrier in &mut ir.geometry.curves[..2] {
        let CurveGeometry::Solved(solved) = carrier.geometry.clone() else {
            panic!("the unit cube's curves are solved");
        };
        assert!(matches!(solved, SolvedCurveGeometry::Line(_)));
        carrier.geometry = CurveGeometry::Procedural {
            construction: ProceduralCurveId::mint(SHARED).unwrap(),
            cache: Some(solved.clone()),
        };
        carriers.push((carrier.id.clone(), solved));
    }
    carriers.sort_by(|left, right| left.0.as_str().cmp(right.0.as_str()));
    for construction in [ORPHAN, SHARED] {
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            ProceduralCurveId::mint(construction).unwrap(),
            ProceduralCurveDefinition::Exact { cache: None },
        ));
    }
    assert!(ir.to_canonical_json().is_err());

    let (invalid, read) = written_with_losses(&ir, "record.invalid");
    assert_eq!(invalid.len(), 2, "{invalid:?}");
    let orphan = invalid.iter().find(|loss| loss.contains(ORPHAN)).unwrap();
    assert!(!orphan.contains(SHARED), "{orphan}");
    let shared = invalid.iter().find(|loss| loss.contains(SHARED)).unwrap();
    assert!(
        carriers
            .iter()
            .all(|(carrier, _)| shared.contains(carrier.as_str())),
        "{shared}"
    );
    let constructions = read
        .geometry
        .procedural_curves
        .iter()
        .map(|construction| construction.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(constructions, [SHARED]);
    assert_eq!(read.geometry.curves.len(), ir.geometry.curves.len());
    assert_eq!(read.geometry.edges.len(), ir.geometry.edges.len());
    let stated = |carrier: &crate::ids::CurveId| {
        read.geometry
            .curves
            .iter()
            .find(|curve| &curve.id == carrier)
            .unwrap()
            .geometry
            .clone()
    };
    let [(owner, owner_line), (released, released_line)] = carriers.as_slice() else {
        unreachable!();
    };
    assert_eq!(
        stated(owner),
        CurveGeometry::Procedural {
            construction: ProceduralCurveId::mint(SHARED).unwrap(),
            cache: Some(owner_line.clone()),
        }
    );
    assert_eq!(
        stated(released),
        CurveGeometry::Solved(released_line.clone())
    );
}

/// A stored state's delta is written as its own topology, so a construction
/// in it has one owning carrier of the delta (§3.4). The writer keeps a
/// shared construction with its first carrier and drops an unnamed one from
/// that delta alone: the evaluation and its other records stay.
#[test]
fn the_cadir_writer_keeps_a_stored_state_whose_delta_holds_an_unowned_construction() {
    use crate::geometry::procedural_curves::ProceduralCurveDefinition;
    use crate::geometry::{CurveGeometry, ProceduralCurve};
    use crate::ids::ProceduralCurveId;

    const ORPHAN: &str = "test:writer:curve-construction#orphan";
    const SHARED: &str = "test:writer:curve-construction#shared";
    let mut ir = crate::validate::design::fixture::document();
    let mut curves = ir.geometry.curves[..2].to_vec();
    let mut solved = Vec::new();
    for curve in &mut curves {
        let CurveGeometry::Solved(line) = curve.geometry.clone() else {
            panic!("the fixture's curves are solved");
        };
        curve.geometry = CurveGeometry::Procedural {
            construction: ProceduralCurveId::mint(SHARED).unwrap(),
            cache: Some(line.clone()),
        };
        solved.push((curve.id.clone(), line));
    }
    solved.sort_by(|left, right| left.0.as_str().cmp(right.0.as_str()));
    let evaluation = ir.design.evaluations[0].id.clone();
    let delta = &mut ir.design.evaluations[0]
        .content
        .as_mut()
        .expect("the fixture stores the state")
        .delta;
    let faces = delta.records.faces.len();
    delta.records.curves = curves;
    delta.records.procedural_curves = [ORPHAN, SHARED]
        .into_iter()
        .map(|construction| {
            ProceduralCurve::new(
                ProceduralCurveId::mint(construction).unwrap(),
                ProceduralCurveDefinition::Exact { cache: None },
            )
        })
        .collect();
    ir.finalize();
    assert!(ir.to_canonical_json().is_err());

    let (invalid, read) = written_with_losses(&ir, "record.invalid");
    assert_eq!(invalid.len(), 2, "{invalid:?}");
    assert!(
        invalid
            .iter()
            .all(|loss| loss.contains(evaluation.as_str())),
        "{invalid:?}"
    );
    let shared = invalid.iter().find(|loss| loss.contains(SHARED)).unwrap();
    assert!(
        solved
            .iter()
            .all(|(carrier, _)| shared.contains(carrier.as_str())),
        "{shared}"
    );
    assert!(
        invalid.iter().any(|loss| loss.contains(ORPHAN)),
        "{invalid:?}"
    );
    let stored = read
        .design
        .evaluations
        .iter()
        .find(|stored| stored.id == evaluation)
        .and_then(|stored| stored.content.as_ref())
        .expect("the evaluation keeps its stored state");
    let records = &stored.delta.records;
    assert_eq!(records.faces.len(), faces);
    let constructions = records
        .procedural_curves
        .iter()
        .map(|construction| construction.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(constructions, [SHARED]);
    let stated = |carrier: &crate::ids::CurveId| {
        records
            .curves
            .iter()
            .find(|curve| &curve.id == carrier)
            .unwrap()
            .geometry
            .clone()
    };
    let [(owner, owner_line), (released, released_line)] = solved.as_slice() else {
        unreachable!();
    };
    assert_eq!(
        stated(owner),
        CurveGeometry::Procedural {
            construction: ProceduralCurveId::mint(SHARED).unwrap(),
            cache: Some(owner_line.clone()),
        }
    );
    assert_eq!(
        stated(released),
        CurveGeometry::Solved(released_line.clone())
    );
}

/// A construction of a stored state's delta that no carrier of the delta
/// names takes as its owner an equal copy of the carrier of the state's base
/// that names it (§3.3, §5.4): the state reads the construction the delta
/// stores, and the write drops nothing.
#[test]
fn the_cadir_writer_copies_the_base_owner_of_a_delta_construction() {
    use crate::geometry::procedural_curves::ProceduralCurveDefinition;
    use crate::geometry::{CurveGeometry, ProceduralCurve};
    use crate::ids::ProceduralCurveId;

    const REPLACED: &str = "test:writer:curve-construction#replaced";
    let mut ir = crate::validate::design::fixture::document();
    let carrier = &mut ir.geometry.curves[0];
    let CurveGeometry::Solved(line) = carrier.geometry.clone() else {
        panic!("the fixture's curves are solved");
    };
    carrier.geometry = CurveGeometry::Procedural {
        construction: ProceduralCurveId::mint(REPLACED).unwrap(),
        cache: Some(line),
    };
    let owner = carrier.clone();
    let base = ProceduralCurve::new(
        ProceduralCurveId::mint(REPLACED).unwrap(),
        ProceduralCurveDefinition::Exact { cache: None },
    );
    ir.geometry.procedural_curves.push(base.clone());
    let replacement: ProceduralCurve = json::from_value(cadmpeg_core::json!({
        "id": REPLACED,
        "definition": {"kind": "unknown"}
    }))
    .unwrap();
    assert_ne!(replacement, base);
    let evaluation = ir.design.evaluations[0].id.clone();
    ir.design.evaluations[0]
        .content
        .as_mut()
        .expect("the fixture stores the state")
        .delta
        .records
        .procedural_curves = vec![replacement.clone()];
    ir.finalize();
    assert!(ir.to_canonical_json().is_err());

    let (invalid, read) = written_with_losses(&ir, "record.invalid");
    assert!(invalid.is_empty(), "{invalid:?}");
    let records = &read
        .design
        .evaluations
        .iter()
        .find(|stored| stored.id == evaluation)
        .and_then(|stored| stored.content.as_ref())
        .expect("the evaluation keeps its stored state")
        .delta
        .records;
    assert_eq!(records.procedural_curves, [replacement]);
    let copied = records
        .curves
        .iter()
        .find(|curve| curve.id == owner.id)
        .expect("the delta holds a copy of the owning carrier");
    assert_eq!(copied, &owner);
    assert_eq!(read.geometry.procedural_curves, [base]);
}

/// A construction the document does not hold has no row to keep: the wire
/// writes each carrier that names it from its cache, so two such carriers
/// charge no loss. The construction that no carrier names is dropped and
/// named alone.
#[test]
fn the_cadir_writer_charges_nothing_for_carriers_of_a_construction_it_does_not_hold() {
    use crate::geometry::procedural_curves::ProceduralCurveDefinition;
    use crate::geometry::{CurveGeometry, ProceduralCurve};
    use crate::ids::ProceduralCurveId;

    const ABSENT: &str = "test:writer:curve-construction#absent";
    const ORPHAN: &str = "test:writer:curve-construction#orphan";
    let mut ir = unit_cube().unwrap();
    let mut lines = Vec::new();
    for carrier in &mut ir.geometry.curves[..2] {
        let CurveGeometry::Solved(line) = carrier.geometry.clone() else {
            panic!("the unit cube's curves are solved");
        };
        carrier.geometry = CurveGeometry::Procedural {
            construction: ProceduralCurveId::mint(ABSENT).unwrap(),
            cache: Some(line.clone()),
        };
        lines.push((carrier.id.clone(), line));
    }
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        ProceduralCurveId::mint(ORPHAN).unwrap(),
        ProceduralCurveDefinition::Exact { cache: None },
    ));

    let (invalid, read) = written_with_losses(&ir, "record.invalid");
    let [orphan] = invalid.as_slice() else {
        panic!("one loss, for the construction no carrier names: {invalid:?}");
    };
    assert!(
        orphan.contains(ORPHAN) && !orphan.contains(ABSENT),
        "{orphan}"
    );
    assert!(read.geometry.procedural_curves.is_empty());
    for (carrier, line) in lines {
        let stated = read
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id == carrier)
            .unwrap();
        assert_eq!(stated.geometry, CurveGeometry::Solved(line));
    }
}

/// An expression whose tree has no canonical text is a record CADIR cannot
/// write (§3.4): the writer drops the record that holds it, writes the
/// rest, and names the record.
#[test]
fn the_cadir_writer_drops_a_record_whose_expression_does_not_print() {
    use crate::design::expr::{Expression, Neutral, Node};
    use crate::design::parameter::ParameterDefinition;

    let mut ir = unit_cube().unwrap();
    ir.design.parameters.push(negated_parameter("kept", 1));
    let mut empty = negated_parameter("empty", 1);
    empty.definition =
        ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::All(Vec::new()))));
    ir.design.parameters.push(empty);
    assert!(ir.to_canonical_json().is_err());

    let (invalid, read) = written_with_losses(&ir, "record.invalid");
    let [loss] = invalid.as_slice() else {
        panic!("one loss for the one record: {invalid:?}");
    };
    assert!(
        loss.contains("test:design:parameter#empty")
            && loss.contains("design.parameters")
            && !loss.contains("#kept"),
        "{loss}"
    );
    let kept = read
        .design
        .parameters
        .iter()
        .map(|parameter| parameter.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(kept, ["test:design:parameter#kept"]);
}

/// Sets each document-level field of `ir` to a value other than its default:
/// `fragment`, source metadata, tolerances and up axis.
fn state_document_fields(ir: &mut CadIr) {
    ir.fragment = true;
    ir.up_axis = Some(crate::up_axis::UpAxis::Y);
    ir.source = Some(
        json::from_value(cadmpeg_core::json!({
            "identity": {"kind": "unclassified", "format": "test"},
            "attributes": {},
        }))
        .unwrap(),
    );
    ir.tolerances.linear =
        crate::scalar::PositiveLength::new(ir.tolerances.linear.get() * 2.0).unwrap();
}

/// `written` holds no record and states each document-level field as `ir`
/// states it (§3.4).
fn assert_document_fields_without_records(ir: &CadIr, written: &CadIr) {
    assert_eq!(written.entity_count(), 0);
    assert!(written.native.0.is_empty());
    assert_eq!(written.fragment, ir.fragment);
    assert_eq!(written.scope(), ir.scope());
    assert_eq!(written.source, ir.source);
    assert_eq!(written.tolerances, ir.tolerances);
    assert_eq!(written.up_axis, ir.up_axis);
    assert!(written.up_axis.is_some());
}

/// An output from which every record was dropped is the CADIR document with
/// its document-level fields and no records, with `export:output.empty`
/// (§3.4): here the one record is refused.
#[test]
fn the_cadir_writer_writes_the_empty_document_where_it_drops_every_record() {
    use crate::design::expr::{Expression, Neutral, Node};
    use crate::design::parameter::ParameterDefinition;

    let mut ir = CadIr::empty();
    state_document_fields(&mut ir);
    let mut empty = negated_parameter("empty", 1);
    empty.definition =
        ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Any(Vec::new()))));
    ir.design.parameters.push(empty);

    let (losses, read) = written_with_losses(&ir, "output.empty");
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_document_fields_without_records(&ir, &read);
}

/// A scope that excludes every record the document holds leaves an output
/// from which every record was dropped: the CADIR document with its
/// document-level fields, its scope among them, and no records, with
/// `export:output.empty` (§3.4).
#[test]
fn the_cadir_writer_writes_the_empty_document_where_the_scope_excludes_every_record() {
    let mut ir = CadIr::empty();
    state_document_fields(&mut ir);
    ir.design.parameters.push(negated_parameter("kept", 1));
    let mut value = json::to_value(&ir).unwrap();
    value["scope"] = cadmpeg_core::json!({"model": true, "design": false, "process": false});
    let (read, _, _) = CadIr::read(
        value.to_string().as_bytes(),
        &crate::document::read::ReadOptions::default(),
    )
    .expect("the read keeps the scope as written")
    .without_sidecar();

    assert_ne!(read.scope(), cadmpeg_core::decode::ContentScope::full());

    let (losses, written) = written_with_losses(&read, "output.empty");
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_document_fields_without_records(&read, &written);
}

/// The CADIR wire leaves out the legacy model arenas (§3.4): a document whose
/// records all lie in them writes no record, so its output is the CADIR
/// document with its document-level fields and no records, with
/// `export:output.empty`.
#[test]
fn the_cadir_writer_writes_the_empty_document_for_records_the_wire_omits() {
    use crate::features::{
        Feature, FeatureContent, FeatureDefinition, FeatureId, FeatureOperation,
    };

    let mut ir = CadIr::empty();
    state_document_fields(&mut ir);
    ir.model.features.push(Feature {
        product_definition: None,
        id: FeatureId::mint("test:writer:feature#legacy").unwrap(),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::default(),
        source_tag: None,
        source_text: None,
        source_content: FeatureContent::default(),
        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::StoredGeometry {}),
        ),
        native_ref: None,
    });

    let (losses, written) = written_with_losses(&ir, "output.empty");
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_document_fields_without_records(&ir, &written);
}

/// A native record that names a record the scope excludes leaves the file
/// with it, and the write declares it dropped, so the report names it as an
/// omitted native record (Rule W3).
#[test]
fn the_cadir_writer_names_a_native_record_dropped_with_an_excluded_record() {
    const NEEDS: &str = "test:native:needs#1";
    let mut ir = crate::examples::unit_cube().expect("valid unit cube fixture");
    ir.design.parameters.push(negated_parameter("kept", 1));
    let target = ir.design.parameters[0].id.to_string();
    ir.native
        .namespace_mut(crate::design::names::CodecId::new("test").unwrap())
        .set_arena_records(
            "needs",
            vec![crate::NativeRecord::new(
                crate::ids::Identity::new(NEEDS).unwrap(),
                [("target".to_owned(), serde_json::Value::String(target))]
                    .into_iter()
                    .collect(),
            )
            .unwrap()],
        )
        .unwrap();
    let mut value = cadmpeg_core::serde_erase::json::to_value(&ir).unwrap();
    value["scope"] = cadmpeg_core::json!({"model": true, "design": false, "process": false});
    let (read, _, _) = CadIr::read(
        value.to_string().as_bytes(),
        &crate::document::read::ReadOptions::default(),
    )
    .expect("the read keeps the scope as written")
    .without_sidecar();

    let (omitted, written) = written_with_losses(&read, "native.records-omitted");
    assert!(written
        .native
        .namespace("test")
        .is_none_or(|namespace| namespace.arenas().values().all(Vec::is_empty)));
    assert_eq!(written.geometry.faces.len(), ir.geometry.faces.len());
    assert_eq!(
        omitted,
        [format!(
            "the CADIR write omits 1 native record(s) of `test` arena `needs` that the CADIR \
             write drops with a record it does not write: {NEEDS}"
        )]
    );
}

/// A write that leaves out records leaves out their annotations: those of an
/// evaluation the scope excludes and of each record of its delta go, and
/// those of a record the write keeps stay, as does a key that named no record
/// of the input (§3.2, §3.4).
#[test]
fn the_cadir_writer_drops_the_annotations_of_the_records_it_leaves_out() {
    use crate::annotations::{AnnotationKey, StreamHandle};
    let mut ir = crate::validate::design::fixture::document();
    let face = ir.geometry.faces[0].id.clone();
    let copy = ir.geometry.faces[0].clone();
    let evaluation = ir.design.evaluations[0].id.clone();
    ir.design.evaluations[0]
        .content
        .as_mut()
        .expect("the fixture stores the state")
        .delta
        .records
        .faces = vec![copy];
    ir.finalize();
    ir.set_scope(cadmpeg_core::decode::ContentScope::geometry());
    let qualified = AnnotationKey::in_delta(&evaluation, &face).to_string();
    let dangling = "test:design:face#missing";
    let stream = StreamHandle::new(crate::stream_name!("test:source"));
    let mut builder = crate::AnnotationBuilder::new();
    for key in [
        face.as_str(),
        evaluation.as_str(),
        qualified.as_str(),
        dangling,
    ] {
        builder.note(key, &stream, 0, None);
        builder.exactness(key, crate::provenance::Exactness::Inferred);
    }
    let mut fidelity = SourceFidelity::new(crate::hash::digest::Sha256Digest::digest(b"source"));
    fidelity.annotations = builder.build();

    let plan = CadirEncoder
        .plan(EncodeInput::new(&ir, Some(&fidelity)))
        .expect("a scope breach does not refuse the write");
    let annotations = plan
        .annotations()
        .expect("the write leaves out annotated records");
    for gone in [evaluation.as_str(), qualified.as_str()] {
        assert!(!annotations.provenance.contains_key(gone), "{gone}");
        assert!(!annotations.exactness().contains_key(gone), "{gone}");
    }
    for kept in [face.as_str(), dangling] {
        assert!(annotations.provenance.contains_key(kept), "{kept}");
        assert!(annotations.exactness().contains_key(kept), "{kept}");
    }
}

/// The annotations a CADIR write states are those of the document it writes
/// (§3.2, §3.4): the key of a record of an arena the wire omits goes, and the
/// key of a written design record or native record that shares its id with
/// such a record stays, as do the keys of the other written records.
#[test]
fn the_cadir_writer_states_the_annotations_of_the_records_it_writes() {
    use crate::annotations::{Removed, StreamHandle};
    use crate::design::feature::{Feature, FeatureDefinition, FeatureOperation, OperationFamily};
    use crate::features::FeatureId;

    const SHARED: &str = "test:writer:feature#shared";
    const NATIVE: &str = "test:writer:feature#native";
    const OMITTED: &str = "test:writer:feature#omitted";
    let legacy = |id: &str| crate::features::Feature {
        product_definition: None,
        id: FeatureId::mint(id).unwrap(),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::default(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),
        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            crate::features::FeatureDefinition::Operation(
                crate::features::FeatureOperation::StoredGeometry {},
            ),
        ),
        native_ref: None,
    };
    let mut ir = crate::examples::unit_cube().unwrap();
    ir.set_scope(cadmpeg_core::decode::ContentScope::full());
    let point = ir.geometry.points[0].id.as_str().to_owned();
    ir.model.features.push(legacy(OMITTED));
    ir.model.features.push(legacy(SHARED));
    ir.model.features.push(legacy(NATIVE));
    ir.native
        .namespace_mut(cadmpeg_core::text::CodecId::new("test".to_owned()).unwrap())
        .arenas_mut()
        .insert(
            cadmpeg_core::text::NonBlankString::new("records").unwrap(),
            vec![crate::native::NativeRecord::from_identity(
                crate::ids::Identity::new(NATIVE).unwrap(),
                [],
            )],
        );
    ir.design.features.push(Feature {
        unstated: None,
        id: FeatureId::mint(SHARED).unwrap(),
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::unresolved(OperationFamily::Extrude),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: None,
    });
    ir.finalize();
    let stream = StreamHandle::new(crate::stream_name!("test:source"));
    let mut builder = crate::AnnotationBuilder::new();
    for key in [point.as_str(), SHARED, NATIVE, OMITTED] {
        builder.note(key, &stream, 0, None);
    }
    assert_eq!(
        Removed::omitted_by_the_wire(&ir),
        Removed::before(&ir).after_writing(&ir),
        "a write that changes nothing else removes what the wire omits"
    );
    let mut fidelity = SourceFidelity::new(crate::hash::digest::Sha256Digest::digest(b"source"));
    fidelity.annotations = builder.build();

    let plan = CadirEncoder
        .plan(EncodeInput::new(&ir, Some(&fidelity)))
        .expect("the write does not refuse");
    let annotations = plan
        .annotations()
        .expect("a CADIR write with a fidelity states its annotations");
    let mut keys: Vec<&str> = annotations
        .provenance
        .keys()
        .map(crate::annotations::AnnotationKey::as_str)
        .collect();
    keys.sort_unstable();
    let mut expected = vec![point.as_str(), SHARED, NATIVE];
    expected.sort_unstable();
    assert_eq!(keys, expected);
}

#[test]
fn a_cadir_rewrite_names_records_lost_in_the_read_and_omits_its_stubs() {
    let mut wire = json::to_value(unit_cube().unwrap()).unwrap();
    let point = wire["geometry"]["points"][0].as_object_mut().unwrap();
    point.remove("position");
    point.insert("future_position".into(), cadmpeg_core::json!([0, 0, 0]));
    let read = CadIr::read(
        wire.to_string().as_bytes(),
        &crate::document::read::ReadOptions::default(),
    )
    .unwrap();
    let (mut ir, report, fidelity) = read.without_sidecar();
    let dropped: Vec<String> = report
        .iter()
        .filter_map(crate::unknown::part::charged)
        .flat_map(|(_, ids)| ids.iter().cloned())
        .collect();
    assert!(!dropped.is_empty());
    ir.tolerances.linear =
        crate::scalar::PositiveLength::new(ir.tolerances.linear.get() * 2.0).unwrap();
    let plan = CadirEncoder
        .plan(EncodeInput::new(&ir, Some(&fidelity)))
        .unwrap();
    let loss = plan
        .report()
        .losses
        .iter()
        .find(|loss| loss.code.local_code() == "source.dropped")
        .unwrap();
    for id in dropped {
        assert!(loss.message.contains(&id), "{id}: {}", loss.message);
    }
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let written = CadIr::from_json(std::str::from_utf8(&bytes).unwrap()).unwrap();
    assert!(written.native_unknowns("cadir").unwrap().is_empty());
    assert!(crate::codec::write::loss::carried_source_losses(
        Some(&fidelity),
        &WritePath::VerbatimReplay
    )
    .is_empty());
}

#[test]
fn a_cadir_rewrite_drops_stubs_from_repeated_records() {
    let mut wire = json::to_value(unit_cube().unwrap()).unwrap();
    let points = wire["geometry"]["points"].as_array_mut().unwrap();
    let mut duplicate = points[0].clone();
    duplicate["native_ref"] = cadmpeg_core::json!("different");
    points.insert(1, duplicate);
    let (ir, _, fidelity) = CadIr::read(
        wire.to_string().as_bytes(),
        &crate::document::read::ReadOptions::default(),
    )
    .unwrap()
    .without_sidecar();
    assert_eq!(ir.native_unknowns("cadir").unwrap().len(), 2);
    let plan = CadirEncoder
        .plan(EncodeInput::new(&ir, Some(&fidelity)))
        .unwrap();
    assert!(plan
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "source.dropped"));
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let written = CadIr::from_json(std::str::from_utf8(&bytes).unwrap()).unwrap();
    assert!(written.native_unknowns("cadir").unwrap().is_empty());
}

#[test]
fn a_cadir_rewrite_names_a_given_up_record_without_an_id_by_its_path() {
    let mut wire = json::to_value(unit_cube().unwrap()).unwrap();
    let point = wire["geometry"]["points"][0].as_object_mut().unwrap();
    point.remove("id");
    point.insert("future_member".into(), cadmpeg_core::json!(true));
    let (ir, _, fidelity) = CadIr::read(
        wire.to_string().as_bytes(),
        &crate::document::read::ReadOptions::default(),
    )
    .unwrap()
    .without_sidecar();
    let plan = CadirEncoder
        .plan(EncodeInput::new(&ir, Some(&fidelity)))
        .unwrap();
    let loss = plan
        .report()
        .losses
        .iter()
        .find(|loss| loss.code.local_code() == "source.dropped")
        .unwrap();
    assert!(loss.message.contains("geometry.points"), "{}", loss.message);
}
