//! `pnest bench`: the benchmark harness.
//!
//! Every run is a fresh child process (`pnest nest … --json`), so peak
//! memory, CPU time and energy belong to that run alone. Each scenario is
//! run several times; the report gives the median and the spread. A
//! difference smaller than the spread is not an improvement.

use crate::args::Args;
use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

#[derive(Clone)]
pub struct Scenario {
    pub name: &'static str,
    pub sets: &'static [&'static str],
    pub build_mm: f64,
    pub voxel_um: u32,
    pub preset: &'static str,
    pub count: usize,
    /// Target fill fraction; replaces `count` when set.
    pub fill: Option<f64>,
    pub seed: u64,
    pub time_s: f64,
    /// Targets from the brief (seconds, GB), where one exists.
    pub target: Option<(f64, f64)>,
}

/// The benchmark scenarios. The tuning set is what the improvement cycle
/// looks at; the held-out set uses different seeds and one preset
/// (adversarial) that tuning never sees.
pub fn scenarios() -> Vec<Scenario> {
    let s = |name, sets, build_mm, voxel_um, preset, count, fill, seed, time_s, target| Scenario { name, sets, build_mm, voxel_um, preset, count, fill, seed, time_s, target };
    let none: Option<f64> = None;
    vec![
        // the three scenarios of the brief
        s("small", &["scenarios", "small"], 100.0, 100, "mixed", 30, none, 1, 60.0, Some((60.0, 2.0))),
        s("reference", &["scenarios", "reference"], 300.0, 50, "mixed", 200, none, 1, 600.0, Some((600.0, 6.0))),
        s("stress", &["scenarios", "stress"], 300.0, 10, "mixed", 500, none, 1, 1800.0, Some((1800.0, 8.0))),
        // every generator preset, dense enough to need several layers
        s("preset-many_small", &["presets"], 60.0, 100, "many_small", 500, none, 11, 300.0, None),
        s("preset-mixed", &["presets"], 150.0, 100, "mixed", 0, Some(0.10), 12, 300.0, None),
        s("preset-large_with_filler", &["presets"], 150.0, 100, "large_with_filler", 250, none, 13, 300.0, None),
        s("preset-adversarial", &["presets"], 150.0, 100, "adversarial", 0, Some(0.03), 14, 300.0, None),
        // tuning set
        s("tune-mixed", &["tuning"], 80.0, 100, "mixed", 0, Some(0.15), 21, 120.0, None),
        s("tune-many_small", &["tuning"], 40.0, 100, "many_small", 300, none, 22, 120.0, None),
        s("tune-large_with_filler", &["tuning"], 100.0, 100, "large_with_filler", 150, none, 23, 120.0, None),
        // held-out set: other seeds, plus a preset tuning never sees
        s("held-mixed", &["heldout"], 80.0, 100, "mixed", 0, Some(0.15), 121, 120.0, None),
        s("held-many_small", &["heldout"], 40.0, 100, "many_small", 300, none, 124, 120.0, None),
        s("held-large_with_filler", &["heldout"], 100.0, 100, "large_with_filler", 150, none, 122, 120.0, None),
        s("held-adversarial", &["heldout"], 100.0, 100, "adversarial", 0, Some(0.04), 123, 120.0, None),
        // thousands of small parts: one tuning seed, one held-out seed, and a
        // larger job that is only ever scored, never tuned on
        s("tune-thousands", &["thousands-tuning"], 100.0, 100, "many_small", 3000, none, 24, 300.0, None),
        s("held-thousands", &["thousands"], 100.0, 100, "many_small", 3000, none, 125, 300.0, None),
        s("held-ten-thousand", &["thousands"], 150.0, 100, "many_small", 10000, none, 126, 600.0, None),
    ]
}

#[derive(Clone, Debug)]
struct Run {
    scenario: String,
    packer: String,
    ok: bool,
    verified: bool,
    placed: f64,
    requested: f64,
    height_mm: f64,
    density: f64,
    seconds: f64,
    cpu_s: f64,
    peak_gb: f64,
    energy_j: Option<f64>,
    energy_source: String,
    stop: String,
    rounds: f64,
    gap_linear: Option<f64>,
    raw: Value,
}

fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

fn spread(v: &[f64]) -> (f64, f64) {
    (v.iter().cloned().fold(f64::INFINITY, f64::min), v.iter().cloned().fold(f64::NEG_INFINITY, f64::max))
}

fn fmt_ms(v: &[f64], digits: usize) -> String {
    if v.is_empty() {
        return "n/a".into();
    }
    let (lo, hi) = spread(v);
    format!("{:.*} [{:.*}–{:.*}]", digits, median(v.to_vec()), digits, lo, digits, hi)
}

pub fn cmd_bench(args: &mut Args) -> Result<i32, String> {
    let set = args.value("--set")?.unwrap_or_else(|| "small".into());
    let repeat = args.parse::<usize>("--repeat")?.unwrap_or(3).max(1);
    let out_dir = PathBuf::from(args.value("--out")?.unwrap_or_else(|| "bench-out".into()));
    let label = args.value("--label")?.unwrap_or_else(|| "run".into());
    let packers: Vec<&str> = match args.value("--packer")?.as_deref() {
        None | Some("both") => vec!["true", "bbox"],
        Some("true") => vec!["true"],
        Some("bbox") => vec!["bbox"],
        Some(o) => return Err(format!("unknown packer '{o}'")),
    };
    let time_scale = args.parse::<f64>("--time-scale")?.unwrap_or(1.0);
    // extra options handed to every nest run, e.g. --threads 4 or --cells N
    let mut extra: Vec<String> = Vec::new();
    for name in ["--threads", "--cells", "--memory", "--max-rounds", "--gap-linear", "--gap-diagonal", "--rotation"] {
        if let Some(v) = args.value(name)? {
            extra.push(name.to_string());
            extra.push(v);
        }
    }
    while let Some(v) = args.value("--tune")? {
        extra.push("--tune".to_string());
        extra.push(v);
    }
    for flag in ["--no-search", "--no-refine", "--no-concavities"] {
        if args.flag(flag) {
            extra.push(flag.to_string());
        }
    }
    args.finish()?;
    let wanted: Vec<&str> = set.split(',').collect();
    let list: Vec<Scenario> = scenarios().into_iter().filter(|s| wanted.contains(&"all") || wanted.contains(&s.name) || s.sets.iter().any(|t| wanted.contains(t))).collect();
    if list.is_empty() {
        return Err(format!("no scenario matches '{set}'. Sets: small, reference, stress, scenarios, presets, tuning, heldout, thousands-tuning, thousands, all"));
    }
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("cannot create {}: {e}", out_dir.display()))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let sys = pn_engine::pipeline::system();
    eprintln!("Measuring idle power for 5 s (keep the machine idle) …");
    let (idle_cpu, idle_gpu) = pn_sys::idle_power(5.0);
    let idle_w = idle_cpu.map(|c| c + idle_gpu.unwrap_or(0.0));
    let jsonl_path = out_dir.join(format!("bench-{label}.jsonl"));
    let mut jsonl = std::fs::File::create(&jsonl_path).map_err(|e| e.to_string())?;
    let mut runs: Vec<Run> = Vec::new();
    for sc in &list {
        for pk in &packers {
            // The baseline is deterministic and fast: one repeat is enough for
            // quality, but it is repeated for the timing spread all the same.
            for rep in 0..repeat {
                eprintln!("[{}] {} / {} run {}/{}", label, sc.name, pk, rep + 1, repeat);
                let mut cmd = Command::new(&exe);
                cmd.arg("nest")
                    .args(["--random", sc.preset])
                    .args(match sc.fill {
                        Some(f) => ["--fill".to_string(), f.to_string()],
                        None => ["--count".to_string(), sc.count.to_string()],
                    })
                    .args(["--build", &sc.build_mm.to_string()])
                    .args(["--voxel", &sc.voxel_um.to_string()])
                    .args(["--seed", &sc.seed.to_string()])
                    .args(["--time", &(sc.time_s * time_scale).to_string()])
                    .args(["--packer", pk])
                    .arg("--json")
                    .args(&extra);
                let output = cmd.output().map_err(|e| format!("cannot start {}: {e}", exe.display()))?;
                let text = String::from_utf8_lossy(&output.stdout);
                let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                let m = &v["metrics"];
                let ok = !m.is_null();
                let run = Run {
                    scenario: sc.name.to_string(),
                    packer: pk.to_string(),
                    ok,
                    verified: v["verify"]["pass"].as_bool().unwrap_or(false) && v["warnings"].as_array().map(|a| a.is_empty()).unwrap_or(false),
                    placed: m["parts_placed"].as_f64().unwrap_or(0.0),
                    requested: m["parts_requested"].as_f64().unwrap_or(0.0),
                    height_mm: m["build_height_mm"].as_f64().unwrap_or(f64::NAN),
                    density: m["packing_density"].as_f64().unwrap_or(f64::NAN),
                    seconds: m["seconds"]["total"].as_f64().unwrap_or(f64::NAN),
                    cpu_s: m["cpu_time_s"].as_f64().unwrap_or(f64::NAN),
                    peak_gb: m["peak_memory_bytes"].as_f64().unwrap_or(f64::NAN) / (1u64 << 30) as f64,
                    energy_j: m["energy"]["total_j"].as_f64(),
                    energy_source: m["energy"]["source"].as_str().unwrap_or("none").to_string(),
                    stop: m["stop_reason"].as_str().unwrap_or("").to_string(),
                    rounds: m["search_rounds"].as_f64().unwrap_or(0.0),
                    gap_linear: m["min_gap_linear"].as_f64(),
                    raw: v.clone(),
                };
                if !ok {
                    eprintln!("  run failed: {}", String::from_utf8_lossy(&output.stderr).lines().last().unwrap_or("no output"));
                } else {
                    eprintln!(
                        "  {}/{} placed, height {:.2} mm, density {:.1}%, {:.1} s, {:.2} GB, {} J, verifier {}",
                        run.placed,
                        run.requested,
                        run.height_mm,
                        run.density * 100.0,
                        run.seconds,
                        run.peak_gb,
                        run.energy_j.map(|e| format!("{e:.0}")).unwrap_or_else(|| "n/a".into()),
                        if run.verified { "pass" } else { "FAIL" }
                    );
                }
                let line = serde_json::json!({ "label": label, "scenario": sc.name, "packer": pk, "repeat": rep, "ok": ok, "result": run.raw });
                writeln!(jsonl, "{line}").map_err(|e| e.to_string())?;
                runs.push(run);
            }
        }
    }
    // ---- report -----------------------------------------------------------
    let mut md = String::new();
    md.push_str(&format!("# Benchmark `{label}`\n\n"));
    md.push_str(&format!("PowderNest {} on {} ({} performance + {} efficiency cores), {:.1} GB RAM. {} run(s) per cell; values are median [min–max].\n\n", pn_model::VERSION, sys.cpu.name, sys.cpu.performance.len(), sys.cpu.efficiency.len(), sys.total_ram_bytes as f64 / (1u64 << 30) as f64, repeat));
    let source = runs.iter().find(|r| r.ok).map(|r| r.energy_source.clone()).unwrap_or_default();
    md.push_str(&match (source.as_str(), idle_w) {
        ("measured", Some(w)) => format!("Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was {w:.1} W; \"net\" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.\n\n"),
        ("measured", None) => "Energy is **measured** from the CPU package energy counter (plus GPU power when available).\n\n".to_string(),
        _ => "No energy counter could be read on this machine: the energy column is empty and **CPU time is the proxy**.\n\n".to_string(),
    });
    if !extra.is_empty() {
        md.push_str(&format!("Extra options for every run: `{}`\n\n", extra.join(" ")));
    }
    md.push_str("| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |\n|---|---|---|---|---|---|---|---|---|---|---|---|\n");
    for sc in &list {
        for pk in &packers {
            let rs: Vec<&Run> = runs.iter().filter(|r| r.scenario == sc.name && r.packer == *pk && r.ok).collect();
            let all: Vec<&Run> = runs.iter().filter(|r| r.scenario == sc.name && r.packer == *pk).collect();
            if rs.is_empty() {
                md.push_str(&format!("| {} | {} | failed | | | | | | | | | 0/{} |\n", sc.name, pk, all.len()));
                continue;
            }
            let col = |f: &dyn Fn(&Run) -> f64| -> Vec<f64> { rs.iter().map(|r| f(r)).collect() };
            let energy: Vec<f64> = rs.iter().filter_map(|r| r.energy_j).collect();
            let net: Vec<f64> = match idle_w {
                Some(w) => rs.iter().filter_map(|r| r.energy_j.map(|e| e - w * r.seconds)).collect(),
                None => Vec::new(),
            };
            md.push_str(&format!(
                "| {} | {} | {}/{} | {} | {} | {} | {} | {} | {} | {} | {} | {}/{} |\n",
                sc.name,
                if *pk == "true" { "true-shape" } else { "bounding box" },
                median(col(&|r| r.placed)),
                rs[0].requested,
                fmt_ms(&col(&|r| r.height_mm), 2),
                fmt_ms(&col(&|r| r.density * 100.0), 2),
                fmt_ms(&col(&|r| r.seconds), 1),
                fmt_ms(&col(&|r| r.cpu_s), 1),
                fmt_ms(&col(&|r| r.peak_gb), 2),
                fmt_ms(&energy, 0),
                fmt_ms(&net, 0),
                rs[0].stop,
                rs.iter().filter(|r| r.verified).count(),
                all.len()
            ));
        }
    }
    let with_targets: Vec<&Scenario> = list.iter().filter(|s| s.target.is_some()).collect();
    if !with_targets.is_empty() {
        md.push_str("\n## Against the targets in the brief (true-shape packer)\n\n| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |\n|---|---|---|---|---|---|\n");
        for sc in with_targets {
            let rs: Vec<&Run> = runs.iter().filter(|r| r.scenario == sc.name && r.packer == "true" && r.ok).collect();
            let (ts, gb) = sc.target.unwrap();
            if rs.is_empty() {
                md.push_str(&format!("| {} | failed | {} s | | {} GB | no |\n", sc.name, ts, gb));
                continue;
            }
            let t = median(rs.iter().map(|r| r.seconds).collect());
            let g = median(rs.iter().map(|r| r.peak_gb).collect());
            let all_placed = rs.iter().all(|r| r.placed == r.requested && r.verified);
            md.push_str(&format!(
                "| {} | {:.1} s | {} s | {:.2} GB | {} GB | {} |\n",
                sc.name,
                t,
                ts,
                g,
                gb,
                if t <= ts && g <= gb && all_placed { "yes" } else if t <= ts && g <= gb { "time and memory yes, but not every part placed" } else { "no" }
            ));
        }
    }
    let _ = runs.iter().map(|r| (r.rounds, r.gap_linear)).count();
    let md_path = out_dir.join(format!("bench-{label}.md"));
    std::fs::write(&md_path, &md).map_err(|e| e.to_string())?;
    println!("{md}");
    eprintln!("wrote {} and {}", md_path.display(), jsonl_path.display());
    Ok(if runs.iter().all(|r| r.ok && r.verified) { 0 } else { 1 })
}
