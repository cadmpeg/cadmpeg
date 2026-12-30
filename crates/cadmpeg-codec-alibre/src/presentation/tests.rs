// SPDX-License-Identifier: Apache-2.0
use super::{read, Settings};
use crate::part21::Part21;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::topology::Color;

const CONFIGURATION: &str = "#1=DESIGNPARTCONFIGURATION('Config<1>',0,0,2,3225,1,1,-1,(),(),($),(-1973791,0,-13158601,0,0,0,0),(),'',());";
const FACE: &str = "#12=INTEGERVALUEPAIR('Face Color',-1973791);";

fn part(records: &str) -> Part21 {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let text = format!(
        "DATA;
#2=DESIGNPART('',(),(),$,$,$,$,(),0,$,2,2,1,1,(),(),(),$,$,(),$,$,0,0,0,.F.,(#1),#1,3,$);
#10=PROFILE((#11,#12,#13));
#11=BOOLEANVALUEPAIR('Show Leading Zero',.F.);
#13=FONTDESCRIPTIONPAIR('Dimension Text Font',#14);
#14=FONTDESCRIPTION('Arial',12.,$,.U.);
{records}
ENDSEC;"
    );
    crate::part21::parse(&ctx, text.as_bytes()).unwrap()
}

fn settings(configuration: &str, face: &str, more: &str) -> Settings {
    read(&part(&format!("{configuration}\n{face}\n{more}")))
}

#[test]
fn each_settings_entity_is_retained_once_with_its_text() {
    let read = settings(
        CONFIGURATION,
        FACE,
        "#15=PRODUCTVERSION('PRODUCTVERSION 1');
#16=PROFILE((#11));
#17=DESIGNDIMENSION($,#18,#19,$);
#18=LINEARDIMENSION(0.5,(MEASURE('it''s'),#14));
#19=PLANE('',$);",
    );
    assert!(read.note().is_none(), "{:?}", read.unmapped);
    let texts: Vec<_> = read
        .records
        .iter()
        .map(|(id, text)| (*id, text.as_str()))
        .collect();
    assert_eq!(
        texts,
        [
            (1, "DESIGNPARTCONFIGURATION('Config<1>',0,0,2,3225,1,1,-1,(),(),($),(-1973791,0,-13158601,0,0,0,0),(),'',())"),
            (10, "PROFILE((#11,#12,#13))"),
            (11, "BOOLEANVALUEPAIR('Show Leading Zero',.F.)"),
            (12, "INTEGERVALUEPAIR('Face Color',-1973791)"),
            (13, "FONTDESCRIPTIONPAIR('Dimension Text Font',#14)"),
            (14, "FONTDESCRIPTION('Arial',12.0,$,.U.)"),
            (15, "PRODUCTVERSION('PRODUCTVERSION 1')"),
            (16, "PROFILE((#11))"),
            (17, "DESIGNDIMENSION($,#18,#19,$)"),
            (18, "LINEARDIMENSION(0.5,(MEASURE('it''s'),#14))"),
        ]
    );
}

#[test]
fn a_pair_that_repeats_a_component_path_is_left_out() {
    for name in ["constituents\\", "__ConstituentMinorVersions\\"] {
        let face = format!("#12=STRINGVALUEPAIR('{name}<Repository/>:/p/asm_box|1','1');");
        let read = settings(CONFIGURATION, &face, "");
        assert!(!read.records.contains_key(&12), "{name}");
        assert!(read.note().is_none(), "{name}");
    }
}

#[test]
fn a_color_that_profile_and_configuration_state_is_the_part_color() {
    let gray = 225.0 / 255.0;
    assert_eq!(
        settings(CONFIGURATION, FACE, "").face_color,
        Color::new(gray, gray, gray, 1.0)
    );
}

#[test]
fn a_color_that_is_not_settled_gives_no_part_color_and_a_note() {
    let clear = "2147483647";
    for (what, configuration, face) in [
        (
            "configuration differs",
            CONFIGURATION.replacen("-1973791", "-1973792", 1),
            FACE.to_owned(),
        ),
        (
            "no configuration color",
            CONFIGURATION.replacen("-1973791,0,-13158601,0,0,0,0", "", 1),
            FACE.to_owned(),
        ),
        (
            "not opaque",
            CONFIGURATION.replacen("-1973791", clear, 1),
            FACE.replacen("-1973791", clear, 1),
        ),
        (
            "beyond four bytes",
            CONFIGURATION.replacen("-1973791", "4294967295", 1),
            FACE.replacen("-1973791", "4294967295", 1),
        ),
    ] {
        let read = settings(&configuration, &face, "");
        assert_eq!(read.face_color, None, "{what}");
        assert_eq!(read.unmapped.len(), 1, "{what}: {:?}", read.unmapped);
    }
}

#[test]
fn a_profile_with_no_face_color_gives_no_part_color_and_no_note() {
    let read = settings(
        CONFIGURATION,
        "#12=INTEGERVALUEPAIR('Edge Color',-1973791);",
        "",
    );
    assert_eq!(read.face_color, None);
    assert!(read.note().is_none());
}

#[test]
fn an_unread_pair_a_repeated_pair_and_configuration_content_are_noted() {
    for (what, configuration, face, more) in [
        (
            "no value",
            CONFIGURATION,
            "#12=INTEGERVALUEPAIR('Density');",
            "",
        ),
        (
            "no pair",
            CONFIGURATION,
            "#12=INTEGERVALUE('Density',1);",
            "",
        ),
        (
            "repeated name",
            CONFIGURATION,
            "#12=BOOLEANVALUEPAIR('Show Leading Zero',.T.);",
            "",
        ),
        (
            "second configuration",
            CONFIGURATION,
            FACE,
            "#20=DESIGNPARTCONFIGURATION('Alt',1,0,2,3225,2,1,-1,(),(),($),(-1973791));",
        ),
        (
            "filled list",
            "#1=DESIGNPARTCONFIGURATION('Config<1>',0,0,2,3225,1,1,-1,(),(#11),($),(-1973791));",
            FACE,
            "",
        ),
    ] {
        let read = settings(configuration, face, more);
        assert_eq!(read.unmapped.len(), 1, "{what}: {:?}", read.unmapped);
        assert!(read.note().is_some(), "{what}");
    }
}

#[test]
fn a_document_with_no_settings_states_none() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let part = crate::part21::parse(&ctx, b"DATA; #1=PLANE('',$); ENDSEC;").unwrap();
    let read = read(&part);
    assert!(read.records.is_empty());
    assert!(read.note().is_none());
}
