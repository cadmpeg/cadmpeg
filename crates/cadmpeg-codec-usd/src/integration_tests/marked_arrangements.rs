// SPDX-License-Identifier: Apache-2.0
//! The display colours of a mesh below an arrangement where the document
//! states it, or what puts it in force, in part only (CADIR v11 §5.11,
//! Unstated values).

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::configuration::{
    AppearancePrecedence, Arrangement, ArrangementAppearance, ArrangementKind, ArrangementRef,
    DesignConfiguration, InstanceAppearance, NestedArrangement, Overrides,
};
use cadmpeg_ir::design::ids::{ArrangementId, ConfigurationId};
use cadmpeg_ir::design::scope::OccurrenceDesign;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::ids::{AppearanceId, BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::{Body, BodyKind, Color, Unstated};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::ids::mint;
use cadmpeg_test_support::product_state::assert_marks_named;

use crate::test_support::{decode, encode};

/// What a change of the document does, with the change.
type Step = (&'static str, fn(&mut Placed));

/// The way in which the arrangement `partial` of `Sub` comes into force for
/// the one instance of `Sub`. It is marked, or the scope or the configuration
/// that names it is.
const WAYS: [Step; 7] = [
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
    ("its active configuration names it", |placed| {
        placed.configure();
    }),
    ("its marked scope names it", |placed| {
        placed.partial().unstated = None;
        let scope = placed.ir.scope_entry(&placed.sub_definition);
        scope.active_arrangements.insert(partial());
        scope.unstated = Some(Unstated::Members);
    }),
    ("its marked active configuration names it", |placed| {
        placed.partial().unstated = None;
        placed.configure().unstated = Some(Unstated::Members);
    }),
    (
        "the marked parent of its configuration names it",
        |placed| {
            placed.partial().unstated = None;
            let parent = placed.configure();
            parent.unstated = Some(Unstated::Members);
            let child: ConfigurationId = mint("test:usd:configuration#child");
            let configuration = DesignConfiguration {
                parent: Some(parent.id.clone()),
                ..DesignConfiguration::new(
                    child.clone(),
                    placed.sub_definition.clone(),
                    Overrides::default(),
                )
            };
            placed.ir.design.configurations.push(configuration);
            let scope = placed.ir.scope_entry(&placed.sub_definition);
            scope.active_configuration = Some(child);
        },
    ),
];

/// What states the colour red for the mesh.
const COLOURS: [Step; 6] = [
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
        let target = AppearanceTarget::Occurrence(placed.plate.clone());
        placed.bind(InstanceTarget::new(target), None);
    }),
    ("a binding on the occurrence above", |placed| {
        let target = AppearanceTarget::Occurrence(placed.sub.clone());
        placed.bind(InstanceTarget::new(target), None);
    }),
    ("an outer binding on the occurrence above", |placed| {
        let target = AppearanceTarget::Occurrence(placed.sub.clone());
        placed.bind(
            InstanceTarget::new(target),
            Some(AppearancePrecedence::Outer),
        );
    }),
    ("a binding on the mesh at its instance", |placed| {
        let mesh = placed.ir.model.tessellations[0].id.clone();
        let target = InstanceTarget {
            path: Some([&placed.sub, &placed.plate].into_iter().cloned().collect()),
            ..InstanceTarget::new(AppearanceTarget::Tessellation(mesh))
        };
        placed.bind(target, None);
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
    /// `own` on the occurrence of the mesh where one is given.
    fn new(own: Option<(Color, AppearancePrecedence)>) -> Self {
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
        if let Some((own, precedence)) = own {
            arrangement.appearances.push(ArrangementAppearance {
                appearance: Some(InstanceAppearance {
                    appearance: appearance(&mut ir, "own", own),
                    precedence,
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

    fn partial(&mut self) -> &mut Arrangement {
        &mut self.ir.design.arrangements[0]
    }

    /// The active configuration of `Sub`, which names `partial`.
    fn configure(&mut self) -> &mut DesignConfiguration {
        let id: ConfigurationId = mint("test:usd:configuration#active");
        let definition = self.sub_definition.clone();
        let scope = self.ir.scope_entry(&definition);
        scope.active_configuration = Some(id.clone());
        let mut active = DesignConfiguration::new(id, definition, Overrides::default());
        active.active_arrangements.insert(partial());
        let configurations = &mut self.ir.design.configurations;
        configurations.push(active);
        configurations.last_mut().expect("the configuration")
    }

    fn bind(
        &mut self,
        target: InstanceTarget<AppearanceTarget>,
        precedence: Option<AppearancePrecedence>,
    ) {
        let appearance = appearance(&mut self.ir, "bound", red());
        self.ir.model.appearance_bindings.push(AppearanceBinding {
            id: mint("test:usd:appearance-binding#1"),
            target,
            appearance,
            precedence,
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

/// The display colour of the one mesh that a write of `ir` states.
fn written(ir: &CadIr) -> Option<String> {
    let (text, _) = encode(ir);
    assert_eq!(text.matches("def Mesh").count(), 1, "{text}");
    let mut colours = (text.lines())
        .filter_map(|line| line.trim().split_once("primvars:displayColor = "))
        .map(|(_, value)| value.trim_end_matches(" (").to_owned());
    let colour = colours.next();
    assert_eq!(colours.next(), None, "{text}");
    colour
}

const RED: &str = "[(1, 0, 0)]";
const GREEN: &str = "[(0, 1, 0)]";

/// Which of the two holds, the green of the arrangement or the red beside it,
/// follows §4: first for an arrangement colour of precedence `Outer`, then
/// for one of precedence `Nearest`.
#[test]
fn a_marked_record_colours_a_mesh_in_the_order_of_precedence() {
    let green = Color::new(0.0, 1.0, 0.0, 1.0).expect("a colour");
    let expected = [
        ("the mesh", [GREEN, RED]),
        ("a binding on the occurrence of the mesh", [GREEN, GREEN]),
        ("a binding on the occurrence above", [GREEN, GREEN]),
        ("an outer binding on the occurrence above", [RED, RED]),
        ("a binding on the mesh at its instance", [RED, RED]),
    ];
    for (way, put_in_force) in WAYS {
        for (at, precedence) in [AppearancePrecedence::Outer, AppearancePrecedence::Nearest]
            .into_iter()
            .enumerate()
        {
            let mut alone = Placed::new(Some((green, precedence)));
            put_in_force(&mut alone);
            assert_eq!(written(&alone.ir).as_deref(), Some(GREEN), "{way}");
            for (source, expected) in expected {
                let (_, state) = (COLOURS.into_iter())
                    .find(|(name, _)| *name == source)
                    .expect("a source of the colour");
                let mut placed = Placed::new(Some((green, precedence)));
                put_in_force(&mut placed);
                state(&mut placed);
                assert_eq!(
                    written(&placed.ir).as_deref(),
                    Some(expected[at]),
                    "{way}, {source}, {precedence:?}"
                );
            }
        }
    }
}

#[test]
fn a_marked_record_that_states_no_colour_leaves_the_others() {
    for (way, put_in_force) in WAYS {
        let mut placed = Placed::new(None);
        put_in_force(&mut placed);
        assert_eq!(written(&placed.ir), None, "{way}");
        for (source, state) in COLOURS {
            let mut placed = Placed::new(None);
            put_in_force(&mut placed);
            state(&mut placed);
            let colour = written(&placed.ir);
            assert_eq!(colour.as_deref(), Some(RED), "{way}, {source}");
        }
    }
}

#[test]
fn a_write_names_each_marked_record() {
    for (way, put_in_force) in WAYS {
        let mut placed = Placed::new(None);
        put_in_force(&mut placed);
        assert_marks_named(&placed.ir, |ir| encode(ir).1.losses, way);
    }
}
