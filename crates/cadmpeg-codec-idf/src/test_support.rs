// SPDX-License-Identifier: Apache-2.0
//! Synthetic IDF 2.0 / 3.0 / 4.0 `.emn` and `.emp` fixtures for tests.

/// Full IDF 3.0 board file in `MM` units with:
/// - rounded board outline (straight segments + 90° arc) + rectangular cutout + circular cutout
/// - `.OTHER_OUTLINE`, `.ROUTE_OUTLINE`, `.PLACE_OUTLINE`, `.ROUTE_KEEPOUT`,
///   `.VIA_KEEPOUT`, `.PLACE_KEEPOUT`, `.PLACE_REGION`, `.NOTES`
/// - `.DRILLED_HOLES` (PTH & NPTH)
/// - `.PLACEMENT` (TOP rotated + Z offset, BOTTOM, FIXED, UNPLACED)
pub(crate) fn build_idf3_board_mm() -> Vec<u8> {
    concat!(
        "# Synthetic IDF 3.0 board fixture\n",
        ".HEADER\n",
        "BOARD_FILE 3.0 \"Synthetic ECAD 1.0\" 2026/01/15.10:30:00 1\n",
        "\"MAIN_CTRL_PCB\" MM\n",
        ".END_HEADER\n",
        ".BOARD_OUTLINE\n",
        "MCAD\n",
        "1.6\n",
        "# Outer boundary with one 90-deg rounded corner (radius 5 mm at (95, 5))\n",
        "0 0.0 0.0 0.0\n",
        "0 95.0 0.0 0.0\n",
        "0 100.0 5.0 90.0\n",
        "0 100.0 60.0 0.0\n",
        "0 0.0 60.0 0.0\n",
        "0 0.0 0.0 0.0\n",
        "# Rectangular cutout\n",
        "1 20.0 20.0 0.0\n",
        "1 20.0 30.0 0.0\n",
        "1 35.0 30.0 0.0\n",
        "1 35.0 20.0 0.0\n",
        "1 20.0 20.0 0.0\n",
        "# Circular cutout (center 70,30 radius 4)\n",
        "2 70.0 30.0 0.0\n",
        "2 74.0 30.0 360.0\n",
        ".END_BOARD_OUTLINE\n",
        ".OTHER_OUTLINE\n",
        "MCAD\n",
        "\"SHIELD_CAN\" 4.5 TOP\n",
        "0 40.0 10.0 0.0\n",
        "0 60.0 10.0 0.0\n",
        "0 60.0 25.0 0.0\n",
        "0 40.0 25.0 0.0\n",
        "0 40.0 10.0 0.0\n",
        ".END_OTHER_OUTLINE\n",
        ".ROUTE_OUTLINE\n",
        "ECAD\n",
        "ALL\n",
        "0 2.0 2.0 0.0\n",
        "0 98.0 2.0 0.0\n",
        "0 98.0 58.0 0.0\n",
        "0 2.0 58.0 0.0\n",
        "0 2.0 2.0 0.0\n",
        ".END_ROUTE_OUTLINE\n",
        ".PLACE_OUTLINE\n",
        "MCAD\n",
        "TOP 12.0\n",
        "0 5.0 5.0 0.0\n",
        "0 95.0 5.0 0.0\n",
        "0 95.0 55.0 0.0\n",
        "0 5.0 55.0 0.0\n",
        "0 5.0 5.0 0.0\n",
        ".END_PLACE_OUTLINE\n",
        ".ROUTE_KEEPOUT\n",
        "MCAD\n",
        "TOP\n",
        "0 0.0 0.0 0.0\n",
        "0 10.0 0.0 0.0\n",
        "0 10.0 10.0 0.0\n",
        "0 0.0 10.0 0.0\n",
        "0 0.0 0.0 0.0\n",
        ".END_ROUTE_KEEPOUT\n",
        ".VIA_KEEPOUT\n",
        "ECAD\n",
        "0 80.0 40.0 0.0\n",
        "0 90.0 40.0 0.0\n",
        "0 90.0 50.0 0.0\n",
        "0 80.0 50.0 0.0\n",
        "0 80.0 40.0 0.0\n",
        ".END_VIA_KEEPOUT\n",
        ".PLACE_KEEPOUT\n",
        "MCAD\n",
        "BOTH 0.0\n",
        "0 0.0 50.0 0.0\n",
        "0 10.0 50.0 0.0\n",
        "0 10.0 60.0 0.0\n",
        "0 0.0 60.0 0.0\n",
        "0 0.0 50.0 0.0\n",
        ".END_PLACE_KEEPOUT\n",
        ".PLACE_REGION\n",
        "ECAD\n",
        "TOP \"POWER_STAGE\"\n",
        "0 50.0 35.0 0.0\n",
        "0 75.0 35.0 0.0\n",
        "0 75.0 55.0 0.0\n",
        "0 50.0 55.0 0.0\n",
        "0 50.0 35.0 0.0\n",
        ".END_PLACE_REGION\n",
        ".DRILLED_HOLES\n",
        "3.2 5.0 5.0 NPTH BOARD MTG MCAD\n",
        "3.2 95.0 55.0 NPTH BOARD MTG MCAD\n",
        "0.8 50.0 20.0 PTH U1 PIN ECAD\n",
        "0.4 55.0 20.0 PTH BOARD VIA ECAD\n",
        ".END_DRILLED_HOLES\n",
        ".PLACEMENT\n",
        "\"QFP64\" \"MCU_100\" \"U1\"\n",
        "50.0 30.0 0.2 90.0 TOP MCAD\n",
        "\"R0603\" \"RES_10K\" \"R1\"\n",
        "15.0 45.0 0.0 0.0 TOP PLACED\n",
        "\"R0603\" \"RES_10K\" \"R2\"\n",
        "15.0 40.0 0.1 180.0 BOTTOM ECAD\n",
        "\"CONN_4P\" \"HDR_4\" \"J1\"\n",
        "85.0 10.0 0.0 0.0 TOP UNPLACED\n",
        ".END_PLACEMENT\n",
        ".NOTES\n",
        "10.0 5.0 2.0 12.0 \"REV A FABRICATION\"\n",
        ".END_NOTES\n",
    )
    .as_bytes()
    .to_vec()
}

/// IDF 2.0 board file in `THOU` units (no owner lines, 5-field placement poses,
/// 5-field drilled holes).
pub(crate) fn build_idf2_board_thou() -> Vec<u8> {
    concat!(
        ".HEADER\n",
        "BOARD_FILE 2.0 \"Legacy ECAD\" 99/06/01.08:00:00 2\n",
        "LEGACY_BRD THOU\n",
        ".END_HEADER\n",
        ".BOARD_OUTLINE\n",
        "62.0\n",
        "0 0.0 0.0 0.0\n",
        "0 2000.0 0.0 0.0\n",
        "0 2000.0 1000.0 0.0\n",
        "0 0.0 1000.0 0.0\n",
        "0 0.0 0.0 0.0\n",
        ".END_BOARD_OUTLINE\n",
        ".DRILLED_HOLES\n",
        "100.0 500.0 500.0 NPTH BOARD\n",
        ".END_DRILLED_HOLES\n",
        ".PLACEMENT\n",
        "DIP8 IC555 U1\n",
        "1000.0 500.0 45.0 TOP FIXED\n",
        ".END_PLACEMENT\n",
    )
    .as_bytes()
    .to_vec()
}

/// IDF 3.0 library file (`.emp`) with both `.ELECTRICAL` (`MM` + `PROP`) and
/// `.MECHANICAL` (`THOU`, circular profile) footprints.
pub(crate) fn build_idf3_library() -> Vec<u8> {
    concat!(
        ".HEADER\n",
        "LIBRARY_FILE 3.0 \"Synthetic ECAD 1.0\" 2026/01/15.10:30:00 1\n",
        ".END_HEADER\n",
        ".ELECTRICAL\n",
        "\"R0603\" \"RES_10K\" MM 0.45\n",
        "0 -0.8 -0.4 0.0\n",
        "0 0.8 -0.4 0.0\n",
        "0 0.8 0.4 0.0\n",
        "0 -0.8 0.4 0.0\n",
        "0 -0.8 -0.4 0.0\n",
        "PROP RESISTANCE \"10k\"\n",
        "PROP TOLERANCE \"1%\"\n",
        ".END_ELECTRICAL\n",
        ".MECHANICAL\n",
        "\"STANDOFF_M3\" \"STDF_6MM\" THOU 250.0\n",
        "0 0.0 0.0 0.0\n",
        "0 100.0 0.0 360.0\n",
        ".END_MECHANICAL\n",
    )
    .as_bytes()
    .to_vec()
}

/// IDF 2.0 library file in `TNM` units (`100_000 TNM = 1.0 mm`).
pub(crate) fn build_idf2_library_tnm() -> Vec<u8> {
    concat!(
        ".HEADER\n",
        "LIBRARY_FILE 2.0 \"MicroECAD\" 2001/05/12.09:00:00 1\n",
        ".END_HEADER\n",
        ".ELECTRICAL\n",
        "C0402 CAP_100N TNM 50000.0\n",
        "0 -50000.0 -25000.0 0.0\n",
        "0 50000.0 -25000.0 0.0\n",
        "0 50000.0 25000.0 0.0\n",
        "0 -50000.0 25000.0 0.0\n",
        "0 -50000.0 -25000.0 0.0\n",
        ".END_ELECTRICAL\n",
    )
    .as_bytes()
    .to_vec()
}

/// Minimal IDF 4.0 board file.
pub(crate) fn build_idf4_board() -> Vec<u8> {
    concat!(
        ".HEADER\n",
        "BOARD_FILE 4.0 \"IDF4 Author\" 2026/02/01.12:00:00 1\n",
        "\"V4_BOARD\" MM\n",
        ".END_HEADER\n",
        ".BOARD_OUTLINE\n",
        "MCAD\n",
        "2.0\n",
        "0 0.0 0.0 0.0\n",
        "0 50.0 0.0 0.0\n",
        "0 50.0 40.0 0.0\n",
        "0 0.0 40.0 0.0\n",
        "0 0.0 0.0 0.0\n",
        ".END_BOARD_OUTLINE\n",
    )
    .as_bytes()
    .to_vec()
}
