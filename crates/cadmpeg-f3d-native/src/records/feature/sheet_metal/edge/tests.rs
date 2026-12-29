use super::{DesignReferenceEdgeFlange, DesignReferenceFlangeEdge};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

#[test]
fn reference_edge_wire_retains_independent_controls() {
    let wire = json!({
        "bend_position": {"value": 2, "offset": 20},
        "radius_control": {"value": 0.25, "offset": 80},
        "edges": [{"group": {"value": 11, "offset": 100}}]
    });
    let construction: DesignReferenceEdgeFlange =
        json::from_value(wire.clone()).expect("partial source controls");
    assert!(construction.height_owner.is_none());
    assert_eq!(
        construction
            .radius_control
            .as_ref()
            .expect("positive control")
            .value
            .get(),
        0.25
    );
    assert_eq!(
        json::to_value(construction).expect("source controls wire"),
        wire
    );
    for key in [
        "bend_position",
        "edge_count",
        "height_datum",
        "radius_control",
        "angle_owner",
        "height_owner",
        "settings",
        "aggregate_group",
        "result_count",
    ] {
        let mut invalid = json!({});
        invalid[key] = serde_json::Value::Null;
        let error = json::from_value::<DesignReferenceEdgeFlange>(invalid)
            .expect_err("null source control")
            .to_string();
        assert!(error.contains(key), "{error}");
    }
    assert!(json::from_value::<DesignReferenceFlangeEdge>(json!({"first_owner":null})).is_err());
}

#[test]
fn a_reference_edge_flange_holds_each_whole_reference_before_the_count() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use crate::records::identity::{Located, ReferenceRun};

    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design1/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::EdgeFlange,
        40,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_count_offset += 200;
            draft.reference_members = ReferenceRun::located(vec![Located {
                value: 40,
                offset: 214,
            }]);
            draft.kind_offset += 200;
            draft.feature_ordinal_offset += 200;
            draft.frame_length += 200;
            draft.paired_byte_offset += 200;
        })
        .unwrap();
    let member = 40;
    let end = scope.reference_count_offset();
    for (offset, holds) in [(end - 11, true), (end - 10, false), (end - 1, false)] {
        let reference = Some(Located {
            value: member,
            offset,
        });
        let flange = DesignReferenceEdgeFlange {
            settings: reference,
            ..DesignReferenceEdgeFlange::default()
        };
        assert_eq!(flange.valid_for_scope(&scope), holds, "{offset}");
        let edges = DesignReferenceEdgeFlange {
            edges: vec![DesignReferenceFlangeEdge {
                wrapper: reference,
                ..DesignReferenceFlangeEdge::default()
            }],
            ..DesignReferenceEdgeFlange::default()
        };
        assert_eq!(edges.valid_for_scope(&scope), holds, "{offset}");
    }
}
