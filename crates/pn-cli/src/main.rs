//! `pnest`: the PowderNest command line.

mod args;
mod bench;

use args::Args;
use pn_engine::pipeline::{self, NestOptions, PackerKind, Progress};
use pn_model::{Job, Params, PrinterProfile, RotationMode};
use std::path::Path;
use std::sync::Arc;

const USAGE: &str = "\
pnest — PowderNest command line

USAGE
  pnest nest [FILES...] [options]     nest model files and/or a random job
  pnest verify MANIFEST               re-import the parts of an exported job and verify its layout
  pnest replay MANIFEST               nest again from a manifest and compare with its layout
  pnest generate [options]            write random parts to disk (--preset, --count, --seed, --build, --out, --format stl|3mf)
  pnest bench [--set S] [--repeat N] [--out DIR] [--label L]
                                      run benchmark scenarios (sets: small, reference, stress, scenarios, presets, tuning, heldout, thousands-tuning, thousands, all)
  pnest selftest [--json]             generate, nest, verify and export a small seeded job and compare with the expected result
  pnest info                          show the detected hardware and defaults
  pnest help

NEST OPTIONS
  --random PRESET     add a random job: many_small, mixed, large_with_filler, adversarial
  --count N           number of random part instances (default 30)
  --fill F            target fill fraction 0..1 for the random job (replaces --count)
  --size-min MM, --size-max MM   size range of random parts
  --units U           units of STL/OBJ files: um, mm, cm, m, in (default mm)
  --qty N             copies of each loaded file (default 1)
  --voxel UM          voxel size in micrometres (default from the printer profile)
  --build X,Y,Z       build volume in mm (default from the printer profile)
  --gap-linear N, --gap-diagonal N, --margin N     in voxels
  --rotation MODE     none, 90 or 45 (default 90)
  --no-concavities    do not place parts inside concavities of other parts
  --packer KIND       true (default) or bbox
  --time S            time budget in seconds (default 300)
  --memory GB         memory budget (default half of installed RAM)
  --threads N         worker threads (default: number of performance cores)
  --seed N            seed for all randomness (default 0)
  --cells N           packing grid target cell count
  --max-rounds N      cap on search rounds
  --no-search, --no-refine
  --tune NAME=VALUE   set a search tuning value (repeatable; see SearchTuning in pn-model)
  --profile FILE      printer profile JSON
  --out DIR           export the verified job (manifest + 3MF) to DIR
  --name NAME         base name of the exported files (default 'job')
  --approve           mark the exported manifest as approved by the operator
  --json              print the metrics and verifier report as JSON
  --quiet             no progress output
";

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let code = match run(argv) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            2
        }
    };
    std::process::exit(code);
}

fn run(argv: Vec<String>) -> Result<i32, String> {
    let Some(cmd) = argv.first().cloned() else {
        print!("{USAGE}");
        return Ok(0);
    };
    let mut args = Args::new(argv[1..].to_vec());
    match cmd.as_str() {
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            Ok(0)
        }
        "version" | "--version" => {
            println!("pnest {}", pn_model::VERSION);
            Ok(0)
        }
        "info" => cmd_info(),
        "nest" => cmd_nest(&mut args),
        "verify" => cmd_verify(&mut args),
        "replay" => cmd_replay(&mut args),
        "generate" => cmd_generate(&mut args),
        "selftest" => cmd_selftest(&mut args),
        "bench" => bench::cmd_bench(&mut args),
        other => Err(format!("unknown command '{other}'. Run 'pnest help'.")),
    }
}

fn cmd_info() -> Result<i32, String> {
    let sys = pipeline::system();
    let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
    println!("PowderNest {}", pn_model::VERSION);
    println!("OS        {}", sys.os);
    println!("CPU       {} ({} cores: {} performance, {} efficiency)", sys.cpu.name, sys.cpu.physical, sys.cpu.performance.len(), sys.cpu.efficiency.len());
    println!("Memory    {:.1} GB installed, {:.1} GB free", gb(sys.total_ram_bytes), gb(pn_sys::available_ram_bytes()));
    for g in &sys.gpus {
        println!("GPU       {} ({:.1} GB, via {})", g.name, gb(g.vram_bytes), g.source);
    }
    println!("Defaults  {} threads, {:.1} GB memory budget", pn_sys::default_threads(sys), gb(pn_sys::default_memory_budget_bytes(sys)));
    Ok(0)
}

pub fn load_profile(args: &mut Args) -> Result<PrinterProfile, String> {
    match args.value("--profile")? {
        Some(p) => {
            let text = std::fs::read_to_string(&p).map_err(|e| format!("cannot read printer profile {p}: {e}"))?;
            PrinterProfile::from_json(&text)
        }
        None => Ok(PrinterProfile::builtin()),
    }
}

pub fn params_from_args(args: &mut Args, profile: &PrinterProfile) -> Result<Params, String> {
    let mut p = Params::from_profile(profile);
    if let Some(v) = args.parse::<u32>("--voxel")? {
        p.voxel_size_um = v;
    }
    if let Some(b) = args.value("--build")? {
        let v: Vec<f64> = b.split(',').map(|s| s.trim().parse::<f64>()).collect::<Result<_, _>>().map_err(|_| "--build expects X,Y,Z in mm".to_string())?;
        p.build_volume_mm = match v.len() {
            1 => [v[0]; 3],
            3 => [v[0], v[1], v[2]],
            _ => return Err("--build expects X,Y,Z in mm (or one number for a cube)".into()),
        };
    }
    if let Some(v) = args.parse::<u32>("--gap-linear")? {
        p.gap_linear_voxels = v;
    }
    if let Some(v) = args.parse::<u32>("--gap-diagonal")? {
        p.gap_diagonal_voxels = v;
    }
    if let Some(v) = args.parse::<u32>("--margin")? {
        p.wall_margin_voxels = v;
    }
    if let Some(v) = args.value("--rotation")? {
        p.rotation_mode = match v.as_str() {
            "none" | "0" => RotationMode::None,
            "90" | "90deg" => RotationMode::Ortho24,
            "45" | "45deg" => RotationMode::Fine45,
            _ => return Err("--rotation expects none, 90 or 45".into()),
        };
    }
    if args.flag("--no-concavities") {
        p.nest_in_concavities = false;
    }
    if let Some(v) = args.parse::<f64>("--time")? {
        p.time_budget_s = v;
    }
    if let Some(v) = args.parse::<f64>("--memory")? {
        p.memory_budget_gb = Some(v);
    }
    if let Some(v) = args.parse::<u32>("--threads")? {
        p.threads = Some(v);
    }
    if let Some(v) = args.parse::<u64>("--seed")? {
        p.seed = v;
    }
    if let Some(v) = args.parse::<u64>("--cells")? {
        p.tuning.packing_cells_target = v;
    }
    if let Some(v) = args.parse::<u32>("--max-rounds")? {
        p.tuning.max_rounds = Some(v);
    }
    if args.flag("--no-search") {
        p.tuning.search = false;
    }
    if args.flag("--no-refine") {
        p.tuning.refine = false;
    }
    while let Some(kv) = args.value("--tune")? {
        let (name, value) = kv.split_once('=').ok_or_else(|| format!("--tune expects name=value, got '{kv}'"))?;
        p.tuning.set(name, value)?;
    }
    Ok(p)
}

pub fn job_from_args(args: &mut Args, params: &Params) -> Result<(Job, Vec<String>), String> {
    let mut job = Job::default();
    let mut notes = Vec::new();
    let unit = match args.value("--units")? {
        Some(u) => pn_io::Unit::parse(&u).ok_or_else(|| format!("unknown unit '{u}': use um, mm, cm, m or in"))?,
        None => pn_io::Unit::Mm,
    };
    let qty = args.parse::<u32>("--qty")?.unwrap_or(1).max(1);
    let random = args.value("--random")?;
    let count = args.parse::<usize>("--count")?;
    let fill = args.parse::<f64>("--fill")?;
    let smin = args.parse::<f64>("--size-min")?;
    let smax = args.parse::<f64>("--size-max")?;
    if let Some(name) = random {
        let preset = pn_gen::Preset::parse(&name).ok_or_else(|| format!("unknown preset '{name}': use many_small, mixed, large_with_filler or adversarial"))?;
        let mut spec = pn_gen::GenSpec::new(params.seed, preset, count.unwrap_or(30), params.build_volume_mm);
        spec.target_fill = fill;
        if smin.is_some() || smax.is_some() {
            let lo = smin.unwrap_or(1.0);
            spec.size = Some(pn_gen::SizeRange::AbsoluteMm { min: lo, max: smax.unwrap_or(lo * 4.0) });
        }
        let (j, n) = pn_engine::gen::generate_job(&spec);
        job.parts.extend(j.parts);
        notes.extend(n);
    }
    let opts = pn_io::ImportOptions { unit, ..Default::default() };
    for f in args.positionals() {
        match pn_io::import_file(Path::new(&f), &opts) {
            Ok(mut part) => {
                part.quantity = qty;
                if let Some(s) = part.report.summary() {
                    notes.push(format!("{}: repaired ({s})", part.name));
                }
                job.parts.push(part);
            }
            Err(e) => return Err(format!("{e}")),
        }
    }
    Ok((job, notes))
}

fn cmd_nest(args: &mut Args) -> Result<i32, String> {
    let profile = load_profile(args)?;
    let params = params_from_args(args, &profile)?;
    let packer = match args.value("--packer")?.as_deref() {
        None | Some("true") | Some("true_shape") => PackerKind::TrueShape,
        Some("bbox") | Some("bounding_box") => PackerKind::BoundingBox,
        Some(o) => return Err(format!("unknown packer '{o}': use true or bbox")),
    };
    let json = args.flag("--json");
    let quiet = args.flag("--quiet") || json;
    let out_dir = args.value("--out")?;
    let name = args.value("--name")?.unwrap_or_else(|| "job".into());
    let approve = args.flag("--approve");
    let (job, notes) = job_from_args(args, &params)?;
    args.finish()?;
    for n in &notes {
        eprintln!("note: {n}");
    }
    let mut opts = NestOptions { packer, ..Default::default() };
    if !quiet {
        let last = std::sync::Mutex::new(std::time::Instant::now() - std::time::Duration::from_secs(10));
        opts.progress = Some(Arc::new(move |p: &Progress| {
            let mut l = last.lock().unwrap();
            if l.elapsed().as_secs_f64() >= 1.0 || p.fraction >= 1.0 {
                *l = std::time::Instant::now();
                eprintln!("[{:6.1}s] {:<34} {}/{} placed, height {:.2} mm, density {:.1}%", p.elapsed_s, p.message, p.placed, p.requested, p.height_mm, p.density * 100.0);
            }
        }));
    }
    let out = pipeline::nest(&job, &params, &profile, &opts).map_err(|e| e.to_string())?;
    if json {
        let v = serde_json::json!({ "metrics": out.metrics, "verify": out.verify, "params": out.params, "packer": out.packer.as_str(), "warnings": out.warnings });
        println!("{}", serde_json::to_string_pretty(&v).unwrap());
    } else {
        print_summary(&out, &job);
    }
    if let Some(dir) = out_dir {
        let paths = pn_engine::export::export_job(Path::new(&dir), &name, &job, &out, &profile, approve)?;
        eprintln!("exported {} and {}", paths.manifest.display(), paths.build_3mf.display());
    }
    Ok(if out.verify.pass { 0 } else { 1 })
}

fn cmd_verify(args: &mut Args) -> Result<i32, String> {
    let files = args.positionals();
    args.finish()?;
    let [file] = files.as_slice() else { return Err("verify expects one manifest file".into()) };
    let path = Path::new(file);
    let m = pn_engine::export::load_manifest(path)?;
    let (job, layout) = pn_engine::export::job_from_manifest(&m, path)?;
    let rep = pipeline::verify_layout(&job, &m.parameters, &layout, true);
    println!("Manifest          {} (engine {}, created {})", file, m.engine_version, m.created_utc);
    println!("Parts placed      {} of {}", rep.placed, rep.requested);
    println!("Build height      {:.3} mm ({} voxels)", m.grid.vox_to_mm(rep.height_voxels), rep.height_voxels);
    println!("Verifier          {}", if rep.pass { "PASS" } else { "FAIL" });
    for v in rep.violations.iter().take(20) {
        println!("                  {}: {}", v.check, v.message);
    }
    println!("Time              {:.2} s", rep.seconds.total);
    Ok(if rep.pass { 0 } else { 1 })
}

fn cmd_replay(args: &mut Args) -> Result<i32, String> {
    let files = args.positionals();
    args.finish()?;
    let [file] = files.as_slice() else { return Err("replay expects one manifest file".into()) };
    let path = Path::new(file);
    let m = pn_engine::export::load_manifest(path)?;
    let (job, layout) = pn_engine::export::job_from_manifest(&m, path)?;
    let mut params = m.parameters.clone();
    if m.stop_reason == "time_budget" || m.stop_reason == "cancelled" {
        // The original run was cut off; replay to the round it reached.
        params.tuning.max_rounds = Some(m.search_rounds);
        params.time_budget_s = params.time_budget_s.max(3600.0);
        eprintln!("note: the original run stopped at {}; replaying {} round(s). A run cut off mid-round may not replay exactly.", m.stop_reason, m.search_rounds);
    }
    let opts = NestOptions { packer: m.packer, measure_energy: false, ..Default::default() };
    let out = pipeline::nest(&job, &params, &m.printer_profile, &opts).map_err(|e| e.to_string())?;
    let mut a = layout.placements.clone();
    let mut b = out.layout.placements.clone();
    a.sort_by_key(|p| (p.part, p.copy));
    b.sort_by_key(|p| (p.part, p.copy));
    if a == b {
        println!("Replay            reproduced exactly: {} placements identical", a.len());
        Ok(0)
    } else {
        let same = a.iter().filter(|p| b.contains(p)).count();
        println!("Replay            DIFFERENT: {} of {} placements identical ({} in the replay)", same, a.len(), b.len());
        Ok(1)
    }
}

fn cmd_generate(args: &mut Args) -> Result<i32, String> {
    let profile = load_profile(args)?;
    let params = params_from_args(args, &profile)?;
    let preset_name = args.value("--preset")?.unwrap_or_else(|| "mixed".into());
    let preset = pn_gen::Preset::parse(&preset_name).ok_or_else(|| format!("unknown preset '{preset_name}'"))?;
    let count = args.parse::<usize>("--count")?.unwrap_or(30);
    let out = args.value("--out")?.ok_or("generate needs --out DIR")?;
    let format = args.value("--format")?.unwrap_or_else(|| "3mf".into());
    let mut spec = pn_gen::GenSpec::new(params.seed, preset, count, params.build_volume_mm);
    spec.target_fill = args.parse::<f64>("--fill")?;
    args.finish()?;
    let (job, notes) = pn_engine::gen::generate_job(&spec);
    for n in &notes {
        eprintln!("note: {n}");
    }
    std::fs::create_dir_all(&out).map_err(|e| format!("cannot create {out}: {e}"))?;
    for p in &job.parts {
        let path = Path::new(&out).join(format!("{}.{}", p.name, if format == "stl" { "stl" } else { "3mf" }));
        let f = std::fs::File::create(&path).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        let mut w = std::io::BufWriter::new(f);
        if format == "stl" {
            pn_io::write_stl_binary(&p.mesh, &mut w).map_err(|e| e.to_string())?;
        } else {
            let ident = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]];
            pn_io::write_3mf(&[pn_io::TmfObject { name: &p.name, mesh: &p.mesh }], &[pn_io::TmfItem { object: 0, transform: ident }], w).map_err(|e| e.to_string())?;
        }
    }
    println!("wrote {} part file(s) to {} ({} instances with quantities)", job.parts.len(), out, job.instance_count());
    Ok(0)
}

pub fn print_summary(out: &pn_engine::NestOutcome, job: &Job) {
    let m = &out.metrics;
    let gap = |v: Option<u32>, req: u32| match v {
        Some(g) => format!("{g} voxels ({:.3} mm) against {req} requested", out.params.gap_mm(g)),
        None => format!("more than {} voxels against {req} requested", req + m.gap_search_extra),
    };
    println!();
    println!("Packer            {}", out.packer.as_str());
    println!("Parts placed      {} of {}", m.parts_placed, m.parts_requested);
    println!("Build height      {:.3} mm ({} voxels)", m.build_height_mm, m.build_height_voxels);
    println!("Packing density   {:.2}%", m.packing_density * 100.0);
    println!("Volume utilization {:.2}%", m.volume_utilization * 100.0);
    println!("Smallest gap      linear {}", gap(m.min_gap_linear, m.gap_linear_requested));
    println!("                  diagonal {}", gap(m.min_gap_diagonal, m.gap_diagonal_requested));
    println!("Verifier          {}", if out.verify.pass { "PASS" } else { "FAIL" });
    for v in out.verify.violations.iter().take(10) {
        println!("                  {}: {}", v.check, v.message);
    }
    let multi: Vec<_> = out.verify.removal_order.iter().filter(|s| !s.waypoints.is_empty()).collect();
    if let Some(most) = multi.iter().map(|s| s.moves()).max() {
        println!("Unpacking         {} part(s) need more than one straight move to come out, at most {most} (see removal_order in the manifest):", multi.len());
        for s in multi.iter().take(12) {
            println!("                  {} copy {}: {} moves", job.parts[s.part as usize].name, s.copy + 1, s.moves());
        }
        if multi.len() > 12 {
            println!("                  … and {} more", multi.len() - 12);
        }
    }
    println!("Search            {} round(s), {}", m.search_rounds, out.stop_reason.describe());
    if let Some(g) = &m.packing_grid {
        println!("Packing grid      {:.2} mm cells, {}", out.grid.vox_to_mm(g.cell_voxels), g.reason);
    }
    println!(
        "Time              {:.2} s total (prepare {:.2}, pack {:.2}, refine {:.2}, verify {:.2})",
        m.seconds.total, m.seconds.prepare, m.seconds.pack, m.seconds.refine, m.seconds.verify
    );
    println!("CPU time          {:.2} s on {} threads", m.cpu_time_s, m.threads);
    println!("Peak memory       {:.2} GB", m.peak_memory_bytes as f64 / (1u64 << 30) as f64);
    if let Some(e) = &m.energy {
        match e.total_j {
            Some(j) => println!(
                "Energy            {:.1} J ({}: CPU package {:.1} J via {}, GPU {} via {})",
                j,
                e.source,
                e.cpu_package_j.unwrap_or(0.0),
                e.cpu_method,
                e.gpu_j.map(|g| format!("{g:.1} J")).unwrap_or_else(|| "n/a".into()),
                e.gpu_method
            ),
            None => println!("Energy            not measurable here; CPU time is the proxy ({:.2} s)", m.cpu_time_s),
        }
    }
    for w in &out.warnings {
        println!("WARNING           {w}");
    }
    if !out.layout.unplaced.is_empty() {
        println!("Unplaced parts    {}", out.layout.unplaced.len());
        for u in out.layout.unplaced.iter().take(12) {
            println!("                  {} copy {}: {}", job.parts[u.part as usize].name, u.copy + 1, u.detail);
        }
        if out.layout.unplaced.len() > 12 {
            println!("                  … and {} more", out.layout.unplaced.len() - 12);
        }
    }
}

fn cmd_selftest(args: &mut Args) -> Result<i32, String> {
    let json = args.flag("--json");
    args.finish()?;
    let rep = pn_engine::selftest::run(&|step| {
        if !json {
            eprintln!("… {step}");
        }
    });
    if json {
        println!("{}", serde_json::to_string_pretty(&rep).unwrap());
    } else {
        println!();
        for c in &rep.checks {
            println!("{}  {:<10} {:>6.2} s  {}", if c.pass { "PASS" } else { "FAIL" }, c.name, c.seconds, c.detail);
        }
        println!();
        println!("Self-test {} in {:.1} s (PowderNest {})", if rep.pass { "PASSED" } else { "FAILED" }, rep.seconds, rep.version);
    }
    Ok(if rep.pass { 0 } else { 1 })
}
