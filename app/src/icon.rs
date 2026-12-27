// SPDX-License-Identifier: Apache-2.0

//! The tray icon, drawn from the state like the first version of PadTray drew it: a battery whose bar shows the level in
//! colour, a bolt while charging, and a struck-through pad when no pad is on. Coordinates are in sixteenths of the icon.

use tiny_skia::{
    BlendMode, Color, FillRule, LineCap, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

/// What the icon shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// `None` if no pad is on.
    pub pad: Option<PadLook>,
    /// The taskbar is light, so the drawing must be dark.
    pub light: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadLook {
    /// `None` until the pad has said.
    pub percent: Option<u8>,
    pub charging: bool,
}

type Rgb = [u8; 3];

const RED: Rgb = [232, 17, 35];
const ORANGE: Rgb = [255, 170, 0];
const GREEN: Rgb = [30, 200, 90];
const YELLOW: Rgb = [255, 220, 0];
const BOLT_EDGE: Rgb = [20, 20, 20];
const WHITE: Rgb = [255, 255, 255];

fn rgb([red, green, blue]: Rgb) -> Color {
    Color::from_rgba8(red, green, blue, 255)
}

/// The picture in `size` × `size` pixels, as RGBA without premultiplied alpha.
pub fn draw(size: u32, look: Look) -> Vec<u8> {
    let size = size.max(16);
    // A size from Windows is never too large for a picture.
    let mut pixmap = Pixmap::new(size, size).unwrap_or_else(|| unreachable!());
    match look.pad {
        None => no_pad(&mut pixmap, size, look.light),
        Some(pad) => battery(&mut pixmap, size, pad, look.light),
    }
    pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect()
}

fn paint(color: Color, anti_alias: bool) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = anti_alias;
    paint
}

fn eraser(anti_alias: bool) -> Paint<'static> {
    Paint {
        blend_mode: BlendMode::Clear,
        ..paint(Color::BLACK, anti_alias)
    }
}

fn rect(pixmap: &mut Pixmap, x: i32, y: i32, width: i32, height: i32, paint: &Paint) {
    // Empty for the smallest sizes, which is what the arithmetic of the first version gave there too.
    if let Some(rect) = Rect::from_xywh(x as f32, y as f32, width as f32, height as f32) {
        pixmap.fill_rect(rect, paint, Transform::identity(), None);
    }
}

/// A battery on its side with the level as a bar: on whole pixels, so that it stays sharp.
fn battery(pixmap: &mut Pixmap, size: u32, pad: PadLook, light: bool) {
    let size = size as i32;
    let outline = rgb(if light { [30, 30, 30] } else { WHITE });
    let line = (size / 16).max(1);
    let nub_width = (size / 8).max(2);
    let body_width = size - nub_width;
    let body_height = size * 10 / 16;
    let body_y = (size - body_height) / 2;
    let nub_height = body_height / 2;
    let solid = paint(outline, false);
    rect(pixmap, 0, body_y, body_width, body_height, &solid);
    rect(
        pixmap,
        body_width,
        body_y + (body_height - nub_height) / 2,
        nub_width,
        nub_height,
        &solid,
    );
    rect(
        pixmap,
        line,
        body_y + line,
        body_width - 2 * line,
        body_height - 2 * line,
        &eraser(false),
    );

    if let Some(percent) = pad.percent {
        let gap = if size >= 20 { line } else { 1 };
        let inset = line + gap;
        let (width, height) = (body_width - 2 * inset, body_height - 2 * inset);
        let filled =
            ((f64::from(width) * f64::from(percent.min(100)) / 100.0).round() as i32).max(1);
        let color = match percent {
            0..=25 => RED,
            26..=45 => ORANGE,
            _ => GREEN,
        };
        rect(
            pixmap,
            inset,
            body_y + inset,
            filled,
            height,
            &paint(rgb(color), false),
        );
    }

    if pad.charging {
        let unit = size as f32 / 16.0;
        let points = [
            (8.6, 2.0),
            (3.6, 8.6),
            (6.8, 8.6),
            (5.6, 14.0),
            (10.8, 7.0),
            (7.6, 7.0),
            (9.2, 2.0),
        ];
        let mut bolt = PathBuilder::new();
        for (index, (x, y)) in points.into_iter().enumerate() {
            if index == 0 {
                bolt.move_to(x * unit, y * unit);
            } else {
                bolt.line_to(x * unit, y * unit);
            }
        }
        bolt.close();
        if let Some(bolt) = bolt.finish() {
            let identity = Transform::identity();
            pixmap.fill_path(
                &bolt,
                &paint(rgb(YELLOW), true),
                FillRule::Winding,
                identity,
                None,
            );
            let edge = Stroke {
                width: (unit * 0.9).max(1.0),
                ..Stroke::default()
            };
            pixmap.stroke_path(&bolt, &paint(rgb(BOLT_EDGE), true), &edge, identity, None);
        }
    }
}

/// A grey pad with a cross and two buttons cut out, struck through.
fn no_pad(pixmap: &mut Pixmap, size: u32, light: bool) {
    let unit = size as f32 / 16.0;
    let grey = rgb(if light {
        [110, 110, 110]
    } else {
        [150, 150, 150]
    });
    let identity = Transform::identity();
    let fill = |pixmap: &mut Pixmap, path: Option<tiny_skia::Path>, paint: &Paint| {
        if let Some(path) = path {
            pixmap.fill_path(&path, paint, FillRule::Winding, identity, None);
        }
    };

    // The body: rounded at the top, straight at the bottom, where the grips continue it.
    let (x, y, width, height, radius) =
        (0.5 * unit, 4.0 * unit, 15.0 * unit, 6.5 * unit, 3.0 * unit);
    // Quarter circles as Bézier curves.
    let bend = radius * (1.0 - 0.552_284_8);
    let mut body = PathBuilder::new();
    body.move_to(x, y + radius);
    body.cubic_to(x, y + bend, x + bend, y, x + radius, y);
    body.line_to(x + width - radius, y);
    body.cubic_to(
        x + width - bend,
        y,
        x + width,
        y + bend,
        x + width,
        y + radius,
    );
    body.line_to(x + width, y + height);
    body.line_to(x, y + height);
    body.close();
    let solid = paint(grey, true);
    fill(pixmap, body.finish(), &solid);
    for left in [0.5, 10.5] {
        let grip = Rect::from_xywh(left * unit, 6.0 * unit, 5.0 * unit, 8.0 * unit);
        fill(pixmap, grip.and_then(PathBuilder::from_oval), &solid);
    }

    let clear = eraser(true);
    let thickness = (1.1 * unit).max(1.0);
    let (cross_x, cross_y, arm) = (3.8 * unit, 7.6 * unit, 1.6 * unit);
    for cut in [
        Rect::from_xywh(
            cross_x - arm,
            cross_y - thickness / 2.0,
            arm * 2.0,
            thickness,
        ),
        Rect::from_xywh(
            cross_x - thickness / 2.0,
            cross_y - arm,
            thickness,
            arm * 2.0,
        ),
    ]
    .into_iter()
    .flatten()
    {
        pixmap.fill_rect(cut, &clear, identity, None);
    }
    let diameter = (1.6 * unit).max(1.5);
    for (button_x, button_y) in [(11.4, 6.4), (13.0, 8.0)] {
        let button = Rect::from_xywh(
            button_x * unit - diameter / 2.0,
            button_y * unit - diameter / 2.0,
            diameter,
            diameter,
        );
        fill(pixmap, button.and_then(PathBuilder::from_oval), &clear);
    }

    // The stroke lies in a transparent gap, so that it stands out from the pad.
    let line_width = (1.5 * unit).max(1.5);
    let mut slash = PathBuilder::new();
    slash.move_to(1.5 * unit, 1.5 * unit);
    slash.line_to(14.5 * unit, 14.5 * unit);
    let Some(slash) = slash.finish() else {
        return;
    };
    let gap = Stroke {
        width: line_width * 2.0,
        ..Stroke::default()
    };
    pixmap.stroke_path(&slash, &clear, &gap, identity, None);
    let line = Stroke {
        width: line_width,
        line_cap: LineCap::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(&slash, &solid, &line, identity, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(picture: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * size + x) * 4) as usize;
        picture[at..at + 4].try_into().unwrap()
    }

    fn pad(percent: Option<u8>, charging: bool) -> Look {
        Look {
            pad: Some(PadLook { percent, charging }),
            light: false,
        }
    }

    #[test]
    fn the_bar_shows_the_level_in_colour() {
        for size in [16, 20, 24, 32, 40] {
            for (percent, colour) in [(15, RED), (35, ORANGE), (75, GREEN)] {
                let picture = draw(size, pad(Some(percent), false));
                assert_eq!(picture.len(), (size * size * 4) as usize);
                // The left end of the bar, in the middle of the height.
                let [r, g, b, a] = pixel(&picture, size, size / 16 + 2, size / 2);
                assert_eq!([r, g, b, a], [colour[0], colour[1], colour[2], 255]);
            }
            // Empty in the battery before anything is known, the outline in the colour of the taskbar's text.
            let unknown = draw(size, pad(None, false));
            assert_eq!(pixel(&unknown, size, size / 4, size / 2)[3], 0);
            assert_eq!(pixel(&unknown, size, 0, size / 2), [255, 255, 255, 255]);
            let light = draw(
                size,
                Look {
                    light: true,
                    ..pad(None, false)
                },
            );
            assert_eq!(pixel(&light, size, 0, size / 2), [30, 30, 30, 255]);
        }
    }

    #[test]
    fn a_full_bar_ends_inside_the_battery() {
        let size = 32;
        let picture = draw(size, pad(Some(100), false));
        let filled = (0..size)
            .filter(|&x| pixel(&picture, size, x, size / 2)[1] == 200)
            .count();
        assert_eq!(filled, 28 - 4 * 2);
    }

    #[test]
    fn charging_shows_a_yellow_bolt() {
        let size = 32;
        let picture = draw(size, pad(Some(50), true));
        let yellow = picture
            .chunks(4)
            .filter(|p| p[0] == 255 && p[1] == 220 && p[2] == 0)
            .count();
        assert!(yellow > 20, "{yellow}");
    }

    #[test]
    fn no_pad_is_grey_and_struck_through() {
        for size in [16, 24, 32] {
            let picture = draw(
                size,
                Look {
                    pad: None,
                    light: false,
                },
            );
            // The middle of the cross is cut out of the body.
            let unit = size as f32 / 16.0;
            let centre = pixel(&picture, size, (3.8 * unit) as u32, (7.6 * unit) as u32);
            assert!(centre[3] < 40, "size {size}: {centre:?}");
            // The stroke goes through the middle of the picture.
            assert_eq!(
                pixel(&picture, size, size / 2, size / 2)[..3],
                [150, 150, 150]
            );
            // Nothing coloured.
            assert!(picture
                .chunks(4)
                .all(|p| p[3] == 0 || (p[0] == p[1] && p[1] == p[2])));
        }
    }
}
