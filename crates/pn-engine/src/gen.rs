//! Random jobs: the generator's meshes pushed through the same import path
//! as user files.

use pn_gen::{GenSpec, GeneratedPart};
use pn_io::ImportOptions;
use pn_model::{Job, PartEntry};

/// Generate a job. Returns the job and a note for every generated part the
/// importer rejected (none are expected).
pub fn generate_job(spec: &GenSpec) -> (Job, Vec<String>) {
    job_from_parts(&pn_gen::generate(spec))
}

pub fn job_from_parts(parts: &[GeneratedPart]) -> (Job, Vec<String>) {
    let mut job = Job::default();
    let mut notes = Vec::new();
    let opts = ImportOptions::default();
    for g in parts {
        match pn_io::import_raw(&g.raw, 1.0, &opts) {
            Ok((mesh, report)) => {
                let mut e = PartEntry::new(g.name.clone(), mesh, report);
                e.quantity = g.quantity;
                job.parts.push(e);
            }
            Err(e) => notes.push(format!("{}: {}", g.name, e)),
        }
    }
    (job, notes)
}
