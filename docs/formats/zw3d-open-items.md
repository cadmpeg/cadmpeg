<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# ZW3D open items

### ZW-5329. Preamble line 2 through line 4 field semantics

**Question.** What fields occupy the variable slices at offsets `0x082..0x0B3` (line 2), `0x100..0x11E` (line 3), and `0x180..0x18A` (line 4) of the 768-byte preamble, and how do they encode format version, application release, units, and timestamps?

**Known.** Line 2 begins with `@,` followed by 49 variable bytes before reserved asterisk padding (`0x0B3..0x0FF`). Line 3 holds 30 variable bytes (`0x100..0x11E`). Line 4 holds 10 variable bytes (`0x180..0x18A`).

**Need.** Save minimal empty parts differing only in unit system (millimeters vs inches), file save version, and creation date, then diff offsets `0x080..0x200` byte for byte.

### ZW-5329A. Variant single-object `.z3prt` and `.z3asm` preamble layout

**Question.** Which exact line lengths, padding rules, and discriminator bytes follow `Z3******` in single-object `.z3prt` and `.z3asm` files that depart from the 768-byte preamble layout?

**Known.** Single-object `.z3prt` files open with `Z3******` (`5A 33 2A 2A 2A 2A 2A 2A`) and carry ASCII markers including `PMIDMAT`, `ZWSOFT`, and `CGAT`.

**Need.** Save a minimal empty `.z3` project, `.z3prt` part, and `.z3asm` assembly from the same ZW3D release and compare bytes `0x000..0x400`.

### ZW-5329B. Multi-object and section directory framing

**Question.** How does the container body index multiple root objects (parts, assemblies, drawings, sketches, CAM plans) and internal sections marked by tokens such as `CGAT`, `DMAT`, and `PMIDMAT`?

**Known.** ZW3D `.z3` files act as multi-object containers, while `.z3prt` and `.z3asm` store a single root object. ASCII markers `CGAT`, `DMAT`, `PMIDMAT`, `WINDOWSNT`, and `ZWSOFT` occur inside the body.

**Need.** Save a `.z3` file containing one empty part, then add a second empty part and an assembly, and diff the container body to locate the directory table, offsets, and object type tags.

### ZW-5329C. Preview image storage and Overdrive kernel body encoding

**Question.** How are thumbnail preview images framed inside ZW3D containers, and what compression and record serialization encode Overdrive geometry, topology, assembly placements, and feature history?

**Known.** No ZW3D-specific preview block header or Overdrive record grammar is established yet.

**Need.** Save a minimal unit-box part with and without a thumbnail preview, and a second part with one extruded cut, then compare the body sections and locate preview payloads and kernel records.
