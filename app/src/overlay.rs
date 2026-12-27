// SPDX-License-Identifier: Apache-2.0

//! Notices on the screen: a card like those in the settings, at the top of the main screen, above everything, also above
//! games in full screen. It does not take the focus and clicks go through it, so it never gets in the way. It goes after a
//! few seconds, and a new one replaces it.
//!
//! These are plain windows of Windows, not web pages: a notice must appear also when nothing else of PadTray is open. The
//! colours and the battery are those of `ui/src/style.css` and `settings.tsx`.

use std::{
    cell::RefCell,
    sync::{
        mpsc::{self, Receiver, Sender},
        OnceLock,
    },
    thread,
};

use tiny_skia::{Color, FillRule, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM},
        Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, GdiFlush,
            GetTextExtentPoint32W, SelectObject, SetBkMode, SetTextColor, TextOutW, AC_SRC_ALPHA,
            AC_SRC_OVER, ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
            DEFAULT_CHARSET, DIB_RGB_COLORS, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD, HBITMAP, HDC,
            HFONT, OUT_DEFAULT_PRECIS, TRANSPARENT,
        },
        System::{
            Diagnostics::Debug::MessageBeep, LibraryLoader::GetModuleHandleW,
            Threading::GetCurrentThreadId,
        },
        UI::{
            HiDpi::GetDpiForSystem,
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
                GetSystemMetrics, KillTimer, PeekMessageW, PostThreadMessageW, RegisterClassW,
                SetTimer, SetWindowPos, TranslateMessage, UpdateLayeredWindow, HTTRANSPARENT,
                HWND_TOPMOST, MB_ICONASTERISK, MB_ICONEXCLAMATION, MSG, PM_NOREMOVE, SM_CXSCREEN,
                SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, ULW_ALPHA,
                WM_APP, WM_NCHITTEST, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
                WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    },
};

/// One notice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    /// Below the title, if there is more to say.
    pub text: String,
    pub battery: Option<Battery>,
    /// The warning sound of Windows instead of its information sound.
    pub alert: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

const CLASS: PCWSTR = w!("PadTrayNotice");
/// How long a notice stays.
const LIFE_MS: u32 = 9000;
/// Games in full screen put themselves on top now and then. The notice goes back over them this often.
const ON_TOP_MS: u32 = 500;
/// It appears and goes in this many pictures.
const FADE_STEPS: i32 = 10;
const FADE_MS: u32 = 15;
const LIFE_TIMER: usize = 1;
const ON_TOP_TIMER: usize = 2;
const FADE_TIMER: usize = 3;
/// Tells the thread that a notice is waiting.
const WM_NOTICE: u32 = WM_APP + 1;

// Sizes at 100 % scaling. The shadow is part of the window, around the card.
const SHADOW: f32 = 20.0;
const RADIUS: f32 = 12.0;
const PADDING: f32 = 20.0;
const GAP: f32 = 16.0;
const HEIGHT: f32 = 76.0;
const SMALLEST_WIDTH: f32 = 260.0;
/// The battery is drawn in the 36 × 18 units of the page.
const BATTERY: (f32, f32) = (36.0, 18.0);
const BATTERY_SCALE: f32 = 1.35;
const TITLE_SIZE: f32 = 18.0;
const TEXT_SIZE: f32 = 15.0;
const LINES_GAP: f32 = 2.0;
/// While it appears, it comes down from this far above its place.
const SLIDE: f32 = 14.0;

type Rgb = [u8; 3];

struct Colours {
    card: Rgb,
    line: Rgb,
    text: Rgb,
    soft_text: Rgb,
    outline: Rgb,
    good: Rgb,
    medium: Rgb,
    bad: Rgb,
}

const LIGHT: Colours = Colours {
    card: [0xFD, 0xFD, 0xFD],
    line: [0xD9, 0xD9, 0xDD],
    text: [0x1B, 0x1B, 0x1F],
    soft_text: [0x5C, 0x5C, 0x66],
    outline: [0x85, 0x85, 0x8C],
    good: [0x13, 0x83, 0x3F],
    medium: [0xA3, 0x5D, 0x00],
    bad: [0xB3, 0x26, 0x1E],
};

const DARK: Colours = Colours {
    card: [0x2B, 0x2B, 0x2B],
    line: [0x45, 0x45, 0x45],
    text: [0xFF, 0xFF, 0xFF],
    soft_text: [0xC5, 0xC5, 0xCB],
    outline: [0x9A, 0x9A, 0x9A],
    good: [0x6F, 0xDC, 0x97],
    medium: [0xFF, 0xC3, 0x5C],
    bad: [0xFF, 0x7B, 0x6E],
};

static QUEUE: OnceLock<(Sender<Notice>, u32)> = OnceLock::new();

/// Shows a notice. The first call starts the thread that owns the windows.
pub fn show(notice: Notice) {
    let (sender, thread) = QUEUE.get_or_init(|| {
        let (sender, receiver) = mpsc::channel();
        let (started, id) = mpsc::channel();
        thread::Builder::new()
            .name("notices".into())
            .spawn(move || run(&receiver, &started))
            // Without the thread there are no notices, which is all that is lost.
            .map_or((sender.clone(), 0), |_| (sender, id.recv().unwrap_or(0)))
    });
    if sender.send(notice).is_ok() && *thread != 0 {
        // SAFETY: Has no requirements. If the thread has no queue yet, it reads the channel when it gets one.
        let _ = unsafe { PostThreadMessageW(*thread, WM_NOTICE, WPARAM(0), LPARAM(0)) };
    }
}

thread_local! {
    /// The notice that is shown now.
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

struct Shown {
    window: HWND,
    picture: Picture,
    /// Where it stays, in pixels of the screen.
    place: POINT,
    /// How far it slides while it appears.
    slide: i32,
    /// 0 is invisible, [`FADE_STEPS`] is there.
    step: i32,
    leaving: bool,
}

fn run(notices: &Receiver<Notice>, started: &Sender<u32>) {
    // SAFETY: Has no requirements.
    let instance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_procedure),
        hInstance: instance.into(),
        lpszClassName: CLASS,
        ..Default::default()
    };
    // SAFETY: The structure and its strings are valid for the call. Failing, the windows cannot be made below.
    unsafe { RegisterClassW(&class) };
    // Calling into the message functions gives the thread its queue, which must be there before others post to it.
    let mut message = MSG::default();
    // SAFETY: `message` is valid for the call, which only looks.
    let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
    // SAFETY: Has no requirements.
    let _ = started.send(unsafe { GetCurrentThreadId() });
    // SAFETY: `message` is valid for the calls. The loop ends with the process.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        if message.message == WM_NOTICE && message.hwnd.is_invalid() {
            // Only the newest matters if several came at once.
            if let Some(notice) = notices.try_iter().last() {
                open(&notice, instance.into());
            }
            continue;
        }
        // SAFETY: As above.
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn open(notice: &Notice, instance: HINSTANCE) {
    close();
    // SAFETY: Has no requirements.
    let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
    let colours = if crate::tray::light_apps() {
        &LIGHT
    } else {
        &DARK
    };
    let Some(picture) = draw(notice, colours, scale) else {
        return;
    };
    // SAFETY: Has no requirements. The main screen, in pixels, because the program knows the scaling of each screen.
    let (screen_width, screen_height) =
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let place = POINT {
        x: (screen_width - picture.size.cx) / 2,
        y: screen_height / 14 - (SHADOW * scale) as i32,
    };
    let style =
        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_LAYERED;
    // SAFETY: The class is registered by this thread and the strings are constants.
    let window = unsafe {
        CreateWindowExW(
            style,
            CLASS,
            w!("PadTray"),
            WS_POPUP,
            place.x,
            place.y,
            picture.size.cx,
            picture.size.cy,
            None,
            None,
            Some(instance),
            None,
        )
    };
    let Ok(window) = window else { return };
    let shown = Shown {
        window,
        picture,
        place,
        slide: (SLIDE * scale) as i32,
        step: 0,
        leaving: false,
    };
    shown.update();
    SHOWN.with_borrow_mut(|current| *current = Some(shown));
    keep_on_top(window);
    // SAFETY: The window was made by this thread and is valid. Without a timer the notice only stays longer.
    unsafe {
        SetTimer(Some(window), FADE_TIMER, FADE_MS, None);
        SetTimer(Some(window), LIFE_TIMER, LIFE_MS, None);
        SetTimer(Some(window), ON_TOP_TIMER, ON_TOP_MS, None);
        let _ = MessageBeep(if notice.alert {
            MB_ICONEXCLAMATION
        } else {
            MB_ICONASTERISK
        });
    }
}

impl Shown {
    /// Gives Windows the picture as it is at this step.
    fn update(&self) {
        let part = self.step as f32 / FADE_STEPS as f32;
        // Fast at first and then slower, like the menus of Windows.
        let part = 1.0 - (1.0 - part) * (1.0 - part);
        let place = POINT {
            x: self.place.x,
            y: self.place.y - ((1.0 - part) * self.slide as f32) as i32,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: (part * 255.0) as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        // SAFETY: The window belongs to this thread, the picture is as large as it says, and the rest is valid for the call.
        let _ = unsafe {
            UpdateLayeredWindow(
                self.window,
                None,
                Some(&place),
                Some(&self.picture.size),
                Some(self.picture.context),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        };
    }
}

/// The next picture of appearing or leaving. Returns whether the notice has gone.
fn fade() -> bool {
    SHOWN.with_borrow_mut(|shown| {
        let Some(shown) = shown else { return false };
        shown.step += if shown.leaving { -1 } else { 1 };
        shown.update();
        let done = shown.step <= 0 || shown.step >= FADE_STEPS;
        if done {
            // SAFETY: The window belongs to this thread.
            let _ = unsafe { KillTimer(Some(shown.window), FADE_TIMER) };
        }
        done && shown.leaving
    })
}

fn leave() {
    SHOWN.with_borrow_mut(|shown| {
        if let Some(shown) = shown {
            shown.leaving = true;
            // SAFETY: The window belongs to this thread.
            unsafe {
                let _ = KillTimer(Some(shown.window), LIFE_TIMER);
                SetTimer(Some(shown.window), FADE_TIMER, FADE_MS, None);
            }
        }
    });
}

fn keep_on_top(window: HWND) {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
    // SAFETY: The window belongs to this thread. Failing, it stays where it is.
    let _ = unsafe { SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) };
}

fn close() {
    if let Some(shown) = SHOWN.with_borrow_mut(Option::take) {
        // SAFETY: The window belongs to this thread and nothing uses it any more. Its timers go with it.
        let _ = unsafe { DestroyWindow(shown.window) };
    }
}

unsafe extern "system" fn window_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_TIMER if wparam.0 == FADE_TIMER => {
            if fade() {
                close();
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == LIFE_TIMER => {
            leave();
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == ON_TOP_TIMER => {
            keep_on_top(window);
            LRESULT(0)
        }
        // Clicks go to whatever lies below.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        // SAFETY: The arguments are those Windows passed to this procedure.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// A finished notice as a bitmap of Windows, with transparency.
struct Picture {
    context: HDC,
    bitmap: HBITMAP,
    size: SIZE,
    memory: *mut u8,
}

impl Picture {
    /// Blue, green, red and transparency of each pixel, from the top left.
    fn pixels(&mut self) -> &mut [u8] {
        let length = self.size.cx as usize * self.size.cy as usize * 4;
        // SAFETY: The memory of the bitmap has four bytes for each pixel and lives as long as the picture.
        unsafe { std::slice::from_raw_parts_mut(self.memory, length) }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: Both belong to this value. The bitmap can be deleted when its context has gone.
        unsafe {
            let _ = DeleteDC(self.context);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

/// A font of this size in pixels.
struct Font(HFONT);

impl Font {
    fn new(size: f32, bold: bool) -> Self {
        let weight = if bold { FW_SEMIBOLD } else { FW_NORMAL };
        // SAFETY: The face name is a constant. Fails only without memory, and then the default font is used.
        Self(unsafe {
            CreateFontW(
                -(size.round() as i32),
                0,
                0,
                0,
                weight.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                Default::default(),
                // Shades of grey: the coloured edges of ClearType look wrong on a window with transparency.
                ANTIALIASED_QUALITY,
                FF_DONTCARE.0 as u32,
                w!("Segoe UI"),
            )
        })
    }

    fn measure(&self, context: HDC, text: &[u16]) -> SIZE {
        let mut size = SIZE::default();
        // SAFETY: The context and the font are valid, and the font is selected only meanwhile.
        unsafe {
            let previous = SelectObject(context, self.0.into());
            let _ = GetTextExtentPoint32W(context, text, &mut size);
            SelectObject(context, previous);
        }
        size
    }

    fn write(&self, context: HDC, x: i32, y: i32, [red, green, blue]: Rgb, text: &[u16]) {
        let colour = COLORREF(u32::from_le_bytes([red, green, blue, 0]));
        // SAFETY: As above.
        unsafe {
            let previous = SelectObject(context, self.0.into());
            SetBkMode(context, TRANSPARENT);
            SetTextColor(context, colour);
            let _ = TextOutW(context, x, y, text);
            SelectObject(context, previous);
        }
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: Belongs to this value and is not selected anywhere.
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

/// Draws a notice. `None` only without memory.
fn draw(notice: &Notice, colours: &Colours, scale: f32) -> Option<Picture> {
    // SAFETY: Has no requirements. Deleted with the picture.
    let context = unsafe { CreateCompatibleDC(None) };
    let (title, text): (Vec<u16>, Vec<u16>) = (
        notice.title.encode_utf16().collect(),
        notice.text.encode_utf16().collect(),
    );
    let (title_font, text_font) = (
        Font::new(TITLE_SIZE * scale, true),
        Font::new(TEXT_SIZE * scale, false),
    );
    let title_size = title_font.measure(context, &title);
    let text_size = if text.is_empty() {
        SIZE::default()
    } else {
        text_font.measure(context, &text)
    };

    let indent = notice
        .battery
        .map_or(0.0, |_| BATTERY.0 * BATTERY_SCALE + GAP);
    let lines_width = title_size.cx.max(text_size.cx) as f32;
    let card_width = (lines_width + (2.0 * PADDING + indent) * scale)
        .max(SMALLEST_WIDTH * scale)
        .ceil();
    let (left, top) = ((SHADOW * scale).round(), (SHADOW * scale).round());
    let card = (card_width, (HEIGHT * scale).round());
    let (width, height) = ((card.0 + 2.0 * left) as u32, (card.1 + 2.0 * top) as u32);
    let mut pixmap = Pixmap::new(width, height)?;
    draw_card(&mut pixmap, (left, top), card, colours, scale);
    if let Some(battery) = notice.battery {
        let place = Transform::from_scale(scale * BATTERY_SCALE, scale * BATTERY_SCALE)
            .post_translate(
                left + PADDING * scale,
                top + (card.1 - BATTERY.1 * BATTERY_SCALE * scale) / 2.0,
            );
        draw_battery(&mut pixmap, battery, place, colours);
    }

    let mut picture = into_bitmap(context, &pixmap)?;
    // The lines together are in the middle of the card.
    let gap = if text.is_empty() {
        0.0
    } else {
        LINES_GAP * scale
    };
    let lines_height = (title_size.cy + text_size.cy) as f32 + gap;
    let x = (left + (PADDING + indent) * scale) as i32;
    let y = top + (card.1 - lines_height) / 2.0;
    title_font.write(context, x, y as i32, colours.text, &title);
    let second = y + title_size.cy as f32 + gap;
    text_font.write(context, x, second as i32, colours.soft_text, &text);
    // SAFETY: Has no requirements. Afterwards the text is in the memory of the bitmap.
    let _ = unsafe { GdiFlush() };
    // Writing sets the transparency of what it touches to nothing. That is all inside the card, which has none.
    let pixels = picture.pixels().as_chunks_mut::<4>().0;
    for (pixel, drawn) in pixels.iter_mut().zip(pixmap.pixels()) {
        pixel[3] = drawn.alpha();
    }
    Some(picture)
}

fn colour([red, green, blue]: Rgb, alpha: u8) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(red, green, blue, alpha));
    paint
}

fn draw_card(
    pixmap: &mut Pixmap,
    (left, top): (f32, f32),
    (width, height): (f32, f32),
    colours: &Colours,
    scale: f32,
) {
    let identity = Transform::identity();
    // Many faint outlines, one inside the other, look like a soft shadow. It falls a little downwards.
    let reach = (SHADOW * 0.8 * scale) as i32;
    for spread in (1..=reach).rev() {
        let spread = spread as f32;
        let down = 3.0 * scale;
        let shape = rounded(
            left - spread,
            top - spread + down,
            width + 2.0 * spread,
            height + 2.0 * spread,
            RADIUS * scale + spread,
        );
        let strength = 34.0 / reach as f32;
        let paint = colour([0, 0, 0], strength.max(1.0) as u8);
        if let Some(shape) = shape {
            pixmap.fill_path(&shape, &paint, FillRule::Winding, identity, None);
        }
    }
    let line = scale.round().max(1.0);
    let shapes = [(0.0, colours.line), (line, colours.card)];
    for (inset, fill) in shapes {
        let shape = rounded(
            left + inset,
            top + inset,
            width - 2.0 * inset,
            height - 2.0 * inset,
            RADIUS * scale - inset,
        );
        if let Some(shape) = shape {
            pixmap.fill_path(
                &shape,
                &colour(fill, 255),
                FillRule::Winding,
                identity,
                None,
            );
        }
    }
}

/// The battery of the settings page.
fn draw_battery(pixmap: &mut Pixmap, battery: Battery, place: Transform, colours: &Colours) {
    let outline = Stroke {
        width: 1.5,
        ..Stroke::default()
    };
    if let Some(body) = rounded(1.0, 1.0, 30.0, 16.0, 3.5) {
        pixmap.stroke_path(&body, &colour(colours.outline, 255), &outline, place, None);
    }
    let percent = battery.percent.min(100);
    let level = match percent {
        0..=25 => colours.bad,
        26..=45 => colours.medium,
        _ => colours.good,
    };
    let filled = (24.0 * f32::from(percent) / 100.0).max(1.5);
    for (shape, fill) in [
        (rounded(32.0, 6.0, 3.0, 6.0, 1.0), colours.outline),
        (rounded(4.0, 4.0, filled, 10.0, 1.5), level),
    ] {
        if let Some(shape) = shape {
            pixmap.fill_path(&shape, &colour(fill, 255), FillRule::Winding, place, None);
        }
    }
    if battery.charging {
        let mut bolt = PathBuilder::new();
        bolt.move_to(18.5, 2.0);
        for (x, y) in [
            (12.0, 10.0),
            (16.5, 10.0),
            (15.0, 16.0),
            (22.0, 7.5),
            (17.5, 7.5),
            (19.0, 2.0),
        ] {
            bolt.line_to(x, y);
        }
        bolt.close();
        if let Some(bolt) = bolt.finish() {
            let edge = Stroke {
                width: 1.0,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            let yellow = colour([0xFF, 0xDC, 0x00], 255);
            pixmap.fill_path(&bolt, &yellow, FillRule::Winding, place, None);
            pixmap.stroke_path(&bolt, &colour([0x14, 0x14, 0x14], 255), &edge, place, None);
        }
    }
}

fn rounded(x: f32, y: f32, width: f32, height: f32, radius: f32) -> Option<Path> {
    // How far the control points of a curve have to be for a quarter of a circle.
    const CURVE: f32 = 0.552_284_8;
    let radius = radius.min(width / 2.0).min(height / 2.0).max(0.0);
    let (right, bottom, bend) = (x + width, y + height, radius * (1.0 - CURVE));
    let mut path = PathBuilder::new();
    path.move_to(x + radius, y);
    path.line_to(right - radius, y);
    path.cubic_to(right - bend, y, right, y + bend, right, y + radius);
    path.line_to(right, bottom - radius);
    path.cubic_to(
        right,
        bottom - bend,
        right - bend,
        bottom,
        right - radius,
        bottom,
    );
    path.line_to(x + radius, bottom);
    path.cubic_to(x + bend, bottom, x, bottom - bend, x, bottom - radius);
    path.line_to(x, y + radius);
    path.cubic_to(x, y + bend, x + bend, y, x + radius, y);
    path.close();
    path.finish()
}

/// Copies the drawing into a bitmap that is selected into `context`, so that Windows can write on it.
fn into_bitmap(context: HDC, pixmap: &Pixmap) -> Option<Picture> {
    let (width, height) = (pixmap.width() as i32, pixmap.height() as i32);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // The first row on top.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut memory = std::ptr::null_mut();
    // SAFETY: The structure is valid for the call and `memory` is for the result.
    let bitmap =
        unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut memory, None, 0) }.ok()?;
    let mut picture = Picture {
        context,
        bitmap,
        size: SIZE {
            cx: width,
            cy: height,
        },
        memory: memory.cast(),
    };
    // SAFETY: Both are valid, and the bitmap is in no other context.
    unsafe { SelectObject(context, bitmap.into()) };
    // Windows wants blue first. Both have the colours multiplied with the transparency already.
    let pixels = picture.pixels().as_chunks_mut::<4>().0;
    for (to, from) in pixels.iter_mut().zip(pixmap.pixels()) {
        *to = [from.blue(), from.green(), from.red(), from.alpha()];
    }
    Some(picture)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn low() -> Notice {
        Notice {
            title: "Słaba bateria pada".into(),
            text: "Zostało 25%".into(),
            battery: Some(Battery {
                percent: 25,
                charging: false,
            }),
            alert: true,
        }
    }

    /// The colour in the middle of the left edge, `inside` pixels from the edge of the card at 100 %.
    fn at_the_left(picture: &mut Picture, inside: i32) -> [u8; 4] {
        let (width, x) = (picture.size.cx, SHADOW as i32 + inside);
        let place = (picture.size.cy / 2 * width + x) as usize;
        picture.pixels().as_chunks::<4>().0[place]
    }

    #[test]
    fn a_card_with_a_shadow_and_text() {
        for colours in [&LIGHT, &DARK] {
            let mut picture = draw(&low(), colours, 1.0).unwrap();
            let [red, green, blue] = colours.card;
            assert_eq!(at_the_left(&mut picture, 8), [blue, green, red, 255]);
            let shadow = at_the_left(&mut picture, -4);
            assert!(shadow[3] > 0 && shadow[3] < 128 && shadow[..3] == [0, 0, 0]);
            assert_eq!(picture.pixels()[..4], [0; 4], "nothing in the corner");
            // The text is there, and has made no holes.
            let (text, card) = (colours.text, picture.pixels().as_chunks::<4>().0);
            assert!(card
                .iter()
                .any(|p| p[..3] == [text[2], text[1], text[0]] && p[3] == 255));
        }
    }

    #[test]
    fn it_grows_with_the_text_and_the_scaling() {
        let width = |notice: &Notice, scale| draw(notice, &DARK, scale).unwrap().size.cx;
        let short = Notice {
            title: "x".into(),
            text: String::new(),
            battery: None,
            alert: false,
        };
        assert_eq!(width(&short, 1.0), (SMALLEST_WIDTH + 2.0 * SHADOW) as i32);
        let long = Notice {
            title: "A rather long title that says a lot about the pad".into(),
            ..low()
        };
        assert!(width(&long, 1.0) > width(&low(), 1.0));
        assert!(width(&low(), 2.0) > width(&low(), 1.0) * 3 / 2);
    }

    /// Writes the notices as they look into the folder PADTRAY_PICTURES, as raw pixels: `cargo test pictures -- --ignored`.
    #[test]
    #[ignore = "for looking at the notices"]
    fn pictures() {
        let folder = std::path::PathBuf::from(std::env::var_os("PADTRAY_PICTURES").unwrap());
        let kinds = [
            ("low", padtray_host::protocol::NoticeKind::Low, Some(25)),
            (
                "critical",
                padtray_host::protocol::NoticeKind::Critical,
                Some(5),
            ),
            (
                "charging",
                padtray_host::protocol::NoticeKind::Charging,
                Some(45),
            ),
            (
                "charged",
                padtray_host::protocol::NoticeKind::Charged,
                Some(100),
            ),
        ];
        for (name, kind, percent) in kinds {
            for (theme, colours) in [("dark", &DARK), ("light", &LIGHT)] {
                let notice = crate::tray::notice_for(kind, percent);
                let mut picture = draw(&notice, colours, 2.0).unwrap();
                let SIZE { cx, cy } = picture.size;
                let file = folder.join(format!("{name}-{theme}-{cx}x{cy}.raw"));
                std::fs::write(file, picture.pixels()).unwrap();
            }
        }
    }
}
