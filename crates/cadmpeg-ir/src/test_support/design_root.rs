// SPDX-License-Identifier: Apache-2.0
//! Hand-built design-root features that the tests of `design` in
//! cadmpeg-ir and cadmpeg-check share.

use crate::design::construction::{
    kinds, Construction, ConstructionInput, ConstructionKind, FrameValue, InputReference,
    InputRole, PostStep, Relation, ScalarDimension, SourceMode, Subject,
};
use crate::design::dimension::Dimension;
use crate::design::feature::{
    Driver, Feature, FeatureDefinition, FeatureOperation, FuzzyTolerance, OperationFamily,
};
use crate::design::ids::FeatureId;
use crate::design::names::{NameKind, NativeNameValue, TopoName};
use crate::design::ops::assembly::{AssemblyContext, ContextEffect};
use crate::design::options::{NativeOption, NativeOptions};
use crate::design::selection::NativeSelections;
use crate::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection,
};
use crate::math::Point3;
use crate::scalar::Length;
use crate::units::FinitePoint3;
use crate::units::UnitVector3;
use std::collections::BTreeMap;
use std::fmt::Debug;

pub fn id<T>(kind: &str, key: u32) -> T
where
    T: TryFrom<String>,
    T::Error: Debug,
{
    T::try_from(format!("test:design:{kind}#{key}")).unwrap()
}

pub fn length(value: f64) -> Length {
    Length::new(value).unwrap()
}

pub fn point(x: f64, y: f64, z: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3 { x, y, z }).unwrap()
}

pub fn feature(key: u32) -> FeatureId {
    id("feature", key)
}

pub fn generated(key: u32) -> TopoName {
    TopoName::Generated {
        kind: NameKind::Face,
        feature: feature(key),
        role: None,
        generator: None,
        index: None,
    }
}

pub fn picked(key: u32) -> Picked {
    Picked {
        target: PickTarget::Entity(generated(key)),
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

pub fn frame_value() -> FrameValue {
    FrameValue {
        origin: point(1.0, 2.0, 3.0),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    }
}

pub fn members_of<O: MemberOrder>(keys: &[u32]) -> Members<Picked, O> {
    Members::new(keys.iter().map(|key| picked(*key)).collect()).unwrap()
}

pub fn selections<O: MemberOrder>() -> Vec<Selection<O>> {
    vec![
        Selection {
            at: Anchor::Input,
            picks: Picks::Named(members_of(&[1])),
            native: None,
        },
        Selection {
            at: Anchor::Current,
            picks: Picks::Unread,
            native: Some(NativeSelections::try_from(vec!["Edge<1>".to_owned()]).unwrap()),
        },
    ]
}

pub fn source_mode() -> SourceMode {
    let options = NativeOptions::from([
        (
            crate::codec_name!("sldprt:flip"),
            NativeOption::Bool(Dimension::Literal(true)),
        ),
        (
            crate::codec_name!("sldprt:offset"),
            NativeOption::Length(Dimension::Literal(length(2.5))),
        ),
    ]);
    SourceMode {
        codec: crate::codec_id!("sldprt"),
        method: NativeNameValue::Integers(vec![4]),
        native_options: options,
        source_settings: NativeOptions::new(),
    }
}

pub fn construction_inputs() -> Vec<ConstructionInput> {
    vec![
        ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Offset,
            }),
            reference: Some(InputReference::Picks(selections().remove(0))),
            value: Some(ScalarDimension::Length(Dimension::Literal(length(5.0)))),
            reversed: Some(false),
        },
        ConstructionInput {
            role: None,
            reference: None,
            value: None,
            reversed: None,
        },
    ]
}

pub fn constructions<K: ConstructionKind>(
    resolved: K::Value,
    configuration: K::Value,
) -> Vec<Construction<K>> {
    vec![
        Construction {
            inputs: construction_inputs(),
            after: vec![PostStep::Flip(Dimension::Literal(true))],
            solution: Some(0),
            mode: Some(source_mode()),
            resolved: Some(resolved),
            resolved_in: BTreeMap::from([(id("configuration", 1), configuration)]),
        },
        Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: None,
            resolved_in: BTreeMap::new(),
        },
    ]
}

pub fn frame() -> Box<crate::design::construction::Construction<kinds::Frame>> {
    Box::new(constructions::<kinds::Frame>(frame_value(), frame_value()).remove(0))
}

pub fn native_options() -> NativeOptions {
    NativeOptions::from([(
        crate::codec_name!("sldprt:auto_select"),
        NativeOption::Bool(Dimension::Literal(true)),
    )])
}

pub fn feature_definitions() -> Vec<FeatureDefinition> {
    vec![
        FeatureDefinition {
            operation: FeatureOperation::Sketch(id("sketch", 1)),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        FeatureDefinition {
            operation: FeatureOperation::unresolved(OperationFamily::Extrude),
            assembly: None,
            refine: Some(false),
            fuzzy_tolerance: Some(FuzzyTolerance::Automatic),
        },
        FeatureDefinition {
            operation: FeatureOperation::unresolved(OperationFamily::Hole),
            assembly: Some(AssemblyContext {
                participants: BTreeMap::from([
                    (None, selections().remove(0)),
                    (Some(ContextEffect::Definitions), selections().remove(1)),
                ]),
            }),
            refine: None,
            fuzzy_tolerance: None,
        },
    ]
}

pub fn features() -> Vec<Feature> {
    vec![
        Feature {
            unstated: None,
            id: feature(1),
            name: Some("Boss-Extrude1".to_owned()),
            suppressed: Some(Dimension::Parameter(id("parameter", 1))),
            definition: feature_definitions().remove(1),
            placement: Some(frame()),
            component: Some(id("product-definition", 1)),
            driven_by: Some(Driver::Feature(feature(9))),
            native_ref: Some(crate::ids::Identity::new("sldprt:native:feature#1").unwrap()),
        },
        Feature {
            unstated: None,
            id: feature(2),
            name: None,
            suppressed: None,
            definition: feature_definitions().remove(0),
            placement: None,
            component: None,
            driven_by: None,
            native_ref: None,
        },
    ]
}
