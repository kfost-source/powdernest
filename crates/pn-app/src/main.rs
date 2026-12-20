//! PowderNest desktop application: a client of the headless engine.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod scene;
mod store;
mod theme;
mod walk;
mod worker;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let walkthrough = args.iter().position(|a| a == "--walkthrough").and_then(|i| args.get(i + 1)).map(std::path::PathBuf::from);
    let demo = args.iter().any(|a| a == "--demo");
    let mut options = pn_view::recommended_native_options();
    options.viewport = options
        .viewport
        .with_title(format!("PowderNest {}", pn_model::VERSION))
        .with_inner_size(if walkthrough.is_some() { [1920.0, 1080.0] } else { [1680.0, 980.0] })
        .with_min_inner_size([1180.0, 700.0]);
    eframe::run_native(
        "PowderNest",
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(app::App::new(cc, walkthrough, demo)))
        }),
    )
}
