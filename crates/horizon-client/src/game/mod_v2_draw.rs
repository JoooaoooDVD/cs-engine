//! The new-ABI mods' `GuiDraw` buffers, read off the Wire: the vocabulary's
//! command set (`client/hud_layout.rs` upstream) mapped onto the game's own
//! `GuiDraw`s. Text arrives as the flat node table; this reader honours the
//! literal rows a HUD mod sends and refuses (drawing nothing, vanilla stays)
//! what it cannot faithfully render, never a guessed component.

#![cfg(feature = "mods")]

use horizon_client::{
    hud_layout::{Blend, GuiDraw, PoseOp},
    text::Text,
};
use horizon_mods::wasm2::wire::{Reader, WireError};
use std::borrow::Cow;

/// `Option<Vec<GuiDraw>>`: the mod's replacement rows, or `None` for vanilla.
pub(super) fn replacement(r: &mut Reader<'_>) -> Result<Option<Vec<GuiDraw>>, WireError> {
    if r.u8()? == 0 {
        return Ok(None);
    }
    let n = r.list(5)?;
    let mut out = Vec::new();
    for _ in 0..n {
        out.push(draw(r)?);
    }
    Ok(Some(out))
}

fn i32x4(r: &mut Reader<'_>) -> Result<[i32; 4], WireError> {
    Ok([r.i32()?, r.i32()?, r.i32()?, r.i32()?])
}

fn blend(v: u32) -> Result<Blend, WireError> {
    match v {
        0 => Ok(Blend::Textured),
        1 => Ok(Blend::Vignette),
        2 => Ok(Blend::Nausea),
        3 => Ok(Blend::Crosshair),
        t => Err(WireError::Tag(t)),
    }
}

fn draw(r: &mut Reader<'_>) -> Result<GuiDraw, WireError> {
    match r.u32()? {
        0 => Ok(GuiDraw::Sprite {
            sprite: Cow::Owned(r.str()?.to_owned()),
            x: r.i32()?,
            y: r.i32()?,
            w: r.i32()?,
            h: r.i32()?,
            region: match r.u8()? {
                0 => None,
                1 => Some(i32x4(r)?),
                t => return Err(WireError::Tag(u32::from(t))),
            },
            color: r.u32()?,
            blend: blend(r.u32()?)?,
        }),
        1 => Ok(GuiDraw::AtlasSprite {
            sprite: Cow::Owned(r.str()?.to_owned()),
            x: r.i32()?,
            y: r.i32()?,
            w: r.i32()?,
            h: r.i32()?,
            color: r.u32()?,
        }),
        2 => Ok(GuiDraw::Blit {
            texture: Cow::Owned(r.str()?.to_owned()),
            blend: blend(r.u32()?)?,
            x: r.i32()?,
            y: r.i32()?,
            w: r.i32()?,
            h: r.i32()?,
            uv: [r.f32()?, r.f32()?],
            src: [r.i32()?, r.i32()?],
            tex: [r.i32()?, r.i32()?],
            color: r.u32()?,
        }),
        3 => Ok(GuiDraw::Fill {
            x0: r.i32()?,
            y0: r.i32()?,
            x1: r.i32()?,
            y1: r.i32()?,
            color: r.u32()?,
        }),
        // The list painter has no gradient op; the top colour carries the
        // box (tooltip borders read the same at HUD sizes).
        4 => Ok(GuiDraw::Fill {
            x0: r.i32()?,
            y0: r.i32()?,
            x1: r.i32()?,
            y1: r.i32()?,
            color: r.u32()?,
        }),
        5 => Ok(GuiDraw::Text {
            text: text(r)?,
            x: r.i32()?,
            y: r.i32()?,
            color: r.u32()?,
            shadow: r.bool()?,
        }),
        6 => Ok(GuiDraw::Item {
            slot: r.u32()?,
            x: r.i32()?,
            y: r.i32()?,
            seed: r.i32()?,
            scale: [r.f32()?, r.f32()?],
            pivot: [r.f32()?, r.f32()?],
        }),
        7 => {
            let n = r.list(9)?;
            let mut ops = Vec::new();
            for _ in 0..n {
                ops.push(match r.u32()? {
                    0 => PoseOp::Translate(r.f32()?, r.f32()?),
                    1 => PoseOp::Scale(r.f32()?, r.f32()?),
                    t => return Err(WireError::Tag(t)),
                });
            }
            Ok(GuiDraw::Push(ops))
        }
        8 => Ok(GuiDraw::Pop),
        t => Err(WireError::Tag(t)),
    }
}

/// The literal rows of a node table, in order. Styles that only decorate
/// (colours, bold) are read past; a row needing engine features this reader
/// lacks (click actions, hover, translatable content) refuses the buffer.
fn text(r: &mut Reader<'_>) -> Result<Text, WireError> {
    let n = r.list(40)?;
    let mut out = String::new();
    for _ in 0..n {
        // parent, relation
        match r.u8()? {
            0 => {}
            1 => {
                r.u32()?;
            }
            t => return Err(WireError::Tag(u32::from(t))),
        }
        r.u32()?;
        // content: Literal only
        if r.u32()? != 0 {
            return Err(WireError::Tag(0));
        }
        out.push_str(r.str()?);
        // style: colour, shadow, five decorations, click, hover,
        // insertion, font, metadata
        opt_str(r)?;
        if r.u8()? == 1 {
            r.u32()?;
        }
        for _ in 0..5 {
            if r.u8()? == 1 {
                r.bool()?;
            }
        }
        for _ in 0..2 {
            if r.u8()? == 1 {
                return Err(WireError::Tag(1)); // click / hover: not rendered
            }
        }
        opt_str(r)?;
        opt_str(r)?;
        tag_skip(r, 0)?;
        tag_skip(r, 0)?;
    }
    Ok(Text::literal(out))
}

fn opt_str(r: &mut Reader<'_>) -> Result<(), WireError> {
    match r.u8()? {
        0 => Ok(()),
        1 => {
            r.str()?;
            Ok(())
        }
        t => Err(WireError::Tag(u32::from(t))),
    }
}

/// Reads past one NBT-shaped `Tag` (metadata this reader keeps no use for).
fn tag_skip(r: &mut Reader<'_>, depth: usize) -> Result<(), WireError> {
    if depth > 64 {
        return Err(WireError::Tag(0));
    }
    match r.u32()? {
        0 => Ok(()),
        1 => {
            r.u8()?;
            Ok(())
        }
        2 => {
            r.i16()?;
            Ok(())
        }
        3 => {
            r.i32()?;
            Ok(())
        }
        4 => {
            r.i64()?;
            Ok(())
        }
        5 => {
            r.u32()?;
            Ok(())
        }
        6 => {
            r.u64()?;
            Ok(())
        }
        7 => {
            let n = r.list(1)?;
            for _ in 0..n {
                r.u8()?;
            }
            Ok(())
        }
        8 => {
            r.str()?;
            Ok(())
        }
        9 => {
            let n = r.list(1)?;
            for _ in 0..n {
                tag_skip(r, depth + 1)?;
            }
            Ok(())
        }
        10 => {
            let n = r.list(5)?;
            for _ in 0..n {
                r.str()?; // the entry's key
                tag_skip(r, depth + 1)?;
            }
            Ok(())
        }
        11 => {
            let n = r.list(4)?;
            for _ in 0..n {
                r.i32()?;
            }
            Ok(())
        }
        12 => {
            let n = r.list(8)?;
            for _ in 0..n {
                r.i64()?;
            }
            Ok(())
        }
        t => Err(WireError::Tag(t)),
    }
}
/// One accepted `RuntimeSprite`: its namespaced id and decoded RGBA pixels.
/// The vocabulary's rules — GUI atlas only, a static PNG at most 256×256 and
/// 256 KiB — enforced here; a bad entry is skipped, never fatal.
pub(super) fn runtime_sprites(reply: &[u8]) -> Vec<(String, u32, u32, Vec<u8>)> {
    let mut out = Vec::new();
    let mut r = Reader::new(reply);
    let Ok(n) = r.list(16) else { return out };
    for _ in 0..n.min(128) {
        let Ok(atlas) = r.u32() else { break };
        let (Ok(ns), Ok(path)) = (r.str(), r.str()) else { break };
        let Ok(len) = r.list(1) else { break };
        let Ok(png) = r.bytes(len) else { break };
        // TextureAtlas::Gui only; blocks live in their own arrays.
        if atlas != 1 {
            continue;
        }
        let name = format!("{ns}:{path}");
        if ns.is_empty() || path.is_empty() || len > 256 * 1024 {
            log::warn!("Horizon: runtime sprite {name} refused (id or size)");
            continue;
        }
        match decode_png(png) {
            Some((w, h, rgba)) => out.push((name, w, h, rgba)),
            None => log::warn!("Horizon: runtime sprite {name} is not a static ≤256² PNG"),
        }
    }
    out
}

fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let (w, h, rgba) = horizon_client::hud::decode_bytes(bytes).ok()?;
    (w > 0 && h > 0 && w <= 256 && h <= 256 && rgba.len() == (w * h * 4) as usize)
        .then_some((w, h, rgba))
}
