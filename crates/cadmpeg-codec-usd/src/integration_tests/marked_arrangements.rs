// SPDX-License-Identifier: Apache-2.0
//! The display colours of a mesh below an arrangement that the document
//! states in part only (CADIR v11 §5.11, Unstated values).

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::configuration::{
    AppearancePrecedence, Arrangement, ArrangementAppearance, ArrangementKind, ArrangementRef,
    InstanceAppearance, NestedArrangement, Overrides,
};
use cadmpeg_ir::design::ids::ArrangementId;
use cadmpeg_ir::design::scope::OccurrenceDesign;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::ids::{AppearanceId, BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::{Body, BodyKind, Color, Unstated};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::ids::mint;
use cadmpeg_test_support::losses::charged;

use crate::test_support::{decode, encode};

const RED: &str = "primvars:displayColor = [(1, 0, 0)]";

/// What a change of the document does, with the change.
type Step = (&'static str, fn(&mut Placed));

/// The way in which the marked arrangement `partial` of `Sub` comes into
/// force for the one instance of `Sub`.
const WAYS: [Step; 3] = [
    ("the occurrence uses it", |placed| {
        placed.ir.scope_entry(&placed.root).occurrences.insert(
            placed.sub.clone(),
            OccurrenceDesign {
                arrangements: vec![ArrangementRef::Local(partial())],
                ..OccurrenceDesign::default()
            },
        );
    }),
    ("an arrangement above names it", |placed| {
        let above: ArrangementId = mint("test:usd:arrangement#above");
        placed.ir.design.arrangements.push(Arrangement {
            nested: vec![NestedArrangement {
                path: OccurrencePath::from_iter([placed.sub.clone()]),
                arrangement: ArrangementRef::Local(partial()),
            }],
            ..Arrangement::new(above.clone(), placed.root.clone(), Overrides::default())
        });
        let root = placed.ir.scope_entry(&placed.root);
        root.active_arrangements.insert(above);
    }),
    ("its scope names it", |placed| {
        let scope = placed.ir.scope_entry(&placed.sub_definition);
        scope.active_arrangements.insert(partial());
    }),
];

/// What states the colour red for the mesh.
const COLOURS: [Step; 5] = [
    ("the mesh", |placed| {
        let Meshed::Definition { color, .. } = &mut placed.ir.model.tessellations[0].of else {
            panic!("a mesh of a definition");
        };
        *color = Some(red());
    }),
    ("the body", |placed| {
        let body: BodyId = mint("test:usd:body#1");
        placed.ir.geometry.bodies.push(Body {
            color: Some(red()),
            ..Body::new(body.clone(), BodyKind::Sheet)
        });
        let mesh = &mut placed.ir.model.tessellations[0];
        let Meshed::Definition { definition, .. } = &mesh.of else {
            panic!("a mesh of a definition");
        };
        let owner = (placed.ir.model.product_definitions.iter_mut())
            .find(|held| &held.id == definition)
            .expect("the definition of the mesh");
        owner.bodies.push(body.clone());
        mesh.of = Meshed::Body {
            body,
            faces: Vec::new(),
        };
    }),
    ("a binding on the occurrence of the mesh", |placed| {
        placed.bind(InstanceTarget::new(AppearanceTarget::Occurrence(
            placed.plate.clone(),
        )));
    }),
    ("a binding on the occurrence above", |placed| {
        placed.bind(InstanceTarget::new(AppearanceTarget::Occurrence(
            placed.sub.clone(),
        )));
    }),
    ("a binding on the mesh at its instance", |placed| {
        let mesh = placed.ir.model.tessellations[0].id.clone();
        placed.bind(InstanceTarget {
            path: Some([&placed.sub, &placed.plate].into_iter().cloned().collect()),
            ..InstanceTarget::new(AppearanceTarget::Tessellation(mesh))
        });
    }),
];

/// A root that places `Sub` once, which places the mesh `Plate` once.
struct Placed {
    ir: CadIr,
    root: ProductDefinitionId,
    sub: OccurrenceId,
    sub_definition: ProductDefinitionId,
    plate: OccurrenceId,
}

impl Placed {
    /// The assembly with the marked arrangement, which sets the appearance
    /// `own` for the mesh where one is given.
    fn new(own: Option<Color>) -> Self {
        let source = decode(
            "#usda 1.0\ndef Xform \"Asm\"\n{\n    def Xform \"Sub\"\n    {\n        def Mesh \"Plate\"\n        {\n            int[] faceVertexCounts = [3]\n            int[] faceVertexIndices = [0, 1, 2]\n            point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n            uniform token subdivisionScheme = \"none\"\n        }\n    }\n}\n",
        );
        let mut ir = source.ir().clone();
        let definition = |name: &str| {
            let mut definitions = ir.model.product_definitions.iter();
            definitions
                .find(|held| held.source_name.as_deref() == Some(name))
                .expect("a definition of the layer")
                .clone()
        };
        let (root, sub) = (definition("Asm"), definition("Sub"));
        let [sub_occurrence] = root.occurrences.as_slice() else {
            panic!("one occurrence of Sub");
        };
        let [plate] = sub.occurrences.as_slice() else {
            panic!("one occurrence of Plate");
        };
        let mut arrangement = Arrangement {
            kind: Some(ArrangementKind::Display),
            unstated: Some(Unstated::Members),
            ..Arrangement::new(partial(), sub.id.clone(), Overrides::default())
        };
        if let Some(own) = own {
            arrangement.appearances.push(ArrangementAppearance {
                appearance: Some(InstanceAppearance {
                    appearance: appearance(&mut ir, "own", own),
                    precedence: AppearancePrecedence::Outer,
                }),
                ..ArrangementAppearance::new(OccurrencePath::from_iter([plate.clone()]))
            });
        }
        ir.design.arrangements.push(arrangement);
        ir.scope_entry(&sub.id);
        Self {
            ir,
            root: root.id.clone(),
            sub: sub_occurrence.clone(),
            sub_definition: sub.id.clone(),
            plate: plate.clone(),
        }
    }

    fn bind(&mut self, target: InstanceTarget<AppearanceTarget>) {
        let appearance = appearance(&mut self.ir, "bound", red());
        self.ir.model.appearance_bindings.push(AppearanceBinding {
            id: mint("test:usd:appearance-binding#1"),
            target,
            appearance,
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: std::collections::BTreeMap::new(),
            native_ref: None,
        });
    }
}

fn partial() -> ArrangementId {
    mint("test:usd:arrangement#partial")
}

fn red() -> Color {
    Color::new(1.0, 0.0, 0.0, 1.0).expect("a colour")
}

fn appearance(ir: &mut CadIr, key: &str, color: Color) -> AppearanceId {
    let id: AppearanceId = mint(&format!("test:usd:appearance#{key}"));
    ir.model.appearances.push(Appearance {
        id: id.clone(),
        name: None,
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: None,
        category: None,
        base_color: Some(color),
        properties: std::collections::BTreeMap::new(),
        textures: Vec::new(),
    });
    id
}

#[test]
fn a_mesh_has_the_colour_stated_beside_a_marked_arrangement() {
    let green = Color::new(0.0, 1.0, 0.0, 1.0).expect("a colour");
    for (way, put_in_force) in WAYS {
        for (source, state) in COLOURS {
            for own in [None, Some(green)] {
                let mut placed = Placed::new(own);
                put_in_force(&mut placed);
                state(&mut placed);
                let (text, _) = encode(&placed.ir);
                assert_eq!(text.matches("def Mesh").count(), 1, "{way}, {source}");
                let colours: Vec<_> = (text.lines())
                    .filter(|line| line.contains("primvars:displayColor = "))
                    .collect();
                let [colour] = colours.as_slice() else {
                    panic!("{way}, {source}, {own:?}: {colours:?}\n{text}");
                };
                assert!(colour.contains(RED), "{way}, {source}, {own:?}: {colour}");
            }
        }
    }
}

#[test]
fn a_mesh_without_a_stated_colour_has_none_beside_a_marked_arrangement() {
    for (way, put_in_force) in WAYS {
        let mut placed = Placed::new(None);
        put_in_force(&mut placed);
        let (text, _) = encode(&placed.ir);
        assert_eq!(text.matches("def Mesh").count(), 1, "{way}");
        assert!(!text.contains("primvars:displayColor"), "{way}: {text}");
    }
}

#[test]
fn a_write_names_each_marked_arrangement() {
    for (way, put_in_force) in WAYS {
        let mut placed = Placed::new(None);
        put_in_force(&mut placed);
        let (_, report) = encode(&placed.ir);
        let named = charged(&report.losses, "export/value.unwritable")
            .iter()
            .filter(|message| message.contains(partial().as_str()))
            .count();
        assert_eq!(named, 1, "{way}: {:#?}", report.losses);
    }
}
