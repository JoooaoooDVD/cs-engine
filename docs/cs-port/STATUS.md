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
it only checks path syntax, does not prepare resources or enforce profile isolation, and is not a working bridge.

The original CS identity crate, CS Friends backend and e4mc relay crate are now
in this branch and exposed to the Sunrise client. CS Friends screen/backend wiring
and the CS Launcher bridge are not yet connected. Newly created Friends identity
tokens use OS randomness, preserve existing identities, and fail rather than
silently replace an unreadable identity. This is not a security audit.

The existing in-game Friends screen now offers an explicitly opt-in e4mc public
address, warns that anyone with the address may join, lets the player copy or
stop it, and ties relay teardown to LAN/world closure. Invite-code and public
sharing are mutually exclusive. Guest policy, CS Friends list/chat/invites and
launcher notifications still need integration and live-device testing.

The CI now builds a `.so` set, not an APK. Because Sunrise's native SDK uses
multiple dynamically linked Rust libraries, it also collects the dependency
closure and checks the emulated TLS runtime. Its experimental artifact is
explicitly marked not compatible with CS Launcher; a filename change alone is
not a host bridge. This is not a release and does not include engine data.

The CS EDITION sprite generator and atlas hook are ported from CS Engine. It
changes only the known vanilla texture, preserving a resource pack's own
edition banner. The automated texture tests do not substitute for a phone
visual check.

The experimental `.so` now exports CS `nativeVersion`, a fail-closed
`nativeReady` that always returns false until the CS host bridge is ready, and a
`nativeInstall` that explicitly reports that the installer is not integrated.
The separate launch-contract crate constructs and validates a restricted
Sunrise argument vector, but is still not connected to Android startup. Host
input, actual install, session transfer and launch remain incomplete; these
new symbols are not evidence of launcher compatibility.

A resource-only helper checks `home/resources` against `home/preparer/kit`,
but is deliberately not used as the launcher readiness signal: complete files
alone do not establish a working host. Extra launch arguments are rejected
rather than passed through until their Sunrise meanings can be validated.

The experimental engine now accepts launcher cursor, look, button and wheel
JNI calls into a bounded queue consumed by Sunrise's Android game input loop.
On overflow it releases the host buttons rather than silently losing releases;
invalid non-finite coordinates are ignored. This is only the pointer path:
key/text input, `nativeHostReleaseAll`, startup, installer, host polling,
launcher packaging and lifecycle still need integration. It is not a playable
launcher build and has not been tested on an Android device.

The experimental host input now also queues bounded Minecraft-named keyboard
presses/releases and committed UTF-8 text, and dispatches them on the Android
game thread through Sunrise's normalized key/IME handlers. Queue overflow and
`nativeHostReleaseAll` request release of previously delivered host keys and
buttons. CS commands, host polling, keyboard visibility and startup remain
unimplemented; cross-device input, ordering relative to pointer events and
Android lifecycle have not been tested. This is not a readiness signal.

The restricted CS `cs_launch` intent is now read by the Android startup path,
using the same parser tested by `tools/cs-launch-contract`. It requires the
specific non-exported CS Starling activity, canonical isolated instance and
private resource/session paths, current prepared resources and a supported
argument subset. Invalid requests fail closed; session details are not logged.
The existing CS launcher sends host-input and display/appearance overrides
that this route still rejects. No Starling activity or installer is packaged in
the launcher yet; this is an untested experimental startup path, not Play.

A thread-safe snapshot reports captured-pointer and focused-text bits for the
CS overlay. Microphone and skin-request bits remain unsupported and unset.
This has not been validated against a live CS activity or Android lifecycle.

The Android setup workflow also constructs and verifies the actual
`prepare-kit.zip` (pinned Sunrise exporter classes, no game jars) and ARM64
Java/Javac helper executables. These are experimental build inputs only: the
CS launcher still does not package or invoke a working Starling installer.

The experimental engine now includes an Android setup entry point that checks
a short-lived Microsoft session's ownership and matching profile with Mojang,
downloads the pinned and hash-verified game inputs into a separate Starling
folder, and runs the actual Sunrise Android preparer. Its stage can be read via
JNI. It requires an initialized, non-exported `StarlingSetupActivity` and
packaged setup assets/helpers, neither of which exists in CS Launcher yet. It
has not run on a phone, and it cannot yet report a launcher-ready engine.
