//! The API calls this host serves itself: the `DrawContext` a HUD hook draws
//! through (frame objects never cross the wire — the guest's draw proxy calls
//! these imports on the active frame), with everything else delegated to the
//! game's [`Context2::read`]. Input layouts follow Horizon (MIT)
//! `crates/horizon-mod-vocab/src/host/draw.rs` at the pinned SDK.

use super::wire::{Reader, WireError, Writer};
use super::{Caller, Context2, DrawOp, State};

/// Serves `key` (the import name before `#`). `false` = this host has no such
/// call: the caller logs it once and answers nothing.
pub(super) fn serve(
    caller: &mut Caller<'_, State>,
    key: &str,
    input: &[u8],
    reply: &mut Writer,
) -> bool {
    let mut r = Reader::new(input);
    // A malformed input is the guest's own bug: name it, answer nothing.
    let result = match key {
        "DrawContext::size" => size(caller, reply),
        "DrawContext::text" => text(caller, &mut r, reply, false),
        "DrawContext::text_scaled" => text(caller, &mut r, reply, true),
        "DrawContext::text_width" => text_width(caller, &mut r, reply),
        "DrawContext::fill" => fill(caller, &mut r),
        "DrawContext::fill_gradient" => gradient(caller, &mut r),
        "DrawContext::sprite" => sprite(caller, &mut r, reply),
        // No arbitrary item icons here yet; the contract's "unknown item"
        // answer, which a preview skips cleanly.
        "DrawContext::item" => {
            let _ = (r.str(), r.f32(), r.f32(), r.f32());
            reply.bool(false);
            Ok(())
        }
        "DrawContext::push_clip" => clip(caller, &mut r),
        "DrawContext::pop_clip" => ok_op(caller, DrawOp::PopClip),
        "DrawContext::push_translation" => translation(caller, &mut r, true),
        "DrawContext::translate" => translation(caller, &mut r, false),
        "DrawContext::pop_translation" => ok_op(caller, DrawOp::PopTranslation),
        "DrawContext::translation" => {
            let [x, y] = caller
                .data()
                .cx
                .as_ref()
                .map_or([0.0, 0.0], |cx| cx.translation());
            reply.f32(x);
            reply.f32(y);
            Ok(())
        }
        _ => {
            let state = caller.data_mut();
            return match &mut state.cx {
                Some(cx) => cx.read(key, &mut r, reply).unwrap_or(false),
                None => false,
            };
        }
    };
    match result {
        Ok(()) => true,
        Err(e) => {
            log::warn!("wasm mod {}: {key}: bad input: {e}", caller.data().id);
            true
        }
    }
}

fn with_cx(
    caller: &mut Caller<'_, State>,
    f: impl FnOnce(&mut dyn Context2),
) -> Result<(), WireError> {
    let state = caller.data_mut();
    if let Some(cx) = &mut state.cx {
        f(cx.as_mut());
    }
    Ok(())
}

fn f32x4(r: &mut Reader<'_>) -> Result<[f32; 4], WireError> {
    Ok([r.f32()?, r.f32()?, r.f32()?, r.f32()?])
}

fn sprite(
    caller: &mut Caller<'_, State>,
    r: &mut Reader<'_>,
    reply: &mut Writer,
) -> Result<(), WireError> {
    let name = r.str()?.to_owned();
    let src = f32x4(r)?;
    let dst = f32x4(r)?;
    let tint = match r.u8()? {
        0 => None,
        1 => Some(r.u32()?),
        t => return Err(WireError::Tag(u32::from(t))),
    };
    with_cx(caller, |cx| {
        cx.draw(DrawOp::Sprite {
            name,
            src,
            dst,
            tint,
        });
    })?;
    // The compositor skips a name the atlas lacks; the layout keeps its box.
    reply.bool(true);
    Ok(())
}

fn size(caller: &mut Caller<'_, State>, reply: &mut Writer) -> Result<(), WireError> {
    let state = caller.data();
    let [w, h] = state.cx.as_ref().map_or([0.0, 0.0], |cx| cx.gui_size());
    reply.f32(w);
    reply.f32(h);
    Ok(())
}

fn text(
    caller: &mut Caller<'_, State>,
    r: &mut Reader<'_>,
    _reply: &mut Writer,
    scaled: bool,
) -> Result<(), WireError> {
    let text = r.str()?.to_owned();
    let x = r.f32()?;
    let y = r.f32()?;
    let argb = r.u32()?;
    let shadow = r.bool()?;
    let scale = if scaled { r.f32()? } else { 1.0 };
    with_cx(caller, |cx| {
        cx.draw(DrawOp::Text {
            text,
            x,
            y,
            argb,
            shadow,
            scale,
        });
    })
}

fn text_width(
    caller: &mut Caller<'_, State>,
    r: &mut Reader<'_>,
    reply: &mut Writer,
) -> Result<(), WireError> {
    let text = r.str()?;
    let width = caller
        .data()
        .cx
        .as_ref()
        .map_or(text.len() as f32 * 6.0, |cx| cx.text_width(text));
    reply.f32(width);
    Ok(())
}

fn fill(caller: &mut Caller<'_, State>, r: &mut Reader<'_>) -> Result<(), WireError> {
    let rect = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
    let argb = r.u32()?;
    with_cx(caller, |cx| cx.draw(DrawOp::Fill { rect, argb }))
}

fn gradient(caller: &mut Caller<'_, State>, r: &mut Reader<'_>) -> Result<(), WireError> {
    let rect = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
    let top = r.u32()?;
    let bottom = r.u32()?;
    with_cx(caller, |cx| cx.draw(DrawOp::Gradient { rect, top, bottom }))
}

fn clip(caller: &mut Caller<'_, State>, r: &mut Reader<'_>) -> Result<(), WireError> {
    let rect = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
    with_cx(caller, |cx| cx.draw(DrawOp::PushClip(rect)))
}

fn translation(
    caller: &mut Caller<'_, State>,
    r: &mut Reader<'_>,
    push: bool,
) -> Result<(), WireError> {
    let x = r.f32()?;
    let y = r.f32()?;
    let op = if push {
        DrawOp::PushTranslation(x, y)
    } else {
        DrawOp::Translate(x, y)
    };
    with_cx(caller, |cx| cx.draw(op))
}

fn ok_op(caller: &mut Caller<'_, State>, op: DrawOp) -> Result<(), WireError> {
    with_cx(caller, |cx| cx.draw(op))
}