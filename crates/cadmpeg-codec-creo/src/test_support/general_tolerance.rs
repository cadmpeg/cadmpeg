// SPDX-License-Identifier: Apache-2.0
//! Synthetic `tol_default_ptr` records.

/// 0, 0.1, 0.01, 0.001, then three zeros.
pub(crate) const TEXT_LINEAR: &str = "$0,3FB999999999999A,3F847AE147AE147B,3F50624DD2F1A9FC,3*0";
/// 0, then 0.5 six times.
pub(crate) const TEXT_ANGULAR: &str = "$0,6*3FE";
/// The values of [`TEXT_LINEAR`].
pub(crate) const BINARY_LINEAR: &[u8] = b"\xf8\x07\x18\x00\x0c\x9a\x0a\x07\x18\xe5";
/// The null tables pointer of a binary record.
pub(crate) const BINARY_NULL_TABLES: &[u8] = b"\xe0\x00iso_tol_tbls_ptr\0\xe1";

/// The cells of ISO 2768-1 table 1 as stored text: the limits of each range,
/// then the deviations of classes f, m, c, and v.
const ISO_CELLS: [[&str; 8]; 5] = [
    [
        "3FE,4008",
        "4008,4018",
        "4018,403E",
        "403E,405E",
        "405E,4079",
        "4079,408F4",
        "408F4,409F4",
        "409F4,40AF4",
    ],
    [
        "3FA9R,BFA9R",
        "3FA9R,BFA9R",
        "3FB9R,BFB9R",
        "3FC3R,BFC3R",
        "3FC9R,BFC9R",
        "3FD3R,BFD3R",
        "3FE,BFE",
        "0,0",
    ],
    [
        "3FB9R,BFB9R",
        "3FB9R,BFB9R",
        "3FC9R,BFC9R",
        "3FD3R,BFD3R",
        "3FE,BFE",
        "3FE9R,BFE9R",
        "3FF3R,BFF3R",
        "4,C",
    ],
    [
        "3FC9R,BFC9R",
        "3FD3R,BFD3R",
        "3FE,BFE",
        "3FE9R,BFE9R",
        "3FF3R,BFF3R",
        "4,C",
        "4008,C008",
        "401,C01",
    ],
    [
        "0,0",
        "3FE,BFE",
        "3FF,BFF",
        "3FF8,BFF8",
        "4004,C004",
        "401,C01",
        "4018,C018",
        "402,C02",
    ],
];

/// The field `standard`.
pub(crate) fn text_standard(value: &str) -> String {
    format!("@standard 6 1\n2 6 {value}\n")
}

/// The field `iso_tol_tbls_ptr` with class `class` in force. `cell` replaces
/// the first cell of class m.
pub(crate) fn text_tables(class: i32, cell: Option<&str>) -> String {
    let mut rows =
        format!("@iso_tol_tbls_ptr 7 0\n2 7 ->\n@class 8 1\n3 8 {class}\n@p_general 9 0\n");
    if class == -1 {
        return rows + "3 9 NULL\n";
    }
    rows.push_str(
        "3 9 ->\n@unit 10 1\n4 10 11\n@range_unit 11 1\n4 11 11\n@class 12 0\n\
         4 12 [5]\n@class_array 13 0\n@tbl_entr 14 2\n",
    );
    let mut table = ISO_CELLS;
    if let Some(cell) = cell {
        table[2][0] = cell;
    }
    for row in table {
        rows.push_str("5 12 \n6 13 [8]\n");
        for pair in row {
            rows.push_str("7 13 \n8 14 [2]\n$");
            rows.push_str(pair);
            rows.push('\n');
        }
    }
    rows
}

/// The object `Solid` of a text model, which owns a record that ends with the
/// rows `rest`.
pub(crate) fn text_record(linear: &str, angular: &str, rest: &str) -> String {
    format!(
        "@Solid 1 0\n0 1 ->\n@tol_default_ptr 2 0\n1 2 ->\n@type 3 1\n2 3 10\n\
         @value 4 2\n2 4 [7]\n{linear}\n@ang_value 5 2\n2 5 [7]\n{angular}\n{rest}"
    )
}

/// A record of a binary model, with the framing byte or bytes `framing` after
/// its header, and the bytes `tables` after its standard.
pub(crate) fn binary_record(framing: &[u8], linear: &[u8], standard: u8, tables: &[u8]) -> Vec<u8> {
    let mut bytes = b"\xe0\x00tol_default_ptr\0".to_vec();
    bytes.extend_from_slice(framing);
    bytes.extend_from_slice(b"\xe3\xe0\x01type\0\x0a\xe0\x02value\0");
    bytes.extend_from_slice(linear);
    bytes.extend_from_slice(b"\xe0\x02ang_value\0\xf8\x07\x18\x0e\xe7\x05");
    bytes.extend_from_slice(b"\xe0\x01lin_digits\0\xf8\x07\xf6\xe7\x06");
    bytes.extend_from_slice(b"\xe0\x01ang_digits\0\xf8\x07\x00\xe7\x06");
    bytes.extend_from_slice(b"\xe0\x01standard\0");
    bytes.push(standard);
    bytes.extend_from_slice(tables);
    bytes
}
