# OLE property sets

A property-set stream is a stream of a compound file. It holds one or more sections, and each section holds typed properties. All integers are little-endian. The record constants are in [the layout table](../layouts/property_set.md). [MS-OLEPS §2](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-oleps/bf7aeae8-c47a-4939-9f45-700158dac3bc).

## 1. Stream

The stream header is 28 bytes. The `u16` byte-order mark at offset 0 is `0xfffe`. The `u16` version at offset 2 is 0 or 1. The `u32` system identifier is at offset 4, the 16-byte class identifier at offset 8, and the `u32` section count at offset 24.

The section list follows the header. A section entry is 20 bytes: the 16-byte format identifier (FMTID) at offset 0 and the `u32` offset of the section from the start of the stream at offset 16. A GUID stores its first three fields little-endian.

| FMTID | Section |
| --- | --- |
| `F29F85E0-4FF9-1068-AB91-08002B27B3D9` | Summary information |
| `D5CDD502-2E9C-101B-9397-08002B2CF9AE` | Document summary information |
| `D5CDD505-2E9C-101B-9397-08002B2CF9AE` | User-defined properties |

## 2. Section

A section starts with an 8-byte header: its `u32` size in bytes at offset 0, which includes the header, and its `u32` property count at offset 4. The property list follows. A property entry is 8 bytes: the `u32` property identifier at offset 0 and the `u32` offset of the value from the start of the section at offset 4. A value starts on a multiple of four bytes after the property list. The bytes of a value end where the next value of the section starts, or at the end of the section. The order of the entries carries no meaning in the layout.

Three identifiers have one meaning in every section:

| Identifier | Value |
| --- | --- |
| `0` | The dictionary (§4) |
| `1` | The code page of the section, a `VT_I2` that states an unsigned number |
| `0x80000000` | The locale, a `VT_UI4` |

## 3. Value

A value starts with a 4-byte header: the `u16` type at offset 0 and a `u16` padding of zero at offset 2. The value follows the header, and zero bytes fill it to a multiple of four.

| Type | Name | Value |
| --- | --- | --- |
| `0x00`, `0x01` | `VT_EMPTY`, `VT_NULL` | None. |
| `0x02` | `VT_I2` | `i16` |
| `0x03`, `0x16` | `VT_I4`, `VT_INT` | `i32` |
| `0x04`, `0x05` | `VT_R4`, `VT_R8` | `f32`, `f64` |
| `0x06` | `VT_CY` | `i64` in units of 1/10000 |
| `0x07` | `VT_DATE` | `f64` in days |
| `0x0a` | `VT_ERROR` | `i32` |
| `0x0b` | `VT_BOOL` | `i16`: 0 is false and -1 is true |
| `0x10`, `0x11` | `VT_I1`, `VT_UI1` | `i8`, `u8` |
| `0x12`, `0x13`, `0x17` | `VT_UI2`, `VT_UI4`, `VT_UINT` | `u16`, `u32`, `u32` |
| `0x14`, `0x15` | `VT_I8`, `VT_UI8` | `i64`, `u64` |
| `0x08`, `0x1e` | `VT_BSTR`, `VT_LPSTR` | Text in the code page of the section, after a `u32` size in bytes |
| `0x1f` | `VT_LPWSTR` | UTF-16LE text, after a `u32` count of code units |
| `0x40` | `VT_FILETIME` | `u64` count of 100-nanosecond intervals since 1601 |
| `0x41`, `0x46` | `VT_BLOB`, `VT_BLOB_OBJECT` | Bytes, after their `u32` size |
| `0x47` | `VT_CF` | A `u32` size that includes the format, the `u32` clipboard format, and the data |
| `0x48` | `VT_CLSID` | 16 bytes |
| `0x1000` + type | Vector | A `u32` count, then the values without their headers |
| `0x100c` | Vector of `VT_VARIANT` | A `u32` count, then the values with their headers |

The size of a string includes its terminating NUL. The size in bytes also holds for code page 1200, whose code units have two bytes. A string of size zero has no terminating NUL and is empty. [MS-OLEPS §2.5, §2.7](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-oleps/a4c32611-5b79-4965-8f50-50639c138e16).

A string, a blob and clipboard data in a vector are filled to a multiple of four bytes. Each element of a `VT_VARIANT` vector is too. Other elements are packed.

## 4. Dictionary

The dictionary names the properties of its section. It has no type. It starts with a `u32` entry count at offset 0. A dictionary entry starts with an 8-byte prefix: the `u32` property identifier at offset 0 and the `u32` name length at offset 4, which includes the terminating NUL. The name follows. Code page 1200 counts UTF-16 code units and fills each name with zero bytes to a multiple of four. Any other code page counts bytes, and the next entry follows the name.

A format can deviate from this rule. The specification of the format states each deviation.
