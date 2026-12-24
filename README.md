# peripheral-sinclair-zx-spectrum-divmmc

The DivMMC SD card interface for the ZX Spectrum, as a Rust crate you can use
on its own.

| Crate | Registry |
|---|---|
| [`emu198x-peripheral-sinclair-zx-spectrum-divmmc`](https://github.com/emu198x/peripheral-sinclair-zx-spectrum-divmmc/tree/main/crates/emu198x-peripheral-sinclair-zx-spectrum-divmmc) | [crates.io](https://crates.io/crates/emu198x-peripheral-sinclair-zx-spectrum-divmmc) |

Part of [Emu198x](https://emu198x.github.io/), a family of cycle-accurate
retro-computing emulators. The Spectrum machines that accept one use it.

## What it models

The DivMMC is an 8 KB EEPROM, 128 KB of banked RAM and an SD card slot. It
pages itself over the Spectrum ROM by watching opcode fetches. The crate
models:

- **Memory:** while paged in, the interface replaces the bottom 16 KB. The
  upper 8 KB is one of sixteen RAM banks. The lower 8 KB depends on the
  CONMEM and MAPRAM bits of the control register, and on the EEPROM
  write-protect jumper.
- **Automapping:** the entry points `$0000`, `$0008`, `$0038`, `$0066`,
  `$04C6` and `$0562` page in after the fetch. `$3D00-$3DFF` pages in before
  it. `$1FF8-$1FFF` pages out after it.
- **Ports:** `$E3` control, `$E7` card select and `$EB` SPI data. All three
  decode the low byte only. MAPRAM, once set, survives a reset.
- **The SD card:** an SDHC card on the SPI bus. It answers the SPI-mode
  commands esxDOS uses to bring a card up and move single 512-byte blocks:
  `CMD0`, `CMD8`, `CMD9`, `CMD10`, `CMD17`, `CMD24`, `CMD55`, `ACMD41` and
  `CMD58`.

The EEPROM image, normally esxDOS, comes from the user and is never part of
this crate. The crate implements the `Peripheral` trait and its
`MemoryIntercept` from
[`emu198x-bus-sinclair-zx-spectrum`](https://crates.io/crates/emu198x-bus-sinclair-zx-spectrum).
A machine that owns one calls its hooks from its own bus handler. The crate
depends on no machine.

It models a single DivMMC. The source does not distinguish hardware
revisions, and I have not checked whether any behaves differently.

## Using it

```rust
use emu198x_bus_sinclair_zx_spectrum::{MemoryIntercept, Peripheral};
use emu198x_peripheral_sinclair_zx_spectrum_divmmc::{DivMmc, DIVMMC_PAGE_BYTES};

let mut divmmc = DivMmc::new();
let eeprom = vec![0u8; DIVMMC_PAGE_BYTES]; // the user's own 8 KB image
divmmc.attach(&eeprom).expect("an 8 KB EEPROM attaches");

divmmc.on_m1(0x3D00); // the CPU fetches in the $3Dxx trap range
assert!(divmmc.is_paged());
assert_eq!(divmmc.read_memory(0x0000), Some(0));
```

The [API documentation](https://docs.rs/emu198x-peripheral-sinclair-zx-spectrum-divmmc)
is on docs.rs.

## How it is checked

The tests are unit tests in
[`src/tests.rs`](https://github.com/emu198x/peripheral-sinclair-zx-spectrum-divmmc/blob/main/crates/emu198x-peripheral-sinclair-zx-spectrum-divmmc/src/tests.rs)
and in
[`src/sd_card.rs`](https://github.com/emu198x/peripheral-sinclair-zx-spectrum-divmmc/blob/main/crates/emu198x-peripheral-sinclair-zx-spectrum-divmmc/src/sd_card.rs).
The card's tests name the section of the specification they check. The source's header comments record where the
rules came from: Pavel Cimbal's *DivIDE programming model* for the control register,
paging and automapping, the SD Association's *Physical Layer Simplified
Specification* 3.01 for the card, and Fuse's `peripherals/ide/divmmc.c` for
the card's ports and the number of banks.

| Area | Checked against |
|---|---|
| Control register, paging, automapping and reset | The *DivIDE programming model*, read against the code; the tests assert the same rules |
| Card ports and number of banks | Known only from Fuse; the tests name no other source |
| SD card commands | *Physical Layer Simplified Specification* 3.01, section by section |
| The whole interface | esxDOS 0.8.9 starts, lists a FAT16 card and makes a folder on it, on an emulated 48K Spectrum. I ran this by hand; the firmware isn't ours to include |

No test here compares the crate with a real DivMMC or a real SD card.

## Known accuracy bugs

Every Emu198x chip shares one issue tracker, in the
[emulator's repository](https://github.com/emu198x/emu198x/issues?q=is%3Aissue%20is%3Aopen%20label%3Achip%3Asinclair-zx-spectrum-divmmc),
where this crate's issues carry the
`chip:sinclair-zx-spectrum-divmmc` label. This list was last
checked against it on 10 December 2026.

No accuracy bugs are open against this crate.

## Uncertainties

These are places where I don't know that the crate is right.

- **Nothing here has been measured.** The rules come from documents, and the
  card's ports from Fuse. I have no measurement from a real DivMMC or SD card
  to check them.

## Not modelled

- **A real card's wait bytes.** Responses are ready at once.
- **Checking CRCs.** The card sends correct ones with its data but ignores
  the ones it receives.
- **Commands beyond the list above.** Any other command is answered as an
  illegal command.
- **Cards other than SDHC.** Image sizes are whole multiples of 512 KB, up to
  what an SDHC card allows.
- **A full CID.** The card's identification register is nearly empty and names
  the product `EMU98`.

## Reporting a difference from real hardware

Open an issue on
[emu198x/emu198x](https://github.com/emu198x/emu198x/issues/new/choose),
whether you use this crate on its own or inside the emulator. This
repository takes pull requests but not issues, so that every report is in
one place and nobody has to know which chip is at fault before filing.

The most useful reports name the Spectrum model, the esxDOS version and the
card, include the program or command sequence, and say what real hardware does
and how you know: a manual page, a recording, or a test from a suite.

## Contributing

See the [contributing guide](https://github.com/emu198x/.github/blob/main/CONTRIBUTING.md).
A fix should cite the hardware source it follows and come with a test that
fails without it.

## Releases and licence

The crate is versioned on its own and bumps only when it changes; see the
[changelog](https://github.com/emu198x/peripheral-sinclair-zx-spectrum-divmmc/blob/main/crates/emu198x-peripheral-sinclair-zx-spectrum-divmmc/CHANGELOG.md).
Releases go through release-plz: merging its release pull request tags the
crate and publishes it.

Licensed under MIT or Apache-2.0, whichever you prefer. The repository's
`docs/provenance.md` says how we checked the code.
