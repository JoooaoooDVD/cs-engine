# CS Engine v2 Android video settings

Open **Options → Video Settings → Auto Setup...**. Select your phone's
advertised RAM on the dedicated setup page: **4 GB**, **6 GB**, **8 GB** or
**High-end**. The profile applies immediately and saves; it does not list
each changed option on that page. You can still adjust details in Video
Settings or Advanced Graphics. The background remains translucent in-world.

| Choice | Render distance | World resolution |
|---|---:|---:|
| 4 GB | 4 chunks | 70% |
| 6 GB | 8 chunks | 80% |
| 8 GB | 12 chunks | 90% |
| High-end | 16 chunks | 100% |

These are starting points, not benchmarks: RAM does not reveal GPU speed,
thermal limits or available memory. Profiles don't guarantee FPS. Manual
quality changes mark the profile Custom; selecting it again reapplies it.
Setup also sets simulation distance, quality and cave culling, disables distant
terrain, improved transparency and TAA/upscaling, and resets workers and upload
limits to Auto. Smooth lighting is off on the 4/6 GB profiles. It preserves
FPS cap, VSync, battery mode, entity culling and the performance overlay.
Nothing is applied on startup without a selection.

When VSync is off and the in-world FPS limit is Unlimited, the system-default
Android refresh preference requests 120 Hz. This is an Android hint, not an
FPS cap or a guarantee: the OS, panel, driver, thermals and surface present
mode can still limit frames. An explicit launcher refresh preference is kept.
Battery mode intentionally caps gameplay to 60 FPS. Out-of-world menus have a
separate 60 FPS cap. With a FIFO-only surface, presentation remains synced.

Advanced Graphics retains the existing categorized controls. World resolution
multiplies the launcher render scale: a launcher scale of 75% and world scale
of 80% give roughly 60% of display width and height. Lower scales may reduce
GPU load but soften the image. The performance overlay can show FPS, frame/CPU/
GPU times, a 1% low from up to 160 frames, and an optional graph. Battery mode
caps FPS and reduces workers. Android's Auto upload budget remains adaptive.

The title restores the original Minecraft-style logo and the built-in CS EDITION
texture, native buttons, and animated splash. Branding and version remain in the
small footer. The project is unofficial and not affiliated with Mojang or
Microsoft. Visual layout and performance still require testing on real phones.

## Upload scheduling regression check

Pending terrain meshes are prioritized nearest first. Once ordered, a stationary
backlog is not sorted again until a new mesh is queued or the player moves to a
new chunk. Removing stale entries and uploading from the end keep the ordering.
This saves CPU work in that specific case; it does not guarantee a frame-rate
gain. `tools/bench_upload_order.rs` is a reproducible CPU-only microbenchmark,
not a phone benchmark, and excludes queue filtering and GPU upload time.
