// SPDX-License-Identifier: Apache-2.0
//! Operands of surface, wireframe, and transform features over synthetic
//! named records (`catia.md` §7.3.3).

use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::design::container::Container;
use cadmpeg_test_support::EditableDecodeResult;
use serde_json::Value;

use super::super::tests::{
    admit, angle, at, input, length, operation, picks, sketch, stored, term, user, PLANE, SKETCH,
    USER,
};
use crate::design_v11::tests::{container, decode, design_findings, has_loss, member};
use crate::loss::CatiaLossCode;
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_feature_tree::{
    named_part, named_stream, NamedEntity, Property, Stored,
};

/// A surface before the feature under test.
const SURFACE: u8 = 20;
/// A second surface.
const OTHER: u8 = 21;
const SIDE: CatiaLossCode = CatiaLossCode::DesignSurfaceSideAssumed;
const READING: CatiaLossCode = CatiaLossCode::DesignSurfaceReadingAssumed;
const SENSE: CatiaLossCode = CatiaLossCode::DesignOperandSenseAssumed;

/// A part whose body lists two surfaces and then `user`.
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

/// The direction 30 with the components (0, 0, 2).
fn components() -> Vec<NamedEntity> {
    vec![
        NamedEntity::new(30, "GSMDirection")
            .property("DirType", Property::Integer(1))
            .one("RatioX", 31)
            .one("RatioY", 32)
            .one("RatioZ", 33),
        number(31, "RatioX", 0.0),
        number(32, "RatioY", 0.0),
        number(33, "RatioZ", 2.0),
    ]
}

fn losses(result: &EditableDecodeResult) -> [bool; 3] {
    [SIDE, READING, SENSE].map(|code| has_loss(result, code, ""))
}

/// The subject, the relation, and the selection of an input.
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

/// A symmetry about a plane is a mirror pattern of its element, one about a
/// line a half turn, and one about a point a scale by minus one.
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

/// A scaling about a point has one factor, and one about a plane has its
/// factor along the normal. A moved point is a point.
#[test]
fn a_scaling_acts_by_the_kind_of_its_reference() {
    for (reference, factors) in [(PLANE, "per_axis"), (22, "uniform"), (23, "uniform")] {
        let result = after_surfaces(
            feature("GSMScaling")
                .one("ToTransfor", SURFACE)
                .one("Reference", reference)
                .one("Ratio", 24),
            vec![
                NamedEntity::new(22, "GSMPoint"),
                NamedEntity::new(23, "GSMTranslate").one("ToTransfor", 22),
                number(24, "Ratio", 1.5),
            ],
        );
        let step = operation(result.ir(), USER)["transformation"]["steps"][0].clone();
        assert_eq!(step["value"]["factors"]["kind"], factors);
        assert_eq!(losses(&result), [false, true, false]);
    }
}

/// A translation of type 0 moves a copy by its distance along its direction.
#[test]
fn a_translation_moves_a_copy_along_its_direction() {
    let translate = || {
        feature("GSMTranslate")
            .one("ToTransfor", SURFACE)
            .one("Direction", 30)
            .one("Distance", 34)
            .property("Type", Property::Integer(0))
    };
    let mut records = components();
    records.push(length(34, "Distance", 12.5));
    let result = after_surfaces(translate(), records);
    let transform = operation(result.ir(), USER);
    assert_eq!(picks(&transform["bodies"]), input(&["feature_result 20"]));
    assert_eq!(transform["mode"]["kind"], "copy");
    let step = &transform["transformation"]["steps"][0];
    assert_eq!(step["kind"], "translate");
    assert_eq!(stored(&result, &step["value"]["distance"]), "12.5[mm]");
    let direction = &step["value"]["direction"]["inputs"][0];
    assert_eq!(direction["role"]["relation"]["kind"], "coordinates");
    assert_eq!(direction["value"]["kind"], "components");
    assert_eq!(stored(&result, &direction["value"]["value"]["z"]), "2");
    assert_eq!(losses(&result), [false, false, true]);

    let result = after_surfaces(
        translate(),
        vec![
            NamedEntity::new(30, "GSMDirection")
                .property("DirType", Property::Integer(0))
                .one("ElementDir", PLANE),
            length(34, "Distance", 12.5),
        ],
    );
    let step = operation(result.ir(), USER)["transformation"]["steps"][0].clone();
    assert_eq!(
        related(&step["value"]["direction"]["inputs"][0]),
        whole("parallel", at("current", &["datum 4"]))
    );
}

/// A transform of the solid of its own body moves that body.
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

/// A sheet extrude runs from its second length to its first. A direction with
/// no element is the normal of its profile, and `Orientation` 1 reverses it.
#[test]
fn a_sheet_extrude_runs_between_its_lengths() {
    let extrude = || {
        feature("GSMExtrude")
            .one("Element1", SKETCH)
            .one("Direction", 30)
            .one("Length1", 34)
            .one("Length2", 35)
            .property("Orientation", Property::Integer(1))
    };
    let lengths = || {
        [
            sketch(),
            length(34, "Length1", 12.5),
            length(35, "Length2", 2.0),
        ]
    };
    let mut records =
        vec![NamedEntity::new(30, "GSMDirection").property("DirType", Property::Integer(0))];
    records.extend(lengths());
    let result = user(extrude(), records);
    let sheet = operation(result.ir(), USER);
    assert_eq!(picks(&sheet["profile"]), input(&["sketch 8"]));
    assert_eq!(sheet["direction"]["kind"], "profile_normal");
    assert_eq!(sheet["direction"]["reversed"]["value"], true);
    assert_eq!(stored(&result, &sheet["span"]["end"]["value"]), "12.5[mm]");
    assert_eq!(stored(&result, &sheet["span"]["start"]["value"]), "2[mm]");
    assert_eq!(losses(&result), [false, true, false]);

    let mut records = components();
    records.extend(lengths());
    let result = user(extrude(), records);
    let direction = operation(result.ir(), USER)["direction"].clone();
    assert_eq!(direction["kind"], "along");
    let input = &direction["direction"]["inputs"][0];
    assert_eq!(input["value"]["value"]["z"]["kind"], "negated");
    assert_eq!(losses(&result), [false, false, false]);
}

/// A circle has its center, its radius, and its support, or the point that
/// its radius ends at.
#[test]
fn a_circle_states_its_center_and_its_radius() {
    let result = user(
        feature("GSMCircle")
            .one("TypeObject", 30)
            .property("Limits", Property::Integer(1)),
        vec![
            NamedEntity::new(30, "GSMCircleCtrRad")
                .one("Center", 31)
                .one("Radius", 32)
                .one("Support", PLANE),
            NamedEntity::new(31, "GSMPoint"),
            length(32, "Radius", 7.5),
        ],
    );
    let circle = operation(result.ir(), USER);
    assert_eq!(circle["definition"]["kind"], "constructed");
    let inputs = circle["definition"]["value"]["inputs"].as_array().unwrap();
    assert_eq!(inputs[0]["role"]["subject"], "origin");
    assert_eq!(inputs[0]["role"]["relation"]["kind"], "coincident");
    assert_eq!(inputs[1]["role"]["relation"]["kind"], "radius");
    assert_eq!(stored(&result, &inputs[1]["value"]["value"]), "7.5[mm]");
    assert_eq!(
        related(&inputs[2]),
        whole("coincident", at("current", &["datum 4"]))
    );
    assert_eq!(
        circle["native_options"]["catia:Limits"]["value"]["value"],
        1
    );
    assert_eq!(losses(&result), [false, false, false]);

    let result = user(
        feature("GSMCircle").one("TypeObject", 30),
        vec![
            NamedEntity::new(30, "GSMCircleCtrPt")
                .one("Center", 31)
                .one("RefPoint", 32),
            NamedEntity::new(31, "GSMPoint"),
            NamedEntity::new(32, "GSMPoint"),
        ],
    );
    let inputs = operation(result.ir(), USER)["definition"]["value"]["inputs"].clone();
    assert_eq!(inputs[1]["role"]["relation"]["kind"], "radius");
    assert!(inputs[1]["reference"].is_object());
}

/// `Orientation` 1 keeps the side that the normal of the tool points to.
/// Tools with different numbers state no common side.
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

/// A trim stores the side of each element against the next one and against the
/// one before. An element whose two neighbors store different numbers states no
/// side.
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

/// `Orientation` 1 offsets a surface along its normal.
#[test]
fn an_offset_surface_lies_along_its_normal() {
    for (orientation, kind) in [(1, "parameter"), (0, "negated")] {
        let result = after_surfaces(
            feature("GSMOffset")
                .one("Offset", SURFACE)
                .one("Length", 34)
                .property("Orientation", Property::Integer(orientation)),
            vec![length(34, "Length", 3.0)],
        );
        let set = operation(result.ir(), USER)["sets"][0].clone();
        assert_eq!(picks(&set["faces"]), input(&["feature_result 20"]));
        assert_eq!(set["distance"]["kind"], kind);
        assert_eq!(losses(&result), [true, false, false]);
    }
}

/// A loft without a Boolean operation is a sheet. The numbers 2 and 3 add and
/// remove its solid.
#[test]
fn a_loft_passes_through_its_sections() {
    for (number, boolean) in [
        (None, "new_body"),
        (Some(2), "new_body"),
        (Some(3), "apply"),
    ] {
        let mut loft = feature("GSMLoft")
            .list("Sections", &[30, 31])
            .one("Spine", 32);
        if let Some(number) = number {
            loft = loft.property("BooleanOperation", Property::Integer(number));
        }
        let result = after_surfaces(
            loft,
            vec![
                NamedEntity::new(30, "GSMLoftSection")
                    .one("SectionCurve", SKETCH)
                    .one("SectionPoint", 33),
                sketch(),
                NamedEntity::new(31, "GSMCurve"),
                NamedEntity::new(32, "GSMCurve"),
                NamedEntity::new(33, "GSMPoint"),
            ],
        );
        let loft = operation(result.ir(), USER);
        let sections = loft["sections"].as_array().unwrap();
        assert_eq!(sections.len(), 2);
        assert_eq!(picks(&sections[0]["form"]), input(&["sketch 8"]));
        assert_eq!(sections[0]["seam"]["kind"], "vertex");
        assert_eq!(loft["spine"]["kind"], "path");
        assert_eq!(loft["output"]["body"].is_null(), number.is_some());
        assert_eq!(loft["output"]["boolean"]["kind"], boolean);
        assert_eq!(losses(&result), [false, true, false]);
    }
}

/// A boundary with a support has a contact with it.
#[test]
fn a_fill_meets_the_support_of_its_boundary() {
    let result = after_surfaces(
        feature("GSMFill").list("Boundary", &[30, 31]),
        vec![
            NamedEntity::new(30, "GSMFillBoundary")
                .one("BoundaryWire", 31)
                .one("Support", SURFACE)
                .property("BoundaryContinuity", Property::Integer(1)),
            NamedEntity::new(31, "GSMCurve"),
        ],
    );
    let bounds = operation(result.ir(), USER)["bounds"].clone();
    let outer = bounds["outer"].as_array().unwrap();
    assert_eq!(outer.len(), 2);
    assert_eq!(outer[0]["condition"]["kind"], "tangent");
    assert!(outer[1]["condition"].is_null());
    assert_eq!(losses(&result), [false, true, false]);
}

/// The one element of a join or of a trim is the seed of a rule that adds no
/// other element.
#[test]
fn a_join_or_a_trim_of_one_element_selects_it() {
    let join = |elements: &[u8]| {
        let result = after_surfaces(
            feature("GSMAssemble")
                .list("Elements", elements)
                .one("DevUser", 34),
            vec![length(34, "DevUser", 0.001)],
        );
        let knit = operation(result.ir(), USER);
        (result, knit)
    };
    let (result, knit) = join(&[SURFACE, OTHER]);
    assert_eq!(
        picks(&knit["elements"]),
        input(&["feature_result 20", "feature_result 21"])
    );
    assert_eq!(stored(&result, &knit["tolerance"]), "0.001[mm]");
    let alone = |selection: &Value| {
        let (rule, seeds, propagation) = term(selection);
        assert_eq!(
            (rule.as_str(), seeds),
            ("explicit", input(&["feature_result 20"]).1)
        );
        assert_eq!(propagation["kind"], "off");
    };
    let (_, knit) = join(&[SURFACE]);
    alone(&knit["elements"]);
    let trimmed = NamedEntity::new(30, "GSMTrimElement").list("Elements", &[SURFACE]);
    let result = after_surfaces(feature("GSMTrim").list("Trimmed", &[30]), vec![trimmed]);
    alone(&operation(result.ir(), USER)["mode"]["elements"]);
}

/// A trimmed element without a stated element is picked by its record.
#[test]
fn a_trim_keeps_an_element_that_states_none() {
    let result = after_surfaces(
        feature("GSMTrim").list("Trimmed", &[30, 31]),
        vec![
            NamedEntity::new(30, "GSMTrimElement").list("Elements", &[SURFACE]),
            NamedEntity::new(31, "GSMTrimElement"),
        ],
    );
    let elements = operation(result.ir(), USER)["mode"]["elements"].clone();
    assert_eq!(picks(&elements), input(&["feature_result 20", "native"]));
    assert_eq!(losses(&result), [false, true, false]);
}

/// An extract of the complement of its selection has no source, and keeps its
/// element, its mode, and the switch.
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

/// Each stored operand is stated where the record lacks another one.
#[test]
fn an_operand_is_stated_without_the_other_ones() {
    let alone = |class, field| {
        let result = after_surfaces(feature(class).one(field, SURFACE), Vec::new());
        operation(result.ir(), USER)
    };
    let surface = || input(&["feature_result 20"]);
    let split = alone("GSMSplit", "ToCut");
    assert_eq!(picks(&split["mode"]["targets"]), surface());
    assert_eq!(split["mode"]["tools"]["tools"]["picks"]["kind"], "unread");
    let split = alone("GSMSplit", "Cutting");
    assert_eq!(picks(&split["mode"]["tools"]["tools"]), surface());
    let project = alone("GSMProject", "ToProject")["definition"]["value"].clone();
    assert_eq!(picks(&project["source"]), surface());
    assert_eq!(project["onto"]["picks"]["kind"], "unread");
    let intersect = alone("GSMIntersect", "ToIntersect2")["definition"]["value"].clone();
    assert_eq!(picks(&intersect["second"]), surface());

    let result = after_surfaces(
        feature("GSMExtrude")
            .one("Element1", SURFACE)
            .property("Orientation", Property::Integer(1)),
        Vec::new(),
    );
    let extrude = operation(result.ir(), USER);
    assert_eq!(picks(&extrude["profile"]), surface());
    assert!(extrude["direction"].is_null());
    let sense = &extrude["native_options"]["catia:Orientation"];
    assert_eq!(sense["value"]["value"], 1);
}

/// The label of a record names the operand of a surface feature, and the
/// element of an option. A field that holds no curve keeps the record, and the
/// sketch that has the curve.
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

/// A swept line of mode 1 joins two guides, and a swept circle of mode 6 has
/// its radius about its guide.
#[test]
fn a_sweep_builds_its_section_by_its_mode() {
    let result = user(
        feature("GSMSweep").one("TypeObject", 30),
        vec![
            NamedEntity::new(30, "GSMSweepSegment")
                .list("GuideCrv", &[31, 32])
                .property("Mode", Property::Integer(1)),
            NamedEntity::new(31, "GSMCurve"),
            NamedEntity::new(32, "GSMCurve"),
        ],
    );
    let section = operation(result.ir(), USER)["section"].clone();
    assert_eq!(section["kind"], "line");
    assert_eq!(section["value"]["mode"]["kind"], "two_guides");
    assert_eq!(losses(&result), [false, true, false]);

    let result = user(
        feature("GSMSweep").one("TypeObject", 30),
        vec![
            NamedEntity::new(30, "GSMSweepCircle")
                .list("Guide", &[31])
                .list("Radius", &[32])
                .property("Mode", Property::Integer(6)),
            NamedEntity::new(31, "GSMCurve"),
            length(32, "Radius", 1.5),
        ],
    );
    let section = operation(result.ir(), USER)["section"].clone();
    assert_eq!(section["value"]["kind"], "center_radius");
    assert_eq!(
        stored(&result, &section["value"]["value"]["radius"]["value"]),
        "1.5[mm]"
    );
}

/// The profile of a sweep follows its first guide where it has no spine.
#[test]
fn a_profile_sweep_follows_its_first_guide() {
    let result = user(
        feature("GSMSweep").one("TypeObject", 30),
        vec![
            NamedEntity::new(30, "GSMSweepUnspec").one("PositioningInputs", 31),
            NamedEntity::new(31, "GSMSweepUnspecPosInputs")
                .one("Profile", SKETCH)
                .list("Guide", &[32, 33])
                .one("RelimElem1", 34),
            sketch(),
            NamedEntity::new(32, "GSMCurve"),
            NamedEntity::new(33, "GSMCurve"),
            NamedEntity::new(34, "GSMPoint"),
        ],
    );
    let sweep = operation(result.ir(), USER);
    assert_eq!(picks(&sweep["section"]), input(&["sketch 8"]));
    assert_eq!(sweep["guides"].as_array().unwrap().len(), 1);
    assert!(sweep["limits"]["start"].is_object());
    assert_eq!(losses(&result), [false, true, false]);
}

/// A projection runs along the normal of its support or along a direction.
#[test]
fn a_projection_states_its_direction() {
    let project = |normal| {
        let result = after_surfaces(
            feature("GSMProject")
                .one("ToProject", OTHER)
                .one("Support", SURFACE)
                .one("Direction", 30)
                .property("Normal", Property::Integer(normal)),
            components(),
        );
        operation(result.ir(), USER)["definition"]["value"]["direction"].clone()
    };
    assert_eq!(project(1)["kind"], "surface_normal");
    assert_eq!(project(0)["kind"], "along");
}

/// A class with no CADIR operation keeps its elements as options, and a
/// record that holds geometry is stored geometry.
#[test]
fn a_class_with_no_operation_keeps_its_elements() {
    let result = after_surfaces(
        feature("GSMCylinder")
            .one("MultiElement", SURFACE)
            .one("ReferenceElement", PLANE),
        Vec::new(),
    );
    let cylinder = operation(result.ir(), USER);
    assert_eq!(cylinder["kind"], "catia:GSMCylinder");
    assert_eq!(
        picks(&cylinder["native_options"]["catia:MultiElement"]["value"]),
        input(&["feature_result 20"])
    );
    assert_eq!(
        picks(&cylinder["native_options"]["catia:ReferenceElement"]["value"]),
        at("current", &["datum 4"])
    );
    for class in ["GSMBiDim", "GSMMonoDim", "GSMZeroDim"] {
        let result = user(feature(class), Vec::new());
        assert_eq!(operation(result.ir(), USER)["origin"]["kind"], "base");
    }
}

/// A sheet extrude with one length keeps it, and the other end is unread.
#[test]
fn a_sheet_extrude_keeps_the_one_length_that_it_stores() {
    for (field, ends) in [
        ("Length1", ["unread", "amount"]),
        ("Length2", ["amount", "unread"]),
    ] {
        let result = after_surfaces(
            feature("GSMExtrude")
                .one("Element1", SURFACE)
                .one(field, 22),
            vec![length(22, field, 6.0)],
        );
        let span = operation(result.ir(), USER)["span"].clone();
        assert_eq!(["start", "end"].map(|end| span[end]["kind"].clone()), ends);
        assert!(has_loss(&result, CatiaLossCode::DesignLimitUnread, ""));
    }
}

/// An extract and a trim select an element one time that two of their records
/// select.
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

/// Transforms of one another are no element, so a symmetry about one has no
/// motion. The two transforms are features that depend on each other.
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

/// A field with a blank name states no option.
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

/// A fillet between two faces has one radius.
#[test]
fn a_face_fillet_states_its_faces_and_its_radius() {
    let result = user(
        feature("FaceFillet")
            .one("Face1", 30)
            .one("Face2", 31)
            .one("Radius", 32),
        vec![
            NamedEntity::new(30, "FeatureRSUR"),
            NamedEntity::new(31, "FeatureRSUR"),
            length(32, "Radius", 2.5),
        ],
    );
    let set = operation(result.ir(), USER)["sets"][0].clone();
    assert_eq!(set["kind"], "faces");
    for side in ["first", "second"] {
        assert_eq!(picks(&set[side]["faces"]), input(&["native"]));
    }
    assert_eq!(stored(&result, &set["section"]["size"]["value"]), "2.5[mm]");
    assert_eq!(losses(&result), [false, true, false]);
}

/// The nearest piece of an element is a rule over it, and an inverted copy has
/// the opposite sense. The reference element of the first is an option.
#[test]
fn a_near_and_an_inverse_copy_their_element() {
    let result = after_surfaces(
        feature("GSMNear")
            .one("MultiElement", SURFACE)
            .one("ReferenceElement", PLANE),
        Vec::new(),
    );
    let near = operation(result.ir(), USER);
    let (rule, seeds, _) = term(&near["source"]);
    assert_eq!(rule, "native");
    assert_eq!(seeds, input(&["feature_result 20"]).1);
    assert_eq!(
        picks(&near["native_options"]["catia:ReferenceElement"]["value"]),
        at("current", &["datum 4"])
    );
    assert_eq!(losses(&result), [false, true, false]);

    let result = after_surfaces(
        feature("GSMInverse").one("InverseElem", SURFACE),
        Vec::new(),
    );
    let inverse = operation(result.ir(), USER);
    assert_eq!(picks(&inverse["source"]), input(&["feature_result 20"]));
    assert_eq!(inverse["reversed"], true);
}

/// A fitted curve passes through its points in list order.
#[test]
fn a_fitted_curve_passes_through_its_points() {
    let result = user(
        feature("St3DCurveFeature")
            .list("ConstructionPoints", &[30, 31])
            .one("SymmetryMode", 32),
        vec![
            NamedEntity::new(32, "Boolean"),
            NamedEntity::new(30, "GSMPoint"),
            NamedEntity::new(31, "GSMPoint"),
        ],
    );
    let stated = operation(result.ir(), USER);
    assert!(stated["native_options"]["catia:SymmetryMode"].is_object());
    let curve = &stated["definition"];
    assert_eq!(curve["kind"], "spline", "{curve}");
    assert_eq!(curve["value"]["points"].as_array().unwrap().len(), 2);
    assert_eq!(losses(&result), [false, true, false]);
}

/// Each input of a user feature is the element at the first place that uses
/// its key. The number of a place is one for the first element of a list, and
/// zero for a field of one element.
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

/// The results that a list feature selects and that no set lists are members
/// right before it.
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

/// A user feature states no result, so a selection of it in a set without an
/// order names no state after it.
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

/// An arc of a radius is tangent to a curve and passes through a point.
#[test]
fn an_arc_between_two_elements_passes_through_a_point() {
    let result = user(
        feature("GSMCircle").one("TypeObject", 30),
        vec![
            NamedEntity::new(30, "GSMCircleBitangentRad")
                .one("Element1", 31)
                .one("Element2", 32)
                .one("Radius", 33),
            NamedEntity::new(31, "FeatureREDGE"),
            NamedEntity::new(32, "FeatureBORDERFVERTEX"),
            length(33, "Radius", 7.5),
        ],
    );
    let inputs = operation(result.ir(), USER)["definition"]["value"]["inputs"].clone();
    assert_eq!(inputs[0]["role"]["relation"]["kind"], "tangent");
    assert_eq!(inputs[1]["role"]["relation"]["kind"], "coincident");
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
