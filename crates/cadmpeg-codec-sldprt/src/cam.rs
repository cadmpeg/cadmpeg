// SPDX-License-Identifier: Apache-2.0

mod records;

use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::loss::SldprtLossCode;

/// The classes a member declares that hold a setup frame.
const SETUP_FRAME_CLASSES: &[&str] = &["MWOpSetupOrigin", "MWOpSetupAxis"];
/// The classes a member declares that hold post data.
const POST_CLASSES: &[&str] = &["MWPost"];
/// The classes a member declares that hold tool data.
const TOOL_CLASSES: &[&str] = &[
    "MWActiveToolSet",
    "MWToolStation",
    "MWTool",
    "MWTlMillc",
    "MWTlCenterDrill",
    "MWTlDrills",
    "MWTlBores",
    "MWTlCounterSink",
    "MWTlFaceMill",
    "MWTlProbeTool",
    "MWTlBarrelc",
];
/// The classes a member declares that hold operations.
const OPERATION_CLASSES: &[&str] = &[
    "MWFaceMillOp",
    "MWMillRoughOp",
    "MWMillFinishOp",
    "MWCenterDrillOp",
    "MWDrillOp",
];
/// The classes a member declares that hold toolpaths.
const TOOLPATH_CLASSES: &[&str] = &["MWToolPath"];
/// The classes a member declares whose records the decoder reads.
const READ_CLASSES: &[&str] = &[
    "MWSetup",
    "MWWorkpieceOffset",
    "MWBoundingBoxGeometry",
    "MWMachine",
    "MWBaseMachine",
    "MWConfiguration",
    "CToolCribStruct",
    "CMillcStruct",
];

/// The charge for one CAM member, naming what its payload leaves native.
fn member_loss(name: &str, bytes: &[u8]) -> Option<LossNote> {
    let unread = match name {
        "ThirdPty/GSSLCAMWorksPDM" => {
            "the member states a product version and a build stamp and no CAM record, so both remain native"
                .to_owned()
        }
        "ThirdPty/GSSLMachineWorks" if records::declared(bytes, "MWSetup").is_some() => {
            "the owner objects and classes that no reader covers remain native".to_owned()
        }
        "ThirdPty/GSSLMachineWorks" => match records::box_bounds(bytes) {
            Some(bounds) => format!(
                "the member states no setup record, so its workpiece box in metres {bounds:?} and its machine remain native"
            ),
            None => {
                "the member states no setup record, so its workpiece and machine remain native"
                    .to_owned()
            }
        },
        _ => return None,
    };
    Some(
        SldprtLossCode::CamMemberUnsupported
            .note(format!("{name}: {} payload bytes; {unread}", bytes.len())),
    )
}

pub(crate) fn losses(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<Vec<LossNote>, cadmpeg_core::CodecError> {
    let mut losses = Vec::new();
    for section in scan.sections() {
        let Some(name) = section.name() else {
            continue;
        };
        let bytes = section.payload();
        losses.extend(member_loss(name, bytes));
        if name != "ThirdPty/GSSLMachineWorks" {
            continue;
        }
        notes_for_unread_records(bytes, &mut losses);
        if let Some(record) = records::declared(bytes, "CMillcStruct") {
            let schema = record.schema;
            let mut read = Vec::new();
            if let Some((selector, values)) = records::mill_dimensions(ctx, bytes)? {
                read.push(format!(
                    "its prefix holds selector {selector} and three positive lengths in metres {values:?}"
                ));
            }
            if let Some((selectors, values)) = records::mill_tail(ctx, bytes)? {
                read.push(format!(
                    "its continuation holds selectors {selectors:?} and four finite scalars {values:?}"
                ));
            }
            if !read.is_empty() {
                losses.push(SldprtLossCode::CamToolsNative.note(format!(
                    "CMillcStruct schema {schema}: {}; field roles, repeated tools, corner radius, and station assignments remain unresolved",
                    read.join("; ")
                )));
            }
        }
        if let Some((identity, crib_name)) = records::crib(ctx, bytes)? {
            losses.push(SldprtLossCode::CamCribNative.note(format!(
                "CToolCribStruct identity {identity}, name {crib_name}; the tools the crib holds are unread"
            )));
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
    if records::declared(bytes, "MWSetup").is_none() {
        return Ok(());
    }
    let mut machine = None;
    if records::declared(bytes, "MWMachine").is_some() {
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
        SETUP_FRAME_CLASSES,
        "the evaluated placement of the setup frame and the rotation about its axis are unread",
    );
    append_unread_classes(
        bytes,
        notes,
        SldprtLossCode::CamPostNative,
        POST_CLASSES,
        "the post-processor path and two label strings stay native because the member states no NC program that carries a post; the record's two selector words are unread",
    );
    append_unread_classes(
        bytes,
        notes,
        SldprtLossCode::CamToolsNative,
        TOOL_CLASSES,
        "tool membership, the tool and station numbers, and the cutter class are unread",
    );
    append_unread_classes(
        bytes,
        notes,
        SldprtLossCode::CamOperationsNative,
        OPERATION_CLASSES,
        "operation order and tool references are unread",
    );
    append_unread_classes(
        bytes,
        notes,
        SldprtLossCode::CamToolpathsNative,
        TOOLPATH_CLASSES,
        "toolpath record count, byte extent, and motions are unread",
    );
    let again: Vec<_> = SETUP_FRAME_CLASSES
        .iter()
        .chain(POST_CLASSES)
        .chain(TOOL_CLASSES)
        .chain(OPERATION_CLASSES)
        .chain(TOOLPATH_CLASSES)
        .chain(READ_CLASSES)
        .copied()
        .filter(|class| records::declares_twice(bytes, class))
        .collect();
    if !again.is_empty() {
        notes.push(SldprtLossCode::CamClassAnchorAssumed.note(format!(
            "CAM declares {} more than once, so a declaration selects one record of the class; the other objects of the class are unread",
            again.join(", ")
        )));
    }
}

fn append_unread_classes(
    bytes: &[u8],
    notes: &mut Vec<LossNote>,
    code: SldprtLossCode,
    classes: &[&str],
    unread: &str,
) {
    let declared: Vec<_> = classes
        .iter()
        .copied()
        .filter(|class| records::declared(bytes, class).is_some())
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
    fn exact_cam_members_report_what_they_leave_native() {
        let version = member_loss("ThirdPty/GSSLCAMWorksPDM", &[0; 284]).expect("version note");
        assert!(version.message.contains("product version"));
        assert!(version.message.contains("no CAM record"));
        let archive = member_loss("ThirdPty/GSSLMachineWorks", &[0; 60]).expect("archive note");
        assert!(archive.message.contains("no setup record"));
    }

    #[test]
    fn a_member_that_states_a_setup_names_its_other_classes() {
        let mut bytes = declaration("MWSetup", 5, &[0; 8]);
        bytes.extend(declaration("MWPost", 5, &[0; 8]));
        let note = member_loss("ThirdPty/GSSLMachineWorks", &bytes).expect("archive note");
        assert!(note.message.contains("owner objects and classes"));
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
            bytes.extend(declaration(name, schema, &[]));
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
    fn native_post_note_names_the_class_and_the_unread_fields() {
        let mut bytes = declaration("MWPost", 5, &[]);
        bytes.extend(b"private-selector-path");
        let mut notes = Vec::new();
        super::notes_for_unread_records(&bytes, &mut notes);
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0],
            super::SldprtLossCode::CamPostNative.note(
                "CAM declared classes: MWPost; the post-processor path and two label strings stay native because the member states no NC program that carries a post; the record's two selector words are unread",
            ),
        );
    }

    #[test]
    fn a_declaration_selects_its_class_whatever_schema_it_stores() {
        for (name, expected) in [
            (
                "MWOpSetupOrigin",
                super::SldprtLossCode::CamSetupFrameNative,
            ),
            ("MWPost", super::SldprtLossCode::CamPostNative),
        ] {
            for schema in [1_u16, 4, 5, 6, 40] {
                let mut notes = Vec::new();
                super::notes_for_unread_records(&declaration(name, schema, &[]), &mut notes);
                assert_eq!(notes.len(), 1, "{name} schema {schema}");
                assert_eq!(notes[0].code, expected.note("").code);
            }
        }
    }

    #[test]
    fn tool_classes_are_reported_by_name_with_the_unread_parameters() {
        for name in ["MWActiveToolSet", "MWToolStation", "MWTool"] {
            for schema in [2_u16, 3, 8, 12, 13, 18] {
                let mut notes = Vec::new();
                super::notes_for_unread_records(&declaration(name, schema, &[]), &mut notes);
                assert_eq!(notes.len(), 1, "{name} schema {schema}");
                assert_eq!(
                    notes[0],
                    super::SldprtLossCode::CamToolsNative.note(format!(
                        "CAM declared classes: {name}; tool membership, the tool and station numbers, and the cutter class are unread"
                    )),
                );
            }
        }
    }

    #[test]
    fn a_class_declared_twice_reports_the_anchor_assumption() {
        let mut bytes = declaration("MWPost", 5, &[]);
        bytes.extend(declaration("MWPost", 5, &[]));
        let mut notes = Vec::new();
        super::notes_for_unread_records(&bytes, &mut notes);
        assert_eq!(notes.len(), 2);
        assert_eq!(
            notes[1],
            super::SldprtLossCode::CamClassAnchorAssumed.note(
                "CAM declares MWPost more than once, so a declaration selects one record of the class; the other objects of the class are unread",
            ),
        );
    }

    #[test]
    fn other_members_have_no_cam_loss() {
        for name in [
            "ThirdPty",
            "ThirdPty/GSSLMachineWorksNote",
            "ThirdPty/GSSLMach",
        ] {
            assert!(member_loss(name, &[0; 284]).is_none());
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
