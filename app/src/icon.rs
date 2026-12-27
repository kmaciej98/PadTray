// SPDX-License-Identifier: Apache-2.0

//! The tray icon: the icon of the program, in colour while a pad is on, with the battery level as a bar below it, and in
//! grey while none is. The pad is in the middle, in the same place and size in both; the bar takes the place of the lower
//! edge of the background.

use tiny_skia::{
    Color, FillRule, Mask, Paint, Path, PathBuilder, Pixmap, PremultipliedColorU8, Transform,
};

/// What the icon shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// No pad is on.
    Off,
    /// The level of the battery, `None` until the pad has said.
    On(Option<u8>),
}

/// Up to this size the drawing with fewer details is used, as in the icon of the program.
const FEW_DETAILS: u32 = 24;

// Made by `npm run icons` in app/ui.
const ICON: &[u8] = include_bytes!("../icons/tray.png");
const ICON_SMALL: &[u8] = include_bytes!("../icons/tray-small.png");

const RED: [u8; 4] = [232, 17, 35, 255];
const ORANGE: [u8; 4] = [255, 170, 0, 255];
const GREEN: [u8; 4] = [30, 200, 90, 255];
/// The empty part of the bar: visible on a dark and on a light taskbar.
const EMPTY: [u8; 4] = [128, 128, 128, 140];

/// The picture in `size` × `size` pixels, as RGBA without premultiplied alpha.
pub fn draw(size: u32, look: Look) -> Vec<u8> {
    let size = size.max(16);
    // A size from Windows is never too large for a picture.
    let mut picture = Pixmap::new(size, size).unwrap_or_else(|| unreachable!());
    let source = if size <= FEW_DETAILS {
        ICON_SMALL
    } else {
        ICON
    };
    shrink(source, &mut picture);
    match look {
        Look::Off => grey(&mut picture),
        Look::On(percent) => {
            cut(&mut picture, icon_height(size));
            bar(&mut picture, bar_height(size), percent);
        }
    }
    picture
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect()
}

fn bar_height(size: u32) -> u32 {
    (size * 5 + 16) / 32
}

/// Of the icon above the bar. There is a gap between them.
fn icon_height(size: u32) -> u32 {
    size - bar_height(size) - (size / 32).max(1)
}

/// Fills the picture with the one from the PNG file. Each pixel is the average of the area it covers.
fn shrink(png: &[u8], picture: &mut Pixmap) {
    // The files are part of the program, and a test reads them all.
    let source = Pixmap::decode_png(png).unwrap_or_else(|_| unreachable!());
    let width = picture.width();
    let columns = spans(source.width(), width);
    let rows = spans(source.height(), picture.height());
    let from = source.pixels();
    let to = picture.pixels_mut();
    for (y, row) in rows.iter().enumerate() {
        for (x, column) in columns.iter().enumerate() {
            let mut sum = [0.0_f32; 4];
            let mut area = 0.0;
            for &(source_y, part_y) in row {
                for &(source_x, part_x) in column {
                    let pixel = from[source_y * source.width() as usize + source_x];
                    let part = part_x * part_y;
                    area += part;
                    let channels = [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()];
                    for (sum, channel) in sum.iter_mut().zip(channels) {
                        *sum += f32::from(channel) * part;
                    }
                }
            }
            let [red, green, blue, alpha] = sum.map(|sum| (sum / area).round() as u8);
            to[y * width as usize + x] = premultiplied(red, green, blue, alpha);
        }
    }
}

/// For each of `to` pixels in a line: the pixels of a line of `from` it covers, and how much of each.
fn spans(from: u32, to: u32) -> Vec<Vec<(usize, f32)>> {
    let scale = from as f32 / to as f32;
    (0..to)
        .map(|index| {
            let start = index as f32 * scale;
            let end = ((index + 1) as f32 * scale).min(from as f32);
            (start as u32..end.ceil() as u32)
                .map(|at| {
                    let part = end.min((at + 1) as f32) - start.max(at as f32);
                    (at as usize, part)
                })
                .collect()
        })
        .collect()
}

fn premultiplied(red: u8, green: u8, blue: u8, alpha: u8) -> PremultipliedColorU8 {
    // `None` is for colours larger than their alpha.
    PremultipliedColorU8::from_rgba(red.min(alpha), green.min(alpha), blue.min(alpha), alpha)
        .unwrap_or(PremultipliedColorU8::TRANSPARENT)
}

fn grey(picture: &mut Pixmap) {
    for pixel in picture.pixels_mut() {
        let brightness = f32::from(pixel.red()) * 0.2126
            + f32::from(pixel.green()) * 0.7152
            + f32::from(pixel.blue()) * 0.0722;
        let brightness = brightness.round() as u8;
        *pixel = premultiplied(brightness, brightness, brightness, pixel.alpha());
    }
}

/// Leaves the upper `height` rows, with round corners at the bottom like those of the background.
fn cut(picture: &mut Pixmap, height: u32) {
    let size = picture.width();
    let (width, height) = (size as f32, height as f32);
    // It begins above the picture, where the corners are round already.
    let (Some(rest), Some(mut mask)) = (
        rounded(0.0, -width, width, width + height, width * 56.0 / 256.0),
        Mask::new(size, size),
    ) else {
        return;
    };
    mask.fill_path(&rest, FillRule::Winding, true, Transform::identity());
    picture.apply_mask(&mask);
}

/// The level of the battery along the lower edge, with round ends.
fn bar(picture: &mut Pixmap, height: u32, percent: Option<u8>) {
    let size = picture.width();
    let (width, height, top) = (size as f32, height as f32, (size - height) as f32);
    let (Some(whole), Some(mut inside)) = (pill(0.0, top, width, height), Mask::new(size, size))
    else {
        return;
    };
    let identity = Transform::identity();
    let mut fill = |path: &Path, [red, green, blue, alpha]: [u8; 4], mask: Option<&Mask>| {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(red, green, blue, alpha));
        picture.fill_path(path, &paint, FillRule::Winding, identity, mask);
    };
    fill(&whole, EMPTY, None);
    let Some(percent) = percent else {
        return;
    };
    let color = match percent {
        0..=25 => RED,
        26..=45 => ORANGE,
        _ => GREEN,
    };
    // At least a circle, so that the red of an almost empty battery can be seen.
    let filled = (width * f32::from(percent.min(100)) / 100.0)
        .round()
        .max(height);
    // It begins outside of the picture, so that also a short one has the round end of the whole bar on the left.
    if let Some(level) = pill(-width, top, width + filled, height) {
        inside.fill_path(&whole, FillRule::Winding, true, identity);
        fill(&level, color, Some(&inside));
    }
}

/// A rectangle with half circles as its ends.
fn pill(left: f32, top: f32, width: f32, height: f32) -> Option<Path> {
    rounded(left, top, width, height, height / 2.0)
}

/// A rectangle with round corners.
fn rounded(left: f32, top: f32, width: f32, height: f32, radius: f32) -> Option<Path> {
    // Quarter circles as Bézier curves.
    let bend = radius * (1.0 - 0.552_284_8);
    let (right, bottom) = (left + width, top + height);
    let mut path = PathBuilder::new();
    path.move_to(left + radius, top);
    path.line_to(right - radius, top);
    path.cubic_to(right - bend, top, right, top + bend, right, top + radius);
    path.line_to(right, bottom - radius);
    path.cubic_to(
        right,
        bottom - bend,
        right - bend,
        bottom,
        right - radius,
        bottom,
    );
    path.line_to(left + radius, bottom);
    path.cubic_to(
        left + bend,
        bottom,
        left,
        bottom - bend,
        left,
        bottom - radius,
    );
    path.line_to(left, top + radius);
    path.cubic_to(left, top + bend, left + bend, top, left + radius, top);
    path.close();
    path.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Of screens with 100% to 400%, and one in between.
    const SIZES: [u32; 9] = [16, 20, 24, 28, 32, 36, 40, 48, 64];

    fn pixel(picture: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * size + x) * 4) as usize;
        picture[at..at + 4].try_into().unwrap()
    }

    /// The row in the middle of the bar.
    fn bar_row(size: u32) -> u32 {
        size - 1 - bar_height(size) / 2
    }

    #[test]
    fn the_bar_shows_the_level_in_colour() {
        for size in SIZES {
            for (percent, colour) in [(5, RED), (25, RED), (35, ORANGE), (75, GREEN), (100, GREEN)]
            {
                let picture = draw(size, Look::On(Some(percent)));
                assert_eq!(picture.len(), (size * size * 4) as usize);
                // Pixels at the round ends are a mixture, so only those of the full colour count.
                let filled = (0..size)
                    .filter(|&x| pixel(&picture, size, x, bar_row(size)) == colour)
                    .count() as f32;
                let least = bar_height(size) as f32;
                let expected = (size as f32 * f32::from(percent) / 100.0).max(least);
                assert!(
                    filled <= expected + 0.5 && filled >= expected - 2.5,
                    "size {size}, {percent}%: {filled} pixels"
                );
                // The corners are round.
                let corner = pixel(&picture, size, 0, size - 1)[3];
                assert!(corner < 255, "size {size}, {percent}%: {corner}");
            }
        }
    }

    #[test]
    fn the_bar_is_empty_until_the_level_is_known() {
        for size in SIZES {
            let picture = draw(size, Look::On(None));
            for x in 2..size - 2 {
                let [red, green, blue, alpha] = pixel(&picture, size, x, bar_row(size));
                assert!(red == green && green == blue && alpha == EMPTY[3], "{size}");
            }
        }
    }

    #[test]
    fn the_pad_is_in_the_same_place_with_and_without_the_bar() {
        for size in SIZES {
            let (on, off) = (draw(size, Look::On(Some(50))), draw(size, Look::Off));
            let mut grey_on = Pixmap::new(size, size).unwrap();
            for (to, from) in grey_on.pixels_mut().iter_mut().zip(on.chunks(4)) {
                *to = premultiplied(from[0], from[1], from[2], from[3]);
            }
            grey(&mut grey_on);
            // Above the round corners at the bottom both are the same, except for the colour.
            for y in 0..icon_height(size) - size * 56 / 256 - 1 {
                for x in 0..size {
                    let on = grey_on.pixel(x, y).unwrap();
                    let off = pixel(&off, size, x, y);
                    assert_eq!(on.alpha(), off[3], "size {size}: {x}, {y}");
                    if off[3] == 255 {
                        let difference = on.red().abs_diff(off[0]);
                        assert!(difference <= 1, "size {size}: {x}, {y}");
                    }
                }
            }
            // There is a gap above the bar, and the icon without one fills the square.
            let gap = icon_height(size);
            assert!(gap < size - bar_height(size));
            assert!((0..size).all(|x| pixel(&on, size, x, gap)[3] == 0));
            assert_eq!(pixel(&off, size, size / 2, size - 1)[3], 255);
        }
    }

    #[test]
    fn the_icon_is_blue_with_a_pad_and_grey_without() {
        for size in SIZES {
            let on = draw(size, Look::On(None));
            let [red, _, blue, _] = pixel(&on, size, size / 2, 0);
            assert!(blue > red, "size {size}");
            let off = draw(size, Look::Off);
            assert!(off.chunks(4).all(|p| p[0] == p[1] && p[1] == p[2]));
        }
    }

    /// Writes the icons into the folder PADTRAY_PICTURES, as raw pixels: `cargo test tray_pictures -- --ignored`.
    #[test]
    #[ignore = "for looking at the icons"]
    fn tray_pictures() {
        let folder = std::path::PathBuf::from(std::env::var_os("PADTRAY_PICTURES").unwrap());
        let looks = [
            ("off", Look::Off),
            ("unknown", Look::On(None)),
            ("5", Look::On(Some(5))),
            ("35", Look::On(Some(35))),
            ("75", Look::On(Some(75))),
            ("100", Look::On(Some(100))),
        ];
        for size in SIZES {
            for (name, look) in looks {
                std::fs::write(folder.join(format!("{name}-{size}.rgba")), draw(size, look))
                    .unwrap();
            }
        }
    }
}
