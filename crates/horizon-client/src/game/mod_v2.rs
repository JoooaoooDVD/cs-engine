//! The new-ABI mods' window into the game: their hooks run with a `Context2`
//! that answers reads from one cheap snapshot and collects draw ops, painted
//! afterwards by the HUD's own batch (or turned into `GuiDraw`s inside the
//! player list). A mod that traps stops through `Mods`, as a 0.1 mod does.

use super::Game;
use horizon_client::hud::HudBatch;

#[cfg(not(feature = "mods"))]
impl Game<'_> {
    pub(super) fn tick_mods_v2(&mut self) {}
    pub(super) fn draw_mods_v2(
        &mut self,
        _batch: &mut HudBatch,
        _corners: &mut horizon_client::extras_hud::Corners,
    ) {
    }
    pub(super) fn v2_layer_pre(&mut self, _: &str, _: &mut HudBatch, _: &mut bool) {}
    pub(super) fn v2_layer_post(&mut self, _: &str, _: &mut HudBatch) {}
    pub(super) fn register_v2_sprites(&mut self) {}
    pub(super) fn v2_health_hud(
        &mut self,
        _: &horizon_client::hud_layout::HealthInputs,
        _: i32,
        _: i32,
        _: &mut Option<Vec<horizon_client::hud_layout::GuiDraw>>,
    ) {
    }
}

#[cfg(feature = "mods")]
use {
    horizon_client::{
        hud_layout::{GuiDraw, PoseOp},
        text::Text,
    },
    horizon_mods::wasm2::{
        Context2, DrawOp, PoseTrack,
        wire::{Reader, Writer},
    },
    std::{cell::RefCell, rc::Rc, sync::Arc},
};

/// What a hook may read, copied once per pass so every mod's context shares it.
#[cfg(feature = "mods")]
#[derive(Clone)]
pub(super) struct V2Data {
    gui: [f32; 2],
    font_widths: Arc<[f32]>,
    uuid: u128,
    food: i32,
    saturation: f32,
    exhaustion: f32,
    /// The survival food row shows (`HealthHud` draws it without a mount).
    food_bar: bool,
    /// F3 takes the top-left corner.
    debug: bool,
    /// The listed players: uuid, profile name, game mode, latency ms.
    tab: Vec<(u128, String, i32, i32)>,
    /// The local player's network entity id (1 while singleplayer).
    eid: u32,
    /// The profile's option values, for `setting_*` reads.
    settings: Arc<horizon_client::options_file::OptionsFile>,
    /// Pressed keys and the bindings that name them, for `is_key_down`.
    keys_down: Arc<std::collections::HashSet<winit::keyboard::KeyCode>>,
    binds: Arc<horizon_client::keybinds::KeyBinds>,
    /// Whether a pause screen holds the game.
    paused: bool,
    /// F1: 0 all visible, 1 HUD hidden (`HudMode`).
    hud_mode: u32,
    creative: bool,
    spectator: bool,
    /// Whether the player is in-world with no screen/pause overlay blocking input.
    playing: bool,
    /// Active language code (e.g. `en_us`).
    lang: String,
    /// Running / enabled mod ids for `Host::on`.
    active_mods: Vec<String>,
    /// Player-configured (or default) mod key bindings mapped to key codes.
    mod_keys: std::collections::HashMap<(String, String), winit::keyboard::KeyCode>,
    /// Local player elytra-gliding state.
    gliding: bool,
    /// Local player yaw and pitch for `Backend::entity_rotation`.
    yaw: f32,
    pitch: f32,
    /// GLFW-compatible modifier bitmask (1=shift, 2=ctrl, 4=alt, 8=super).
    modifiers: u32,
    /// `<profile>/config`, the root of every mod's own config folder.
    config_root: Option<std::path::PathBuf>,
}

#[cfg(feature = "mods")]
impl Game<'_> {
    pub(super) fn v2_data(&mut self) -> V2Data {
        if self.mods.font_widths.is_empty() {
            let atlas = &self.gui.atlas;
            self.mods.font_widths = (0..super::mods::FONT_CHARS)
                .map(|c| char::from_u32(c).map_or(6.0, |c| atlas.glyph_cell(c).1))
                .collect();
        }
        let food = self
            .player
            .as_ref()
            .map(|p| (p.health.food.food, p.health.food.saturation, p.health.food.exhaustion));
        let uuid = self
            .level
            .player_uuid
            .map_or(0, |u| u.iter().fold(0u128, |a, &w| (a << 32) | u128::from(w as u32)));
        let tab = match self.remote_tab_players() {
            Some((players, _, _)) => players,
            None => {
                let mut me = horizon_client::tab_list::TabPlayer::new(
                    uuid,
                    super::chat::PLAYER_NAME,
                );
                me.game_mode = self.mode_id();
                let guests = self.lan.as_ref().map_or(&[][..], |h| &h.hub.guests);
                super::scoreboard::local_tab_players(me, guests)
            }
        };
        let config_root = self
            .mods
            .mods
            .entries()
            .first()
            .and_then(|e| e.path.parent())
            .and_then(|p| p.parent())
            .map(|p| p.join("config"));
        let mut active_mods: Vec<String> = self
            .mods
            .mods
            .entries()
            .iter()
            .filter(|e| e.status == horizon_mods::Status::Running)
            .filter_map(|e| e.manifest.as_ref().map(|m| m.id.clone()))
            .collect();
        for id in &self.settings.mods.enabled {
            if !active_mods.contains(id) {
                active_mods.push(id.clone());
            }
        }
        let mut mod_keys = std::collections::HashMap::new();
        for (mod_id, bindings) in &self.settings.mods.keys {
            for (key_id, key_name) in bindings {
                if let Some(code) = horizon_client::keybinds::key_code(key_name) {
                    mod_keys.insert((mod_id.clone(), key_id.clone()), code);
                }
            }
        }
        if !self
            .settings
            .mods
            .keys
            .get("zoom")
            .is_some_and(|m| m.contains_key("zoom"))
        {
            mod_keys.insert(
                ("zoom".to_owned(), "zoom".to_owned()),
                winit::keyboard::KeyCode::KeyZ,
            );
        }
        let mut modifiers = 0u32;
        if self.keys.contains(&winit::keyboard::KeyCode::ShiftLeft)
            || self.keys.contains(&winit::keyboard::KeyCode::ShiftRight)
        {
            modifiers |= 1;
        }
        if self.keys.contains(&winit::keyboard::KeyCode::ControlLeft)
            || self.keys.contains(&winit::keyboard::KeyCode::ControlRight)
        {
            modifiers |= 2;
        }
        if self.keys.contains(&winit::keyboard::KeyCode::AltLeft)
            || self.keys.contains(&winit::keyboard::KeyCode::AltRight)
        {
            modifiers |= 4;
        }
        if self.keys.contains(&winit::keyboard::KeyCode::SuperLeft)
            || self.keys.contains(&winit::keyboard::KeyCode::SuperRight)
        {
            modifiers |= 8;
        }
        V2Data {
            gui: self.gui_size().into(),
            eid: self.remote.as_ref().map_or(1, |r| r.entity_id as u32),
            settings: Arc::new(self.settings.file.clone()),
            keys_down: Arc::new(self.keys.clone()),
            binds: Arc::new(self.settings.keys.clone()),
            paused: self.pause_menu,
            hud_mode: u32::from(self.ui.hide_gui),
            creative: self.creative,
            spectator: self.player.as_ref().is_some_and(|p| p.spectator),
            playing: self.screen == super::Screen::Playing
                && !self.pause_menu
                && self.title.is_none(),
            lang: horizon_client::lang::code(),
            active_mods,
            mod_keys,
            gliding: self.player.as_ref().is_some_and(|p| p.fall_flying),
            yaw: self.yaw,
            pitch: self.pitch,
            modifiers,
            config_root,
            font_widths: self.mods.font_widths.clone(),
            uuid,
            food: food.map_or(0, |f| f.0),
            saturation: food.map_or(0.0, |f| f.1),
            exhaustion: food.map_or(0.0, |f| f.2),
            food_bar: food.is_some() && !self.creative,
            debug: self.debug,
            tab: horizon_client::tab_list::sorted_players(&tab, &self.score.board)
                .into_iter()
                .map(|p| (p.uuid, p.name.clone(), p.game_mode, p.latency))
                .collect(),
        }
    }

    /// The tick hooks, after the 0.1 mods' tick.
    pub(super) fn tick_mods_v2(&mut self) {
        if !self.mods.mods.is_running() {
            return;
        }
        let hooks = ["client_setup", "client_tick_pre", "client_tick_post"];
        if !hooks.iter().any(|h| self.mods.mods.v2_wants(h)) {
            return;
        }
        let data = Arc::new(self.v2_data());
        for hook in hooks {
            self.mods.mods.v2_invoke(hook, &[], &mut |id| {
                Some(Box::new(V2Ctx::new(id, &data)))
            });
        }
        self.show_mod_output();
    }

    /// `render_gui_post`, over the HUD and the 0.1 mods' panels: the mod
    /// places boxes in the corners and draws them; its reservations stack.
    pub(super) fn draw_mods_v2(
        &mut self,
        batch: &mut HudBatch,
        corners: &mut horizon_client::extras_hud::Corners,
    ) {
        // The runtime-sprite pages ride the next frame's uploads.
        batch.patches.append(&mut self.mods.v2_sprite_patches);
        if !self.mods.mods.v2_wants("render_gui_post") {
            return;
        }
        let data = Arc::new(self.v2_data());
        let mut input = Writer::default();
        for v in corners.wire() {
            input.f32(v);
        }
        let mut painted = Vec::new();
        let answers = self
            .mods
            .mods
            .v2_invoke("render_gui_post", &input.0, &mut |id| {
                let ctx = V2Ctx::new(id, &data);
                painted.push(ctx.ops.clone());
                Some(Box::new(ctx))
            });
        for (_, reply) in &answers {
            let mut r = Reader::new(reply);
            if let (Ok(_w), Ok(_h)) = (r.f32(), r.f32()) {
                let used = [r.f32(), r.f32(), r.f32(), r.f32()];
                if let [Ok(a), Ok(b), Ok(c), Ok(d)] = used {
                    corners.reserve_used([a, b, c, d]);
                }
            }
        }
        for ops in painted {
            self.paint_v2(batch, &ops.borrow());
        }
        self.show_mod_output();
    }

    /// `gui_layer_pre` around a vanilla HUD layer: the mod draws below it or
    /// cancels it. The ops land on the batch before the layer draws.
    pub(super) fn v2_layer_pre(
        &mut self,
        layer: &str,
        batch: &mut HudBatch,
        canceled: &mut bool,
    ) {
        if !self.mods.mods.v2_wants("gui_layer_pre") {
            return;
        }
        let data = Arc::new(self.v2_data());
        let mut input = Writer::default();
        input.str(layer);
        input.bool(*canceled);
        let mut painted = Vec::new();
        let answers = self
            .mods
            .mods
            .v2_invoke("gui_layer_pre", &input.0, &mut |id| {
                let ctx = V2Ctx::new(id, &data);
                painted.push(ctx.ops.clone());
                Some(Box::new(ctx))
            });
        for (_, reply) in &answers {
            let mut r = Reader::new(reply);
            let flow = r.u32().unwrap_or(0);
            *canceled |= flow == 1 || r.u8().unwrap_or(0) == 1;
        }
        for ops in painted {
            self.paint_v2(batch, &ops.borrow());
        }
        self.show_mod_output();
    }

    /// `register_runtime_sprites`, once after the mods start: each GUI PNG
    /// gets a reserved atlas page, its pixels uploaded with the next frame,
    /// and its namespaced id entered beside the vanilla sprites.
    pub(super) fn register_v2_sprites(&mut self) {
        if !self.mods.mods.v2_wants("register_runtime_sprites") {
            return;
        }
        let data = Arc::new(self.v2_data());
        // RegistrationContext: no instance directory, a Client runtime at
        // this game version, no startup screen; then the empty collection.
        let mut input = Writer::default();
        input.u8(0);
        input.u8(1);
        input.u32(0); // Dist::Client
        input.str("26.3");
        input.str(env!("CARGO_PKG_VERSION"));
        input.bool(false);
        input.u8(0);
        input.list(0);
        let answers = self
            .mods
            .mods
            .v2_invoke("register_runtime_sprites", &input.0, &mut |id| {
                Some(Box::new(V2Ctx::new(id, &data)))
            });
        for (id, reply) in answers {
            'sprite: for (name, w, h, rgba) in super::mod_v2_draw::runtime_sprites(&reply) {
                // The first free page this PNG fits: the 256² sheet page for
                // sheets, a 64² page for icons.
                let mut found = None;
                for slot in 0..horizon_client::hud::MOD_SPRITE_SLOTS {
                    if self.mods.v2_sprite_pages.contains(&slot) {
                        continue;
                    }
                    let key = format!("horizon/mod-sprite{slot}");
                    let Some(rect) = self.gui.atlas.sprites.get(&key).copied() else {
                        continue;
                    };
                    // The page as the atlas actually packed it: never assume
                    // its size, so a fitted atlas cannot be overwritten.
                    let (pw, ph) = rect.texels((self.gui.atlas.width, self.gui.atlas.height));
                    if pw >= w && ph >= h && pw > 0 && ph > 0 {
                        found = Some((slot, rect, pw, ph));
                        break;
                    }
                }
                let Some((slot, rect, pw, ph)) = found else {
                    log::warn!("Horizon: {id}: no free runtime-sprite page fits {name} ({w}x{h})");
                    continue 'sprite;
                };
                let (aw, ah) = (self.gui.atlas.width as f32, self.gui.atlas.height as f32);
                let (pw, ph) = (pw as usize, ph as usize);
                // A clear page with the PNG at its top left.
                let mut page = vec![0u8; pw * ph * 4];
                for row in 0..h as usize {
                    let src = row * w as usize * 4;
                    let dst = row * pw * 4;
                    page[dst..dst + w as usize * 4]
                        .copy_from_slice(&rgba[src..src + w as usize * 4]);
                }
                self.mods.v2_sprite_patches.push(horizon_client::font::Patch {
                    x: (rect.u0 * aw).round() as u32,
                    y: (rect.v0 * ah).round() as u32,
                    width: pw as u32,
                    height: ph as u32,
                    rgba: page,
                });
                self.gui.atlas.sprites.insert(
                    name.clone(),
                    horizon_client::hud::Rect {
                        u0: rect.u0,
                        v0: rect.v0,
                        u1: rect.u0 + w as f32 / aw,
                        v1: rect.v0 + h as f32 / ah,
                        w,
                        h,
                    },
                );
                self.mods.v2_sprite_pages.insert(slot);
                log::info!("Horizon: {id} sprite {name} ({w}x{h}) on page {slot}");
            }
        }
    }

    /// `health_hud`: the mod may answer every row (armour, hearts, food,
    /// air) instead of the game — AppleSkin's saturation overlay.
    pub(super) fn v2_health_hud(
        &mut self,
        inputs: &horizon_client::hud_layout::HealthInputs,
        wi: i32,
        hi: i32,
        out: &mut Option<Vec<horizon_client::hud_layout::GuiDraw>>,
    ) {
        if !self.mods.mods.v2_wants("health_hud") {
            return;
        }
        let data = Arc::new(self.v2_data());
        let mut w = Writer::default();
        horizon_mods::wasm2::wire::HealthInputs2 {
            tick: inputs.tick,
            millis: inputs.millis,
            health: inputs.health,
            max_health: inputs.max_health,
            absorption: inputs.absorption,
            armor: inputs.armor,
            food: inputs.food,
            saturation: inputs.saturation,
            kind: inputs.kind as u32,
            regeneration: inputs.regeneration,
            hunger: inputs.hunger,
            hardcore: inputs.hardcore,
            damage_cooldown: inputs.damage_cooldown,
            air: inputs.air,
            max_air: inputs.max_air,
            under_water: inputs.under_water,
            vehicle_hearts: inputs.vehicle_hearts,
        }
        .put(&mut w);
        w.i32(wi);
        w.i32(hi);
        let answers = self.mods.mods.v2_invoke("health_hud", &w.0, &mut |id| {
            Some(Box::new(V2Ctx::new(id, &data)))
        });
        for (_, reply) in answers {
            match super::mod_v2_draw::replacement(&mut Reader::new(&reply)) {
                Ok(Some(draws)) => {
                    *out = Some(draws);
                    break;
                }
                Ok(None) => {}
                Err(e) => log::warn!("Horizon: a mod's health_hud draws did not read: {e}"),
            }
        }
        self.show_mod_output();
    }

    /// `gui_layer_post`: the mod draws above the layer (Better Ping's ms
    /// over the player list).
    pub(super) fn v2_layer_post(&mut self, layer: &str, batch: &mut HudBatch) {
        if !self.mods.mods.v2_wants("gui_layer_post") {
            return;
        }
        let data = Arc::new(self.v2_data());
        let mut input = Writer::default();
        input.str(layer);
        let mut painted = Vec::new();
        let answers = self
            .mods
            .mods
            .v2_invoke("gui_layer_post", &input.0, &mut |id| {
                let ctx = V2Ctx::new(id, &data);
                painted.push(ctx.ops.clone());
                Some(Box::new(ctx))
            });
        drop(answers);
        for ops in painted {
            self.paint_v2(batch, &ops.borrow());
        }
        self.show_mod_output();
    }

    /// The ops one hook left, in order, with their pose and clip stacks.
    fn paint_v2(&self, batch: &mut HudBatch, ops: &[DrawOp]) {
        let atlas = &self.gui.atlas;
        let (mut tx, mut ty) = (0.0f32, 0.0f32);
        let mut poses: Vec<(f32, f32)> = Vec::new();
        let mut clips: Vec<(usize, [f32; 4])> = Vec::new();
        for op in ops {
            match *op {
                DrawOp::Text {
                    ref text,
                    x,
                    y,
                    argb,
                    shadow,
                    scale,
                } => {
                    // GuiGraphics: wholly transparent colours go opaque.
                    let color = if argb & 0xFC00_0000 == 0 {
                        argb | 0xFF00_0000
                    } else {
                        argb
                    };
                    let (x, y) = (tx + x, ty + y);
                    let start = batch.vertices.len();
                    batch.text_styled(
                        atlas,
                        &Text::legacy(text),
                        x,
                        y,
                        super::mod_render::argb(color),
                        shadow,
                    );
                    if scale != 1.0 {
                        batch.scale_since(start, x, y, scale, scale);
                    }
                }
                DrawOp::Fill { rect, argb } => batch.fill(
                    atlas,
                    tx + rect[0],
                    ty + rect[1],
                    rect[2],
                    rect[3],
                    super::mod_render::argb(argb),
                ),
                DrawOp::Gradient { rect, top, bottom } => batch.fill_gradient(
                    atlas,
                    (tx + rect[0], ty + rect[1], rect[2], rect[3]),
                    super::mod_render::argb(top),
                    super::mod_render::argb(bottom),
                ),
                DrawOp::Sprite {
                    ref name,
                    src,
                    dst,
                    tint,
                } => {
                    // The src sub-rectangle in sprite pixels, stretched into
                    // dst; a name the atlas lacks draws nothing.
                    if let Some(mut rect) = atlas.sprites.get(name.as_str()).copied() {
                        let (sw, sh) = (rect.w as f32, rect.h as f32);
                        if src[2] > 0.0 && src[3] > 0.0 && sw > 0.0 && sh > 0.0 {
                            let (us, vs) = (rect.u1 - rect.u0, rect.v1 - rect.v0);
                            let (u0, v0) =
                                (rect.u0 + us * src[0] / sw, rect.v0 + vs * src[1] / sh);
                            rect.u0 = u0;
                            rect.v0 = v0;
                            rect.u1 = u0 + us * src[2] / sw;
                            rect.v1 = v0 + vs * src[3] / sh;
                        }
                        batch.rect_uv(
                            tx + dst[0],
                            ty + dst[1],
                            dst[2],
                            dst[3],
                            rect,
                            tint.unwrap_or(u32::MAX),
                        );
                    }
                }
                DrawOp::PushClip(rect) => {
                    clips.push((
                        batch.vertices.len(),
                        [tx + rect[0], ty + rect[1], rect[2], rect[3]],
                    ));
                }
                DrawOp::PopClip => {
                    if let Some((start, [x, y, w, h])) = clips.pop() {
                        batch.clip_since(start, x, y, x + w, y + h);
                    }
                }
                DrawOp::PushTranslation(x, y) => {
                    poses.push((tx, ty));
                    tx += x;
                    ty += y;
                }
                DrawOp::Translate(x, y) => {
                    tx += x;
                    ty += y;
                }
                DrawOp::PopTranslation => {
                    if let Some((x, y)) = poses.pop() {
                        (tx, ty) = (x, y);
                    }
                }
            }
        }
    }
}

/// One mod's context for one hook: reads against [`V2Data`], draws collected.
#[cfg(feature = "mods")]
pub(super) struct V2Ctx {
    id: String,
    data: Arc<V2Data>,
    ops: Rc<RefCell<Vec<DrawOp>>>,
    pose: PoseTrack,
}

#[cfg(feature = "mods")]
impl V2Ctx {
    fn new(id: &str, data: &Arc<V2Data>) -> Self {
        Self {
            id: id.to_owned(),
            data: data.clone(),
            ops: Rc::new(RefCell::new(Vec::new())),
            pose: PoseTrack::default(),
        }
    }
}

#[cfg(feature = "mods")]
impl Context2 for V2Ctx {
    fn draw(&mut self, op: DrawOp) {
        self.pose.see(&op);
        self.ops.borrow_mut().push(op);
    }
    fn translation(&self) -> [f32; 2] {
        self.pose.now()
    }
    fn gui_size(&self) -> [f32; 2] {
        self.data.gui
    }
    fn text_width(&self, text: &str) -> f32 {
        // Font.width: the advances (legacy codes format, they do not draw).
        let mut chars = text.chars();
        let mut sum = 0.0;
        while let Some(c) = chars.next() {
            if c == '§' {
                chars.next();
                continue;
            }
            sum += self
                .data
                .font_widths
                .get(c as usize)
                .copied()
                .unwrap_or(6.0);
        }
        sum.ceil()
    }
    fn log(&mut self, line: &str) {
        log::info!("[{}] {line}", self.id);
    }
    fn read(&mut self, key: &str, r: &mut Reader<'_>, w: &mut Writer) -> Option<bool> {
        match key {
            "Host::player" | "ClientHost::player" | "ClientHost::local_player" => {
                // By uuid, or the no-argument local-player read.
                let uuid = if r.rest_is_empty() {
                    self.data.uuid
                } else {
                    r.u128().ok()?
                };
                if uuid == self.data.uuid && uuid != 0 {
                    w.u8(1);
                    w.u64(0); // world epoch
                    w.u32(self.data.eid);
                    w.u128(uuid);
                } else {
                    w.u8(0);
                }
                Some(true)
            }
            // The layer boxes as `HealthHud` places them (h-39 food/hearts
            // rows, h-22 hotbar), for a mod that draws over or beside them.
            "ClientHost::hud_layer_bounds" => {
                let layer = r.str().ok()?;
                let [gw, gh] = self.data.gui;
                let bounds = match layer {
                    "minecraft:food_level" if self.data.food_bar => {
                        Some([gw / 2.0 + 10.0, gh - 39.0, 81.0, 9.0])
                    }
                    "minecraft:player_health" if self.data.food_bar => {
                        Some([gw / 2.0 - 91.0, gh - 39.0, 81.0, 9.0])
                    }
                    "minecraft:hotbar" => Some([gw / 2.0 - 91.0, gh - 22.0, 182.0, 22.0]),
                    _ => None,
                };
                match bounds {
                    Some(rect) => {
                        w.u8(1);
                        for v in rect {
                            w.f32(v);
                        }
                    }
                    None => w.u8(0),
                }
                Some(true)
            }
            "Backend::player_food" => {
                let _epoch = r.u64().ok()?;
                let _id = r.u32().ok()?;
                let uuid = r.u128().ok()?;
                if uuid == self.data.uuid {
                    w.u8(1);
                    w.i32(self.data.food);
                    w.f32(self.data.saturation);
                    w.f32(self.data.exhaustion);
                } else {
                    w.u8(0);
                }
                Some(true)
            }
            // Mods poll their own click ids every tick; this host has no
            // mod-owned widgets yet, so nothing is ever consumed.
            "ClientHost::consume_click" => {
                w.bool(false);
                Some(true)
            }
            // F3 owns the top-left corner; the rest are free.
            "ClientHost::native_corner_shown" => {
                let corner = r.u32().ok()?;
                w.bool(!(corner == 0 && self.data.debug));
                Some(true)
            }
            // The listed players (`getPlayerInfos` order); header and
            // footer stay empty until the Text table carries styling.
            "ClientSession::client_tab_list" => {
                w.u8(1);
                w.list(self.data.tab.len());
                for (uuid, name, mode, latency) in &self.data.tab {
                    w.str(name);
                    w.u128(*uuid);
                    w.u32(*mode as u32);
                    w.i32(*latency);
                    horizon_mods::wasm2::wire::put_text_literal(w, name);
                }
                w.u8(0); // header
                w.u8(0); // footer
                Some(true)
            }
            // The vanilla option values, read from the profile's options;
            // an absent key stays absent so the mod keeps its own default.
            "ClientHost::setting_bool"
            | "ClientHost::setting_choice"
            | "ClientHost::setting_f64"
            | "ClientHost::setting_color" => {
                use horizon_client::options_file::V;
                let name = r.str().ok()?;
                let value = self.data.settings.get(name);
                match key {
                    "ClientHost::setting_bool" => match value {
                        Some(V::Bool(b)) => {
                            w.u8(1);
                            w.bool(*b);
                        }
                        _ => w.u8(0),
                    },
                    "ClientHost::setting_f64" => match value {
                        Some(V::Double(d)) => {
                            w.u8(1);
                            w.f64(*d);
                        }
                        Some(V::Int(i)) => {
                            w.u8(1);
                            w.f64(f64::from(*i));
                        }
                        _ => w.u8(0),
                    },
                    // choice / colour: the stored non-negative index or ARGB.
                    _ => match value {
                        Some(V::Int(i)) if *i >= 0 => {
                            w.u8(1);
                            w.u32(*i as u32);
                        }
                        _ => w.u8(0),
                    },
                }
                Some(true)
            }
            // Wall-clock milliseconds, as the host's clock reads them.
            "ClientHost::millis" => {
                let millis = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as u64);
                w.u64(millis);
                Some(true)
            }
            // The local player is the one living entity these reads name.
            // An `EntityRef` is the 12-byte (epoch, id) pair, no uuid.
            "Host::living" => {
                let _epoch = r.u64().ok()?;
                let id = r.u32().ok()?;
                if id == self.data.eid {
                    w.u8(1);
                    w.u64(0);
                    w.u32(id);
                } else {
                    w.u8(0);
                }
                Some(true)
            }
            // The held keys by their vanilla binding names (`key.playerlist`).
            "ClientHost::is_key_down" => {
                let name = r.str().ok()?;
                let code = horizon_client::keybinds::key_code(self.data.binds.get(name));
                w.bool(code.is_some_and(|k| self.data.keys_down.contains(&k)));
                Some(true)
            }
            "ClientHost::is_down" => {
                let mod_id = r.str().ok()?;
                let id = r.str().ok()?;
                let down = self
                    .data
                    .mod_keys
                    .get(&(mod_id.to_owned(), id.to_owned()))
                    .is_some_and(|k| self.data.keys_down.contains(k));
                w.bool(down);
                Some(true)
            }
            "ClientHost::playing" => {
                w.bool(self.data.playing);
                Some(true)
            }
            "ClientHost::mod_screen" => {
                w.u8(0);
                Some(true)
            }
            "ClientHost::modifiers" => {
                w.u32(self.data.modifiers);
                Some(true)
            }
            "ClientHost::camera" => {
                w.u8(0);
                Some(true)
            }
            "ClientHost::is_paused" => {
                w.bool(self.data.paused);
                Some(true)
            }
            "ClientHost::hud_mode" => {
                w.u32(self.data.hud_mode);
                Some(true)
            }
            "Backend::player_is_creative" | "Backend::player_is_spectator" => {
                let _epoch = r.u64().ok()?;
                let _id = r.u32().ok()?;
                let uuid = r.u128().ok()?;
                if uuid == self.data.uuid && uuid != 0 {
                    w.u8(1);
                    w.bool(if key.ends_with("creative") {
                        self.data.creative
                    } else {
                        self.data.spectator
                    });
                } else {
                    w.u8(0);
                }
                Some(true)
            }
            // No server banner carried yet; the ping column reads its
            // latencies from the tab list itself.
            "ClientSession::client_server" => {
                w.u8(0);
                Some(true)
            }
            "ClientSession::client_language" => {
                w.u8(1);
                w.str(&self.data.lang);
                Some(true)
            }
            "Host::on" => {
                let mod_id = r.str().ok()?;
                w.bool(self.data.active_mods.iter().any(|id| id == mod_id));
                Some(true)
            }
            "Backend::living_equipment" => {
                let _epoch = r.u64().ok()?;
                let _id = r.u32().ok()?;
                let _slot = r.u32().ok()?;
                w.u8(0);
                Some(true)
            }
            "Backend::player_inventory" => {
                let _epoch = r.u64().ok()?;
                let _id = r.u32().ok()?;
                let _uuid = r.u128().ok()?;
                w.u8(0);
                Some(true)
            }
            "Backend::living_is_gliding" => {
                let _epoch = r.u64().ok()?;
                let id = r.u32().ok()?;
                if id == self.data.eid {
                    w.u8(1);
                    w.bool(self.data.gliding);
                } else {
                    w.u8(0);
                }
                Some(true)
            }
            "Backend::entity_rotation" => {
                let _epoch = r.u64().ok()?;
                let id = r.u32().ok()?;
                if id == self.data.eid {
                    w.u8(1);
                    w.f32(self.data.yaw);
                    w.f32(self.data.pitch);
                } else {
                    w.u8(0);
                }
                Some(true)
            }
            // The held-item preview reads an empty hand until StackIds and
            // item components travel; the food row itself is unaffected.
            "Backend::living_hand_item" => {
                let _epoch = r.u64().ok()?;
                let _id = r.u32().ok()?;
                let _hand = r.u32().ok()?;
                w.u8(0);
                Some(true)
            }
            // No mod-owned key bindings yet: Ok(None), the vanilla
            // "unbound" answer the UI already understands.
            "ClientHost::mapping" => {
                w.u8(0);
                w.u8(0);
                Some(true)
            }
            // No translations or extra-settings screen here; the mod falls
            // back to its own strings and an empty list.
            "ClientHost::translate" => {
                w.u8(0);
                Some(true)
            }
            "ClientHost::official_extra_settings" => {
                w.list(0);
                Some(true)
            }
            _ => {
                if let Some(root) = &self.data.config_root
                    && let Some(ok) = super::mod_v2_files::serve(key, &self.id, root, r, w)
                {
                    return Some(ok);
                }
                None
            }
        }
    }
}

/// The player list's latency column for the new-ABI mods (Better Ping
/// Display): widths before layout, one `tab_list_latency_draw` per row.
#[cfg(feature = "mods")]
pub(super) struct V2Latency<'a> {
    pub mods: RefCell<&'a mut horizon_mods::Mods>,
    pub data: Arc<V2Data>,
}

#[cfg(feature = "mods")]
impl V2Latency<'_> {
    /// Runs `hook`, keeping the first answer and its draws.
    fn ask(
        &self,
        hook: &str,
        input: &[u8],
    ) -> Option<(Vec<u8>, Vec<DrawOp>)> {
        let ops = Rc::new(RefCell::new(Vec::new()));
        let sink = ops.clone();
        let answers = self.mods.borrow_mut().v2_invoke(hook, input, &mut |id| {
            let mut ctx = V2Ctx::new(id, &self.data);
            ctx.ops = sink.clone();
            Some(Box::new(ctx))
        });
        let first = answers.into_iter().next()?;
        Some((first.1, ops.borrow().clone()))
    }
}

#[cfg(feature = "mods")]
impl horizon_client::tab_list::LatencyMod for V2Latency<'_> {
    fn width(&self, default: i32) -> i32 {
        let mut input = Writer::default();
        input.i32(default);
        self.ask("tab_list_latency_width", &input.0)
            .and_then(|(reply, _)| Reader::new(&reply).i32().ok())
            .unwrap_or(default)
            .max(default)
    }
    fn draw(
        &self,
        uuid: u128,
        name: &str,
        latency: i32,
        bounds: [i32; 4],
    ) -> Option<(Vec<GuiDraw>, bool)> {
        let mut input = Writer::default();
        input.u128(uuid);
        input.str(name);
        input.i32(latency);
        for b in bounds {
            input.i32(b);
        }
        input.bool(false); // canceled so far
        let (reply, ops) = self.ask("tab_list_latency_draw", &input.0)?;
        let mut r = Reader::new(&reply);
        let flow = r.u32().unwrap_or(0);
        let canceled = flow == 1 || r.u8().unwrap_or(0) == 1;
        Some((ops_to_gui(&ops), canceled))
    }
}

/// Draw ops as list draws: the pose stacks folded into each op, scaled text
/// through `Push`; gradients keep their top colour (the list has no blend op).
#[cfg(feature = "mods")]
fn ops_to_gui(ops: &[DrawOp]) -> Vec<GuiDraw> {
    let mut out = Vec::new();
    let (mut tx, mut ty) = (0.0f32, 0.0f32);
    let mut poses = Vec::new();
    for op in ops {
        match *op {
            DrawOp::Text {
                ref text,
                x,
                y,
                argb,
                shadow,
                scale,
            } => {
                let color = if argb & 0xFC00_0000 == 0 {
                    argb | 0xFF00_0000
                } else {
                    argb
                };
                let (x, y) = (tx + x, ty + y);
                if scale != 1.0 {
                    out.push(GuiDraw::Push(vec![
                        PoseOp::Translate(x, y),
                        PoseOp::Scale(scale, scale),
                    ]));
                    out.push(GuiDraw::Text {
                        text: Text::legacy(text),
                        x: 0,
                        y: 0,
                        color,
                        shadow,
                    });
                    out.push(GuiDraw::Pop);
                } else {
                    out.push(GuiDraw::Text {
                        text: Text::legacy(text),
                        x: x as i32,
                        y: y as i32,
                        color,
                        shadow,
                    });
                }
            }
            DrawOp::Fill { rect, argb } | DrawOp::Gradient { rect, top: argb, .. } => {
                out.push(GuiDraw::Fill {
                    x0: (tx + rect[0]) as i32,
                    y0: (ty + rect[1]) as i32,
                    x1: (tx + rect[0] + rect[2]) as i32,
                    y1: (ty + rect[1] + rect[3]) as i32,
                    color: argb,
                });
            }
            DrawOp::Sprite {
                ref name,
                src,
                dst,
                tint,
            } => {
                out.push(GuiDraw::Sprite {
                    sprite: std::borrow::Cow::Owned(name.clone()),
                    x: (tx + dst[0]) as i32,
                    y: (ty + dst[1]) as i32,
                    w: dst[2] as i32,
                    h: dst[3] as i32,
                    region: Some([
                        src[0] as i32,
                        src[1] as i32,
                        src[2] as i32,
                        src[3] as i32,
                    ]),
                    color: tint.unwrap_or(u32::MAX),
                    blend: horizon_client::hud_layout::Blend::Textured,
                });
            }
            DrawOp::PushTranslation(x, y) => {
                poses.push((tx, ty));
                tx += x;
                ty += y;
            }
            DrawOp::Translate(x, y) => {
                tx += x;
                ty += y;
            }
            DrawOp::PopTranslation => {
                if let Some((x, y)) = poses.pop() {
                    (tx, ty) = (x, y);
                }
            }
            DrawOp::PushClip(_) | DrawOp::PopClip => {}
        }
    }
    out
}