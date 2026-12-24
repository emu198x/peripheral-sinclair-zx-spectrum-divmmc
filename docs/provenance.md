# Where this code comes from

We checked `emu198x-peripheral-sinclair-zx-spectrum-divmmc` on 24 December 2026,
before moving it from GPL-2.0-or-later to MIT OR Apache-2.0.

**What we read:** all of it. The paging code followed the structure of Fuse's
`divxxx.c` (GPL-2.0-or-later), and the SD card code had come from libspectrum.
Both have been replaced, by writers who worked only from the documents below and
had not been shown the old code. We found nothing else taken from a copyleft
program.

**Where its facts come from:** Pavel Cimbal's *DivIDE programming model* and his
programming notes, for paging; the SD Association's *Physical Layer Simplified
Specification* 3.01, for the card. The card's two ports and the number of RAM
banks are known to us only from Fuse. Those are facts, not code.

**How we compared them:** the old and new paging code gave the same answers and
the same saved states over every address and 12 million random operations. The
one intended difference is that a reset now deselects the card.

That is a reader's judgement, not proof that the code is original, and we don't
claim a clean room: the code was written with the help of language models, which
may have seen other people's programs. Facts about hardware aren't code.

Versions published before the change keep the licence they came with.
