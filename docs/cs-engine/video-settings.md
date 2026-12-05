# CS Engine v2 Android video settings

Open **Options → Video Settings → Auto Setup...**. Video Settings uses the
Minecraft-style layout, buttons and sliders, with a translucent in-world
background. On the Auto Setup page, tap **Auto** to choose and apply a starting
profile from Android's OS-reported total usable RAM. If RAM cannot be read,
no settings are changed and the page asks you to choose a profile instead.
Alternatively tap **4 GB**, **6 GB**, **8 GB** or **High-end** yourself.

| Choice | Render distance | World resolution |
|---|---:|---:|
| 4 GB | 4 chunks | 70% |
| 6 GB | 8 chunks | 80% |
| 8 GB | 12 chunks | 90% |
| High-end | 16 chunks | 100% |

RAM detection is a rough starting point: device-reported usable RAM differs
from advertised RAM and tells us nothing about GPU speed, thermal limits, or
free memory. Profiles are not automatic benchmarks and don't guarantee FPS.
The player can adjust settings afterward; a manual quality change marks the
profile Custom. Choosing a profile again reapplies it. Setup also sets the
existing preset's simulation distance, quality, and culling options; disables
distant terrain and TAA/upscaling; and resets workers and upload limits to
Auto. It preserves FPS cap, VSync, battery mode and the performance overlay.
It does not run on startup or replace settings without a button press.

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
