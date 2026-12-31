// SPDX-License-Identifier: Apache-2.0

use crate::arenas::home::EntityRewrite;
use crate::brep::Topology;
use crate::document::{ArenaName, Model, ScopeViolation};
use crate::examples::unit_cube;
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use crate::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
use crate::math::{Point3, Vector3};
use crate::provenance::SourceMeta;
use crate::CadIr;
use cadmpeg_core::decode::{ArenaClass, ContentScope};
use cadmpeg_core::serde_erase::json;

mod append;
mod scope;
mod unknowns;

#[test]
fn procedural_owner_maps_agree_with_the_owner_scan() {
    let construction = |key: &str| {
        ProceduralCurveId::mint(format!("test:model:construction#{key}")).expect("valid identity")
    };
    let mut model = Topology::default();
    for (key, owner) in [
        ("unique", Some("unique")),
        ("first-shared", Some("shared")),
        ("second-shared", Some("shared")),
        ("solved", None),
    ] {
        model.curves.push(Curve::new(
            CurveId::mint(format!("test:model:curve#{key}")).expect("valid identity"),
            match owner {
                Some(owner) => CurveGeometry::Procedural {
                    construction: construction(owner),
                    cache: None,
                },
                None => CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            },
        ));
    }
    let owners = model.procedural_curve_owners();
    for key in ["unique", "shared", "missing"] {
        let construction = construction(key);
        assert_eq!(
            owners.get(construction.as_str()),
            model.procedural_curve_owner(&construction),
            "{key}"
        );
    }
    assert_eq!(
        owners.get(construction("unique").as_str()),
        Some(&model.curves[0].id)
    );
    assert_eq!(owners.get(construction("shared").as_str()), None);
}

struct TypedIdentity<'a>(&'a cadmpeg_core::decode::DecodeContext<'a>);

impl EntityRewrite for TypedIdentity<'_> {
    type Error = cadmpeg_core::CodecError;

    fn rewrite<T: crate::schema::rewrite::typed::RewriteIdentities>(
        &mut self,
        entity: T,
    ) -> Result<T, Self::Error> {
        let mut map =
            crate::schema::rewrite::typed::IdentityMap::new(|source: &str| Ok(source.to_owned()));
        entity.rewrite_identities(self.0, &mut map)
    }
}

#[test]
fn entity_kind_index_is_the_arena_registry_position() {
    use super::*;

    let mut kinds = Vec::new();
    macro_rules! collect_kinds {
        ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
            $(kinds.push(<$ty as crate::schema::ArenaRecord>::KIND);)*
        };
    }
    super::every_arena_registry!(collect_kinds);
    assert_eq!(kinds, crate::schema::EntityKind::ALL);
    for (position, kind) in kinds.into_iter().enumerate() {
        assert_eq!(kind.index(), position, "{kind:?}");
    }
}

#[test]
fn entity_schema_registry_covers_arenas_and_unit_cube_references_resolve() {
    fn collect_ids(value: &serde_json::Value, ids: &mut std::collections::HashSet<String>) {
        match value {
            serde_json::Value::Object(fields) => {
                if let Some(serde_json::Value::String(id)) = fields.get("id") {
                    ids.insert(id.clone());
                }
                for value in fields.values() {
                    collect_ids(value, ids);
                }
            }
            serde_json::Value::Array(values) => {
                for value in values {
                    collect_ids(value, ids);
                }
            }
            _ => {}
        }
    }

    assert_eq!(crate::schema::EntityKind::ALL.len(), ArenaName::ALL.len());
    let ir = unit_cube().expect("valid unit cube fixture");
    let mut ids = std::collections::HashSet::new();
    collect_ids(&json::to_value(&ir.geometry).unwrap(), &mut ids);
    collect_ids(&json::to_value(&ir.model).unwrap(), &mut ids);
    let mut missing = Vec::new();
    let mut visit = |reference: &str| -> Result<(), cadmpeg_core::CodecError> {
        if !ids.contains(reference) {
            missing.push(reference.to_owned());
        }
        Ok(())
    };
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    macro_rules! visit_arenas {
        ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
            $(for entity in &ir.$home.$field {
                crate::schema::EntitySchema::visit_references(entity, &ctx, &mut visit)
                    .expect("every entity states its typed references");
            })*
        };
    }
    super::arena_registry!(visit_arenas);
    assert!(missing.is_empty(), "unresolved references: {missing:?}");
}

#[test]
fn procedural_carrier_ownership_preserves_the_flat_cadir_wire() {
    let mut ir = CadIr::empty();
    let surface = SurfaceId::mint("test:model:surface#cache").expect("valid identity");
    let surface_construction =
        ProceduralSurfaceId::mint("test:model:surface-construction#cache").expect("valid identity");
    ir.geometry.surfaces.push(Surface::new(
        surface.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            crate::geometry::analytic::PlaneSurface::try_new(
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        )),
    ));
    ir.geometry
        .add_procedural_surface(
            &surface,
            ProceduralSurface::new(
                surface_construction,
                ProceduralSurfaceDefinition::Unknown {
                    record: None,
                    cache: None,
                },
                None,
            ),
        )
        .unwrap();

    let curve = CurveId::mint("test:model:curve#direct").expect("valid identity");
    let curve_construction =
        ProceduralCurveId::mint("test:model:curve-construction#direct").expect("valid identity");
    ir.geometry.curves.push(Curve::new(
        curve.clone(),
        CurveGeometry::Procedural {
            construction: curve_construction.clone(),
            cache: None,
        },
    ));
    ir.geometry
        .add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                curve_construction,
                ProceduralCurveDefinition::Exact { cache: None },
            ),
        )
        .unwrap();

    let value = json::to_value(&ir).unwrap();
    let model = value["geometry"].as_object().unwrap();
    assert_eq!(model["surfaces"][0]["geometry"]["kind"], "solved");
    assert_eq!(model["surfaces"][0]["geometry"]["value"]["kind"], "plane");
    assert!(model["surfaces"][0]["geometry"]["value"]
        .get("cache")
        .is_none());
    assert_eq!(model["procedural_surfaces"][0]["surface"], surface.as_str());
    assert_eq!(model["curves"][0]["geometry"]["kind"], "procedural");
    assert!(model["curves"][0]["geometry"]["value"]
        .get("cache")
        .is_none());
    assert_eq!(model["procedural_curves"][0]["curve"], curve.as_str());
    assert_eq!(json::from_value::<CadIr>(value).unwrap(), ir);

    let mut rewritten = Topology::default();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    rewritten
        .extend_rewritten(ir.geometry, &mut TypedIdentity(&ctx))
        .unwrap();
    assert!(rewritten.surfaces[0].geometry.solved_cache().is_some());
}

#[test]
fn procedural_surface_attachment_moves_solved_cache() {
    let owner = SurfaceId::mint("test:model:surface#1").unwrap();
    let construction = ProceduralSurfaceId::mint("test:model:surface-construction#1").unwrap();
    let mut base = CadIr::empty();
    base.geometry.surfaces.push(Surface::new(
        owner.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
    ));
    let procedural = ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::Unknown {
            record: None,
            cache: None,
        },
        None,
    );
    let mut cached = base.clone();
    cached.geometry.surfaces[0].geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: Some(crate::ids::UnknownId::mint("test:model:unknown#1").unwrap()),
        });
    let solved = cached.geometry.surfaces[0].geometry.clone();
    cached
        .geometry
        .add_procedural_surface(&owner, procedural.clone())
        .unwrap();
    assert_eq!(cached.geometry.procedural_surfaces.len(), 1);
    assert_eq!(
        cached.geometry.surfaces[0].geometry.solved_cache(),
        solved.solved()
    );
    let mut attached = base.clone();
    attached
        .geometry
        .add_procedural_surface(&owner, procedural.clone())
        .unwrap();
    base.geometry
        .add_procedural_surface(&owner, procedural)
        .unwrap();
    assert_eq!(attached, base);
}

#[test]
fn procedural_curve_attachment_moves_solved_cache() {
    let owner = CurveId::mint("test:model:curve#1").unwrap();
    let construction = ProceduralCurveId::mint("test:model:curve-construction#1").unwrap();
    let mut base = CadIr::empty();
    base.geometry.curves.push(Curve::new(
        owner.clone(),
        CurveGeometry::Solved(crate::geometry::SolvedCurveGeometry::Unknown { record: None }),
    ));
    let procedural = ProceduralCurve::new(
        construction,
        ProceduralCurveDefinition::Exact { cache: None },
    );
    let mut cached = base.clone();
    cached.geometry.curves[0].geometry =
        CurveGeometry::Solved(crate::geometry::SolvedCurveGeometry::Unknown {
            record: Some(crate::ids::UnknownId::mint("test:model:unknown#1").unwrap()),
        });
    let solved = cached.geometry.curves[0].geometry.clone();
    cached
        .geometry
        .add_procedural_curve(&owner, procedural.clone())
        .unwrap();
    assert_eq!(cached.geometry.procedural_curves.len(), 1);
    assert_eq!(
        cached.geometry.curves[0].geometry.solved_cache(),
        solved.solved()
    );
    let mut attached = base.clone();
    attached
        .geometry
        .add_procedural_curve(&owner, procedural.clone())
        .unwrap();
    base.geometry
        .add_procedural_curve(&owner, procedural)
        .unwrap();
    assert_eq!(attached, base);
}

#[test]
fn json_round_trips_and_is_deterministic() {
    let ir = unit_cube().expect("valid unit cube fixture");
    let json1 = ir.to_canonical_json().unwrap();
    let json2 = ir.to_canonical_json().unwrap();
    assert_eq!(json1, json2, "serialization must be deterministic");

    let parsed = crate::CadIr::from_json(&json1).unwrap();
    assert_eq!(parsed, ir, "round-trip must preserve the document");
    assert_eq!(parsed.to_canonical_json().unwrap(), json1);
}

#[test]
fn up_axis_round_trips_and_is_absent_from_the_wire_when_unstated() {
    use crate::up_axis::UpAxis;
    let mut ir = unit_cube().expect("valid unit cube fixture");
    assert_eq!(ir.up_axis, None);
    let absent = ir.to_canonical_json().unwrap();
    let value: serde_json::Value = serde_json::from_str(&absent).unwrap();
    assert!(
        value.get("up_axis").is_none(),
        "an unstated axis writes no key"
    );
    for (axis, text) in [(UpAxis::Y, "y"), (UpAxis::Z, "z")] {
        ir.up_axis = Some(axis);
        let json = ir.to_canonical_json().unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["up_axis"], text);
        let parsed = CadIr::from_json(&json).unwrap();
        assert_eq!(parsed.up_axis, Some(axis));
        assert_eq!(parsed, ir);
        assert_eq!(parsed.to_canonical_json().unwrap(), json);
    }
    let mut bad: serde_json::Value = serde_json::from_str(&absent).unwrap();
    bad["up_axis"] = "x".into();
    assert!(CadIr::from_json(&bad.to_string()).is_err());
}

#[test]
fn json_round_trip_preserves_ulp_edge_scalars_exactly() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let edge_values: Vec<f64> = (1..40)
        .map(|n| 1.0f64 - f64::from(n) * f64::EPSILON / 2.0)
        .collect();
    for (point, value) in ir
        .geometry
        .points
        .iter_mut()
        .zip(edge_values.iter().cycle())
    {
        let moved = point.position().get();
        point.set_position(
            crate::scalar::FinitePoint3::new(Point3::new(*value, moved.y, moved.z))
                .expect("a finite position is a point"),
        );
    }
    let json = ir.to_canonical_json().unwrap();
    let parsed = crate::CadIr::from_json(&json).unwrap();
    for (before, after) in ir.geometry.points.iter().zip(&parsed.geometry.points) {
        assert_eq!(
            before.position().get().x.to_bits(),
            after.position().get().x.to_bits(),
            "JSON round-trip changed {} by at least one ULP",
            before.position().get().x
        );
    }
}

#[test]
fn parser_rejects_unsupported_missing_and_non_string_versions() {
    let canonical = json::to_value(unit_cube().expect("valid unit cube fixture")).unwrap();
    let expected_version = crate::IR_VERSION;
    for (version, found) in [
        (
            Some(serde_json::Value::String("7".into())),
            "unsupported ir_version \"7\"",
        ),
        (
            Some(serde_json::Value::String("8".into())),
            "unsupported ir_version \"8\"",
        ),
        (
            Some(serde_json::Value::String("9".into())),
            "unsupported ir_version \"9\"",
        ),
        (
            Some(serde_json::Value::String("12".into())),
            "unsupported ir_version \"12\"",
        ),
        (
            Some(serde_json::Value::String("37".into())),
            "unsupported ir_version \"37\"",
        ),
        (
            Some(serde_json::Value::String("36".into())),
            "unsupported ir_version \"36\"",
        ),
        (
            Some(serde_json::Value::String("35".into())),
            "unsupported ir_version \"35\"",
        ),
        (
            Some(serde_json::Value::String("34".into())),
            "unsupported ir_version \"34\"",
        ),
        (
            Some(serde_json::Value::String("33".into())),
            "unsupported ir_version \"33\"",
        ),
        (
            Some(serde_json::Value::String("0".into())),
            "unsupported ir_version \"0\"",
        ),
        (
            Some(serde_json::Value::String("14".into())),
            "unsupported ir_version \"14\"",
        ),
        (
            Some(serde_json::Value::String("15".into())),
            "unsupported ir_version \"15\"",
        ),
        (
            Some(serde_json::Value::String("16".into())),
            "unsupported ir_version \"16\"",
        ),
        (
            Some(serde_json::Value::String("17".into())),
            "unsupported ir_version \"17\"",
        ),
        (
            Some(serde_json::Value::String("29".into())),
            "unsupported ir_version \"29\"",
        ),
        (None, "no `ir_version`"),
        (
            Some(serde_json::Value::Number(1.into())),
            "unsupported ir_version 1",
        ),
    ] {
        let expected = format!("{found}; expected {expected_version}");
        let mut value = canonical.clone();
        let object = value.as_object_mut().unwrap();
        match version {
            Some(version) => {
                object.insert("ir_version".into(), version);
            }
            None => {
                object.remove("ir_version");
            }
        }
        let json = json::to_string(&value).unwrap();
        let error = CadIr::from_json(&json).unwrap_err();
        assert!(!error.is_syntax());
        assert!(error.to_string().contains(&expected), "{error}");
        let direct = serde_json::from_str::<CadIr>(&json).unwrap_err();
        assert!(direct.to_string().contains(&expected), "{direct}");
    }
}

#[test]
fn parser_distinguishes_malformed_json_from_version_rejection() {
    let error = CadIr::from_json("{\"ir_version\":\"1\"").unwrap_err();
    assert!(error.is_syntax() || error.is_eof());
    assert!(!error.to_string().contains("unsupported ir_version"));
}

fn with_scope(ir: &CadIr, scope: serde_json::Value) -> String {
    let mut value = json::to_value(ir).unwrap();
    value["scope"] = scope;
    json::to_string(&value).unwrap()
}

#[test]
fn scope_is_a_required_wire_field() {
    let ir = unit_cube().expect("valid unit cube fixture");
    assert_eq!(ir.scope(), ContentScope::full());
    let mut value = json::to_value(&ir).unwrap();
    assert_eq!(
        value["scope"],
        cadmpeg_core::json!({"model": true, "design": true, "process": true})
    );

    value.as_object_mut().unwrap().remove("scope");
    let json = json::to_string(&value).unwrap();
    let error = CadIr::from_json(&json).unwrap_err();
    assert!(error.to_string().contains("scope"), "{error}");
}

#[test]
fn a_scope_missing_a_required_class_reads_and_writes_as_stated() {
    let ir = CadIr::empty();
    let (held, required) = (ArenaClass::Design, ArenaClass::Model);
    let scope = ContentScope::full().with(required, false);
    let mut set = ir.clone();
    set.set_scope(scope);
    assert_eq!(set.scope(), scope);
    let violation = ScopeViolation::Unmet { held, required };
    assert_eq!(set.scope_violations(), [violation]);
    assert_eq!(
        violation.to_string(),
        format!("the document's scope holds {held} but excludes {required}, which {held} requires")
    );
    let read = CadIr::from_json(&with_scope(&ir, json::to_value(scope).unwrap())).unwrap();
    assert_eq!(read.scope(), scope);
    assert_eq!(read.scope_violations(), [violation]);
    assert_eq!(
        json::to_value(&read).unwrap()["scope"],
        json::to_value(scope).unwrap()
    );
}

#[test]
fn a_document_with_records_of_an_excluded_class_reads_and_names_each_arena() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.design.scopes.push(crate::design::scope::DesignScope {
        definition: crate::ids::ProductDefinitionId::mint("synthetic:test:product-definition#root")
            .unwrap(),
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: std::collections::BTreeSet::new(),
        occurrences: std::collections::BTreeMap::new(),
        current: Vec::new(),
        unproduced: std::collections::BTreeSet::new(),
        unstated: None,
    });
    assert_eq!(
        ir.populated_arena(ArenaClass::Design)
            .map(ArenaName::as_str),
        Some("design.scopes")
    );
    let bodies = ScopeViolation::Populated {
        arena: ArenaName::parse("bodies").unwrap(),
    };
    let scopes = ScopeViolation::Populated {
        arena: ArenaName::parse("design.scopes").unwrap(),
    };
    assert_eq!(
        bodies.to_string(),
        "the document's scope excludes model but model arena `bodies` holds records"
    );
    assert_eq!(
        scopes.to_string(),
        "the document's scope excludes design but design arena `design.scopes` holds records"
    );
    let mut container: Vec<ScopeViolation> = [
        "bodies",
        "regions",
        "shells",
        "faces",
        "loops",
        "coedges",
        "edges",
        "vertices",
        "points",
        "surfaces",
        "curves",
        "product_definitions",
    ]
    .into_iter()
    .map(|arena| ScopeViolation::Populated {
        arena: ArenaName::parse(arena).unwrap(),
    })
    .collect();
    assert_eq!(container[0], bodies);
    container.push(scopes);
    for (scope, expected) in [
        (ContentScope::container(), container),
        (ContentScope::geometry(), vec![scopes]),
        (ContentScope::design(), vec![]),
    ] {
        let json = with_scope(&ir, json::to_value(scope).unwrap());
        let read = CadIr::from_json(&json).unwrap();
        assert_eq!(read.scope(), scope);
        assert_eq!(serde_json::from_str::<CadIr>(&json).unwrap(), read);
        assert_eq!(read.scope_violations(), expected);
    }
}

#[test]
fn every_design_arena_is_classified_design() {
    let design = ArenaName::ALL
        .iter()
        .filter(|arena| arena.class() == ArenaClass::Design)
        .map(|arena| arena.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        design,
        [
            "design.scopes",
            "design.containers",
            "design.features",
            "design.sketches",
            "design.sketch_entities",
            "design.sketch_constraints",
            "design.spatial_sketches",
            "design.spatial_sketch_entities",
            "design.spatial_sketch_constraints",
            "design.parameters",
            "design.spreadsheets",
            "design.sheet_metal_rules",
            "design.programs",
            "design.configurations",
            "design.arrangements",
            "design.publications",
            "design.evaluations",
            "design.welds",
            "design.cable_routes",
            "design.motion_studies",
            "design.motion_traces",
            "design.contact_sets",
            "design.configuration_rules",
        ]
    );
}

#[test]
fn an_unclassified_source_states_its_format_inside_the_identity() {
    let stored = "{\"identity\":{\"kind\":\"unclassified\",\"format\":\"rhino\"},\
                  \"attributes\":{\"object_count\":\"3\"}}";
    let source: SourceMeta = serde_json::from_str(stored).unwrap();

    assert_eq!(source.format(), "rhino");
    assert_eq!(source.dialect(), None);

    let rewritten = json::to_string(&source).unwrap();
    assert_eq!(
        rewritten,
        "{\"identity\":{\"kind\":\"unclassified\",\"format\":\"rhino\"},\
         \"attributes\":{\"object_count\":\"3\"}}"
    );
    assert_eq!(
        serde_json::from_str::<SourceMeta>(&rewritten).unwrap(),
        source
    );
}

#[test]
fn a_classified_source_carries_its_format_once() {
    let matched = cadmpeg_core::dialect::DialectMatch::admitted(cadmpeg_core::dialect_id!(
        "rhino:archive-80"
    ));
    let layers = cadmpeg_core::dialect::DialectLayers::of(matched.clone());
    let source = SourceMeta::classified(
        layers.clone(),
        std::collections::BTreeMap::from([(
            cadmpeg_core::nonblank_literal!("object_count"),
            "3".into(),
        )]),
    );

    assert_eq!(source.format(), "rhino");
    assert_eq!(source.dialect(), Some(&matched));
    assert_eq!(source.dialects(), Some(&layers));
    let rendered = json::to_value(&source).unwrap();
    assert_eq!(rendered["identity"]["kind"], "classified");
    assert!(rendered["identity"].get("format").is_none());
    assert!(rendered["identity"]["dialects"]["primary"]
        .get("format")
        .is_none());
    assert_eq!(
        rendered["identity"]["dialects"]["primary"]["dialect"],
        "rhino:archive-80"
    );
    assert_eq!(
        json::from_value::<SourceMeta>(rendered.clone()).unwrap(),
        source
    );

    let mut restated = rendered;
    restated["identity"]["format"] = cadmpeg_core::json!("step");
    let error = json::from_value::<SourceMeta>(restated)
        .expect_err("a classified identity carries no second format");
    assert!(error.to_string().contains("format"), "{error}");
}

#[test]
fn geometry_snapshot_matches_filtered_model_wire_without_intermediate_tree() {
    let geometry = Topology::default();
    let model = Model::default();
    let mut baseline = json::to_value(&geometry).expect("topology serializes");
    let object = baseline.as_object_mut().expect("topology is an object");
    object.remove("subds");
    object.insert(
        "tessellations".into(),
        json::to_value(&model.tessellations).expect("tessellations serialize"),
    );
    object.insert("kind".into(), cadmpeg_core::json!("brep"));
    assert_eq!(
        json::to_string(&geometry.geometry_snapshot(&model, "brep")).expect("snapshot serializes"),
        json::to_string(&baseline).expect("baseline serializes"),
    );
}

#[test]
fn repeated_finalize_admits_thousands_of_sorted_long_identities() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let mut geometry = Topology::default();
    let suffix = "x".repeat(128);
    for index in 0..4096 {
        geometry.curves.push(Curve::new(
            CurveId::mint(format!("test:model:curve#{index:04}{suffix}")).unwrap(),
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        ));
    }
    let before = geometry.clone();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    geometry.finalize();
    geometry.finalize();
    assert_eq!(geometry, before);
    ctx.finish_session().unwrap();
    geometry.curves.reverse();
    geometry.finalize();
    assert_eq!(geometry, before);
}

#[test]
fn a_model_reference_into_the_design_outside_the_scope_is_refused() {
    use crate::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
    use crate::references::InstanceTarget;

    let attribute = |target: InstanceTarget<AttributeTarget>, values| SourceAttribute {
        values,
        ..SourceAttribute::new(
            crate::ids::AttributeId::mint("synthetic:test:attribute#part-number").unwrap(),
            target,
            "Part Number".into(),
        )
    };
    let configuration =
        crate::design::ids::ConfigurationId::mint("synthetic:test:configuration#large").unwrap();
    let state = crate::design::refs::StateRef {
        configuration: Some(configuration.clone()),
        ..crate::design::refs::StateRef::new(crate::design::refs::Evaluated::Tool(
            crate::design::ids::FeatureId::mint("synthetic:test:feature#cut").unwrap(),
        ))
    };
    let attributes = ArenaName::parse("attributes").unwrap();
    for record in [
        attribute(
            AttributeTarget::Configuration(configuration).into(),
            Vec::new(),
        ),
        attribute(
            AttributeTarget::Document.into(),
            vec![Some(AttributeValue::Parameter(
                crate::design::ids::ParameterId::mint("synthetic:test:parameter#depth").unwrap(),
            ))],
        ),
        attribute(
            InstanceTarget {
                entity: AttributeTarget::Document,
                path: None,
                state: Some(state.clone()),
            },
            Vec::new(),
        ),
    ] {
        let mut ir = unit_cube().expect("valid unit cube fixture");
        ir.set_scope(ContentScope::geometry());
        ir.model.attributes.push(record);
        let violation = ScopeViolation::Referenced {
            class: ArenaClass::Design,
            arena: attributes,
        };
        assert_eq!(ir.scope_violations(), [violation]);
        assert_eq!(
            violation.to_string(),
            "the document's scope excludes design but model arena `attributes` holds a reference into it"
        );
        let json = json::to_string(&ir).unwrap();
        let read = CadIr::from_json(&json).unwrap();
        assert_eq!(read.scope(), ContentScope::geometry());
        assert_eq!(read.scope_violations(), [violation]);
        ir.set_scope(ContentScope::design());
        assert!(ir.scope_violations().is_empty());
    }

    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.set_scope(ContentScope::geometry());
    ir.model
        .declared_measures
        .push(crate::declared_measures::DeclaredMeasure::new(
            crate::ids::DeclaredMeasureId::mint("synthetic:test:declared_measure#volume").unwrap(),
            crate::declared_measures::DeclaredTarget::State(state),
            crate::declared_measures::DeclaredQuantity::Volume {
                value: crate::scalar::FiniteReal::new(1.0).unwrap(),
            },
        ));
    assert_eq!(
        ir.scope_violations(),
        [ScopeViolation::Referenced {
            class: ArenaClass::Design,
            arena: ArenaName::parse("declared_measures").unwrap(),
        }]
    );
}

#[test]
fn a_solver_setting_of_a_joint_reads_the_design() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.set_scope(ContentScope::geometry());
    ir.model
        .solver_settings
        .push(crate::physics::solver::SolverSettings::new(
            crate::ids::SolverSettingsId::mint("synthetic:test:solver#joint").unwrap(),
            "physx".to_owned(),
            "PhysxJointAPI".to_owned(),
            crate::physics::solver::SolverTarget::Joint {
                joint: crate::design::ids::FeatureId::mint("synthetic:test:feature#hinge").unwrap(),
            }
            .into(),
        ));
    assert_eq!(
        ir.scope_violations(),
        [ScopeViolation::Referenced {
            class: ArenaClass::Design,
            arena: ArenaName::parse("solver_settings").unwrap(),
        }]
    );
    ir.set_scope(ContentScope::design());
    assert!(ir.scope_violations().is_empty());
}

#[test]
fn an_empty_model_wire_omits_only_the_added_arena() {
    let value = json::to_value(super::Model::default()).unwrap();
    let written: std::collections::BTreeSet<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let expected: std::collections::BTreeSet<&str> = super::ArenaName::ALL
        .iter()
        .filter(|arena| arena.home() == super::ArenaHome::Model && arena.key() != "saved_views")
        .map(|arena| arena.key())
        .collect();
    assert_eq!(written, expected);
}

#[test]
fn the_arenas_added_to_version_11_are_omitted_while_empty() {
    let omitted: Vec<&str> = ArenaName::ALL
        .iter()
        .filter(|arena| arena.omitted_while_empty())
        .map(|arena| arena.as_str())
        .collect();
    assert_eq!(
        omitted,
        [
            "saved_views",
            "design.welds",
            "design.cable_routes",
            "design.motion_studies",
            "design.motion_traces",
            "design.contact_sets",
            "design.configuration_rules",
        ]
    );
}

#[test]
fn parallel_finalize_preserves_equal_ids_and_matches_the_serial_spool() {
    use crate::native::NativeRecord;

    let mut ir = unit_cube().unwrap();
    let mut records = Vec::new();
    for at in (0..2049).rev() {
        ir.geometry.curves.push(Curve::new(
            CurveId::mint(format!("test:model:curve#{at:04}")).unwrap(),
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        ));
        records.push(
            NativeRecord::from_typed(&cadmpeg_core::json!({
                "id": format!("test:model:item#{:04}", at / 2),
                "nested": [[at, -0.0]],
            }))
            .unwrap(),
        );
    }
    ir.native
        .namespace_any_mut(crate::codec_id!("test"))
        .arenas_mut()
        .insert(
            cadmpeg_core::text::NonBlankString::new("items").unwrap(),
            records,
        );
    let mut serial = ir.clone();
    serial.finalize_on(1);
    ir.finalize_on(4);
    assert_eq!(ir, serial);
    let sorted = &ir.native.namespace_any("test").unwrap().arenas()["items"];
    assert_eq!(
        sorted[0].field("nested"),
        Some(cadmpeg_core::json!([[1, 0.0]]))
    );
    let expected = crate::hash::finite_json::to_canonical_json_string(&serial).unwrap();
    let (rendered, bounds) =
        crate::document_digest::spooled_canonical_json(&ir, &cadmpeg_core::decode::MemorySpool)
            .unwrap();
    assert!(bounds.records.is_empty() && bounds.outside.is_empty());
    assert_eq!(
        rendered.content_digest.to_string(),
        crate::hash::sha256_hex(expected.as_bytes())
    );
    let mut spooled = Vec::new();
    rendered.into_payload().write_to(&mut spooled).unwrap();
    assert_eq!(spooled.strip_suffix(b"\n"), Some(expected.as_bytes()));
}

#[test]
fn repeated_ids_parallel_matches_serial() {
    use crate::arenas::DifferingCopies;
    use crate::native::NativeRecord;

    let mut ir = CadIr::empty();
    let mut records = Vec::with_capacity(4200);
    for i in 0..4200usize {
        let id = format!("test:model:dup#{:04}", i / 3);
        let val = i32::from(i % 15 == 0);
        records.push(
            NativeRecord::from_typed(&cadmpeg_core::json!({
                "id": id,
                "v": val,
            }))
            .unwrap(),
        );
    }
    ir.native
        .namespace_any_mut(crate::codec_id!("test"))
        .arenas_mut()
        .insert(
            cadmpeg_core::text::NonBlankString::new("items").unwrap(),
            records,
        );
    for differing in [DifferingCopies::Keep, DifferingCopies::First] {
        let mut serial = ir.clone();
        let mut parallel = ir.clone();
        let serial_rep = serial.repeated_ids_on(differing, 1);
        let parallel_rep = parallel.repeated_ids_on(differing, 4);
        assert_eq!(parallel, serial, "{differing:?}");
        let keys = |v: Vec<crate::arenas::RepeatedId>| -> Vec<(String, usize)> {
            v.into_iter().map(|r| (r.id, r.copies)).collect()
        };
        assert_eq!(keys(parallel_rep), keys(serial_rep), "{differing:?}");
    }
}

#[test]
fn occurrence_references_include_arrangement_feature_override_definitions() {
    use crate::design::configuration::{Arrangement, FeatureStateOverride, Overrides};
    use crate::design::feature::{FeatureDefinition, FeatureOperation};
    use crate::design::ids::{ArrangementId, FeatureId};
    use crate::design::options::NativeOption;
    use crate::design::selection::{Anchor, OccurrencePath, PathStep, Picked, Selection, StepRef};
    use crate::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};

    let occurrence = OccurrenceId::mint("test:model:occurrence#1").unwrap();
    let path = OccurrencePath(vec![PathStep::new(StepRef::Occurrence(occurrence.clone()))]);
    let mut operation = FeatureOperation::native(crate::codec_name!("test:override"));
    if let FeatureOperation::Native { native_options, .. } = &mut operation {
        native_options.insert(
            crate::codec_name!("test:target"),
            NativeOption::Selection(Selection::one(Anchor::Input, Picked::component(path))),
        );
    }
    let mut overrides = Overrides::default();
    overrides.features.insert(
        FeatureId::mint("test:model:feature#1").unwrap(),
        FeatureStateOverride {
            definition: Some(FeatureDefinition::new(operation)),
            ..FeatureStateOverride::new()
        },
    );
    let mut ir = CadIr::empty();
    ir.design.arrangements.push(Arrangement::new(
        ArrangementId::mint("test:model:arrangement#1").unwrap(),
        ProductDefinitionId::mint("test:model:definition#1").unwrap(),
        overrides,
    ));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let mut seen = Vec::new();
    ir.design
        .visit_occurrence_references(&ctx, &mut |id| {
            seen.push(id.to_owned());
            Ok(())
        })
        .unwrap();
    assert_eq!(seen, vec![occurrence.as_str().to_owned()]);
}

#[test]
fn a_mesh_that_is_geometry_counts_where_a_display_mesh_does_not() {
    use crate::ids::{ProductDefinitionId, TessellationId};
    use crate::tessellation::{Meshed, Tessellation, TessellationMesh};

    let definition = || ProductDefinitionId::mint("test:model:definition#0").expect("identity");
    let with_mesh = |of| {
        let mut ir = CadIr::empty();
        let mesh = TessellationMesh::List {
            vertices: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            triangles: vec![[0, 1, 2]],
        };
        let id = TessellationId::mint("test:model:tessellation#0").expect("identity");
        let tessellation = Tessellation::new(id, mesh, Vec::new()).expect("mesh");
        ir.model.tessellations.push(tessellation.with_of(of));
        ir
    };
    let display = with_mesh(Meshed::Display {
        definition: definition(),
    });
    assert!(!display.has_geometry_besides_display_meshes());
    let owned = with_mesh(Meshed::definition(definition()));
    assert!(owned.has_geometry_besides_display_meshes());
}
