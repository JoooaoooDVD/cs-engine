//! Starling's part of shader_packs.rs, out of Sunrise's file (tools/starling/move_out.py): what Starling
//! adds there lives here, so a sync with Sunrise meets only the `mod` line.
#![allow(clippy::wildcard_imports)]

#[allow(unused_imports)]
use super::*;

/// A pack the renderer is making on its own thread (`Renderer::load_shader_pack`): its ids,
/// which entity spans use once it draws.
pub(in super::super) struct Making {
    pub(super) ids: PackIds,
}

/// What the Auto profile does to a pack on this device. Packs written for a PC spend most of a
/// phone's frame on their pixels, water and shadow map, so it takes one of the pack's own light
/// profiles (Complementary on a Snapdragon 8 Gen 2 at distance 10: 46 ms of GPU on LOW, 28 ms on
/// VERYLOW), limits the shadow and the resolution, and has terrain draw its depth first. Which
/// profile is lightest is read from what the profiles set (`Values::profiles_by_cost`), not from
/// their names, so any pack that has profiles works.
pub(super) struct AutoProfile {
    /// Place among the pack's profiles, lightest first. A strong phone skips the very lightest
    /// when the pack has three or more (a profile that turns everything off looks like none).
    pub(super) rank: usize,
    pub(super) shadow_resolution: f64,
    pub(super) shadow_distance: f64,
}

impl AutoProfile {
    pub(super) fn here() -> Self {
        use sunrise_client::system_stats::Tier;
        match Tier::here().unwrap_or(Tier::High) {
            Tier::High => Self {
                rank: 1,
                shadow_resolution: 1024.0,
                shadow_distance: 64.0,
            },
            Tier::Mid => Self {
                rank: 0,
                shadow_resolution: 1024.0,
                shadow_distance: 64.0,
            },
            Tier::Low => Self {
                rank: 0,
                shadow_resolution: 512.0,
                shadow_distance: 64.0,
            },
        }
    }
}

/// The pack's option values: the chosen `profile` (`LOW`), then what the player chose on the
/// Shader Options page, which Auto's limits leave alone, then `SUNRISE_SHADER_OPTIONS` lists
/// values over it (`shadowDistance=64.0 SHADOW_QUALITY=0 !BLOOM`).
pub(super) fn picked_values(
    properties: &Properties,
    options: &BTreeMap<String, sunrise_shaders::PackOption>,
    name: &str,
    profile: &str,
    chosen: &BTreeMap<String, String>,
) -> sunrise_shaders::Values {
    let mut values = sunrise_shaders::Values::default();
    if profile == AUTO_PROFILE {
        let auto = AutoProfile::here();
        let ranked = sunrise_shaders::Values::profiles_by_cost(properties, options);
        let at = if ranked.len() > 2 { auto.rank } else { 0 };
        match ranked.get(at) {
            Some((found, cost)) => {
                log::info!(
                    "shader pack {name}: Auto picks profile `{found}` (cost {cost:.1}) of {}",
                    ranked
                        .iter()
                        .map(|(n, c)| format!("{n} {c:.1}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                values = sunrise_shaders::Values::profile(properties, found).unwrap_or_default();
            }
            None => log::info!("shader pack {name}: Auto finds no profile to start from"),
        }
        for (option, limit) in [
            ("shadowMapResolution", auto.shadow_resolution),
            ("shadowDistance", auto.shadow_distance),
        ] {
            if !chosen.contains_key(option) {
                values.cap(option, limit);
            }
        }
    } else if !profile.is_empty() {
        match sunrise_shaders::Values::profile(properties, profile) {
            Some(p) => values = p,
            None => log::warn!("shader pack {name}: no profile `{profile}`"),
        }
    }
    for (option, value) in chosen {
        values.set(option, value);
    }
    if let Ok(list) = std::env::var("SUNRISE_SHADER_OPTIONS") {
        values.parse_list(&list);
    }
    if !values.is_empty() {
        log::info!("shader pack {name}: option values {values:?}");
    }
    values
}

/// The programs a pack can't do without, of those its build left out (`notes`, as `PackPost`'s
/// build writes them: "gbuffers_terrain: skipped: ..."): the world's terrain and the passes that
/// make the final image. On OpenGL ES these are what the GPU refuses (the terrain reads its
/// vertices from 6 storage buffers where GLES allows 4; GLSL ES has no `noperspective`), and the
/// pack then drew the rest over a terrain that wasn't its own: black leaves and held items on an
/// Adreno 618 (#português, 01/12), a plain world on an Adreno 740.
pub(super) fn unfit_on_gl(notes: &[String]) -> Option<&'static str> {
    const NEEDED: [&str; 3] = ["gbuffers_terrain", "composite", "final"];
    NEEDED.into_iter().find(|program| {
        let skipped = format!("{program}: skipped");
        notes.iter().any(|n| n.starts_with(&skipped))
    })
}

/// The packs already said, this run, not to run on OpenGL ES: each is said once.
static SAID_UNFIT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

impl Game<'_> {
    /// A pack built on OpenGL ES without a program it can't do without (`unfit_on_gl`) doesn't
    /// run: the world stays as it is without a pack, in this dimension, and the chat says why once.
    /// It stays the picked pack, so it runs again once the game is back on Vulkan (the launcher's
    /// graphics API, or a start the game moved to OpenGL ES on its own). Returns whether it was
    /// held back.
    pub(in super::super) fn shader_pack_unfit(
        &mut self,
        name: &str,
        dimension: i32,
        notes: &[String],
    ) -> bool {
        let gl = self
            .renderer
            .as_ref()
            .is_some_and(|r| r.info.backend == wgpu::Backend::Gl);
        let Some(program) = gl.then(|| unfit_on_gl(notes)).flatten() else {
            return false;
        };
        log::warn!(
            "shader pack {name}: not run on OpenGL ES ({program} could not be made); it stays picked"
        );
        self.pack_ids = None;
        if let Some(renderer) = &mut self.renderer {
            // This dimension is marked loaded without a pack, so it is not built again.
            let _ = renderer.set_shader_pack(dimension, None, &[]);
        }
        let first = {
            let mut said = SAID_UNFIT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let first = !said.iter().any(|n| n == name);
            if first {
                said.push(name.to_owned());
            }
            first
        };
        if first {
            self.system_message(Text::colored(
                format!(
                    "Shader pack {name} can't draw the world on OpenGL ES, so it is off for now. \
                     It runs on Vulkan (Graphics API, in Diagnostics) and stays picked."
                ),
                0xFFAA00,
            ));
        }
        true
    }

    /// The world's resolution, of the screen's: the player's, and no more than Auto's while it
    /// runs a pack that isn't a light one.
    pub(in super::super) fn world_scale(&self) -> f32 {
        // Dynamic Resolution's scale where it is on, else the setting's.
        let chosen = super::super::frame_autotune::world_scale(
            &self.settings.sunrise,
            &self.dynamic_resolution,
        ) as f32
            / 100.0;
        match &self.shader_choice {
            Some((name, profile))
                if profile == AUTO_PROFILE
                    && !light_shader_pack(name)
                    && !sunrise_shader_api::package::is_pack(
                        &Self::shader_packs_dir().join(name),
                    ) =>
            {
                chosen.min(sunrise_client::graphics::auto_shader_scale())
            }
            _ => chosen,
        }
    }

    /// The device was lost with a pack picked: most likely its frames were too long for the
    /// driver, so the rebuilt renderer starts without it and it stays off at the next start,
    /// unless the player turned the safeguard off (Turn Off Heavy Packs, the Shaders page):
    /// then the pack stays picked and the rebuilt renderer loads it again. The message names the
    /// switch, so a player whose pack keeps turning itself off finds why.
    pub(in super::super) fn shader_pack_lost_device(&mut self) {
        if self.settings.sunrise.shader_pack.is_empty() {
            return;
        }
        self.pack_ids = None;
        self.pack_making = None;
        if !self.settings.sunrise.shader_pack_guard {
            let name = self.settings.sunrise.shader_pack.clone();
            log::warn!(
                "shader pack {name}: the graphics device was lost; it stays on (Turn Off Heavy \
                 Packs is off)"
            );
            self.system_message(Text::colored(
                format!(
                    "The GPU gave up with shader pack {name}; it stays on (Turn Off Heavy Packs \
                     is off)"
                ),
                0xFFAA00,
            ));
            return;
        }
        let name = std::mem::take(&mut self.settings.sunrise.shader_pack);
        log::error!("shader pack {name}: turned off after the graphics device was lost");
        self.settings.save(&Self::options_path());
        self.system_message(Text::colored(
            format!(
                "Shader pack {name} was too heavy for this device and was turned off. To keep it \
                 on, turn off Turn Off Heavy Packs in Settings > Shaders."
            ),
            0xFF5555,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::unfit_on_gl;

    /// On OpenGL ES a pack whose terrain or final passes were left out doesn't run; one that only
    /// lost a program it can do without (its shadow, a sky) still does.
    #[test]
    fn a_pack_without_its_terrain_or_final_passes_is_unfit_on_gl() {
        let notes = |lines: &[&str]| lines.iter().map(|l| (*l).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            unfit_on_gl(&notes(&[
                "gbuffers_terrain: skipped: TooManyBindings (StorageBuffers, limit 4, count 6)",
                "shadow: skipped: TooManyBindings",
            ])),
            Some("gbuffers_terrain")
        );
        assert_eq!(
            unfit_on_gl(&notes(&[
                "final: skipped: Validation Error (NOPERSPECTIVE_QUALIFIER)"
            ])),
            Some("final")
        );
        assert_eq!(
            unfit_on_gl(&notes(&["shadow: skipped: TooManyBindings"])),
            None
        );
        assert_eq!(
            unfit_on_gl(&notes(&["the hand draws with gbuffers_hand"])),
            None
        );
        assert_eq!(unfit_on_gl(&[]), None);
    }
}
