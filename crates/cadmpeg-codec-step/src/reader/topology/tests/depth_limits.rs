// SPDX-License-Identifier: Apache-2.0
//! Graph shape and recursion-depth refusals in the STEP topology reader.

use std::collections::{BTreeMap, BTreeSet};

use crate::test_support::{assert_depth_refusal, p21_data};

#[test]
fn edge_definition_recursion_refuses_depth_limit() {
    let source = p21_data("#1=DUMMY();#2=DUMMY();#3=SUBEDGE('',#1,#2,#4);#4=EDGE('',#1,#2);");
    assert_depth_refusal(
        source.as_bytes(),
        1,
        "step_edge_definition_recursion",
        super::super::edge_defs,
    );
}

#[test]
fn shell_definition_recursion_refuses_depth_limit() {
    let source = p21_data("#1=OPEN_SHELL('',());#2=ORIENTED_OPEN_SHELL('',*,#1,.T.);");
    assert_depth_refusal(
        source.as_bytes(),
        1,
        "step_shell_definition_recursion",
        |exchange, ctx| {
            super::super::shell_def_cached(
                2,
                exchange,
                &mut BTreeSet::new(),
                &mut BTreeMap::new(),
                ctx,
            )
        },
    );
}

#[test]
fn face_attribute_recursion_refuses_depth_limit() {
    let source = p21_data(
        "#1=FACE('',(#2));#2=FACE_BOUND('',#3,.T.);#3=EDGE_LOOP('',());#4=ORIENTED_FACE('',*,#1,.T.);",
    );
    assert_depth_refusal(
        source.as_bytes(),
        1,
        "step_face_attribute_recursion",
        |exchange, ctx| {
            super::super::face_attributes(
                4,
                exchange.records().get(4).expect("face record"),
                exchange,
                &mut BTreeSet::new(),
                ctx,
            )
            .map(|_| ())
        },
    );
}
