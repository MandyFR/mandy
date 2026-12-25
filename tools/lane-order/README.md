# Lane order

Lists the title's compute programs that rely on the lanes of a console wave moving together, where nothing in the
translation keeps that order. The console runs a wave's lanes one instruction after the other, so its code needs no
barrier there and says nothing of it. A card with waves of 32 lanes runs a console wave of 64 as two, one of which may be
ahead; and a driver may run the ways of a branch in the order it likes.

`cargo run --release -- <folder of a player's cache/pipelines> [names] [all]` reads `known-shaders.bin` there and prints, for each
program and kind, its hash and the first place found (every place with `all`): the two instructions' offsets.

- `replaced`: every lane reads one place of a view, and lanes write to that view later: those of a half that is ahead may
  do it before the other has read.
- `beside`: the same, but each lane reads at an address of its own, another than it writes at: a filter in place, or most
  often two places that never meet.
- `stored`: one lane stores to a view, the wave waits until that has landed, and a lane of the other half reads it.
- `branch`: in a group of one host wave, some lanes write to the group's memory under a branch and others read it behind.
- `apart`: the same where writer and reader each have an address of their own: most often a lane's own stack.

It is a list to read, not of faults: two accesses are named where their addresses are not shown to be apart, and what the
translation does by itself between halves that trade values is not looked at. What was read and found to matter goes into
`HALVES_MEET` or `GROUP_FENCES` (`crates/leonida-shader/src/emit/by_hash.rs`), whose programs are the tool's control.
Hashes, offsets and counts only: nothing of the title's code is printed. With `names`, the instructions' names too.
