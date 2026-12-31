// SPDX-License-Identifier: Apache-2.0
//! Operands of surface, wireframe, and transform features over synthetic
//! named records (`catia.md` §7.3.3).

use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::design::container::Container;
use cadmpeg_test_support::EditableDecodeResult;
use serde_json::Value;

use super::super::tests::{
    admit, angle, at, input, length, operation, picks, sketch, stored, user, PLANE, SKETCH, USER,
};
use crate::design_v11::tests::{container, decode, design_findings, has_loss, member};
use crate::loss::CatiaLossCode;
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_feature_tree::{
    named_part, named_stream, NamedEntity, Property, Stored,
};

const SURFACE: u8 = 20;
const OTHER: u8 = 21;
const SIDE: CatiaLossCode = CatiaLossCode::DesignSurfaceSideAssumed;
const READING: CatiaLossCode = CatiaLossCode::DesignSurfaceReadingAssumed;
const SENSE: CatiaLossCode = CatiaLossCode::DesignOperandSenseAssumed;

fn after_surfaces(user: NamedEntity, operands: Vec<NamedEntity>) -> EditableDecodeResult {
    let mut records = vec![
        NamedEntity::new(SURFACE, "GSMFill"),
        NamedEntity::new(OTHER, "GSMFill"),
        user,
    ];
    records.extend(operands);
    admit(&named_part(&[SURFACE, OTHER, USER], records))
}

fn feature(class: &'static str) -> NamedEntity {
    NamedEntity::new(USER, class)
}

fn number(entity_id: u8, name: &'static str, value: f64) -> NamedEntity {
    NamedEntity::new(entity_id, "Real")
        .named(name)
        .stores(Stored::Real(value))
}

fn losses(result: &EditableDecodeResult) -> [bool; 3] {
    [SIDE, READING, SENSE].map(|code| has_loss(result, code, ""))
}

fn related(input: &Value) -> (String, String, (String, Vec<String>)) {
    (
        input["role"]["subject"].as_str().unwrap().to_owned(),
        input["role"]["relation"]["kind"]
            .as_str()
            .unwrap()
            .to_owned(),
        picks(&input["reference"]["value"]),
    )
}

fn whole(relation: &str, picks: (String, Vec<String>)) -> (String, String, (String, Vec<String>)) {
    ("whole".to_owned(), relation.to_owned(), picks)
}

#[test]
fn a_symmetry_acts_by_the_kind_of_its_reference() {
    let about = |reference, records| {
        after_surfaces(
            feature("GSMSymmetry")
                .one("ToTransfor", SURFACE)
                .one("Reference", reference),
            records,
        )
    };
    let result = about(PLANE, Vec::new());
    let mirror = operation(result.ir(), USER);
    assert_eq!(
        picks(&mirror["seeds"]["bodies"]),
        input(&["feature_result 20"])
    );
    assert_eq!(mirror["layout"]["kind"], "mirror");
    assert_eq!(
        related(&mirror["layout"]["value"]["plane"]["inputs"][0]),
        whole("coincident", at("current", &["datum 4"]))
    );
    assert_eq!(losses(&result), [false, false, false]);

    let result = about(22, vec![NamedEntity::new(22, "GSMAxisExplicit")]);
    let step = operation(result.ir(), USER)["transformation"]["steps"][0].clone();
    assert_eq!(step["kind"], "rotate");
    let turn = step["value"]["angle"]["value"].as_f64().unwrap();
    assert!((turn - std::f64::consts::PI).abs() < 1e-12);
    assert_eq!(losses(&result), [false, true, false]);

    let result = about(22, vec![NamedEntity::new(22, "GSMPoint")]);
    let step = operation(result.ir(), USER)["transformation"]["steps"][0].clone();
    assert_eq!(step["kind"], "scale");
    assert_eq!(step["value"]["factors"]["value"]["value"], -1.0);
    assert_eq!(losses(&result), [false, true, false]);
}

#[test]
fn a_transform_of_the_solid_of_its_body_moves_the_body() {
    let result = admit(&named_part(
        &[22, USER],
        vec![
            NamedEntity::new(22, "Pad"),
            feature("GSMRotate")
                .field_of("ToTransfor", 22, "ResultOUT")
                .one("Axis", 23)
                .one("Angle", 24)
                .property("RotationType", Property::Integer(0)),
            NamedEntity::new(23, "GSMAxisExplicit"),
            angle(24, "Angle", 30.0),
        ],
    ));
    let transform = operation(result.ir(), USER);
    assert_eq!(transform["mode"]["kind"], "move");
    assert_eq!(picks(&transform["bodies"]).1, ["container_result 3"]);
    let step = &transform["transformation"]["steps"][0];
    assert_eq!(stored(&result, &step["value"]["angle"]), "30[deg]");
    assert_eq!(losses(&result), [false, true, true]);
}

#[test]
fn a_surface_split_keeps_the_side_of_its_orientation() {
    for (orientation, tools, against) in [
        (Property::Integer(1), &[OTHER][..], Some(false)),
        (Property::Integer(0), &[OTHER], Some(true)),
        (Property::Integers(vec![1, 0]), &[OTHER, PLANE], None),
    ] {
        let result = after_surfaces(
            feature("GSMSplit")
                .one("ToCut", SURFACE)
                .list("Cutting", tools)
                .property("Orientation", orientation),
            Vec::new(),
        );
        let split = operation(result.ir(), USER)["mode"].clone();
        assert_eq!(picks(&split["targets"]), input(&["feature_result 20"]));
        let kept = &split["kept"];
        assert_eq!(kept["value"]["side"]["value"].as_bool(), against);
        assert_eq!(
            losses(&result),
            [against.is_some(), against.is_none(), false]
        );
    }
}

#[test]
fn a_surface_split_by_a_settled_plane_has_no_assumed_surface_side() {
    for (orientation, against) in [(1, false), (0, true)] {
        let result = after_surfaces(
            feature("GSMSplit")
                .one("ToCut", SURFACE)
                .list("Cutting", &[PLANE])
                .property("Orientation", Property::Integer(orientation)),
            Vec::new(),
        );
        let split = operation(result.ir(), USER)["mode"].clone();
        assert_eq!(split["kept"]["kind"], "side");
        assert_eq!(split["kept"]["value"]["side"]["kind"], "literal");
        assert_eq!(split["kept"]["value"]["side"]["value"], against);
        assert_eq!(losses(&result), [false, false, false]);
    }
    let unplaced_plane = after_surfaces(
        feature("GSMSplit")
            .one("ToCut", SURFACE)
            .list("Cutting", &[22])
            .property("Orientation", Property::Integer(0)),
        vec![NamedEntity::new(22, "GSMPlane")],
    );
    assert_eq!(losses(&unplaced_plane), [true, false, false]);
    let surface_tool = after_surfaces(
        feature("GSMSplit")
            .one("ToCut", SURFACE)
            .list("Cutting", &[OTHER])
            .property("Orientation", Property::Integer(0)),
        Vec::new(),
    );
    assert_eq!(losses(&surface_tool), [true, false, false]);
    let two_tools = after_surfaces(
        feature("GSMSplit")
            .one("ToCut", SURFACE)
            .list("Cutting", &[PLANE, OTHER])
            .property("Orientation", Property::Integer(0)),
        Vec::new(),
    );
    assert_eq!(losses(&two_tools), [true, false, false]);
}

#[test]
fn a_trim_keeps_the_side_of_each_element() {
    for (previous, next, sides) in [
        (vec![0], vec![1, 1], Some([Some(true), Some(false)])),
        (vec![1], vec![0, 1], Some([Some(false), Some(true)])),
        (vec![1, 1], vec![0, 1], None),
    ] {
        let result = after_surfaces(
            feature("GSMTrim")
                .list("Trimmed", &[SURFACE, OTHER])
                .property("OrientationPrevious", Property::Integers(previous))
                .property("OrientationNext", Property::Integers(next)),
            Vec::new(),
        );
        let split = operation(result.ir(), USER)["mode"].clone();
        assert_eq!(split["kind"], "mutual");
        let side = &split["kept"]["value"]["side"];
        let stated = side.as_array().map(|sides| {
            sides
                .iter()
                .map(|side| side["value"].as_bool())
                .collect::<Vec<_>>()
        });
        assert_eq!(stated, sides.map(Vec::from));
        assert_eq!(losses(&result)[0], sides.is_some());
    }
}

#[test]
fn a_trim_with_a_missing_element_states_no_side() {
    let sides = |user: NamedEntity| {
        let result = after_surfaces(
            user.property("OrientationPrevious", Property::Integers(vec![0]))
                .property("OrientationNext", Property::Integers(vec![1, 1])),
            Vec::new(),
        );
        operation(result.ir(), USER)["mode"]["kept"]["value"]["side"].clone()
    };
    let trim = |trimmed: &'static [u8]| feature("GSMTrim").list("Trimmed", trimmed);
    assert!(!sides(trim(&[SURFACE, OTHER])).is_null());
    assert!(sides(trim(&[SURFACE, 40, OTHER])).is_null());
    assert!(sides(
        trim(&[40, 41])
            .one("Element1", SURFACE)
            .one("Element2", OTHER)
    )
    .is_null());
}

#[test]
fn a_profile_sweep_with_a_missing_first_guide_does_not_take_the_second_as_its_path() {
    let path = |guides: &'static [u8]| {
        let result = after_surfaces(
            feature("GSMSweep").one("TypeObject", 30),
            vec![
                NamedEntity::new(30, "GSMSweepUnspec").one("PositioningInputs", 31),
                NamedEntity::new(31, "GSMSweepUnspecPosInputs")
                    .list("Guide", guides)
                    .one("Profile", SURFACE),
            ],
        );
        operation(result.ir(), USER)["path"].clone()
    };
    assert!(!path(&[OTHER]).is_null());
    assert!(path(&[40, OTHER]).is_null());
}

#[test]
fn an_extract_of_a_complement_keeps_its_fields_as_options() {
    let result = after_surfaces(
        feature("GSMExtract")
            .one("ExtractElem", SURFACE)
            .property("ExtractType", Property::Integer(3))
            .property("EXTRACTSOLIDE_COMPLEMENTAIRE", Property::Integer(1)),
        Vec::new(),
    );
    let extract = operation(result.ir(), USER);
    assert_eq!(extract["source"]["picks"]["kind"], "unread");
    let options = &extract["native_options"];
    assert_eq!(
        picks(&options["catia:ExtractElem"]["value"]),
        input(&["feature_result 20"])
    );
    assert_eq!(options["catia:ExtractType"]["value"]["value"], 3);
    let complement = &options["catia:EXTRACTSOLIDE_COMPLEMENTAIRE"];
    assert_eq!(complement["value"]["value"], 1);
}

#[test]
fn a_surface_feature_names_what_its_records_select() {
    let of_edge = |user: NamedEntity| {
        let records = vec![
            sketch().roster("_FtrList", &[6, 10]),
            NamedEntity::new(6, "SolveManager"),
            NamedEntity::new(10, "2DLine")
                .property(
                    "DataBloc",
                    Property::Reals(vec![0.0, 0.0, 1.0, 0.0, 4.0, 1.0, -1.0]),
                )
                .property("ReportName", Property::Integers(vec![1, 0, 1])),
            NamedEntity::new(13, "FeatureWIREREDGE").one("Label", 14),
            NamedEntity::new(14, "BrpWire").one("_Support", 15),
            NamedEntity::new(15, "ShortBrpLocation")
                .list("_SpecList", &[SKETCH])
                .property("_Label", Property::Octets(b"2(E,1)".to_vec())),
            user,
        ];
        let result = admit(&named_part(&[SKETCH, USER], records));
        operation(result.ir(), USER)
    };
    let picked = |selection: &Value| {
        let picks = &selection["picks"]["value"];
        let first = picks["terms"][0]["seeds"].get(0).unwrap_or(&picks[0]);
        first["target"].clone()
    };
    let extrude = of_edge(feature("GSMExtrude").one("Element1", 13));
    assert_eq!(picked(&extrude["profile"])["kind"], "sketch_entity");
    let join = of_edge(feature("GSMAssemble").list("Elements", &[13]));
    assert_eq!(picked(&join["elements"])["kind"], "sketch_entity");
    let near = of_edge(feature("GSMNear").one("MultiElement", 13));
    assert_eq!(picked(&near["source"])["kind"], "sketch_entity");
    let cylinder = of_edge(feature("GSMCylinder").one("MultiElement", 13));
    let option = &cylinder["native_options"]["catia:MultiElement"]["value"];
    assert_eq!(picked(option)["kind"], "sketch_entity");
    let split = of_edge(feature("GSMSplit").one("ToCut", 13));
    let target = picked(&split["mode"]["targets"]);
    assert_eq!(target["kind"], "native");
    assert!(target["value"]["within"].is_object(), "{target}");
}

#[test]
fn an_element_that_two_records_select_is_one_element() {
    for (user, record, list) in [
        (
            feature("GSMMultiExtract").list("ListOfMultiExtractConstraints", &[30, 31]),
            "GSMMultiExtractConstraint",
            "MultiExtractConstraint",
        ),
        (
            feature("GSMTrim").list("Trimmed", &[30, 31]),
            "GSMTrimElement",
            "Elements",
        ),
    ] {
        let result = after_surfaces(
            user,
            vec![
                NamedEntity::new(30, record).list(list, &[SURFACE, OTHER]),
                NamedEntity::new(31, record).list(list, &[OTHER, SURFACE]),
            ],
        );
        let stated = operation(result.ir(), USER);
        let selection = match stated.get("source") {
            Some(source) => source,
            None => &stated["mode"]["elements"],
        };
        assert_eq!(
            picks(selection),
            input(&["feature_result 20", "feature_result 21"])
        );
    }
}

#[test]
fn a_join_an_intersection_and_a_plain_fill_have_known_inputs() {
    let assumed = |user, operands| losses(&after_surfaces(user, operands))[1];
    let join = || feature("GSMAssemble").list("Elements", &[SURFACE, OTHER]);
    assert!(!assumed(join(), Vec::new()));
    assert!(assumed(
        join().list("SubElementsToRemove", &[OTHER]),
        Vec::new()
    ));

    let crossing = || {
        feature("GSMIntersect")
            .one("ToIntersect1", SURFACE)
            .one("ToIntersect2", PLANE)
    };
    let mode = |value| crossing().property("IntersectSolid", Property::Integer(value));
    assert!(!assumed(crossing(), Vec::new()));
    assert!(!assumed(mode(0), Vec::new()));
    assert!(assumed(mode(1), Vec::new()));
    assert!(assumed(
        feature("GSMIntersect").one("ToIntersect1", SURFACE),
        Vec::new()
    ));

    let fill = || feature("GSMFill").list("Boundary", &[22]);
    let edge = || {
        NamedEntity::new(22, "GSMIntersect")
            .one("ToIntersect1", SURFACE)
            .one("ToIntersect2", PLANE)
    };
    assert!(!assumed(fill(), vec![edge()]));
    assert!(assumed(
        fill().property("Continuity", Property::Integer(1)),
        vec![edge()]
    ));
    let supported = NamedEntity::new(23, "GSMFillBoundary")
        .one("BoundaryWire", 22)
        .one("Support", SURFACE);
    assert!(assumed(
        feature("GSMFill").list("Boundary", &[23]),
        vec![edge(), supported]
    ));
}

#[test]
fn a_symmetry_about_a_cycle_of_transforms_has_no_motion() {
    let stream = named_part(
        &[SURFACE, USER],
        vec![
            NamedEntity::new(SURFACE, "GSMFill"),
            feature("GSMSymmetry")
                .one("ToTransfor", SURFACE)
                .one("Reference", 30),
            NamedEntity::new(30, "GSMTranslate").one("ToTransfor", 31),
            NamedEntity::new(31, "GSMTranslate").one("ToTransfor", 30),
        ],
    );
    let result = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    let [finding] = design_findings(&result).try_into().expect("one finding");
    assert!(finding.contains("cycle"), "{finding}");
    assert_eq!(
        operation(result.ir(), USER)["family"],
        "transform_bodies",
        "{}",
        operation(result.ir(), USER)
    );
}

#[test]
fn a_blank_field_name_states_no_option() {
    let result = after_surfaces(
        feature("GSMSpiral").one(" ", SURFACE).one("Axis", OTHER),
        Vec::new(),
    );
    let options = operation(result.ir(), USER)["native_options"].clone();
    let names = options.as_object().unwrap().keys().collect::<Vec<_>>();
    assert_eq!(names, ["catia:Axis"]);
}

#[test]
fn a_user_feature_states_its_inputs_and_its_parameters() {
    let result = after_surfaces(
        feature("UdfFeature")
            .field_of("Spec1", 30, "Element1")
            .field_of("Spec2", 31, "Elements")
            .list("UdfParameters", &[32])
            .property(
                "UdfInputsRole",
                Property::Texts(vec!["17", "`Base`", "9", "`Side`"]),
            )
            .property(
                "UdfInputsRoleTable",
                Property::Texts(vec!["Spec2-2#9", "Spec1-0#17"]),
            )
            .property("UdfParamRoles", Property::Texts(vec!["`Depth`"]))
            .property("UdfType", Property::Text("Pocketed")),
        vec![
            NamedEntity::new(30, "GSMExtrude").one("Element1", SURFACE),
            NamedEntity::new(31, "GSMAssemble").list("Elements", &[SURFACE, OTHER]),
            length(32, "Depth", 4.0),
        ],
    );
    let instance = operation(result.ir(), USER);
    assert_eq!(instance["template"]["name"], "Pocketed");
    let inputs = instance["inputs"].as_array().unwrap();
    assert_eq!(inputs.len(), 2);
    for (stated, (role, of)) in inputs
        .iter()
        .zip([("Base", "feature_result 20"), ("Side", "feature_result 21")])
    {
        assert_eq!(stated["role"], role);
        assert_eq!(picks(&stated["reference"]), input(&[of]));
    }
    let parameters = instance["parameters"].as_array().unwrap();
    assert_eq!(parameters.len(), 1);
    assert_eq!(parameters[0]["role"], "Depth");
    assert!(instance["members"].as_array().unwrap().is_empty());
    assert_eq!(losses(&result), [false, true, false]);
}

#[test]
fn an_option_list_with_a_missing_record_is_reported() {
    let trim = |support: &'static [u8]| {
        let result = after_surfaces(
            feature("GSMTrim")
                .list("Trimmed", &[SURFACE, OTHER])
                .list("Support", support),
            Vec::new(),
        );
        has_loss(&result, CatiaLossCode::DesignOperandsUnread, "")
    };
    assert!(!trim(&[SURFACE]));
    assert!(trim(&[40, SURFACE]));
}

#[test]
fn a_user_parameter_after_a_missing_one_keeps_its_role() {
    let result = after_surfaces(
        feature("UdfFeature")
            .list("UdfParameters", &[40, 32])
            .property("UdfParamRoles", Property::Texts(vec!["`Width`", "`Depth`"]))
            .property("UdfType", Property::Text("Pocketed")),
        vec![length(32, "Depth", 4.0)],
    );
    let parameters = operation(result.ir(), USER)["parameters"].clone();
    assert_eq!(parameters.as_array().unwrap().len(), 1, "{parameters}");
    assert_eq!(parameters[0]["role"], "Depth");
}

#[test]
fn a_list_of_results_places_them_before_itself() {
    let records = vec![
        feature("GSMMultiSel").list("_FtrList", &[SURFACE, OTHER]),
        NamedEntity::new(SURFACE, "GSMExtract"),
        NamedEntity::new(OTHER, "GSMExtract"),
    ];
    let order = |members: &[u8]| {
        let result = admit(&named_part(members, records.clone()));
        let Container::Ordered { members, .. } = container(result.ir(), "catia:outer:container", 3)
        else {
            panic!("an ordered set");
        };
        members.iter().map(|of| member(of).1).collect::<Vec<_>>()
    };
    assert_eq!(order(&[USER]), [20, 21, 5]);
    assert_eq!(order(&[OTHER, USER]), [21, 20, 5]);
}

#[test]
fn a_selection_of_a_user_feature_names_no_state() {
    let result = admit(&named_stream(&[
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .list("_FtrList", &[PLANE, OTHER, USER, 3])
            .one("CurrentFeature", 3)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[PLANE]),
        NamedEntity::new(3, "HybridBody").list("_FtrList", &[]),
        NamedEntity::new(PLANE, "GSMPlane").named("zx-plane"),
        NamedEntity::new(OTHER, "UdfFeature").property("UdfType", Property::Text("Pocketed")),
        feature("GSMExtract").one("ExtractElem", OTHER),
    ]));
    let extract = operation(result.ir(), USER);
    assert_eq!(picks(&extract["source"]).0, "current");
}

#[test]
fn a_circle_and_corner_follow_transforms_when_checking_point_contact() {
    let translated_point = || {
        vec![
            NamedEntity::new(31, "FeatureREDGE"),
            NamedEntity::new(32, "GSMTranslate").one("ToTransfor", 34),
            NamedEntity::new(34, "GSMPoint"),
            length(33, "Radius", 7.5),
        ]
    };
    let circle = user(
        feature("GSMCircle").one("TypeObject", 30),
        [
            vec![NamedEntity::new(30, "GSMCircleBitangentRad")
                .one("Element1", 31)
                .one("Element2", 32)
                .one("Radius", 33)],
            translated_point(),
        ]
        .concat(),
    );
    let inputs = operation(circle.ir(), USER)["definition"]["value"]["inputs"].clone();
    assert_eq!(inputs[0]["role"]["relation"]["kind"], "tangent");
    assert_eq!(inputs[1]["role"]["relation"]["kind"], "coincident");

    let corner = user(
        feature("GSMCorner")
            .one("Element1", 31)
            .one("Element2", 32)
            .one("Radius", 33),
        translated_point(),
    );
    let inputs = operation(corner.ir(), USER)["definition"]["value"]["arc"]["inputs"].clone();
    assert_eq!(inputs[0]["role"]["relation"]["kind"], "tangent");
    assert_eq!(inputs[1]["role"]["relation"]["kind"], "coincident");
}

#[test]
fn a_user_feature_rejects_conflicting_places_and_keeps_unmatched_entries() {
    let result = after_surfaces(
        feature("UdfFeature")
            .field_of("Spec1", 30, "Element1")
            .field_of("Spec2", 31, "Element1")
            .property(
                "UdfInputsRole",
                Property::Texts(vec!["17", "`Base`", "orphan"]),
            )
            .property(
                "UdfInputsRoleTable",
                Property::Texts(vec!["Spec1-0#17", "Spec2-0#17", "Spec2-0#99"]),
            )
            .property("UdfType", Property::Text("Pocketed")),
        vec![
            NamedEntity::new(30, "GSMExtrude").one("Element1", SURFACE),
            NamedEntity::new(31, "GSMExtrude").one("Element1", OTHER),
        ],
    );
    let instance = operation(result.ir(), USER);
    assert!(instance["inputs"].as_array().unwrap().is_empty());
    let opts = &instance["native_options"];
    assert_eq!(opts["catia:UdfInputsRole"]["value"]["value"], "orphan");
    assert_eq!(
        picks(&opts["catia:UdfInputsRoleTable"]["value"]),
        input(&["feature_result 20", "feature_result 21"])
    );
}

#[test]
fn a_user_feature_expands_its_components_in_result_order() {
    let records = vec![
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .list("_FtrList", &[PLANE, 3, 7])
            .one("CurrentFeature", USER)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[PLANE]),
        NamedEntity::new(3, "HybridBody").list("_FtrList", &[SURFACE, USER, 35]),
        NamedEntity::new(7, "GSMTool").list("_FtrList", &[]),
        NamedEntity::new(PLANE, "GSMPlane").named("zx-plane"),
        NamedEntity::new(SURFACE, "Pad"),
        feature("UdfFeature")
            .list("UdfComponents", &[31, 32, 7, 33, SURFACE])
            .property("UdfType", Property::Text("DoubleCut")),
        NamedEntity::new(31, "Pocket")
            .field_of("ResultIN", 32, "ResultOUT")
            .one("Profile", 34),
        NamedEntity::new(32, "Pocket"),
        number(33, "Ignored", 1.0),
        NamedEntity::new(34, "Profile").list("ProfileList", &[35]),
        NamedEntity::new(35, "PRTSketch").named("Sketch"),
    ];
    let result = admit(&named_stream(&records));
    assert_eq!(design_findings(&result), Vec::<String>::new());
    let instance = operation(result.ir(), USER);
    let expanded = instance["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(expanded.len(), 2);
    assert!(expanded[0].ends_with("0000000032"));
    assert!(expanded[1].ends_with("0000000031"));
    let Container::Ordered {
        members, rollback, ..
    } = container(result.ir(), "catia:outer:container", 3)
    else {
        panic!("ordered body");
    };
    assert_eq!(
        members.iter().map(member).collect::<Vec<_>>(),
        [
            ("feature", u32::from(SURFACE)),
            ("feature", 35),
            ("feature", u32::from(USER)),
            ("feature", 32),
            ("feature", 31),
        ]
    );
    assert_eq!(
        *rollback,
        Some(cadmpeg_ir::design::container::Rollback::End)
    );
}

#[test]
fn a_user_feature_set_is_an_unordered_group_without_set_kind_loss() {
    let records = vec![
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .list("_FtrList", &[PLANE, 3, 7])
            .one("CurrentFeature", 3)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[PLANE]),
        NamedEntity::new(3, "HybridBody").list("_FtrList", &[]),
        NamedEntity::new(7, "UdfFeatureSet")
            .named("Templates")
            .list("UdfElts", &[USER]),
        NamedEntity::new(PLANE, "GSMPlane").named("zx-plane"),
        feature("UdfFeature")
            .list("UdfComponents", &[31])
            .property("UdfType", Property::Text("HoleTemplate")),
        NamedEntity::new(31, "Hole"),
    ];
    let result = admit(&named_stream(&records));
    assert_eq!(design_findings(&result), Vec::<String>::new());
    assert!(!has_loss(&result, CatiaLossCode::DesignSetKindUnread, ""));
    let Container::Unordered {
        name,
        kind,
        members,
        ..
    } = container(result.ir(), "catia:outer:container", 7)
    else {
        panic!("unordered group");
    };
    assert_eq!(name.as_deref(), Some("Templates"));
    assert_eq!(*kind, cadmpeg_ir::design::container::UnorderedKind::Group);
    assert_eq!(
        members.iter().map(member).collect::<Vec<_>>(),
        [("feature", u32::from(USER)), ("feature", 31)]
    );
    let instance = operation(result.ir(), USER);
    let expanded = instance["members"].as_array().unwrap();
    assert_eq!(expanded.len(), 1);
    assert!(expanded[0].as_str().unwrap().ends_with("0000000031"));
}

#[test]
fn user_feature_orders_member_sketch_before_its_using_pad() {
    let records = vec![
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .list("_FtrList", &[PLANE, 3])
            .one("CurrentFeature", 3)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[PLANE]),
        NamedEntity::new(3, "HybridBody").list("_FtrList", &[USER]),
        NamedEntity::new(PLANE, "GSMPlane").named("zx-plane"),
        feature("UdfFeature")
            .list("UdfComponents", &[31, 35])
            .property("UdfType", Property::Text("PadTemplate")),
        NamedEntity::new(31, "Pad").one("Profile", 34),
        NamedEntity::new(34, "Profile").list("ProfileList", &[35]),
        NamedEntity::new(35, "PRTSketch").named("Sketch"),
    ];
    let result = admit(&named_stream(&records));
    assert_eq!(design_findings(&result), Vec::<String>::new());
    let instance = operation(result.ir(), USER);
    let expanded = instance["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(expanded.len(), 2);
    assert!(expanded[0].ends_with("0000000035"));
    assert!(expanded[1].ends_with("0000000031"));
}

#[test]
fn refused_feature_read_drops_earlier_open_charges_on_that_feature() {
    const FIRST: u8 = USER;
    const FEATURES: u8 = 60;
    const SHARED: u8 = FIRST + FEATURES;
    const REFUSED: u8 = SHARED + 1;
    let mut members = (FIRST..SHARED).collect::<Vec<_>>();
    members.push(REFUSED);
    let mut records = (FIRST..SHARED)
        .map(|id| NamedEntity::new(id, "GSMIntersect").one("ToIntersect1", SHARED))
        .collect::<Vec<_>>();
    records.push(
        NamedEntity::new(SHARED, "GSMBlendLimit")
            .list("Curve1", &[PLANE; 75])
            .list("Curve2", &[PLANE; 75])
            .list("Curve3", &[PLANE; 75]),
    );
    records.push(
        NamedEntity::new(REFUSED, "GSMOffset")
            .one("Offset", SHARED)
            .property("Orientation", Property::Integer(1)),
    );
    let result = admit(&named_part(&members, records));
    assert!(has_loss(&result, CatiaLossCode::DesignOperandsUnread, ""));
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignSurfaceSideAssumed,
        ""
    ));
}

#[test]
fn a_translation_along_world_components_has_no_assumed_sense() {
    let translate = |dir_type: u8, with_frame: bool, with_element: bool| {
        let mut dir =
            NamedEntity::new(30, "GSMDirection").property("DirType", Property::Integer(dir_type));
        let mut extra = vec![length(31, "Length", 25.0)];
        if with_element {
            dir = dir.one("ElementDir", PLANE);
        } else {
            dir = dir.one("RatioX", 32).one("RatioY", 33).one("RatioZ", 34);
            extra.extend([
                number(32, "RatioX", 1.0),
                number(33, "RatioY", 0.0),
                number(34, "RatioZ", 0.0),
            ]);
            if with_frame {
                dir = dir.one("RefAxis", 35);
                extra.push(NamedEntity::new(35, "AxisSystem"));
            }
        }
        extra.push(dir);
        after_surfaces(
            feature("GSMTranslate")
                .one("ToTransfor", SURFACE)
                .one("Direction", 30)
                .one("Distance", 31)
                .property("Type", Property::Integer(0)),
            extra,
        )
    };
    assert_eq!(losses(&translate(1, false, false)), [false, false, false]);
    assert_eq!(losses(&translate(1, true, false)), [false, false, true]);
    assert_eq!(losses(&translate(0, false, true)), [false, false, true]);
}

#[test]
fn a_translation_along_a_settled_axis_system_axis_has_no_assumed_sense() {
    const SYSTEM: u8 = 40;
    let translate_along = |with_coords: bool, with_ref_axis_system: bool| {
        let mut system = NamedEntity::new(SYSTEM, "AxisSystem");
        let mut extra = vec![
            length(31, "Length", 25.0),
            NamedEntity::new(30, "GSMDirection")
                .property("DirType", Property::Integer(0))
                .one("ElementDir", 32),
            NamedEntity::new(32, "FeatureREDGE").one("Label", 33),
            NamedEntity::new(33, "BrpIRedge").list("_Supports", &[34, 35]),
            NamedEntity::new(34, "BrpRsur").one("_Support", 36),
            NamedEntity::new(35, "BrpRsur").one("_Support", 37),
            NamedEntity::new(36, "ShortBrpLocation")
                .list("_SpecList", &[SYSTEM])
                .property("_Label", Property::Octets(b"2(E,1)".to_vec()))
                .property("_SpecList", Property::NoFields),
            NamedEntity::new(37, "ShortBrpLocation")
                .list("_SpecList", &[SYSTEM])
                .property("_Label", Property::Octets(b"2(E,3)".to_vec()))
                .property("_SpecList", Property::NoFields),
        ];
        if with_coords {
            let coords: [f64; 12] = [
                0.0, 0.0, 0.0, // origin
                1.0, 0.0, 0.0, // x
                0.0, 1.0, 0.0, // y
                0.0, 0.0, 1.0, // z
            ];
            let mut ids = Vec::new();
            for (idx, val) in coords.iter().enumerate() {
                let id = 50_u8.checked_add(u8::try_from(idx).unwrap()).unwrap();
                ids.push(id);
                extra.push(number(id, "Coord", *val));
            }
            system = system.list("_Coord", &ids);
        }
        if with_ref_axis_system {
            system = system.one("RefAxisSystem", 65);
            extra.push(NamedEntity::new(65, "AxisSystem"));
        }
        let mut records = vec![
            NamedEntity::new(SURFACE, "GSMFill"),
            NamedEntity::new(OTHER, "GSMFill"),
            system,
            feature("GSMTranslate")
                .one("ToTransfor", SURFACE)
                .one("Direction", 30)
                .one("Distance", 31)
                .property("Type", Property::Integer(0)),
        ];
        records.extend(extra);
        admit(&named_part(&[SURFACE, OTHER, SYSTEM, USER], records))
    };
    assert_eq!(losses(&translate_along(true, false)), [false, false, false]);
    assert_eq!(losses(&translate_along(false, false)), [false, false, true]);
    assert_eq!(losses(&translate_along(true, true)), [false, false, true]);
}

#[test]
fn a_loft_with_a_missing_section_record_keeps_no_shape() {
    let result = after_surfaces(
        feature("GSMLoft").list("Sections", &[SURFACE, 40, OTHER]),
        Vec::new(),
    );
    let op = operation(result.ir(), USER);
    assert_eq!(op["family"], "loft", "{op}");
}

#[test]
fn a_line_sweep_with_a_missing_first_length_keeps_the_second_in_place() {
    let result = after_surfaces(
        feature("GSMSweep").one("TypeObject", 30),
        vec![
            NamedEntity::new(30, "GSMSweepSegment")
                .list("GuideCrv", &[SURFACE, OTHER])
                .list("Length", &[40, 31])
                .property("Mode", Property::Integer(1)),
            length(31, "Length", 12.0),
        ],
    );
    let op = operation(result.ir(), USER);
    let lengths = op["section"]["value"]["lengths"]
        .as_array()
        .expect("line sweep lengths");
    assert_eq!(lengths.len(), 2, "{op}");
    assert!(lengths[0].is_null(), "{op}");
    assert!(!lengths[1].is_null(), "{op}");
}

#[test]
fn a_listed_entity_without_a_record_is_reported() {
    let result = after_surfaces(
        feature("GSMAssemble").list("Elements", &[SURFACE, 40, OTHER]),
        Vec::new(),
    );
    assert!(
        has_loss(&result, CatiaLossCode::DesignOperandsUnread, ""),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn a_line_sweep_with_a_missing_first_guide_does_not_move_the_second_to_its_place() {
    let line = |guides: &'static [u8]| {
        let result = after_surfaces(
            feature("GSMSweep").one("TypeObject", 30),
            vec![NamedEntity::new(30, "GSMSweepSegment")
                .list("GuideCrv", guides)
                .property("Mode", Property::Integer(4))
                .one("GuideSurf", SURFACE)],
        );
        operation(result.ir(), USER)["section"]["value"]["mode"].clone()
    };
    assert!(!line(&[OTHER]).is_null());
    assert!(line(&[40, OTHER]).is_null());
}

#[test]
fn a_loft_with_an_unknown_section_coupling_keeps_it_as_an_option() {
    let result = after_surfaces(
        feature("GSMLoft")
            .list("Sections", &[SURFACE, OTHER])
            .property("SectionCoupling", Property::Integer(5)),
        Vec::new(),
    );
    let op = operation(result.ir(), USER);
    assert_eq!(
        op["native_options"]["catia:SectionCoupling"]["value"]["value"], 5,
        "{op}"
    );
}

#[test]
fn a_fill_boundary_with_an_unknown_continuity_keeps_point_contact_support_tension_and_values() {
    let result = after_surfaces(
        feature("GSMFill").list("Boundary", &[23, 24, 25]),
        vec![
            NamedEntity::new(23, "GSMFillBoundary")
                .one("BoundaryWire", SURFACE)
                .one("Support", OTHER)
                .one("TensionValues", 26)
                .property("BoundaryContinuity", Property::Integer(3)),
            NamedEntity::new(24, "GSMFillBoundary")
                .one("BoundaryWire", OTHER)
                .one("Support", SURFACE)
                .one("TensionValues", 27)
                .property("BoundaryContinuity", Property::Integer(4)),
            NamedEntity::new(25, "GSMFillBoundary")
                .one("BoundaryWire", SURFACE)
                .one("Support", OTHER)
                .one("TensionValues", 28),
            number(26, "Tension", 2.5),
            number(27, "Tension", 3.5),
            number(28, "Tension", 4.5),
        ],
    );
    let op = operation(result.ir(), USER);
    for index in 0..3 {
        let condition = &op["bounds"]["outer"][index]["condition"];
        assert_eq!(condition["kind"], "free", "{index}: {op}");
        assert!(!condition["value"]["support"].is_null(), "{index}: {op}");
    }
    assert_eq!(
        op["native_options"]["catia:BoundaryContinuity"]["value"]
            .as_array()
            .expect("both unknown continuities")
            .iter()
            .map(|item| item["value"]["value"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![3, 4],
        "{op}"
    );
    let tensions = op["native_options"]["catia:TensionValues"]["value"]
        .as_array()
        .expect("tension values preserved when continuity falls back to free");
    assert_eq!(tensions.len(), 3, "{op}");
    assert!(
        has_loss(&result, CatiaLossCode::DesignContinuityAssumed, ""),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn a_blend_limit_with_an_unknown_continuity_keeps_point_contact_support_tension_and_values() {
    let result = after_surfaces(
        feature("GSMBlend")
            .one("StartLimit", 23)
            .one("EndLimit", 24),
        vec![
            NamedEntity::new(23, "GSMBlendLimit")
                .one("Curve", SURFACE)
                .one("Support", OTHER)
                .one("TensionValues", 25)
                .property("Continuity", Property::Integer(3)),
            NamedEntity::new(24, "GSMBlendLimit")
                .one("Curve", OTHER)
                .one("Support", SURFACE)
                .one("TensionValues", 26)
                .property("Continuity", Property::Integer(4)),
            number(25, "Tension", 1.5),
            number(26, "Tension", 2.5),
        ],
    );
    let op = operation(result.ir(), USER);
    for index in 0..2 {
        let condition = &op["sections"][index]["condition"];
        assert_eq!(condition["kind"], "free", "{index}: {op}");
        assert!(!condition["value"]["support"].is_null(), "{index}: {op}");
    }
    assert_eq!(
        op["native_options"]["catia:Continuity"]["value"]
            .as_array()
            .expect("both unknown continuities")
            .iter()
            .map(|item| item["value"]["value"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![3, 4],
        "{op}"
    );
    let tensions = op["native_options"]["catia:TensionValues"]["value"]
        .as_array()
        .expect("tension values preserved when continuity falls back to free");
    assert_eq!(tensions.len(), 2, "{op}");
    assert!(
        has_loss(&result, CatiaLossCode::DesignContinuityAssumed, ""),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn a_loft_with_a_missing_guide_record_keeps_no_shape() {
    let result = after_surfaces(
        feature("GSMLoft")
            .list("Sections", &[SURFACE, OTHER])
            .list("Guides", &[40]),
        Vec::new(),
    );
    let op = operation(result.ir(), USER);
    assert_eq!(op["family"], "loft", "{op}");
}

#[test]
fn an_extrapolation_with_an_unknown_continuity_type_keeps_it_as_an_option() {
    let result = after_surfaces(
        feature("GSMExtrapol")
            .list("ToExtrapol", &[SURFACE])
            .property("ContinuityType", Property::Integer(2)),
        Vec::new(),
    );
    let op = operation(result.ir(), USER);
    assert!(op["method"].is_null(), "{op}");
    assert_eq!(
        op["native_options"]["catia:ContinuityType"]["value"]["value"], 2,
        "{op}"
    );
}

#[test]
fn a_circle_sweep_with_an_unknown_mode_keeps_it_as_an_option() {
    let result = after_surfaces(
        feature("GSMSweep").one("TypeObject", 30),
        vec![NamedEntity::new(30, "GSMSweepCircle")
            .one("Guide", SURFACE)
            .property("Mode", Property::Integer(9))],
    );
    let op = operation(result.ir(), USER);
    assert_eq!(
        op["native_options"]["catia:Mode"]["value"]["value"], 9,
        "{op}"
    );
}

#[test]
fn a_loft_with_i32_min_section_orientation_does_not_panic() {
    let result = after_surfaces(
        feature("GSMLoft")
            .list("Sections", &[SURFACE, OTHER])
            .property(
                "SectionOrientations",
                Property::SignedIntegers(vec![i32::MIN, 1]),
            ),
        Vec::new(),
    );
    let op = operation(result.ir(), USER);
    let sections = op["sections"].as_array().expect("loft sections");
    assert_eq!(sections.len(), 2, "{op}");
    assert!(
        sections.iter().all(|section| section.get("flip").is_none()),
        "{op}"
    );
}
