mod gesture;
mod i2c;

use std::collections::VecDeque;
use std::io::{self, Write as IoWrite};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use i2c::Bus;
use gesture::GestureEngine;

fn main() {
    let log_path = std::env::args().nth(1).unwrap_or_else(|| {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        format!("session_{ts}.jsonl")
    });

    eprintln!("TPS65 worker  GPIO{}(SDA) GPIO{}(SCL)  0x{:02x}",
              i2c::SDA, i2c::SCL, i2c::ADDR);

    let mut bus = Bus::new().expect("GPIO init failed");

    if !bus.rd_scl() {
        eprintln!("SCL stuck low — aborting");
        std::process::exit(1);
    }

    eprintln!("Initializing device…");
    if !bus.init_device(5, Duration::from_millis(500)) {
        eprintln!("Device init failed — check wiring");
        emit_error("Device init failed");
        std::process::exit(1);
    }
    eprintln!("Ready. Logging to {log_path}");

    let mut log_fh = std::fs::File::create(&log_path)
        .expect("cannot open log file");

    let mut engine     = GestureEngine::new();
    let mut failures   = 0u32;
    let mut last_reinit = Instant::now() - Duration::from_secs(10);
    let mut hz_times: VecDeque<Instant> = VecDeque::with_capacity(42);

    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    loop {
        let (data, retries) = bus.read_window(Duration::from_millis(20));

        let data = match data {
            Some(d) => d,
            None => {
                failures += 1;
                let sda = bus.rd_scl();
                let scl = bus.rd_scl();
                let line = format!(
                    r#"{{"type":"conn","failures":{},"sda":{},"scl":{}}}"#,
                    failures, sda, scl
                );
                let _ = writeln!(out, "{line}");
                let _ = out.flush();
                if failures % 30 == 0 { bus.bus_recovery(); }
                continue;
            }
        };

        failures = 0;
        hz_times.push_back(Instant::now());
        if hz_times.len() > 40 { hz_times.pop_front(); }
        let hz: f32 = if hz_times.len() >= 2 {
            let span = hz_times.back().unwrap()
                .duration_since(*hz_times.front().unwrap());
            (hz_times.len() - 1) as f32 / span.as_secs_f32()
        } else {
            0.0
        };

        let frame = Bus::parse(&data);

        if frame.show_rst && last_reinit.elapsed() > Duration::from_secs(5) {
            emit_error("SHOW_RESET — reinit");
            bus.init_device(5, Duration::from_millis(500));
            last_reinit = Instant::now();
        }

        let t = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();

        // raw frame to JSONL for session replay / regression tests
        let raw = format!(
            r#"{{"fingers":{},"abs_x":{},"abs_y":{},"strength":{},"tap":{},"t":{:.6}}}"#,
            frame.fingers, frame.abs_x, frame.abs_y, frame.strength,
            frame.tap, t
        );
        let _ = writeln!(log_fh, "{raw}");
        let _ = log_fh.flush();

        // gesture engine
        let gestures = engine.feed(
            frame.fingers, frame.abs_x, frame.abs_y,
            frame.strength, frame.tap, t,
        );
        let gesture_strs: Vec<String> = gestures.iter()
            .map(|g| format!("\"{}\"", g.to_event_str()))
            .collect();
        let gestures_json = format!("[{}]", gesture_strs.join(","));

        let line = format!(
            r#"{{"type":"touch","fingers":{},"abs_x":{},"abs_y":{},"strength":{},"tap":{},"hz":{:.1},"retries":{},"t":{:.6},"gestures":{},"state":"{}","btn_held":{}}}"#,
            frame.fingers, frame.abs_x, frame.abs_y, frame.strength,
            frame.tap, hz, retries, t,
            gestures_json,
            engine.state,
            engine.btn_held,
        );
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}

fn emit_error(msg: &str) {
    println!(r#"{{"type":"error","msg":"{msg}"}}"#);
}
