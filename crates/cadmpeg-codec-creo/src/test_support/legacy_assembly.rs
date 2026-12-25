// SPDX-License-Identifier: Apache-2.0
//! Synthetic legacy ASCII assemblies and compressed legacy bodies.

use std::fmt::Write as _;

use super::nine_bit_codes;

const HEADER: &str = "#UGC:2 ASSEMBLY 1\n#-END_OF_UGC_HEADER\n";
/// An outer object that names a dependency of the assembly.
const OBJECT: &str = "#P_OBJECT 6\n@P_object 50 0\n@depend 51 0\n@model_name 52 10\n\
0 50 ->\n1 51 ->\n2 52 DEPENDENCY\n#END_OF_P_OBJECT\n#Pro/ENGINEER  TM  Version H-01-21\n";

const DECLARATIONS: &str = "@Sld_BasicData 40 0\n@model_name 41 10\n@Sld_Features 1 0\n\
@first_feat_ptr 2 0\n@next_feat_ptr 3 0\n@id 4 1\n@indep_attributes 5 1\n@feat_type_ptr 6 0\n\
@type 7 1\n@place_rec_ptr 8 0\n@local_sys 9 2\n@dat_ptr(comp_data) 10 0\n@model_ptr 11 0\n\
@object_type 12 1\n@name 13 10\n@placed_flag 14 1\n@principal_sys_units 15 10\n\
0 15 millimeter Newton Second (mmNs)\n0 40 ->\n1 41 FRAME\n";

/// The stored matrix of a child turned a quarter turn about z, x along y, at
/// `(2, 3, 4)`.
pub(crate) const QUARTER_TURN: &str = "$0,BFF,0,3FF,0,0,0,0,3FF,4,4008,401";
/// The stored matrix of a child that its assembly does not move.
pub(crate) const IDENTITY: &str = "$3FF,0,0,0,3FF,0,0,0,3FF,0,0,0";

/// One component feature as the record that the file stores.
#[derive(Clone, Copy)]
pub(crate) struct Component<'a> {
    pub(crate) id: i32,
    pub(crate) attributes: i32,
    pub(crate) kind: i32,
    pub(crate) name: &'a str,
    pub(crate) placed: i32,
    pub(crate) frame: &'a str,
}

impl Component<'static> {
    /// An active part `BRACKET` at the assembly origin.
    pub(crate) const BRACKET: Self = Component {
        id: 5,
        attributes: 1,
        kind: 2,
        name: "BRACKET",
        placed: 1,
        frame: IDENTITY,
    };
}

impl Component<'_> {
    fn text(self, node: u32) -> String {
        let Component {
            id,
            attributes,
            kind,
            name,
            placed,
            frame,
        } = self;
        format!(
            "1 {node} ->\n2 4 {id}\n2 5 {attributes}\n2 6 ->\n3 7 1000\n2 8 ->\n3 9 [4][3]\n\
             {frame}\n2 10 ->\n3 11 \n4 12 {kind}\n4 13 {name}\n3 14 {placed}\n"
        )
    }
}

/// The text of the model `FRAME`: one datum feature, then `components`.
pub(crate) fn body(components: &[Component<'_>]) -> String {
    let mut text = format!("{DECLARATIONS}0 1 ->\n1 2 ->\n2 4 1\n2 5 1\n2 6 ->\n3 7 923\n");
    for component in components {
        text.push_str(&component.text(3));
    }
    text
}

/// An assembly file that stores `body` as plain text.
pub(crate) fn plain(body: &str) -> Vec<u8> {
    format!("{HEADER}{OBJECT}{body}#END_OF_UGC\n").into_bytes()
}

/// The same file with one compressed stream after the banner line.
pub(crate) fn monolithic(body: &str) -> Vec<u8> {
    let mut bytes = format!("{HEADER}{OBJECT}").into_bytes();
    bytes.extend(compress(format!("{body}#END_OF_UGC\n").as_bytes()));
    bytes
}

/// An assembly file whose directory lists the stored bytes of `sections`.
pub(crate) fn sectioned(sections: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let directory = |offsets: &[usize]| {
        let mut text = format!("@Toc 1 0\n0 1 ->\n@entry 2 10\n1 2 [{}]\n", sections.len());
        for ((name, stored), offset) in sections.iter().zip(offsets) {
            let row = format!("2 2 {name} {offset:08x} {:08x} 0 1", stored.len());
            writeln!(text, "{row:#<60}").expect("write to a string");
        }
        text
    };
    let head = format!("{HEADER}{OBJECT}");
    let banner = head.rfind("#Pro/ENGINEER").expect("banner line");
    let mut offset = head.len() - banner + directory(&vec![0; sections.len()]).len();
    let offsets = sections
        .iter()
        .map(|(_, stored)| {
            let start = offset;
            offset += stored.len();
            start
        })
        .collect::<Vec<_>>();
    let mut bytes = (head + &directory(&offsets)).into_bytes();
    for (_, stored) in sections {
        bytes.extend_from_slice(stored);
    }
    bytes.extend_from_slice(b"#END_OF_UGC\n");
    bytes
}

/// A block-mode `compress` stream of literal codes, which clears its
/// dictionary before the code width grows.
pub(crate) fn compress(payload: &[u8]) -> Vec<u8> {
    const CLEAR: u16 = 256;
    let mut stream = vec![0x1f, 0x9d, 0x90];
    let mut chunks = payload.chunks(200).peekable();
    while let Some(chunk) = chunks.next() {
        let mut codes = chunk.iter().copied().map(u16::from).collect::<Vec<_>>();
        if chunks.peek().is_some() {
            codes.push(CLEAR);
            // A code group holds eight codes, and a clear code ends its group.
            codes.resize(codes.len().next_multiple_of(8), 0);
        }
        stream.extend(nine_bit_codes(&codes));
    }
    stream
}
