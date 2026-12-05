# CS Engine v2 Android video settings

In a world the Video Settings screen is translucent and the world remains
visible without menu blur. The first page is intentionally short. Tap one of
**4 GB**, **6 GB**, **8 GB**, or **High-end** under Auto Setup to apply a
starting profile immediately. This is a manual choice, not RAM detection;
GPU speed and thermals vary, so adjust the result for your device.

| Choice | Render distance | World resolution |
|---|---:|---:|
| 4 GB | 4 chunks | 70% |
| 6 GB | 8 chunks | 80% |
| 8 GB | 12 chunks | 90% |
| High-end | 16 chunks | 100% |

These also apply existing quality and simulation settings from their respective
engine presets. Existing settings are not changed until a profile is selected.
FPS cap, battery mode and overlay are kept as the player set them. Tweaking a
profile-controlled option marks it Custom; select a profile again to reapply.
Advanced contains the categorized chunk, quality, display and performance
controls, including chunk upload budget and worker threads.

World resolution multiplies the launcher render scale: a launcher scale of 75%
and world scale of 80% give roughly 60% of display width and height. Lower
scales may reduce GPU load but soften the image. Profiles are starting points,
not promises of FPS or device compatibility.

The performance overlay can show FPS, frame/CPU/GPU times, a 1% low from up to
160 recent frames and an optional graph. Battery mode caps FPS and reduces
workers. Android's Auto upload budget remains adaptive. The title keeps the
player's Minecraft logo and shows Rust Edition, CS Engine v2 and Craft Studio;
the engine is unofficial and is not affiliated with Mojang or Microsoft.

For a meaningful comparison, use the same phone, world/route, launcher scale,
FPS cap and play duration. Check touch, scaling, persistence, lifecycle,
multiplayer, and thermal behavior on actual devices before release.
