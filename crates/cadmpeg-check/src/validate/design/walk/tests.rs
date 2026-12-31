// SPDX-License-Identifier: Apache-2.0
//! The native keys and sketch regions that the walk reaches, against those of
//! a design's whole serialized form.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cadmpeg_core::text::NonBlankString;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::validate::design::index::DesignIndex;
use crate::validate::design::ops::check_native_keys;
use crate::validate::design::ops::sketches::check_region_pick;
use cadmpeg_ir::design::configuration::{
    Arrangement, ArrangementKind, DesignConfiguration, FeatureStateOverride, MaterialOverride,
    MaterialRef, Overrides, ParameterOverride,
};
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, InputReference, InputRole, Relation, SourceMode, Subject,
};
use cadmpeg_ir::design::container::{Container, OrderedKind, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::expr::{
    BinaryOp, Expression, Measure, MeasureKind, MeasureTarget, Neutral, Node,
};
use cadmpeg_ir::design::feature::{
    Feature, FeatureDefinition, FeatureOperation, Link, StoredOrigin,
};
use cadmpeg_ir::design::ids::{
    ArrangementId, ContainerId, SheetMetalRuleId, SpatialSketchConstraintId,
};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{
    SketchConstraintId, SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId,
};
use cadmpeg_ir::design::names::{CodecId, CodecName, NativeNameValue};
use cadmpeg_ir::design::ops::shared::Span;
use cadmpeg_ir::design::ops::sheet_metal::{BendSpec, SheetMetalRule};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Operand, PlanarCurve, Sketch, SketchConstraint, SketchEntity, SketchPlane,
    SketchRelation, SketchSolve, Spatial, SpatialCurve, SpatialSketch,
};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, SolidOutput};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::design::selection::{
    Anchor, BoundaryUse, Fragment, Members, PickDomain, PickTarget, Picked, Picks, RuleTerm,
    Selection, SelectionRule, SketchRegion,
};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::document::Design;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::queries::design::DesignRecords;
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::Length;

fn id<T: DeserializeOwned>(raw: &str) -> T {
    cadmpeg_core::serde_erase::from_json_value(&Value::String(format!("test:design:id#{raw}")))
        .unwrap()
}

fn codec() -> CodecId {
    CodecId::new("f3d").unwrap()
}

fn opt_map(keys: &[&str], region: Option<(&str, &str)>) -> NativeOptions {
    let mut map = NativeOptions::new();
    for key in keys {
        let val = match region {
            Some((sketch, ent)) if *key == "sel" => NativeOption::OrderedSelection(Selection::new(
                Anchor::Input,
                Picks::Named(Members::new(vec![region_pick(sketch, ent)]).unwrap()),
            )),
            _ => NativeOption::Bool(Dimension::Literal(true)),
        };
        map.insert(CodecName::new(&codec(), key).unwrap(), val);
    }
    map
}

fn region_pick(sketch: &str, ent: &str) -> Picked {
    Picked::new(PickTarget::SketchRegion {
        sketch: id(sketch),
        region: SketchRegion {
            outer: vec![BoundaryUse {
                fragment: Some(Fragment::of(0, 1)),
                ..BoundaryUse::whole(id(ent))
            }],
            ..SketchRegion::new()
        },
    })
}

fn measure_region(sketch: &str, ent: &str) -> Measure {
    Measure::new(
        MeasureKind::Length,
        MeasureTarget::Selection(Selection::new(
            Anchor::Current,
            Picks::Named(Members::new(vec![region_pick(sketch, ent)]).unwrap()),
        )),
    )
}

fn json_checks(
    design: &Design,
    index: &DesignRecords<'_>,
) -> Vec<(Check, Severity, Option<String>, String)> {
    let wire = cadmpeg_core::serde_erase::serialize_to_json_value(&|adapter| {
        serde::Serialize::serialize(design, adapter)
    })
    .unwrap();

    let mut findings = Vec::new();
    let mut pending = vec![(&wire, "design")];
    while let Some((value, owner)) = pending.pop() {
        match value {
            Value::Object(map) => {
                let owner = map.get("id").and_then(Value::as_str).unwrap_or(owner);
                let keys = |field: &str| {
                    map.get(field)
                        .and_then(Value::as_object)
                        .map(|options| options.keys().map(String::as_str).collect::<Vec<_>>())
                        .unwrap_or_default()
                };
                let native = keys("native_options");
                let settings = keys("source_settings");
                for key in native.iter().filter(|key| settings.contains(key)) {
                    findings.push((
                        Check::Design,
                        Severity::Error,
                        Some(owner.to_owned()),
                        format!(
                            "key {key:?} is in both native_options and source_settings of one record"
                        ),
                    ));
                }
                pending.extend(map.values().map(|value| (value, owner)));
            }
            Value::Array(items) => pending.extend(items.iter().map(|value| (value, owner))),
            _ => {}
        }
    }

    let mut found = Vec::new();
    let mut pending = vec![&wire];
    while let Some(value) = pending.pop() {
        match value {
            Value::Object(map) => {
                if map.get("kind").and_then(Value::as_str) == Some("sketch_region") {
                    found.push(value);
                }
                pending.extend(map.values());
            }
            Value::Array(items) => pending.extend(items),
            _ => {}
        }
    }
    for found in found {
        if let Ok(PickTarget::SketchRegion { sketch, region }) =
            cadmpeg_core::serde_erase::from_json_value::<PickTarget>(found)
        {
            let at = sketch.as_str();
            if region.outer.is_empty() {
                findings.push((
                    Check::Design,
                    Severity::Error,
                    Some(at.to_owned()),
                    "a SketchRegion's outer boundary is empty".to_owned(),
                ));
            }
            for boundary in region.outer.iter().chain(region.holes.iter().flatten()) {
                let entity = index.sketch_entities.get(boundary.entity.as_str()).copied();
                let valid = entity.is_some_and(|entity| {
                    entity.sketch == sketch && entity.construction != Some(true)
                });
                if !valid {
                    findings.push((
                        Check::Design,
                        Severity::Error,
                        Some(at.to_owned()),
                        format!(
                            "a SketchRegion boundary use names {}, which is no non-construction curve of the sketch",
                            boundary.entity.as_str()
                        ),
                    ));
                }
                if boundary
                    .fragment
                    .as_ref()
                    .is_some_and(|f| f.index >= f.count)
                {
                    findings.push((
                        Check::Design,
                        Severity::Error,
                        Some(at.to_owned()),
                        "a SketchRegion boundary fragment's index is not below its count"
                            .to_owned(),
                    ));
                }
            }
        }
    }
    findings
}

#[test]
fn walk_reaches_each_native_key_and_region_of_the_json() {
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let def_id: ProductDefinitionId = id("def1");
    let fid: FeatureId = id("f1");
    let fid2: FeatureId = id("f2");
    let pid: ParameterId = id("p1");

    let mut limit_pick = region_pick("sk_lim_start", "bad_e1");
    limit_pick.domain = Some(PickDomain::Limits {
        start: Some(Box::new(region_pick("sk_dom_start", "bad_e2"))),
        end: Some(Box::new(region_pick("sk_dom_end", "bad_e3"))),
    });

    let extrude = FeatureOperation::Extrude(Box::new(Extrude {
        direction: Some(ExtrudeDirection::ProfileNormal { reversed: None }),
        origin: Some(ExtrudeOrigin::ProfilePlane),
        span: Some(Span::Symmetric {
            amount: Some(Dimension::Literal(Length::new(10.0).unwrap())),
            measure: None,
            limit: None,
        }),
        native_options: opt_map(&["z_dup", "a_dup"], None),
        source_settings: opt_map(&["a_dup", "z_dup"], None),
        ..Extrude::new(
            Selection::new(
                Anchor::Input,
                Picks::Rule {
                    terms: vec![RuleTerm::new(
                        SelectionRule::Explicit,
                        Members::new(vec![limit_pick]).unwrap(),
                    )],
                    excluded: vec![RuleTerm::new(
                        SelectionRule::Explicit,
                        Members::new(vec![region_pick("sk_excl", "bad_e4")]).unwrap(),
                    )],
                    resolved: Some(Members::new(vec![region_pick("sk_res", "bad_e5")]).unwrap()),
                },
            ),
            SolidOutput::new(),
        )
    }));

    ir.design.features.push(Feature {
        placement: Some(Box::new(Construction {
            inputs: vec![ConstructionInput {
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Coincident,
                }),
                reference: Some(InputReference::Picks(Selection::new(
                    Anchor::Input,
                    Picks::Named(Members::new(vec![region_pick("sk_place", "bad_e6")]).unwrap()),
                ))),
                ..ConstructionInput::new()
            }],
            after: Vec::new(),
            solution: None,
            mode: Some(SourceMode {
                native_options: opt_map(&["mode_dup"], None),
                source_settings: opt_map(&["mode_dup"], None),
                ..SourceMode::new(
                    codec(),
                    NativeNameValue::Text(NonBlankString::new("m").unwrap()),
                )
            }),
            resolved: None,
            resolved_in: BTreeMap::new(),
        })),
        ..Feature::new(fid.clone(), FeatureDefinition::new(extrude))
    });

    ir.design.features.push(Feature::new(
        fid2.clone(),
        FeatureDefinition::new(FeatureOperation::Native {
            kind: CodecName::new(&codec(), "custom").unwrap(),
            marker: None,
            geometry: None,
            native_options: opt_map(&["sel", "nat_dup"], Some(("sk_nat", "bad_e7"))),
            source_settings: opt_map(&["nat_dup"], None),
        }),
    ));

    ir.design.features.push(Feature::new(
        id("f_stored"),
        FeatureDefinition::new(FeatureOperation::Stored {
            bodies: Some(Vec::new()),
            tessellations: Vec::new(),
            origin: StoredOrigin::Linked(Box::new(Link {
                source: Some(Selection::new(
                    Anchor::Input,
                    Picks::Named(Members::new(vec![region_pick("sk_link", "bad_link")]).unwrap()),
                )),
                ..Link::new()
            })),
            native_options: opt_map(&["sel", "st_dup"], Some(("sk_st_nat", "bad_st_nat"))),
            source_settings: opt_map(&["sel", "st_dup"], Some(("sk_st_set", "bad_st_set"))),
        }),
    ));

    ir.design.containers.push(Container::Ordered {
        name: None,
        id: id::<ContainerId>("c_ord"),
        kind: OrderedKind::Timeline,
        members: Vec::new(),
        folders: Vec::new(),
        rollback: None,
        placement: Some(Box::new(Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: Some(SourceMode {
                native_options: opt_map(&["c_dup"], None),
                source_settings: opt_map(&["c_dup"], None),
                ..SourceMode::new(
                    codec(),
                    NativeNameValue::Text(NonBlankString::new("cm").unwrap()),
                )
            }),
            resolved: None,
            resolved_in: BTreeMap::new(),
        })),
    });
    ir.design.containers.push(Container::Unordered {
        name: None,
        id: id::<ContainerId>("c_unord"),
        kind: UnorderedKind::Group,
        members: BTreeSet::new(),
    });

    ir.design.parameters.push(DesignParameter {
        kind: Some(ValueKind::Integer),
        native_options: opt_map(&["p_dup"], None),
        source_settings: opt_map(&["p_dup"], None),
        ..DesignParameter::new(
            pid.clone(),
            def_id.clone(),
            ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Binary {
                op: BinaryOp::Equal,
                left: Box::new(Node::Measure(Box::new(measure_region("sk_m1", "bad_m1")))),
                right: Box::new(Node::Measure(Box::new(measure_region("sk_m2", "bad_m2")))),
            }))),
        )
    });

    ir.design.configurations.push(DesignConfiguration {
        name: NonBlankString::new("C".to_owned()),
        materials: vec![MaterialOverride {
            target: Some(Selection::new(
                Anchor::Current,
                Picks::Named(Members::new(vec![region_pick("sk_mat", "bad_mat")]).unwrap()),
            )),
            ..MaterialOverride::new(MaterialRef::Named(NonBlankString::new("Steel").unwrap()))
        }],
        ..DesignConfiguration::new(
            id::<ConfigurationId>("cfg1"),
            def_id.clone(),
            Overrides {
                parameters: BTreeMap::from([(
                    pid.clone(),
                    ParameterOverride {
                        expression: Some(Expression::Neutral(Neutral(Node::Measure(Box::new(
                            measure_region("sk_cfg_param", "bad_cp"),
                        ))))),
                        ..ParameterOverride::new()
                    },
                )]),
                features: BTreeMap::from([(
                    fid.clone(),
                    FeatureStateOverride {
                        definition: Some(FeatureDefinition::new(FeatureOperation::Native {
                            kind: CodecName::new(&codec(), "ov").unwrap(),
                            marker: None,
                            geometry: None,
                            native_options: opt_map(&["cfg_ov_dup"], None),
                            source_settings: opt_map(&["cfg_ov_dup"], None),
                        })),
                        ..FeatureStateOverride::new()
                    },
                )]),
                ..Overrides::new()
            },
        )
    });

    ir.design.arrangements.push(Arrangement {
        name: NonBlankString::new("A".to_owned()),
        kind: Some(ArrangementKind::Positional),
        ..Arrangement::new(
            id::<ArrangementId>("arr1"),
            def_id.clone(),
            Overrides {
                features: BTreeMap::from([(
                    fid.clone(),
                    FeatureStateOverride {
                        definition: Some(FeatureDefinition::new(FeatureOperation::Native {
                            kind: CodecName::new(&codec(), "arr_ov").unwrap(),
                            marker: None,
                            geometry: None,
                            native_options: opt_map(&["arr_ov_dup"], None),
                            source_settings: opt_map(&["arr_ov_dup"], None),
                        })),
                        ..FeatureStateOverride::new()
                    },
                )]),
                ..Overrides::new()
            },
        )
    });

    ir.design.sheet_metal_rules.push(SheetMetalRule {
        native_options: opt_map(&["smr_dup"], None),
        source_settings: opt_map(&["smr_dup"], None),
        ..SheetMetalRule::new(
            id::<SheetMetalRuleId>("smr1"),
            def_id.clone(),
            BendSpec::new(),
        )
    });

    ir.design.sketches.push(Sketch {
        native_options: opt_map(&["sk_dup"], None),
        source_settings: opt_map(&["sk_dup"], None),
        ..Sketch::new(
            id::<SketchId>("sk1"),
            fid.clone(),
            SketchPlane::Block,
            SketchSolve::new(EvaluationStatus::Current),
        )
    });

    ir.design.sketch_entities.push(SketchEntity {
        construction: Some(false),
        native_options: opt_map(&["se_dup"], None),
        source_settings: opt_map(&["se_dup"], None),
        ..SketchEntity::new(
            id::<SketchEntityId>("se1"),
            id::<SketchId>("sk1"),
            EntityDefinition::Free(PlanarCurve::Point(
                FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
            )),
        )
    });

    ir.design.sketch_constraints.push(SketchConstraint {
        native_options: opt_map(&["sc_dup"], None),
        source_settings: opt_map(&["sc_dup"], None),
        ..SketchConstraint::new(
            id::<SketchConstraintId>("sc1"),
            id::<SketchId>("sk1"),
            SketchRelation::Fixed {
                of: Operand::Model(Box::new(Selection::new(
                    Anchor::Input,
                    Picks::Named(Members::new(vec![region_pick("sk_con", "bad_con")]).unwrap()),
                ))),
            },
        )
    });

    ir.design.spatial_sketches.push(SpatialSketch {
        native_options: opt_map(&["ssk_dup"], None),
        source_settings: opt_map(&["ssk_dup"], None),
        ..SpatialSketch::new(
            id::<SpatialSketchId>("ssk1"),
            fid.clone(),
            SketchSolve::new(EvaluationStatus::Current),
        )
    });

    ir.design
        .spatial_sketch_entities
        .push(SketchEntity::<Spatial> {
            native_options: opt_map(&["sse_dup"], None),
            source_settings: opt_map(&["sse_dup"], None),
            ..SketchEntity::<Spatial>::new(
                id::<SpatialSketchEntityId>("sse1"),
                id::<SpatialSketchId>("ssk1"),
                EntityDefinition::Free(SpatialCurve::Point(
                    FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                )),
            )
        });

    ir.design
        .spatial_sketch_constraints
        .push(SketchConstraint::<Spatial> {
            native_options: opt_map(&["ssc_dup"], None),
            source_settings: opt_map(&["ssc_dup"], None),
            ..SketchConstraint::<Spatial>::new(
                id::<SpatialSketchConstraintId>("ssc1"),
                id::<SpatialSketchId>("ssk1"),
                SketchRelation::FixedLength { of: Vec::new() },
            )
        });

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let index = DesignIndex::with_records(Arc::new(DesignRecords::new(&ir)));
    let mut expected = json_checks(&ir.design, &index.records);

    let model_ids = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
    let (held, _) = crate::validate::design::collect(&ctx, &ir, &index, &model_ids).unwrap();
    let mut findings = Vec::new();
    check_native_keys(&held, &mut findings);
    for selection in held.iter().flat_map(|record| &record.selections) {
        for pick in selection.picks() {
            check_region_pick(&index.records, &pick.target, &mut findings);
        }
    }
    let mut walked: Vec<(Check, Severity, Option<String>, String)> = findings
        .into_iter()
        .map(|f| (f.check, f.severity, f.entity, f.message))
        .collect();
    let by_text = |(_, _, entity, message): &(Check, Severity, Option<String>, String)| {
        (entity.clone(), message.clone())
    };
    expected.sort_by_key(by_text);
    walked.sort_by_key(by_text);

    assert_eq!(walked, expected);
    assert!(
        walked.len() >= 20,
        "expected rich coverage of both native_keys and sketch_regions, got {}",
        walked.len()
    );
    ctx.finish_session().unwrap();
}
