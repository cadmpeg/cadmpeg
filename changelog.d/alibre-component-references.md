### Added

- Alibre: the component list of an assembly (`CONSTITUENTS`) is read and compared with the placed parts. A difference, or a component file of another kind than the assembly references, or a sub-assembly file that lacks a component that the assembly names, is reported as `alibre/assembly.reference-mismatch`.
- Alibre: an assembly finds a sheet-metal component (`.AD_SMP`). The report of a missing component gives its document GUID, by which a renamed file can be found.

### Fixed

- Alibre: when a part and an assembly have the same file name, the assembly places the one that it references. It stopped at the first file of the name and left the component out, also when that file was the assembly itself.
