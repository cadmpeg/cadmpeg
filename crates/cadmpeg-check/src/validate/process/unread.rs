// SPDX-License-Identifier: Apache-2.0
//! A needed member is absent only on a process record marked `unstated`.

use cadmpeg_ir::process::settings::{Leads, LineTurn};
use cadmpeg_ir::process::stock::{StockRule, StockShape};
use cadmpeg_ir::process::technology::{ChamferCut, FinishingSteps, Tabs, Technology};
use cadmpeg_ir::process::Choice;
use cadmpeg_ir::report::check::Finding;

use cadmpeg_ir::queries::process::ProcessRecords;

pub(super) fn check_unread(records: &ProcessRecords<'_>, findings: &mut Vec<Finding>) {
    for setup in &records.ir.process.setups {
        let marked = setup.unstated.is_some();
        if let Some(Choice {
            value: Some(StockRule::Fixed { shape, .. }),
            ..
        }) = &setup.stock
        {
            check_shape(findings, setup.id.as_str(), marked, shape);
        }
    }
    for operation in &records.ir.process.operations {
        let id = operation.id.as_str();
        let marked = operation.unstated.is_some();
        check_technology(findings, id, marked, &operation.technology);
        check_leads(findings, id, marked, operation.leads.as_ref());
    }
    for preset in &records.ir.process.presets {
        check_technology(
            findings,
            preset.id.as_str(),
            preset.unstated.is_some(),
            &preset.technology,
        );
    }
}

fn check_shape(findings: &mut Vec<Finding>, id: &str, marked: bool, shape: &StockShape) {
    match shape {
        StockShape::Box { size } => {
            for side in size {
                if side.is_none() {
                    absent(findings, id, marked, "StockShape::Box.size");
                }
            }
        }
        StockShape::Cylinder { diameter, length } => {
            if diameter.is_none() {
                absent(findings, id, marked, "StockShape::Cylinder.diameter");
            }
            if length.is_none() {
                absent(findings, id, marked, "StockShape::Cylinder.length");
            }
        }
        StockShape::Tube {
            outer,
            inner,
            length,
        } => {
            if outer.is_none() {
                absent(findings, id, marked, "StockShape::Tube.outer");
            }
            if inner.is_none() {
                absent(findings, id, marked, "StockShape::Tube.inner");
            }
            if length.is_none() {
                absent(findings, id, marked, "StockShape::Tube.length");
            }
        }
    }
}

fn check_technology(findings: &mut Vec<Finding>, id: &str, marked: bool, technology: &Technology) {
    check_steps(findings, id, marked, technology.finishing_stepdown.as_ref());
    check_steps(findings, id, marked, technology.finishing_stepover.as_ref());
    if let Some(chamfer) = &technology.chamfer {
        check_chamfer(findings, id, marked, chamfer);
    }
    if let Some(tabs) = &technology.tabs {
        check_tabs(findings, id, marked, tabs);
    }
}

fn check_steps(
    findings: &mut Vec<Finding>,
    id: &str,
    marked: bool,
    steps: Option<&FinishingSteps>,
) {
    let Some(steps) = steps else {
        return;
    };
    if steps.count.is_none() {
        absent(findings, id, marked, "FinishingSteps.count");
    }
    if steps.step.is_none() {
        absent(findings, id, marked, "FinishingSteps.step");
    }
}

fn check_chamfer(findings: &mut Vec<Finding>, id: &str, marked: bool, chamfer: &ChamferCut) {
    if chamfer.width.is_none() {
        absent(findings, id, marked, "ChamferCut.width");
    }
    if chamfer.tip_offset.is_none() {
        absent(findings, id, marked, "ChamferCut.tip_offset");
    }
}

fn check_tabs(findings: &mut Vec<Finding>, id: &str, marked: bool, tabs: &Tabs) {
    if tabs.height.is_none() {
        absent(findings, id, marked, "Tabs.height");
    }
    if tabs.width.is_none() {
        absent(findings, id, marked, "Tabs.width");
    }
}

fn check_leads(findings: &mut Vec<Finding>, id: &str, marked: bool, leads: Option<&Leads>) {
    let Some(leads) = leads else {
        return;
    };
    for lead in leads.entry.iter().chain(leads.exit.iter()) {
        if matches!(
            &lead.line_turn,
            Some(Choice {
                value: Some(LineTurn::Angle { angle: None, .. }),
                ..
            })
        ) {
            absent(findings, id, marked, "LineTurn::Angle.angle");
        }
    }
}

fn absent(findings: &mut Vec<Finding>, entity: &str, marked: bool, operand: &str) {
    if marked {
        return;
    }
    super::error(
        findings,
        entity,
        cadmpeg_ir::rule!(
            "process.operand-absent-record-not-marked-unstated",
            "{operand} is absent and the record is not marked unstated"
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{assert_no_process_finding, process_findings};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::process::settings::{Lead, LeadAngleFrom, Leads, LineTurn};
    use cadmpeg_ir::process::stock::{
        BoxAlignment, BoxSide, StockPlacement, StockRule, StockShape,
    };
    use cadmpeg_ir::process::technology::{
        ChamferCut, FinishingSteps, TabPlacement, TabShape, Tabs,
    };
    use cadmpeg_ir::scalar::Length;
    use cadmpeg_ir::test_support::process::{constant, document, lit};
    use cadmpeg_ir::topology::Unstated;

    fn length(value: f64) -> Length {
        Length::new(value).unwrap()
    }

    fn aligned() -> StockPlacement {
        let side = BoxAlignment {
            side: Some(BoxSide::Center),
            offset: None,
        };
        StockPlacement::Aligned([side.clone(), side.clone(), side])
    }

    fn absent(ir: &CadIr, operand: &str) -> bool {
        process_findings(ir).iter().any(|finding| {
            finding.rule.as_str() == "process.operand-absent-record-not-marked-unstated"
                && finding.message.contains(operand)
        })
    }

    #[test]
    fn an_unread_stock_size_is_absent_only_on_a_marked_setup() {
        let mut ir = document();
        assert_no_process_finding(&ir);
        ir.process.tools[0].unstated = Some(Unstated::Members);
        assert_no_process_finding(&ir);

        ir.process.setups[0].stock = Some(constant(StockRule::Fixed {
            shape: StockShape::Box {
                size: [Some(lit(length(10.0))), None, Some(lit(length(20.0)))],
            },
            placement: aligned(),
        }));
        assert!(absent(&ir, "StockShape::Box.size"));
        ir.process.setups[0].unstated = Some(Unstated::Members);
        assert!(!absent(&ir, "StockShape::Box.size"));
        let json = ir.to_canonical_json().expect("JSON");
        assert_eq!(
            CadIr::from_json(&json).expect("CADIR").process.setups[0].stock,
            ir.process.setups[0].stock
        );

        ir.process.setups[0].unstated = None;
        ir.process.setups[0].stock = Some(constant(StockRule::Fixed {
            shape: StockShape::Cylinder {
                diameter: None,
                length: Some(lit(length(8.0))),
            },
            placement: aligned(),
        }));
        assert!(absent(&ir, "StockShape::Cylinder.diameter"));
        assert!(!absent(&ir, "StockShape::Cylinder.length"));
    }

    #[test]
    fn an_unread_technology_member_is_absent_only_on_a_marked_record() {
        let mut ir = document();
        ir.process.operations[2].technology.finishing_stepdown = Some(FinishingSteps {
            count: None,
            step: Some(lit(length(0.2))),
        });
        assert!(absent(&ir, "FinishingSteps.count"));
        ir.process.operations[2].unstated = Some(Unstated::Members);
        assert!(!absent(&ir, "FinishingSteps.count"));

        let mut ir = document();
        ir.process.presets[0].technology.chamfer = Some(ChamferCut {
            width: Some(lit(length(0.0))),
            tip_offset: None,
        });
        ir.process.presets[0].technology.tabs = Some(Tabs {
            height: None,
            width: Some(lit(length(1.0))),
            shape: constant(TabShape::Rectangular),
            placement: TabPlacement::PerContour(lit(2)),
        });
        assert!(absent(&ir, "ChamferCut.tip_offset"));
        assert!(absent(&ir, "Tabs.height"));
        ir.process.presets[0].unstated = Some(Unstated::Members);
        assert!(!process_findings(&ir).iter().any(|finding| {
            finding.rule.as_str() == "process.operand-absent-record-not-marked-unstated"
        }));
        let json = ir.to_canonical_json().expect("JSON");
        assert_eq!(
            CadIr::from_json(&json).expect("CADIR").process.presets[0].technology,
            ir.process.presets[0].technology
        );
    }

    #[test]
    fn an_unread_lead_angle_is_absent_only_on_a_marked_operation() {
        let turn = LineTurn::Angle {
            angle: None,
            from: Some(constant(LeadAngleFrom::Cut)),
            along: None,
        };
        let mut ir = document();
        ir.process.operations[2].leads = Some(Leads {
            entry: Some(Lead {
                enabled: None,
                arc_radius: None,
                arc_sweep: None,
                line_length: None,
                vertical_radius: None,
                line_turn: Some(constant(turn)),
                from_axis: None,
                helical: None,
            }),
            exit: None,
        });
        assert!(absent(&ir, "LineTurn::Angle.angle"));
        ir.process.operations[2].unstated = Some(Unstated::Members);
        assert!(!absent(&ir, "LineTurn::Angle.angle"));
    }
}
