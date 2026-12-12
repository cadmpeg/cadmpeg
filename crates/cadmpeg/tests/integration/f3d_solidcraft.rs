// SPDX-License-Identifier: Apache-2.0

use std::io::{Cursor, Read};

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::json;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::construction::{
    ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{AddOp, Expression, MulOp, Neutral, Node};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::SketchPlane;
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};
use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol};
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::NonNegativeReal;
use cadmpeg_ir::topology::ParameterInterval;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_test_support::design;

fn scaled(p: FinitePoint3) -> FinitePoint3 {
    let p = p.get();
    FinitePoint3::new(Point3::new(p.x * 2.0, p.y, p.z * 4.5)).unwrap()
}

fn fixture() -> Vec<u8> {
    let source = json!({
        "format":"solidcraft/87", "name":"Rectangle", "units":"mm",
        "params":[{"name":"w","expr":"20 mm","unit":"mm","model":false},
                  {"name":"h","expr":"10 mm","unit":"mm","model":false},
                  {"name":"d","expr":"2 * w + 5 mm","unit":"mm","model":false}],
        "features":[
            {"id":1,"name":"Sketch","type":"sketch","plane":{"type":"origin","name":"XY"},
             "sketch":{"points":[{"id":"origin","pos":[0.0,0.0],"fixed":true},
                 {"id":"p1","pos":[0.0,0.0]}, {"id":"p2","pos":[20.0,0.0]},
                 {"id":"p3","pos":[20.0,10.0]}, {"id":"p4","pos":[0.0,10.0]}],
                 "curves":[{"id":"l1","type":"line","a":1,"b":2},
                     {"id":"l2","type":"line","a":2,"b":3},
                     {"id":"l3","type":"line","a":3,"b":4},
                     {"id":"l4","type":"line","a":4,"b":1}],
                 "constraints":[{"id":"k1","type":"coincident","p":0,"q":1},
                     {"id":"k2","type":"horizontal","l":0},{"id":"k3","type":"vertical","l":1},
                     {"id":"k4","type":"horizontal","l":2},{"id":"k5","type":"vertical","l":3},
                     {"id":"k6","type":"distance_x","p":1,"q":2,"value":20.0,"param":"w"},
                     {"id":"k7","type":"distance_y","p":2,"q":3,"value":10.0,"param":"h"}]}},
            {"id":2,"name":"Extrude1","type":"extrude","sketch":1,"profiles":{"type":"all"},
             "extent":{"distance":"d","direction":"positive"},"operation":"new_body"}
        ]
    });
    let decoded = cadmpeg_codec_solidcraft::SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&source).unwrap()),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let mut ir = decoded.into_parts().0;
    let mut cube = design::cube();
    for point in &mut cube.geometry.points {
        point.set_position(scaled(point.position()));
    }
    for (curve, edge) in cube
        .geometry
        .curves
        .iter_mut()
        .zip(&mut cube.geometry.edges)
    {
        let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &mut curve.geometry else {
            panic!("line")
        };
        let direction = line.direction();
        let axis = direction.as_raw();
        let length = if axis.x != 0.0 {
            20.0
        } else if axis.y != 0.0 {
            10.0
        } else {
            45.0
        };
        *line = LineCurve::new(scaled(line.origin()), direction);
        edge.set_param_range(Some(ParameterInterval::new([0.0, length]).unwrap()));
    }
    for surface in &mut cube.geometry.surfaces {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &mut surface.geometry
        else {
            panic!("plane")
        };
        *plane = PlaneSurface::new(scaled(plane.origin()), *plane.frame());
    }
    ir.geometry = cube.geometry;
    let scope = ir.design.scopes[0].definition.clone();
    cube.model.product_definitions[0].id = scope;
    ir.model = cube.model;
    ir.design.scopes[0].current[0].bodies = vec![ir.geometry.bodies[0].id.clone()];
    let SketchPlane::Placed(plane) = &mut ir.design.sketches[0].plane else {
        panic!("placed sketch")
    };
    plane.inputs = vec![ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(design::picked(
            PickTarget::Principal {
                entity: PrincipalEntity::XyPlane,
                container: None,
            },
        ))),
        value: None,
        reversed: None,
    }];
    let depth = ir
        .design
        .parameters
        .iter()
        .find(|p| p.name.as_ref().is_some_and(|n| n.as_str() == "d"))
        .unwrap()
        .id
        .clone();
    let width = ir
        .design
        .parameters
        .iter()
        .find(|p| p.name.as_ref().is_some_and(|n| n.as_str() == "w"))
        .unwrap()
        .id
        .clone();
    let number = |value, unit: Option<UnitSymbol>| Node::Number {
        value: NonNegativeReal::new(value).unwrap(),
        unit: Unit(
            unit.into_iter()
                .map(|symbol| UnitFactor {
                    symbol,
                    power: std::num::NonZeroI8::new(1).unwrap(),
                })
                .collect(),
        ),
    };
    let reference = Node::Reference(ParameterRef {
        target: RefTarget::Parameter(width),
        through: None,
    });
    let expression = Node::add(
        Node::mul(number(2.0, None::<UnitSymbol>), MulOp::Multiply, reference),
        AddOp::Add,
        number(5.0, Some(UnitSymbol::Mm)),
    );
    ir.design
        .parameters
        .iter_mut()
        .find(|p| p.id == depth)
        .unwrap()
        .definition = ParameterDefinition::Expression(Expression::Neutral(Neutral(expression)));
    let FeatureOperation::Extrude(extrude) = &mut ir.design.features[1].definition.operation else {
        panic!("extrude")
    };
    let Some(Span::Between { end, .. }) = &mut extrude.span else {
        panic!("span")
    };
    **end = Limit::Amount(Dimension::Parameter(depth));
    ir.source = None;
    let mut bytes = Vec::new();
    cadmpeg_codec_f3d::F3dCodec
        .plan(EncodeInput::new(&ir, None))
        .unwrap()
        .write_to(&mut bytes)
        .unwrap();
    bytes
}

#[test]
fn f3d_parametric_extrude_converts_to_solidcraft_v87() {
    let decoded = cadmpeg_codec_f3d::F3dCodec
        .decode(
            &mut Cursor::new(fixture()),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    for target in ["solidcraft:json-v87", "solidcraft:container-1-v87"] {
        let mut bytes = Vec::new();
        cadmpeg_codec_solidcraft::SolidcraftCodec
            .plan(EncodeInput::new(decoded.ir(), None).with_target(TargetRequest::Explicit(target)))
            .unwrap()
            .write_to(&mut bytes)
            .unwrap();
        let document = if target == "solidcraft:json-v87" {
            bytes
        } else {
            let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
            let mut document = Vec::new();
            zip.by_name("document.json")
                .unwrap()
                .read_to_end(&mut document)
                .unwrap();
            document
        };
        {
            let value: serde_json::Value =
                cadmpeg_core::serde_erase::json::from_slice(&document).unwrap();
            assert_eq!(value["format"], "solidcraft/87");
            let params = value["params"].as_array().unwrap();
            for name in ["w", "h", "d"] {
                assert!(params.iter().any(|p| p["name"] == name), "{value}");
            }
            assert!(
                params.iter().any(
                    |p| p["name"] == "d" && p["expr"].as_str().is_some_and(|e| e.contains('w'))
                ),
                "{value}"
            );
            let sketch = &value["features"][0]["sketch"];
            let constraints = sketch["constraints"].as_array().unwrap();
            assert!(
                sketch["points"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|p| p["fixed"] == true && p["pos"] == json!([0.0, 0.0])),
                "{value}"
            );
            for kind in ["horizontal", "vertical"] {
                assert_eq!(
                    constraints.iter().filter(|c| c["type"] == kind).count(),
                    2,
                    "{value}"
                );
            }
            assert!(
                constraints.iter().any(|c| c["type"] == "distance_x"
                    && (c["param"] == "w"
                        || params
                            .iter()
                            .any(|p| p["name"] == c["param"] && p["expr"] == "w"))),
                "{value}"
            );
            assert!(
                constraints
                    .iter()
                    .any(|c| c["type"] == "distance_y" && c["param"] == "h"),
                "{value}"
            );
            assert_eq!(value["features"][1]["extent"]["distance"], "d");
        }
    }
}

#[test]
#[ignore = "emits a fixture when requested by the SolidCraft verifier"]
fn emit_public_f3d_vertical_slice() {
    std::fs::write(
        std::env::var_os("CADMPEG_F3D_SLICE_OUT").unwrap(),
        fixture(),
    )
    .unwrap();
}
