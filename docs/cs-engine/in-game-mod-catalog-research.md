# In-game mod catalog: compatibility investigation

Status: **the in-game catalog installs from the CS Engine registry, as CS
Launcher X does**. Options > Mods > Download mods
(`crates/horizon-client/src/game/mod_catalog.rs`) reads
`https://horizon-rust.github.io/horizon-mods/index.json`
(`horizon_mods::cs_registry`, the launcher's `CsEngineRegistry` contract:
first version per project, revoked ids skipped, HTTPS-only downloads, plain
file names). A download must match the registry's sha256, and a `.hmod` must
pass `Package::read` and the content fence before it is renamed into
`horizon-mods/`; installing writes the same `mod.<id>:true` line the launcher
writes, so both installers share one folder and one state file. Native mods
are offered only when this build compiled them in (`native_mod_ids`); resource
packs and shaders land in their folders and are turned on in their own
screens. Trust is HTTPS plus a pinned host allowlist plus the registry's
sha256, exactly the launcher's model — not the signed Sunrise index below.

The earlier Sunrise catalog (source-only saves and the one `jrftl` recipe
adapter) was replaced by this; `horizon_mods::sunrise_registry` and
`sunrise_content` remain as tested library code for that separate signed
format. The investigation below is kept for the record. See
`sunrise-native-gap.md`.

Starling's in-game Catalog opens from Mods, uses asynchronous searching, checks
packages before installation, and distinguishes content mods from native
mods. Its native mods use an architecture- and exact-build-specific build or
library service; Java Fabric/Forge code is not executed. See:

- https://github.com/starling-client/starling/pull/308
- https://github.com/starling-client/starling/blob/starling/docs/starling-catalog.md
- https://playhorizon.dev/docs/mods

CS Engine is not the same build as Starling. `cs-host` embeds an engine in CS
Launcher Plus and skips the Rust launcher's catalog UI. It currently compiles
native mixins into the engine at release time; there is no compatible Starling
per-mod library loader or build service. The current release manifest has an
empty `built` list. An arbitrary Starling/Sunrise native library must not be
loaded into this engine, even if its CPU architecture matches.

This tree already contains an Android launcher catalog backend
(`crates/horizon-client/src/android/catalog.rs`) and the desktop browser
(`launcher/src/browser/`), but they are not an in-game catalog. The launcher
backend's handling of native mods and its profile path must not be assumed
correct for cs-host. The Horizon index URL in this tree currently returns
HTTP 404. Sunrise publishes a signed schema-2 index; this tree's
`horizon_mods::index::SCHEMA` is 1 and its file-host/manifest checks target
Horizon. Changing only the URL would bypass the required compatibility and
trust work.

A complete integration needs: a verified source and pinned signing key; schema
and revocation checks; compatible game/API/architecture filtering; bounded,
asynchronous icon downloads with safe decoding and caching; size/hash and
package/manifest validation before atomic install; dependency/conflict handling;
the current profile's actual game directory; refresh/restart behavior; and
clear errors/offline retry. Native packages must be disabled unless the exact
CS build supports them. Icon, search, install, removal and restart need device
tests. Modrinth provides resource packs and metadata, but an arbitrary Java
mod JAR cannot be treated as an executable native CS Engine mod.

## Sunrise v2 groundwork

`horizon_mods::sunrise_registry` (optional `sunrise-registry` feature) parses
metadata only after verifying the four-line minisign signature over the exact
JSON bytes with the pinned registry public key. Responses are limited to 16 MiB;
the network caller must enforce the same limit while streaming, not only after
buffering. A signature proves origin and integrity, not freshness, absence of
malicious code, or compatibility. No download, icons, UI, installation, native
library loading, dependency resolution, expiry or rollback protection is
implemented by this module. `cs_installable` intentionally returns false for all
entries. `fits` refers to Sunrise build identifiers, not CS Engine builds.

The pinned key is published at
https://github.com/sunrise-org/sunrise-mods/blob/main/registry/index-key.pub.
The test fixture uses an unrelated disposable test key. CI checks verification,
tampering and compatibility fail-closed behavior. To additionally check a
fresh snapshot locally, set `CS_SUNRISE_SIGNED_SNAPSHOT` to a downloaded signed
index when running the `sunrise_registry::tests` test filter. Never make live
network access a requirement for the deterministic test suite.

## Native integration still needed

CS's native hook API and release-time source mixin application are separate
from Starling's newer per-mod host ABI and its alternate whole-engine build and
swap pipeline. `.smod` native packages contain source and a lockfile, not a
ready-to-load CS mod. A working solution needs an owned CS-specific build
service or independently verified, reproducible build artifacts for the exact
CS commit and Android ABI; controlled source compilation, an authenticated
artifact manifest, signing, robust recovery after a failed update and a
host/launcher agreed library-loading contract. The public Starling build list
was inspected and contained no matching CS commit. Source compilation executes
third-party code, so it requires isolated infrastructure and explicit user
consent; existing third-party service endpoints must not be assumed to accept
CS builds or safely run arbitrary mod code. Evaluate licensing before importing
Starling code. No Starling source was copied for this foundation.

## Real package and mixin probe

Tested with the CS source based on upstream commit
`9568c681dc2fa6c3ce56f361bf2c76a1828564ea` plus the local UI/registry patch.
These are package and source-transformation checks, **not** gameplay tests.

- Downloaded real GitHub release assets for Auto Login/LetMeIn and Locator
  Heads. The release digests matched the downloaded bytes. Run
  `python3 tools/probe_starling_mods.py` to re-download pinned versions into a
  temporary folder and exercise the actual CS readers. This executes no mod
  code and deletes the downloaded files afterward.
- The legacy `.hnmod` Auto Login 1.1.1 and Locator Heads 1.0.0 both pass
  `horizon_mods::index::native::Bundle::read`, but their manifest targets
  Horizon revision `ac874422ed8f892505ff73d67ae486ecfee7a516`. Being readable
  does not mean they can be applied, built, loaded or played.
- Auto Login 1.1.8 native `.hmod` is rejected by CS's `.hmod` reader (its
  modern manifest has fields such as `homepage` not in this older schema).
  Both tested Sunrise `.smod` files lack `horizon-mod.toml` and are rejected.
  These newer source packages are not legacy `.hnmod` bundles either.
- The exact CS mixin-tool pin, `4342a0bfbe71d4d14185528d64e496d6022f16a1`,
  was available from the public `arismoko/horizon-mixins` GitHub mirror; the
  original pinned host returned 404. After applying the **same experimental
  revision re-pin step used by CS's build script**, Locator Heads 1.0.0 was
  rejected by `horizon-mixins apply` with `E_HOOK_UNKNOWN` for
  `gui_layer_pre` (`layer_pre` injection). Thus it cannot be built by that
  CS source/tool combination without a real port. Re-pinning alone does not
  establish compatibility.
- Auto Login 1.1.1's analogous full-workspace apply did not finish under the
  1.9 GiB sandbox memory limit; it was stopped. Its compile and runtime
  compatibility are **unknown**, not a pass or a failure. Neither mod was built
  into an ARM64 CS library or tested on an Android device.

The released CS build manifest had no built native mods at the time inspected.
A dynamic `.so` from a different engine build must not be loaded just because
its package or architecture matches. Before enabling browser downloads as
runnable mods, demonstrate at least one exact-CS-build ARM64 native build,
launcher loading/recovery, gameplay behavior and a verified artifact chain.

## Experimental Locator Heads port (not yet compatible)

CS now has narrow `gui_layer_pre` and `gui_layer_post` source hooks for the
`minecraft:contextual_info_bar` layer. Pre can cancel the original contextual
bar; post still runs. Mount hearts and health remain outside that cancellation.
This is a CS extension only: it does **not** raise or imply Horizon native API
139, and the release-time `hooks` guard still rejects packages requiring 139.
Locator Heads is pinned to internal game fields too; the two named hooks do not
establish its source, ABI, compilation, security, or gameplay compatibility.
The stock engine continues to call no-op hooks. No mod has been enabled.

After adding the hooks, a real Locator Heads planner attempt did not finish
within 90 seconds with a 1.35 GB virtual-memory limit; no pass is claimed. The
unmodified host engine compiled with `cargo check -p horizon-client
--no-default-features --lib` after the extension. Offline tests check hook
placement, catalog naming, staging paths, pinned hashes, and revision handling.
They are not GPU or Android tests.

`Native mod compatibility probe` is a manually dispatched, read-only GitHub
Actions workflow. It downloads a SHA-256-pinned upstream Locator Heads source
bundle, applies the experimental re-pin in an isolated runner with the exact
pinned mixin tool and type-checks the modded source for arm64 CS host. It never
publishes artifacts, and intentionally does not report the mod compatible merely
because it can be downloaded or parsed. It executes the pinned third-party
native source and its dependencies during compilation, so it must run on a
throwaway runner without write credentials or secrets. Even a green type check
would still need a real modded Android build and device gameplay checks.

The mixin tool's upstream repository previously returned 404. The build script
now attempts an independently hosted GitHub mirror **at the same exact pinned
commit** only after upstream installation fails; if both fail, the build fails.
The mirror does not fix the separately unavailable old mod registry.

### GitHub probe results and follow-up

The first GitHub experiment successfully staged Locator Heads, but Android
`cargo check` failed: the shared game source was compiled under the Android
crate without the mod's generated crate dependency, and that version of the
mod referenced a missing remote-player UUID lookup. The follow-up adds a
validated, staged native-dependency bridge and an entity-to-profile UUID helper.
The bridge is applied only when native sources have already been staged; it
will not download or enable a mod. Compilation and gameplay must be re-tested.

The retried GitHub probe on the dependency-bridge change passed Android ARM64
`cargo check` with Locator Heads staged into the CS host. This demonstrates
source type compatibility for that exact version and commit, not a finished
library build, an installed mod, or correct rendering/gameplay. The stock
release still contains no downloaded Locator Heads mod. A subsequent probe also
builds (but does not publish) a modded ARM64 library; its result must be checked
in Actions. The in-game browser, native artifact distribution/verification and
real-device tests remain unimplemented.

## `.smod` inspection versus execution

The optional `sunrise-registry` code is linked in CS's client build. It checks
Sunrise's signed index and can **inspect**, without extraction, `.smod` bytes
against a registry release's size, SHA-256, in-game ID, version and package
kind. It bounds size and entry counts, checks the manifest and rejects common
unsafe or aliased archive paths. `tools/probe_starling_mods.py` verifies real
GitHub assets, including Clumps against the live signed registry. These checks
are deliberately not an installer or proof that any code is safe to run: ZIP
admission needs more work before mounting/extraction (including hidden ZIP
entries and platform-specific aliases), and a signature is not freshness or a
sandbox. There is an in-game source downloader and a narrow separately tested recipe
adapter, but no `.smod` native execution, icon UI, dependency resolution or
dynamic native-host ABI is provided by this module. CS must
continue to label all `.smod` releases unsupported until the required runtime
and exact-CS build chain exist.

Sunrise's native host depends on a broad, newer engine-specific mod API and
client, not just its ZIP format. The current Sunrise and Starling repositories
have additional licence terms; evaluate compatibility with the complete CS
product and obtain any required permission before importing their code. These
inspection routines are independently implemented and do not import that code.
