//! The Island as a still picture, drawn by the code that draws it on screen.

use egui::{Color32, ColorImage, Painter, Pos2, Rect, TextureHandle, TextureOptions, Ui, vec2};
use wingmode_overlay::island::{IslandSnapshot, Motion, PAD_X};
use wingmode_overlay::{IslandView, render_island};

#[derive(Clone)]
struct Picture {
    view: IslandView,
    scale: f32,
    texture: TextureHandle,
    top: f32,
}

/// Paints `view` with the middle of its upper edge at `at`.
pub fn island_picture(ui: &Ui, p: &Painter, view: &IslandView, at: Pos2) {
    let id = egui::Id::unique("island-picture");
    let scale = ui.pixels_per_point();
    let kept = ui
        .data(|d| d.get_temp::<Picture>(id))
        .filter(|k| k.view == *view && k.scale == scale);
    let Some(picture) = kept.or_else(|| draw(ui, view, scale)) else {
        return;
    };
    let size = picture.texture.resolution_vec2() / scale;
    let corner = at - vec2(PAD_X + wingmode_overlay::island::MAX_W / 2.0, picture.top);
    let corner = (corner.to_vec2() * scale).round() / scale;
    p.image(
        picture.texture.id(),
        Rect::from_min_size(corner.to_pos2(), size),
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
    ui.data_mut(|d| d.insert_temp(id, picture));
}

fn draw(ui: &Ui, view: &IslandView, scale: f32) -> Option<Picture> {
    // Two seconds of motion, so that everything has arrived.
    let mut motion = Motion::default();
    motion.observe(0.0, None, view, false);
    for i in 0..120 {
        motion.tick(f64::from(i) / 60.0, view, false, true);
    }
    let frame = render_island(&IslandSnapshot {
        view,
        ghost: None,
        anim: &motion.anim(view, false),
        scale,
        time: 2.0,
        hovered: None,
        animate: false,
    })?;
    let size = [
        frame.pixmap.width() as usize,
        frame.pixmap.height() as usize,
    ];
    let image = ColorImage::from_rgba_premultiplied(size, frame.pixmap.data());
    Some(Picture {
        view: view.clone(),
        scale,
        texture: ui
            .ctx()
            .load_texture("island", image, TextureOptions::LINEAR),
        top: frame.top_l,
    })
}
