# Changelog

## Unreleased

### Added

- Add persistent store and CLI over the component model (2026-12-06, `9f0ddcb`)

### Fixed

- mutex poison recovery via into_inner (2026-12-08, `161db79`)
- duration_since(UNIX_EPOCH).unwrap() -> unwrap_or_default (pre-epoch clock safety) (2026-12-08, `5c83a2a`)

### Changed

- system-configs-backup: real tar(1) backup/restore of system config paths (2026-12-07, `29fc9a5`)
