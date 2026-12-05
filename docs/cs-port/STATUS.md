# CS Engine port on Starling Preview: work in progress

This experimental branch starts at Starling's Sunrise-based `sync-sunrise-1`
commit `511d57422638d7464c77709079d055b39535a23a`.
It retains the upstream `LICENSE`, required notices and third-party licenses.
It is based on [Sunrise](https://github.com/sunrise-org/sunrise) and
[Starling](https://github.com/starling-client/starling).

This is **not yet CS Engine** and is not a drop-in replacement for CS Launcher
Plus. The existing production `main` and release stay untouched. No compatibility,
security, mobile performance or functional mod claim follows from compilation.

## Milestones

1. Build upstream staged ARM64 dynamic SDK baseline on GitHub Actions, without
   publishing its APK or using its online services. The workflow result is the
   authority on whether it compiles.
2. Port the CS `cs_launch` NativeActivity contract and installer and JNI/input
   methods, adapt them to Sunrise, and test all required host symbols. Native
   mod load/activation and recovery need a launcher contract: merely renaming
   the library is insufficient.
3. Migrate CS branding, title, video settings, Auto Setup and optimizations into
   the newer UI while keeping the native Sunrise content and mod pages intact.
4. Set up and secure our own per-exact-build native mod compilation and
   activation infrastructure, including isolated runners and crash recovery;
   do not assume permission to use Starling's update or build services.
5. Test real content and native `.smod` mods end-to-end and test on a phone.
   Release only after source/license and launcher compliance review.

The Sunrise license terms govern the Sunrise-based source in this branch; retain
all required attribution, notices, terms and third-party notices. Do not copy
this into the MIT-licensed CS main while presenting the result as MIT-only.

`tools/cs-launch-contract` captures and tests the existing launcher intent's
JSON shape and defaults without logging sessions. It is not wired into the game;
it does not validate paths or prepare resources and is not a working bridge.

The original CS identity crate, CS Friends backend and e4mc relay crate are now
in this branch and exposed to the Sunrise client. This is code integration only:
no CS Friends screen, world-sharing flow or CS Launcher bridge is connected yet.
The existing friends token generator uses process/time based entropy and needs a
security review before the CS Friends backend is made user-accessible.

The CI now builds a `.so` set, not an APK. Because Sunrise's native SDK uses
multiple dynamically linked Rust libraries, it also collects the dependency
closure and checks the emulated TLS runtime. Its experimental artifact is
explicitly marked not compatible with CS Launcher; a filename change alone is
not a host bridge. This is not a release and does not include engine data.

The CS EDITION sprite generator and atlas hook are ported from CS Engine. It
changes only the known vanilla texture, preserving a resource pack's own
edition banner. The automated texture tests do not substitute for a phone
visual check.
