// SPDX-License-Identifier: Apache-2.0
//! Every unit variant of an enum tagged by `kind` with content under `value`
//! has one spelling: `{"kind": name}`. The sweep finds each such enum in the
//! design module's source and reads every one of its unit variants. Each
//! operation family under `ops` sweeps its own files with
//! [`assert_units_refuse_value`].

use cadmpeg_core::serde_erase::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use cadmpeg_core::json;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use crate::design::configuration::{ArrangementKind, PartNumber};
use crate::design::construction::Relation;
use crate::design::container::Rollback;
use crate::design::dimension::ParameterRef;
use crate::design::evaluation::StateBase;
use crate::design::expr::{ExpressionDialect, MeasureKind, Node};
use crate::design::feature::{FeatureOperation, FuzzyTolerance};
use crate::design::names::GenerationRole;
use crate::design::nested_override::RepresentationRef;
use crate::design::options::{
    BooleanOp, CornerRound, ProjectionDirection, SectionCondition, ThinEnds, WallSide,
};
use crate::design::parameter::{ParameterDefinition, Tolerance};
use crate::design::program::ProgramStage;
use crate::design::selection::{
    Anchor, Continuity, Ordered, PickTarget, Picks, Propagation, SelectionRule,
};
use crate::design::units::ValueKind;
use crate::design::weld::{
    GrooveShape, WeldContour, WeldCorner, WeldEnd, WeldKind, WeldPenetration, WeldRoot,
};
use crate::test_support::round_trip::read_desktop;
use crate::test_support::sweep::{adjacent_unit_variants, rust_files};

pub(in crate::design) type Reader = fn(&Value) -> Result<Value, String>;

pub(in crate::design) fn reads<T: Serialize + DeserializeOwned>(
    value: &Value,
) -> Result<Value, String> {
    let read: T = read_desktop(&value.to_string()).map_err(|error| error.to_string())?;
    json::to_value(read).map_err(|error| error.to_string())
}

fn readers() -> BTreeMap<&'static str, Reader> {
    let readers: [(&'static str, Reader); 35] = [
        ("Anchor", reads::<Anchor>),
        ("ArrangementKind", reads::<ArrangementKind>),
        ("BooleanOp", reads::<BooleanOp>),
        ("Continuity", reads::<Continuity>),
        ("CornerRound", reads::<CornerRound>),
        ("ExpressionDialect", reads::<ExpressionDialect>),
        ("FeatureOperation", reads::<FeatureOperation>),
        ("FuzzyTolerance", reads::<FuzzyTolerance>),
        ("GenerationRole", reads::<GenerationRole>),
        ("GrooveShape", reads::<GrooveShape>),
        ("MeasureKind", reads::<MeasureKind>),
        ("Node", reads::<Node<ParameterRef>>),
        ("ParameterDefinition", reads::<ParameterDefinition>),
        ("PartNumber", reads::<PartNumber>),
        ("PickTarget", reads::<PickTarget>),
        ("Picks", reads::<Picks<Ordered>>),
        ("ProgramStage", reads::<ProgramStage>),
        ("ProjectionDirection", reads::<ProjectionDirection>),
        ("Propagation", reads::<Propagation>),
        ("Relation", reads::<Relation>),
        ("RepresentationRef", reads::<RepresentationRef>),
        ("Rollback", reads::<Rollback>),
        ("SectionCondition", reads::<SectionCondition>),
        ("SelectionRule", reads::<SelectionRule>),
        ("StateBase", reads::<StateBase>),
        ("ThinEnds", reads::<ThinEnds>),
        ("Tolerance", reads::<Tolerance>),
        ("ValueKind", reads::<ValueKind>),
        ("WallSide", reads::<WallSide>),
        ("WeldContour", reads::<WeldContour>),
        ("WeldCorner", reads::<WeldCorner>),
        ("WeldEnd", reads::<WeldEnd>),
        ("WeldKind", reads::<WeldKind>),
        ("WeldPenetration", reads::<WeldPenetration>),
        ("WeldRoot", reads::<WeldRoot>),
    ];
    BTreeMap::from(readers)
}

pub(in crate::design) fn assert_units_refuse_value(
    files: &[PathBuf],
    readers: &BTreeMap<&'static str, Reader>,
) {
    let found = adjacent_unit_variants(files);
    assert_eq!(
        found.keys().map(String::as_str).collect::<Vec<_>>(),
        readers.keys().copied().collect::<Vec<_>>(),
        "every adjacently tagged enum with a unit variant in {files:?} has a reader here"
    );
    for (name, variants) in &found {
        let read = readers[name.as_str()];
        for variant in variants {
            let bare = json!({"kind": variant});
            assert_eq!(read(&bare).as_ref(), Ok(&bare), "{name}::{variant}");
            for stated in [Value::Null, json!({}), json!([])] {
                let error = read(&json!({"kind": variant, "value": stated}))
                    .expect_err(&format!("{name}::{variant} with value {stated} is refused"));
                assert!(
                    error.contains("does not state value"),
                    "{name}::{variant}: {error}"
                );
            }
        }
    }
}

#[test]
fn every_adjacent_unit_variant_refuses_a_stated_value() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/design");
    let mut files = Vec::new();
    rust_files(&root, &["tests", "ops"], &mut files);
    assert_units_refuse_value(&files, &readers());
}
