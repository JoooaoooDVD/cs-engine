//! The new-ABI mods' window into the game: their hooks run with a `Context2`
//! that answers reads from one cheap snapshot and collects draw ops, painted
//! afterwards by the HUD's own batch (or turned into `GuiDraw`s inside the
//! player list). A mod that traps stops through `Mods`, as a 0.1 mod does.

use super::Game;
use horizon_client::hud::HudBatch;

#[cfg(not(feature = "mods"))]
impl Game<'_> {
    pub(super) fn tick_mods_v2(&mut self) {}
    pub(super) fn draw_mods_v2(&mut self, _batch: &mut HudBatch) {}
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
        V2Data {
            gui: self.gui_size().into(),
            font_widths: self.mods.font_widths.clone(),
            uuid: self
                .level
                .player_uuid
                .map_or(0, |u| u.iter().fold(0u128, |a, &w| (a << 32) | u128::from(w as u32))),
            food: food.map_or(0, |f| f.0),
            saturation: food.map_or(0.0, |f| f.1),
            exhaustion: food.map_or(0.0, |f| f.2),
            food_bar: food.is_some() && !self.creative,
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

    /// `gui_render_post`, over the HUD and the 0.1 mods' panels.
    pub(super) fn draw_mods_v2(&mut self, batch: &mut HudBatch) {
        if !self.mods.mods.v2_wants("gui_render_post") {
            return;
        }
        let data = Arc::new(self.v2_data());
        let input = [0u8, 1]; // gui_hidden, focused
        let mut painted = Vec::new();
        let answers = self
            .mods
            .mods
            .v2_invoke("gui_render_post", &input, &mut |id| {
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
            "Host::player" | "ClientHost::player" => {
                // By uuid, or the no-argument local-player read.
                let uuid = if r.rest_is_empty() {
                    self.data.uuid
                } else {
                    r.u128().ok()?
                };
                if uuid == self.data.uuid && uuid != 0 {
                    w.u8(1);
                    w.u64(0); // world epoch
                    w.u32(0); // entity id: the refs are compared by uuid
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
            _ => None,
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