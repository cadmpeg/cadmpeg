// SPDX-License-Identifier: Apache-2.0
//! Content detection for standalone Open CASCADE `BRep` (`.brep`, `.brp`) files.

use cadmpeg_brep::detect_header;
use cadmpeg_ir::codec::Confidence;

pub(crate) fn confidence(prefix: &[u8]) -> Confidence {
    if detect_header(prefix).is_some() {
        Confidence::High
    } else {
        Confidence::No
    }
}

#[cfg(test)]
mod tests {
    use super::confidence;
    use cadmpeg_ir::codec::Confidence;

    #[test]
    fn recognizes_text_and_binary_occt_brep_headers() {
        for sample in [
            b"DBRep_DrawableShape\n\nCASCADE Topology V1, (c) Matra-Datavision\nLocations 0\n"
                .as_slice(),
            b"DBRep_DrawableShape\r\n\r\nCASCADE Topology V2, (c) Matra-Datavision\r\nLocations 0\r\n",
            b"DBRep_DrawableShape\n\nCASCADE Topology V3, (c) Open Cascade\nLocations 0\n",
            b"\nCASCADE Topology V1, (c) Matra-Datavision\nLocations 0\n",
            b"\nOpen CASCADE Topology V1 (c)\nLocations 0\n",
            b"\nOpen CASCADE Topology V2 (c)\nLocations 0\n",
            b"\nOpen CASCADE Topology V3 (c)\nLocations 0\n",
            b"\nOpen CASCADE Topology V4 (c)\nLocations 0\n",
        ] {
            assert_eq!(confidence(sample), Confidence::High);
        }
    }

    #[test]
    fn rejects_non_brep_and_ambiguous_text() {
        for sample in [
            b"".as_slice(),
            b"ISO-10303-21;\nHEADER;\n",
            b"DBRep_DrawableShape\nnot a topology header\n",
            b"DBRep_DrawableShapeXCASCADE Topology V1, (c) Matra-Datavision\n",
            b"note: CASCADE Topology V1, (c) Matra-Datavision\n",
            b"Open CASCADE Topology V0 (c)\n",
            b"Open CASCADE Topology V5 (c)\n",
            b"Open CASCADE Topology V3X\n",
        ] {
            assert_eq!(confidence(sample), Confidence::No);
        }
    }
}
