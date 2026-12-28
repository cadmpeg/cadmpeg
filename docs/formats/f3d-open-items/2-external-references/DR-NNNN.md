### DR-NNNN. Order of the occurrences in a hidden-occurrence path

**Question.** In which order does a hidden-occurrence record name the carriers of a path with more than one occurrence carrier, a `rootInstance` carrier and the placement record of an external reference included, and which stored field states that order?

**Known.** `f3d.md` §3.1 "A hidden-occurrence record has type GUID" gives the record. A u32 follows each reference of the path, and a u32 count with as many u32 values follows the path after `u8 3`. The decoder uses neither to order the path. It hides the occurrence that is inside all the others. When the path names that occurrence last, the decoder reports no loss. When the path names another carrier last, such as an outer occurrence or the `rootInstance`, the decoder reports `assembly.occurrence-visibility-order-assumed`.

**Need.** A save with component `B` inside component `A` inside the root, with only `B` hidden in the browser, and a second save with only `A` hidden. In each, compare the order of the references, the u32 after each reference, and the fields after the path with the occurrence that is hidden. The same two saves with `A` inserted from another design.

**Conflict.** None.
