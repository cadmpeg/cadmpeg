// SPDX-License-Identifier: Apache-2.0
//! Part 21 print-control and nesting tests.

#![allow(clippy::default_trait_access)]

#[test]
fn parser_allows_print_controls_only_outside_anchor_and_reference_sections() {
    let source = b"ISO-10303-\n21;\\N\\HEADER;FILE_DESCRIPTION(('te\\N\\st'),'2;1');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#\n1=ITEM();ENDSEC;END-ISO-10303-21;";
    crate::test_support::with_service_context(source, crate::parse::parse_inner)
        .expect("print controls outside restricted sections");

    for (section, references) in [
        (b"ANCHOR;\\N\\<a>=1;ENDSEC;".as_slice(), 0),
        // An entry that states its own number starts a statement of its own.
        (b"REFERENCE;\\N\\#1=<a>;ENDSEC;".as_slice(), 1),
    ] {
        let source = [
            b"ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'4;2');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;".as_slice(),
            section,
            b"END-ISO-10303-21;".as_slice(),
        ]
        .concat();
        let (exchange, _) =
            crate::test_support::with_service_context(&source, crate::parse::parse_inner)
                .expect("a restricted print control costs its statement");
        assert!(exchange.anchors().is_empty());
        assert_eq!(exchange.references().len(), references);
        let [statement] = exchange.given_up() else {
            panic!("one given-up entry");
        };
        assert!(matches!(
            &statement.cause,
            crate::parse::GiveUpCause::Syntax(message)
                if message.contains("print control directive")
        ));
    }
}
