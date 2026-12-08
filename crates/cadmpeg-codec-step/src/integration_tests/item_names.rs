// SPDX-License-Identifier: Apache-2.0
//! The names of free curves, surfaces and points written as representation
//! item names and read back: the NIST MBE PMI STEP specimens in
//! `corpus/nist-pmi/step`, and a synthetic geometric set.

use std::io::Cursor;
use std::path::Path;

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::AttributeId;
use cadmpeg_ir::report::loss::LossNote;

use crate::export::write_step;
use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_inline;
use crate::{StepCodec, StepSchema, StepWriteOptions};

const SPECIMENS: [&str; 8] = [
    "nist_ctc_01_asme1_ap242-e1.stp",
    "nist_ctc_02_asme1_ap242-e2.stp",
    "nist_ctc_03_asme1_ap242-e2.stp",
    "nist_ctc_04_asme1_ap242-e1.stp",
    "nist_ctc_05_asme1_ap242-e1.stp",
    "nist_ftc_06_asme1_ap242-e2.stp",
    "nist_ftc_07_asme1_ap242-e2.stp",
    "nist_ftc_10_asme1_ap242-e2.stp",
];

fn read(bytes: Vec<u8>) -> CadIr {
    StepCodec::default()
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode")
        .ir()
        .clone()
}

fn write(ir: &CadIr) -> (Vec<u8>, Vec<LossNote>) {
    let mut output = Vec::new();
    let report = write_step(
        ir,
        &mut output,
        StepSchema::Ap242Edition3,
        &StepWriteOptions::default(),
    )
    .expect("write");
    (output, report.losses)
}

/// The kind and value of each `name` attribute of a curve, surface or
/// point, sorted.
fn names(ir: &CadIr) -> Vec<(&'static str, &str)> {
    let mut names: Vec<(&'static str, &str)> = ir
        .model
        .attributes
        .iter()
        .filter(|attribute| attribute.name == "name")
        .filter_map(|attribute| {
            let kind = match attribute.target.entity {
                AttributeTarget::Curve(_) => "curve",
                AttributeTarget::Surface(_) => "surface",
                AttributeTarget::Point(_) => "point",
                _ => return None,
            };
            match attribute.values.as_slice() {
                [Some(AttributeValue::String(name))] => Some((kind, name.as_str())),
                _ => None,
            }
        })
        .collect();
    names.sort_unstable();
    names
}

/// The number of attributes that the one
/// `attribute.source-record-not-written` loss of `losses` counts, or zero.
fn unwritten(losses: &[LossNote]) -> usize {
    let counts: Vec<usize> = losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::SourceAttributeNotWritten.kind())
        .map(|loss| {
            loss.message
                .split_once(' ')
                .and_then(|(count, _)| count.parse().ok())
                .expect("a count")
        })
        .collect();
    assert!(counts.len() <= 1, "{counts:?}");
    counts.first().copied().unwrap_or(0)
}

/// Whether `part` is a sub-multiset of the sorted `whole`.
fn contained(part: &[(&str, &str)], whole: &[(&str, &str)]) -> bool {
    let mut rest = whole.to_vec();
    part.iter().all(
        |name| match rest.iter().position(|candidate| candidate == name) {
            Some(index) => {
                rest.remove(index);
                true
            }
            None => false,
        },
    )
}

/// Each name a specimen states is either read back on a carrier of the same
/// kind, or counted as not written; no name is read back that the source does
/// not state.
#[test]
fn the_item_names_of_each_specimen_read_back() {
    let mut written = 0;
    for name in SPECIMENS {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/nist-pmi/step")
            .join(name);
        let source = read(std::fs::read(&path).expect("read specimen"));
        let (bytes, losses) = write(&source);
        let reread = read(bytes);
        let stated = names(&source);
        let read_back = names(&reread);
        assert!(
            contained(&read_back, &stated),
            "{name}: {read_back:?} not within {stated:?}"
        );
        assert_eq!(
            read_back.len() + unwritten(&losses),
            source.model.attributes.len(),
            "{name}"
        );
        written += read_back.len();
    }
    assert!(written > 0);
}

/// A geometric set of a named point, line, plane and trimmed line, and an
/// unnamed point.
fn geometric_set() -> CadIr {
    decode_inline(
        "#1=APPLICATION_CONTEXT('names');\n\
         #2=PRODUCT_CONTEXT('',#1,'mechanical');\n\
         #3=PRODUCT('part','part','',(#2));\n\
         #4=PRODUCT_DEFINITION_FORMATION('','',#3);\n\
         #5=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');\n\
         #6=PRODUCT_DEFINITION('design','',#4,#5);\n\
         #7=PRODUCT_DEFINITION_SHAPE('','',#6);\n\
         #8=SHAPE_DEFINITION_REPRESENTATION(#7,#20);\n\
         #10=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #11=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #12=(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());\n\
         #15=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#10,#11,#12)) REPRESENTATION_CONTEXT('model','3D'));\n\
         #20=GEOMETRICALLY_BOUNDED_WIREFRAME_SHAPE_REPRESENTATION('',(#30),#15);\n\
         #21=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #22=DIRECTION('',(0.,0.,1.));\n\
         #23=DIRECTION('',(1.,0.,0.));\n\
         #24=AXIS2_PLACEMENT_3D('',#21,#22,#23);\n\
         #25=VECTOR('',#23,1.);\n\
         #31=CARTESIAN_POINT('datum mark',(1.,2.,3.));\n\
         #32=LINE('axis line',#21,#25);\n\
         #33=PLANE('reference plane',#24);\n\
         #34=CARTESIAN_POINT('',(4.,5.,6.));\n\
         #35=CARTESIAN_POINT('',(0.,7.,0.));\n\
         #36=LINE('',#35,#25);\n\
         #37=TRIMMED_CURVE('trimmed line',#36,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(2.)),.T.,.PARAMETER.);\n\
         #30=GEOMETRIC_SET('',(#31,#32,#33,#34,#37));\n",
    )
    .ir()
    .clone()
}

/// A named point, curve, trimmed curve and surface of a geometric set are
/// written with their names and read back, and an unnamed one stays
/// unnamed. A named point leaves no unnamed copy in the file.
#[test]
fn the_names_of_a_geometric_set_read_back() {
    let source = geometric_set();
    let stated = names(&source);
    assert_eq!(
        stated,
        [
            ("curve", "axis line"),
            ("curve", "trimmed line"),
            ("point", "datum mark"),
            ("surface", "reference plane"),
        ]
    );
    let (bytes, losses) = write(&source);
    assert_eq!(unwritten(&losses), 0, "{losses:?}");
    let text = String::from_utf8(bytes.clone()).expect("UTF-8");
    assert_eq!(text.matches("(1.,2.,3.)").count(), 1, "{text}");
    assert_eq!(names(&read(bytes)), stated);
}

/// Two `name` attributes of one carrier name no member and are both counted
/// as not written.
#[test]
fn two_names_of_one_carrier_are_not_written() {
    let mut source = geometric_set();
    let mut second = source
        .model
        .attributes
        .iter()
        .find(|attribute| matches!(attribute.target.entity, AttributeTarget::Curve(_)))
        .expect("a curve name")
        .clone();
    second.id = AttributeId::mint("synthetic:test:attribute#second").expect("identity");
    second.values = vec![Some(AttributeValue::String("other".to_owned()))];
    source.model.attributes.push(second);
    let (bytes, losses) = write(&source);
    assert_eq!(unwritten(&losses), 2, "{losses:?}");
    let reread = read(bytes);
    let stated = names(&source);
    let read_back = names(&reread);
    assert_eq!(read_back.len(), stated.len() - 2, "{read_back:?}");
    assert!(
        !read_back.iter().any(|(_, name)| *name == "other"),
        "{read_back:?}"
    );
}
