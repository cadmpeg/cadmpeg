# NIST MBE PMI specimens

This directory contains 16 CAD models and 2 PMI-definition spreadsheets from the NIST Model-Based Engineering (MBE) Product and Manufacturing Information (PMI) Validation and Conformance Testing system. The CAD models test semantic PMI and native container decoding, and the spreadsheets list the expected PMI annotations for each test case.

The subset selects CTC and FTC CAD files, one NX assembly from the MTC archive, and the CTC and FTC definition workbooks. It excludes the STC files, the remaining CTC, FTC, and MTC archive members, and all drawing PDFs. The NX MTC assembly references component and fastener parts that are not present in this directory.

Every CAD file here is listed in [`corpus/manifest.toml`](../manifest.toml) and must pass `cadmpeg check`. Run `cargo test -p cadmpeg --test integration corpus_manifest` to verify the manifest entries and checks.

## License and publisher disclaimer

The National Institute of Standards and Technology (NIST) authored all 18 files. They are U.S. government works in the public domain under 17 U.S.C. §105. In [`corpus/manifest.toml`](../manifest.toml), each CAD file carries `license = "LicenseRef-NIST-PD"` and `author = "National Institute of Standards and Technology"`.

The publisher `README.txt` files in the NIST archives contain the following disclaimer and usage terms, reproduced verbatim:

> This test system (test cases, CAD models, model verification and validation results) was developed at the National Institute of Standards and Technology by employees of the Federal Government in the course of their official duties. Pursuant to Title 17 Section 105 of the United States Code this test system is not subject to copyright protection and is in the public domain. NIST assumes no responsibility for the components of the test system for use by other parties and makes no guarantees, expressed or implied, about their quality, reliability, or any other characteristic. https://www.nist.gov/disclaimer
>
> The test cases are not intended to represent best practice in how to apply GD&T to a part. Simpler GD&T strategies could have been used. The test cases are intended to exercise valid presentations of GD&T defined in the ASME Y14 standards.
>
> The test cases and CAD models can be used without any restrictions. Their use in other software or hardware products does not imply a recommendation or endorsement by NIST of those products.
>
> We would appreciate acknowledgement if any of the test cases and CAD models are used. However, the use of the NIST logo is not allowed.

Additional publisher terms appear on the [NIST open license](https://www.nist.gov/open/license) and [NIST disclaimer](https://www.nist.gov/disclaimer) pages.

## Provenance and archives

All 18 files were downloaded on 2026-10-30 from the NIST document pages listed below. Every file in this directory except this `README.md` is an unmodified copy of a member from one of these archives.

| Archive | Document page | Zip file | Zip SHA-256 |
| --- | --- | --- | --- |
| CTC definitions | [NIST CTC test case definitions](https://www.nist.gov/document/nist-ctc-test-case-definitions) | [`NIST_MBE_PMI_CTC_Definitions.zip`](https://www.nist.gov/system/files/documents/noindex/2022/07/19/NIST_MBE_PMI_CTC_Definitions.zip) | `79ebc74d99eb05c0d23de1c1d8730651fa2a24def56f647bac21dd439ec40690` |
| FTC definitions | [NIST FTC test case definitions](https://www.nist.gov/document/nist-ftc-test-case-definitions) | [`NIST_MBE_PMI_FTC_Definitions.zip`](https://www.nist.gov/system/files/documents/noindex/2022/07/19/NIST_MBE_PMI_FTC_Definitions.zip) | `3762211e6c5e6c75055f56366abe59c43d5824468fb313d7818ba8ee6b777c15` |
| Native FTC and CTC CAD | [NIST FTC and CTC PMI CAD models](https://www.nist.gov/document/nist-ftc-ctc-pmi-cad-models) | [`NIST-FTC-CTC-PMI-CAD-models.zip`](https://www.nist.gov/system/files/documents/noindex/2024/05/07/NIST-FTC-CTC-PMI-CAD-models.zip) | `17e14dbf207f447f16e0182a7eda5254ee19afff591dd409b8b510103dd05d10` |
| STEP AP203 and AP242 | [NIST PMI STEP files](https://www.nist.gov/document/nist-pmi-step-files) | [`NIST-PMI-STEP-Files.zip`](https://www.nist.gov/system/files/documents/noindex/2024/06/19/NIST-PMI-STEP-Files.zip) | `8fa78429e6d8d9b0d7681d223b6aa9ec98c3772185c55b1a0e3679b21c181911` |
| MTC assembly | [NIST CAD models MTC assembly](https://www.nist.gov/document/nist-cad-models-mtc-assembly) | [`NIST-MTC-Assembly.zip`](https://www.nist.gov/system/files/documents/noindex/2025/09/04/NIST-MTC-Assembly.zip) | `9aeb53e54f682ea1732857d06a7f0513c71667a2d84407396325fa6ce5340bbc` |

Both PMI-definition spreadsheets and `step/nist_ftc_09_asme1_rd.stp` have identical bytes in the definition archives and in `NIST-FTC-CTC-PMI-CAD-models.zip`. `NIST-PMI-STEP-Files.zip` holds a different 263,916-byte AP203 copy of FTC-09. This directory keeps the 263,934-byte copy from `NIST-FTC-CTC-PMI-CAD-models.zip`.

NIST and MBx-IF publish these reference pages for the test suite:

- [NIST MBE PMI overview](https://www.nist.gov/ctl/smart-connected-systems-division/smart-connected-manufacturing-systems-group/mbe-pmi-0)
- [NIST MBE PMI validation project](https://www.nist.gov/ctl/smart-connected-systems-division/smart-connected-manufacturing-systems-group/mbe-pmi-validation)
- [NIST CAD-PMI test-case browser](https://pages.nist.gov/CAD-PMI-Testing/models.html)
- [MBx-IF CAx-IF resources](https://www.mbx-if.org/home/cax/resources/)
- [Short URL cited in NIST `README.txt` files](https://go.usa.gov/mGVm)

## Files

### PMI-definition spreadsheets

[`corpus/manifest.toml`](../manifest.toml) lists only files that a codec reads, so this table records the SHA-256 digests of the two spreadsheets.

| File | Coverage | SHA-256 |
| --- | --- | --- |
| `definitions/NIST-CTC-PMI-Definitions.xlsx` | Expected PMI for CTC-01 through CTC-05 | `ed90df9e6055387ded030f350efcd9725fb6c1a790e80df2af0ab72dcf11eb90` |
| `definitions/NIST-FTC-PMI-Definitions.xlsx` | Expected PMI for FTC-06 through FTC-11 | `58df8238a0a0e25234ba0a6c66abf6fbefe0c05d346622090fe5885fef210f49` |

### STEP files

NIST states that these STEP files are not reference files and that a STEP syntax checker reports errors in them. The subset contains eight semantic AP242 files and one geometry-only AP203 file.

| File | Test case | Schema | Notes |
| --- | --- | --- | --- |
| `step/nist_ctc_01_asme1_ap242-e1.stp` | CTC-01 | AP242 ed. 1 | Smallest CTC AP242 file in this subset, with baseline semantic PMI. |
| `step/nist_ctc_02_asme1_ap242-e2.stp` | CTC-02 | AP242 ed. 2 | Line-profile PMI and dense NURBS. |
| `step/nist_ctc_03_asme1_ap242-e2.stp` | CTC-03 | AP242 ed. 2 | Highest CTC PMI density in this subset. |
| `step/nist_ctc_04_asme1_ap242-e1.stp` | CTC-04 | AP242 ed. 1 | Holes, countersink, and counterbore. |
| `step/nist_ctc_05_asme1_ap242-e1.stp` | CTC-05 | AP242 ed. 1 | Runout, circularity, and concentricity. |
| `step/nist_ftc_06_asme1_ap242-e2.stp` | FTC-06 | AP242 ed. 2 | Spheres, tapers, and dense FTC PMI. |
| `step/nist_ftc_07_asme1_ap242-e2.stp` | FTC-07 | AP242 ed. 2 | Mixed NURBS and analytic surfaces. |
| `step/nist_ftc_10_asme1_ap242-e2.stp` | FTC-10 | AP242 ed. 2 | Multi-body geometry, cylindricity, and symmetry. |
| `step/nist_ftc_09_asme1_rd.stp` | FTC-09 | AP203 ed. 2 | Geometry-only slots model, kept instead of the larger AP242 export. |

### Native CAD files

The subset contains seven native CAD files across five authoring systems.

| File | Test case | Authoring application | Notes |
| --- | --- | --- | --- |
| `catia/nist_ftc_07_asme1_rd_ct5290_ra.CATPart` | FTC-07 | CATIA V5-6R2019 | Spheres, tori, and NURBS. |
| `nx/nist_ctc_03_asme1_nx1980_rc.prt` | CTC-03 | Siemens NX 1980 | Multi-body feature tree. |
| `nx/NIST mtc crada assembly.prt` | MTC | Siemens NX 1953 | Box assembly without its referenced component and fastener parts. |
| `creo/nist_ctc_01_asme1_rd_cr10030.prt.5` | CTC-01 | PTC Creo 10 | Native CTC-01 part. |
| `inventor/INV_nist_ctc_01_asme1_2021.ipt` | CTC-01 | Autodesk Inventor 2021 | Native CTC-01 part. |
| `sldprt/nist_ftc_06_asme1_rd_sw1802.SLDPRT` | FTC-06 | SolidWorks MBD 2018 | Semantic PMI in a `SWIFT/ConfigN-SchemaM` stream. |
| `sldprt/nist_ftc_08_asme1_rc_sw1802.SLDPRT` | FTC-08 | SolidWorks MBD 2018 | Free-state and tangent-plane PMI. |

## Manifest conventions

Each of the 16 CAD files has a `[[file]]` entry in [`corpus/manifest.toml`](../manifest.toml). Every entry sets `license = "LicenseRef-NIST-PD"`, `author = "National Institute of Standards and Technology"`, `acquisition_date = "2026-10-30"`, and the NIST document page as `source_url`.

NIST removed the producing CAD system from the STEP headers, so the STEP entries record `authoring_app = "unknown"` and `authoring_app_version = "unknown"`. Native CTC and FTC entries take their application and version from the folder names inside `NIST-FTC-CTC-PMI-CAD-models.zip`. The MTC assembly version `1953` comes from the first `NX` product string in the file.

To update dialect pins after a classification change, run:

```sh
UPDATE_CORPUS_DIALECTS=1 cargo test -p cadmpeg --test integration corpus_manifest
```

## Solid geometry twins

The cross-codec integration tests in [`crates/cadmpeg/src/integration_tests/nist_twins.rs`](../../crates/cadmpeg/src/integration_tests/nist_twins.rs) compare three native CAD files against their corresponding STEP files. Paths are relative to this directory.

| Native file | STEP file | Test status |
| --- | --- | --- |
| `nx/nist_ctc_03_asme1_nx1980_rc.prt` | `step/nist_ctc_03_asme1_ap242-e2.stp` | Active |
| `sldprt/nist_ftc_06_asme1_rd_sw1802.SLDPRT` | `step/nist_ftc_06_asme1_ap242-e2.stp` | Ignored: one unconfirmed face orientation leaves signed volume unavailable |
| `catia/nist_ftc_07_asme1_rd_ct5290_ra.CATPart` | `step/nist_ftc_07_asme1_ap242-e2.stp` | Ignored: inconsistent face orientations, `boundary.pcurve-curve-mismatch`, and differing torus area |

The two CTC-01 native parts are not tested as direct geometry twins of `step/nist_ctc_01_asme1_ap242-e1.stp` because their source geometry differs from the STEP file. `creo/nist_ctc_01_asme1_rd_cr10030.prt.5` has a 2 mm blind cut that the STEP file omits, and `nist_ctc_01_closed_solid_volume_accounts_for_native_blind_cut` in [`crates/cadmpeg-codec-creo/src/integration_tests.rs`](../../crates/cadmpeg-codec-creo/src/integration_tests.rs) checks that volume difference. `inventor/INV_nist_ctc_01_asme1_2021.ipt` differs in total area and shifts its bounding box by 400 mm in X and 225 mm in Y relative to the STEP file.

The twin tests use the `cadmpeg measure` library and the `diff --geometry` comparator. They select solid bodies, ignore auxiliary sheets, and compare five document totals: closed-shell count, signed volume, total surface area, surface area per canonical surface family, and axis-aligned bounding box. Every shell must close, its signed volume must match its outer or void role, and every face must have a consistent, confirmed orientation. Face partition counts may differ between exporters.

Numeric checks follow [Measurement](../../docs/measurement.md) and add both numeric errors and both model uncertainties to `1e-9 × max(|a|, |b|, L^d)`. `L` is the larger bounding-box diagonal and `d` is the quantity's length dimension. Surface-family sums add member face areas and their error terms. Closed-shell counts and orientation checks require exact agreement, and any unavailable required quantity fails the test.

Run the active twin checks:

```sh
cargo test -q -p cadmpeg --bin cadmpeg nist_twin
```

Run all twin checks, including ignored pairs, and print measured quantities:

```sh
cargo test -q -p cadmpeg --bin cadmpeg nist_twin -- --include-ignored --nocapture --test-threads=1
```
