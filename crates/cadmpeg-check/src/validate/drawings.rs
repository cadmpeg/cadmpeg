// SPDX-License-Identifier: Apache-2.0
//! Drawing structure (part 10): a link names a record of the kind it asks
//! for, and listings and derivations do not cycle. That every named record
//! exists is the registry's check of typed references.

use super::record_finding;
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, Placed};
use cadmpeg_ir::ids::DrawingId;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

use std::collections::BTreeSet;

use cadmpeg_core::graph::keyed_cycles;

pub(super) fn check_drawings(ids: &ModelIndex<'_>, findings: &mut Vec<Finding>) {
    let ir = ids.ir();
    if ir.model.drawings.is_empty() {
        return;
    }
    let cyclic = keyed_cycles(ir.model.drawings.iter().map(|drawing| {
        let named = drawing.listed().into_iter().chain(drawing.derivation_of());
        (drawing.id.as_str(), named.map(DrawingId::as_str))
    }));
    let cyclic: BTreeSet<&str> = cyclic.members().collect();
    for drawing in &ir.model.drawings {
        let id = drawing.id.as_str();
        for asset in &drawing.assets {
            if ids.assets(asset.as_str(), StandardIndex).is_none() {
                super::record_missing(
                    findings,
                    Check::ReferentialIntegrity,
                    id,
                    asset.as_str(),
                    cadmpeg_ir::rule!(
                        "drawings.asset-unresolved",
                        "drawing asset {asset} names no asset"
                    ),
                );
            }
        }
        let mut error = |message: cadmpeg_ir::report::check::Ruled<'_>| {
            record_finding(
                findings,
                Check::ReferentialIntegrity,
                Severity::Error,
                Some(id),
                message,
            );
        };
        let accepts = |named: &DrawingId, accepts: fn(&Drawing) -> bool| {
            ids.drawings(named.as_str(), StandardIndex)
                .is_some_and(accepts)
        };
        let lists = |items: &[Placed], listed: fn(&Drawing) -> bool| {
            items.iter().all(|item| accepts(&item.drawing, listed))
        };
        for key in super::shared_option_keys(&drawing.native_options, &drawing.source_settings) {
            error(cadmpeg_ir::rule!(
                "drawings.key-both-native-options-source-settings",
                "key {key:?} is in both native_options and source_settings of one record"
            ));
        }
        if cyclic.contains(id) {
            error(cadmpeg_ir::rule!(
                "drawings.listing-or-derivation-cycle",
                "drawing listings or derivations form a cycle"
            ));
        }
        for target in drawing.shows() {
            if matches!(target.entity, PmiTarget::ViewElement { .. }) {
                error(cadmpeg_ir::rule!(
                    "drawings.shows-view-element",
                    "a drawing shows an element of a view"
                ));
            }
        }
        match &drawing.definition {
            DrawingDefinition::Set(set) => {
                if !set
                    .sheets
                    .iter()
                    .all(|sheet| accepts(&sheet.sheet, Drawing::accepts_sheet))
                {
                    error(cadmpeg_ir::rule!(
                        "drawings.set-names-no-sheet",
                        "a drawing set lists a record that is no sheet"
                    ));
                }
            }
            DrawingDefinition::Sheet(sheet) => {
                if let Some(template) = &sheet.template {
                    if !accepts(template, Drawing::accepts_template) {
                        error(cadmpeg_ir::rule!(
                            "drawings.template-names-no-template",
                            "sheet template names no template"
                        ));
                    }
                    let sized =
                        ids.drawings(template.as_str(), StandardIndex)
                            .is_some_and(|record| {
                                matches!(
                                    &record.definition,
                                    DrawingDefinition::Template(template) if template.size.is_some()
                                )
                            });
                    if sized && sheet.size.is_some() {
                        error(cadmpeg_ir::rule!(
                            "drawings.size-of-sheet-and-template",
                            "sheet states a size and names a template that states one"
                        ));
                    }
                }
                if !lists(&sheet.items, Drawing::accepts_listing) {
                    error(cadmpeg_ir::rule!(
                        "drawings.sheet-item-kind",
                        "sheet item names no view, group, or clip"
                    ));
                }
            }
            DrawingDefinition::Template(template) => {
                let names = template
                    .fields
                    .iter()
                    .map(|field| field.name.as_str())
                    .collect::<BTreeSet<_>>();
                if names.len() != template.fields.len() {
                    error(cadmpeg_ir::rule!(
                        "drawings.template-field-name-repeats",
                        "template field name repeats"
                    ));
                }
                if template
                    .geometry
                    .as_ref()
                    .is_some_and(|geometry| !geometry.is_valid())
                {
                    error(cadmpeg_ir::rule!(
                        "drawings.template-geometry-invalid",
                        "template geometry is invalid"
                    ));
                }
                let texts = template
                    .geometry
                    .iter()
                    .flat_map(|geometry| &geometry.texts);
                if texts
                    .filter_map(|text| text.field.as_ref())
                    .any(|field| !names.contains(field.as_str()))
                {
                    error(cadmpeg_ir::rule!(
                        "drawings.template-text-names-no-field",
                        "template text names no field of the template"
                    ));
                }
            }
            DrawingDefinition::View(view) => {
                if drawing
                    .derivation_of()
                    .is_some_and(|parent| !accepts(parent, Drawing::accepts_view))
                {
                    error(cadmpeg_ir::rule!(
                        "drawings.derivation-names-no-view",
                        "view derivation names no view"
                    ));
                }
                if view.has_parallel_axes() {
                    error(cadmpeg_ir::rule!(
                        "drawings.view-axes-parallel",
                        "view direction and x direction are parallel"
                    ));
                }
                if view.curves.iter().any(|curve| !curve.is_valid()) {
                    error(cadmpeg_ir::rule!(
                        "drawings.curve-invalid",
                        "view curve is invalid"
                    ));
                }
            }
            DrawingDefinition::ProjectionGroup(group) => {
                if !lists(&group.items, Drawing::accepts_view) {
                    error(cadmpeg_ir::rule!(
                        "drawings.group-item-kind",
                        "projection group item names no view"
                    ));
                }
                if group
                    .anchor
                    .as_ref()
                    .is_some_and(|anchor| !group.items.iter().any(|item| &item.drawing == anchor))
                {
                    error(cadmpeg_ir::rule!(
                        "drawings.anchor-not-an-item",
                        "projection group anchor is not one of its items"
                    ));
                }
            }
            DrawingDefinition::Clip(clip) => {
                if !lists(&clip.items, Drawing::accepts_listing) {
                    error(cadmpeg_ir::rule!(
                        "drawings.clip-item-kind",
                        "clip item names no view, group, or clip"
                    ));
                }
            }
            DrawingDefinition::Native { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::check_drawings;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::drawings::{
        Clip, Drawing, DrawingCurve, DrawingCurveGeometry, DrawingDefinition, DrawingSet, Placed,
        ProjectionGroup, SetSheet, Sheet, SheetSize, Template, TemplateGeometry, View,
        ViewDerivation,
    };
    use cadmpeg_ir::ids::DrawingId;
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_ir::scalar::{FiniteVector, NonzeroVector, UnitVector2};

    fn drawing_id(name: &str) -> DrawingId {
        DrawingId::mint(format!("test:model:drawing#{name}")).unwrap()
    }

    fn drawing(name: &str, definition: DrawingDefinition) -> Drawing {
        Drawing::new(drawing_id(name), definition)
    }

    fn view() -> DrawingDefinition {
        DrawingDefinition::View(Box::default())
    }

    fn flagged(ir: &CadIr) -> Vec<String> {
        let mut findings = Vec::new();
        let ids = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        check_drawings(&ids, &mut findings);
        findings
            .into_iter()
            .map(|finding| finding.entity.unwrap_or_default())
            .collect()
    }

    fn listing(names: &[&str]) -> Vec<Placed> {
        names
            .iter()
            .map(|name| Placed::new(drawing_id(name)))
            .collect()
    }

    fn sheet(items: &[&str]) -> DrawingDefinition {
        DrawingDefinition::Sheet(Sheet {
            items: listing(items),
            ..Sheet::default()
        })
    }

    fn group(items: &[&str], anchor: Option<&str>) -> DrawingDefinition {
        DrawingDefinition::ProjectionGroup(ProjectionGroup {
            items: listing(items),
            anchor: anchor.map(drawing_id),
            ..ProjectionGroup::default()
        })
    }

    fn clip(items: &[&str]) -> DrawingDefinition {
        DrawingDefinition::Clip(Clip {
            items: listing(items),
            ..Clip::new()
        })
    }

    fn projected(of: &str) -> DrawingDefinition {
        DrawingDefinition::View(Box::new(View {
            derivation: Some(ViewDerivation::Projected {
                of: Some(drawing_id(of)),
            }),
            ..View::default()
        }))
    }

    fn native() -> DrawingDefinition {
        DrawingDefinition::Native { native_type: None }
    }

    fn flagged_beside(first: DrawingDefinition) -> Vec<String> {
        let mut ir = CadIr::empty();
        ir.model.drawings = vec![
            drawing("first", first),
            drawing("page", sheet(&[])),
            drawing("border", DrawingDefinition::Template(Template::default())),
            drawing("view", view()),
            drawing("other", view()),
            drawing("group", group(&["other"], None)),
            drawing("clip", clip(&[])),
            drawing("unread", native()),
        ];
        flagged(&ir)
            .iter()
            .map(|id| id.rsplit('#').next().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn each_list_takes_the_kinds_it_places_and_a_record_of_unread_kind() {
        for legal in [
            sheet(&["view", "group", "clip", "unread"]),
            group(&["view", "other", "unread"], Some("view")),
            clip(&["view", "group", "clip", "unread"]),
            projected("view"),
            projected("unread"),
            DrawingDefinition::Set(DrawingSet {
                sheets: ["page", "unread"]
                    .map(|name| SetSheet::new(drawing_id(name)))
                    .to_vec(),
                ..DrawingSet::default()
            }),
        ] {
            assert!(flagged_beside(legal.clone()).is_empty(), "{legal:?}");
        }
        for illegal in [
            sheet(&["page"]),
            sheet(&["border"]),
            sheet(&["missing"]),
            group(&["group"], None),
            group(&["view"], Some("other")),
            clip(&["page"]),
            projected("page"),
            DrawingDefinition::Set(DrawingSet {
                sheets: vec![SetSheet::new(drawing_id("view"))],
                ..DrawingSet::default()
            }),
            DrawingDefinition::Sheet(Sheet {
                template: Some(drawing_id("view")),
                ..Sheet::default()
            }),
        ] {
            assert_eq!(flagged_beside(illegal.clone()), ["first"], "{illegal:?}");
        }
    }

    #[test]
    fn the_first_radius_of_an_ellipse_is_its_greater_one() {
        let ellipse = |radii: [f64; 2]| DrawingCurveGeometry::Ellipse {
            center: FiniteVector::new([0.0, 0.0]).unwrap(),
            major: UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: radii.map(|radius| PositiveLength::new(radius).unwrap()),
            range: None,
        };
        let view = |radii| {
            DrawingDefinition::View(Box::new(View {
                curves: vec![DrawingCurve::new(ellipse(radii))],
                ..View::default()
            }))
        };
        let template = |radii| {
            DrawingDefinition::Template(Template {
                geometry: Some(TemplateGeometry {
                    curves: vec![ellipse(radii)],
                    ..TemplateGeometry::new()
                }),
                ..Template::default()
            })
        };
        for legal in [view([2.0, 1.0]), view([2.0, 2.0]), template([2.0, 1.0])] {
            assert!(flagged_beside(legal.clone()).is_empty(), "{legal:?}");
        }
        for illegal in [view([1.0, 2.0]), template([1.0, 2.0])] {
            assert_eq!(flagged_beside(illegal.clone()), ["first"], "{illegal:?}");
        }
    }

    #[test]
    fn a_view_listed_twice_is_two_positions() {
        assert!(flagged_beside(sheet(&["view", "view"])).is_empty());
    }

    #[test]
    fn listings_and_derivations_do_not_cycle() {
        let mut ir = CadIr::empty();
        ir.model.drawings = vec![
            drawing("front", projected("top")),
            drawing("top", projected("front")),
        ];
        assert_eq!(flagged(&ir).len(), 2);
        ir.model.drawings = vec![drawing("a", clip(&["b"])), drawing("b", clip(&["a"]))];
        assert_eq!(flagged(&ir).len(), 2);
        ir.model.drawings = vec![drawing("a", clip(&["b"])), drawing("b", clip(&[]))];
        assert!(flagged(&ir).is_empty());
    }

    #[test]
    fn the_directions_of_a_view_are_not_parallel() {
        let facing = |x: [f64; 3]| {
            DrawingDefinition::View(Box::new(View {
                direction: NonzeroVector::new([0.0, 0.0, 2.0e200]),
                x_direction: NonzeroVector::new(x),
                ..View::default()
            }))
        };
        assert!(flagged_beside(facing([1.0, 0.0, 5.0])).is_empty());
        assert_eq!(flagged_beside(facing([0.0, 0.0, -3.0])), ["first"]);
    }

    #[test]
    fn a_view_shows_no_view_element() {
        assert_eq!(
            flagged_beside(DrawingDefinition::View(Box::new(View {
                shows: vec![cadmpeg_ir::references::InstanceTarget::new(
                    cadmpeg_ir::pmi::PmiTarget::ViewElement {
                        view: drawing_id("view"),
                        element: None,
                    }
                )],
                ..View::default()
            }))),
            ["first"]
        );
    }

    #[test]
    fn an_asset_of_a_drawing_names_an_asset() {
        let mut ir = CadIr::empty();
        let mut stated = drawing("view", view());
        stated.assets = vec![cadmpeg_ir::assets::AssetId::mint("test:model:drawing#view").unwrap()];
        ir.model.drawings = vec![stated];
        assert_eq!(flagged(&ir), ["test:model:drawing#view"]);
    }

    #[test]
    fn an_absent_drawing_asset_is_reported_once_in_full_validation() {
        let mut ir = CadIr::empty();
        let mut stated = drawing("view", view());
        let missing = cadmpeg_ir::assets::AssetId::mint("test:model:asset#missing").unwrap();
        stated.assets = vec![missing.clone()];
        ir.model.drawings = vec![stated];
        let report = crate::validate::validate_neutral(&ir).expect("validate");
        let errors: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| {
                finding.check == cadmpeg_ir::report::check::Check::ReferentialIntegrity
                    && finding.entity.as_deref() == Some("test:model:drawing#view")
            })
            .collect();
        assert_eq!(errors.len(), 1, "{errors:#?}");
        assert!(
            errors[0].message.contains(missing.as_str()),
            "expected missing id in {:?}",
            errors[0].message
        );
    }

    #[test]
    fn a_sheet_that_names_a_sized_template_states_no_size() {
        let size = Some(SheetSize {
            width: PositiveLength::new(210.0).unwrap(),
            height: PositiveLength::new(297.0).unwrap(),
        });
        let mut ir = CadIr::empty();
        let page = |size| {
            DrawingDefinition::Sheet(Sheet {
                template: Some(drawing_id("border")),
                size,
                ..Sheet::default()
            })
        };
        let border = |size| {
            DrawingDefinition::Template(Template {
                size,
                ..Template::default()
            })
        };
        for (sheet, template, flags) in [
            (size, size, 1),
            (None, size, 0),
            (size, None, 0),
            (None, None, 0),
        ] {
            ir.model.drawings = vec![
                drawing("page", page(sheet)),
                drawing("border", border(template)),
            ];
            assert_eq!(flagged(&ir).len(), flags);
        }
    }

    #[test]
    fn a_template_text_names_a_field_of_its_template() {
        let template = |shown: Option<&str>| {
            DrawingDefinition::Template(Template {
                fields: vec![cadmpeg_ir::drawings::TitleBlockField {
                    name: cadmpeg_core::nonblank_literal!("Title"),
                    value: "Bracket".to_owned(),
                }],
                geometry: Some(TemplateGeometry {
                    texts: vec![cadmpeg_ir::drawings::TemplateText {
                        field: shown.map(|name| {
                            cadmpeg_core::text::NonBlankString::new(name.to_owned()).unwrap()
                        }),
                        ..cadmpeg_ir::drawings::TemplateText::new(
                            "Bracket".to_owned(),
                            FiniteVector::new([1.0, 2.0]).unwrap(),
                        )
                    }],
                    ..TemplateGeometry::new()
                }),
                ..Template::default()
            })
        };
        assert!(flagged_beside(template(None)).is_empty());
        assert!(flagged_beside(template(Some("Title"))).is_empty());
        assert_eq!(flagged_beside(template(Some("Author"))), ["first"]);
    }

    #[test]
    fn a_template_field_name_occurs_once_and_a_curve_is_an_arc_of_its_circle() {
        let field = || cadmpeg_ir::drawings::TitleBlockField {
            name: cadmpeg_core::nonblank_literal!("Title"),
            value: String::new(),
        };
        let template = |fields| {
            DrawingDefinition::Template(Template {
                fields,
                ..Template::default()
            })
        };
        assert!(flagged_beside(template(vec![field()])).is_empty());
        assert_eq!(flagged_beside(template(vec![field(), field()])), ["first"]);
        let arc = |middle: [f64; 2]| {
            let curve = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "geometry": {"kind": "arc", "center": [0, 0], "radius": 1,
                    "start": [1, 0], "middle": middle, "end": [-1, 0]}
            }))
            .unwrap();
            DrawingDefinition::View(Box::new(View {
                curves: vec![curve],
                ..View::default()
            }))
        };
        assert!(flagged_beside(arc([0.0, 1.0])).is_empty());
        assert_eq!(flagged_beside(arc([0.0, 2.0])), ["first"]);
    }
}
