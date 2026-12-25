// SPDX-License-Identifier: Apache-2.0
//! Assemblies whose `STEP_DATA` text the tests write, patched into the
//! compound container of a committed assembly.
//!
//! The container keeps its streams contiguous, so a text that is not longer
//! than the original stream replaces it in place and a space pads the rest.

use std::fmt::Write;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::shared::{Alignment, JointConnector, JointKind};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::Picks;

use cadmpeg_core::decode::{Companion, CompanionError, Companions};

use super::assembly::{
    assert_valid, count_loss, decode_with, named, swap, ASM_BOX, ASM_CYLINDER, ASM_TWO, M05A, P01A,
    SUB3,
};
use crate::loss::AlibreLossCode;

/// The GUID of the document `asm_box`.
const BOX_GUID: &str = "58F88938-2D66-43CA-BFF8-892C49CE60A9";

const IDENTITY: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// The entity that attribute 11 of an inclusion references.
#[derive(Clone, Copy, PartialEq)]
enum Profile {
    /// A `PROFILE` that lists nothing, as every real file has.
    Empty,
    /// A `PROFILE` with a value.
    Filled,
    /// A `PRODUCT`, which is no profile.
    Product,
}

/// One inclusion of a synthetic assembly. Lengths are centimetres.
#[derive(Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent fixture toggles model separate inclusion attributes"
)]
struct Inc {
    path: String,
    guid: String,
    axes: [[f64; 3]; 3],
    scale: f64,
    origin: [f64; 3],
    /// Whether the operator is null instead.
    no_operator: bool,
    /// The hidden flag of the own member; `None` for no own member.
    own: Option<bool>,
    /// The hidden flag of a member that names a component of a subassembly.
    nested: Option<bool>,
    /// The GUID of the member of the subassembly that the nested member names.
    link: String,
    configuration: String,
    /// Attributes after the fifteenth.
    extra: usize,
    /// What attribute 11 references.
    profile: Profile,
    /// Attribute 9; `None` writes null.
    occurrence_guid: bool,
    anchored: bool,
    /// Attribute 10: a flexible subassembly.
    flexible: bool,
}

impl Inc {
    fn new(path: &str, guid: &str) -> Self {
        Self {
            path: path.to_owned(),
            guid: guid.to_owned(),
            axes: IDENTITY,
            scale: 1.0,
            origin: [0.0; 3],
            no_operator: false,
            own: Some(false),
            nested: None,
            link: "A1B2C3D4-0000-4000-8000-000000000001".to_owned(),
            configuration: "Config<1>".to_owned(),
            extra: 0,
            profile: Profile::Empty,
            occurrence_guid: true,
            anchored: false,
            flexible: false,
        }
    }
}

struct Config {
    name: String,
    /// The position written at attribute 1; the list index where `None`.
    position: Option<u32>,
}

/// One constraint of a synthetic assembly: a `DESIGNMATING` over a mate
/// operation whose two operands name the own member of an inclusion.
#[derive(Clone)]
struct Mating {
    name: String,
    /// The mate operation entity.
    entity: &'static str,
    /// The inclusion number and the topology signature of each operand.
    first: (usize, String),
    second: (usize, String),
    /// Whether each operand names the nested member of its inclusion and not
    /// the own member.
    below: [bool; 2],
    /// The distance in centimetres, or the angle in radians.
    value: f64,
    /// The logical at attribute 3, which is true in a concentric and an angle
    /// mate.
    first_logical: bool,
    /// The logical at attribute 5, which is true in a concentric mate.
    odd_logical: Option<bool>,
}

impl Mating {
    fn new(entity: &'static str, first: (usize, &str), second: (usize, &str)) -> Self {
        Self {
            name: "Mate".to_owned(),
            entity,
            first: (first.0, first.1.to_owned()),
            second: (second.0, second.1.to_owned()),
            below: [false; 2],
            value: 0.0,
            first_logical: matches!(entity, "CONCENTRICMATEOPERATION" | "ANGLEMATEOPERATION"),
            odd_logical: None,
        }
    }
}

/// The logical at attribute 5 of a synthetic mate.
fn odd(state: Option<bool>, usual: bool) -> &'static str {
    if state.unwrap_or(usual) {
        ".T."
    } else {
        ".F."
    }
}

/// A synthetic assembly.
struct Synth {
    inclusions: Vec<Inc>,
    configurations: Vec<Config>,
    /// The index of the active configuration, if any.
    active: Option<usize>,
    /// Further entity lines.
    entities: Vec<String>,
    /// Inclusion numbers that the active configuration suppresses.
    suppressed: Vec<usize>,
    /// Lists an inclusion and a configuration that are not records of their
    /// kind.
    broken: bool,
    /// The `Default Units` of the workspace; `None` writes no workspace.
    units: Option<String>,
    datums: Datums,
    /// The constraints, listed at attribute 21 of the assembly.
    mates: Vec<Mating>,
    /// The inclusion numbers that attribute 27 of the first configuration
    /// lists as flexible; `None` writes a configuration without it.
    flexible_listed: Option<Vec<usize>>,
}

/// The origin datums of a synthetic assembly.
#[derive(Clone, Copy, PartialEq)]
enum Datums {
    /// A plane through the origin.
    Origin,
    /// A plane through (1, 0, 0) cm.
    Off,
    /// No list.
    Absent,
}

impl Synth {
    fn new(inclusions: Vec<Inc>) -> Self {
        Self {
            inclusions,
            configurations: vec![Config {
                name: "Config<1>".to_owned(),
                position: None,
            }],
            active: Some(0),
            entities: Vec::new(),
            suppressed: Vec::new(),
            broken: false,
            units: Some("cm".to_owned()),
            datums: Datums::Origin,
            mates: Vec::new(),
            flexible_listed: None,
        }
    }

    fn text(&self) -> String {
        let mut out = String::from(
            "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('ALIBRE_SCHEMA'));\nENDSEC;\nDATA;\n",
        );
        let mut next = 10_u32;
        let mut id = || {
            next += 1;
            next
        };
        let product = id();
        writeln!(out, "#{product}=PRODUCT('p','synthetic','','',());").unwrap();
        let mut inclusion_ids = Vec::new();
        let mut references = std::collections::BTreeMap::new();
        let mut config_ids = Vec::new();
        let mut own_members: Vec<Option<u32>> = Vec::new();
        let mut nested_members: Vec<Option<u32>> = Vec::new();
        for _ in &self.configurations {
            config_ids.push(id());
        }
        // Inclusion ids are reserved first so a configuration can list them.
        let reserved: Vec<u32> = self.inclusions.iter().map(|_| id()).collect();
        for (at, config) in self.configurations.iter().enumerate() {
            let suppressed = if at == 0 {
                self.suppressed
                    .iter()
                    .map(|index| format!("#{}", reserved[*index]))
                    .collect::<Vec<_>>()
                    .join(",")
            } else {
                String::new()
            };
            // Attributes 11 to 26 are null, then the flexible list.
            let tail = match &self.flexible_listed {
                Some(listed) => {
                    let listed = if at == 0 {
                        listed
                            .iter()
                            .map(|index| format!("#{}", reserved[*index]))
                            .collect::<Vec<_>>()
                            .join(",")
                    } else {
                        String::new()
                    };
                    format!("{},({listed})", ",$".repeat(16))
                }
                None => String::new(),
            };
            writeln!(
                out,
                "#{}=DESIGNASSEMBLYCONFIGURATION('{}',{},0,2,3326,1,-1,-1,({suppressed}),(),(){tail});",
                config_ids[at],
                config.name,
                config.position.unwrap_or(u32::try_from(at).unwrap())
            )
            .unwrap();
        }
        for (at, inc) in self.inclusions.iter().enumerate() {
            let reference = *references
                .entry((inc.path.clone(), inc.guid.clone()))
                .or_insert_with(|| {
                    let reference = id();
                    writeln!(
                        out,
                        "#{reference}=REPOSITORYVERSIONREFERENCE(1,'C','{}','{}','','',1,1,$);",
                        inc.path, inc.guid
                    )
                    .unwrap();
                    reference
                });
            let mut members = Vec::new();
            own_members.push(None);
            nested_members.push(None);
            for (hidden, nested) in [(inc.own, false), (inc.nested, true)] {
                if let Some(hidden) = hidden {
                    let member = id();
                    let members_of = if nested {
                        &mut nested_members
                    } else {
                        &mut own_members
                    };
                    members_of[at] = Some(member);
                    let flag = if hidden { "T" } else { "F" };
                    let link = if nested {
                        format!("'{}'", inc.link)
                    } else {
                        "$".to_owned()
                    };
                    writeln!(
                        out,
                        "#{member}=DESIGNMEMBER($,$,0,.{flag}.,0,'0000000{at}-0000-4000-8000-00000000000{}',{link},$,0);",
                        u8::from(nested)
                    )
                    .unwrap();
                    members.push(format!("#{member}"));
                }
            }
            let operator = if inc.no_operator {
                "$".to_owned()
            } else {
                let mut vector = |value: [f64; 3], entity: &str| {
                    let vector = id();
                    writeln!(
                        out,
                        "#{vector}={entity}($,({:?},{:?},{:?}));",
                        value[0], value[1], value[2]
                    )
                    .unwrap();
                    vector
                };
                let x = vector(inc.axes[0], "DIRECTION");
                let y = vector(inc.axes[1], "DIRECTION");
                let z = vector(inc.axes[2], "DIRECTION");
                let origin = vector(inc.origin, "CARTESIAN_POINT");
                let operator = id();
                writeln!(
                    out,
                    "#{operator}=CARTESIAN_TRANSFORMATION_OPERATOR_3D($,$,$,#{x},#{y},#{origin},{:?},#{z});",
                    inc.scale
                )
                .unwrap();
                format!("#{operator}")
            };
            let profile = id();
            match inc.profile {
                Profile::Empty => writeln!(out, "#{profile}=PROFILE(());").unwrap(),
                Profile::Filled => {
                    let pair = id();
                    writeln!(out, "#{pair}=STRINGVALUEPAIR('name','x');").unwrap();
                    writeln!(out, "#{profile}=PROFILE((#{pair}));").unwrap();
                }
                Profile::Product => {
                    writeln!(out, "#{profile}=PRODUCT('q','x','','',());").unwrap();
                }
            }
            let guid = if inc.occurrence_guid {
                format!("'0000000{at}-0000-4000-8000-0000000000FF'")
            } else {
                "$".to_owned()
            };
            let tail = ",$".repeat(inc.extra);
            let anchored = if inc.anchored { "T" } else { "F" };
            let flexible = if inc.flexible { "T" } else { "F" };
            writeln!(
                out,
                "#{}=DESIGNINCLUSION((),({}),'{}',#{reference},$,{operator},$,.{anchored}.,$,{guid},.{flexible}.,#{profile},0,$,'{}'{tail});",
                reserved[at],
                members.join(","),
                inc.path,
                inc.configuration
            )
            .unwrap();
            inclusion_ids.push(reserved[at]);
        }
        let mut mating_ids = Vec::new();
        for mate in &self.mates {
            let mut proxies = Vec::new();
            for ((at, signature), below) in [&mate.first, &mate.second].into_iter().zip(mate.below)
            {
                let signature_id = id();
                writeln!(out, "#{signature_id}=TOPOLOGYSIGNATURE('{signature}');").unwrap();
                let proxy = id();
                let listed = if below { &nested_members } else { &own_members };
                let member = listed[*at].expect("an inclusion with the member");
                writeln!(
                    out,
                    "#{proxy}=OPERATIONTARGETPROXY(#{member},#{signature_id},0,0,3,0);"
                )
                .unwrap();
                proxies.push(proxy);
            }
            let (a, b) = (proxies[0], proxies[1]);
            let operation = id();
            let aligned = if mate.first_logical { ".T." } else { ".F." };
            match mate.entity {
                "COINCIDENTMATEOPERATION" => writeln!(
                    out,
                    "#{operation}=COINCIDENTMATEOPERATION((),#{a},(#{b}),{aligned},.T.,{},.F.,1,.F.);",
                    odd(mate.odd_logical, false)
                )
                .unwrap(),
                "CONCENTRICMATEOPERATION" => writeln!(
                    out,
                    "#{operation}=CONCENTRICMATEOPERATION((),#{a},(#{b}),{aligned},.T.,{},.F.,4,.T.);",
                    odd(mate.odd_logical, true)
                )
                .unwrap(),
                "DISTANCEMATEOPERATION" => {
                    let parameter = id();
                    let second = id();
                    writeln!(
                        out,
                        "#{parameter}=DOUBLEPARAMETER('Mate','',$,'',0,0,'',$,.F.,.F.,.F.,{:?},0);\n\
                         #{second}=DOUBLEPARAMETER('D2','',$,'',0,0,'',$,.F.,.F.,.F.,0.,0);\n\
                         #{operation}=DISTANCEMATEOPERATION((),#{a},(#{b}),{aligned},.T.,{},.F.,2,.F.,#{parameter},.F.,2,#{second});",
                        mate.value,
                        odd(mate.odd_logical, false)
                    )
                    .unwrap();
                }
                "ANGLEMATEOPERATION" => {
                    let parameter = id();
                    let angle = id();
                    let direction = id();
                    let vector = id();
                    writeln!(
                        out,
                        "#{angle}=ANGLEUV({:?});\n\
                         #{parameter}=ANGLEPARAMETER('Angle','',$,'',0,1,'',$,.F.,.F.,.F.,#{angle},0);\n\
                         #{direction}=DIRECTION($,(1.,0.,0.));\n\
                         #{vector}=VECTOR($,#{direction},1.);\n\
                         #{operation}=ANGLEMATEOPERATION((),#{a},(#{b}),{aligned},.T.,{},.F.,8,.F.,#{parameter},#{vector},2,$);",
                        mate.value,
                        odd(mate.odd_logical, false)
                    )
                    .unwrap();
                }
                other => panic!("no synthetic operation {other}"),
            }
            let mating = id();
            writeln!(out, "#{mating}=DESIGNMATING('{}',#{operation});", mate.name).unwrap();
            mating_ids.push(mating);
        }
        for line in &self.entities {
            writeln!(out, "{line}").unwrap();
        }
        if self.broken {
            out.push_str("#8001=DESIGNINCLUSION(());\n#8002=PRODUCT('q','x','','',());\n");
            inclusion_ids.push(8001);
            config_ids.push(8002);
            mating_ids.push(8002);
        }
        let list = |ids: &[u32]| {
            ids.iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(",")
        };
        let active = self
            .active
            .map_or("$".to_owned(), |at| format!("#{}", config_ids[at]));
        let datums = match self.datums {
            Datums::Absent => "$".to_owned(),
            kind => {
                let x = if kind == Datums::Off { "1." } else { "0." };
                let point = id();
                let direction = id();
                let axis = id();
                let plane = id();
                writeln!(
                    out,
                    "#{point}=CARTESIAN_POINT($,({x},0.,0.));\n#{direction}=DIRECTION($,(0.,0.,1.));\n\
                     #{axis}=AXIS2_PLACEMENT_3D($,#{point},#{direction},#{direction});\n#{plane}=PLANE($,#{axis});"
                )
                .unwrap();
                format!("(#{plane})")
            }
        };
        if let Some(units) = &self.units {
            let pair = id();
            let profile = id();
            writeln!(
                out,
                "#{pair}=STRINGVALUEPAIR('Default Units','{units}');\n#{profile}=PROFILE((#{pair}));\n\
                 #{}=DESIGNWORKSPACE(#{profile},1,$,#9000,$);",
                id()
            )
            .unwrap();
        }
        let nulls = vec!["$"; 16].join(",");
        writeln!(
            out,
            "#9000=DESIGNASSEMBLY($,{datums},{nulls},#{product},$,({}),({}),(),(),$,({}),{active});",
            list(&inclusion_ids),
            list(&mating_ids),
            list(&config_ids)
        )
        .unwrap();
        out.push_str("ENDSEC;\nEND-ISO-10303-21;\r\n");
        out
    }

    /// The compound file of `ASM_TWO` with this text as its `STEP_DATA`.
    fn file(&self) -> Vec<u8> {
        replace_step(ASM_TWO, &self.text())
    }
}

/// The compound file `base` with `text` as its `STEP_DATA` stream.
fn replace_step(base: &[u8], text: &str) -> Vec<u8> {
    let start = find(base, b"ISO-10303-21;").expect("a STEP_DATA stream");
    let end_mark = b"END-ISO-10303-21;";
    let end = find(base, end_mark).expect("the end of the stream") + end_mark.len() + 2;
    assert!(
        text.len() <= end - start,
        "the text is {} octets",
        text.len()
    );
    let mut bytes = base.to_vec();
    bytes[start..end].fill(b' ');
    bytes[start..start + text.len()].copy_from_slice(text.as_bytes());
    bytes
}

fn find(bytes: &[u8], needle: &[u8]) -> Option<usize> {
    bytes
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The files `asm_box.AD_PRT` and `asm_cylinder.AD_PRT`, and any more.
#[derive(Debug)]
struct Beside {
    files: Vec<(String, Vec<u8>)>,
    /// A file that is there and that the source does not read.
    refused: Option<&'static str>,
    asked: std::cell::RefCell<Vec<String>>,
}

impl Beside {
    fn parts() -> Self {
        Self::with(vec![
            ("asm_box.AD_PRT".to_owned(), ASM_BOX.to_vec()),
            ("asm_cylinder.AD_PRT".to_owned(), ASM_CYLINDER.to_vec()),
        ])
    }

    fn with(files: Vec<(String, Vec<u8>)>) -> Self {
        Self {
            files,
            refused: None,
            asked: std::cell::RefCell::default(),
        }
    }
}

impl Companions for Beside {
    fn open(
        &self,
        _anchor: Option<&str>,
        path: &str,
        _max: u64,
    ) -> Result<Companion, CompanionError> {
        self.asked.borrow_mut().push(path.to_owned());
        if self.refused == Some(path) {
            return Err(CompanionError::Unread("exceeds the budget".to_owned()));
        }
        self.files
            .iter()
            .find(|(name, _)| name == path)
            .map(|(name, bytes)| Companion {
                id: name.clone(),
                bytes: bytes.clone(),
            })
            .ok_or(CompanionError::NotFound)
    }
}

fn losses_of(result: &cadmpeg_ir::codec::DecodeResult, code: AlibreLossCode) -> Vec<String> {
    cadmpeg_test_support::losses::charged_kind(&result.report().losses, &code.kind())
        .into_iter()
        .map(str::to_owned)
        .collect()
}

fn decode_synth(synth: &Synth, files: &Beside) -> cadmpeg_ir::codec::DecodeResult {
    decode_with(&synth.file(), files)
}

#[test]
fn a_synthetic_assembly_decodes_like_the_specimens() {
    let mut synth = Synth::new(vec![Inc::new("D:/w/asm_box", BOX_GUID)]);
    synth.inclusions[0].origin = [1.0, 2.0, 3.0];
    let result = decode_synth(&synth, &Beside::parts());
    let occurrence = named(result.ir(), "asm_box<1>");
    let rows = occurrence.transform.unwrap().affine_rows();
    assert_eq!([rows[0][3], rows[1][3], rows[2][3]], [10.0, 20.0, 30.0]);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    // One configuration of the default name loses nothing.
    for code in [
        AlibreLossCode::AssemblyConfigurationUnmapped,
        AlibreLossCode::AssemblyRecordUnreadable,
        AlibreLossCode::AssemblyPlacementUnreadable,
        AlibreLossCode::AssemblyInclusionUnmapped,
        AlibreLossCode::AssemblyUnitUnverified,
        AlibreLossCode::AssemblyDatumsUnread,
    ] {
        assert_eq!(count_loss(&result, code), 0, "{code:?}");
    }
}

#[test]
fn placements_that_do_not_read_are_reported_in_one_loss() {
    let r = std::f64::consts::FRAC_1_SQRT_2;
    let mut sheared = Inc::new("a/asm_box", BOX_GUID);
    sheared.axes = [[1.0, 0.0, 0.0], [r, r, 0.0], [0.0, 0.0, 1.0]];
    let mut mirrored = Inc::new("a/asm_box", BOX_GUID);
    mirrored.axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]];
    let mut scaled = Inc::new("a/asm_box", BOX_GUID);
    scaled.scale = 2.0;
    let mut bare = Inc::new("a/asm_box", BOX_GUID);
    bare.no_operator = true;
    let mut skewed_third = Inc::new("a/asm_box", BOX_GUID);
    skewed_third.axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, r, r]];
    let mut turned = Inc::new("a/asm_box", BOX_GUID);
    turned.axes = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let synth = Synth::new(vec![sheared, mirrored, scaled, bare, skewed_third, turned]);
    let result = decode_synth(&synth, &Beside::parts());
    let losses = losses_of(&result, AlibreLossCode::AssemblyPlacementUnreadable);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].starts_with("3 inclusion(s)"), "{}", losses[0]);
    for reason in ["not orthogonal", "no CARTESIAN"] {
        assert!(losses[0].contains(reason), "{reason}: {}", losses[0]);
    }
    let occurrences = &result.ir().model.occurrences;
    assert_eq!(occurrences.len(), 6);
    assert_eq!(
        occurrences
            .iter()
            .map(|occurrence| occurrence.transform.is_some())
            .collect::<Vec<_>>(),
        [false, true, true, false, false, true]
    );
}

#[test]
fn trailing_attributes_and_unusual_values_are_reported_not_refused() {
    let mut extra = Inc::new("a/asm_box", BOX_GUID);
    extra.extra = 2;
    let synth = Synth::new(vec![extra, Inc::new("a/asm_box", BOX_GUID)]);
    let result = decode_synth(&synth, &Beside::parts());
    let losses = losses_of(&result, AlibreLossCode::AssemblyInclusionUnmapped);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].starts_with("1 inclusion(s)"), "{}", losses[0]);
    assert!(losses[0].contains("[15, 16]"), "{}", losses[0]);
    assert_eq!(result.ir().model.occurrences.len(), 2);
}

#[test]
fn a_record_that_does_not_read_is_reported_and_the_rest_decodes() {
    let mut synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
    synth.broken = true;
    let result = decode_synth(&synth, &Beside::parts());
    let losses = losses_of(&result, AlibreLossCode::AssemblyRecordUnreadable);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].starts_with("3 assembly record(s)"),
        "{}",
        losses[0]
    );
    assert!(losses[0].contains("is not a DESIGNMATING"), "{}", losses[0]);
    assert_eq!(result.ir().model.occurrences.len(), 1);
    // The active configuration is the first, which still reads.
    assert_eq!(named(result.ir(), "asm_box<1>").suppressed, Some(false));
}

#[test]
fn a_statement_that_does_not_read_leaves_the_occurrences_of_the_assembly() {
    let mut synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
    synth.entities.push("#8000=FROBNICATE(1,,2);".to_owned());
    synth.entities.push("#8001=FROBNICATE(&);".to_owned());
    let result = decode_synth(&synth, &Beside::parts());
    assert_eq!(result.ir().model.occurrences.len(), 1);
    assert!(named(result.ir(), "asm_box<1>").transform.is_some());
    let losses = losses_of(&result, AlibreLossCode::AssemblyRecordUnreadable);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].starts_with("2 statement(s)"), "{}", losses[0]);
    assert!(losses[0].contains("#8000 ("), "{}", losses[0]);
}

#[test]
fn an_inclusion_without_a_member_states_no_visibility() {
    let mut memberless = Inc::new("a/asm_box", BOX_GUID);
    memberless.own = None;
    let mut hidden = Inc::new("a/asm_box", BOX_GUID);
    hidden.own = Some(true);
    let synth = Synth::new(vec![memberless, hidden, Inc::new("a/asm_box", BOX_GUID)]);
    let result = decode_synth(&synth, &Beside::parts());
    assert_eq!(named(result.ir(), "asm_box<1>").visible, None);
    assert_eq!(named(result.ir(), "asm_box<2>").visible, Some(false));
    assert_eq!(named(result.ir(), "asm_box<3>").visible, Some(true));
}

#[test]
fn a_hidden_nested_member_is_reported_once_for_all_inclusions() {
    let mut first = Inc::new("a/asm_box", BOX_GUID);
    first.nested = Some(true);
    let mut second = Inc::new("a/asm_box", BOX_GUID);
    second.nested = Some(true);
    let synth = Synth::new(vec![first, second, Inc::new("a/asm_box", BOX_GUID)]);
    let result = decode_synth(&synth, &Beside::parts());
    let losses = losses_of(&result, AlibreLossCode::AssemblyNestedStateUnread);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].starts_with("2 inclusion(s) hide 2 component(s)"));
}

#[test]
fn a_flexible_flag_is_stated_on_the_occurrence_and_checked_against_the_list() {
    let mut flexible = Inc::new("a/asm_box", BOX_GUID);
    flexible.flexible = true;
    let mut synth = Synth::new(vec![flexible, Inc::new("a/asm_box", BOX_GUID)]);
    synth.flexible_listed = Some(vec![0]);
    let result = decode_synth(&synth, &Beside::parts());
    assert_valid(&result, "synthetic flexible");
    let scope = super::assembly::root_scope(result.ir());
    let state = |name: &str| scope.occurrences[&named(result.ir(), name).id].flexible;
    assert_eq!(state("asm_box<1>"), Some(true));
    assert_eq!(state("asm_box<2>"), None);
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyRecordUnreadable),
        0
    );
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyInclusionUnmapped),
        0
    );

    // A list that names another inclusion than the flags is reported, and the
    // flag decides.
    synth.flexible_listed = Some(vec![1]);
    let result = decode_synth(&synth, &Beside::parts());
    let losses = losses_of(&result, AlibreLossCode::AssemblyRecordUnreadable);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].contains("attribute 27"), "{}", losses[0]);
    let scope = super::assembly::root_scope(result.ir());
    assert_eq!(
        scope.occurrences[&named(result.ir(), "asm_box<1>").id].flexible,
        Some(true)
    );
}

#[test]
fn an_entity_of_an_unknown_name_is_reported_as_unread() {
    let mut synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
    synth.entities.push("#8000=FROBNICATE(1);".to_owned());
    synth.entities.push("#8001=FROBNICATE(2);".to_owned());
    let result = decode_synth(&synth, &Beside::parts());
    let losses = losses_of(&result, AlibreLossCode::AssemblyEntitiesUnread);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].contains("FROBNICATE x2"), "{}", losses[0]);
}

#[test]
fn the_configuration_loss_names_only_what_is_lost() {
    // A component configuration other than the default.
    let mut other = Inc::new("a/asm_box", BOX_GUID);
    other.configuration = "Config<2>".to_owned();
    let synth = Synth::new(vec![other]);
    let result = decode_synth(&synth, &Beside::parts());
    let losses = losses_of(&result, AlibreLossCode::AssemblyConfigurationUnmapped);
    assert_eq!(losses.len(), 1);
    assert!(
        losses[0].starts_with("1 occurrence(s) name"),
        "{}",
        losses[0]
    );

    // Configurations are read when one of them is active, and counted when
    // none is.
    let mut synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
    synth.configurations.push(Config {
        name: "Config<2>".to_owned(),
        position: None,
    });
    synth.active = Some(1);
    let result = decode_synth(&synth, &Beside::parts());
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyConfigurationUnmapped),
        0
    );
    synth.active = None;
    let result = decode_synth(&synth, &Beside::parts());
    let losses = losses_of(&result, AlibreLossCode::AssemblyConfigurationUnmapped);
    assert_eq!(losses.len(), 1);
    assert!(
        losses[0].contains("2 assembly configuration(s) are not read"),
        "{}",
        losses[0]
    );
}

/// The configuration that the one occurrence of a decode states.
fn used_configuration(
    result: &cadmpeg_ir::codec::DecodeResult,
) -> Option<cadmpeg_ir::design::refs::ConfigurationRef> {
    let root = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .expect("a root definition");
    let [occurrence] = root.occurrences.as_slice() else {
        panic!("one occurrence, found {:?}", root.occurrences);
    };
    result
        .ir()
        .design
        .scopes
        .iter()
        .find(|scope| scope.definition == root.id)
        .and_then(|scope| scope.occurrences[occurrence].configuration.clone())
}

#[test]
fn an_occurrence_states_a_configuration_of_its_subassembly_that_is_not_active() {
    use cadmpeg_ir::design::refs::ConfigurationRef;
    // `M05a` holds the configurations `Config<1>`, the active one, and `Alt`.
    let mut files = Beside::with(vec![("P01a.AD_PRT".to_owned(), P01A.to_vec())]);
    files.files.push(("M05a.AD_ASM".to_owned(), M05A.to_vec()));
    let place = |name: &str| {
        let mut sub = Inc::new("a/M05a", &super::mate_operands::document(M05A));
        name.clone_into(&mut sub.configuration);
        let result = decode_synth(&Synth::new(vec![sub]), &files);
        assert_valid(&result, name);
        result
    };
    let result = place("Alt");
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyConfigurationUnmapped),
        0
    );
    let Some(ConfigurationRef::Local(id)) = used_configuration(&result) else {
        panic!("a configuration of the document");
    };
    let ir = result.ir();
    let configuration = ir
        .design
        .configurations
        .iter()
        .find(|configuration| configuration.id == id)
        .expect("the configuration of the occurrence");
    assert_eq!(
        configuration.name.as_ref().map(NonBlankString::as_str),
        Some("Alt")
    );
    assert_eq!(configuration.scope, named(ir, "M05a<1>").prototype);

    let result = place("Config<1>");
    assert_eq!(used_configuration(&result), None);
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyConfigurationUnmapped),
        0
    );
    let losses = losses_of(
        &place("Config<7>"),
        AlibreLossCode::AssemblyConfigurationUnmapped,
    );
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].contains("\"Config<7>\", which M05a does not hold"),
        "{}",
        losses[0]
    );
}

#[test]
fn the_default_configuration_of_a_part_is_reported_where_another_one_is_active() {
    // The box calls its one configuration by another name.
    let turned = swap(ASM_BOX, "'Config<1>'", "'Config<9>'");
    let files = Beside::with(vec![("asm_box.AD_PRT".to_owned(), turned)]);
    let synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
    let result = decode_synth(&synth, &files);
    assert_eq!(used_configuration(&result), None);
    let losses = losses_of(&result, AlibreLossCode::AssemblyConfigurationUnmapped);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].contains("its active configuration is \"Config<9>\""),
        "{}",
        losses[0]
    );
}

#[test]
fn an_external_component_keeps_the_configuration_that_its_inclusion_names() {
    use cadmpeg_ir::design::refs::ConfigurationRef;
    let mut other = Inc::new("a/asm_box", BOX_GUID);
    other.configuration = "Alt".to_owned();
    let result = decode_synth(&Synth::new(vec![other]), &Beside::with(Vec::new()));
    assert_valid(&result, "an external component");
    assert_eq!(
        used_configuration(&result),
        Some(ConfigurationRef::Named(NonBlankString::new("Alt").unwrap()))
    );
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyConfigurationUnmapped),
        0
    );
}

#[test]
fn a_configuration_that_hides_a_record_that_is_no_member_is_reported() {
    // The list names the inclusion #103 in the place of its member #100.
    let patched = swap(super::assembly::TOP_NESTED_HIDDEN, "(#100)", "(#103)");
    let result = decode_with(&patched, &super::assembly::Files::corpus());
    let losses = losses_of(&result, AlibreLossCode::AssemblyConfigurationUnmapped);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].contains("#97 [9]"), "{}", losses[0]);
}

#[test]
fn a_configuration_takes_its_position_from_attribute_1_not_its_place_in_the_list() {
    let mut synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
    synth.configurations[0].position = Some(1);
    synth.configurations.push(Config {
        name: "Config<2>".to_owned(),
        position: Some(0),
    });
    synth.active = Some(1);
    let result = decode_synth(&synth, &Beside::parts());
    assert_valid(&result, "positions out of list order");
    let positions: Vec<_> = result
        .ir()
        .design
        .configurations
        .iter()
        .map(|configuration| configuration.position)
        .collect();
    assert_eq!(positions, [Some(1), Some(0)]);
}

#[test]
fn a_configuration_states_the_occurrences_that_differ_from_the_active_one() {
    // The first configuration suppresses the second inclusion; the second
    // configuration is active and suppresses nothing.
    let mut synth = Synth::new(vec![
        Inc::new("a/asm_box", BOX_GUID),
        Inc::new("a/asm_box", BOX_GUID),
    ]);
    synth.suppressed = vec![1];
    synth.configurations.push(Config {
        name: "Config<2>".to_owned(),
        position: None,
    });
    synth.active = Some(1);
    let result = decode_synth(&synth, &Beside::parts());
    assert_valid(&result, "two configurations");
    let ir = result.ir();
    assert_eq!(named(ir, "asm_box<2>").suppressed, Some(false));
    let scope = super::assembly::root_scope(ir);
    assert!(ir
        .model
        .product_definitions
        .iter()
        .any(|definition| definition.is_root() && definition.id == scope.definition));
    let configurations = &ir.design.configurations;
    assert_eq!(configurations.len(), 2);
    assert_eq!(
        configurations[0]
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("Config<1>")
    );
    assert_eq!(
        configurations[1]
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("Config<2>")
    );
    assert_eq!(configurations[0].position, Some(0));
    assert_eq!(
        scope.active_configuration.as_ref(),
        Some(&configurations[1].id)
    );
    assert!(configurations[1].overrides.occurrences.is_empty());
    let overrides = &configurations[0].overrides.occurrences;
    assert_eq!(overrides.len(), 1, "{overrides:?}");
    let state = overrides
        .get(&named(ir, "asm_box<2>").id)
        .expect("an override of the second occurrence");
    assert_eq!(state.suppressed, Some(true));
    assert_eq!(state.visible, None);
}

#[test]
fn a_missing_active_configuration_is_reported() {
    let mut synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
    synth.active = None;
    let result = decode_synth(&synth, &Beside::parts());
    let losses = losses_of(&result, AlibreLossCode::AssemblyRecordUnreadable);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].contains("active configuration"), "{}", losses[0]);
    assert_eq!(named(result.ir(), "asm_box<1>").suppressed, None);
}

#[test]
fn a_hostile_component_path_is_not_looked_up() {
    let hostile = [
        "x/%2e%2e%2fsecret%2fpart",
        "%2fhome%2fu%2fother",
        "a/..",
        "a/.",
        "",
        "C:evil",
        "a/b\\X\\00c",
        "a/b\\X\\0Ac",
        "a/ab%",
    ];
    let synth = Synth::new(
        hostile
            .iter()
            .map(|path| Inc::new(path, BOX_GUID))
            .collect(),
    );
    let files = Beside::parts();
    let result = decode_synth(&synth, &files);
    assert!(files.asked.borrow().is_empty(), "{:?}", files.asked);
    assert_eq!(result.ir().model.occurrences.len(), hostile.len());
    // One loss for each distinct name.
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyMemberUnavailable),
        hostile.len()
    );
    assert!(result.ir().geometry.bodies.is_empty());
}

#[test]
fn a_file_of_another_document_is_not_merged_under_the_name() {
    let other = swap(ASM_BOX, BOX_GUID, "00000000-AAAA-BBBB-CCCC-000000000000");
    // The same file name, two documents: the file beside the assembly is the
    // second document.
    let synth = Synth::new(vec![
        Inc::new("a/asm_box", BOX_GUID),
        Inc::new("b/asm_box", "00000000-AAAA-BBBB-CCCC-000000000000"),
    ]);
    let files = Beside::with(vec![("asm_box.AD_PRT".to_owned(), other)]);
    let result = decode_synth(&synth, &files);
    let ir = result.ir();
    assert_eq!(ir.model.occurrences.len(), 2);
    let first = named(ir, "asm_box<1>");
    let second = named(ir, "asm_box<2>");
    assert_ne!(first.prototype, second.prototype);
    assert_eq!(
        losses_of(&result, AlibreLossCode::AssemblyMemberDocumentMismatch).len(),
        1
    );
    assert_eq!(ir.geometry.bodies.len(), 1);
    // The file matches the second inclusion only.
    assert!(matches!(
        super::assembly::definition(ir, second).storage,
        cadmpeg_ir::products::Storage::File { .. }
    ));
    assert!(matches!(
        super::assembly::definition(ir, first).storage,
        cadmpeg_ir::products::Storage::External(_)
    ));
}

#[test]
fn a_component_that_names_no_document_is_taken_as_found() {
    let synth = Synth::new(vec![Inc::new("a/asm_box", "")]);
    let result = decode_synth(&synth, &Beside::parts());
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyMemberDocumentMismatch),
        0
    );
    assert_eq!(result.ir().geometry.bodies.len(), 1);
}

#[test]
fn the_unavailable_reason_names_the_attempts() {
    let synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
    let files = Beside::with(Vec::new());
    let result = decode_synth(&synth, &files);
    let losses = losses_of(&result, AlibreLossCode::AssemblyMemberUnavailable);
    assert_eq!(losses.len(), 1);
    assert!(
        losses[0].contains("not found") && losses[0].contains("AD_PRT, AD_ASM, ad_prt, ad_asm"),
        "{}",
        losses[0]
    );
    // The missing document, by which a renamed file can be found.
    assert!(losses[0].contains(BOX_GUID), "{}", losses[0]);
    assert_eq!(files.asked.borrow().len(), 6);
}

#[test]
fn a_file_that_is_not_read_is_reported_before_the_missing_ones() {
    let synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
    let files = Beside {
        refused: Some("asm_box.AD_ASM"),
        ..Beside::with(Vec::new())
    };
    let result = decode_synth(&synth, &files);
    let losses = losses_of(&result, AlibreLossCode::AssemblyMemberUnavailable);
    assert_eq!(losses.len(), 1);
    assert!(
        losses[0].contains("asm_box.AD_ASM: exceeds the budget"),
        "{}",
        losses[0]
    );
}

#[test]
fn a_file_of_the_name_that_is_another_document_does_not_hide_the_one_after_it() {
    let synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
    let files = Beside::with(vec![
        ("asm_box.AD_PRT".to_owned(), ASM_CYLINDER.to_vec()),
        ("asm_box.AD_ASM".to_owned(), SUB3.to_vec()),
        ("asm_box.ad_prt".to_owned(), ASM_BOX.to_vec()),
    ]);
    let result = decode_synth(&synth, &files);
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyMemberDocumentMismatch),
        0
    );
    assert!(matches!(
        super::assembly::definition(result.ir(), named(result.ir(), "asm_box<1>")).storage,
        cadmpeg_ir::products::Storage::File { .. }
    ));
    // Without it, the report names the first file that is another document.
    let files = Beside::with(vec![("asm_box.AD_PRT".to_owned(), ASM_CYLINDER.to_vec())]);
    let losses = losses_of(
        &decode_synth(&synth, &files),
        AlibreLossCode::AssemblyMemberDocumentMismatch,
    );
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].contains("asm_box.AD_PRT") && losses[0].contains(BOX_GUID),
        "{}",
        losses[0]
    );
}

#[test]
fn the_kind_that_a_reference_states_picks_the_first_file_to_open() {
    let mut files = with_sub3();
    files
        .files
        .push(("sub3.AD_PRT".to_owned(), ASM_BOX.to_vec()));
    let result = decode_with(super::assembly::TOP_FLEX, &files);
    assert_eq!(files.asked.borrow()[0], "sub3.AD_ASM");
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyMemberDocumentMismatch),
        0
    );
}

#[test]
fn a_file_of_other_integers_than_its_reference_is_placed_and_reported_once() {
    // The synthetic references state a part, and `sub3` is an assembly.
    let guid = super::mate_operands::document(SUB3);
    let synth = Synth::new(vec![Inc::new("a/sub3", &guid), Inc::new("a/sub3", &guid)]);
    let result = decode_synth(&synth, &with_sub3());
    let found = losses_of(&result, AlibreLossCode::AssemblyReferenceMismatch)
        .into_iter()
        .filter(|loss| loss.starts_with("component sub3"))
        .collect::<Vec<_>>();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].contains(
            "references the kind 1 and the last integer 1, and the file states another kind;"
        ),
        "{}",
        found[0]
    );
    let ir = result.ir();
    assert_eq!(
        named(ir, "sub3<1>").prototype,
        named(ir, "sub3<2>").prototype
    );
}

#[test]
fn a_constituents_stream_that_names_other_components_is_reported() {
    // The container is that of `asm_two`, which places a box and a cylinder.
    let synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
    let losses = losses_of(
        &decode_synth(&synth, &Beside::parts()),
        AlibreLossCode::AssemblyReferenceMismatch,
    );
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].contains("it holds 2 record(s) that no inclusion references")
            && losses[0].contains("it lacks 1 reference(s) of the inclusions: asm_box"),
        "{}",
        losses[0]
    );
}

#[test]
fn an_assembly_that_includes_its_own_file_is_cut_at_once() {
    // The companion named asm_box is the assembly that requests it.
    let synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
    let bytes = synth.file();
    let files = Beside::with(vec![("asm_box.AD_PRT".to_owned(), bytes.clone())]);
    let result = decode_with(&bytes, &files);
    assert_eq!(count_loss(&result, AlibreLossCode::AssemblyMemberCycle), 1);
}

#[test]
fn an_assembly_beside_a_part_of_its_own_name_is_no_cycle() {
    let bytes = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]).file();
    // The reference states a part, and the part opens after the assembly.
    let files = Beside::with(vec![
        ("asm_box.AD_PRT".to_owned(), bytes.clone()),
        ("asm_box.ad_prt".to_owned(), ASM_BOX.to_vec()),
    ]);
    let result = decode_with(&bytes, &files);
    assert_eq!(count_loss(&result, AlibreLossCode::AssemblyMemberCycle), 0);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    // Without the part, the loss names the file that opened and the document
    // that is missing.
    let files = Beside::with(vec![("asm_box.AD_ASM".to_owned(), bytes.clone())]);
    let result = decode_with(&bytes, &files);
    let losses = losses_of(&result, AlibreLossCode::AssemblyMemberCycle);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].contains("asm_box.AD_ASM") && losses[0].contains(BOX_GUID),
        "{}",
        losses[0]
    );
}

#[test]
fn the_occurrence_carries_the_guid_of_its_inclusion() {
    let result = decode_with(
        super::assembly::ASM_ROTATED,
        &super::assembly::Files::corpus(),
    );
    let guids: Vec<_> = ["asm_box<1>", "asm_cylinder<1>", "asm_box<2>"]
        .iter()
        .map(|name| {
            named(result.ir(), name)
                .native_ref
                .as_ref()
                .map(|id| id.as_str().to_owned())
        })
        .collect();
    assert_eq!(
        guids,
        [
            "alibre:model:inclusion#514FEC3B-846C-4702-8A8F-97DCB148F7F5",
            "alibre:model:inclusion#A48A34E6-31E9-4AFF-B440-CB6BDE112EC1",
            "alibre:model:inclusion#476F3137-D5B6-4FD7-AFD0-84AE8F571972",
        ]
        .map(|guid| Some(guid.to_owned()))
    );
    // Nothing the specimen states at the attributes of an inclusion is lost.
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyInclusionUnmapped),
        0
    );
}

#[test]
fn a_member_guid_without_an_inclusion_guid_is_reported_once() {
    let mut synth = Synth::new(vec![
        Inc::new("a/asm_box", BOX_GUID),
        Inc::new("a/asm_box", BOX_GUID),
    ]);
    for inclusion in &mut synth.inclusions {
        inclusion.occurrence_guid = false;
    }
    let result = decode_synth(&synth, &Beside::parts());
    let losses = losses_of(&result, AlibreLossCode::AssemblyMemberGuidUnmapped);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].starts_with("2 inclusion(s) list 2 member(s)"),
        "{}",
        losses[0]
    );
}

#[test]
fn a_nested_member_counts_both_of_its_guids() {
    let mut nested = Inc::new("a/asm_box", BOX_GUID);
    nested.nested = Some(false);
    let mut synth = Synth::new(vec![nested, Inc::new("a/asm_box", BOX_GUID)]);
    for inclusion in &mut synth.inclusions {
        inclusion.occurrence_guid = false;
    }
    let result = decode_synth(&synth, &Beside::parts());
    let losses = losses_of(&result, AlibreLossCode::AssemblyMemberGuidUnmapped);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].starts_with("2 inclusion(s) list 3 member(s) that state 4 GUID(s)"),
        "{}",
        losses[0]
    );
    assert!(losses[0].contains("attribute 6"), "{}", losses[0]);
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyNestedStateUnread),
        0
    );
}

#[test]
fn a_profile_that_is_not_empty_and_an_entity_that_is_no_profile_are_reported() {
    let mut filled = Inc::new("a/asm_box", BOX_GUID);
    filled.profile = Profile::Filled;
    let mut product = Inc::new("a/asm_box", BOX_GUID);
    product.profile = Profile::Product;
    let mut unguided = Inc::new("a/asm_box", BOX_GUID);
    unguided.occurrence_guid = false;
    let synth = Synth::new(vec![
        Inc::new("a/asm_box", BOX_GUID),
        filled,
        product,
        unguided,
    ]);
    let result = decode_synth(&synth, &Beside::parts());
    let losses = losses_of(&result, AlibreLossCode::AssemblyInclusionUnmapped);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].starts_with("3 inclusion(s)"), "{}", losses[0]);
    assert!(
        named(result.ir(), "asm_box<1>").native_ref.is_some()
            && named(result.ir(), "asm_box<4>").native_ref.is_none()
    );
}

#[test]
fn units_other_than_the_centimetre_or_none_are_reported() {
    for units in [Some("mm".to_owned()), None] {
        let mut synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
        synth.units = units.clone();
        let result = decode_synth(&synth, &Beside::parts());
        let losses = losses_of(&result, AlibreLossCode::AssemblyUnitUnverified);
        assert_eq!(losses.len(), 1, "{units:?}: {losses:?}");
    }
}

#[test]
fn datums_off_the_origin_or_absent_are_reported() {
    for datums in [Datums::Off, Datums::Absent] {
        let mut synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
        synth.datums = datums;
        let result = decode_synth(&synth, &Beside::parts());
        let losses = losses_of(&result, AlibreLossCode::AssemblyDatumsUnread);
        assert_eq!(losses.len(), 1, "{losses:?}");
    }
}

#[test]
fn the_assembly_states_the_tolerances_of_its_components() {
    let synth = Synth::new(vec![
        Inc::new("a/asm_box", BOX_GUID),
        Inc::new("a/asm_box", BOX_GUID),
    ]);
    let result = decode_synth(&synth, &Beside::parts());
    // The SAB_DATA header of the part states `resabs` 1e-6 cm.
    assert!((result.ir().tolerances.linear.get() - 1.0e-5).abs() <= 1.0e-18);
    assert!(losses_of(&result, AlibreLossCode::AssemblyMemberToleranceUnmerged).is_empty());
}

/// The GUID of the datum of `asm_box` of this kind whose direction is `direction`.
fn box_datum(kind: crate::assembly::DatumKind, direction: [f64; 3]) -> String {
    datum_of(ASM_BOX, kind, direction)
}

/// The GUID of the datum of a part of this kind whose direction is `direction`.
fn datum_of(part: &[u8], kind: crate::assembly::DatumKind, direction: [f64; 3]) -> String {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(part, &arena, &policy).unwrap();
    let container = crate::container::AlibreContainer::open(&ctx, root).unwrap();
    let step = container
        .stream(&ctx, crate::container::STEP_STREAM)
        .unwrap();
    let part = crate::part21::parse(&ctx, step.window()).unwrap();
    let datums = crate::assembly::datums(&part);
    let found = datums
        .iter()
        .find(|(_, datum)| datum.kind == kind && datum.direction == direction)
        .map(|(guid, _)| guid.clone());
    ctx.finish_session().unwrap();
    found.unwrap_or_else(|| panic!("no {kind:?} datum of the part toward {direction:?}"))
}

#[test]
fn constraints_on_datums_state_joints_and_the_others_are_reported() {
    use crate::assembly::DatumKind;
    let axis = box_datum(DatumKind::Axis, [0.0, 0.0, 1.0]);
    let plane = box_datum(DatumKind::Plane, [0.0, 0.0, 1.0]);
    let mut second = Inc::new("a/asm_box", BOX_GUID);
    second.origin = [0.0, 0.0, 1.0];
    let mut synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID), second]);
    let distance = |value: f64, second: &str| {
        let mut mate = Mating::new("DISTANCEMATEOPERATION", (0, plane.as_str()), (1, second));
        mate.value = value;
        mate
    };
    let mut angle = Mating::new(
        "ANGLEMATEOPERATION",
        (0, plane.as_str()),
        (1, plane.as_str()),
    );
    angle.value = 0.5;
    synth.mates = vec![
        Mating::new(
            "CONCENTRICMATEOPERATION",
            (0, axis.as_str()),
            (1, axis.as_str()),
        ),
        distance(1.0, plane.as_str()),
        Mating::new(
            "COINCIDENTMATEOPERATION",
            (0, plane.as_str()),
            (1, "[{512,0,1,0,3,FF}]"),
        ),
        Mating::new(
            "COINCIDENTMATEOPERATION",
            (0, plane.as_str()),
            (1, "00000000-0000-4000-8000-000000000000"),
        ),
        Mating::new(
            "CONCENTRICMATEOPERATION",
            (0, axis.as_str()),
            (1, plane.as_str()),
        ),
        angle,
        distance(2.0, plane.as_str()),
        Mating::new(
            "COINCIDENTMATEOPERATION",
            (0, plane.as_str()),
            (1, "[{512,0,1,0,3,F[{513,0,0[#0][#2]}]}]"),
        ),
    ];
    let result = decode_synth(&synth, &Beside::parts());
    assert_valid(&result, "datum constraints");
    let joints = result
        .ir()
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) => Some(&**joint),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(joints.len(), 2, "{joints:?}");
    let [axes] = joints
        .iter()
        .filter(|joint| joint.kind == JointKind::Concentric)
        .collect::<Vec<_>>()[..]
    else {
        panic!("one concentric joint, found {joints:?}");
    };
    for connector in &axes.connectors {
        let JointConnector::Axis(construction) = connector else {
            panic!("an axis connector, found {connector:?}");
        };
        let Some(InputReference::Picks(selection)) = construction.inputs[0].reference.as_ref()
        else {
            panic!("a pick of the datum");
        };
        let Picks::Named(members) = &selection.picks else {
            panic!("named picks");
        };
        let native = members.as_slice()[0]
            .native
            .as_ref()
            .expect("a native name");
        assert_eq!(
            native.value,
            NativeNameValue::Text(NonBlankString::new(axis.as_str()).unwrap())
        );
    }
    let [planes] = joints
        .iter()
        .filter(|joint| matches!(joint.kind, JointKind::Coincident { .. }))
        .collect::<Vec<_>>()[..]
    else {
        panic!("one coincident joint, found {joints:?}");
    };
    assert_eq!(planes.alignment, Some(Alignment::Aligned));
    let JointKind::Coincident {
        offset: Some(Dimension::Parameter(offset)),
    } = &planes.kind
    else {
        panic!("a coincident joint with an offset, found {:?}", planes.kind);
    };
    assert!((length_of(&result, offset) - 10.0).abs() < 1e-9);
    let losses = losses_of(&result, AlibreLossCode::AssemblyConstraintUnresolved);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].starts_with("6 of 8 constraint(s) state no joint"),
        "{}",
        losses[0]
    );
    for reason in [
        "put the planes 10 mm apart, and a coincident mate holds them together",
        "names no datum of asm_box",
        "names a plane of asm_box, where the mate needs one of the kind axis",
        "put the plane normals 0 rad apart, and the mate states 0.5 rad",
        "is neither the GUID of a datum nor the face record of a face",
        "put the planes 10 mm apart, and the mate states 20 mm",
    ] {
        assert!(losses[0].contains(reason), "{reason}: {}", losses[0]);
    }
    assert!(losses[0].contains("(angle 0.5 rad)"), "{}", losses[0]);
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyConstraintFieldUnmapped),
        0
    );
}

/// The value of the length parameter `id`.
fn length_of(result: &cadmpeg_ir::codec::DecodeResult, id: &ParameterId) -> f64 {
    let parameter = result
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id == *id)
        .expect("the parameter of the constraint");
    let Some(ParameterValue::Number(value)) = &parameter.value else {
        panic!("a number, found {:?}", parameter.value);
    };
    value.get()
}

/// The second plane lies 10 mm below the first, against the normal of the
/// first: the offset of the joint is the negated parameter.
#[test]
fn a_distance_against_the_first_normal_negates_its_parameter() {
    use crate::assembly::DatumKind;
    let plane = box_datum(DatumKind::Plane, [0.0, 0.0, 1.0]);
    let mut second = Inc::new("a/asm_box", BOX_GUID);
    second.origin = [0.0, 0.0, -1.0];
    let mut synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID), second]);
    let mut mate = Mating::new(
        "DISTANCEMATEOPERATION",
        (0, plane.as_str()),
        (1, plane.as_str()),
    );
    mate.value = 1.0;
    synth.mates = vec![mate];
    let result = decode_synth(&synth, &Beside::parts());
    assert_valid(&result, "a distance against the normal");
    let offsets = result
        .ir()
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) => match &joint.kind {
                JointKind::Coincident {
                    offset: Some(Dimension::Negated(offset)),
                } => Some(offset),
                other => panic!("a negated offset, found {other:?}"),
            },
            _ => None,
        })
        .collect::<Vec<_>>();
    let [offset] = offsets.as_slice() else {
        panic!("one joint, found {offsets:?}");
    };
    assert!((length_of(&result, offset) - 10.0).abs() < 1e-9);
}

/// The freedom that `mates` leave to the second of two boxes at one place,
/// the first of which is anchored.
fn freedom_under(mates: Vec<Mating>, what: &str) -> usize {
    let mut fixed = Inc::new("a/asm_box", BOX_GUID);
    fixed.anchored = true;
    let mut synth = Synth::new(vec![fixed, Inc::new("a/asm_box", BOX_GUID)]);
    synth.mates = mates;
    let result = decode_synth(&synth, &Beside::parts());
    assert_valid(&result, what);
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyConstraintUnresolved),
        0,
        "{what}"
    );
    let freedom = super::freedom::remaining(result.ir());
    assert_eq!(freedom["asm_box<1>"], 0, "{what}");
    freedom["asm_box<2>"]
}

#[test]
fn a_part_under_several_mates_keeps_what_no_mate_holds() {
    use crate::assembly::DatumKind;
    let on = |entity: &'static str, kind: DatumKind, direction: [f64; 3]| {
        let datum = box_datum(kind, direction);
        Mating::new(entity, (0, datum.as_str()), (1, datum.as_str()))
    };
    let plane = |direction| on("COINCIDENTMATEOPERATION", DatumKind::Plane, direction);
    let axis = |direction| on("CONCENTRICMATEOPERATION", DatumKind::Axis, direction);
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    for (mates, freedom, what) in [
        (vec![plane(z)], 3, "one plane"),
        // The same mate stated twice holds no more than once.
        (vec![plane(z), plane(z)], 3, "one plane twice"),
        (vec![plane(z), plane(x)], 1, "two planes"),
        (vec![plane(z), plane(x), plane(y)], 0, "three planes"),
        (vec![axis(z)], 2, "one axis"),
        (vec![axis(z), plane(z)], 1, "an insert"),
        // A plane through the axis holds the turn about it and not the shift.
        (vec![axis(z), plane(x)], 1, "an axis and a plane along it"),
        (vec![axis(z), axis(x)], 0, "two axes"),
    ] {
        assert_eq!(freedom_under(mates, what), freedom, "{what}");
    }
}

/// The member GUID of `asm_cylinder<2>` in `sub3`, which `sub3` places at
/// (30, 0, 20) mm.
const SUB3_SECOND_CYLINDER: &str = "C441B953-E343-49AE-B0A8-CF95C40DEE97";

/// An anchored box at `at` cm and an occurrence of `sub3` at the origin, whose
/// second cylinder stands 20 mm above the base of the box and on its axis.
fn mated_below(at: [f64; 3], link: &str) -> Synth {
    use crate::assembly::DatumKind;
    let up = [0.0, 0.0, 1.0];
    let mut fixed = Inc::new("a/asm_box", BOX_GUID);
    fixed.anchored = true;
    fixed.origin = at;
    let mut sub = Inc::new("a/sub3", &super::mate_operands::document(SUB3));
    sub.nested = Some(false);
    link.clone_into(&mut sub.link);
    let mut synth = Synth::new(vec![fixed, sub]);
    for (entity, kind, value) in [
        ("DISTANCEMATEOPERATION", DatumKind::Plane, 2.0),
        ("CONCENTRICMATEOPERATION", DatumKind::Axis, 0.0),
    ] {
        let mut mate = Mating::new(
            entity,
            (0, box_datum(kind, up).as_str()),
            (1, datum_of(ASM_CYLINDER, kind, up).as_str()),
        );
        mate.below = [false, true];
        mate.value = value;
        synth.mates.push(mate);
    }
    synth
}

fn with_sub3() -> Beside {
    let mut files = Beside::parts();
    files.files.push(("sub3.AD_ASM".to_owned(), SUB3.to_vec()));
    files
}

#[test]
fn a_mate_on_a_component_of_a_subassembly_states_a_joint_through_both_occurrences() {
    use cadmpeg_ir::design::selection::{PickContext, StepRef};
    let synth = mated_below([3.0, 0.0, 0.0], SUB3_SECOND_CYLINDER);
    let result = decode_synth(&synth, &with_sub3());
    assert_valid(&result, "a mate below a subassembly");
    assert_eq!(
        losses_of(&result, AlibreLossCode::AssemblyConstraintUnresolved),
        Vec::<String>::new()
    );
    let ir = result.ir();
    let sub = named(ir, "sub3<1>");
    let inner = super::assembly::definition(ir, sub);
    let cylinder = ir
        .model
        .occurrences
        .iter()
        .find(|occurrence| {
            inner.occurrences.contains(&occurrence.id)
                && occurrence.name.as_deref() == Some("asm_cylinder<2>")
        })
        .expect("the second cylinder of sub3");
    let steps = [&sub.id, &cylinder.id].map(|id| StepRef::Occurrence(id.clone()));
    let mut joints = 0;
    for feature in &ir.design.features {
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            continue;
        };
        joints += 1;
        let inputs = match &joint.connectors[1] {
            JointConnector::Axis(axis) => &axis.inputs,
            JointConnector::Plane(plane) => &plane.inputs,
            other => panic!("a datum connector, found {other:?}"),
        };
        let Some(InputReference::Picks(selection)) = &inputs[0].reference else {
            panic!("a pick of the datum");
        };
        let Picks::Named(members) = &selection.picks else {
            panic!("named picks");
        };
        let Some(PickContext::Occurrence(path)) = &members.as_slice()[0].context else {
            panic!("a pick in an occurrence");
        };
        let found = path
            .0
            .iter()
            .map(|step| step.occurrence.clone())
            .collect::<Vec<_>>();
        assert_eq!(found, steps);
        if let JointKind::Coincident { offset } = &joint.kind {
            let Some(Dimension::Parameter(offset)) = offset else {
                panic!("an offset, found {offset:?}");
            };
            assert!((length_of(&result, offset) - 20.0).abs() < 1e-9);
        }
    }
    assert_eq!(joints, 2);
    // The subassembly moves as one part: the insert leaves it one turn.
    assert_eq!(super::freedom::remaining(ir)["sub3<1>"], 1);
}

#[test]
fn a_mate_below_a_subassembly_is_checked_against_both_placements() {
    // The box stands off the axis of the cylinder.
    let synth = mated_below([2.0, 0.0, 0.0], SUB3_SECOND_CYLINDER);
    let losses = losses_of(
        &decode_synth(&synth, &with_sub3()),
        AlibreLossCode::AssemblyConstraintUnresolved,
    );
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].starts_with("1 of 2 constraint(s)")
            && losses[0].contains("put the axes 10 mm apart"),
        "{}",
        losses[0]
    );
    // A member that no component of the subassembly answers.
    let synth = mated_below([3.0, 0.0, 0.0], "A1B2C3D4-0000-4000-8000-000000000001");
    let losses = losses_of(
        &decode_synth(&synth, &with_sub3()),
        AlibreLossCode::AssemblyConstraintUnresolved,
    );
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].starts_with("2 of 2 constraint(s)")
            && losses[0].contains(
                "names a component of sub3 that no occurrence of a decoded subassembly answers"
            ),
        "{}",
        losses[0]
    );
}

#[test]
fn a_mate_logical_that_differs_from_its_class_is_reported_and_keeps_the_joint() {
    use crate::assembly::DatumKind;
    let plane = box_datum(DatumKind::Plane, [0.0, 0.0, 1.0]);
    let usual = Mating::new(
        "COINCIDENTMATEOPERATION",
        (0, plane.as_str()),
        (1, plane.as_str()),
    );
    let mut first = usual.clone();
    first.first_logical = true;
    let mut third = usual.clone();
    third.odd_logical = Some(true);
    for (mate, stated) in [
        (usual, None),
        (first, Some("attribute 3 is T")),
        (third, Some("attribute 5 is T")),
    ] {
        let mut synth = Synth::new(vec![
            Inc::new("a/asm_box", BOX_GUID),
            Inc::new("a/asm_box", BOX_GUID),
        ]);
        synth.mates = vec![mate];
        let result = decode_synth(&synth, &Beside::parts());
        assert_eq!(
            count_loss(&result, AlibreLossCode::AssemblyConstraintUnresolved),
            0,
            "{stated:?}"
        );
        let losses = losses_of(&result, AlibreLossCode::AssemblyConstraintFieldUnmapped);
        match stated {
            None => assert!(losses.is_empty(), "{losses:?}"),
            Some(field) => {
                assert_eq!(losses.len(), 1, "{losses:?}");
                assert!(
                    losses[0].starts_with("1 of 1 constraint(s) state fields that differ")
                        && losses[0].contains(field),
                    "{}",
                    losses[0]
                );
            }
        }
    }
}

#[test]
fn an_available_invalid_member_is_undecoded_not_unavailable() {
    let synth = Synth::new(vec![Inc::new("a/asm_box", BOX_GUID)]);
    let files = Beside::with(vec![("asm_box.AD_PRT".to_owned(), vec![0; 512])]);
    let result = decode_synth(&synth, &files);
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyMemberUnavailable),
        0
    );
    assert_eq!(
        count_loss(&result, AlibreLossCode::AssemblyMemberUndecoded),
        1
    );
    assert_eq!(files.asked.borrow().len(), 1);
}
