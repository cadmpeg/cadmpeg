<!-- SPDX-License-Identifier: Apache-2.0 -->

# cadmpeg-pdf

Shared ISO 32000 PDF container reader used by the PRC (`cadmpeg-codec-prc`) and
U3D (`cadmpeg-codec-u3d`) codecs.

## Scope

- Bounded lexer and object parser with depth and work budgets.
- Cross-reference tables, cross-reference streams, hybrid `/XRefStm` files,
  incremental `/Prev` update chains with cycle detection, `/Type /ObjStm` object
  streams (including `/Extends`), indirect `/Length` resolution, and scan-based
  rebuild when cross-reference tables are damaged.
- Stream filters: `FlateDecode` (`Fl`), `LZWDecode` (`LZW`, with
  `EarlyChange`), `ASCIIHexDecode` (`AHx`), `ASCII85Decode` (`A85`),
  `RunLengthDecode` (`RL`), `Crypt`, filter arrays, and TIFF/PNG predictors.
  Unknown filters return a typed error naming the filter.
- Standard Security Handler decryption with the empty user password: RC4
  40–128 bit (V1–V4), AES-128-CBC (V4 `AESV2`), AES-256-CBC (V5 R5 and R6
  `AESV3`), `Identity` crypt filters, and `/EncryptMetadata false`. Files that
  require a non-empty password fail explicitly with `PdfError::PasswordRequired`.
- Extraction of 3D annotations (`/Subtype /3D`, including `/3DRef` shared
  streams), `RichMedia` annotations, embedded files and name trees, page labels
  and titles, typed 3D views (camera, projection, background, render mode,
  lighting scheme, cross sections, node overrides, measurements, comments, and
  animation style), and non-3D attachments (tagging CAD companion files without
  decoding them).
- Objects are read from the catalog and the page tree; all indexed objects are
  read only when that graph holds no model.
