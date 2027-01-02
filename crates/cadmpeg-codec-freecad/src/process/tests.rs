// SPDX-License-Identifier: Apache-2.0
//! The expectations are what `corpus/freecad_fcstd/author_cam_fixture.py`
//! sets and the documents it saves store.

use crate::test_support::link_list_property;
use cadmpeg_test_support::decode::demanding;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::json;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::DecodeResult;
use serde_json::Value;

use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::{archive, assert_valid_document, rewrite_entry};
use crate::FcstdCodec;

const EPS_NEAR_VALUE: f64 = 1.0e-6;

const CAM: [(&str, &[u8]); 2] = [
    (
        "1.0.2",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/freecad_fcstd/fixtures/cam/cam-1.0.2.FCStd"
        )),
    ),
    (
        "1.1.4",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/freecad_fcstd/fixtures/cam/cam-1.1.4.FCStd"
        )),
    ),
];

const STOCK: [(&str, &[u8]); 2] = [
    (
        "1.0.2",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/freecad_fcstd/fixtures/cam/cam-stock-1.0.2.FCStd"
        )),
    ),
    (
        "1.1.4",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/freecad_fcstd/fixtures/cam/cam-stock-1.1.4.FCStd"
        )),
    ),
];

const LOOSE: [(&str, &[u8]); 2] = [
    (
        "1.0.2",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/freecad_fcstd/fixtures/cam/cam-loose-1.0.2.FCStd"
        )),
    ),
    (
        "1.1.4",
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../corpus/freecad_fcstd/fixtures/cam/cam-loose-1.1.4.FCStd"
        )),
    ),
];

fn decode(bytes: &[u8], depth: DecodeDepth) -> DecodeResult {
    demanding(&FcstdCodec, bytes, depth).expect("decode")
}

struct Read {
    version: &'static str,
    process: Value,
    losses: Vec<String>,
}

impl Read {
    fn new(version: &'static str, bytes: &[u8]) -> Self {
        let decoded = decode(bytes, DecodeDepth::Design);
        assert!(decoded.ir().scope().process);
        assert_valid_document(decoded.ir());
        Self::of(version, decoded.ir(), &decoded)
    }

    fn of(version: &'static str, ir: &CadIr, decoded: &DecodeResult) -> Self {
        Self {
            version,
            process: cadmpeg_core::serde_erase::json::to_value(&ir.process)
                .expect("process records"),
            losses: decoded
                .report()
                .losses
                .iter()
                .filter(|loss| {
                    loss.code == FreecadLossCode::ProcessOperandNotTransferred.note("").code
                })
                .map(|loss| loss.message.clone())
                .collect(),
        }
    }

    fn record(&self, arena: &str, key: &str) -> &Value {
        self.process[arena]
            .as_array()
            .expect("arena")
            .iter()
            .find(|record| {
                record["id"]
                    .as_str()
                    .and_then(|id| id.split_once('#'))
                    .is_some_and(|(_, found)| found == key)
            })
            .unwrap_or_else(|| panic!("{} {arena} {key}", self.version))
    }

    fn operation(&self, name: &str, pointer: &str) -> Value {
        self.record("operations", name)
            .pointer(pointer)
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn parameter(&self, path: &str) -> (Value, Vec<String>, Value) {
        let parameter = self.record("parameters", path);
        let definition = &parameter["definition"];
        let neutral = &definition["value"]["value"];
        let refs = neutral["refs"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|reference| match reference["value"].as_str() {
                Some(id) => id.to_owned(),
                None => reference["value"]["target"]["value"]
                    .as_str()
                    .expect("reference")
                    .to_owned(),
            })
            .collect();
        let text = if definition["kind"] == "computed" {
            json!("computed")
        } else {
            neutral["text"].clone()
        };
        (text, refs, parameter["value"]["value"].clone())
    }

    fn stored(&self, path: &str) -> Value {
        self.parameter(path).2
    }

    fn holds(&self, path: &str) -> bool {
        let id = format!("fcstd:process:parameter#{path}");
        self.process["parameters"]
            .as_array()
            .expect("parameters")
            .iter()
            .any(|parameter| parameter["id"] == id.as_str())
    }

    fn charged(&self, text: &str) -> bool {
        self.losses.iter().any(|loss| loss.contains(text))
    }
}

fn cam() -> [Read; 2] {
    CAM.map(|(version, bytes)| Read::new(version, bytes))
}

fn stock() -> [Read; 2] {
    STOCK.map(|(version, bytes)| Read::new(version, bytes))
}

fn loose() -> [Read; 2] {
    LOOSE.map(|(version, bytes)| Read::new(version, bytes))
}

fn literal(value: impl Into<Value>) -> Value {
    json!({"kind": "literal", "value": value.into()})
}

fn bound(path: &str) -> Value {
    json!({"kind": "parameter", "value": {
        "kind": "process",
        "value": format!("fcstd:process:parameter#{path}"),
    }})
}

fn cell(address: &str) -> Value {
    json!({"kind": "parameter", "value": {"kind": "design", "value": {"target": {
        "kind": "parameter",
        "value": format!("fcstd:design:parameter#Sheet:cell:{address}"),
    }}}})
}

fn near(value: &Value, expected: f64) {
    let value = value.as_f64().expect("number");
    assert!(
        (value - expected).abs() < EPS_NEAR_VALUE,
        "{value} {expected}"
    );
}

fn picks(geometry: &Value) -> Vec<(Value, Vec<String>)> {
    geometry["source"]["value"]
        .as_array()
        .expect("selections")
        .iter()
        .map(|entry| {
            let names = entry["selection"]["picks"]["value"]
                .as_array()
                .expect("picks")
                .iter()
                .map(|pick| {
                    let within = &pick["target"]["value"]["within"]["value"];
                    format!(
                        "{} {}",
                        within.as_str().expect("owner"),
                        pick["native"]["value"]["value"].as_str().expect("name")
                    )
                })
                .collect();
            (entry["workpiece"].clone(), names)
        })
        .collect()
}

#[test]
fn a_job_is_a_setup_and_a_program() {
    for read in cam() {
        let setup = read.record("setups", "Job");
        assert_eq!(setup["name"], "Job");
        assert_eq!(setup["job"]["value"], json!({"kind": "milling"}));
        assert_eq!(setup["axes"], "two_and_half");
        let offsets: Vec<_> = setup["work_offsets"]
            .as_array()
            .expect("offsets")
            .iter()
            .map(|offset| offset["value"]["value"].clone())
            .collect();
        assert_eq!(offsets, [json!(1), json!(2)]);
        assert_eq!(setup["wcs"]["orientation"]["value"]["kind"], "model");
        assert_eq!(setup["wcs"]["origin"]["value"]["kind"], "model_origin");
        assert!(setup["wcs"].get("placement").is_none());
        let program = read.record("programs", "Job");
        assert_eq!(program["post"], "linuxcnc");
        assert_eq!(program["output"], json!({}));
        assert_eq!(read.stored("Job/PostProcessorOutputFile"), "%D/%d.ngc");
        assert_eq!(read.stored("Job/OrderOutputBy"), "Tool");
        assert_eq!(
            read.record("parameters", "Job/OrderOutputBy")["owner"]["kind"],
            "program"
        );
        assert_eq!(read.stored("Job/GeometryTolerance"), 0.01);
        assert_eq!(read.stored("SetupSheet/ClearanceHeightOffset"), 6.0);
        assert!(!read.holds("Job/PostProcessor"));
    }
}

#[test]
fn a_workpiece_is_a_clone_at_its_placement() {
    for read in cam() {
        let workpieces = &read.record("setups", "Job")["workpieces"];
        let target = |index: usize| &workpieces[index]["workpiece"]["picks"]["value"][0]["target"];
        assert_eq!(
            target(0),
            &json!({"kind": "container_result", "value": "fcstd:design:container#Body"})
        );
        assert_eq!(
            target(1),
            &json!({"kind": "feature_result", "value": "fcstd:design:feature#Cut"})
        );
        let body = [
            [0.0, -1.0, 0.0, 10.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        for (row, expected) in body.iter().enumerate() {
            for (column, expected) in expected.iter().enumerate() {
                near(&workpieces[0]["placement"][row][column], *expected);
            }
        }
        assert_eq!(
            workpieces[1]["placement"],
            json!([
                [1.0, 0.0, 0.0, 100.0],
                [0.0, 1.0, 0.0, 5.0],
                [0.0, 0.0, 1.0, 0.0]
            ])
        );
        assert_eq!(
            read.parameter("Clone001/Placement.Base.x"),
            (
                json!("$0"),
                vec!["fcstd:design:parameter#Sheet:cell:A8".to_owned()],
                json!(100.0)
            )
        );
        assert!(read.charged("Model-Cut"));
        assert_eq!(read.record("setups", "Job")["unstated"], "members");
    }
}

#[test]
fn a_stock_extends_the_models_by_signed_offsets() {
    for read in cam() {
        let stock = &read.record("setups", "Job")["stock"]["value"];
        assert_eq!(stock["kind"], "relative");
        assert_eq!(
            stock["value"]["low"],
            json!([literal(-0.5), literal(1.0), literal(0.0)])
        );
        assert_eq!(
            stock["value"]["high"],
            json!([cell("A6"), literal(1.0), literal(1.0)])
        );
        assert_eq!(
            stock["value"]["corner"],
            json!({"x": -20.0, "y": 0.0, "z": 0.0})
        );
        assert!(!read.charged("FCStd CAM object Stock:"));
    }
}

#[test]
fn the_steps_are_the_operation_list() {
    for read in cam() {
        let steps = read.record("setups", "Job")["steps"]
            .as_array()
            .expect("steps");
        let place = |name: &str| {
            steps.iter().position(|step| {
                step["value"] == format!("fcstd:process:operation#{name}").as_str()
            })
        };
        assert_eq!(place("Profile"), Some(0));
        assert!(place("Pocket") < place("Copy"));
        assert!(place("Custom") < place("Array"));
        assert_eq!(place("Bounded"), None);
        read.record("operations", "Bounded");
        let functions: Vec<_> = steps
            .iter()
            .filter(|step| step["kind"] == "function")
            .map(|step| {
                (
                    step["value"]["function"].clone(),
                    step["value"].get("suppressed").cloned(),
                )
            })
            .collect();
        let offset = |number: u32| json!({"kind": "work_offset", "value": {"kind": "number", "value": number}});
        assert_eq!(
            functions,
            [
                (json!({"kind": "optional_stop"}), None),
                (json!({"kind": "stop"}), None),
                (
                    json!({"kind": "message", "value": "check the clamps"}),
                    None
                ),
                (offset(2), Some(literal(false))),
                (offset(9), Some(literal(true))),
            ]
        );
        assert_eq!(read.stored("Halt/Label"), "Halt");
    }
}

#[test]
fn a_tool_states_its_stored_shape() {
    for read in cam() {
        let mill = |names: [&str; 2]| match read.version {
            "1.0.2" => names[0].to_owned(),
            _ => names[1].to_owned(),
        };
        let flat = read.record("tools", &mill(["ToolBit", "Endmill"]));
        assert_eq!(flat["class"], "flat_endmill");
        assert_eq!(flat["native_kind"]["value"]["value"], "endmill");
        assert_eq!(flat["cutter"]["flute_length"], literal(30.0));
        assert_eq!(flat["cutter"]["overall_length"], literal(50.0));
        assert_eq!(flat["cutter"]["shank_diameter"], literal(3.0));
        assert_eq!(flat["material"], "HSS");
        assert!(flat.get("chip_load").is_none());
        let driven = read.record("tools", &mill(["ToolBit001", "Endmill001"]));
        assert_eq!(driven["cutter"]["diameter"], cell("A7"));
        let drill = read.record("tools", &mill(["ToolBit002", "Drill"]));
        assert_eq!(drill["class"], "drill");
        assert_eq!(drill["cutter"]["diameter"], literal(3.0));
        near(
            &drill["cutter"]["tip_angle"]["value"],
            119.0_f64.to_radians(),
        );
        let ball = read.record("tools", &mill(["ToolBit003", "Ballend"]));
        assert_eq!(ball["class"], "ball_endmill");
        let engraver = read.record("tools", &mill(["ToolBit004", "V_Bit"]));
        assert_eq!(engraver["class"], "unclassified");
        assert_eq!(
            engraver["native_kind"]["value"]["value"],
            mill(["v_bit", "v-bit"]).as_str()
        );
        assert_eq!(engraver["cutter"]["tip_diameter"], literal(1.0));
        near(
            &engraver["cutter"]["taper_angle"]["value"],
            45.0_f64.to_radians(),
        );
        if read.version == "1.0.2" {
            assert!(flat.get("library").is_none());
            assert!(flat["cutter"].get("flutes").is_none());
            assert_eq!(read.stored("ToolBit/Flutes"), 0);
        } else {
            assert_eq!(
                flat["library"],
                json!({"kind": "guid", "value": "5c94e5f1-5129-4141-a3d1-be91b4f59e86"})
            );
            assert_eq!(flat["cutter"]["flutes"], literal(4));
        }
    }
}

#[test]
fn a_controller_is_a_preset() {
    for read in cam() {
        let flat = read.record(
            "presets",
            match read.version {
                "1.0.2" => "TC__Default_Tool",
                _ => "TC__5mm_Endmill",
            },
        );
        assert_eq!(flat["name"], "TC flat");
        assert_eq!(flat["nc"]["number"], literal(1));
        let technology = &flat["technology"];
        assert_eq!(
            technology["feeds"],
            json!([
                [{"kind": "cutting"}, {"kind": "per_time", "value": literal(20.0)}],
                [{"kind": "plunge"}, {"kind": "per_time", "value": literal(4.0)}],
            ])
        );
        near(
            &technology["spindle"]["value"]["value"],
            8000.0 * std::f64::consts::PI / 30.0,
        );
        assert_eq!(technology["spindle_direction"]["value"], "clockwise");
        let direction =
            |name: &str| &read.record("presets", name)["technology"]["spindle_direction"]["value"];
        if read.version == "1.0.2" {
            assert_eq!(direction("TC_drill"), "counter_clockwise");
        } else {
            assert_eq!(direction("TC_drill"), "clockwise");
            assert_eq!(read.stored("TC_drill/SpindleDir"), "Reverse");
            assert_eq!(direction("TC_v_bit"), "counter_clockwise");
        }
        assert!(flat.get("unstated").is_none());
    }
}

#[test]
fn a_controller_binds_the_cells_that_drive_it() {
    for read in cam() {
        let preset = read.record("presets", "TC_endmill");
        assert_eq!(preset["technology"]["feeds"][0][1]["value"], cell("A2"));
        assert_eq!(
            preset["technology"]["spindle"]["value"],
            bound("TC_endmill/SpindleSpeed")
        );
        let (text, refs, value) = read.parameter("TC_endmill/SpindleSpeed");
        assert_eq!(text, "$0 * 1[rev/min]");
        assert_eq!(refs, ["fcstd:design:parameter#Sheet:cell:A3"]);
        near(&value, 4200.0 * std::f64::consts::PI / 30.0);
        assert_eq!(preset["nc"]["number"], bound("TC_endmill/ToolNumber"));
        assert_eq!(
            read.parameter("TC_endmill/ToolNumber"),
            (
                json!("round($0)"),
                vec!["fcstd:design:parameter#Sheet:cell:A4".to_owned()],
                json!(7)
            )
        );
    }
}

fn unheld(decoded: &DecodeResult) -> Vec<String> {
    let code = FreecadLossCode::ParameterBindingUnheld.note("").code;
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn a_binding_that_a_process_record_holds_is_not_charged_as_unheld() {
    for (version, bytes) in CAM.into_iter().chain(STOCK).chain(LOOSE) {
        let decoded = decode(bytes, DecodeDepth::Design);
        assert_eq!(unheld(&decoded), Vec::<String>::new(), "{version}");
    }
}

#[test]
fn a_binding_of_a_job_that_is_not_read_is_charged_as_unheld() {
    let job = format!(
        "{}{}",
        proxy("Path.Main.Job", "ObjectJob"),
        r#"<Property name="GeometryTolerance" type="App::PropertyLength"><Float value="1"/></Property><Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="GeometryTolerance" expression="1 mm"/></ExpressionEngine></Property>"#
    );
    let decoded = decode(
        &document(&[("Path::FeaturePython", "Job", &job)]),
        DecodeDepth::Design,
    );
    assert!(decoded.ir().process.setups.is_empty());
    let charged = unheld(&decoded);
    assert!(
        matches!(charged.as_slice(), [message] if message.contains("Job")
            && message.contains("GeometryTolerance = 1 mm")),
        "{charged:?}"
    );
}

#[test]
fn a_controller_whose_bit_was_removed_is_a_preset_with_no_tool() {
    for read in loose() {
        let preset = read.record("presets", "TC_endmill");
        assert_eq!(preset["name"], "TC loose");
        assert_eq!(preset["nc"]["number"], literal(6));
        assert!(preset.get("tool").is_none());
        assert!(preset.get("unstated").is_none());
        assert!(!read.charged("TC loose"));
        assert!(read.process["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .all(|tool| tool["native_kind"]["value"]["value"] != "ToolController"));
        assert_eq!(
            read.operation("Custom", "/tooling"),
            json!({"kind": "preset", "value": "fcstd:process:preset#TC_endmill"})
        );
    }
}

#[test]
fn a_function_step_binds_the_cell_that_drives_it() {
    for read in loose() {
        let steps = read.record("setups", "Job")["steps"]
            .as_array()
            .expect("steps");
        for (index, name, address, active) in
            [(1, "Fixture", "A1", true), (2, "FixtureIdle", "A2", false)]
        {
            let path = format!("{name}/Active");
            let step = &steps[index]["value"];
            assert_eq!(
                step["suppressed"],
                json!({"kind": "negated", "value": {
                    "kind": "process",
                    "value": format!("fcstd:process:parameter#{path}"),
                }})
            );
            assert_eq!(
                read.parameter(&path),
                (
                    json!("round($0) != 0"),
                    vec![format!("fcstd:design:parameter#Sheet:cell:{address}")],
                    json!(active)
                )
            );
            let parameter = read.record("parameters", &path);
            assert_eq!(parameter["name"], format!("{name}.Active").as_str());
            assert_eq!(
                parameter["owner"],
                json!({"kind": "setup", "value": "fcstd:process:setup#Job"})
            );
        }
        assert!(!read.charged("CAM object Fixture"));
    }
}

#[test]
fn a_profile_states_typed_and_driven_values() {
    for read in cam() {
        let operation = |pointer: &str| read.operation("Profile", pointer);
        assert_eq!(operation("/comment"), "outer wall");
        assert_eq!(
            operation("/kind/class"),
            json!({"kind": "milling", "value": "side"})
        );
        assert_eq!(operation("/heights/top/offset"), literal(20.0));
        assert_eq!(operation("/heights/bottom/offset"), literal(14.0));
        assert_eq!(operation("/heights/top/from/value/kind"), "wcs");
        assert_eq!(
            operation("/heights/clearance/offset"),
            bound("Profile/ClearanceHeight")
        );
        assert_eq!(
            read.parameter("Profile/ClearanceHeight"),
            (
                json!("$0 + $1"),
                vec![
                    "fcstd:process:parameter#Profile/OpStockZMax".to_owned(),
                    "fcstd:process:parameter#SetupSheet/ClearanceHeightOffset".to_owned(),
                ],
                json!(27.0)
            )
        );
        assert_eq!(
            read.parameter("Profile/OpStockZMax"),
            (json!("computed"), Vec::new(), json!(21.0))
        );
        assert!(!read.holds("Profile/StartDepth"));
        assert_eq!(operation("/technology/stepdown"), cell("A1"));
        assert_eq!(operation("/technology/stepdown_rule/value"), "fixed");
        assert_eq!(operation("/technology/coolant/value/kind"), "mist");
        assert_eq!(operation("/technology/compensation/value/kind"), "right");
        assert_eq!(
            operation("/technology/stock_to_leave_radial"),
            literal(0.25)
        );
        assert_eq!(operation("/technology/cut_mode"), Value::Null);
        assert_eq!(read.stored("Profile/Direction"), "CCW");
        assert_eq!(read.stored("Profile/Side"), "Outside");
        assert_eq!(
            read.parameter("Profile/JoinType"),
            (json!("\"Round\""), Vec::new(), json!("Round"))
        );
        assert_eq!(
            picks(&operation("/geometry/0")),
            [(
                json!(0),
                vec!["fcstd:design:container#Body Face3".to_owned()]
            )]
        );
        if read.version == "1.1.4" {
            assert_eq!(
                operation("/technology/finishing_stepover"),
                json!({"count": literal(2), "step": literal(1.25)})
            );
        }
        assert_eq!(operation("/suppressed"), literal(false));
        assert_eq!(
            read.record("toolpaths", "Profile")["content"]["value"],
            "fcstd:native:property#Profile:Path"
        );
    }
}

#[test]
fn a_pocket_states_its_cut_and_its_links() {
    for read in cam() {
        let operation = |pointer: &str| read.operation("Pocket", pointer);
        assert_eq!(operation("/technology/cut_mode/value/kind"), "conventional");
        assert_eq!(
            operation("/technology/finishing_stepdown"),
            json!({"count": literal(1), "step": literal(0.5)})
        );
        assert_eq!(
            operation("/technology/stock_to_leave_radial"),
            literal(0.125)
        );
        assert_eq!(operation("/linking"), json!({"stay_down": literal(true)}));
        assert_eq!(read.stored("Pocket/StepOver"), 40);
        assert!(!read.holds("Pocket/CutMode"));
        let driven = |pointer: &str| read.operation("PocketBound", pointer);
        assert_eq!(
            driven("/technology/cut_mode"),
            json!({
                "value": {"kind": "conventional"},
                "parameters": ["fcstd:process:parameter#PocketBound/CutMode"],
            })
        );
        assert_eq!(
            read.parameter("PocketBound/CutMode"),
            (
                json!("$0"),
                vec!["fcstd:design:parameter#Sheet:cell:A9".to_owned()],
                json!("Conventional")
            )
        );
        assert_eq!(
            driven("/suppressed"),
            json!({"kind": "negated", "value": {
                "kind": "process",
                "value": "fcstd:process:parameter#PocketBound/Active",
            }})
        );
        assert_eq!(
            read.parameter("PocketBound/Active"),
            (
                json!("round($0) != 0"),
                vec!["fcstd:design:parameter#Sheet:cell:A5".to_owned()],
                json!(true)
            )
        );
        assert_eq!(driven("/technology/finishing_stepdown"), Value::Null);
    }
}

#[test]
fn an_operation_picks_each_model_it_machines() {
    for read in cam() {
        assert_eq!(
            picks(&read.operation("Face", "/geometry/0")),
            [
                (
                    json!(0),
                    vec!["fcstd:design:container#Body Face3".to_owned()]
                ),
                (json!(1), vec!["fcstd:design:feature#Cut Face3".to_owned()]),
            ]
        );
        assert_eq!(
            read.operation("Face", "/technology/cut_mode/value/kind"),
            "climb"
        );
        assert_eq!(read.operation("Inactive", "/suppressed"), literal(true));
    }
}

#[test]
fn a_drilling_states_its_cycle() {
    for read in cam() {
        let cycle = |name: &str, pointer: &str| read.operation(name, &format!("/cycle{pointer}"));
        assert_eq!(cycle("Drilling", "/kind/value/kind"), "chip_break");
        assert_eq!(cycle("Drilling", "/increment"), literal(2.0));
        assert_eq!(cycle("Drilling", "/dwell"), Value::Null);
        assert_eq!(
            read.operation("Drilling", "/heights/feed/offset"),
            literal(12.0)
        );
        assert_eq!(
            cycle("Drilling", "/depth"),
            json!({"tip_through": literal(false)})
        );
        assert_eq!(cycle("DrillDwell", "/kind/value/kind"), "drill");
        assert_eq!(cycle("DrillDwell", "/dwell"), literal(0.5));
        assert_eq!(cycle("DrillDwell", "/increment"), Value::Null);
        assert_eq!(
            cycle("DrillDwell", "/depth"),
            json!({"tip_through": literal(true)})
        );
        assert_eq!(read.stored("DrillDwell/RetractMode"), "G99");
        assert_eq!(cycle("DrillBoth", "/kind/value/kind"), "deep");
        assert_eq!(
            cycle("DrillBoth", "/increment"),
            bound("DrillBoth/PeckDepth")
        );
        assert_eq!(cycle("DrillBoth", "/dwell"), literal(0.25));
        assert_eq!(cycle("DrillBoth", "/depth"), Value::Null);
        assert_eq!(read.stored("DrillBoth/ExtraOffset"), "2x Drill Tip");
        assert!(read.charged("DrillBoth: ExtraOffset"));
        assert!(read.charged("DrillBoth: the application outputs no hole"));
        assert_eq!(read.operation("DrillBoth", "/unstated"), "members");
        assert_eq!(read.operation("DrillDwell", "/unstated"), Value::Null);
        assert_eq!(cycle("DrillBore", "/kind/value/kind"), "bore");
        if read.version == "1.1.4" {
            assert_eq!(cycle("Tapping", "/kind/value/kind"), "tap");
        }
    }
}

#[test]
fn a_drilling_states_its_disabled_holes_and_typed_locations() {
    for read in cam() {
        let machined = read.operation("Drilling", "/geometry/0");
        assert_eq!(machined["role"]["kind"], "machine");
        assert_eq!(
            picks(&machined),
            [(
                json!(1),
                vec![
                    "fcstd:design:feature#Cut Face7".to_owned(),
                    "fcstd:design:feature#Cut Face8".to_owned(),
                ]
            )]
        );
        let excluded = read.operation("Drilling", "/geometry/1");
        assert_eq!(excluded["role"]["kind"], "exclude");
        assert_eq!(
            picks(&excluded),
            [(json!(1), vec!["fcstd:design:feature#Cut Face8".to_owned()])]
        );
        let points = read.operation("DrillDwell", "/geometry/1");
        assert_eq!(points["slot"], "Locations");
        for (index, x) in [105.0, 106.5].into_iter().enumerate() {
            assert_eq!(
                points["source"]["value"][index]["construction"]["resolved"],
                json!({"x": x, "y": 9.0, "z": 0.0})
            );
        }
    }
}

#[test]
fn the_other_operations_state_what_their_class_stores() {
    for read in cam() {
        let adaptive = |pointer: &str| read.operation("Adaptive", pointer);
        assert_eq!(adaptive("/technology/stock_to_leave_radial"), literal(0.3));
        assert_eq!(adaptive("/plunge/kind/value/kind"), "helix");
        near(&adaptive("/plunge/angle/value"), 4.0_f64.to_radians());
        assert_eq!(adaptive("/linking/lift"), literal(0.2));
        assert_eq!(
            read.operation("Deburr", "/technology/chamfer"),
            json!({"width": literal(1.0), "tip_offset": literal(0.5)})
        );
        assert_eq!(
            read.operation("Helix", "/technology/cut_mode/value/kind"),
            "conventional"
        );
        let thread = |pointer: &str| read.operation("Thread", pointer);
        assert_eq!(thread("/technology/cut_mode/value/kind"), "climb");
        assert_eq!(thread("/technology/thread_hand/value"), "right");
        assert_eq!(
            thread("/technology/helix_rise/value"),
            json!({"kind": "pitch", "value": literal(1.0)})
        );
        for (index, role, slot, point) in [
            (0, "machine", json!("CustomPoint1"), [102.0, 8.0, 10.0]),
            (1, "machine", json!("CustomPoint2"), [150.0, 8.0, 10.0]),
            (2, "start", Value::Null, [101.0, 7.0, 12.0]),
        ] {
            let geometry =
                |rest: &str| read.operation("Slot", &format!("/geometry/{index}/{rest}"));
            assert_eq!(geometry("role/kind"), role);
            assert_eq!(geometry("slot"), slot);
            assert_eq!(
                geometry("source/value/0/construction/resolved"),
                json!({"x": point[0], "y": point[1], "z": point[2]})
            );
        }
        assert_eq!(read.operation("Engrave", "/kind/class/kind"), "engraving");
        assert!(read.charged("Moved: Placement"));
        assert_eq!(read.operation("Moved", "/unstated"), "members");
        assert_eq!(read.stored("Moved/Placement.Base.z"), 3.0);
        assert_eq!(read.record("toolpaths", "Moved")["status"], "stale");
        assert_eq!(read.record("toolpaths", "Adaptive")["status"], "current");
    }
}

#[test]
fn an_engraving_cuts_the_whole_shapes_it_names() {
    for read in cam() {
        for name in ["EngraveText", "Vcarve"] {
            let geometry = read.operation(name, "/geometry");
            assert_eq!(geometry.as_array().map(Vec::len), Some(1));
            assert_eq!(geometry[0]["role"]["kind"], "machine");
            let selection = &geometry[0]["source"]["value"][0];
            assert!(selection.get("workpiece").is_none_or(Value::is_null));
            assert!(selection["selection"]["picks"]["value"]
                .to_string()
                .contains("ShapeString"));
            assert!(!read.holds(&format!("{name}/BaseShapes")));
            assert_eq!(read.operation(name, "/unstated"), Value::Null);
        }
    }
}

#[test]
fn a_layer_mode_states_whether_the_step_places_levels() {
    for read in cam() {
        let technology =
            |name: &str, field: &str| read.operation(name, &format!("/technology/{field}"));
        for (name, multiple) in [
            ("Surface", false),
            ("Groove", false),
            ("Waterline", true),
            ("Slot", true),
        ] {
            assert_eq!(technology(name, "multiple_depths"), literal(multiple));
            let rule = technology(name, "stepdown_rule/value");
            assert_eq!(rule == Value::Null, !multiple, "{name}");
            assert!(!read.holds(&format!("{name}/LayerMode")));
        }
        assert_eq!(technology("Surface", "axial_offset"), literal(0.25));
        assert_eq!(technology("Waterline", "axial_offset"), literal(0.0));
        assert_eq!(
            technology("HelixAllowance", "stock_to_leave_radial"),
            literal(0.375)
        );
    }
}

#[test]
fn a_profile_on_edges_charges_the_side_it_does_not_state() {
    for read in cam() {
        assert_eq!(
            read.operation("Edges", "/technology/compensation"),
            Value::Null
        );
        assert_eq!(read.operation("Edges", "/unstated"), "members");
        assert!(read.charged("Edges: the side of the profile"));
        assert_eq!(read.stored("Edges/Side"), "Outside");
        assert_eq!(read.stored("Edges/Direction"), "CW");
        if read.version == "1.1.4" {
            assert_eq!(
                read.operation("Passes", "/technology/finishing_stepover"),
                Value::Null
            );
            assert_eq!(read.stored("Passes/NumPasses"), 3);
            assert_eq!(read.operation("Passes", "/unstated"), Value::Null);
        }
    }
}

#[test]
fn a_profile_on_a_face_of_an_object_named_edge_states_its_side() {
    for (version, bytes) in CAM {
        let renamed =
            crate::test_support::test_archive::rewrite_entry(bytes, "Document.xml", |xml| {
                let text = std::str::from_utf8(xml).unwrap();
                assert!(text.contains(r#"sub="Face3""#));
                text.replace(r#"sub="Face3""#, r#"sub="MyEdge.Face3""#)
                    .into_bytes()
            });
        let read = Read::new(version, &renamed);
        assert_eq!(
            read.operation("Profile", "/technology/compensation/value/kind"),
            "right"
        );
    }
}

#[test]
fn a_custom_is_an_unclassified_operation() {
    for read in cam() {
        let custom = |pointer: &str| read.operation("Custom", pointer);
        assert_eq!(
            custom("/kind"),
            json!({"kind": "machining", "class": {"kind": "unclassified"}})
        );
        assert_eq!(custom("/tooling/kind"), "preset");
        assert_eq!(custom("/technology/coolant/value/kind"), "flood");
        assert_eq!(read.stored("Custom/Gcode"), "G0 X0 Y0\nG1 Z-1 F100");
        read.record("toolpaths", "Custom");
        assert_eq!(read.stored("CustomFile/Source"), "File");
        assert!(!read.holds("CustomFile/Gcode"));
    }
}

#[test]
fn a_modifier_takes_the_path_of_its_inputs() {
    for read in cam() {
        let kind = |name: &str| read.operation(name, "/kind");
        let modifier = |modifier: &str, inputs: &[&str]| {
            let inputs: Vec<_> = inputs
                .iter()
                .map(|input| format!("fcstd:process:operation#{input}"))
                .collect();
            json!({"kind": "modifier", "modifier": modifier, "inputs": inputs})
        };
        assert_eq!(kind("RampEntryDressup"), modifier("ramp", &["Ramped"]));
        assert_eq!(
            kind("LeadInOutDressup"),
            modifier("lead_in_out", &["RampEntryDressup"])
        );
        assert_eq!(kind("DressupTag"), modifier("tags", &["Tagged"]));
        assert_eq!(kind("DressupDogbone"), modifier("dogbone", &["Boned"]));
        assert_eq!(
            kind("DressupPathBoundary"),
            modifier("boundary", &["Bounded"])
        );
        assert_eq!(kind("Copy"), modifier("unclassified", &["Pocket"]));
        assert_eq!(kind("Array"), modifier("pattern", &["Face", "Custom"]));
        let stored = match read.version {
            "1.0.2" => json!("fcstd:process:preset#TC__Default_Tool"),
            _ => Value::Null,
        };
        assert_eq!(read.operation("Array", "/tooling/value"), stored);
        assert_eq!(read.stored("Array/Offset.y"), 80.0);
        assert_eq!(read.stored("Stock001/ExtXneg"), 1.0);
        assert_eq!(
            read.operation("DressupPathBoundary", "/unstated"),
            "members"
        );
    }
}

#[test]
fn a_ramp_descends_at_the_complement_of_the_stored_angle() {
    for read in cam() {
        let plunge = read.operation("RampEntryDressup", "/plunge");
        assert_eq!(plunge["kind"]["value"]["kind"], "ramp");
        near(&plunge["angle"]["value"], 10.0_f64.to_radians());
        assert_eq!(read.stored("RampEntryDressup/Method"), "RampMethod3");
    }
}

#[test]
fn a_lead_states_the_form_of_its_style() {
    for read in cam() {
        let leads = read.operation("LeadInOutDressup", "/leads");
        let linking = read.operation("LeadInOutDressup", "/linking");
        let [entry, exit] = [&leads["entry"], &leads["exit"]];
        assert_eq!(entry["enabled"], literal(true));
        assert_eq!(entry["line_length"], literal(0.5));
        assert_eq!(entry["line_turn"]["value"]["kind"], "tangent");
        assert_eq!(exit["line_length"], literal(3.0));
        assert_eq!(exit["line_turn"]["value"]["kind"], "tangent");
        assert!(exit.get("arc_radius").is_none());
        if read.version == "1.0.2" {
            assert_eq!(entry["arc_radius"], literal(4.0));
            near(&entry["arc_sweep"]["value"], 90.0_f64.to_radians());
            assert_eq!(linking["stay_down"], literal(true));
        } else {
            assert_eq!(entry["arc_radius"], bound("LeadInOutDressup/RadiusIn"));
            near(&entry["arc_sweep"]["value"], 75.0_f64.to_radians());
            assert_eq!(linking["stay_down_distance"], literal(7.0));
            assert_eq!(
                read.parameter("LeadInOutDressup/RadiusIn"),
                (
                    json!("$0 / 1[mm] / 2 * 1.5 * 1[mm]"),
                    vec!["fcstd:process:parameter#Endmill/Diameter".to_owned()],
                    json!(3.75)
                )
            );
        }
    }
}

#[test]
fn tags_state_their_tabs_and_positions() {
    for read in cam() {
        let operation = |pointer: &str| read.operation("DressupTag", pointer);
        assert_eq!(
            operation("/technology/tabs"),
            json!({
                "height": literal(2.0),
                "width": literal(5.0),
                "shape": {"value": "rectangular", "parameters": []},
                "placement": {"kind": "native", "value": "Positions"},
            })
        );
        let all = operation("/geometry/0/source/value");
        assert_eq!(all.as_array().expect("points").len(), 4);
        let off = operation("/geometry/1");
        assert_eq!(off["role"]["kind"], "exclude");
        assert_eq!(off["source"]["value"], json!([all[1]]));
        near(&all[1]["construction"]["resolved"]["x"], 12.5);
        near(&all[1]["construction"]["resolved"]["y"], 10.0);
        near(&all[1]["construction"]["resolved"]["z"], 20.000_001);
    }
}

#[test]
fn a_tab_with_sloped_sides_is_charged() {
    for read in cam() {
        let operation = |pointer: &str| read.operation("DressupTag001", pointer);
        assert_eq!(operation("/technology/tabs"), Value::Null);
        assert_eq!(operation("/unstated"), "members");
        assert!(read.charged("Default tags: a tab with sloped"));
        near(&read.stored("DressupTag001/Angle"), 45.0_f64.to_radians());
        assert_eq!(read.stored("DressupTag001/Height"), 0.5);
    }
}

#[test]
fn a_tag_dressup_whose_disabled_list_is_not_read_is_charged() {
    let list = r#"<IntegerList count="1">
                        <I v="1"/>"#;
    let broken = rewrite_entry(CAM[1].1, "Document.xml", |bytes| {
        let document = std::str::from_utf8(bytes).expect("document");
        assert_eq!(document.matches(list).count(), 1);
        document
            .replace(list, &list.replace("\"1\"/>", "\"x\"/>"))
            .into_bytes()
    });
    let read = Read::new("", &broken);
    assert_eq!(read.operation("DressupTag", "/unstated"), "members");
    assert!(read.charged("Disabled is not read"));
}

#[test]
fn an_operation_picks_the_axes_and_planes_of_a_frame() {
    let job = proxy("Path.Main.Job", "ObjectJob") + &link("Operations", "Operations");
    let list = link_list_property("Group", &["Slot"]);
    let slot = proxy("Path.Op.Slot", "ObjectSlot")
        + r#"<Property name="Base" type="App::PropertyLinkSubList"><LinkSubList count="3"><Link obj="Sketch" sub="H_Axis"/><Link obj="Frame" sub="XY_Plane"/><Link obj="Sketch" sub="Edge1"/></LinkSubList></Property>"#;
    let placement = r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>"#;
    let geometry = r#"<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" StartZ="0" EndX="1" EndY="0" EndZ="0"/></Geometry></GeometryList></Property>"#;
    let sketch = geometry.to_owned() + placement;
    let read = Read::new(
        "",
        &document(&[
            SOLID,
            ("Sketcher::SketchObject", "Sketch", &sketch),
            ("PartDesign::CoordinateSystem", "Frame", placement),
            ("Path::FeaturePython", "Job", &job),
            ("App::DocumentObjectGroup", "Operations", &list),
            ("Path::FeaturePython", "Slot", &slot),
        ]),
    );
    let picks = read.operation("Slot", "/geometry/0/source/value/0/selection/picks/value");
    let kinds: Vec<_> = (0..3).map(|pick| &picks[pick]["target"]["kind"]).collect();
    assert_eq!(kinds, ["sketch_frame", "datum", "native"], "{picks}");
    assert_eq!(picks[0]["target"]["value"]["entity"], "x_axis");
    assert_eq!(
        picks[1]["target"]["value"]["feature"],
        "fcstd:design:feature#Frame"
    );
    assert_eq!(picks[2]["native"]["value"]["value"], "Edge1");
}

#[test]
fn a_stock_stays_where_it_is_stored() {
    for read in stock() {
        let stock = |job: &str| read.record("setups", job)["stock"]["value"].clone();
        let grown = stock("GrownJob");
        assert_eq!(grown["kind"], "relative");
        assert_eq!(
            grown["value"]["corner"],
            json!({"x": -5.0, "y": -5.0, "z": 0.0})
        );
        assert!(!read.charged("CAM object Stock:"));
        let placed = stock("PlacedJob");
        assert_eq!(placed["kind"], "solid");
        assert_eq!(
            placed["value"]["placement"],
            json!([
                [1.0, 0.0, 0.0, -5.0],
                [0.0, 1.0, 0.0, -5.0],
                [0.0, 0.0, 1.0, -12.0]
            ])
        );
        assert_eq!(
            read.record("setups", "PlacedJob")["workpieces"][0]["placement"][2],
            json!([0.0, 0.0, 1.0, -10.0])
        );
        assert!(read.record("setups", "PlacedJob").get("unstated").is_none());
        let moved = stock("MovedJob");
        assert!(moved["value"].get("corner").is_none());
        assert_eq!(read.record("setups", "MovedJob")["unstated"], "members");
    }
}

#[test]
fn each_stock_states_its_solid() {
    for read in stock() {
        let of = |job: &str| read.record("setups", job)["stock"]["value"].clone();
        let placed = |x: f64, y: f64, z: f64| json!({"kind": "transform", "value": [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]]});
        let boxed = of("BoxJob");
        assert_eq!(
            boxed["value"]["shape"],
            json!({"kind": "box", "size": [literal(24.0), literal(26.0), literal(12.0)]})
        );
        assert_eq!(boxed["value"]["placement"], placed(-2.0, -3.0, -1.0));
        let round = of("RoundJob");
        assert_eq!(
            round["value"]["shape"],
            json!({"kind": "cylinder", "diameter": literal(30.0), "length": literal(14.0)})
        );
        assert_eq!(round["value"]["placement"], placed(10.0, 10.0, -1.0));
        let solid = of("SolidJob");
        assert_eq!(solid["kind"], "solid");
        assert_eq!(
            solid["value"]["selection"]["picks"]["value"][0]["target"]["value"],
            "fcstd:design:feature#Billet"
        );
        let moved = read.record("setups", "MovedJob");
        assert_eq!(moved["stock"]["value"]["kind"], "relative");
        assert_eq!(moved["unstated"], "members");
        assert!(read.charged("Placement moves the record, which has no field for it"));
    }
}

#[test]
fn a_job_type_states_the_motion_it_names() {
    for read in stock() {
        let of = |job: &str| {
            let setup = read.record("setups", job);
            (setup["job"]["value"]["kind"].clone(), setup["axes"].clone())
        };
        assert_eq!(of("BoxJob"), (json!("milling"), Value::Null));
        assert_eq!(of("RoundJob"), (json!("turning"), Value::Null));
        assert_eq!(of("SolidJob"), (json!("milling"), json!("simultaneous")));
        assert_eq!(read.stored("BoxJob/JobType"), "2D");
    }
}

#[test]
fn two_jobs_share_one_set_of_values() {
    for read in stock() {
        let boxed = read.record("setups", "BoxJob");
        let shared = read.record("setups", "SharedJob");
        assert_eq!(shared["stock"], boxed["stock"]);
        assert!(boxed.get("unstated").is_none());
        assert_eq!(shared["unstated"], "members");
        assert!(read.charged("another job holds the values"));
        assert_eq!(
            read.record("parameters", "SetupSheet/HorizRapid")["owner"],
            json!({"kind": "setup", "value": "fcstd:process:setup#BoxJob"})
        );
    }
}

fn document(objects: &[(&str, &str, &str)]) -> Vec<u8> {
    let count = objects.len();
    let declared = objects
        .iter()
        .zip(1..)
        .map(|((type_name, name, _), id)| {
            format!(r#"<Object type="{type_name}" name="{name}" id="{id}"/>"#)
        })
        .collect::<Vec<_>>()
        .concat();
    let data = objects
        .iter()
        .map(|(_, name, body)| {
            let properties = body.matches("<Property ").count();
            format!(
                r#"<Object name="{name}"><Properties Count="{properties}">{body}</Properties></Object>"#
            )
        })
        .collect::<Vec<_>>()
        .concat();
    archive(&format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="{count}">{declared}</Objects><ObjectData Count="{count}">{data}</ObjectData></Document>"#
    ))
}

fn proxy(module: &str, class: &str) -> String {
    format!(
        r#"<Property name="Proxy" type="App::PropertyPythonObject"><Python value="" encoded="yes" module="{module}" class="{class}"/></Property>"#
    )
}

fn link(name: &str, target: &str) -> String {
    format!(
        r#"<Property name="{name}" type="App::PropertyLink"><Link value="{target}"/></Property>"#
    )
}

const SOLID: (&str, &str, &str) = (
    "Part::Box",
    "Box",
    r#"<Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property>"#,
);

#[test]
fn a_property_with_two_value_elements_is_not_read() {
    let job = proxy("Path.Main.Job", "ObjectJob") + &link("Operations", "Operations");
    let list = link_list_property("Group", &["One", "Two", "Three"]);
    let profile = |points: &str, passes: &str| {
        proxy("Path.Op.Profile", "ObjectProfile")
            + r#"<Property name="UseStartPoint" type="App::PropertyBool"><Bool value="true"/></Property>"#
            + &format!(
                r#"<Property name="StartPoint" type="App::PropertyVectorDistance">{points}</Property><Property name="NumPasses" type="App::PropertyInteger">{passes}</Property>"#
            )
    };
    let point = r#"<PropertyVector valueX="1" valueY="2" valueZ="3"/>"#;
    let passes = r#"<Integer value="3"/>"#;
    let one = profile(point, passes);
    let three = proxy("Path.Op.Profile", "ObjectProfile")
        + r#"<Property name="Good" type="App::PropertyVector"><PropertyVector valueX="7" valueY="2" valueZ="1"/></Property>"#
        + r#"<Property name="Bad" type="App::PropertyVector"><PropertyVector valueX="7" valueY="nan" valueZ="1"/></Property>"#
        + r#"<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="2"><Expression path="ClearanceHeight" expression="Three.Good.x"/><Expression path="SafeHeight" expression="Three.Bad.x"/></ExpressionEngine></Property>"#;
    let two = profile(&point.repeat(2), &passes.repeat(2));
    let read = Read::new(
        "",
        &document(&[
            SOLID,
            ("Path::FeaturePython", "Job", &job),
            ("App::DocumentObjectGroup", "Operations", &list),
            ("Path::FeaturePython", "One", &one),
            ("Path::FeaturePython", "Two", &two),
            ("Path::FeaturePython", "Three", &three),
        ]),
    );
    let starts = |name: &str| {
        read.operation(name, "/geometry")
            .as_array()
            .into_iter()
            .flatten()
            .filter(|geometry| geometry["role"]["kind"] == "start")
            .count()
    };
    assert_eq!(starts("One"), 1);
    assert_eq!(starts("Two"), 0);
    let finishing = |name: &str| read.operation(name, "/technology/finishing_stepover");
    assert!(finishing("One").is_object());
    assert!(finishing("Two").is_null());
    assert!(read.holds("Three/Good.x"));
    assert!(!read.holds("Three/Bad.x"));
}

#[test]
fn a_geometry_decode_charges_the_manufacturing_it_does_not_read() {
    let decoded = decode(CAM[0].1, DecodeDepth::Geometry);
    assert!(!decoded.ir().scope().process);
    assert!(decoded.ir().process.setups.is_empty());
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.to_string() == "decode/depth.not-delivered" && loss.message.contains("process")
    }));
}

#[test]
fn a_job_with_no_design_scope_is_not_a_setup() {
    let job = proxy("Path.Main.Job", "ObjectJob");
    let decoded = decode(
        &document(&[("Path::FeaturePython", "Job", &job)]),
        DecodeDepth::Design,
    );
    let read = Read::of("", decoded.ir(), &decoded);
    assert!(decoded.ir().process.setups.is_empty());
    assert_valid_document(decoded.ir());
    assert!(read.charged("is not a setup"));
}

#[test]
fn a_controller_whose_bit_is_not_in_the_document_is_marked() {
    let controller = proxy("Path.Tool.Controller", "ToolController") + &link("Tool", "Elsewhere");
    let read = Read::new(
        "",
        &document(&[SOLID, ("Path::FeaturePython", "Controller", &controller)]),
    );
    let preset = read.record("presets", "Controller");
    assert!(preset.get("tool").is_none());
    assert_eq!(preset["unstated"], "members");
    assert_eq!(read.process["tools"], json!([]));
    assert!(read.charged("Tool is not read"));
}

#[test]
fn an_operation_is_in_one_setup() {
    let job =
        |operations: &str| proxy("Path.Main.Job", "ObjectJob") + &link("Operations", operations);
    let (one, two) = (job("OperationsOne"), job("OperationsTwo"));
    let list = link_list_property("Group", &["Slot"]);
    let slot = proxy("Path.Op.Slot", "ObjectSlot");
    let read = Read::new(
        "",
        &document(&[
            SOLID,
            ("Path::FeaturePython", "One", &one),
            ("Path::FeaturePython", "Two", &two),
            ("App::DocumentObjectGroup", "OperationsOne", &list),
            ("App::DocumentObjectGroup", "OperationsTwo", &list),
            ("Path::FeaturePython", "Slot", &slot),
        ]),
    );
    assert_eq!(
        read.record("setups", "One")["steps"],
        json!([{"kind": "operation", "value": "fcstd:process:operation#Slot"}])
    );
    let second = read.record("setups", "Two");
    assert_eq!(second["steps"], json!([]));
    assert_eq!(second["unstated"], "members");
}

#[test]
fn modifiers_that_take_each_other_lose_one_input() {
    let job = proxy("Path.Main.Job", "ObjectJob") + &link("Operations", "Operations");
    let list = link_list_property("Group", &["First"]);
    let dressup =
        |base: &str| proxy("Path.Dressup.Gui.RampEntry", "ObjectDressup") + &link("Base", base);
    let (first, second) = (dressup("Second"), dressup("First"));
    let read = Read::new(
        "",
        &document(&[
            SOLID,
            ("Path::FeaturePython", "Job", &job),
            ("App::DocumentObjectGroup", "Operations", &list),
            ("Path::FeaturePython", "First", &first),
            ("Path::FeaturePython", "Second", &second),
        ]),
    );
    assert_eq!(
        read.operation("First", "/kind/inputs"),
        json!(["fcstd:process:operation#Second"])
    );
    assert_eq!(
        read.operation("Second", "/kind/class"),
        json!({"kind": "unclassified"})
    );
    assert_eq!(read.operation("Second", "/unstated"), "members");
}

#[test]
fn nesting_past_the_limit_is_refused_by_the_object() {
    let names = |prefix: &str| -> Vec<String> {
        (0..300).map(|index| format!("{prefix}{index}")).collect()
    };
    let (groups, dressups) = (names("Group"), names("Dressup"));
    let nested = |members: &[String], index: usize, last: &str| {
        members
            .get(index + 1)
            .map_or(last, String::as_str)
            .to_owned()
    };
    let group_bodies: Vec<String> = (0..groups.len())
        .map(|index| link_list_property("Group", &[&nested(&groups, index, "Slot")]))
        .collect();
    let dressup_bodies: Vec<String> = (0..dressups.len())
        .map(|index| {
            proxy("Path.Dressup.Gui.RampEntry", "ObjectDressup")
                + &link("Base", &nested(&dressups, index, "Slot"))
        })
        .collect();
    let job = proxy("Path.Main.Job", "ObjectJob") + &link("Operations", "Operations");
    let list = link_list_property("Group", &["Group0", "Dressup0"]);
    let slot = proxy("Path.Op.Slot", "ObjectSlot");
    let mut objects = vec![
        SOLID,
        ("Path::FeaturePython", "Job", job.as_str()),
        ("App::DocumentObjectGroup", "Operations", list.as_str()),
        ("Path::FeaturePython", "Slot", slot.as_str()),
    ];
    for (name, body) in groups.iter().zip(&group_bodies) {
        objects.push(("App::DocumentObjectGroup", name, body));
    }
    for (name, body) in dressups.iter().zip(&dressup_bodies) {
        objects.push(("Path::FeaturePython", name, body));
    }
    let read = Read::new("", &document(&objects));
    let setup = read.record("setups", "Job");
    assert_eq!(setup["unstated"], "members");
    assert!(read.charged("Group32: the group nests"));
    assert_eq!(read.operation("Dressup31", "/unstated"), "members");
    assert!(read.charged("Dressup32: the step is in no job"));
    assert_eq!(setup["steps"].as_array().map(Vec::len), Some(2));
}

#[test]
fn a_value_that_a_needed_member_cannot_state_marks_its_record() {
    let length = |name: &str, value: &str| {
        format!(
            r#"<Property name="{name}" type="App::PropertyLength"><Float value="{value}"/></Property>"#
        )
    };
    let job = proxy("Path.Main.Job", "ObjectJob")
        + &link("Operations", "Operations")
        + &link("Stock", "Stock");
    let list = link_list_property("Group", &["Deburr", "Tags", "Profile"]);
    let stock = proxy("Path.Main.Stock", "StockCreateBox")
        + &length("Length", "0")
        + &length("Width", "2")
        + &length("Height", "2");
    let bit = r#"<Property name="CuttingEdgeAngle" type="App::PropertyAngle"><Float value="90"/></Property>"#;
    let controller = proxy("Path.Tool.Controller", "ToolController") + &link("Tool", "Bit");
    let deburr = proxy("Path.Op.Deburr", "ObjectDeburr")
        + &link("ToolController", "Controller")
        + &length("Width", "-1")
        + &length("ExtraDepth", "0");
    let tags = proxy("Path.Dressup.Tags", "ObjectTagDressup")
        + &link("Base", "Deburr")
        + r#"<Property name="Positions" type="App::PropertyVectorList"><VectorList file=""/></Property>"#
        + r#"<Property name="Angle" type="App::PropertyAngle"><Float value="90"/></Property>"#
        + &length("Radius", "0")
        + &length("Height", "0")
        + &length("Width", "2");
    let profile = proxy("Path.Op.Profile", "ObjectProfile")
        + r#"<Property name="NumPasses" type="App::PropertyInteger"><Integer value="3"/></Property>"#
        + &length("Stepover", "-1");
    let read = Read::new(
        "",
        &document(&[
            SOLID,
            ("Path::FeaturePython", "Job", &job),
            ("App::DocumentObjectGroup", "Operations", &list),
            ("Part::FeaturePython", "Stock", &stock),
            ("Part::FeaturePython", "Bit", bit),
            ("Path::FeaturePython", "Controller", &controller),
            ("Path::FeaturePython", "Deburr", &deburr),
            ("Path::FeaturePython", "Tags", &tags),
            ("Path::FeaturePython", "Profile", &profile),
        ]),
    );
    assert_eq!(read.record("setups", "Job")["unstated"], "members");
    for (name, member) in [
        ("Deburr", "Width"),
        ("Tags", "Height"),
        ("Profile", "Stepover"),
        ("Stock", "Length"),
    ] {
        assert!(
            read.charged(&format!("{name}: {member} is not a value")),
            "{name}"
        );
    }
    for name in ["Deburr", "Tags", "Profile"] {
        assert_eq!(read.operation(name, "/unstated"), "members");
    }
}

#[test]
fn a_stock_binds_the_parameter_of_a_pattern_stage() {
    let length = |name: &str, value: u32| {
        format!(
            r#"<Property name="{name}" type="App::PropertyLength"><Float value="{value}"/></Property>"#
        )
    };
    let row = r#"<Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property>"#
        .to_owned()
        + &length("Length", 30)
        + r#"<Property name="Occurrences" type="App::PropertyIntegerConstraint"><Integer value="3"/></Property>"#;
    let multi = link_list_property("Originals", &["Box"])
        + &link_list_property("Transformations", &["Row"]);
    let job = proxy("Path.Main.Job", "ObjectJob") + &link("Stock", "Stock");
    let stock = proxy("Path.Main.Stock", "StockCreateBox")
        + &length("Length", 30)
        + &length("Width", 2)
        + &length("Height", 2)
        + r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>"#
        + r#"<Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Length" expression="Row.Length"/></ExpressionEngine></Property>"#;
    let read = Read::new(
        "",
        &document(&[
            SOLID,
            ("PartDesign::LinearPattern", "Row", &row),
            ("PartDesign::MultiTransform", "Multi", &multi),
            ("Path::FeaturePython", "Job", &job),
            ("Part::FeaturePython", "Stock", &stock),
        ]),
    );
    assert_eq!(
        read.record("setups", "Job")["stock"]["value"]["value"]["shape"]["size"],
        json!([
            {"kind": "parameter", "value": {"kind": "design", "value": {"target": {
                "kind": "parameter",
                "value": "fcstd:design:parameter#Row:Length",
            }}}},
            literal(2.0),
            literal(2.0)
        ])
    );
}

#[test]
fn a_toolpath_names_a_stored_property() {
    for (version, bytes) in CAM {
        let decoded = crate::test_support::decode_without_native(bytes);
        let ir = decoded.ir();
        assert_valid_document(ir);
        let stored = crate::test_support::stored_properties(ir);
        assert!(!ir.process.toolpaths.is_empty(), "{version}");
        for toolpath in &ir.process.toolpaths {
            let cadmpeg_ir::process::toolpath::ToolpathContent::Native(record) = &toolpath.content
            else {
                panic!("{version} {}", toolpath.id);
            };
            assert!(stored.contains(record.as_str()), "{version} {record}");
        }
    }
}

#[test]
fn a_cyclic_group_in_a_job_reports_a_loss() {
    let job = proxy("Path.Main.Job", "ObjectJob") + &link("Operations", "Operations");
    let group_a = link_list_property("Group", &["GroupA"]);
    let ops = link_list_property("Group", &["GroupA"]);
    let read = Read::new(
        "",
        &document(&[
            SOLID,
            ("Path::FeaturePython", "Job", &job),
            ("App::DocumentObjectGroup", "Operations", &ops),
            ("App::DocumentObjectGroup", "GroupA", &group_a),
        ]),
    );
    assert!(
        read.charged("GroupA"),
        "expected cyclic group loss, got: {:?}",
        read.losses
    );
}

#[test]
fn malformed_cam_enumeration_is_rejected_and_charges_loss() {
    let job = proxy("Path.Main.Job", "ObjectJob") + &link("Operations", "Operations");
    let ops = link_list_property("Group", &["Profile"]);
    let profile = proxy("Path.Op.Profile", "ObjectProfile")
        + r#"<Property name="Direction" type="App::PropertyEnumeration"><Integer value="0"/><CustomEnumList count="1"><Enum/><Enum value="Climb"/></CustomEnumList></Property>"#;
    let decoded = decode(
        &document(&[
            SOLID,
            ("Path::FeaturePython", "Job", &job),
            ("App::DocumentObjectGroup", "Operations", &ops),
            ("Path::FeaturePython", "Profile", &profile),
        ]),
        DecodeDepth::Design,
    );
    assert!(decoded.ir().scope().process);
    assert_valid_document(decoded.ir());
    let read = Read::of("", decoded.ir(), &decoded);
    assert!(
        decoded.report().losses.iter().any(|loss| {
            loss.code == FreecadLossCode::PersistencePayloadUnresolved.note("").code
                && loss.message.contains("Profile/Direction")
        }),
        "expected PersistencePayloadUnresolved for Profile/Direction: {:?}",
        decoded.report().losses
    );
    assert!(
        read.charged("Direction is unreadable"),
        "expected Direction unreadable loss, got: {:?}",
        read.losses
    );
    assert_ne!(
        read.process["parameters"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["id"] == "fcstd:process:parameter#Profile/Direction")
            .and_then(|p| p["value"]["value"].as_str()),
        Some("Climb")
    );
}

#[test]
fn a_profile_on_a_missing_edge_states_no_side() {
    for (version, bytes) in CAM {
        let missing =
            crate::test_support::test_archive::rewrite_entry(bytes, "Document.xml", |xml| {
                let text = std::str::from_utf8(xml).unwrap();
                assert!(text.contains(r#"sub="Face3""#));
                text.replace(r#"sub="Face3""#, r#"sub="?Edge3""#)
                    .into_bytes()
            });
        let read = Read::new(version, &missing);
        assert_eq!(
            read.operation("Profile", "/technology/compensation"),
            Value::Null
        );
    }
}

#[test]
fn an_element_before_the_value_of_the_type_is_not_read_for_it() {
    for (version, bytes) in CAM {
        let preceded =
            crate::test_support::test_archive::rewrite_entry(bytes, "Document.xml", |xml| {
                let text = std::str::from_utf8(xml).unwrap();
                let mut parts = text.split(r#"name="UseComp""#);
                let mut out = parts.next().unwrap().to_owned();
                for part in parts {
                    out.push_str(r#"name="UseComp""#);
                    out.push_str(&part.replacen("<Bool ", "<Note/><Bool ", 1));
                }
                assert!(out.contains("<Note/>"));
                out.into_bytes()
            });
        let read = Read::new(version, &preceded);
        assert_eq!(
            read.operation("Profile", "/technology/compensation/value/kind"),
            "right"
        );
    }
}

#[test]
fn a_wrong_tag_is_not_read_when_the_type_tag_is_missing() {
    for (version, bytes) in CAM {
        let wrong_tag =
            crate::test_support::test_archive::rewrite_entry(bytes, "Document.xml", |xml| {
                let text = std::str::from_utf8(xml).unwrap();
                let mut parts = text.split(r#"name="UseComp""#);
                let mut out = parts.next().unwrap().to_owned();
                let mut replaced = false;
                for part in parts {
                    out.push_str(r#"name="UseComp""#);
                    if part.contains("<Bool ") {
                        replaced = true;
                        out.push_str(&part.replacen("<Bool ", "<String ", 1));
                    } else {
                        out.push_str(part);
                    }
                }
                assert!(replaced);
                out.into_bytes()
            });
        let read = Read::new(version, &wrong_tag);
        assert_eq!(
            read.operation("Profile", "/technology/compensation"),
            Value::Null
        );
    }
}
