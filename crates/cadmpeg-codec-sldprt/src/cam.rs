// SPDX-License-Identifier: Apache-2.0

mod records;

use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::loss::SldprtLossCode;

fn member_loss(name: Option<&str>, size: usize) -> Option<LossNote> {
    let name = name?;
    matches!(
        name,
        "ThirdPty/GSSLMachineWorks" | "ThirdPty/GSSLCAMWorksPDM"
    )
    .then(|| {
        SldprtLossCode::CamMemberUnsupported.note(format!(
            "{name}: {size} payload bytes; CAM fields outside supported prefixes remain unread"
        ))
    })
}

pub(crate) fn losses(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<Vec<LossNote>, cadmpeg_core::CodecError> {
    let mut losses: Vec<_> = scan.sections()
        .filter_map(|section| {
            let bytes = section.payload();
            if section.name() == Some("ThirdPty/GSSLMachineWorks") {
                if let Some(bounds) = records::box_bounds(bytes) {
                    return Some(SldprtLossCode::CamMemberUnsupported.note(format!(
                        "GSSLMachineWorks stock bounds in metres: {bounds:?}; CAM fields outside supported prefixes remain unread"
                    )));
                }
            }
            member_loss(section.name(), bytes.len())
        })
        .collect();
    for section in scan.sections() {
        if section.name() == Some("ThirdPty/GSSLMachineWorks") {
            let bytes = section.payload();
            notes_for_unread_records(bytes, &mut losses);
            if let Some((selector, values)) = records::mill_dimensions(ctx, bytes)? {
                losses.push(SldprtLossCode::CamToolsNative.note(format!(
                    "CMillcStruct schema 15 first declared prefix: selector {selector}, candidate diameter, flute length, overall length in metres {values:?}; field roles, repeated tools, corner radius, and station assignments remain unresolved"
                )));
            }
            if let Some((selectors, values)) = records::mill_tail(ctx, bytes)? {
                losses.push(SldprtLossCode::CamToolsNative.note(format!(
                    "CMillcStruct schema 15 first declared continuation: selectors {selectors:?}, finite scalars {values:?}; field roles and corner-radius interpretation remain unresolved"
                )));
            }
            if let Some((identity, name)) = records::crib(ctx, section.payload())? {
                losses.push(SldprtLossCode::CamCribNative.note(format!(
                    "CToolCribStruct identity {identity}, name {name}; membership is unread"
                )));
            }
        }
    }
    Ok(losses)
}

pub(crate) fn transfer(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    ir: &mut cadmpeg_ir::document::CadIr,
) -> Result<Vec<LossNote>, cadmpeg_core::CodecError> {
    let mut notes = Vec::new();
    for section in scan.sections() {
        if section.name() == Some("ThirdPty/GSSLMachineWorks") {
            transfer_member(ctx, section.ordinal(), section.payload(), ir, &mut notes)?;
        }
    }
    Ok(notes)
}

fn transfer_member(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ordinal: usize,
    bytes: &[u8],
    ir: &mut cadmpeg_ir::document::CadIr,
    notes: &mut Vec<LossNote>,
) -> Result<(), cadmpeg_core::CodecError> {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ids::{MachineId, SetupId};
    use cadmpeg_ir::process::setup::Setup;
    use cadmpeg_ir::process::stock::{BoxOffsets, StockRule, Wcs};
    use cadmpeg_ir::process::Choice;
    use cadmpeg_ir::scalar::Length;
    if records::declared_body(bytes, "MWSetup", 5).is_none() {
        return Ok(());
    }
    let mut machine = None;
    if records::declared_body(bytes, "MWMachine", 5).is_some() {
        let name = records::machine_label(ctx, bytes)?;
        let id = MachineId::mint(format!("sldprt:process:machine#{ordinal}")).map_err(|error| {
            cadmpeg_core::CodecError::malformed(format_args!("CAM machine identity: {error}"))
        })?;
        ctx.charge_entities(1, "admit SLDPRT CAM machine")?;
        notes.push(if name.is_some() {
            SldprtLossCode::CamMachineSelectionAssumed.note(
                "CAM setup selects the first declared machine; selection references and tool assignments remain unread",
            )
        } else {
            SldprtLossCode::CamMachineSelectionAssumed.note(format!(
                "CAM setup selects the first declared machine; its name is unread because no label was found in {}; selection references and tool assignments remain unread",
                records::label_declarations(bytes).join(", ")
            ))
        });
        ir.process
            .machines
            .push(cadmpeg_ir::process::tool::Machine {
                id: id.clone(),
                name,
                job: None,
                vendor: None,
                model: None,
                control: None,
                linear_axes: None,
                rotary_axes: None,
                pockets: Vec::new(),
            });
        machine = Some(id);
    }

    let stock = match records::stock_offsets(bytes) {
        Some(offsets) => {
            let dimensions =
                offsets.map(|value| Length::new(value * 1000.).map(Dimension::Literal));
            if dimensions.iter().any(Option::is_none) {
                notes.push(SldprtLossCode::CamStockValueUnsupported.note(format!(
                    "CAM stock offsets in metres {offsets:?} exceed the model's length range"
                )));
                return Ok(());
            }
            Some(Choice {
                value: Some(StockRule::Relative(BoxOffsets {
                    low: [
                        dimensions[1].clone(),
                        dimensions[3].clone(),
                        dimensions[5].clone(),
                    ],
                    high: [
                        dimensions[0].clone(),
                        dimensions[2].clone(),
                        dimensions[4].clone(),
                    ],
                    corner: None,
                })),
                parameters: std::collections::BTreeSet::new(),
            })
        }
        None => {
            notes.push(SldprtLossCode::CamStockRecordUnread.note(
                "CAM setup declares MWSetup schema 5 but its MWWorkpieceOffset schema 1 record is absent, cut short, or not finite; the stock offsets remain unread",
            ));
            None
        }
    };
    let has_stock = stock.is_some();
    ctx.charge_entities(1, "admit SLDPRT CAM setup")?;
    ir.process.setups.push(Setup {
        id: SetupId::mint(format!("sldprt:process:setup#{ordinal}")).map_err(|error| {
            cadmpeg_core::CodecError::malformed(format_args!("CAM setup identity: {error}"))
        })?,
        scope: crate::decode::root_definition_id(),
        name: None,
        job: None,
        axes: None,
        steps: Vec::new(),
        workpieces: Vec::new(),
        fixtures: None,
        stock,
        wcs: Wcs {
            orientation: None,
            origin: None,
            placement: None,
        },
        work_offsets: Vec::new(),
        machine,
        unstated: Some(cadmpeg_ir::topology::Unstated::Members),
        native_ref: None,
    });
    if has_stock {
        notes.push(SldprtLossCode::CamStockSideOrderAssumed.note(
            "CAM side offsets use +x, -x, +y, -y order; setup frame and members remain unread",
        ));
    }
    Ok(())
}

fn notes_for_unread_records(bytes: &[u8], notes: &mut Vec<LossNote>) {
    append_unread_classes(
        bytes,
        notes,
        SldprtLossCode::CamSetupFrameNative,
        &[("MWOpSetupOrigin", 6), ("MWOpSetupAxis", 4)],
        "evaluated setup placement, frame rotation, and setup references are unread",
    );
    append_unread_classes(
        bytes,
        notes,
        SldprtLossCode::CamPostNative,
        &[("MWPost", 5)],
        "post selector and machine or program references are unread",
    );
    append_unread_classes(
        bytes,
        notes,
        SldprtLossCode::CamToolsNative,
        &[
            ("MWActiveToolSet", 3),
            ("MWToolStation", 18),
            ("MWTool", 13),
            ("MWTlMillc", 2),
            ("MWTlCenterDrill", 1),
            ("MWTlDrills", 2),
            ("MWTlBores", 2),
            ("MWTlCounterSink", 1),
            ("MWTlFaceMill", 1),
            ("MWTlProbeTool", 1),
            ("MWTlBarrelc", 1),
        ],
        "tool membership, dimensions, and NC numbers are unread",
    );
    append_unread_classes(
        bytes,
        notes,
        SldprtLossCode::CamOperationsNative,
        &[
            ("MWFaceMillOp", 1),
            ("MWMillRoughOp", 4),
            ("MWMillFinishOp", 5),
            ("MWCenterDrillOp", 1),
            ("MWDrillOp", 3),
        ],
        "operation order and tool references are unread",
    );
    append_unread_classes(
        bytes,
        notes,
        SldprtLossCode::CamToolpathsNative,
        &[("MWToolPath", 11)],
        "toolpath record count, byte extent, and motions are unread",
    );
    if [
        ("MWSetup", 5),
        ("MWBoundingBoxGeometry", 1),
        ("CToolCribStruct", 4),
    ]
    .iter()
    .any(|(class, schema)| records::declared_body(bytes, class, *schema).is_some())
    {
        notes.push(SldprtLossCode::CamClassAnchorAssumed.note(
            "CAM records use class-declaration anchors; object references, repeated instances, and setup frames are unread",
        ));
    }
}

fn append_unread_classes(
    bytes: &[u8],
    notes: &mut Vec<LossNote>,
    code: SldprtLossCode,
    classes: &[(&str, u16)],
    unread: &str,
) {
    let declared: Vec<_> = classes
        .iter()
        .filter_map(|(name, schema)| records::declared_body(bytes, name, *schema).map(|_| *name))
        .collect();
    if !declared.is_empty() {
        notes.push(code.note(format!(
            "CAM declared classes: {}; {unread}",
            declared.join(", ")
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::member_loss;

    #[test]
    fn exact_cam_members_report_unread_fields() {
        for name in ["ThirdPty/GSSLMachineWorks", "ThirdPty/GSSLCAMWorksPDM"] {
            assert!(member_loss(Some(name), 0).is_some());
            assert!(member_loss(Some(name), 284).is_some());
        }
    }

    #[test]
    fn unread_process_classes_have_distinct_losses() {
        let mut bytes = Vec::new();
        for (name, schema) in [
            ("MWOpSetupOrigin", 6_u16),
            ("MWOpSetupAxis", 4),
            ("MWPost", 5),
            ("MWTlMillc", 2),
            ("MWFaceMillOp", 1),
            ("MWToolPath", 11),
        ] {
            bytes.extend(u16::MAX.to_le_bytes());
            bytes.extend(schema.to_le_bytes());
            bytes.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
            bytes.extend(name.as_bytes());
        }
        let mut notes = Vec::new();
        super::notes_for_unread_records(&bytes, &mut notes);
        let expected = [
            super::SldprtLossCode::CamSetupFrameNative,
            super::SldprtLossCode::CamPostNative,
            super::SldprtLossCode::CamToolsNative,
            super::SldprtLossCode::CamOperationsNative,
            super::SldprtLossCode::CamToolpathsNative,
        ];
        assert_eq!(notes.len(), expected.len());
        for (note, code) in notes.iter().zip(expected) {
            assert_eq!(note.code, code.note("").code);
        }
    }

    #[test]
    fn native_post_note_contains_only_the_class_and_unread_field_names() {
        let name = "MWPost";
        let mut bytes = u16::MAX.to_le_bytes().to_vec();
        bytes.extend(5_u16.to_le_bytes());
        bytes.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
        bytes.extend(name.as_bytes());
        bytes.extend(b"private-selector-path");
        let mut notes = Vec::new();
        super::notes_for_unread_records(&bytes, &mut notes);
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0],
            super::SldprtLossCode::CamPostNative.note(
                "CAM declared classes: MWPost; post selector and machine or program references are unread",
            ),
        );
    }

    #[test]
    fn unsupported_frame_and_post_schemas_do_not_select_known_readings() {
        for (name, schema) in [
            ("MWOpSetupOrigin", 7_u16),
            ("MWOpSetupAxis", 5),
            ("MWPost", 6),
        ] {
            let mut bytes = u16::MAX.to_le_bytes().to_vec();
            bytes.extend(schema.to_le_bytes());
            bytes.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
            bytes.extend(name.as_bytes());
            let mut notes = Vec::new();
            super::notes_for_unread_records(&bytes, &mut notes);
            assert!(notes.is_empty());
        }
    }

    #[test]
    fn tool_membership_classes_report_unread_parameters_without_a_cutter_declaration() {
        for (name, schema) in [
            ("MWActiveToolSet", 3_u16),
            ("MWToolStation", 18),
            ("MWTool", 13),
        ] {
            let mut bytes = u16::MAX.to_le_bytes().to_vec();
            bytes.extend(schema.to_le_bytes());
            bytes.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
            bytes.extend(name.as_bytes());
            let mut notes = Vec::new();
            super::notes_for_unread_records(&bytes, &mut notes);
            assert_eq!(notes.len(), 1);
            assert_eq!(
                notes[0],
                super::SldprtLossCode::CamToolsNative.note(format!(
                    "CAM declared classes: {name}; tool membership, dimensions, and NC numbers are unread"
                )),
            );
            bytes[2..4].copy_from_slice(&(schema + 1).to_le_bytes());
            notes.clear();
            super::notes_for_unread_records(&bytes, &mut notes);
            assert!(notes.is_empty());
        }
    }

    #[test]
    fn other_members_have_no_cam_loss() {
        for name in [
            None,
            Some("ThirdPty"),
            Some("ThirdPty/GSSLMachineWorksNote"),
        ] {
            assert!(member_loss(name, 284).is_none());
        }
    }

    fn declaration(name: &str, schema: u16, body: &[u8]) -> Vec<u8> {
        let mut bytes = u16::MAX.to_le_bytes().to_vec();
        bytes.extend(schema.to_le_bytes());
        bytes.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
        bytes.extend(name.as_bytes());
        bytes.extend(body);
        bytes
    }

    fn transfer_bytes(
        bytes: &[u8],
    ) -> (
        cadmpeg_ir::document::CadIr,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    ) {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let arena = DecodeArena::new();
        let policy = DecodePolicy::desktop();
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let mut notes = Vec::new();
        super::transfer_member(&ctx, 0, bytes, &mut ir, &mut notes).unwrap();
        (ir, notes)
    }

    #[test]
    fn setup_without_a_workpiece_offset_record_is_kept_with_no_stock() {
        let bytes = declaration("MWSetup", 5, &[0; 8]);
        let (ir, notes) = transfer_bytes(&bytes);
        assert_eq!(ir.process.setups.len(), 1);
        assert!(ir.process.setups[0].stock.is_none());
        let codes: Vec<_> = notes.iter().map(|note| note.code.clone()).collect();
        assert_eq!(
            codes,
            [super::SldprtLossCode::CamStockRecordUnread.note("").code]
        );
        assert!(notes[0].message.contains("MWWorkpieceOffset"));

        let mut cut = bytes;
        cut.extend(declaration("MWWorkpieceOffset", 1, &[0; 20]));
        let (ir, notes) = transfer_bytes(&cut);
        assert_eq!(ir.process.setups.len(), 1);
        assert!(ir.process.setups[0].stock.is_none());
        assert_eq!(notes.len(), 1);
    }

    #[test]
    fn machine_label_past_the_window_keeps_the_machine_without_a_name() {
        let mut body = vec![0; 40];
        body.extend([0xff, 0xfe, 0xff, 4]);
        for unit in "Mill".encode_utf16() {
            body.extend(unit.to_le_bytes());
        }
        let mut bytes = declaration("MWSetup", 5, &[0; 8]);
        bytes.extend(declaration("MWMachine", 5, &[0; 8]));
        bytes.extend(declaration("MWBaseMachine", 8, &body));
        let (ir, notes) = transfer_bytes(&bytes);
        assert_eq!(ir.process.machines.len(), 1);
        assert!(ir.process.machines[0].name.is_none());
        assert_eq!(
            ir.process.setups[0].machine,
            Some(ir.process.machines[0].id.clone())
        );
        let selection = notes
            .iter()
            .find(|note| {
                note.code
                    == super::SldprtLossCode::CamMachineSelectionAssumed
                        .note("")
                        .code
            })
            .expect("selection loss");
        assert!(selection.message.contains("MWBaseMachine"));
    }
}
