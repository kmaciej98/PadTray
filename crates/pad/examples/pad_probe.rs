// SPDX-License-Identifier: Apache-2.0
//! Watches the DualSense pads for a while and prints what PadTray sees: connection, battery, report rate, controls.
//!
//!   cargo run --release -p padtray-pad --example pad_probe -- [options]
//!
//!   --seconds N   how long to watch (default 15)
//!   --exclusive   open the pads without sharing (fails while another program, such as the old PadTray, has them)
//!   --rumble      rumble each pad for a second after 3 seconds, then, with --both-rumbles, once more with the other
//!                 rumble emulation after 6 seconds (tell which one felt right)
//!   --rumble-mode auto|classic|improved   the emulation for the first rumble (default auto)
//!   --lights N    show player N on the pad's lights
//!   --off         switch Bluetooth pads off at the end
//!   --inputs      print every change of the controls

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use padtray_pad::{watch, PadEvent, PadInfo, RumbleMode, Transport};

fn flag(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

fn number(name: &str) -> Option<u64> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
}

fn rumble_mode() -> RumbleMode {
    let args: Vec<String> = std::env::args().collect();
    match args
        .iter()
        .position(|a| a == "--rumble-mode")
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
    {
        Some("classic") => RumbleMode::Classic,
        Some("improved") => RumbleMode::Improved,
        _ => RumbleMode::Auto,
    }
}

fn main() {
    let start = Instant::now();
    let seconds = number("--seconds").unwrap_or(15);
    let exclusive = flag("--exclusive");
    let inputs = flag("--inputs");
    let pads: Arc<Mutex<Vec<PadInfo>>> = Arc::new(Mutex::new(Vec::new()));
    let watcher = {
        let pads = pads.clone();
        watch(
            move |event| {
                let t = start.elapsed().as_secs_f64();
                match event {
                    PadEvent::Added(info) => {
                        println!("[{t:7.3}] added {info:?}");
                        let mut pads = pads.lock().unwrap();
                        pads.retain(|p| p.id != info.id);
                        pads.push(info);
                    }
                    PadEvent::Removed(id) => {
                        println!("[{t:7.3}] removed {id:?}");
                        pads.lock().unwrap().retain(|p| p.id != id);
                    }
                    PadEvent::State(id, s) => println!(
                        "[{t:7.3}] {id:?}: online {}, battery {:?}, {:?}, idle {:.0} s",
                        s.online,
                        s.battery,
                        s.charge,
                        s.last_activity.elapsed().as_secs_f64()
                    ),
                    PadEvent::Input(id, input) if inputs => println!("[{t:7.3}] {id:?}: {input:?}"),
                    PadEvent::Input(..) => {}
                }
            },
            move |_| exclusive,
        )
        .expect("watch")
    };

    let mut rumbled = false;
    let mut counts = std::collections::HashMap::new();
    for second in 1..=seconds {
        thread::sleep(Duration::from_secs(1));
        let list = pads.lock().unwrap().clone();
        for info in &list {
            let reports = watcher.reports(info.id).unwrap_or(0);
            let before = counts.insert(info.id, reports).unwrap_or(reports);
            println!(
                "{:?} {} {:?}: {} reports/s",
                info.id,
                info.model.name(),
                info.transport,
                reports - before
            );
            if second == 1 {
                if let Some(n) = number("--lights") {
                    let _ = watcher.player_leds(info.id, n as u8);
                }
            }
            if second == 2 {
                println!(
                    "{:?}: firmware update version {:?}",
                    info.id,
                    watcher
                        .firmware(info.id)
                        .ok()
                        .flatten()
                        .map(|v| format!("{v:#06x}"))
                );
            }
            if second == 3 && flag("--rumble") {
                let mode = rumble_mode();
                let _ = watcher.set_rumble_mode(info.id, mode);
                println!("{:?}: rumble, mode {mode:?}", info.id);
                let _ = watcher.rumble(info.id, 200, 100);
                rumbled = true;
            }
            if (second == 4 || second == 7) && rumbled {
                let _ = watcher.rumble(info.id, 0, 0);
            }
            if second == 6 && rumbled && flag("--both-rumbles") {
                let other = match rumble_mode() {
                    RumbleMode::Classic => RumbleMode::Improved,
                    _ => RumbleMode::Classic,
                };
                let _ = watcher.set_rumble_mode(info.id, other);
                println!("{:?}: rumble, mode {other:?}", info.id);
                let _ = watcher.rumble(info.id, 200, 100);
            }
        }
    }
    if flag("--off") {
        for info in pads
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.transport == Transport::Bluetooth)
        {
            println!(
                "switching off {:?}: {:?}",
                info.id,
                watcher.turn_off(info.id)
            );
        }
    }
    for (info, state) in watcher.pads() {
        println!("{info:?}\n  {state:?}");
    }
}
