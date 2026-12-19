//! 3MF reading and writing (core specification).
//!
//! Reading flattens every build item, through components, into one mesh: a
//! file is one rigid part. Transforms use the 3MF row-vector convention,
//! `world = p * M + t`.

use crate::xml::{local, unescape, Attrs, Ev, Xml};
use crate::{Format, ImportError, Unit};
use pn_model::{Mesh, RawMesh};
use std::collections::HashMap;
use std::io::{Cursor, Read, Seek, Write};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

/// Largest decompressed model part accepted.
const MAX_MODEL_BYTES: u64 = 1 << 30;
const MAX_RELS_BYTES: u64 = 1 << 20;
/// Largest flattened mesh accepted (instancing can multiply a small file).
const MAX_FLAT_TRIANGLES: u64 = 50_000_000;
const MAX_FLAT_VERTICES: u64 = 150_000_000;
/// Deepest component nesting accepted.
const MAX_DEPTH: usize = 32;

const MODEL_REL_SUFFIX: &str = "/3dmodel";
const DEFAULT_MODEL_PART: &str = "3D/3dmodel.model";
const NS_CORE: &str = "http://schemas.microsoft.com/3dmanufacturing/core/2015/02";
const REL_TYPE: &str = "http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel";

type Tf = [[f64; 3]; 4];
const IDENTITY: Tf = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]];

fn bad(message: impl Into<String>) -> ImportError {
    ImportError::malformed(Format::ThreeMf, message)
}

// ---------------------------------------------------------------- reading

struct Component {
    object: u64,
    tf: Tf,
}

#[derive(Default)]
struct Object {
    verts: Vec<[f64; 3]>,
    tris: Vec<[u32; 3]>,
    comps: Vec<Component>,
}

#[derive(Default)]
struct Model {
    /// Unit to report, and the factor that converts file numbers to it.
    unit: Option<Unit>,
    unit_scale: f64,
    objects: Vec<Object>,
    by_id: HashMap<u64, usize>,
    items: Vec<Component>,
}

pub(crate) fn read(bytes: &[u8]) -> Result<(RawMesh, Unit), ImportError> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|e| {
        bad(format!("the file is not a readable zip archive ({e}). Export the part again."))
    })?;
    let part = find_model_part(&mut zip)?;
    let xml = read_entry(&mut zip, &part, MAX_MODEL_BYTES)?;
    let model = parse_model(&xml, &part)?;
    drop(xml);
    flatten(&model)
}

fn read_entry(
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, ImportError> {
    let too_big = || {
        ImportError::unsupported(format!(
            "the 3MF part \"{name}\" is larger than {} MiB when decompressed, which is over the \
             import limit. Export the part with a coarser mesh.",
            limit >> 20
        ))
    };
    let file = zip
        .by_name(name)
        .map_err(|e| bad(format!("cannot open \"{name}\" inside the archive ({e})")))?;
    if file.size() > limit {
        return Err(too_big());
    }
    let mut out = Vec::new();
    file.take(limit + 1).read_to_end(&mut out).map_err(|e| {
        bad(format!("cannot decompress \"{name}\" ({e}). The file is corrupt; export it again."))
    })?;
    if out.len() as u64 > limit {
        return Err(too_big());
    }
    Ok(out)
}

fn archive_name(zip: &ZipArchive<Cursor<&[u8]>>, wanted: &str) -> Option<String> {
    let wanted = wanted.trim_start_matches('/');
    if zip.index_for_name(wanted).is_some() {
        return Some(wanted.to_string());
    }
    zip.file_names()
        .filter_map(|n| n.ok())
        .find(|n| n.trim_start_matches('/').eq_ignore_ascii_case(wanted))
        .map(|n| n.into_owned())
}

fn find_model_part(zip: &mut ZipArchive<Cursor<&[u8]>>) -> Result<String, ImportError> {
    if let Some(rels) = archive_name(zip, "_rels/.rels") {
        // A broken relationships part is not fatal: fall back to the
        // conventional model path.
        if let Ok(xml) = read_entry(zip, &rels, MAX_RELS_BYTES) {
            if let Some(target) = model_target(&xml) {
                if let Some(name) = archive_name(zip, &target) {
                    return Ok(name);
                }
            }
        }
    }
    archive_name(zip, DEFAULT_MODEL_PART).ok_or_else(|| {
        bad("the zip archive has no 3D model part (3D/3dmodel.model), so it is not a 3MF file. \
             Export the part as 3MF or STL.")
    })
}

fn model_target(xml: &[u8]) -> Option<String> {
    let mut x = Xml::new(xml).ok()?;
    let mut attrs: Attrs = Vec::new();
    while let Ok(Some(ev)) = x.next(&mut attrs) {
        if let Ev::Start { name, .. } = ev {
            if local(name) != b"Relationship" {
                continue;
            }
            let get = |k: &[u8]| attrs.iter().find(|(n, _)| *n == k).map(|(_, v)| unescape(v));
            if get(b"Type").is_some_and(|t| t.trim().ends_with(MODEL_REL_SUFFIX)) {
                if let Some(target) = get(b"Target") {
                    return Some(target.trim().to_string());
                }
            }
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum El {
    Model,
    Resources,
    Object,
    Mesh,
    Vertices,
    Triangles,
    Components,
    Build,
    Leaf,
    Other,
}

fn attr<'a>(attrs: &Attrs<'a>, key: &[u8]) -> Option<&'a [u8]> {
    attrs.iter().find(|(n, _)| *n == key).map(|(_, v)| *v)
}

fn num(v: &[u8]) -> Option<f64> {
    let x: f64 = std::str::from_utf8(v).ok()?.trim().parse().ok()?;
    x.is_finite().then_some(x)
}

fn uint(v: &[u8]) -> Option<u64> {
    std::str::from_utf8(v).ok()?.trim().parse().ok()
}

fn parse_transform(v: &[u8]) -> Option<Tf> {
    let text = std::str::from_utf8(v).ok()?;
    let mut tf = [[0.0f64; 3]; 4];
    let mut it = text.split_ascii_whitespace();
    for row in tf.iter_mut() {
        for slot in row.iter_mut() {
            let x: f64 = it.next()?.parse().ok()?;
            if !x.is_finite() {
                return None;
            }
            *slot = x;
        }
    }
    it.next().is_none().then_some(tf)
}

/// Read `objectid`, `transform` and the production extension's `path` from a
/// `<component>` or `<item>`.
fn parse_reference(attrs: &Attrs, what: &str, model_part: &str) -> Result<Component, ImportError> {
    for (name, value) in attrs.iter() {
        if name.contains(&b':') && local(name) == b"path" {
            let path = unescape(value);
            let same = path.trim().trim_start_matches('/').eq_ignore_ascii_case(model_part.trim_start_matches('/'));
            if !same {
                return Err(ImportError::unsupported(
                    "this 3MF file keeps its objects in separate model files (the production \
                     extension), which is not supported. Export the part as a single-model 3MF \
                     or as STL.",
                ));
            }
        }
    }
    let object = attr(attrs, b"objectid")
        .and_then(uint)
        .ok_or_else(|| bad(format!("a build {what} has no valid objectid")))?;
    let tf = match attr(attrs, b"transform") {
        Some(v) => parse_transform(v)
            .ok_or_else(|| bad(format!("a build {what} has a transform that is not 12 numbers")))?,
        None => IDENTITY,
    };
    Ok(Component { object, tf })
}

fn parse_model(xml: &[u8], model_part: &str) -> Result<Model, ImportError> {
    let mut x = Xml::new(xml).map_err(bad)?;
    let mut attrs: Attrs = Vec::new();
    let mut stack: Vec<(&[u8], El)> = Vec::new();
    let mut model = Model { unit_scale: 1.0, ..Model::default() };
    let mut seen_root = false;
    let mut cur: Option<usize> = None; // object being read

    loop {
        let ev = x.next(&mut attrs).map_err(|m| bad(format!("{m}. The file is corrupt; export it again.")))?;
        let Some(ev) = ev else { break };
        match ev {
            Ev::Start { name, empty } => {
                let parent = stack.last().map(|s| s.1);
                let lname = local(name);
                let el = match (parent, lname) {
                    (None, b"model") if !seen_root => El::Model,
                    (None, _) => {
                        return Err(bad("the model part does not start with a <model> element"));
                    }
                    (Some(El::Model), b"resources") => El::Resources,
                    (Some(El::Model), b"build") => El::Build,
                    (Some(El::Resources), b"object") => El::Object,
                    (Some(El::Object), b"mesh") => El::Mesh,
                    (Some(El::Object), b"components") => El::Components,
                    (Some(El::Mesh), b"vertices") => El::Vertices,
                    (Some(El::Mesh), b"triangles") => El::Triangles,
                    (Some(El::Vertices), b"vertex")
                    | (Some(El::Triangles), b"triangle")
                    | (Some(El::Components), b"component")
                    | (Some(El::Build), b"item") => El::Leaf,
                    _ => El::Other,
                };
                match (el, parent) {
                    (El::Model, _) => {
                        seen_root = true;
                        let text = attr(&attrs, b"unit").map(unescape);
                        let text = text.as_deref().map(str::trim).unwrap_or("millimeter");
                        let (unit, scale) = match text.to_ascii_lowercase().as_str() {
                            "micron" => (Unit::Um, 1.0),
                            "millimeter" => (Unit::Mm, 1.0),
                            "centimeter" => (Unit::Cm, 1.0),
                            "inch" => (Unit::Inch, 1.0),
                            // There is no foot in `Unit`: scale to millimetres.
                            "foot" => (Unit::Mm, 304.8),
                            "meter" => (Unit::M, 1.0),
                            other => {
                                return Err(bad(format!(
                                    "the model declares the unit \"{other}\", which is not one of \
                                     micron, millimeter, centimeter, inch, foot or meter"
                                )));
                            }
                        };
                        model.unit = Some(unit);
                        model.unit_scale = scale;
                    }
                    (El::Object, _) => {
                        let id = attr(&attrs, b"id")
                            .and_then(uint)
                            .ok_or_else(|| bad("an object has no valid id"))?;
                        if model.by_id.insert(id, model.objects.len()).is_some() {
                            return Err(bad(format!("two objects share the id {id}")));
                        }
                        model.objects.push(Object::default());
                        cur = Some(model.objects.len() - 1);
                    }
                    (El::Leaf, Some(El::Vertices)) => {
                        let mut p = [0.0f64; 3];
                        for (slot, key) in p.iter_mut().zip([b"x", b"y", b"z"]) {
                            *slot = attr(&attrs, key).and_then(num).ok_or_else(|| {
                                bad("a vertex is missing a coordinate or has one that is not a \
                                     finite number")
                            })?;
                        }
                        if let Some(o) = cur {
                            model.objects[o].verts.push(p);
                        }
                    }
                    (El::Leaf, Some(El::Triangles)) => {
                        let mut t = [0u32; 3];
                        for (slot, key) in t.iter_mut().zip([b"v1", b"v2", b"v3"]) {
                            *slot = attr(&attrs, key)
                                .and_then(uint)
                                .and_then(|v| u32::try_from(v).ok())
                                .ok_or_else(|| bad("a triangle has a missing or invalid vertex index"))?;
                        }
                        if let Some(o) = cur {
                            model.objects[o].tris.push(t);
                        }
                    }
                    (El::Leaf, Some(El::Components)) => {
                        let c = parse_reference(&attrs, "component", model_part)?;
                        if let Some(o) = cur {
                            model.objects[o].comps.push(c);
                        }
                    }
                    (El::Leaf, Some(El::Build)) => {
                        model.items.push(parse_reference(&attrs, "item", model_part)?);
                    }
                    _ => {}
                }
                if empty {
                    close(el, &mut cur, &model)?;
                } else {
                    if stack.len() >= 256 {
                        return Err(bad("the XML is nested too deeply"));
                    }
                    stack.push((name, el));
                }
            }
            Ev::End { name } => {
                let Some((open, el)) = stack.pop() else {
                    return Err(bad("the XML has an end tag with no matching start tag"));
                };
                if open != name {
                    return Err(bad(format!(
                        "the XML is not well formed: <{}> is closed by </{}>",
                        String::from_utf8_lossy(open),
                        String::from_utf8_lossy(name)
                    )));
                }
                close(el, &mut cur, &model)?;
            }
        }
    }
    if !stack.is_empty() {
        return Err(bad("the model part is truncated (an element is never closed). Export the part again."));
    }
    if !seen_root {
        return Err(bad("the model part has no <model> element"));
    }
    Ok(model)
}

/// Checks done when an element ends.
fn close(el: El, cur: &mut Option<usize>, model: &Model) -> Result<(), ImportError> {
    match el {
        El::Mesh => {
            if let Some(o) = *cur {
                let obj = &model.objects[o];
                let n = obj.verts.len();
                if n > u32::MAX as usize {
                    return Err(bad("an object has too many vertices"));
                }
                for t in &obj.tris {
                    if let Some(&i) = t.iter().find(|&&i| i as usize >= n) {
                        return Err(bad(format!(
                            "a triangle refers to vertex {i} but its object has only {n} vertices. \
                             The file is corrupt; export it again."
                        )));
                    }
                }
            }
        }
        El::Object => *cur = None,
        _ => {}
    }
    Ok(())
}

/// `a` applied first, then `b`.
fn compose(a: &Tf, b: &Tf) -> Tf {
    let mut out = [[0.0f64; 3]; 4];
    for i in 0..4 {
        for j in 0..3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    for j in 0..3 {
        out[3][j] += b[3][j];
    }
    out
}

fn determinant(tf: &Tf) -> f64 {
    tf[0][0] * (tf[1][1] * tf[2][2] - tf[1][2] * tf[2][1])
        - tf[0][1] * (tf[1][0] * tf[2][2] - tf[1][2] * tf[2][0])
        + tf[0][2] * (tf[1][0] * tf[2][1] - tf[1][1] * tf[2][0])
}

fn too_many() -> ImportError {
    ImportError::unsupported(format!(
        "the 3MF build expands to more than {} million triangles, which is over the import \
         limit. Export a single part with a coarser mesh.",
        MAX_FLAT_TRIANGLES / 1_000_000
    ))
}

/// Vertices, triangles and nesting height of an object with all its
/// components expanded. `state`: 0 = not visited, 1 = being visited, 2 = done.
///
/// Both the recursion depth and the memoised height are limited, so neither
/// this function nor `emit` can recurse more than `MAX_DEPTH` levels however
/// the objects are ordered.
fn expanded_size(
    model: &Model,
    obj: usize,
    depth: usize,
    state: &mut [u8],
    memo: &mut [(u64, u64, usize)],
) -> Result<(u64, u64, usize), ImportError> {
    let too_deep = || {
        ImportError::unsupported(format!(
            "the 3MF file nests components more than {MAX_DEPTH} levels deep, which is not \
             supported. Export the part as a single mesh."
        ))
    };
    match state[obj] {
        2 => return Ok(memo[obj]),
        1 => return Err(bad("an object contains itself through its components")),
        _ => {}
    }
    if depth > MAX_DEPTH {
        return Err(too_deep());
    }
    state[obj] = 1;
    let o = &model.objects[obj];
    let (mut v, mut t, mut height) = (o.verts.len() as u64, o.tris.len() as u64, 0usize);
    for c in &o.comps {
        let &child = model.by_id.get(&c.object).ok_or_else(|| {
            bad(format!("a component refers to object {}, which does not exist", c.object))
        })?;
        let (cv, ct, ch) = expanded_size(model, child, depth + 1, state, memo)?;
        v = v.saturating_add(cv);
        t = t.saturating_add(ct);
        height = height.max(ch + 1);
        if t > MAX_FLAT_TRIANGLES || v > MAX_FLAT_VERTICES {
            return Err(too_many());
        }
        if height > MAX_DEPTH {
            return Err(too_deep());
        }
    }
    state[obj] = 2;
    memo[obj] = (v, t, height);
    Ok((v, t, height))
}

fn emit(
    model: &Model,
    obj: usize,
    tf: &Tf,
    with_components: bool,
    out: &mut RawMesh,
) -> Result<(), ImportError> {
    let o = &model.objects[obj];
    if !o.tris.is_empty() {
        let base = out.positions.len() as u64;
        let s = model.unit_scale;
        for p in &o.verts {
            let mut q = [0.0f64; 3];
            for (j, slot) in q.iter_mut().enumerate() {
                let v = (p[0] * tf[0][j] + p[1] * tf[1][j] + p[2] * tf[2][j] + tf[3][j]) * s;
                if !v.is_finite() {
                    return Err(ImportError::NonFinite);
                }
                *slot = v;
            }
            out.positions.push(q);
        }
        // A mirroring transform turns the surface inside out; swap two
        // corners so the winding still faces outward.
        let mirrored = determinant(tf) < 0.0;
        for t in &o.tris {
            let idx = |i: u32| (base + i as u64) as u32;
            if mirrored {
                out.triangles.push([idx(t[0]), idx(t[2]), idx(t[1])]);
            } else {
                out.triangles.push([idx(t[0]), idx(t[1]), idx(t[2])]);
            }
        }
    }
    if with_components {
        for c in &o.comps {
            // Existence, depth and cycles were checked by `expanded_size`.
            if let Some(&child) = model.by_id.get(&c.object) {
                emit(model, child, &compose(&c.tf, tf), true, out)?;
            }
        }
    }
    Ok(())
}

fn flatten(model: &Model) -> Result<(RawMesh, Unit), ImportError> {
    let n = model.objects.len();
    let mut state = vec![0u8; n];
    let mut memo = vec![(0u64, 0u64, 0usize); n];
    // (object, transform, expand components)
    let mut roots: Vec<(usize, Tf, bool)> = Vec::new();
    if model.items.is_empty() {
        // No build section: every mesh object is part of the part.
        for (i, o) in model.objects.iter().enumerate() {
            if !o.tris.is_empty() {
                roots.push((i, IDENTITY, false));
            }
        }
    } else {
        for item in &model.items {
            let &obj = model.by_id.get(&item.object).ok_or_else(|| {
                bad(format!("a build item refers to object {}, which does not exist", item.object))
            })?;
            roots.push((obj, item.tf, true));
        }
    }
    let (mut total_v, mut total_t) = (0u64, 0u64);
    for &(obj, _, expand) in &roots {
        let (v, t) = if expand {
            let (v, t, _) = expanded_size(model, obj, 0, &mut state, &mut memo)?;
            (v, t)
        } else {
            (model.objects[obj].verts.len() as u64, model.objects[obj].tris.len() as u64)
        };
        total_v = total_v.saturating_add(v);
        total_t = total_t.saturating_add(t);
        if total_t > MAX_FLAT_TRIANGLES || total_v > MAX_FLAT_VERTICES {
            return Err(too_many());
        }
    }
    if total_t == 0 {
        return Err(ImportError::EmptyMesh);
    }
    let mut out = RawMesh {
        positions: Vec::with_capacity(total_v as usize),
        triangles: Vec::with_capacity(total_t as usize),
    };
    for (obj, tf, expand) in &roots {
        emit(model, *obj, tf, *expand, &mut out)?;
    }
    Ok((out, model.unit.unwrap_or(Unit::Mm)))
}

// ---------------------------------------------------------------- writing

/// One mesh resource of a 3MF file.
#[derive(Clone, Copy, Debug)]
pub struct TmfObject<'a> {
    pub name: &'a str,
    pub mesh: &'a Mesh,
}

/// One build item: object `object` (an index into the object slice) placed
/// with `transform`. Rows 0..3 are the 3x3 linear part in the 3MF row-vector
/// convention and row 3 is the translation in mm: `world = p * M + t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TmfItem {
    pub object: usize,
    pub transform: [[f64; 3]; 4],
}

fn write_err(e: impl std::fmt::Display) -> ImportError {
    ImportError::Write { message: e.to_string() }
}

fn xml_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Append a lattice coordinate as millimetres with exactly six decimals.
fn push_mm(buf: &mut Vec<u8>, nm: i32) {
    let a = (nm as i64).unsigned_abs();
    if nm < 0 {
        buf.push(b'-');
    }
    // Writing to a Vec cannot fail.
    let _ = write!(buf, "{}.{:06}", a / 1_000_000, a % 1_000_000);
}

/// Write a core-specification 3MF file: one `<object>` per entry of
/// `objects` and one build `<item>` per entry of `items`. Vertices are
/// written in millimetres with six decimals, so lattice coordinates
/// round-trip exactly.
pub fn write_3mf<W: Write + Seek>(
    objects: &[TmfObject],
    items: &[TmfItem],
    w: W,
) -> Result<(), ImportError> {
    for (i, item) in items.iter().enumerate() {
        if item.object >= objects.len() {
            return Err(ImportError::Write {
                message: format!(
                    "build item {i} refers to object {} but only {} objects were given",
                    item.object,
                    objects.len()
                ),
            });
        }
        if item.transform.iter().flatten().any(|v| !v.is_finite()) {
            return Err(ImportError::Write {
                message: format!("build item {i} has a transform that is not finite"),
            });
        }
    }
    for o in objects {
        let n = o.mesh.vertices.len();
        if o.mesh.triangles.iter().flatten().any(|&i| i as usize >= n) {
            return Err(ImportError::Write {
                message: format!(
                    "object \"{}\" has a triangle that refers to a vertex that does not exist",
                    o.name
                ),
            });
        }
    }

    // A fixed timestamp keeps the output byte-for-byte reproducible.
    let base = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(6))
        .last_modified_time(DateTime::DEFAULT);
    let estimate: u64 = objects
        .iter()
        .map(|o| o.mesh.vertices.len() as u64 * 64 + o.mesh.triangles.len() as u64 * 56)
        .sum();
    let model_opts = base.large_file(estimate > 3 * (1 << 30));

    let mut zip = ZipWriter::new(w);
    zip.start_file("[Content_Types].xml", base).map_err(write_err)?;
    zip.write_all(
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/>\
</Types>\n",
    )
    .map_err(write_err)?;

    zip.start_file("_rels/.rels", base).map_err(write_err)?;
    let rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Target=\"/{DEFAULT_MODEL_PART}\" Id=\"rel0\" Type=\"{REL_TYPE}\"/>\
</Relationships>\n"
    );
    zip.write_all(rels.as_bytes()).map_err(write_err)?;

    zip.start_file(DEFAULT_MODEL_PART, model_opts).map_err(write_err)?;
    const FLUSH_AT: usize = 1 << 16;
    let mut buf: Vec<u8> = Vec::with_capacity(FLUSH_AT + 256);
    let _ = write!(
        buf,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"{NS_CORE}\">\n <resources>\n"
    );
    for (i, o) in objects.iter().enumerate() {
        let _ = write!(
            buf,
            "  <object id=\"{}\" type=\"model\" name=\"{}\">\n   <mesh>\n    <vertices>\n",
            i + 1,
            xml_attr(o.name)
        );
        for v in &o.mesh.vertices {
            buf.extend_from_slice(b"     <vertex x=\"");
            push_mm(&mut buf, v[0]);
            buf.extend_from_slice(b"\" y=\"");
            push_mm(&mut buf, v[1]);
            buf.extend_from_slice(b"\" z=\"");
            push_mm(&mut buf, v[2]);
            buf.extend_from_slice(b"\"/>\n");
            if buf.len() >= FLUSH_AT {
                zip.write_all(&buf).map_err(write_err)?;
                buf.clear();
            }
        }
        buf.extend_from_slice(b"    </vertices>\n    <triangles>\n");
        for t in &o.mesh.triangles {
            let _ = writeln!(
                buf,
                "     <triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>",
                t[0], t[1], t[2]
            );
            if buf.len() >= FLUSH_AT {
                zip.write_all(&buf).map_err(write_err)?;
                buf.clear();
            }
        }
        buf.extend_from_slice(b"    </triangles>\n   </mesh>\n  </object>\n");
    }
    buf.extend_from_slice(b" </resources>\n <build>\n");
    for item in items {
        let _ = write!(buf, "  <item objectid=\"{}\" transform=\"", item.object + 1);
        for (k, v) in item.transform.iter().flatten().enumerate() {
            if k > 0 {
                buf.push(b' ');
            }
            // `{}` prints the shortest text that parses back to the same f64.
            let _ = write!(buf, "{v}");
        }
        buf.extend_from_slice(b"\"/>\n");
        if buf.len() >= FLUSH_AT {
            zip.write_all(&buf).map_err(write_err)?;
            buf.clear();
        }
    }
    buf.extend_from_slice(b" </build>\n</model>\n");
    zip.write_all(&buf).map_err(write_err)?;
    let mut inner = zip.finish().map_err(write_err)?;
    inner.flush().map_err(write_err)
}
