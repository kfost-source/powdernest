//! Prints the detected hardware as JSON, then a 2 s energy reading taken
//! while the main thread sleeps.
//!
//! `cargo run -p pn-sys --example sysinfo`

use std::time::{Duration, Instant};

fn main() {
    let t = Instant::now();
    let info = pn_sys::detect();
    let detect_took = t.elapsed();
    match serde_json::to_string_pretty(&info) {
        Ok(json) => println!("{json}"),
        Err(e) => eprintln!("cannot serialize SystemInfo: {e}"),
    }
    println!(
        "default_threads = {}, default_memory_budget_bytes = {}",
        pn_sys::default_threads(&info),
        pn_sys::default_memory_budget_bytes(&info)
    );
    match serde_json::to_string(&pn_sys::process_stats()) {
        Ok(json) => println!("process_stats = {json}"),
        Err(e) => eprintln!("cannot serialize ProcessStats: {e}"),
    }

    let t = Instant::now();
    let meter = pn_sys::EnergyMeter::start();
    let first_start_took = t.elapsed();
    std::thread::sleep(Duration::from_secs(2));
    let reading = meter.stop();
    println!("detect() took {detect_took:.1?}, the first EnergyMeter::start() took {first_start_took:.1?}");
    match serde_json::to_string_pretty(&reading) {
        Ok(json) => println!("{json}"),
        Err(e) => eprintln!("cannot serialize EnergyReading: {e}"),
    }
    if let Some(j) = reading.cpu_package_j {
        println!("cpu package: {:.2} W average", j / reading.duration_s);
    }
    if let Some(j) = reading.gpu_j {
        println!("gpu: {:.2} W average", j / reading.duration_s);
    }
}
