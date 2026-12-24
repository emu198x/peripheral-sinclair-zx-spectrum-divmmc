//! An SDHC card on an SPI bus.
//!
//! Written from the SD Association's *Physical Layer Simplified Specification*,
//! version 3.01. Section, table and figure numbers in this file refer to it.
//!
//! The model works in whole bytes, as SPI mode does (7.2). It departs from a
//! real card in these ways:
//!
//! - Reads and writes are separate calls, not two halves of one exchange.
//! - Responses and data are ready at once, and a write is never busy.
//! - Command and data CRCs are received but not checked. The card does send
//!   correct CRCs with the blocks it returns.
//! - Only CMD0, 8, 9, 10, 17, 24, 55, 58 and ACMD41 exist. Any other command
//!   is answered as illegal.

use std::fmt;

use serde::{Deserialize, Serialize};

/// The size of a block. SDHC cards allow no other (7.2.3).
pub const SD_BLOCK_BYTES: usize = 512;

/// The unit in which the CSD's `C_SIZE` field counts capacity (5.3.3).
pub const SD_IMAGE_UNIT: usize = 512 * 1024;

/// The largest SDHC card in units: the highest `C_SIZE`, $FF5F, plus one
/// (5.3.3).
const MAX_IMAGE_UNITS: usize = 0xFF5F + 1;

/// What the host reads when the card is sending nothing.
const LINE_HIGH: u8 = 0xFF;

/// The start and transmission bits of a command's first byte (7.3.1.1).
const COMMAND_START_MASK: u8 = 0b1100_0000;
/// The value of those two bits in a valid command.
const COMMAND_START: u8 = 0b0100_0000;
/// The command index in a command's first byte (7.3.1.1).
const COMMAND_INDEX_MASK: u8 = 0b0011_1111;

/// R1: the card is in the idle state (7.3.2.1).
const R1_IDLE: u8 = 1 << 0;
/// R1: the command is illegal (7.3.2.1).
const R1_ILLEGAL_COMMAND: u8 = 1 << 2;
/// R1: the argument is out of range (7.3.2.1).
const R1_PARAMETER_ERROR: u8 = 1 << 6;

/// The token before a single block, in either direction (7.3.3.2).
const START_BLOCK: u8 = 0xFE;
/// Data response: the block was accepted (7.3.3.1).
const DATA_ACCEPTED: u8 = 0b0000_0101;
/// Data response: the block was rejected because of a write error (7.3.3.1).
const DATA_WRITE_ERROR: u8 = 0b0000_1101;

/// ACMD41: the host supports high-capacity cards (HCS, Table 7-4).
const HOST_CAPACITY_SUPPORT: u32 = 1 << 30;

/// OCR: the card has finished powering up (Table 5-1).
const OCR_POWERED_UP: u32 = 1 << 31;
/// OCR: the card is SDHC or SDXC (CCS, Table 5-1).
const OCR_HIGH_CAPACITY: u32 = 1 << 30;
/// OCR: every voltage step from 2.7 V to 3.6 V, bits 15 to 23 (Table 5-1).
const OCR_VOLTAGES: u32 = 0x00FF_8000;

/// CMD8: the voltage code for 2.7 V to 3.6 V (Table 4-16).
const VOLTAGE_2V7_TO_3V6: u8 = 0b0001;

/// The product name in the CID (5.2).
const PRODUCT_NAME: &[u8; 5] = b"EMU98";

/// Why an image cannot be used as an SDHC card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SdImageError {
    /// The image is empty, or is not a whole number of [`SD_IMAGE_UNIT`]s.
    BadSize {
        /// The size of the image in bytes.
        len: usize,
    },
    /// The image is larger than the largest SDHC card (5.3.3).
    TooLarge {
        /// The size of the image in bytes.
        len: usize,
    },
}

impl fmt::Display for SdImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadSize { len } => write!(
                f,
                "SD card image is {len} bytes; it must be a multiple of {SD_IMAGE_UNIT} bytes and not empty"
            ),
            Self::TooLarge { len } => write!(
                f,
                "SD card image is {len} bytes; an SDHC card holds at most {MAX_IMAGE_UNITS} units of {SD_IMAGE_UNIT} bytes"
            ),
        }
    }
}

impl std::error::Error for SdImageError {}

/// What the next byte from the host is.
///
/// The order of the variants is part of the saved form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Expect {
    /// The first byte of a command (7.3.1.1).
    Command,
    /// A byte of the argument, with the number already received.
    Argument(u8),
    /// The byte that holds the command's CRC7 and end bit.
    CommandCrc,
    /// The Start Block token of a write (7.3.3.2).
    DataToken,
    /// A byte of the block being written.
    Data,
    /// A byte of the block's CRC16, with the number already received.
    DataCrc(u8),
}

/// The card's side of the SPI protocol.
///
/// The order and types of the fields are the saved form. A file can hold any
/// values, so the code must not rely on the counts being in range.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Protocol {
    /// R1 status bits. Only the idle bit is used: it follows the card's state,
    /// while an error is cleared once reported (7.3.4), so it goes straight
    /// into the response.
    status: u8,
    /// What the next byte from the host is.
    expect: Expect,
    /// The index of the command being received, or of the last one received.
    command: u8,
    /// Its argument, most significant byte first.
    argument: [u8; 4],
    /// The bytes received so far of a block being written.
    data: Vec<u8>,
    /// The queued response.
    response: Vec<u8>,
    /// How many bytes of the response the host has read.
    response_read: usize,
    /// A CMD8 has been accepted since reset, so ACMD41's HCS bit counts
    /// (7.2.1).
    interface_checked: bool,
    /// The previous command was CMD55, so the next may be an application
    /// command (4.3.9.1).
    after_app_cmd: bool,
}

impl Default for Protocol {
    /// The state at power-up, when the card is idle (7.2.7).
    fn default() -> Self {
        Self {
            status: R1_IDLE,
            expect: Expect::Command,
            command: 0,
            argument: [0; 4],
            data: Vec::new(),
            response: Vec::new(),
            response_read: 0,
            interface_checked: false,
            after_app_cmd: false,
        }
    }
}

impl Protocol {
    const fn is_idle(&self) -> bool {
        self.status & R1_IDLE != 0
    }

    /// Replaces the queued response.
    fn respond(&mut self, bytes: &[u8]) {
        self.response.clear();
        self.response.extend_from_slice(bytes);
        self.response_read = 0;
    }

    /// Queues an R1 response (7.3.2.1) with the given error bits.
    fn respond_r1(&mut self, errors: u8) {
        self.respond(&[self.status & R1_IDLE | errors]);
    }

    /// Queues an R1 response with four more bytes: format R3 (7.3.2.4) or R7
    /// (7.3.2.6).
    fn respond_r1_and_word(&mut self, word: u32) {
        self.respond_r1(0);
        self.response.extend_from_slice(&word.to_be_bytes());
    }

    /// Queues an R1 response followed by a block of data: the Start Block
    /// token, the bytes, and their CRC16 (7.2.3, 7.3.3.2).
    fn respond_r1_and_block(&mut self, block: &[u8]) {
        self.respond_r1(0);
        self.response.push(START_BLOCK);
        self.response.extend_from_slice(block);
        self.response.extend_from_slice(&crc16(block).to_be_bytes());
    }

    /// The next byte of the queued response, if any is left.
    fn next_response_byte(&mut self) -> Option<u8> {
        let byte = *self.response.get(self.response_read)?;
        self.response_read += 1;
        Some(byte)
    }

    /// Starts to receive a command. Anything the host left unread is dropped,
    /// and so is a write still waiting for its data.
    fn start_command(&mut self, byte: u8) {
        self.command = byte & COMMAND_INDEX_MASK;
        self.argument = [0; 4];
        self.respond(&[]);
        self.expect = Expect::Argument(0);
    }
}

/// A card slot on an SPI bus, and the SDHC card in it, if there is one.
///
/// Serde saves the protocol state but neither the contents nor the modified
/// flag. After loading, give the card its contents with
/// [`restore_contents`](Self::restore_contents).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SdCard {
    #[serde(skip)]
    contents: Option<Vec<u8>>,
    #[serde(skip)]
    modified: bool,
    protocol: Protocol,
}

impl SdCard {
    /// An empty slot.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts a freshly powered-up card with these contents.
    ///
    /// Cards smaller than the SDHC minimum are allowed.
    ///
    /// # Errors
    ///
    /// [`SdImageError::BadSize`] if the image is empty or not a multiple of
    /// [`SD_IMAGE_UNIT`], and [`SdImageError::TooLarge`] if it is beyond the
    /// SDHC maximum (5.3.3). The slot is then unchanged.
    pub fn insert(&mut self, contents: Vec<u8>) -> Result<(), SdImageError> {
        check_image_size(contents.len())?;
        *self = Self {
            contents: Some(contents),
            ..Self::default()
        };
        Ok(())
    }

    /// Replaces the contents only, without checking their size. The protocol
    /// state and the modified flag stay as they are.
    pub fn restore_contents(&mut self, contents: Vec<u8>) {
        self.contents = Some(contents);
    }

    /// Removes the card and returns its contents.
    pub fn eject(&mut self) -> Option<Vec<u8>> {
        std::mem::take(self).contents
    }

    /// The card's contents, or `None` if the slot is empty.
    #[must_use]
    pub fn image(&self) -> Option<&[u8]> {
        self.contents.as_deref()
    }

    /// Whether a block has been written since the card was inserted.
    #[must_use]
    pub const fn is_modified(&self) -> bool {
        self.modified
    }

    /// Returns the card to its power-up protocol state. The contents stay.
    pub fn reset(&mut self) {
        self.protocol = Protocol::default();
    }

    /// The next byte from the card, or $FF when it has nothing to send.
    pub fn read(&mut self) -> u8 {
        if self.contents.is_none() {
            return LINE_HIGH;
        }
        self.protocol.next_response_byte().unwrap_or(LINE_HIGH)
    }

    /// Sends one byte to the card. An empty slot ignores it.
    pub fn write(&mut self, byte: u8) {
        if self.contents.is_none() {
            return;
        }
        let starts_command = byte & COMMAND_START_MASK == COMMAND_START;
        let protocol = &mut self.protocol;
        match protocol.expect {
            // A command starts with the bits 01 (7.3.1.1). No token does
            // (7.3.3.2), so a host can also give up on a write before its data
            // and send a command instead. Other bytes are only clocks.
            Expect::Command | Expect::DataToken if starts_command => protocol.start_command(byte),
            Expect::Command => {}
            Expect::Argument(received) => {
                if let Some(slot) = protocol.argument.get_mut(usize::from(received)) {
                    *slot = byte;
                }
                protocol.expect = if received < 3 {
                    Expect::Argument(received + 1)
                } else {
                    Expect::CommandCrc
                };
            }
            Expect::CommandCrc => {
                protocol.expect = Expect::Command;
                self.execute();
            }
            Expect::DataToken => {
                if byte == START_BLOCK {
                    protocol.data.clear();
                    protocol.expect = Expect::Data;
                }
            }
            Expect::Data => {
                protocol.data.push(byte);
                if protocol.data.len() >= SD_BLOCK_BYTES {
                    protocol.expect = Expect::DataCrc(0);
                }
            }
            Expect::DataCrc(0) => protocol.expect = Expect::DataCrc(1),
            Expect::DataCrc(_) => {
                protocol.expect = Expect::Command;
                self.finish_write();
            }
        }
    }

    /// Carries out the command just received (Tables 7-3 and 7-4).
    fn execute(&mut self) {
        let protocol = &mut self.protocol;
        let contents = self.contents.as_deref().unwrap_or_default();
        let argument = u32::from_be_bytes(protocol.argument);
        // CMD55 affects only the command straight after it (4.3.9.1).
        let after_app_cmd = std::mem::take(&mut protocol.after_app_cmd);

        match protocol.command {
            // GO_IDLE_STATE
            0 => {
                protocol.status = R1_IDLE;
                protocol.interface_checked = false;
                protocol.respond_r1(0);
            }
            // SEND_IF_COND. On a voltage mismatch the card still answers in
            // SPI mode, with the voltage field zero (Table 7-5).
            8 => {
                let [_, _, voltage, pattern] = protocol.argument;
                let accepted = voltage & 0x0F == VOLTAGE_2V7_TO_3V6;
                protocol.interface_checked |= accepted;
                let voltage = if accepted { VOLTAGE_2V7_TO_3V6 } else { 0 };
                protocol.respond_r1_and_word(u32::from_be_bytes([0, 0, voltage, pattern]));
            }
            // SD_SEND_OP_COND. An SDHC card gets ready only for a host that
            // supports it (4.2.3), and HCS counts only after CMD8 (7.2.1).
            41 if after_app_cmd => {
                if protocol.interface_checked && argument & HOST_CAPACITY_SUPPORT != 0 {
                    protocol.status &= !R1_IDLE;
                }
                protocol.respond_r1(0);
            }
            // APP_CMD
            55 => {
                protocol.after_app_cmd = true;
                protocol.respond_r1(0);
            }
            // READ_OCR
            58 => {
                let ready = if protocol.is_idle() {
                    0
                } else {
                    OCR_POWERED_UP | OCR_HIGH_CAPACITY
                };
                protocol.respond_r1_and_word(ready | OCR_VOLTAGES);
            }
            // The commands below are not valid in the idle state (7.2.7).
            // SEND_CSD
            9 if !protocol.is_idle() => protocol.respond_r1_and_block(&csd(contents.len())),
            // SEND_CID
            10 if !protocol.is_idle() => protocol.respond_r1_and_block(&cid()),
            // READ_SINGLE_BLOCK
            17 if !protocol.is_idle() => {
                match block_range(argument).and_then(|range| contents.get(range)) {
                    Some(block) => protocol.respond_r1_and_block(block),
                    None => protocol.respond_r1(R1_PARAMETER_ERROR),
                }
            }
            // WRITE_BLOCK
            24 if !protocol.is_idle() => {
                if block_range(argument).is_some_and(|range| contents.get(range).is_some()) {
                    protocol.expect = Expect::DataToken;
                    protocol.respond_r1(0);
                } else {
                    protocol.respond_r1(R1_PARAMETER_ERROR);
                }
            }
            _ => protocol.respond_r1(R1_ILLEGAL_COMMAND),
        }
    }

    /// Stores the block just received and queues the data response (7.2.4,
    /// 7.3.3.1).
    ///
    /// CMD24 has checked the address already, but the contents may have been
    /// replaced since, and a loaded state may hold a block of any length.
    fn finish_write(&mut self) {
        let data = std::mem::take(&mut self.protocol.data);
        let target = block_range(u32::from_be_bytes(self.protocol.argument))
            .and_then(|range| self.contents.as_mut()?.get_mut(range));
        let response = match target {
            Some(block) if block.len() == data.len() => {
                block.copy_from_slice(&data);
                self.modified = true;
                DATA_ACCEPTED
            }
            _ => DATA_WRITE_ERROR,
        };
        self.protocol.respond(&[response]);
    }
}

/// Checks that an image of `len` bytes can be an SDHC card (5.3.3).
const fn check_image_size(len: usize) -> Result<(), SdImageError> {
    if len == 0 || !len.is_multiple_of(SD_IMAGE_UNIT) {
        Err(SdImageError::BadSize { len })
    } else if len / SD_IMAGE_UNIT > MAX_IMAGE_UNITS {
        Err(SdImageError::TooLarge { len })
    } else {
        Ok(())
    }
}

/// The bytes of a block. SDHC cards are addressed in blocks (4.3.14).
fn block_range(block: u32) -> Option<std::ops::Range<usize>> {
    let start = usize::try_from(block).ok()?.checked_mul(SD_BLOCK_BYTES)?;
    Some(start..start.checked_add(SD_BLOCK_BYTES)?)
}

/// The CID register (5.2). Only the product name and the CRC are filled in.
fn cid() -> [u8; 16] {
    let mut register = [0; 16];
    register[3..8].copy_from_slice(PRODUCT_NAME);
    seal_register(&mut register);
    register
}

/// The CSD register, version 2.0, for a card of `len` bytes (Table 5-16).
fn csd(len: usize) -> [u8; 16] {
    let c_size = (len / SD_IMAGE_UNIT).saturating_sub(1).min(0x3F_FFFF);
    let [.., size_high, size_middle, size_low] = c_size.to_be_bytes();
    let mut register = [
        0x40, // CSD_STRUCTURE 1
        0x0E, // TAAC
        0x00, // NSAC
        0x32, // TRAN_SPEED: 25 MHz
        0x5B, // CCC, high 8 bits of $5B5
        0x59, // CCC, low 4 bits; READ_BL_LEN 9
        0x00, // no partial or misaligned blocks; no DSR
        size_high,
        size_middle,
        size_low, // C_SIZE, 22 bits
        0x7F,     // ERASE_BLK_EN 1; SECTOR_SIZE $7F, high 6 bits
        0x80,     // SECTOR_SIZE, low bit; WP_GRP_SIZE 0
        0x0A,     // WP_GRP_ENABLE 0; R2W_FACTOR 2; WRITE_BL_LEN 9, high 2 bits
        0x40,     // WRITE_BL_LEN, low 2 bits; WRITE_BL_PARTIAL 0
        0x00,     // file format 0; not a copy; not write protected
        0x00,     // CRC, filled in below
    ];
    seal_register(&mut register);
    register
}

/// Fills in the last byte of a CID or CSD: the CRC7 of the other 15 bytes, then
/// a bit that is always 1 (5.2, 5.3.3).
fn seal_register(register: &mut [u8; 16]) {
    register[15] = crc7(&register[..15]) << 1 | 1;
}

/// CRC7, with the polynomial x^7 + x^3 + 1 (4.5).
fn crc7(bytes: &[u8]) -> u8 {
    // The remainder is kept in the top seven bits.
    let remainder = bytes.iter().fold(0, |crc, byte| {
        (0..8).fold(crc ^ byte, |crc: u8, _| {
            let shifted = crc << 1;
            if crc & 0x80 == 0 {
                shifted
            } else {
                shifted ^ (0x09 << 1)
            }
        })
    });
    remainder >> 1
}

/// CRC16, with the polynomial x^16 + x^12 + x^5 + 1 (4.5).
fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |crc, byte| {
        (0..8).fold(crc ^ u16::from(*byte) << 8, |crc: u16, _| {
            let shifted = crc << 1;
            if crc & 0x8000 == 0 {
                shifted
            } else {
                shifted ^ 0x1021
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HCS: u32 = HOST_CAPACITY_SUPPORT;

    /// One unit of contents in which every block differs.
    fn image() -> Vec<u8> {
        (0..SD_IMAGE_UNIT)
            .map(|i| u8::try_from((i / SD_BLOCK_BYTES * 7 + i) % 251).expect("below 256"))
            .collect()
    }

    /// A card straight after power-up.
    fn idle_card() -> SdCard {
        let mut card = SdCard::new();
        card.insert(image()).expect("a valid image");
        card
    }

    /// A card that has been through the start of Figure 7-2.
    fn ready_card() -> SdCard {
        let mut card = idle_card();
        assert_eq!(command(&mut card, 0, 0), [0x01]);
        assert_eq!(command(&mut card, 8, 0x1AA), [0x01, 0, 0, 0x01, 0xAA]);
        assert_eq!(command(&mut card, 55, 0), [0x01]);
        assert_eq!(command(&mut card, 41, HCS), [0x00]);
        card
    }

    fn send(card: &mut SdCard, index: u8, argument: u32) {
        card.write(0x40 | index);
        for byte in argument.to_be_bytes() {
            card.write(byte);
        }
        card.write(0xFF);
    }

    /// Everything the card has queued.
    fn drain(card: &mut SdCard) -> Vec<u8> {
        let left = card.protocol.response.len() - card.protocol.response_read;
        let bytes = (0..left).map(|_| card.read()).collect();
        assert_eq!(card.read(), 0xFF);
        bytes
    }

    fn command(card: &mut SdCard, index: u8, argument: u32) -> Vec<u8> {
        send(card, index, argument);
        drain(card)
    }

    fn send_block(card: &mut SdCard, block: &[u8]) {
        card.write(START_BLOCK);
        for byte in block {
            card.write(*byte);
        }
        card.write(0);
        card.write(0);
    }

    /// Checks the R1, token and CRC16 around a block, and returns the block.
    fn block_in(response: &[u8]) -> &[u8] {
        assert_eq!(response[..2], [0x00, 0xFE]);
        let (block, crc) = response[2..].split_at(response.len() - 4);
        assert_eq!(crc, crc16(block).to_be_bytes());
        block
    }

    /// Bits `high` to `low` of a 128-bit register, as the spec numbers them.
    fn slice(register: &[u8], high: u32, low: u32) -> u128 {
        let value = u128::from_be_bytes(register.try_into().expect("16 bytes"));
        value >> low & ((1 << (high - low + 1)) - 1)
    }

    #[test]
    fn section_4_5_crc7_examples() {
        assert_eq!(crc7(&[0x40, 0, 0, 0, 0]), 0b100_1010);
        assert_eq!(crc7(&[0x51, 0, 0, 0, 0]), 0b010_1010);
        assert_eq!(crc7(&[0x11, 0, 0, 0x09, 0]), 0b011_0011);
    }

    #[test]
    fn section_4_5_crc16_example() {
        assert_eq!(crc16(&[0xFF; 512]), 0x7FA1);
    }

    #[test]
    fn section_5_3_3_image_sizes() {
        let max = (32_usize << 30) - (80 << 20);
        assert_eq!(check_image_size(SD_IMAGE_UNIT), Ok(()));
        assert_eq!(check_image_size(max), Ok(()));
        for len in [0, 1, SD_IMAGE_UNIT - 1, SD_IMAGE_UNIT + 512] {
            assert_eq!(check_image_size(len), Err(SdImageError::BadSize { len }));
        }
        let len = max + SD_IMAGE_UNIT;
        assert_eq!(check_image_size(len), Err(SdImageError::TooLarge { len }));
    }

    #[test]
    fn section_5_3_3_a_bad_image_leaves_the_slot_alone() {
        let mut card = ready_card();
        send(&mut card, 58, 0);
        let before = card.clone();
        let error = card.insert(vec![0; 100]).expect_err("a bad size");
        assert_eq!(error, SdImageError::BadSize { len: 100 });
        assert!(error.to_string().contains("100 bytes"));
        assert_eq!(card, before);
    }

    #[test]
    fn section_5_3_3_csd_fields() {
        let mut card = ready_card();
        card.insert(vec![0; 3 * SD_IMAGE_UNIT])
            .expect("a valid image");
        command(&mut card, 8, 0x1AA);
        command(&mut card, 55, 0);
        command(&mut card, 41, HCS);
        let response = command(&mut card, 9, 0);
        let csd = block_in(&response);
        // Every row of Table 5-16, in order.
        for (high, low, value) in [
            (127, 126, 1),
            (125, 120, 0),
            (119, 112, 0x0E),
            (111, 104, 0),
            (103, 96, 0x32),
            (95, 84, 0b0101_1011_0101),
            (83, 80, 9),
            (79, 79, 0),
            (78, 78, 0),
            (77, 77, 0),
            (76, 76, 0),
            (75, 70, 0),
            (69, 48, 2),
            (47, 47, 0),
            (46, 46, 1),
            (45, 39, 0x7F),
            (38, 32, 0),
            (31, 31, 0),
            (30, 29, 0),
            (28, 26, 2),
            (25, 22, 9),
            (21, 21, 0),
            (20, 16, 0),
            (15, 15, 0),
            (14, 14, 0),
            (13, 13, 0),
            (12, 12, 0),
            (11, 10, 0),
            (9, 8, 0),
            (7, 1, u128::from(crc7(&csd[..15]))),
            (0, 0, 1),
        ] {
            assert_eq!(slice(csd, high, low), value, "bits {high} to {low}");
        }
    }

    #[test]
    fn section_5_3_3_largest_c_size() {
        let csd = csd((32_usize << 30) - (80 << 20));
        assert_eq!(slice(&csd, 69, 48), 0xFF5F);
    }

    #[test]
    fn section_5_2_cid_fields() {
        let mut card = ready_card();
        let response = command(&mut card, 10, 0);
        let cid = block_in(&response);
        assert_eq!(cid.len(), 16);
        assert_eq!(&cid[3..8], b"EMU98");
        assert_eq!(slice(cid, 127, 104), 0);
        assert_eq!(slice(cid, 63, 8), 0);
        assert_eq!(slice(cid, 7, 1), u128::from(crc7(&cid[..15])));
        assert_eq!(slice(cid, 0, 0), 1);
    }

    #[test]
    fn section_7_2_1_initialisation_flow() {
        let mut card = idle_card();
        assert_eq!(command(&mut card, 0, 0), [0x01]);
        assert_eq!(command(&mut card, 8, 0x1AA), [0x01, 0, 0, 0x01, 0xAA]);
        assert_eq!(command(&mut card, 58, 0), [0x01, 0x00, 0xFF, 0x80, 0x00]);
        assert_eq!(command(&mut card, 55, 0), [0x01]);
        assert_eq!(command(&mut card, 41, HCS), [0x00]);
        assert_eq!(command(&mut card, 58, 0), [0x00, 0xC0, 0xFF, 0x80, 0x00]);
    }

    #[test]
    fn section_7_2_1_hcs_is_ignored_without_cmd8() {
        let mut card = idle_card();
        command(&mut card, 55, 0);
        assert_eq!(command(&mut card, 41, HCS), [0x01]);
    }

    #[test]
    fn section_4_2_3_no_hcs_keeps_the_card_idle() {
        let mut card = idle_card();
        command(&mut card, 8, 0x1AA);
        command(&mut card, 55, 0);
        assert_eq!(command(&mut card, 41, 0), [0x01]);
        // Once ready, the card stays ready.
        let mut card = ready_card();
        command(&mut card, 55, 0);
        assert_eq!(command(&mut card, 41, 0), [0x00]);
    }

    #[test]
    fn section_7_3_1_4_voltage_mismatch_echoes_only_the_pattern() {
        for voltage in [0b0000, 0b0010, 0b0011, 0b1000] {
            let mut card = idle_card();
            let response = command(&mut card, 8, voltage << 8 | 0x5A);
            assert_eq!(response, [0x01, 0, 0, 0, 0x5A]);
            command(&mut card, 55, 0);
            assert_eq!(command(&mut card, 41, HCS), [0x01]);
        }
    }

    #[test]
    fn section_7_3_1_3_reserved_argument_bits_are_ignored() {
        let mut card = idle_card();
        let response = command(&mut card, 8, 0xFFFF_F155);
        assert_eq!(response, [0x01, 0, 0, 0x01, 0x55]);
    }

    #[test]
    fn section_7_2_7_data_commands_are_illegal_while_idle() {
        let mut card = idle_card();
        for index in [9, 10, 17, 24] {
            assert_eq!(command(&mut card, index, 0), [0x05], "CMD{index}");
        }
    }

    #[test]
    fn section_7_2_7_cmd0_returns_to_idle() {
        let mut card = ready_card();
        assert_eq!(command(&mut card, 0, 0), [0x01]);
        assert_eq!(command(&mut card, 17, 0), [0x05]);
        // CMD8 is needed again.
        command(&mut card, 55, 0);
        assert_eq!(command(&mut card, 41, HCS), [0x01]);
    }

    #[test]
    fn section_7_3_2_unsupported_commands_get_one_byte() {
        let supported = [0, 8, 9, 10, 17, 24, 55, 58];
        let mut card = ready_card();
        for index in (0..64).filter(|index| !supported.contains(index)) {
            assert_eq!(command(&mut card, index, 0), [0x04], "CMD{index}");
        }
    }

    #[test]
    fn section_4_3_9_1_cmd55_covers_one_command() {
        let mut card = idle_card();
        command(&mut card, 8, 0x1AA);
        // CMD41 alone is not a command.
        assert_eq!(command(&mut card, 41, HCS), [0x05]);
        // ACMD58 is not defined, so it is CMD58, and it uses up the CMD55.
        command(&mut card, 55, 0);
        assert_eq!(command(&mut card, 58, 0).len(), 5);
        assert_eq!(command(&mut card, 41, HCS), [0x05]);
        // A second CMD55 leaves the next command an application command.
        command(&mut card, 55, 0);
        command(&mut card, 55, 0);
        assert_eq!(command(&mut card, 41, HCS), [0x00]);
    }

    #[test]
    fn section_7_2_3_single_block_read() {
        let mut card = ready_card();
        // Addresses count blocks, not bytes (4.3.14).
        for block in [0, 1, 1023] {
            let response = command(&mut card, 17, block);
            let start = usize::try_from(block).expect("a small number") * 512;
            assert_eq!(block_in(&response), &image()[start..start + 512]);
        }
        assert!(!card.is_modified());
    }

    #[test]
    fn section_7_3_2_1_out_of_range_is_a_parameter_error() {
        let mut card = ready_card();
        for block in [1024, u32::MAX] {
            assert_eq!(command(&mut card, 17, block), [0x40]);
            assert_eq!(command(&mut card, 24, block), [0x40]);
        }
        // The refused write is not waiting for data.
        send_block(&mut card, &[0; 512]);
        assert_eq!(card.read(), 0xFF);
        assert_eq!(card.image(), Some(&image()[..]));
        // The error is gone from the next response (7.3.4).
        assert_eq!(command(&mut card, 55, 0), [0x00]);
    }

    #[test]
    fn section_7_2_4_single_block_write() {
        // Data that looks like commands and tokens is still data.
        let block: Vec<u8> = [0x40, 0xFE, 0xFF, 0x00].repeat(128);
        let mut card = ready_card();
        assert_eq!(command(&mut card, 24, 3), [0x00]);
        card.write(0xFF);
        assert!(!card.is_modified());
        send_block(&mut card, &block);
        assert_eq!(drain(&mut card), [0x05]);
        assert!(card.is_modified());

        let mut expected = image();
        expected[3 * 512..4 * 512].copy_from_slice(&block);
        assert_eq!(card.image(), Some(&expected[..]));
        assert_eq!(block_in(&command(&mut card, 17, 3)), block);
    }

    #[test]
    fn section_7_3_3_1_write_error_when_the_block_has_gone() {
        let mut card = ready_card();
        command(&mut card, 24, 3);
        card.restore_contents(vec![0; 512]);
        send_block(&mut card, &[1; 512]);
        assert_eq!(drain(&mut card), [0x0D]);
        assert!(!card.is_modified());
    }

    #[test]
    fn section_7_3_3_2_only_start_block_starts_the_data() {
        let mut card = ready_card();
        command(&mut card, 24, 0);
        for byte in [0xFF, 0xFC, 0xFD, 0x00] {
            card.write(byte);
            assert_eq!(card.protocol.expect, Expect::DataToken);
        }
        card.write(0xFE);
        assert_eq!(card.protocol.expect, Expect::Data);
    }

    #[test]
    fn section_7_2_4_a_command_abandons_a_write_without_data() {
        let mut card = ready_card();
        command(&mut card, 24, 0);
        assert_eq!(command(&mut card, 0, 0), [0x01]);
        assert_eq!(card.protocol.expect, Expect::Command);
    }

    #[test]
    fn section_7_3_1_1_commands_start_with_01() {
        let mut card = idle_card();
        send(&mut card, 58, 0);
        assert_eq!(card.read(), 0x01);
        // These are not commands, so the response is still there.
        for byte in [0x00, 0x80, 0xFF] {
            card.write(byte);
        }
        assert_eq!(drain(&mut card), [0x00, 0xFF, 0x80, 0x00]);
    }

    #[test]
    fn section_7_3_1_1_a_new_command_replaces_unread_bytes() {
        let mut card = ready_card();
        send(&mut card, 17, 0);
        card.read();
        assert_eq!(command(&mut card, 55, 0), [0x00]);
    }

    #[test]
    fn section_7_2_2_command_crc_is_not_checked() {
        let mut card = idle_card();
        for byte in [0x40, 0, 0, 0, 0, 0x00] {
            assert_eq!(card.read(), 0xFF);
            card.write(byte);
        }
        assert_eq!(drain(&mut card), [0x01]);
    }

    #[test]
    fn section_7_2_7_power_up_and_the_empty_slot() {
        let mut card = SdCard::new();
        assert_eq!(card.image(), None);
        send(&mut card, 0, 0);
        assert_eq!(card.read(), 0xFF);
        assert_eq!(card, SdCard::default());
        assert_eq!(card.eject(), None);

        let mut card = ready_card();
        command(&mut card, 24, 0);
        send_block(&mut card, &[9; 512]);
        card.reset();
        assert_eq!(card.protocol, Protocol::default());
        assert!(card.is_modified());
        assert_eq!(card.image().expect("a card")[..512], [9; 512]);

        let contents = card.eject().expect("a card");
        assert_eq!(contents[..512], [9; 512]);
        assert_eq!(card, SdCard::new());
    }

    /// The whole saved form of a card, as postcard writes it.
    fn save(card: &SdCard) -> Vec<u8> {
        postcard::to_allocvec(card).expect("it saves")
    }

    #[test]
    fn section_7_2_7_saved_form_at_power_up() {
        assert_eq!(
            save(&idle_card()),
            [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            "status, expect, command, argument, data, response, read, flags"
        );
    }

    #[test]
    fn section_7_3_1_1_saved_form_inside_a_command() {
        let mut card = idle_card();
        command(&mut card, 8, 0x1AA);
        command(&mut card, 55, 0);
        for byte in [0x69, 0x40, 0x12] {
            card.write(byte);
        }
        assert_eq!(
            save(&card),
            [1, 1, 2, 41, 0x40, 0x12, 0, 0, 0, 0, 0, 1, 1],
            "two argument bytes received"
        );
    }

    #[test]
    fn section_7_2_4_saved_form_inside_a_write() {
        let mut card = ready_card();
        command(&mut card, 24, 3);
        let mut saved = save(&card);
        assert_eq!(saved, [0, 3, 24, 0, 0, 0, 3, 0, 1, 0, 1, 1, 0]);

        card.write(0xFE);
        card.write(0x77);
        saved = save(&card);
        assert_eq!(saved, [0, 4, 24, 0, 0, 0, 3, 1, 0x77, 1, 0, 1, 1, 0]);

        // A loaded card carries on where it stopped.
        let mut loaded: SdCard = postcard::from_bytes(&saved).expect("it loads");
        assert_eq!(loaded.image(), None);
        loaded.restore_contents(image());
        assert_eq!(loaded, card);
        for _ in 1..512 {
            loaded.write(0x77);
        }
        assert_eq!(loaded.protocol.expect, Expect::DataCrc(0));
        loaded.write(0);
        assert_eq!(save(&loaded)[1..3], [5, 1]);
        loaded.write(0);
        assert_eq!(drain(&mut loaded), [0x05]);
        assert_eq!(
            loaded.image().expect("a card")[3 * 512..4 * 512],
            [0x77; 512]
        );
    }

    #[test]
    fn section_7_2_8_any_saved_state_is_safe_and_recovers() {
        let expects = [
            Expect::Command,
            Expect::Argument(0),
            Expect::Argument(4),
            Expect::Argument(u8::MAX),
            Expect::CommandCrc,
            Expect::DataToken,
            Expect::Data,
            Expect::DataCrc(0),
            Expect::DataCrc(u8::MAX),
        ];
        for expect in expects {
            for command_index in [0, 8, 9, 10, 17, 24, 41, 58, u8::MAX] {
                for (status, data_len, response_read, contents_len) in [
                    (0, 0, usize::MAX, 0),
                    (0, 511, 0, 700),
                    (0xFE, 2000, 5, SD_IMAGE_UNIT),
                    (0xFF, 512, 1, 513),
                ] {
                    for argument in [[0; 4], [0, 0, 0, 1], [0xFF; 4]] {
                        let protocol = Protocol {
                            status,
                            expect,
                            command: command_index,
                            argument,
                            data: vec![1; data_len],
                            response: vec![2; 3],
                            response_read,
                            interface_checked: true,
                            after_app_cmd: true,
                        };
                        let saved = postcard::to_allocvec(&protocol).expect("it saves");
                        let mut card: SdCard = postcard::from_bytes(&saved).expect("it loads");
                        assert_eq!(card.protocol, protocol);
                        card.write(0);
                        assert_eq!(card.read(), 0xFF);
                        card.restore_contents(vec![0; contents_len]);
                        // Enough to finish any block, then a reset command.
                        for _ in 0..600 {
                            card.read();
                            card.write(0xFF);
                        }
                        assert_eq!(command(&mut card, 0, 0), [0x01]);
                    }
                }
            }
        }
    }
}
