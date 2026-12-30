// SPDX-License-Identifier: Apache-2.0
//! Integration tests for `#5802`: manufacturing operation links to work
//! instructions and inspection evidence, AP242 Edition 4 task-method control
//! graphs, standalone edition validation, and lossless export refusal.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_test_support::EditableDecodeResult;

use crate::dialect::StepSchema;
use crate::loss::StepLossCode;
use crate::manufacturing::{
    ActionRelationshipRole, MethodGraphRepresentation, StepManufacturingOperationHistory,
    StepTaskMethodGraph, StepWorkInstructionDoc, TaskElementKind, TaskRelationRole,
};
use crate::reader::validation::ap242_rules::{
    validate_part21_bytes, Ap242Edition, RuleOutcome, ValidationRequest,
};
use crate::{ManufacturingLinksExportPolicy, StepCodec, StepWriteOptions};

const AP242_E3_SCHEMA: &str =
    "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 4 1 4 }";
const AP242_E4_SCHEMA: &str =
    "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 7 1 4 }";

fn wrap_exchange(schema: &str, data: &str) -> String {
    format!(
        "ISO-10303-21;\n\
         HEADER;\n\
         FILE_DESCRIPTION(('synthetic manufacturing links test'),'2;1');\n\
         FILE_NAME('mfg.step','2026-12-30T00:00:00',(''),(''),'','','');\n\
         FILE_SCHEMA(('{schema}'));\n\
         ENDSEC;\n\
         DATA;\n\
         #1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #3=(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());\n\
         #4=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3)) REPRESENTATION_CONTEXT('model','3D'));\n\
         #5=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #6=DIRECTION('',(0.,0.,1.));\n\
         #7=DIRECTION('',(1.,0.,0.));\n\
         #8=AXIS2_PLACEMENT_3D('',#5,#6,#7);\n\
         #9=SHAPE_REPRESENTATION('',(#8),#4);\n\
         {data}\n\
         ENDSEC;\n\
         END-ISO-10303-21;\n"
    )
}

#[derive(Default, Clone, Copy)]
enum FixtureVariant {
    #[default]
    Normal,
    DropDoc,
    CycleEdge,
}

#[derive(Default, Clone, Copy)]
struct PairedFixtureOpts {
    reordered: bool,
    shared_doc_only: bool,
    variant: FixtureVariant,
}

fn paired_operations_data(
    part_id: &str,
    op_b_id: &str,
    obs_b_id: &str,
    opts: PairedFixtureOpts,
) -> String {
    let PairedFixtureOpts {
        reordered,
        shared_doc_only,
        variant,
    } = opts;
    let drop_doc = matches!(variant, FixtureVariant::DropDoc);
    let cycle_edge = matches!(variant, FixtureVariant::CycleEdge);
    let base = format!(
        "#10=PRODUCT('{part_id}','Housing','',());\n\
         #11=PRODUCT_DEFINITION_FORMATION('1','',#10);\n\
         #12=PRODUCT_DEFINITION('design','',#11,#13);\n\
         #13=PRODUCT_DEFINITION_CONTEXT('part definition',#14,'design');\n\
         #14=APPLICATION_CONTEXT('managed model based 3d engineering');\n\
         #15=PRODUCT_DEFINITION_SHAPE('','',#12);\n\
         #16=SHAPE_ASPECT('BORE-1','primary bore',#15,.T.);\n\
         #17=DOCUMENT_TYPE('work instruction');\n\
         #18=DOCUMENT('WI-BORE','Bore Instruction','Primary rev',#17);\n\
         #19=IDENTIFICATION_ROLE('version','');\n\
         #20=APPLIED_IDENTIFICATION_ASSIGNMENT('A',#19,(#18));\n\
         #21=DOCUMENT('WI-BORE','Bore Instruction','Updated rev',#17);\n\
         #22=APPLIED_IDENTIFICATION_ASSIGNMENT('B',#19,(#21));\n\
         #30=ACTION_METHOD('machine_bore','rough and finish','bore machined','create bore');\n\
         #31=ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS('inspect_bore','measure bore','diameter recorded','verify bore',(#18));\n\
         #32=ACTION_METHOD('rework_bore','rework bore','bore adjusted','correct size');\n\
         #40=ORGANIZATION('ORG-MFG','Shop Floor',$);\n\
         #41=ORGANIZATION_ROLE('executor');\n\
         #42=PERSON('P-INSP','Inspector','One',$,$,$);\n\
         #43=PERSON_AND_ORGANIZATION(#42,#40);\n\
         #44=PERSON_AND_ORGANIZATION_ROLE('inspector');\n\
         #60=REPRESENTATION_CONTEXT('inspection','evidence');\n"
    );
    let base = if drop_doc {
        base.replace(
            "#18=DOCUMENT('WI-BORE','Bore Instruction','Primary rev',#17);\n",
            "",
        )
    } else {
        base
    };

    let op_a = "#50=EXECUTED_ACTION('Machine A','initial machining',#30);\n\
                #51=ID_ATTRIBUTE('OP-A',#50);\n";
    let op_b = format!(
        "#52=EXECUTED_ACTION('Inspect Bore','first inspection',#31);\n\
         #53=ID_ATTRIBUTE('{op_b_id}',#52);\n"
    );
    let op_c = "#54=EXECUTED_ACTION('Rework C','rework operation',#32);\n\
                #55=ID_ATTRIBUTE('OP-C',#54);\n";
    let op_d = "#56=EXECUTED_ACTION('Inspect D','post-rework inspection',#31);\n\
                #57=ID_ATTRIBUTE('OP-D',#56);\n";
    let actions = if reordered {
        format!("{op_d}{op_c}{op_b}{op_a}")
    } else {
        format!("{op_a}{op_b}{op_c}{op_d}")
    };

    let cd_rel =
        "#72=ACTION_RELATIONSHIP('precedence','rework before final inspection',#54,#56);\n";
    let ad_rel = if cycle_edge {
        "#73=ACTION_RELATIONSHIP('precedence','cycle back edge',#56,#50);\n"
    } else {
        "#73=ACTION_RELATIONSHIP('trace','original machining trace',#50,#56);\n"
    };
    let rels = if reordered {
        format!(
            "{ad_rel}\
             {cd_rel}\
             #71=ACTION_RELATIONSHIP('precedence','inspect before rework',#52,#54);\n\
             #70=ACTION_RELATIONSHIP('precedence','machine before inspect',#50,#52);\n"
        )
    } else {
        format!(
            "#70=ACTION_RELATIONSHIP('precedence','machine before inspect',#50,#52);\n\
             #71=ACTION_RELATIONSHIP('precedence','inspect before rework',#52,#54);\n\
             {cd_rel}\
             {ad_rel}"
        )
    };

    let d_doc_ref = if shared_doc_only {
        String::new()
    } else {
        "#75=APPLIED_DOCUMENT_REFERENCE(#21,'doc_rev_b',(#56));\n".to_owned()
    };

    let rest = format!(
        "#80=APPLIED_ACTION_ASSIGNMENT(#50,(#12,#16));\n\
         #81=APPLIED_ACTION_ASSIGNMENT(#52,(#12,#16));\n\
         #82=APPLIED_ACTION_ASSIGNMENT(#54,(#12,#16));\n\
         #83=APPLIED_ACTION_ASSIGNMENT(#56,(#12,#16));\n\
         #84=APPLIED_ORGANIZATION_ASSIGNMENT(#40,#41,(#50,#54));\n\
         #85=APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT(#43,#44,(#52,#56));\n\
         #90=ACTION_PROPERTY('bore_diameter','first inspection reading',#52);\n\
         #91=MEASURE_REPRESENTATION_ITEM('{obs_b_id}',LENGTH_MEASURE(10.02),#1);\n\
         #92=ID_ATTRIBUTE('{obs_b_id}',#91);\n\
         #93=REPRESENTATION('obs_b',(#91),#60);\n\
         #94=ACTION_PROPERTY_REPRESENTATION('bore_diameter',$,#90,#93);\n\
         #95=ACTION_PROPERTY('bore_diameter','second inspection reading',#56);\n\
         #96=MEASURE_REPRESENTATION_ITEM('OBS-D-1',LENGTH_MEASURE(10.02),#1);\n\
         #97=ID_ATTRIBUTE('OBS-D-1',#96);\n\
         #98=REPRESENTATION('obs_d',(#96),#60);\n\
         #99=ACTION_PROPERTY_REPRESENTATION('bore_diameter',$,#95,#98);\n"
    );

    format!("{base}{actions}{rels}{d_doc_ref}{rest}")
}

fn task_method_graph_data(
    reorder_checks: bool,
    drop_exit_ref: bool,
    drop_selected_version: bool,
) -> String {
    let checks = if reorder_checks {
        "#207=(ACTION_METHOD('check_2','roundness check','roundness','check') TASK_ELEMENT());\n\
         #217=ID_ATTRIBUTE('CHK-2',#207);\n\
         #206=(ACTION_METHOD('check_1','diameter check','diameter','check') TASK_ELEMENT());\n\
         #216=ID_ATTRIBUTE('CHK-1',#206);\n"
    } else {
        "#206=(ACTION_METHOD('check_1','diameter check','diameter','check') TASK_ELEMENT());\n\
         #216=ID_ATTRIBUTE('CHK-1',#206);\n\
         #207=(ACTION_METHOD('check_2','roundness check','roundness','check') TASK_ELEMENT());\n\
         #217=ID_ATTRIBUTE('CHK-2',#207);\n"
    };
    let exit_rel = if drop_exit_ref {
        String::new()
    } else {
        "#234=TASK_ELEMENT_RELATIONSHIP('loop exit','exit on pass',#203,#204);\n".to_owned()
    };
    let rework_version_rel = if drop_selected_version {
        String::new()
    } else {
        "#238=ACTION_METHOD_RELATIONSHIP('invoked task method version','rework uses v1',#209,#201);\n"
            .to_owned()
    };

    format!(
        "#200=(ACTION_METHOD('bore_plan','master bore plan','plan','process') TASK_METHOD());\n\
         #210=ID_ATTRIBUTE('TM-BORE',#200);\n\
         #201=(ACTION_METHOD('bore_plan_v1','version 1','v1','process') TASK_METHOD_VERSION());\n\
         #211=ID_ATTRIBUTE('TMV-1',#201);\n\
         #221=(ACTION_METHOD('bore_plan_v2','version 2','v2','process') TASK_METHOD_VERSION());\n\
         #222=ID_ATTRIBUTE('TMV-2',#221);\n\
         #202=(ACTION_METHOD('bore_seq','main sequence','seq','order') TASK_ELEMENT() TASK_ELEMENT_SEQUENCE());\n\
         #212=ID_ATTRIBUTE('SEQ-MAIN',#202);\n\
         #203=(ACTION_METHOD('rework_loop','diameter < 10.02','retry','loop') TASK_ELEMENT() LOOPING_ELEMENT());\n\
         #213=ID_ATTRIBUTE('LOOP-1',#203);\n\
         #204=(ACTION_METHOD('loop_exit','exit loop','stop','exit') TASK_ELEMENT() EXIT_LOOP());\n\
         #214=ID_ATTRIBUTE('EXIT-1',#204);\n\
         #205=(ACTION_METHOD('concurrent_checks','parallel checks','both','check') TASK_ELEMENT() CONCURRENT_TASK_ELEMENT());\n\
         #215=ID_ATTRIBUTE('CONC-1',#205);\n\
         {checks}\
         #208=(ACTION_METHOD('decision_after_inspect','bore_diameter == 10.02','branch','decide') ACTION_METHOD_TO_SELECT_FROM() TASK_ELEMENT() DECISION_POINT());\n\
         #218=ID_ATTRIBUTE('DEC-1',#208);\n\
         #209=(ACTION_METHOD('invoke_rework','invoke rework method','invoke','rework') TASK_ELEMENT() TASK_INVOCATION());\n\
         #219=ID_ATTRIBUTE('INV-REWORK',#209);\n\
         #220=(ACTION_METHOD('invoke_machine','invoke machine method','invoke','machine') TASK_ELEMENT() TASK_INVOCATION());\n\
         #223=ID_ATTRIBUTE('INV-MACHINE',#220);\n\
         #230=TASK_METHOD_RELATIONSHIP('version','v1 of plan',#200,#201);\n\
         #231=TASK_METHOD_RELATIONSHIP('version','v2 of plan',#200,#221);\n\
         #232=TASK_ELEMENT_RELATIONSHIP('sequence','step 1',#202,#208);\n\
         #233=TASK_ELEMENT_RELATIONSHIP('decision alternative','diameter out of tolerance',#208,#203);\n\
         {exit_rel}\
         #235=TASK_ELEMENT_RELATIONSHIP('concurrent member','check 1 member',#205,#206);\n\
         #236=TASK_ELEMENT_RELATIONSHIP('concurrent member','check 2 member',#205,#207);\n\
         #237=ACTION_METHOD_RELATIONSHIP('invoked task method version','machine uses v1',#220,#201);\n\
         {rework_version_rel}\
         #239=TASK_ELEMENT_RELATIONSHIP('loop body','invoke rework in loop',#203,#209);\n"
    )
}

fn decode_bytes(bytes: &[u8]) -> EditableDecodeResult {
    EditableDecodeResult::from(
        StepCodec::default()
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("STEP decode"),
    )
}

fn read_histories(result: &EditableDecodeResult) -> Vec<StepManufacturingOperationHistory> {
    let Some(ns) = result.ir().native.namespace_any("step") else {
        return Vec::new();
    };
    let Some(arena) = ns
        .arenas()
        .get(crate::native::MANUFACTURING_OPERATIONS_ARENA)
    else {
        return Vec::new();
    };
    arena
        .iter()
        .map(|rec| {
            let value = cadmpeg_core::serde_erase::json::to_value(rec).expect("json value");
            cadmpeg_core::serde_erase::json::from_value(value).expect("history")
        })
        .collect()
}

fn read_task_graphs(result: &EditableDecodeResult) -> Vec<StepTaskMethodGraph> {
    let Some(ns) = result.ir().native.namespace_any("step") else {
        return Vec::new();
    };
    let Some(arena) = ns.arenas().get(crate::native::TASK_METHOD_GRAPHS_ARENA) else {
        return Vec::new();
    };
    arena
        .iter()
        .map(|rec| {
            let value = cadmpeg_core::serde_erase::json::to_value(rec).expect("json value");
            cadmpeg_core::serde_erase::json::from_value(value).expect("task graph")
        })
        .collect()
}

fn strip_source_entities(
    history: &StepManufacturingOperationHistory,
) -> StepManufacturingOperationHistory {
    let mut cleaned = history.clone();
    for doc in &mut cleaned.documents {
        doc.source_entity = None;
    }
    for method in &mut cleaned.methods {
        method.source_entity = None;
    }
    for op in &mut cleaned.operations {
        op.source_entity = None;
        for obs in &mut op.observations {
            obs.source_entity = None;
        }
    }
    for rel in &mut cleaned.relationships {
        rel.source_entity = None;
    }
    cleaned
}

fn strip_graph_source_entities(graph: &StepTaskMethodGraph) -> StepTaskMethodGraph {
    let mut cleaned = graph.clone();
    for m in &mut cleaned.task_methods {
        m.source_entity = None;
    }
    for v in &mut cleaned.task_method_versions {
        v.source_entity = None;
    }
    for el in &mut cleaned.elements {
        el.source_entity = None;
    }
    for rel in &mut cleaned.relationships {
        rel.source_entity = None;
    }
    cleaned
}

#[test]
fn paired_fixture_and_reordered_actions_preserve_exact_operation_graph() {
    let ordered = wrap_exchange(
        AP242_E3_SCHEMA,
        &paired_operations_data(
            "PART-SN-001",
            "OP-B",
            "OBS-B-1",
            PairedFixtureOpts::default(),
        ),
    );
    let reordered = wrap_exchange(
        AP242_E3_SCHEMA,
        &paired_operations_data(
            "PART-SN-001",
            "OP-B",
            "OBS-B-1",
            PairedFixtureOpts {
                reordered: true,
                ..PairedFixtureOpts::default()
            },
        ),
    );

    let res_ordered = decode_bytes(ordered.as_bytes());
    let res_reordered = decode_bytes(reordered.as_bytes());

    let h_ord = read_histories(&res_ordered);
    let h_reord = read_histories(&res_reordered);
    assert_eq!(h_ord.len(), 1);
    assert_eq!(h_reord.len(), 1);

    let h = &h_ord[0];
    assert_eq!(strip_source_entities(h), strip_source_entities(&h_reord[0]));
    assert!(
        h.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        h.diagnostics
    );
    assert_eq!(h.operations.len(), 4);
    assert_eq!(h.relationships.len(), 4);

    // Explicit role preservation: A -> D is trace (NOT precedence).
    let ad = h
        .relationships
        .iter()
        .find(|r| r.from_key == "OP-A" && r.to_key == "OP-D")
        .expect("A -> D link");
    assert_eq!(ad.role, ActionRelationshipRole::Trace);
    assert!(!ad.is_precedence);

    // B and D share the same ACTION_METHOD, use different document revisions,
    // and report 10.02 mm as two distinct observations.
    let op_b = h.operations.iter().find(|o| o.key == "OP-B").expect("OP-B");
    let op_d = h.operations.iter().find(|o| o.key == "OP-D").expect("OP-D");
    assert_eq!(op_b.method_key, op_d.method_key);
    assert_eq!(h.effective_document_keys(op_b), vec!["WI-BORE@A"]);
    assert_eq!(
        h.effective_document_keys(op_d),
        vec!["WI-BORE@A", "WI-BORE@B"]
    );
    assert_eq!(op_b.target_part.as_deref(), Some("PART-SN-001@1"));
    assert_eq!(op_b.target_feature.as_deref(), Some("BORE-1"));
    assert_eq!(op_b.responsibilities.len(), 1);
    assert!(op_b.responsibilities[0].is_person_and_organization);
    assert_eq!(op_b.observations.len(), 1);
    assert_eq!(op_d.observations.len(), 1);
    assert_ne!(op_b.observations[0].id, op_d.observations[0].id);
    assert_eq!(op_b.observations[0].value_mm, Some(10.02));
    assert_eq!(op_d.observations[0].value_mm, Some(10.02));
}

#[test]
fn changing_only_document_at_d_preserves_b_and_reopens_without_source() {
    let source = wrap_exchange(
        AP242_E3_SCHEMA,
        &paired_operations_data(
            "PART-SN-001",
            "OP-B",
            "OBS-B-1",
            PairedFixtureOpts {
                shared_doc_only: true,
                ..PairedFixtureOpts::default()
            },
        ),
    );
    let mut decoded = decode_bytes(source.as_bytes());
    let mut histories = read_histories(&decoded);
    assert_eq!(histories.len(), 1);
    let history = &mut histories[0];

    // Add WI-BORE@B doc override ONLY on OP-D; keep shared method and earlier results intact.
    assert!(history.documents.iter().any(|d| d.key == "WI-BORE@A"));
    history.documents.push(StepWorkInstructionDoc {
        key: "WI-BORE@B".to_owned(),
        doc_id: Some("WI-BORE".to_owned()),
        name: Some("Bore Instruction".to_owned()),
        description: Some("Updated rev".to_owned()),
        kind: Some("work instruction".to_owned()),
        revision: Some("B".to_owned()),
        location: None,
        source_entity: None,
        resolved: true,
    });
    assert!(history.set_operation_documents("OP-D", vec!["WI-BORE@B".to_owned()]));
    let method_docs_after = &history
        .methods
        .iter()
        .find(|m| m.name == "inspect_bore")
        .expect("method")
        .document_keys;
    assert_eq!(method_docs_after, &vec!["WI-BORE@A".to_owned()]);

    // Persist edited history into CADIR native arena using a codec write/re-encode pass.
    let mut ir = decoded.ir().clone();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(source.as_bytes(), &arena, &policy)
            .expect("ctx");
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("step"))
        .set_arena(
            &ctx,
            crate::native::MANUFACTURING_OPERATIONS_ARENA,
            &histories,
        )
        .expect("update native arena");

    // Export to AP242 Edition 3 with NO source fidelity sidecar.
    let mut exported = Vec::new();
    let plan = StepCodec::default()
        .plan(EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("step:ap242-e3")))
        .expect("plan export");
    plan.write_to(&mut exported).expect("write export");

    // Reopen exported file without source.
    let reopened = decode_bytes(&exported);
    let reopened_histories = read_histories(&reopened);
    assert_eq!(reopened_histories.len(), 1);
    let rh = &reopened_histories[0];
    let rb = rh
        .operations
        .iter()
        .find(|o| o.key == "OP-B")
        .expect("OP-B");
    let rd = rh
        .operations
        .iter()
        .find(|o| o.key == "OP-D")
        .expect("OP-D");
    assert_eq!(rh.effective_document_keys(rb), vec!["WI-BORE@A"]);
    assert_eq!(rh.effective_document_keys(rd), vec!["WI-BORE@B"]);
    assert_ne!(rb.observations[0].id, rd.observations[0].id);
    assert_eq!(rb.observations[0].value_mm, Some(10.02));
    assert_eq!(rd.observations[0].value_mm, Some(10.02));
    // Touch decoded so it is not flagged unused.
    let _ = &mut decoded;
}

#[test]
fn missing_document_and_precedence_cycle_report_affected_steps() {
    let missing_doc = wrap_exchange(
        AP242_E3_SCHEMA,
        &paired_operations_data(
            "PART-SN-001",
            "OP-B",
            "OBS-B-1",
            PairedFixtureOpts {
                variant: FixtureVariant::DropDoc,
                ..PairedFixtureOpts::default()
            },
        ),
    );
    let res_doc = decode_bytes(missing_doc.as_bytes());
    assert!(res_doc
        .report()
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::OperationDocumentUnresolved.kind()));
    let h_doc = &read_histories(&res_doc)[0];
    assert!(h_doc.diagnostics.iter().any(
        |d| d.code == "operation.document_unresolved" && d.affected.iter().any(|a| a == "OP-B")
    ));
    let val_doc = validate_part21_bytes(
        missing_doc.as_bytes(),
        &ValidationRequest::new("missing_doc", Some("step:ap242-e3")),
    );
    assert!(val_doc.has_failure("AP242-E3::manufacturing_operation_links"));

    let cycled = wrap_exchange(
        AP242_E3_SCHEMA,
        &paired_operations_data(
            "PART-SN-001",
            "OP-B",
            "OBS-B-1",
            PairedFixtureOpts {
                variant: FixtureVariant::CycleEdge,
                ..PairedFixtureOpts::default()
            },
        ),
    );
    let res_cyc = decode_bytes(cycled.as_bytes());
    assert!(res_cyc
        .report()
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::OperationPrecedenceCycle.kind()));
    let h_cyc = &read_histories(&res_cyc)[0];
    assert!(h_cyc
        .diagnostics
        .iter()
        .any(|d| d.code == "precedence.cycle"
            && d.affected.iter().any(|a| a == "OP-C")
            && d.affected.iter().any(|a| a == "OP-D")));
    let val_cyc = validate_part21_bytes(
        cycled.as_bytes(),
        &ValidationRequest::new("cycle", Some("step:ap242-e3")),
    );
    assert!(val_cyc.has_failure("AP242-E3::manufacturing_operation_links"));
}

#[test]
fn second_part_with_same_label_and_local_id_isolates_observations() {
    let p1 = wrap_exchange(
        AP242_E3_SCHEMA,
        &paired_operations_data(
            "PART-SN-001",
            "OP-B",
            "OBS-SAME",
            PairedFixtureOpts::default(),
        ),
    );
    let p2 = wrap_exchange(
        AP242_E3_SCHEMA,
        &paired_operations_data(
            "PART-SN-002",
            "OP-B",
            "OBS-SAME",
            PairedFixtureOpts::default(),
        ),
    );
    let h1 = &read_histories(&decode_bytes(p1.as_bytes()))[0];
    let h2 = &read_histories(&decode_bytes(p2.as_bytes()))[0];
    let b1 = h1
        .operations
        .iter()
        .find(|o| o.key == "OP-B")
        .expect("OP-B p1");
    let b2 = h2
        .operations
        .iter()
        .find(|o| o.key == "OP-B")
        .expect("OP-B p2");
    assert_eq!(b1.label, b2.label);
    assert_eq!(b1.local_id, b2.local_id);
    assert_ne!(b1.id, b2.id);
    assert_ne!(b1.observations[0].id, b2.observations[0].id);
}

#[test]
fn e4_task_method_graph_distinguishes_legal_loop_from_precedence_cycle_and_survives_reorder() {
    let data = format!(
        "{}\n{}",
        paired_operations_data(
            "PART-SN-001",
            "OP-B",
            "OBS-B-1",
            PairedFixtureOpts::default()
        ),
        task_method_graph_data(false, false, false)
    );
    let data_reordered = format!(
        "{}\n{}",
        paired_operations_data(
            "PART-SN-001",
            "OP-B",
            "OBS-B-1",
            PairedFixtureOpts {
                reordered: true,
                ..PairedFixtureOpts::default()
            },
        ),
        task_method_graph_data(true, false, false)
    );
    let e4 = wrap_exchange(AP242_E4_SCHEMA, &data);
    let e4_reord = wrap_exchange(AP242_E4_SCHEMA, &data_reordered);

    let res = decode_bytes(e4.as_bytes());
    let res_reord = decode_bytes(e4_reord.as_bytes());

    let histories = read_histories(&res);
    let graphs = read_task_graphs(&res);
    let graphs_reord = read_task_graphs(&res_reord);
    assert_eq!(histories.len(), 1);
    assert_eq!(graphs.len(), 1);

    // Legal loop creates NO precedence cycle and NO extra invocation.
    assert!(histories[0].diagnostics.is_empty());
    let mut g = graphs[0].clone();
    assert_eq!(g.representation, MethodGraphRepresentation::UsableGraph);
    assert!(
        g.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        g.diagnostics
    );
    assert_eq!(
        strip_graph_source_entities(&g),
        strip_graph_source_entities(&graphs_reord[0])
    );
    assert_eq!(g.invocation_count(), 2);

    // Concurrent checks acquire NO precedence edge between them.
    let no_conc_prec = !g.relationships.iter().any(|r| {
        r.role.is_precedence()
            && ((r.from_key == "CHK-1" && r.to_key == "CHK-2")
                || (r.from_key == "CHK-2" && r.to_key == "CHK-1"))
    });
    assert!(no_conc_prec);

    // Change only the TASK_METHOD_VERSION invoked for rework; earlier invocation stays on TMV-1.
    assert!(g.set_invocation_version("INV-REWORK", "TMV-2".to_owned()));
    let inv_rework = g
        .elements
        .iter()
        .find(|e| e.key == "INV-REWORK")
        .expect("rework inv");
    let inv_machine = g
        .elements
        .iter()
        .find(|e| e.key == "INV-MACHINE")
        .expect("machine inv");
    assert_eq!(inv_rework.invoked_version_key.as_deref(), Some("TMV-2"));
    assert_eq!(inv_machine.invoked_version_key.as_deref(), Some("TMV-1"));
    assert_eq!(inv_machine.kind, TaskElementKind::TaskInvocation);

    // Standalone E4 validator passes both checks.
    let report = validate_part21_bytes(
        e4.as_bytes(),
        &ValidationRequest::new("e4_full", Some("step:ap242-e4")),
    );
    assert!(!report.has_failure("AP242-E4::manufacturing_operation_links"));
    assert!(!report.has_failure("AP242-E4::task_method_graph_constraints"));
    assert!(report
        .findings_for("AP242-E4::task_method_graph_constraints")
        .iter()
        .any(|f| f.result == RuleOutcome::Pass));
}

#[test]
fn incomplete_exit_or_version_and_edition_loss_boundary_refusal() {
    // Variant 1: missing EXIT_LOOP reference.
    let no_exit = wrap_exchange(AP242_E4_SCHEMA, &task_method_graph_data(false, true, false));
    let res_no_exit = decode_bytes(no_exit.as_bytes());
    let g_no_exit = &read_task_graphs(&res_no_exit)[0];
    assert!(g_no_exit
        .diagnostics
        .iter()
        .any(|d| d.code == "loop.exit_missing" && d.affected == vec!["LOOP-1"]));
    assert!(res_no_exit
        .report()
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::TaskMethodLinkIncomplete.kind()));
    let val_no_exit = validate_part21_bytes(
        no_exit.as_bytes(),
        &ValidationRequest::new("no_exit", Some("step:ap242-e4")),
    );
    assert!(val_no_exit.has_failure("AP242-E4::task_method_graph_constraints"));
    assert!(!val_no_exit.has_failure("AP242-E4::manufacturing_operation_links"));

    // Variant 2: missing selected TASK_METHOD_VERSION.
    let no_ver = wrap_exchange(AP242_E4_SCHEMA, &task_method_graph_data(false, false, true));
    let res_no_ver = decode_bytes(no_ver.as_bytes());
    let g_no_ver = &read_task_graphs(&res_no_ver)[0];
    assert!(g_no_ver
        .diagnostics
        .iter()
        .any(|d| d.code == "task_invocation.version_missing" && d.affected == vec!["INV-REWORK"]));
    assert!(g_no_ver
        .relationships
        .iter()
        .any(|r| r.role == TaskRelationRole::LoopExit));

    // Edition mismatch: task-method graph inside AP242-E3 fails standalone validation.
    let e3_with_tasks = wrap_exchange(
        AP242_E3_SCHEMA,
        &task_method_graph_data(false, false, false),
    );
    let res_e3_tasks = decode_bytes(e3_with_tasks.as_bytes());
    assert_eq!(
        read_task_graphs(&res_e3_tasks)[0].representation,
        MethodGraphRepresentation::RetainedOpaque
    );
    assert!(res_e3_tasks
        .report()
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::TaskMethodSchemaMismatch.kind()));
    for (ed, label) in [
        (Ap242Edition::E1, "AP242-E1"),
        (Ap242Edition::E2, "AP242-E2"),
        (Ap242Edition::E3, "AP242-E3"),
    ] {
        let wrong_ed = wrap_exchange(
            ed.file_schema_identifier(),
            &task_method_graph_data(false, false, false),
        );
        let vr = validate_part21_bytes(
            wrong_ed.as_bytes(),
            &ValidationRequest::new("wrong_ed", Some(ed.file_schema_identifier())),
        );
        assert!(vr.has_failure(&format!("{label}::task_method_graph_constraints")));
    }

    // Export E4 task-method graph to AP242-E3 and AP203-E1: named losses + lossless refusal.
    let e4_full = wrap_exchange(
        AP242_E4_SCHEMA,
        &format!(
            "{}\n{}",
            paired_operations_data(
                "PART-SN-001",
                "OP-B",
                "OBS-B-1",
                PairedFixtureOpts::default()
            ),
            task_method_graph_data(false, false, false)
        ),
    );
    let res_full = decode_bytes(e4_full.as_bytes());

    let mut out_e3 = Vec::new();
    let plan_e3 = StepCodec::default()
        .plan(
            EncodeInput::new(res_full.ir(), None).with_target(TargetRequest::Explicit(
                StepSchema::Ap242Edition3.descriptor().id.as_str(),
            )),
        )
        .expect("lossy E3 export allowed when flag is false");
    let rep_e3 = plan_e3.write_to(&mut out_e3).expect("write E3");
    assert!(rep_e3
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::TaskMethodGraphUnavailable.kind()));
    assert!(rep_e3
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::TaskMethodFlattened.kind()));

    let mut out_203 = Vec::new();
    let plan_203 = StepCodec::default()
        .plan(
            EncodeInput::new(res_full.ir(), None).with_target(TargetRequest::Explicit(
                StepSchema::Ap203Edition1.descriptor().id.as_str(),
            )),
        )
        .expect("lossy AP203-E1 export allowed when flag is false");
    let rep_203 = plan_203.write_to(&mut out_203).expect("write AP203-E1");
    assert!(rep_203
        .losses
        .iter()
        .any(|l| l.code == StepLossCode::OperationAssociationUnavailable.kind()));

    let strict_codec = StepCodec {
        options: StepWriteOptions {
            manufacturing_links_policy: ManufacturingLinksExportPolicy::RefuseLossy,
            ..StepWriteOptions::default()
        },
    };
    let refused = strict_codec.plan(EncodeInput::new(res_full.ir(), None).with_target(
        TargetRequest::Explicit(StepSchema::Ap242Edition3.descriptor().id.as_str()),
    ));
    assert!(
        refused.is_err(),
        "expected lossless refusal when exporting E4 task-method graph to AP242-E3"
    );
}
