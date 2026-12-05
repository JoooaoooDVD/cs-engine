# Sunrise native compatibility: current state

This is not full `.smod` compatibility. CS must not execute or label Sunrise
native packages as compatible merely because a signed download succeeded.

## Working, deliberately narrow content adapter

The catalog exposes **Install recipes** only for signed project `wYVYophG`,
`jrftl` version `0.1.1`, package SHA-256
`ad10de68d2e39099fa670d4dec93c17c8d51bdd85c05e9d43e6bea940f2aca31`.
It independently transforms its three data files into a CS content package,
without extracting arbitrary ZIP paths or executing code. Enabling requires a
restart. Other versions, content mods and all native mods remain source-only.
This is specifically a recipe adapter; advancement, multiplayer behavior,
Android filesystem integration and gameplay are not verified on a phone.

CI exercises the actual signed release through the catalog download, checks
its integrity and manifest, reads the generated package with CS's package and
content readers, constructs a CS content overlay using pinned engine tables,
loads the real cooking recipes, and checks both furnace and smoker behavior.
The test is not a physical-device or graphical test.

## Why native `.smod` is not a loader toggle

The inspected Locator Heads 1.1.1 package targets Sunrise build
`814d486a73389a36d02a4e5b1e04e43edd13a439` and describes 355 used API surface
entries; LetMeIn 1.2.1 declares 201. Their hooks and clients use Sunrise's API,
not the older CS `native_hooks` or its pre-release mixin ABI. The newer Sunrise
native loader checks build and Rust compiler identity, shared Rust standard
library and allocator compatibility. Treating its `.so` as interchangeable
with CS would be unsound and can corrupt memory, worlds or account data.

A real solution needs, at minimum:

1. A licensed, versioned Sunrise-compatible API/host integrated with CS's
   client, server and render events and their actual semantics, not no-op stubs.
2. A CS SDK, pinned Rust toolchain and ABI, a secure build path for source mods,
   and arm64 artifacts bound to the precise CS engine build and mod set.
3. An Android launcher/library activation contract with verified artifacts,
   restart, crash rollback, recovery and user-visible native-code consent.
4. Dependency/conflict/side/version handling, secure archive validation and
   loading, mod settings and resource/content integration.
5. End-to-end tests for genuine native mods and device checks; a successful
   compilation or download is not proof of functioning gameplay.

The public Sunrise source is under PolyForm Shield plus Additional Terms,
including conditions for a fork and its launcher. Review product compliance
or obtain permission before using/distributing protected implementation code.
The adapter in this repository is independently implemented; no Sunrise host
code is copied. Starling's remote build service and launcher cannot be assumed
to accept CS builds or be usable as CS's deployment infrastructure.
