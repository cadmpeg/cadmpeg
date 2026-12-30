// SPDX-License-Identifier: Apache-2.0
//! Composite parts, their layup, and the products around them.

use std::fmt::Write as _;

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind};
use cadmpeg_ir::report::Severity;

use crate::loss::StepLossCode;
use crate::test_support::box_brep::{box_shell, BoxFaceUse};
use crate::test_support::exchange::decode_inline;
use crate::test_support::{assert_valid, retains_record_number};

/// STEP records, each added with the next free instance name.
struct Records {
    text: String,
    next: u64,
}

/// A product with one definition.
#[derive(Clone, Copy)]
struct Product {
    id: u64,
    formation: u64,
    definition: u64,
}

const DEFINITION_CONTEXT: u64 = 3;
const REPRESENTATION_CONTEXT: u64 = 6;

impl Records {
    fn new() -> Self {
        Self {
            text: "#1=APPLICATION_CONTEXT('mechanical design');
#2=PRODUCT_CONTEXT('',#1,'mechanical');
#3=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#4=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#5=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));
#6=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#4,#5)) REPRESENTATION_CONTEXT('model','3D'));
#7=CARTESIAN_POINT('',(0.,0.,0.));
#8=AXIS2_PLACEMENT_3D('',#7,$,$);
"
            .into(),
            next: 100,
        }
    }

    fn add(&mut self, body: &str) -> u64 {
        let id = self.next;
        writeln!(self.text, "#{id}={body};").expect("write to a String");
        self.next += 1;
        id
    }

    fn definition(&mut self, entity: &str, formation: u64) -> u64 {
        self.add(&format!(
            "{entity}('','',#{formation},#{DEFINITION_CONTEXT})"
        ))
    }

    fn bare_product(&mut self, name: &str) -> (u64, u64) {
        let product = self.add(&format!("PRODUCT('{name}','{name}','',(#2))"));
        let formation = self.add(&format!("PRODUCT_DEFINITION_FORMATION('','',#{product})"));
        (product, formation)
    }

    fn product(&mut self, name: &str) -> Product {
        let (product, formation) = self.bare_product(name);
        Product {
            id: product,
            formation,
            definition: self.definition("PRODUCT_DEFINITION", formation),
        }
    }

    fn category(&mut self, name: &str, products: &[Product]) -> u64 {
        let products = products
            .iter()
            .map(|product| format!("#{}", product.id))
            .collect::<Vec<_>>()
            .join(",");
        self.add(&format!(
            "PRODUCT_RELATED_PRODUCT_CATEGORY('{name}','',({products}))"
        ))
    }

    fn uses(&mut self, parent: u64, child: u64) -> u64 {
        self.add(&format!(
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE('u','','',#{parent},#{child},$)"
        ))
    }

    /// A usage of `child` at the origin of `assembly`.
    fn place(&mut self, assembly: u64, child: u64) {
        let usage = self.uses(assembly, child);
        let origin = self.representation("SHAPE_REPRESENTATION", &[8]);
        self.shape(child, origin);
        let map = self.add(&format!("REPRESENTATION_MAP(#8,#{origin})"));
        let mapped = self.add(&format!("MAPPED_ITEM('',#{map},#8)"));
        let placement = self.representation("SHAPE_REPRESENTATION", &[mapped]);
        self.shape(usage, placement);
    }

    fn made_from(&mut self, product: u64, material: u64) -> u64 {
        self.add(&format!(
            "MAKE_FROM_USAGE_OPTION('','','',#{product},#{material},1,'',$)"
        ))
    }

    /// The solid box from the origin to `size`.
    fn solid(&mut self, size: f64) -> u64 {
        let shell = box_shell(self.next, [0.0; 3], [size, size, size], BoxFaceUse::Outward);
        self.text.push_str(&shell.records);
        self.next = shell.next;
        self.add(&format!("MANIFOLD_SOLID_BREP('box',#{})", shell.shell))
    }

    fn representation(&mut self, entity: &str, items: &[u64]) -> u64 {
        let items = items
            .iter()
            .map(|item| format!("#{item}"))
            .collect::<Vec<_>>()
            .join(",");
        self.add(&format!("{entity}('',({items}),#{REPRESENTATION_CONTEXT})"))
    }

    fn brep(&mut self, items: &[u64]) -> u64 {
        self.representation("ADVANCED_BREP_SHAPE_REPRESENTATION", items)
    }

    fn shape(&mut self, definition: u64, representation: u64) {
        let shape = self.add(&format!("PRODUCT_DEFINITION_SHAPE('','',#{definition})"));
        self.add(&format!(
            "SHAPE_DEFINITION_REPRESENTATION(#{shape},#{representation})"
        ));
    }

    /// A shape stated as the practice states a ply shape: through a shape
    /// aspect of the product definition shape.
    fn aspect_shape(&mut self, definition: u64, representation: u64) {
        let shape = self.add(&format!("PRODUCT_DEFINITION_SHAPE('','',#{definition})"));
        let aspect = self.add(&format!("SHAPE_ASPECT('laid ply shape','',#{shape},.T.)"));
        let property = self.add(&format!("PROPERTY_DEFINITION('','',#{aspect})"));
        self.add(&format!(
            "SHAPE_DEFINITION_REPRESENTATION(#{property},#{representation})"
        ));
    }

    /// The table of `formation` and one sequence for each of `plies`.
    fn layup(&mut self, table: &str, sequence: &str, formation: u64, plies: &[Product]) -> u64 {
        let table = self.definition(table, formation);
        let mut above = table;
        for ply in plies {
            let sequence = self.definition(sequence, formation);
            self.uses(above, sequence);
            self.uses(sequence, ply.definition);
            above = sequence;
        }
        table
    }

    fn ply_layup(&mut self, formation: u64, plies: &[Product]) -> u64 {
        self.layup(
            "PLY_LAMINATE_TABLE",
            "PLY_LAMINATE_SEQUENCE_DEFINITION",
            formation,
            plies,
        )
    }

    /// Two plies in the category `ply`.
    fn plies(&mut self) -> [Product; 2] {
        let plies = [self.product("PLY1"), self.product("PLY2")];
        self.category("ply", &plies);
        plies
    }

    /// The part `name` of two plies, and the plies.
    fn composite_part(&mut self, name: &str) -> (Product, [Product; 2]) {
        let part = self.product(name);
        self.category("part", &[part]);
        let plies = self.plies();
        let table = self.ply_layup(part.formation, &plies);
        self.made_from(part.definition, table);
        (part, plies)
    }

    /// Decodes the records. The model is valid and nothing is unreadable.
    #[track_caller]
    fn decode(&self) -> DecodeResult {
        let decoded = decode_inline(&self.text);
        assert_valid(decoded.ir());
        let errors = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.severity >= Severity::Error)
            .collect::<Vec<_>>();
        assert!(errors.is_empty(), "{errors:#?}");
        decoded
    }
}

fn composite_losses(decoded: &DecodeResult) -> usize {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::CompositeOmitted.kind())
        .inspect(|loss| assert_eq!(loss.severity, Severity::Warning))
        .count()
}

/// The part numbers of the products, without the document root.
fn parts(decoded: &DecodeResult) -> Vec<&str> {
    let mut parts = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .filter_map(|definition| definition.part_number.as_deref())
        .collect::<Vec<_>>();
    parts.sort_unstable();
    parts
}

fn part<'a>(decoded: &'a DecodeResult, number: &str) -> &'a ProductDefinition {
    decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.part_number.as_deref() == Some(number))
        .unwrap_or_else(|| panic!("product {number}"))
}

#[test]
fn a_part_of_two_plies_is_one_product_definition() {
    let mut records = Records::new();
    let (composite, plies) = records.composite_part("PART");
    let solid = records.solid(10.0);
    let shape = records.brep(&[solid]);
    records.shape(composite.definition, shape);
    let decoded = records.decode();

    let model = &decoded.ir().model;
    assert_eq!(model.product_definitions.len(), 1);
    assert_eq!(model.occurrences.len(), 0);
    let part = part(&decoded, "PART");
    assert_eq!(part.kind, Some(ProductDefinitionKind::Part));
    assert_eq!(part.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(composite_losses(&decoded), 1);
    for ply in plies {
        for record in [ply.id, ply.formation, ply.definition] {
            assert!(retains_record_number(decoded.ir(), record), "#{record}");
        }
    }
}

#[test]
fn an_assembly_with_a_composite_part_keeps_its_components() {
    let mut records = Records::new();
    let assembly = records.product("ASSEMBLY");
    let bracket = records.product("BRACKET");
    let (composite, _) = records.composite_part("PANEL");
    records.category("part", &[assembly, bracket]);
    for component in [bracket, composite, composite] {
        records.place(assembly.definition, component.definition);
    }
    let decoded = records.decode();

    assert_eq!(parts(&decoded), ["ASSEMBLY", "BRACKET", "PANEL"]);
    let assembly = part(&decoded, "ASSEMBLY");
    assert_eq!(assembly.kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(assembly.occurrences.len(), 3);
    let model = &decoded.ir().model;
    assert_eq!(model.occurrences.len(), 3);
    let panel = part(&decoded, "PANEL");
    assert_eq!(panel.kind, Some(ProductDefinitionKind::Part));
    assert!(panel.occurrences.is_empty());
    let panels = model
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.prototype == panel.id)
        .count();
    assert_eq!(panels, 2);
    assert_eq!(composite_losses(&decoded), 1);
}

#[test]
fn a_part_with_the_name_ply_is_a_component() {
    let mut records = Records::new();
    let assembly = records.product("ASSEMBLY");
    let ply = records.product("ply");
    records.category("part", &[assembly, ply]);
    records.place(assembly.definition, ply.definition);
    let solid = records.solid(10.0);
    let shape = records.brep(&[solid]);
    records.shape(ply.definition, shape);
    let decoded = records.decode();

    assert_eq!(parts(&decoded), ["ASSEMBLY", "ply"]);
    assert_eq!(part(&decoded, "ASSEMBLY").occurrences.len(), 1);
    assert_eq!(part(&decoded, "ply").bodies.len(), 1);
    assert_eq!(composite_losses(&decoded), 0);
}

#[test]
fn the_shape_of_a_ply_is_no_body() {
    for related in [false, true] {
        for of_aspect in [false, true] {
            let mut records = Records::new();
            let (composite, [ply, _]) = records.composite_part("PART");
            let solid = records.solid(10.0);
            let shape = records.brep(&[solid]);
            records.shape(composite.definition, shape);
            let ply_solid = records.solid(1.0);
            let ply_brep = records.brep(&[ply_solid]);
            let ply_shape = if related {
                let ply_shape = records.representation("SHAPE_REPRESENTATION", &[8]);
                records.add(&format!(
                    "SHAPE_REPRESENTATION_RELATIONSHIP('','',#{ply_shape},#{ply_brep})"
                ));
                ply_shape
            } else {
                ply_brep
            };
            if of_aspect {
                records.aspect_shape(ply.definition, ply_shape);
            } else {
                records.shape(ply.definition, ply_shape);
            }
            let style = records.add("PRESENTATION_STYLE_ASSIGNMENT(())");
            let styled = records.add(&format!("STYLED_ITEM('',(#{style}),#{ply_solid})"));
            records.representation(
                "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION",
                &[styled],
            );
            let decoded = records.decode();

            let geometry = &decoded.ir().geometry;
            assert_eq!(geometry.bodies.len(), 1, "{related} {of_aspect}");
            assert_eq!(geometry.faces.len(), 6);
            assert_eq!(geometry.surfaces.len(), 6);
            assert_eq!(geometry.curves.len(), 12);
            assert_eq!(part(&decoded, "PART").bodies.len(), 1);
            assert_eq!(parts(&decoded), ["PART"]);
            assert_eq!(composite_losses(&decoded), 1);
            assert!(retains_record_number(decoded.ir(), ply_solid));
        }
    }
}

#[test]
fn a_ply_that_the_part_maps_into_its_shape_is_no_body() {
    let mut records = Records::new();
    let (composite, [ply, _]) = records.composite_part("PART");
    let solid = records.solid(1.0);
    let ply_shape = records.brep(&[solid]);
    records.shape(ply.definition, ply_shape);
    let map = records.add(&format!("REPRESENTATION_MAP(#8,#{ply_shape})"));
    let mapped = records.add(&format!("MAPPED_ITEM('',#{map},#8)"));
    let own = records.solid(10.0);
    let shape = records.brep(&[mapped, own]);
    records.shape(composite.definition, shape);
    let decoded = records.decode();

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(part(&decoded, "PART").bodies.len(), 1);
}

#[test]
fn geometry_that_a_ply_shares_stays_with_the_part() {
    let mut records = Records::new();
    let (composite, plies) = records.composite_part("PART");
    let solid = records.solid(10.0);
    let part_brep = records.brep(&[solid]);
    let part_shape = records.representation("SHAPE_REPRESENTATION", &[8]);
    records.add(&format!(
        "SHAPE_REPRESENTATION_RELATIONSHIP('','',#{part_shape},#{part_brep})"
    ));
    records.shape(composite.definition, part_shape);
    let listed = records.brep(&[solid]);
    records.shape(plies[0].definition, listed);
    let related = records.representation("SHAPE_REPRESENTATION", &[8]);
    records.shape(plies[1].definition, related);
    records.add(&format!(
        "SHAPE_REPRESENTATION_RELATIONSHIP('','',#{related},#{part_shape})"
    ));
    let decoded = records.decode();

    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(part(&decoded, "PART").bodies.len(), 1);
}

#[test]
fn the_part_and_a_ply_can_share_the_category_part() {
    let mut records = Records::new();
    let composite = records.product("PART");
    let plies = records.plies();
    let category = records.category("part", &[composite, plies[0], plies[1]]);
    records.category("ply_laminate", &[composite]);
    let table = records.ply_layup(composite.formation, &plies);
    records.made_from(composite.definition, table);
    let decoded = records.decode();

    assert_eq!(parts(&decoded), ["PART"]);
    assert_eq!(composite_losses(&decoded), 1);
    assert!(!retains_record_number(decoded.ir(), category));
    let target = AttributeTarget::ProductDefinition(part(&decoded, "PART").id.clone()).into();
    let mut categories = decoded
        .ir()
        .model
        .attributes
        .iter()
        .filter(|attribute| attribute.name == "product_category" && attribute.target == target)
        .map(|attribute| attribute.values[0].clone())
        .collect::<Vec<_>>();
    categories.sort_by_key(|value| format!("{value:?}"));
    assert_eq!(
        categories,
        ["part", "ply_laminate"].map(|name| Some(AttributeValue::String(name.into())))
    );
}

#[test]
fn a_composite_assembly_keeps_no_core_laminate_piece_or_material() {
    let mut records = Records::new();
    let composite = records.product("PANEL");
    let laminate = records.product("SKIN");
    let core = records.product("CORE");
    let plies = records.plies();
    let pieces = [records.product("PIECE1"), records.product("PIECE2")];
    let materials = [records.product("FIBRE"), records.product("HONEYCOMB")];
    records.category("composite_assembly", &[composite]);
    records.category("ply laminate", &[laminate]);
    records.category("processed_core", &[core]);
    records.category(
        "part",
        &[
            composite, laminate, core, plies[0], plies[1], pieces[0], pieces[1],
        ],
    );
    let skin = records.ply_layup(laminate.formation, &plies);
    records.made_from(laminate.definition, skin);
    let table = records.layup(
        "COMPOSITE_ASSEMBLY_TABLE",
        "COMPOSITE_ASSEMBLY_SEQUENCE_DEFINITION",
        composite.formation,
        &[laminate, core],
    );
    records.made_from(composite.definition, table);
    records.uses(plies[0].definition, pieces[0].definition);
    records.uses(pieces[0].definition, pieces[1].definition);
    records.made_from(plies[0].definition, materials[0].definition);
    records.made_from(core.definition, materials[1].definition);
    let decoded = records.decode();

    assert_eq!(parts(&decoded), ["PANEL"]);
    assert_eq!(decoded.ir().model.occurrences.len(), 0);
    assert_eq!(composite_losses(&decoded), 1);
}

#[test]
fn a_zone_makeup_keeps_no_ply() {
    let mut records = Records::new();
    let composite = records.product("PART");
    let plies = records.plies();
    let thickness = records.definition("THICKNESS_LAMINATE_TABLE", composite.formation);
    records.uses(thickness, plies[0].definition);
    records.uses(plies[0].definition, plies[1].definition);
    let percentage = records.definition("PERCENTAGE_LAMINATE_TABLE", composite.formation);
    let (_, formation) = records.bare_product("SHARE");
    let share = records.definition("PERCENTAGE_PLY_DEFINITION", formation);
    records.uses(percentage, share);
    records.definition("SMEARED_MATERIAL_DEFINITION", composite.formation);
    let decoded = records.decode();

    assert_eq!(parts(&decoded), ["PART"]);
    assert_eq!(composite_losses(&decoded), 1);
}

#[test]
fn a_laminate_that_an_assembly_also_places_is_a_component() {
    let mut records = Records::new();
    let assembly = records.product("ASSEMBLY");
    let laminate = records.product("LAMINATE");
    let core = records.product("CORE");
    let plies = records.plies();
    let composite = records.product("PANEL");
    records.category("ply_laminate", &[laminate]);
    records.category("processed_core", &[core]);
    let table = records.ply_layup(laminate.formation, &plies);
    records.made_from(laminate.definition, table);
    records.layup(
        "COMPOSITE_ASSEMBLY_TABLE",
        "COMPOSITE_ASSEMBLY_SEQUENCE_DEFINITION",
        composite.formation,
        &[laminate, core],
    );
    records.place(assembly.definition, laminate.definition);
    records.place(assembly.definition, composite.definition);
    let decoded = records.decode();

    assert_eq!(parts(&decoded), ["ASSEMBLY", "LAMINATE", "PANEL"]);
    assert_eq!(part(&decoded, "ASSEMBLY").occurrences.len(), 2);
}

#[test]
fn a_part_that_only_its_table_defines_keeps_its_shape_and_its_place() {
    let mut records = Records::new();
    let assembly = records.product("ASSEMBLY");
    let (_, formation) = records.bare_product("PANEL");
    let plies = records.plies();
    let table = records.ply_layup(formation, &plies);
    records.place(assembly.definition, table);
    let solid = records.solid(10.0);
    let shape = records.brep(&[solid]);
    records.shape(table, shape);
    let decoded = records.decode();

    assert_eq!(parts(&decoded), ["ASSEMBLY", "PANEL"]);
    assert_eq!(part(&decoded, "ASSEMBLY").occurrences.len(), 1);
    let panel = part(&decoded, "PANEL");
    assert_eq!(panel.kind, Some(ProductDefinitionKind::Part));
    assert_eq!(panel.bodies.len(), 1);
    assert_eq!(composite_losses(&decoded), 1);
}

#[test]
fn a_usage_outside_the_layup_that_no_root_reaches_is_unreadable() {
    let mut records = Records::new();
    records.composite_part("PART");
    let orphans = [records.product("A"), records.product("B")];
    let cycle = [
        records.uses(orphans[0].definition, orphans[1].definition),
        records.uses(orphans[1].definition, orphans[0].definition),
    ];
    let decoded = decode_inline(&records.text);

    assert_eq!(composite_losses(&decoded), 1);
    let errors = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.severity == Severity::Error)
        .map(|loss| loss.code.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        errors,
        cycle.map(|_| cadmpeg_ir::unknown::part::Cause::Unreadable.kind())
    );
}

#[test]
fn complex_styled_item_of_a_ply_is_withheld_with_its_shape() {
    let mut records = Records::new();
    let (composite, [ply, _]) = records.composite_part("PART");
    let solid = records.solid(10.0);
    let shape = records.brep(&[solid]);
    records.shape(composite.definition, shape);
    let ply_solid = records.solid(1.0);
    let ply_shape = records.brep(&[ply_solid]);
    records.shape(ply.definition, ply_shape);
    let style = records.add("PRESENTATION_STYLE_ASSIGNMENT(())");
    let styled = records.add(&format!(
        "(REPRESENTATION_ITEM('') STYLED_ITEM((#{style}),#{ply_solid}))"
    ));
    let source = format!(
        "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('test','2026-07-14T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;{}ENDSEC;END-ISO-10303-21;",
        records.text
    );
    crate::test_support::with_service_context(source.as_bytes(), |bytes, ctx| {
        let (exchange, _) = crate::parse::parse_inner(bytes, ctx).expect("parse");
        let composites = super::find(&exchange, ctx)
            .expect("find composites")
            .expect("composite layup");
        assert!(
            composites.withheld.contains(&styled),
            "complex STYLED_ITEM #{styled} should be withheld with #{ply_solid}"
        );
    });
}
