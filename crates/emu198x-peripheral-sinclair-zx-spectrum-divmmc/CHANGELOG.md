# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.3](https://github.com/emu198x/peripheral-sinclair-zx-spectrum-divmmc/compare/emu198x-peripheral-sinclair-zx-spectrum-divmmc-v0.1.2...emu198x-peripheral-sinclair-zx-spectrum-divmmc-v0.1.3) - 2026-12-24

### Added

- write the paging from the DivIDE documents and move to MIT or Apache-2.0

## [0.1.2](https://github.com/emu198x/peripheral-sinclair-zx-spectrum-divmmc/compare/emu198x-peripheral-sinclair-zx-spectrum-divmmc-v0.1.1...emu198x-peripheral-sinclair-zx-spectrum-divmmc-v0.1.2) - 2026-12-24

### Fixed

- *(divmmc)* write the SD card from the SD Association's specification

## [0.1.1] - 2026-12-02

### Changed

- Released from its own repository, [emu198x/peripheral-sinclair-zx-spectrum-divmmc](https://github.com/emu198x/peripheral-sinclair-zx-spectrum-divmmc), with its history. No change to the code since 0.1.0.

## 0.1.0

### Added

- Implements the `Peripheral` trait from `emu198x-bus-sinclair-zx-spectrum`,
  where it moved from the family's glue crate; the crate no longer depends on
  `common-sinclair-zx-spectrum`.
- First release under the `emu198x-peripheral-sinclair-zx-spectrum-divmmc` name. Until now the crate was
  `peripheral-divmmc`, versioned with the Emu198x suite and unpublished.
