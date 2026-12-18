// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

#[test]
fn sketch_selections_sort_entities_and_sweep_selections_keep_source_order() {
    use super::super::sketch::{SketchFrame, SolvedEntity, SolvedGeometry, SolvedSketch};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;
    let mut entities = Vec::new();
    let mut queries = Vec::new();
    for native in ["z", "a"] {
        entities.push(SolvedEntity {
            id: SketchEntityId::mint(id("entity", &format!("path/{native}"))).unwrap(),
            construction: false,
            endpoint_refs: Vec::new(),
            geometry: SolvedGeometry::Line {
                start: Point2 { u: 0.0, v: 0.0 },
                end: Point2 { u: 1.0, v: 0.0 },
            },
        });
        let compact = format!("%B5$QueryM5Sa$entityTypeBa$EntityTypeS4$EDGESb$historyTypeS8$CREATIONSb$operationIdB2$IdA1Sb$path.wireOpS9$queryTypeB9$QueryTypeSd$SKETCH_ENTITYSe$sketchEntityIdS1${native}");
        queries.push(json!({"queryString":format!("query=qCompressed(1.0,{},id);", json::to_string(&compact).unwrap())}));
    }
    let sketches = [SolvedSketch {
        id: SketchId::mint(id("sketch", "path")).unwrap(),
        owner: id("feature", "path"),
        name: None,
        frame: SketchFrame {
            origin: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
            u_axis: [1.0, 0.0, 0.0],
        },
        entities,
        carriers: Vec::new(),
        relations: Vec::new(),
        unread: false,
    }];
    let ids = |selected: &Entities| -> Vec<String> {
        selected
            .entities
            .iter()
            .map(|entity| entity.as_str().to_owned())
            .collect()
    };
    let sorted = sketch_entities(&queries, &sketches, "EDGE").unwrap();
    assert_eq!(
        ids(&sorted),
        [id("entity", "path/a"), id("entity", "path/z")]
    );
    let source = sketch_entities_in_order(&queries, &sketches, "EDGE").unwrap();
    assert_eq!(
        ids(&source),
        [id("entity", "path/z"), id("entity", "path/a")]
    );
}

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
