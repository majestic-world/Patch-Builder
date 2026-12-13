# Patch Builder

## System Overview

Desktop tool that turns a game client folder (for example, Lineage 2) into an Update tree that Launchers download from any HTTP server or CDN.

1. **Scan** hashes every file in the Source with the selected algorithms and compares it with the `manifest.json` already in the Update tree. It runs when the app opens, when a folder or hash selection changes, and on Rescan.
2. **Build** applies the in-memory Plan: it zips only New and Changed files, deletes Archives for removed files, and writes the Manifest last.
3. **Deploy** publishes a completed Update tree to Linux over SSH. Use the arrow beside Deploy to save the server, destination and credentials. Verify the first SSH fingerprint out of band. Subsequent deployments take one click. See [Docker setup and test credentials](./DEPLOY.md).

```text
Source/                      Update tree/
  system/Fonts.utx     ->      system/Fonts.utx.zip
  Maps/23_21.unr       ->      Maps/23_21.unr.zip
                               manifest.json
```

The Manifest is the Launcher's entry point:

```json
{
  "version": 2,
  "hash_algorithm": "blake3+crc32",
  "files": [
    {
      "path": "system/Fonts.utx",
      "size": 29779558,
      "hash": "<BLAKE3 hex>",
      "crc32": "<CRC32 hex>"
    }
  ]
}
```

A Launcher compares these entries with the player's installation and downloads `path + ".zip"` for each differing file. CRC32 detects accidental corruption but is not a cryptographic hash.

## Local Interface & Invariants

- The root Cargo package is the Rust 2024 binary `patch-builder`; its release profile uses optimization level 3, disables cross-crate LTO, and keeps 16 code-generation units. [`Cargo.toml:package`, `Cargo.toml:profile.release`]
- `make build` is the default Make target. It runs `tools/build.ps1` with PowerShell 7 and publishes the optimized binary as `dist/Builder.exe`. [`Makefile:build`]
- On Windows the Cargo build script renders the Patch Builder icon at eight sizes and embeds it in the executable. [`build.rs:main`, `build.rs:ICON_SIZES`, `build.rs:write_ico`]
- Release builds omit `target-cpu=native`; the binary must remain usable on publishers' machines other than the build host. [`Cargo.toml:profile.release`]

## Subdirectories & System Boundaries

- [Application core](./src/README.md) — Scan, Plan, Build, Manifest persistence, comparison tree, settings, and the GPUI workbench.

## Global Invariants

- BLAKE3 is the default. A publisher may select BLAKE3, CRC32, or both, but at least one remains selected. `hash_algorithm` is respectively `blake3`, `crc32`, or `blake3+crc32`. [`src/manifest.rs:HashAlgorithm`, `src/workbench.rs`]
- With one algorithm, `hash` contains that algorithm's value. With both, `hash` contains BLAKE3 and `crc32` contains CRC-32/ISO-HDLC as eight lowercase hexadecimal digits. All hashes and `size` describe the uncompressed Source file. [`src/scan.rs:Hashes::selected`, `src/scan.rs:Hashers::finish`, `src/manifest.rs:Entry`]
- Manifest `version` starts at 1 and grows only when the file list or selected algorithms change. Unchanged Archives remain reusable. [`src/scan.rs:Plan::next_version`, `src/comparison.rs:FileStatus::Unchanged`]
- A Build applies the last Scan's Plan. It refuses to publish when the Update-tree Manifest changed after Scan or a file being archived no longer matches its scanned size and hashes. [`src/build.rs:run`, `src/build.rs:write_archive`]
- Archives are replaced from temporary files, and `manifest.json` is atomically replaced only after every Archive it lists exists. [`src/build.rs:write_archive`, `src/build.rs:run`, `src/manifest.rs:write`]
- A Launcher must support the selected Manifest format. Manifest and Archive paths preserve Source letter case and use `/` separators so the generated URLs match case-sensitive storage. [`src/scan.rs:relative_path`, `src/manifest.rs:archive_path`]

## Global Side Effects

- Scan recursively reads and hashes the Source, reads the current Manifest, and may decompress an existing Archive to verify BLAKE3; it does not write the Update tree. [`src/scan.rs:run`, `src/scan.rs:archive_matches_blake3`]
- Build writes one deflated Archive per New or Changed file, removes obsolete Archives and empty directories, and replaces the Manifest last. [`src/build.rs:run`, `src/build.rs:write_archive`, `src/build.rs:remove_archive`]
- The application defaults to Dark and remembers the chosen appearance, folders, and hash algorithms. On Windows these settings are stored in `%APPDATA%\Patch Builder\settings.json`. For isolated runs, set `PATCH_BUILDER_CONFIG_DIR` to a separate configuration root. [`src/settings.rs:load`, `src/settings.rs:file`, `src/settings.rs:save`]
- The workbench shows the Source comparison next to the Build plan, including the Manifest version and Archives to re-zip, reuse, or remove. It uses native folder pickers and opens the Update tree in the system file manager after a successful Build.
- Deploy requires SSH command execution, `sh`, `flock`, `stat`, `b3sum` or POSIX `cksum`, and SFTP with OpenSSH's `posix-rename` extension. It compares the actual compressed bytes by size and BLAKE3, falling back to CRC32 if `b3sum` is unavailable. This choice is independent of the Manifest's Source hashes. Files are replaced individually, Manifest last. Extra remote files are never deleted.
- During comparison, the file count tracks completed checks. The percentage counts bytes hashed locally and confirmed by server checksums, not uploads. The dialog shows which server hash is pending and how long Deploy has been running. Upload progress starts separately only when files differ.
- On Windows, the SSH profile, password, optional key passphrase and pinned host fingerprint are protected with DPAPI in `deploy.dat` alongside the preferences. The private key is read from its original path. **Forget connection** removes the saved profile and pin.
- Scan and Build use half the available logical processors, rounded down to a minimum of one and capped at 12 workers. On Windows they run below normal priority. Build favors faster ZIP compression over the smallest possible download; existing Archives are not recompressed just to change the compression level.

## Technology

- Rust 2024
- [GPUI](https://gpui.rs) for the UI, with embedded Inter and JetBrains Mono fonts
- BLAKE3 and CRC32 for hashing, Rayon for parallel work, and `zip` with zlib-rs for Deflate
- serde and serde_json for the Manifest and saved settings; rfd for native folder pickers

## Usage

Windows build prerequisites: Rustup, MSVC x64, and the Windows SDK. Rustup selects the pinned toolchain automatically.

```sh
make build              # optimized binary: dist/Builder.exe (needs PowerShell 7)
cargo run               # debug build
cargo run -- --preview  # read-only sample, no access to real folders or preferences
```

## Documentation

- [`GLOSSARY.md`](./GLOSSARY.md) defines Source, Archive, Manifest, Update tree, Scan, Plan, Build, and Launcher.
- [`docs/adr/`](./docs/adr/) records architectural decisions.

## System Verification

- Run: `cargo test`
