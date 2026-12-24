//! The DivMMC: an 8 KB EEPROM, 128 KB of banked RAM and an SD card
//! slot, paged over the Spectrum ROM by watching the opcode fetches.
//!
//! The EEPROM normally holds esxDOS. That is its authors' firmware, free
//! to use but not to redistribute here, so it is never part of this
//! repository: [`DivMmc::attach`] takes the image from the user.
//!
//! # Memory
//!
//! While paged in, the interface replaces the bottom 16 KB. The upper
//! 8 KB at `$2000` is always one of sixteen RAM banks. The lower 8 KB
//! at `$0000` depends on the control register:
//!
//! | CONMEM | MAPRAM | `$0000-$1FFF` | `$2000-$3FFF` |
//! |---|---|---|---|
//! | 1 | — | EEPROM, writable unless the jumper protects it | bank, writable |
//! | 0 | 1 | RAM bank 3, read-only | bank, read-only if it is bank 3 |
//! | 0 | 0 | EEPROM, read-only | bank, writable |
//!
//! # Ports
//!
//! All three decode the low byte only.
//!
//! | Port | Access | Use |
//! |---|---|---|
//! | `$E3` | write | control: bits 0-5 bank (bits 0-3 used), bit 6 MAPRAM, bit 7 CONMEM |
//! | `$E7` | write | card select, active low: `%10` in bits 1-0 selects the card |
//! | `$EB` | read and write | SPI data to and from the selected card |
//!
//! MAPRAM, once set, stays set until power is removed: a write cannot
//! clear it and a reset keeps it, which lets esxDOS run from RAM bank 3
//! after a reset.
//!
//! # Automapping
//!
//! CONMEM pages the interface in by itself. Otherwise it pages in when
//! the CPU fetches an opcode from one of the entry points, provided the
//! EEPROM is write-protected or MAPRAM is set:
//!
//! - `$0000`, `$0008`, `$0038`, `$0066`, `$04C6` and `$0562` page in
//!   after the fetch, so the opcode there comes from the Spectrum ROM;
//! - `$3D00-$3DFF` pages in before the fetch, so the opcode there comes
//!   from the interface;
//! - `$1FF8-$1FFF` pages out after the fetch.
//!
//! # Sources
//!
//! - Pavel Cimbal's *DivIDE programming model*, for the control register,
//!   the paging table and the entry points. The DivMMC keeps these from
//!   the DivIDE, and its designer publishes the document with the
//!   interface.
//! - The SD Association's *Physical Layer Simplified Specification*,
//!   version 3.01, for the card.
//! - The card's two ports and the sixteen banks postdate the first document.
//!   I know them only from Fuse's `peripherals/ide/divmmc.c`. None of its code
//!   is here.

mod sd_card;

pub use sd_card::{SD_BLOCK_BYTES, SD_IMAGE_UNIT, SdCard, SdImageError};

use emu198x_bus_sinclair_zx_spectrum::{MemoryIntercept, Peripheral};

/// The size of the EEPROM and of each RAM bank.
pub const DIVMMC_PAGE_BYTES: usize = 0x2000;

/// The number of 8 KB RAM banks.
pub const DIVMMC_RAM_BANKS: usize = 16;

const CONMEM: u8 = 0x80;
const MAPRAM: u8 = 0x40;

const PORT_CONTROL: u8 = 0xE3;
const PORT_CARD_SELECT: u8 = 0xE7;
const PORT_SPI: u8 = 0xEB;

/// An EEPROM image that is not 8 KB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DivMmcEepromError {
    /// The length that was supplied.
    pub actual: usize,
}

impl std::fmt::Display for DivMmcEepromError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "expected an {DIVMMC_PAGE_BYTES}-byte DivMMC EEPROM image, got {} bytes",
            self.actual
        )
    }
}

impl std::error::Error for DivMmcEepromError {}

/// The control register bits that choose the bank at `$2000`.
const BANK_BITS: u8 = 0x0F;

/// The bank that stands in for the EEPROM under MAPRAM.
const MAPRAM_BANK: usize = 3;

/// The bits of the card select port that count, and their value when they
/// select the card.
const CARD_SELECT_BITS: u8 = 0b11;
const CARD_SELECTED: u8 = 0b10;

/// What the bus reads when the interface has nothing to put on it, and the
/// contents of an erased EEPROM.
const ALL_ONES: u8 = 0xFF;

/// What fetching an opcode from an address does to the automapper.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trap {
    /// Pages in once the opcode has been fetched.
    EntryAfterFetch,
    /// Pages in quickly enough to supply the opcode itself.
    EntryBeforeFetch,
    /// Pages out once the opcode has been fetched.
    Exit,
}

impl Trap {
    /// The trap at an address, if there is one.
    ///
    /// *DivIDE programming model*, "Memory mapping".
    const fn at(addr: u16) -> Option<Self> {
        match addr {
            0x0000 | 0x0008 | 0x0038 | 0x0066 | 0x04C6 | 0x0562 => Some(Self::EntryAfterFetch),
            0x3D00..=0x3DFF => Some(Self::EntryBeforeFetch),
            0x1FF8..=0x1FFF => Some(Self::Exit),
            _ => None,
        }
    }
}

/// A memory chip on the interface.
#[derive(Clone, Copy)]
enum Chip {
    Eeprom,
    Ram,
}

/// The memory cell that an address reaches while the interface is paged in.
#[derive(Clone, Copy)]
struct Cell {
    chip: Chip,
    /// The offset from the start of the chip.
    offset: usize,
    writable: bool,
}

/// A DivMMC and the card in its slot.
///
/// The order and types of the fields are the saved form.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DivMmc {
    attached: bool,
    eeprom: Vec<u8>,
    /// All the banks, with bank 0 first.
    ram: Vec<u8>,
    control: u8,
    /// Whether the last trap fetched was an entry point. This follows the
    /// fetches even while automapping is disabled or CONMEM is set.
    entered: bool,
    /// Whether the interface is over the Spectrum ROM. [`Self::update_paging`]
    /// works it out from the other fields.
    paged: bool,
    /// Whether the jumper that protects the EEPROM is on: link E of the
    /// *DivIDE programming model*. Automapping needs it, unless MAPRAM is set.
    ///
    /// Writes to the EEPROM follow a change at once. Paging follows it at the
    /// next control write, trap or reset.
    pub eeprom_write_protect: bool,
    card_selected: bool,
    /// The card slot.
    pub card: SdCard,
}

impl Default for DivMmc {
    fn default() -> Self {
        Self::new()
    }
}

impl DivMmc {
    /// An unplugged interface with an erased EEPROM, the jumper on and no
    /// card.
    #[must_use]
    pub fn new() -> Self {
        Self {
            attached: false,
            eeprom: vec![ALL_ONES; DIVMMC_PAGE_BYTES],
            ram: vec![0; DIVMMC_RAM_BANKS * DIVMMC_PAGE_BYTES],
            control: 0,
            entered: false,
            paged: false,
            eeprom_write_protect: true,
            card_selected: false,
            card: SdCard::new(),
        }
    }

    /// Plugs the interface in with this EEPROM image, as at power-on: the RAM
    /// and the whole control register are cleared.
    ///
    /// The jumper and the card stay as they are.
    ///
    /// # Errors
    ///
    /// [`DivMmcEepromError`] if the image is not 8 KB. Nothing changes then.
    pub fn attach(&mut self, eeprom: &[u8]) -> Result<(), DivMmcEepromError> {
        if eeprom.len() != DIVMMC_PAGE_BYTES {
            return Err(DivMmcEepromError {
                actual: eeprom.len(),
            });
        }
        self.attached = true;
        self.eeprom = eeprom.to_vec();
        self.ram.fill(0);
        self.control = 0;
        self.reset();
        Ok(())
    }

    /// Whether the interface is plugged in.
    #[must_use]
    pub const fn is_attached(&self) -> bool {
        self.attached
    }

    /// Whether the interface is over the Spectrum ROM now.
    #[must_use]
    pub const fn is_paged(&self) -> bool {
        self.paged
    }

    /// The control register: the last value written, with MAPRAM as it
    /// stands. The CPU cannot read this.
    #[must_use]
    pub const fn control(&self) -> u8 {
        self.control
    }

    /// The contents of the EEPROM.
    #[must_use]
    pub fn eeprom(&self) -> &[u8] {
        &self.eeprom
    }

    /// The contents of a RAM bank, or `None` if there is no such bank.
    #[must_use]
    pub fn ram_bank(&self, bank: usize) -> Option<&[u8]> {
        let (banks, _) = self.ram.as_chunks::<DIVMMC_PAGE_BYTES>();
        banks.get(bank).map(|bank| bank.as_slice())
    }

    /// Presses reset. Memory and MAPRAM survive it; the rest of the control
    /// register does not. The interface is paged out and the card deselected.
    pub fn reset(&mut self) {
        // "RESET leaves it unchanged" (control register, MAPRAM).
        self.control &= MAPRAM;
        self.entered = false;
        self.card_selected = false;
        self.card.reset();
        self.update_paging();
    }

    /// Whether the interface answers a read of this port. Only the SPI port
    /// can be read.
    #[must_use]
    pub fn claims_read(&self, port: u16) -> bool {
        self.attached && low_byte(port) == PORT_SPI
    }

    const fn conmem(&self) -> bool {
        self.control & CONMEM != 0
    }

    const fn mapram(&self) -> bool {
        self.control & MAPRAM != 0
    }

    /// Works out whether the interface is paged in.
    ///
    /// CONMEM pages it in by itself. An entry point does so only with the
    /// jumper on or MAPRAM set ("Memory mapping").
    const fn update_paging(&mut self) {
        let automapping = self.eeprom_write_protect || self.mapram();
        self.paged = self.attached && (self.conmem() || (self.entered && automapping));
    }

    /// Records that the CPU has fetched from an entry or exit point.
    const fn spring(&mut self, trap: Trap) {
        if self.attached {
            self.entered = !matches!(trap, Trap::Exit);
            self.update_paging();
        }
    }

    /// The cell that an address reaches, or `None` if the interface leaves
    /// the address to the Spectrum.
    ///
    /// This is the paging table at the end of "Memory mapping".
    fn cell(&self, addr: u16) -> Option<Cell> {
        if !self.paged {
            return None;
        }
        let addr = usize::from(addr);
        let within_page = addr % DIVMMC_PAGE_BYTES;
        let ram_cell = |bank: usize, writable| Cell {
            chip: Chip::Ram,
            offset: bank * DIVMMC_PAGE_BYTES + within_page,
            writable,
        };
        // CONMEM overrides MAPRAM, in what is mapped and in what is protected.
        let mapram = self.mapram() && !self.conmem();
        match addr / DIVMMC_PAGE_BYTES {
            0 if mapram => Some(ram_cell(MAPRAM_BANK, false)),
            0 => Some(Cell {
                chip: Chip::Eeprom,
                offset: within_page,
                writable: self.conmem() && !self.eeprom_write_protect,
            }),
            1 => {
                let bank = usize::from(self.control & BANK_BITS);
                Some(ram_cell(bank, !(mapram && bank == MAPRAM_BANK)))
            }
            _ => None,
        }
    }
}

/// The part of a port address that the interface decodes.
const fn low_byte(port: u16) -> u8 {
    port.to_le_bytes()[0]
}

impl Peripheral for DivMmc {
    fn claims_port(&self, port: u16) -> bool {
        self.attached && matches!(low_byte(port), PORT_CONTROL | PORT_CARD_SELECT | PORT_SPI)
    }

    fn read(&mut self, port: u16) -> u8 {
        if self.claims_read(port) && self.card_selected {
            self.card.read()
        } else {
            ALL_ONES
        }
    }

    fn write(&mut self, port: u16, value: u8) {
        if !self.attached {
            return;
        }
        match low_byte(port) {
            PORT_CONTROL => {
                // Once set, only power-on clears MAPRAM.
                self.control = value | (self.control & MAPRAM);
                self.update_paging();
            }
            PORT_CARD_SELECT => self.card_selected = value & CARD_SELECT_BITS == CARD_SELECTED,
            PORT_SPI if self.card_selected => self.card.write(value),
            _ => {}
        }
    }

    /// Springs the traps that page in before the opcode is fetched: 100 ns
    /// into the fetch, says the programming model.
    fn on_m1(&mut self, addr: u16) {
        if let Some(trap @ Trap::EntryBeforeFetch) = Trap::at(addr) {
            self.spring(trap);
        }
    }
}

impl MemoryIntercept for DivMmc {
    fn read_memory(&self, addr: u16) -> Option<u8> {
        let cell = self.cell(addr)?;
        let chip = match cell.chip {
            Chip::Eeprom => &self.eeprom,
            Chip::Ram => &self.ram,
        };
        // Only a damaged saved state can have a chip too small for the offset.
        Some(chip.get(cell.offset).copied().unwrap_or(ALL_ONES))
    }

    fn write_memory(&mut self, addr: u16, value: u8) -> bool {
        let Some(cell) = self.cell(addr) else {
            return false;
        };
        let chip = match cell.chip {
            Chip::Eeprom => &mut self.eeprom,
            Chip::Ram => &mut self.ram,
        };
        if cell.writable
            && let Some(byte) = chip.get_mut(cell.offset)
        {
            *byte = value;
        }
        true
    }

    /// Springs the traps that act in the refresh cycle, once the opcode has
    /// been fetched.
    fn after_m1(&mut self, addr: u16) {
        if let Some(trap @ (Trap::EntryAfterFetch | Trap::Exit)) = Trap::at(addr) {
            self.spring(trap);
        }
    }
}

#[cfg(test)]
mod tests;
