// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

#[test]
fn whole_sketch_region_queries_match_with_any_whitespace_between_tokens() {
    for (sketch, string) in [
        ("S", "query = qSketchRegion(id + \"S\", false);"),
        ("S", "query=qSketchRegion(id+\"S\",false);"),
        ("S", "query =\n  qSketchRegion( id +\t\"S\" ,false) ;"),
        (
            "Base sketch",
            "query=qSketchRegion(id+\"Base sketch\",false);",
        ),
    ] {
        let query = json!({"btType":"BTMIndividualSketchRegionQuery-140",
            "featureId":sketch, "filterInnerLoops":false, "queryString":string});
        assert!(whole_sketch_region_query(&query), "{string}");
    }
    for (sketch, inner, string) in [
        ("S", false, "query=qSketchRegion(id+\"T\",false);"),
        ("S", false, "query=qSketchRegion(id+\"S\",true);"),
        ("ab", false, "query=qSketchRegion(id+\"a b\",false);"),
        ("S", true, "query=qSketchRegion(id+\"S\",false);"),
    ] {
        let query = json!({"btType":"BTMIndividualSketchRegionQuery-140",
            "featureId":sketch, "filterInnerLoops":inner, "queryString":string});
        assert!(!whole_sketch_region_query(&query), "{string}");
    }
}

#[test]
fn a_mirrored_sketch_line_is_a_revolve_axis_whether_or_not_it_is_construction() {
    use super::super::sketch::{SketchFrame, SolvedEntity, SolvedGeometry, SolvedSketch};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;
    let line = |name: &str, construction: bool, end: [f64; 2]| SolvedEntity {
        id: SketchEntityId::mint(id("entity", &format!("axis/{name}"))).unwrap(),
        construction,
        endpoint_refs: Vec::new(),
        conic: None,
        geometry: SolvedGeometry::Line {
            start: Point2 { u: 0.0, v: 0.0 },
            end: Point2 {
                u: end[0],
                v: end[1],
            },
        },
    };
    let sketches = [SolvedSketch {
        id: SketchId::mint(id("sketch", "axis")).unwrap(),
        owner: id("feature", "axis"),
        name: None,
        frame: SketchFrame {
            origin: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            u_axis: [1.0, 0.0, 0.0],
        },
        entities: vec![
            line("ruler", true, [0.0, 2.0]),
            line("ruler.MirrorCS", false, [0.0, -2.0]),
        ],
        carriers: Vec::new(),
        relations: Vec::new(),
        unread: false,
    }];
    for (name, direction) in [
        ("ruler", [0.0, 1.0, 0.0]),
        ("ruler.MirrorCS", [0.0, -1.0, 0.0]),
    ] {
        let compact = format!("%B5$QueryM5Sa$entityTypeBa$EntityTypeS4$EDGESb$historyTypeS8$CREATIONSb$operationIdB2$IdA1Sb$axis.wireOpS9$queryTypeB9$QueryTypeSd$SKETCH_ENTITYSe$sketchEntityIdS{:x}${name}", name.len());
        let query = json!({"queryString":format!("query=qCompressed(1.0,{},id);", json::to_string(&compact).unwrap())});
        let feature = json!({"parameters":[{"parameterId":"axis","queries":[query]}]});
        let axis = sketch_axis(&feature, &sketches).unwrap();
        assert_eq!(axis.direction, direction, "{name}");
    }
}

#[test]
fn pitch_mm_parses_fraction_without_whole_part() {
    let pitch = pitch_mm("1/20in").expect("1/20in must parse");
    assert!((pitch - 25.4 / 20.0).abs() < 1e-12, "{pitch}");
    let spaced = pitch_mm("1/16 in").expect("1/16 in must parse");
    assert!((spaced - 25.4 / 16.0).abs() < 1e-12, "{spaced}");
    let mixed = pitch_mm("1 1/4in").expect("1 1/4in must parse");
    assert!((mixed - 25.4 * 1.25).abs() < 1e-12, "{mixed}");
    assert!(pitch_mm("0/20in").is_none());
    assert!(pitch_mm("1/0in").is_none());
    assert!(pitch_mm("-1/20in").is_none());
}

#[test]
fn revolve_extent_and_full_turn_match_design_rules() {
    assert!(is_full_turn(std::f64::consts::TAU));
    assert!(is_full_turn(std::f64::consts::TAU - 5e-13));
    assert!(!is_full_turn(std::f64::consts::TAU - 2e-12));
    assert!(!is_full_turn(std::f64::consts::FRAC_PI_2));

    let full = json!({"parameters":[{"parameterId":"revolveType","value":"FULL"}]});
    assert!(matches!(revolve_extent(&full), Ok(RevolveExtent::Full)));
    let blind = json!({"parameters":[{"parameterId":"endBound","value":"BLIND"}]});
    assert!(matches!(revolve_extent(&blind), Ok(RevolveExtent::Blind)));
    let legacy_false = json!({"parameters":[{"parameterId":"fullRevolve","value":false}]});
    assert!(matches!(
        revolve_extent(&legacy_false),
        Ok(RevolveExtent::Blind)
    ));
}

#[test]
fn symmetric_non_amount_extrusion_span_uses_symmetric_limit() {
    use cadmpeg_ir::design::ops::shared::{Limit, Span};

    let next = assemble_extrusion_span(Limit::Next, true, None).expect("symmetric next");
    assert!(matches!(
        next,
        Span::Symmetric {
            amount: None,
            measure: None,
            limit: Some(limit),
        } if matches!(limit.as_ref(), Limit::Next)
    ));
    let last = assemble_extrusion_span(Limit::Last, true, None).expect("symmetric last");
    assert!(matches!(
        last,
        Span::Symmetric {
            amount: None,
            measure: None,
            limit: Some(limit),
        } if matches!(limit.as_ref(), Limit::Last)
    ));
}
