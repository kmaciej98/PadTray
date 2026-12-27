// SPDX-License-Identifier: Apache-2.0
//! Tries the virtual Xbox 360 controller out with the real driver: plugs one in, checks that XInput sees it, that every
//! control arrives, and that rumble comes back, and measures how long a new state takes to reach a game.
//!
//!   cargo run --release -p padtray-xbox --example xbox_test -- [options]
//!
//!   --pad         afterwards, feed it with the first DualSense and measure from the pad's report to XInput
//!   --exclusive   with --pad: hide the pad from other programs, as the Xbox mode does
//!   --hold N      stay plugged in for N seconds, for joy.cpl or a game (default 0, with --pad 20)
//!
//! Needs the driver ViGEmBus, which the setup of PadTray installs, and no administrator rights.

use std::{
    process::ExitCode,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use padtray_xbox::{button, driver_status, map, Output, VirtualPad, XboxInput};
use windows::Win32::UI::Input::XboxController::{
    XInputGetState, XInputSetState, XINPUT_STATE, XINPUT_VIBRATION,
};

fn flag(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

fn number(name: &str) -> Option<u64> {
    let mut args = std::env::args().skip_while(|a| a != name);
    args.nth(1)?.parse().ok()
}

fn xinput(place: u32) -> Option<XINPUT_STATE> {
    let mut state = XINPUT_STATE::default();
    // SAFETY: The pointer is for the result. 0 means that a controller has this place.
    (unsafe { XInputGetState(place, &mut state) } == 0).then_some(state)
}

/// What XInput shows, in our terms. It keeps the guide button to itself.
fn seen(place: u32) -> Option<XboxInput> {
    let pad = xinput(place)?.Gamepad;
    Some(XboxInput {
        buttons: pad.wButtons.0,
        left_trigger: pad.bLeftTrigger,
        right_trigger: pad.bRightTrigger,
        thumb_lx: pad.sThumbLX,
        thumb_ly: pad.sThumbLY,
        thumb_rx: pad.sThumbRX,
        thumb_ry: pad.sThumbRY,
    })
}

/// Looks as often as it can, more often than any game.
fn wait_for(place: u32, wanted: &XboxInput, limit: Duration) -> Option<Duration> {
    let start = Instant::now();
    while start.elapsed() < limit {
        if seen(place).as_ref() == Some(wanted) {
            return Some(start.elapsed());
        }
        std::hint::spin_loop();
    }
    None
}

fn report(what: &str, mut times: Vec<Duration>) {
    if times.is_empty() {
        println!("  {what}: nothing measured");
        return;
    }
    times.sort_unstable();
    let at = |part: f64| times[((times.len() - 1) as f64 * part) as usize].as_secs_f64() * 1000.0;
    println!(
        "  {what}: median {:.2} ms, 95 % under {:.2} ms, longest {:.2} ms ({} times)",
        at(0.5),
        at(0.95),
        at(1.0),
        times.len()
    );
}

fn main() -> ExitCode {
    println!("driver: {:?}", driver_status());
    let before: Vec<bool> = (0..4).map(|place| xinput(place).is_some()).collect();
    println!("XInput places taken before: {before:?}");

    let outputs = Arc::new(Mutex::new(Vec::new()));
    let noted = outputs.clone();
    let start = Instant::now();
    let pad = match VirtualPad::attach(move |output| {
        noted.lock().unwrap().push((Instant::now(), output));
    }) {
        Ok(pad) => Arc::new(pad),
        Err(e) => {
            println!("FAILED to plug in: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!("plugged in after {:?}", start.elapsed());

    let deadline = Instant::now() + Duration::from_secs(10);
    let place = loop {
        if let Some(place) = pad.user_index().filter(|&place| xinput(place).is_some()) {
            break place;
        }
        if Instant::now() >= deadline {
            println!("FAILED: XInput shows no new controller");
            return ExitCode::FAILURE;
        }
        thread::sleep(Duration::from_millis(20));
    };
    println!("XInput place {place} after {:?}", start.elapsed());
    thread::sleep(Duration::from_millis(500));

    let mut good = true;
    let mut check = |what: &str, ok: bool| {
        good &= ok;
        println!("  {} {what}", if ok { "ok    " } else { "FAILED" });
    };
    println!("controls");
    for (name, buttons) in [
        ("A, B, X, Y", button::A | button::B | button::X | button::Y),
        ("d-pad up and left", button::DPAD_UP | button::DPAD_LEFT),
        ("bumpers", button::LEFT_SHOULDER | button::RIGHT_SHOULDER),
        (
            "start, back, sticks",
            button::START | button::BACK | button::LEFT_THUMB | button::RIGHT_THUMB,
        ),
        ("all released", 0),
    ] {
        let input = XboxInput {
            buttons,
            ..XboxInput::default()
        };
        pad.update(&input);
        check(
            name,
            wait_for(place, &input, Duration::from_secs(1)).is_some(),
        );
    }
    let ends = XboxInput {
        left_trigger: 255,
        right_trigger: 1,
        thumb_lx: i16::MIN,
        thumb_ly: i16::MAX,
        thumb_rx: 1234,
        thumb_ry: -1234,
        ..XboxInput::default()
    };
    pad.update(&ends);
    check(
        "sticks and triggers",
        wait_for(place, &ends, Duration::from_secs(1)).is_some(),
    );

    println!("rumble");
    let motors = XINPUT_VIBRATION {
        wLeftMotorSpeed: 0xC000,
        wRightMotorSpeed: 0x4000,
    };
    // SAFETY: The structure is valid for the call.
    unsafe { XInputSetState(place, &motors) };
    thread::sleep(Duration::from_millis(300));
    // SAFETY: As above.
    unsafe { XInputSetState(place, &XINPUT_VIBRATION::default()) };
    thread::sleep(Duration::from_millis(300));
    let got: Vec<Output> = outputs.lock().unwrap().iter().map(|(_, o)| *o).collect();
    println!("  received: {got:?}");
    let on = Output::Rumble {
        big: 0xC0,
        small: 0x40,
    };
    check("on", got.contains(&on));
    check(
        "off again",
        got.last() == Some(&Output::Rumble { big: 0, small: 0 }),
    );
    check(
        "player light",
        got.contains(&Output::Player(place as u8 + 1)),
    );

    println!("delay from update to XInput");
    let mut times = Vec::new();
    for round in 0..1000u32 {
        let input = XboxInput {
            thumb_lx: (round % 2 * 20000) as i16 + 1,
            ..XboxInput::default()
        };
        pad.update(&input);
        times.extend(wait_for(place, &input, Duration::from_millis(200)));
        // As often as a pad on Bluetooth, but never in step with anything.
        thread::sleep(Duration::from_micros(3000 + u64::from(round * 7919 % 2000)));
    }
    check("every state arrived", times.len() == 1000);
    report("made-up states", times);

    if flag("--pad") {
        feed(&pad, place, number("--hold").unwrap_or(20));
    } else if let Some(seconds) = number("--hold") {
        println!("staying plugged in for {seconds} s: try joy.cpl or a game");
        thread::sleep(Duration::from_secs(seconds));
    }
    check("still connected", pad.is_connected());
    drop(pad);
    thread::sleep(Duration::from_secs(1));
    check("gone after unplugging", xinput(place).is_none());
    println!("{}", if good { "ALL GOOD" } else { "SOMETHING FAILED" });
    if good {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Passes on what the first DualSense sends. The time runs from the moment its report was read.
fn feed(pad: &Arc<VirtualPad>, place: u32, seconds: u64) {
    use padtray_pad::{watch, PadEvent};
    println!("feeding from the DualSense for {seconds} s: move the sticks");
    let newest = Arc::new(Mutex::new(None));
    let (target, note) = (pad.clone(), newest.clone());
    let watcher = watch(
        move |event| match event {
            PadEvent::Added(info) => println!("  pad: {info:?}"),
            PadEvent::Input(_, input) => {
                let input = map(&input);
                target.update(&input);
                *note.lock().unwrap() = Some((Instant::now(), input));
            }
            _ => {}
        },
        |_| flag("--exclusive"),
    );
    let _watcher = match watcher {
        Ok(watcher) => watcher,
        Err(e) => return println!("  FAILED to watch the pads: {e}"),
    };
    let end = Instant::now() + Duration::from_secs(seconds);
    let (mut times, mut last) = (Vec::new(), None);
    while Instant::now() < end {
        let Some((read, input)) = *newest.lock().unwrap() else {
            continue;
        };
        if last != Some(input) {
            // XInput does not show the guide button.
            let shown = XboxInput {
                buttons: input.buttons & !button::GUIDE,
                ..input
            };
            // A newer state may have replaced it already: that one is not counted.
            if wait_for(place, &shown, Duration::from_millis(20)).is_some() {
                times.push(read.elapsed());
            }
            last = Some(input);
        }
    }
    report("from the pad's report", times);
}
