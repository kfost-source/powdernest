//! Background work. Nesting, import, generation and the self-test all run
//! off the interface thread; results come back over a channel and wake the
//! interface with a repaint request. Nothing polls.

use eframe::egui;
use pn_engine::pipeline::{NestOptions, PackerKind, Progress};
use pn_engine::selftest::SelfTestReport;
use pn_engine::{NestOutcome, ShapeCache};
use pn_model::{Job, Params, PartEntry, PrinterProfile};
use pn_view::Scene;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

pub enum Msg {
    Progress(Progress),
    Nested(Box<Result<(NestOutcome, Scene, bool), String>>),
    Imported(Vec<Result<PartEntry, String>>),
    Generated(Job, Vec<String>),
    SelfTest(SelfTestReport),
    Exported(Result<String, String>),
}

pub struct Worker {
    pub rx: Receiver<Msg>,
    tx: Sender<Msg>,
    ctx: egui::Context,
    pub cancel: Arc<AtomicBool>,
    pub cache: Arc<ShapeCache>,
}

impl Worker {
    pub fn new(ctx: egui::Context) -> Worker {
        let (tx, rx) = channel();
        Worker { rx, tx, ctx, cancel: Arc::new(AtomicBool::new(false)), cache: Arc::new(ShapeCache::new()) }
    }

    fn spawn(&self, f: impl FnOnce(&Sender<Msg>, &egui::Context) + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::Builder::new()
            .name("powdernest-worker".into())
            .spawn(move || {
                f(&tx, &ctx);
                ctx.request_repaint();
            })
            .ok();
    }

    pub fn nest(&mut self, job: Job, params: Params, profile: PrinterProfile, packer: PackerKind) {
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let cache = self.cache.clone();
        self.spawn(move |tx, ctx| {
            let ptx = tx.clone();
            let pctx = ctx.clone();
            let last = std::sync::Mutex::new(std::time::Instant::now() - std::time::Duration::from_secs(1));
            let progress = Arc::new(move |p: &Progress| {
                // at most ~8 updates a second reach the interface
                let mut l = last.lock().unwrap();
                if l.elapsed().as_millis() >= 120 || p.fraction >= 1.0 {
                    *l = std::time::Instant::now();
                    let _ = ptx.send(Msg::Progress(p.clone()));
                    pctx.request_repaint();
                }
            });
            let opts = NestOptions { packer, cancel, progress: Some(progress), measure_energy: true, measure_gaps: true, cache: Some(cache) };
            let res = pn_engine::nest(&job, &params, &profile, &opts).map_err(|e| e.to_string()).map(|out| {
                let (scene, simplified) = crate::scene::build(&job, &out);
                (out, scene, simplified)
            });
            let _ = tx.send(Msg::Nested(Box::new(res)));
        });
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn import(&self, paths: Vec<PathBuf>, unit: pn_io::Unit) {
        self.spawn(move |tx, _| {
            let opts = pn_io::ImportOptions { unit, ..Default::default() };
            let res = paths.iter().map(|p| pn_io::import_file(p, &opts).map_err(|e| e.to_string())).collect();
            let _ = tx.send(Msg::Imported(res));
        });
    }

    pub fn generate(&self, spec: pn_gen::GenSpec) {
        self.spawn(move |tx, _| {
            let (job, notes) = pn_engine::gen::generate_job(&spec);
            let _ = tx.send(Msg::Generated(job, notes));
        });
    }

    pub fn selftest(&self) {
        self.spawn(move |tx, _| {
            let rep = pn_engine::selftest::run(&|_| {});
            let _ = tx.send(Msg::SelfTest(rep));
        });
    }

    pub fn export(&self, dir: PathBuf, name: String, job: Job, out: NestOutcome, profile: PrinterProfile) {
        self.spawn(move |tx, _| {
            let res = pn_engine::export::export_job(&dir, &name, &job, &out, &profile, true).map(|p| p.manifest.display().to_string());
            let _ = tx.send(Msg::Exported(res));
        });
    }
}
