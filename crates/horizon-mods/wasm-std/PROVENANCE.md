# horizon-wasm-std.wasm

The shared std member every new-ABI (`api = "0.2"`) registry mod links
against: Rust std + allocator + `horizon_group_state`, built as a PIC wasm
shared module by upstream Horizon's `cargo horizon-mod wasm-std`
(`-Zbuild-std=std,panic_abort`, `--export-all --no-gc-sections`).

- Source build: horizon-rust/horizon nightly, commit
  `7ec3f5b46c2cd06bff377e8080bffef3e7edff19` (game 26.3, SDK 2026-12-13)
- Toolchain (must match the mods' `[wasm] toolchain`):
  `rustc 1.99.1 (58cf8f9c35b355199727627d07ae34a4e2846d67)`, LLVM 23.1.1
- Taken from: https://github.com/horizon-rust/horizon/releases/download/nightly/horizon-linux-x86_64.tar.gz
  (member `horizon-linux-x86_64/horizon-wasm-std.wasm`), 2026-12-15
- SHA-256 of these bytes:
  3c647d91c7c943ffb65a31ec406392de328daa7a6d2779e44e71c3561068b7dc
- License: MIT (Horizon) + MIT/Apache-2.0 (Rust std); not Mojang content.

Updating: when the registry's mods move to a newer pinned toolchain, take
the matching member from the upstream release whose `sdk.json` `toolchain`
equals their `[wasm] toolchain`, replace the bytes and the hash above, and
re-run the loader tests plus the real-mod harness. The nightly tag moves;
the SDK commit recorded here is the pin.
