//! Crate tests. All inputs are built in code.

use crate::*;
use std::io::{Cursor, Write};

// ------------------------------------------------------------- helpers

const CUBE_TRIS: [[u32; 3]; 12] = [
    [0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7],
    [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5],
    [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7],
];

/// Outward-wound cube with shared vertices.
fn cube(o: [f64; 3], s: f64) -> RawMesh {
    let p = |x: f64, y: f64, z: f64| [o[0] + x * s, o[1] + y * s, o[2] + z * s];
    RawMesh {
        positions: vec![
            p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.),
            p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.),
        ],
        triangles: CUBE_TRIS.to_vec(),
    }
}

fn append(a: &mut RawMesh, b: &RawMesh) {
    let base = a.positions.len() as u32;
    a.positions.extend_from_slice(&b.positions);
    a.triangles.extend(b.triangles.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
}

fn inverted(raw: &RawMesh) -> RawMesh {
    RawMesh {
        positions: raw.positions.clone(),
        triangles: raw.triangles.iter().map(|t| [t[0], t[2], t[1]]).collect(),
    }
}

/// Give every triangle its own three vertices, as an STL does.
fn soup(raw: &RawMesh) -> RawMesh {
    let mut out = RawMesh::default();
    for t in &raw.triangles {
        let b = out.positions.len() as u32;
        for &i in t {
            out.positions.push(raw.positions[i as usize]);
        }
        out.triangles.push([b, b + 1, b + 2]);
    }
    out
}

fn stl_binary(raw: &RawMesh, header: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 80];
    out[..header.len()].copy_from_slice(header);
    out.extend_from_slice(&(raw.triangles.len() as u32).to_le_bytes());
    for t in &raw.triangles {
        out.extend_from_slice(&[0u8; 12]);
        for &i in t {
            for c in raw.positions[i as usize] {
                out.extend_from_slice(&(c as f32).to_le_bytes());
            }
        }
        out.extend_from_slice(&[0, 0]);
    }
    out
}

/// ASCII STL, split into `solids` separate `solid` blocks.
fn stl_ascii(raw: &RawMesh, solids: usize) -> String {
    let per = raw.triangles.len().div_ceil(solids);
    let mut s = String::new();
    for (n, chunk) in raw.triangles.chunks(per).enumerate() {
        s.push_str(&format!("solid part {n} of a facet test\n"));
        for t in chunk {
            s.push_str("  facet normal 0 0 0\n    outer loop\n");
            for &i in t {
                let p = raw.positions[i as usize];
                s.push_str(&format!("      vertex {:e} {} {}\n", p[0], p[1], p[2]));
            }
            s.push_str("    endloop\n  endfacet\n");
        }
        s.push_str(&format!("endsolid part {n}\n"));
    }
    s
}

fn obj_text(raw: &RawMesh) -> String {
    let mut s = String::from("# test\no part\n");
    for p in &raw.positions {
        s.push_str(&format!("v {} {} {}\n", p[0], p[1], p[2]));
    }
    for t in &raw.triangles {
        s.push_str(&format!("f {} {} {}\n", t[0] + 1, t[1] + 1, t[2] + 1));
    }
    s
}

/// A box whose faces are n x n quads, as a soup. `skip_top` leaves the +Z
/// face out, which makes a hole with 4n edges.
fn grid_box(n: usize, size: f64, skip_top: bool) -> RawMesh {
    let h = size / n as f64;
    let mut out = RawMesh::default();
    for axis in 0..3 {
        for side in 0..2 {
            if skip_top && axis == 2 && side == 1 {
                continue;
            }
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let pt = |i: usize, j: usize| {
                let mut p = [0.0; 3];
                p[axis] = side as f64 * size;
                p[u] = i as f64 * h;
                p[v] = j as f64 * h;
                p
            };
            for i in 0..n {
                for j in 0..n {
                    let q = [pt(i, j), pt(i + 1, j), pt(i + 1, j + 1), pt(i, j + 1)];
                    let order: [[usize; 3]; 2] =
                        if side == 1 { [[0, 1, 2], [0, 2, 3]] } else { [[0, 2, 1], [0, 3, 2]] };
                    for t in order {
                        let b = out.positions.len() as u32;
                        out.positions.extend([q[t[0]], q[t[1]], q[t[2]]]);
                        out.triangles.push([b, b + 1, b + 2]);
                    }
                }
            }
        }
    }
    out
}

/// Outward-wound torus around the Z axis, centred at `c`.
fn torus(c: [f64; 3], big: f64, small: f64, nu: usize, nv: usize) -> RawMesh {
    let mut out = RawMesh::default();
    for i in 0..nu {
        for j in 0..nv {
            let u = std::f64::consts::TAU * i as f64 / nu as f64;
            let v = std::f64::consts::TAU * j as f64 / nv as f64;
            let r = big + small * v.cos();
            out.positions.push([c[0] + r * u.cos(), c[1] + r * u.sin(), c[2] + small * v.sin()]);
        }
    }
    let id = |i: usize, j: usize| ((i % nu) * nv + (j % nv)) as u32;
    for i in 0..nu {
        for j in 0..nv {
            out.triangles.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
            out.triangles.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
        }
    }
    out
}

fn opts() -> ImportOptions {
    ImportOptions::default()
}

fn import(raw: &RawMesh) -> (Mesh, ImportReport) {
    import_raw(raw, 1.0, &opts()).expect("import should succeed")
}

fn import_err(raw: &RawMesh) -> ImportError {
    import_raw(raw, 1.0, &opts()).expect_err("import should fail")
}

/// The invariants every successfully imported mesh must satisfy.
fn assert_valid(mesh: &Mesh) {
    mesh.check_closed_oriented().expect("closed and oriented");
    assert!(mesh.signed_volume6() > 0);
    assert_eq!(mesh.bbox().unwrap().0, [0, 0, 0]);
    let mut used = vec![false; mesh.vertices.len()];
    for t in &mesh.triangles {
        for &i in t {
            used[i as usize] = true;
        }
    }
    assert!(used.iter().all(|&u| u), "vertices must be compacted");
}

fn vol6_mm(mm: f64) -> i128 {
    let nm = (mm * 1e6).round() as i128;
    6 * nm * nm * nm
}

fn zip_with(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    for (name, data) in files {
        zw.start_file(*name, o).unwrap();
        zw.write_all(data).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#;

/// A 3MF package around the given model XML.
fn tmf_package(model_xml: &str) -> Vec<u8> {
    zip_with(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("_rels/.rels", RELS.as_bytes()),
        ("3D/3dmodel.model", model_xml.as_bytes()),
    ])
}

/// `<object id=..>` holding a unit cube scaled by `s`.
fn cube_object_xml(id: u32, s: f64) -> String {
    let c = cube([0.0; 3], s);
    let mut x = format!("<object id=\"{id}\" type=\"model\"><mesh><vertices>");
    for p in &c.positions {
        x.push_str(&format!("<vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", p[0], p[1], p[2]));
    }
    x.push_str("</vertices><triangles>");
    for t in &c.triangles {
        x.push_str(&format!("<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>", t[0], t[1], t[2]));
    }
    x.push_str("</triangles></mesh></object>");
    x
}

fn model_xml(unit: &str, resources: &str, build: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- test -->\n<model unit=\"{unit}\" \
         xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\" \
         xmlns:p=\"http://schemas.microsoft.com/3dmanufacturing/production/2015/06\">\
         <metadata name=\"Title\">a &lt;test&gt;</metadata>\
         <resources>{resources}</resources>{build}</model>"
    )
}

fn bbox_f(raw: &RawMesh) -> ([f64; 3], [f64; 3]) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in &raw.positions {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    (lo, hi)
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

// ------------------------------------------------------------- units

#[test]
fn unit_names_and_scales() {
    for u in [Unit::Um, Unit::Mm, Unit::Cm, Unit::M, Unit::Inch] {
        assert_eq!(Unit::parse(u.as_str()), Some(u));
    }
    assert_eq!(Unit::parse(" Millimeter "), Some(Unit::Mm));
    assert_eq!(Unit::parse("INCH"), Some(Unit::Inch));
    assert_eq!(Unit::parse("micron"), Some(Unit::Um));
    assert_eq!(Unit::parse("furlong"), None);
    assert_eq!(Unit::Inch.mm_per_unit(), 25.4);
    assert_eq!(Unit::Um.mm_per_unit(), 0.001);
    assert_eq!(Unit::M.mm_per_unit(), 1000.0);
    assert_eq!(Unit::Cm.mm_per_unit(), 10.0);
    let d = ImportOptions::default();
    assert_eq!((d.unit, d.max_hole_edges), (Unit::Mm, 64));
}

#[test]
fn inch_cube_is_25_4_mm() {
    let bytes = stl_binary(&soup(&cube([0.0; 3], 1.0)), b"inch cube");
    let o = ImportOptions { unit: Unit::Inch, ..opts() };
    let part = import_bytes("inch", &bytes, "stl", &o).unwrap();
    assert_eq!(part.units, "in");
    assert_eq!(part.mesh.extent(), [25_400_000; 3]);
    assert_eq!(part.mesh.signed_volume6(), vol6_mm(25.4));
    // The same file read as micrometres is a 1 um cube.
    let o = ImportOptions { unit: Unit::Um, ..opts() };
    assert_eq!(import_bytes("um", &bytes, "stl", &o).unwrap().mesh.extent(), [1000; 3]);
}

// ------------------------------------------------------------- STL

#[test]
fn binary_stl_round_trip() {
    let bytes = stl_binary(&soup(&cube([0.0; 3], 10.0)), b"cube");
    let (_, format, unit) = read_raw_bytes(&bytes, "stl").unwrap();
    assert_eq!((format, unit), (Format::StlBinary, None));
    let part = import_bytes("cube", &bytes, "stl", &opts()).unwrap();
    assert_eq!(part.name, "cube");
    assert_eq!(part.quantity, 1);
    assert_eq!(part.units, "mm");
    assert_eq!(part.source, None);
    assert_eq!(part.source_hash.as_deref().map(str::len), Some(64));
    assert_eq!(part.mesh_hash, part.mesh.content_hash());
    assert_eq!(part.mesh.vertices.len(), 8);
    assert_eq!(part.mesh.triangles.len(), 12);
    assert_eq!(part.mesh.signed_volume6(), vol6_mm(10.0));
    assert_valid(&part.mesh);
    let r = &part.report;
    assert_eq!((r.source_triangles, r.merged_vertices, r.shells), (12, 28, 1));
    assert!(!r.repaired());

    let mut out = Vec::new();
    write_stl_binary(&part.mesh, &mut out).unwrap();
    assert_eq!(out.len(), 84 + 50 * 12);
    assert!(!out.starts_with(b"solid"));
    let again = import_bytes("cube", &out, "", &opts()).unwrap();
    assert_eq!(again.mesh_hash, part.mesh_hash);
    assert!(!again.report.repaired());
}

#[test]
fn ascii_stl_with_several_solids() {
    let text = stl_ascii(&cube([1.5, -2.0, 0.25], 10.0), 3);
    assert_eq!(text.matches("endsolid").count(), 3);
    for ext in ["stl", "", "obj"] {
        let (raw, format, _) = read_raw_bytes(text.as_bytes(), ext).unwrap();
        assert_eq!(format, Format::StlAscii);
        assert_eq!(raw.triangles.len(), 12);
    }
    let part = import_bytes("a", text.as_bytes(), "stl", &opts()).unwrap();
    assert_eq!(part.mesh.signed_volume6(), vol6_mm(10.0));
    assert_eq!(part.report.shells, 1);
    assert!(!part.report.repaired());
    // Windows line endings and upper-case keywords.
    let crlf = text.replace('\n', "\r\n").replace("vertex", "VERTEX").replace("facet", "FACET");
    let part2 = import_bytes("a", crlf.as_bytes(), "stl", &opts()).unwrap();
    assert_eq!(part2.mesh_hash, part.mesh_hash);
}

#[test]
fn binary_stl_whose_header_starts_with_solid() {
    let bytes = stl_binary(&soup(&cube([0.0; 3], 10.0)), b"solid cube facet vertex exported by a CAD tool");
    let (raw, format, _) = read_raw_bytes(&bytes, "stl").unwrap();
    assert_eq!(format, Format::StlBinary);
    assert_eq!(raw.triangles.len(), 12);
    assert_valid(&import_bytes("c", &bytes, "", &opts()).unwrap().mesh);
}

// ------------------------------------------------------------- OBJ

#[test]
fn obj_with_quads_negative_indices_and_slashes() {
    let text = "\
# a cube made of quads
mtllib none.mtl
o cube
v 0 0 0
v 10 0 0
v 10 10 0
v 0 10 0
v 0 0 10 1.0
v 10 0 10
v 10 10 10
v 0 10 10
vt 0 0
vn 0 0 1
g bottom
f 1 4 3 2
g rest
usemtl steel
s off
f 5/1 6/1 7/1 8/1
f 1/1/1 2/1/1 6/1/1 5/1/1   # front
f -7//1 -6//1 \\
  -2//1 -3//1
f 3 4 8 7
f 4 1 5 8
";
    let (raw, format, unit) = read_raw_bytes(text.as_bytes(), "obj").unwrap();
    assert_eq!((format, unit), (Format::Obj, None));
    assert_eq!(raw.positions.len(), 8);
    assert_eq!(raw.triangles.len(), 12);
    assert!(raw.triangles.contains(&[1, 2, 6]) && raw.triangles.contains(&[1, 6, 5]));
    let part = import_bytes("cube", text.as_bytes(), "", &opts()).unwrap();
    assert_eq!(part.mesh.signed_volume6(), vol6_mm(10.0));
    assert_eq!(part.report.flipped_triangles, 0);
    assert!(!part.report.repaired());
}

#[test]
fn obj_round_trip_of_a_torus() {
    let t = torus([0.0; 3], 10.0, 3.0, 24, 12);
    let part = import_bytes("t", obj_text(&t).as_bytes(), "obj", &opts()).unwrap();
    assert_valid(&part.mesh);
    assert_eq!(part.report.shells, 1);
    assert!(!part.report.repaired());
    assert_eq!(part.mesh.triangles.len(), t.triangles.len());
    let exact = 2.0 * std::f64::consts::PI.powi(2) * 10.0 * 9.0;
    let v = part.mesh.volume_mm3();
    assert!(v < exact && v > 0.93 * exact, "{v} vs {exact}");
}

// ------------------------------------------------------------- 3MF

#[test]
fn tmf_round_trip_with_two_items_and_a_transform() {
    let (big, _) = import(&cube([0.0; 3], 10.0));
    let (small, _) = import(&cube([0.0; 3], 5.0));
    let objects =
        [TmfObject { name: "big <&\"1\">", mesh: &big }, TmfObject { name: "small", mesh: &small }];
    // 90 degrees about Z in row-vector form, then a translation.
    let turn = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [20.123456789012, 0.0, 0.5]];
    let ident = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]];
    let items = [TmfItem { object: 0, transform: ident }, TmfItem { object: 1, transform: turn }];
    let mut cur = Cursor::new(Vec::new());
    write_3mf(&objects, &items, &mut cur).unwrap();
    let bytes = cur.into_inner();
    assert!(bytes.starts_with(b"PK"));

    // Identical input gives identical bytes.
    let mut cur2 = Cursor::new(Vec::new());
    write_3mf(&objects, &items, &mut cur2).unwrap();
    assert_eq!(bytes, cur2.into_inner());

    let (raw, format, unit) = read_raw_bytes(&bytes, "").unwrap();
    assert_eq!((format, unit), (Format::ThreeMf, Some(Unit::Mm)));
    assert_eq!(raw.positions.len(), 16);
    assert_eq!(raw.triangles.len(), 24);
    for (i, v) in big.vertices.iter().enumerate() {
        for a in 0..3 {
            assert_eq!(raw.positions[i][a], v[a] as f64 / 1e6);
        }
    }
    for (i, v) in small.vertices.iter().enumerate() {
        let p = [v[0] as f64 / 1e6, v[1] as f64 / 1e6, v[2] as f64 / 1e6];
        // world = p * M + t
        let want = [-p[1] + 20.123456789012, p[0], p[2] + 0.5];
        for a in 0..3 {
            assert!((raw.positions[8 + i][a] - want[a]).abs() < 1e-12, "{:?}", raw.positions[8 + i]);
        }
    }
    let part = import_bytes("two", &bytes, "3mf", &opts()).unwrap();
    assert_eq!(part.report.shells, 2);
    assert_eq!(part.units, "mm");
    assert_eq!(part.mesh.signed_volume6(), vol6_mm(10.0) + vol6_mm(5.0));
    assert_valid(&part.mesh);
}

#[test]
fn tmf_vertices_round_trip_exactly() {
    let (mesh, _) = import(&torus([3.3, 1.1, 7.7], 12.345678, 2.654321, 20, 10));
    let mut cur = Cursor::new(Vec::new());
    let ident = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]];
    write_3mf(&[TmfObject { name: "t", mesh: &mesh }], &[TmfItem { object: 0, transform: ident }], &mut cur)
        .unwrap();
    let part = import_bytes("t", cur.get_ref(), "3mf", &opts()).unwrap();
    assert_eq!(*part.mesh, mesh);
    assert_eq!(part.mesh_hash, mesh.content_hash());
}

#[test]
fn tmf_unit_attribute_is_respected() {
    let build = "<build><item objectid=\"1\"/></build>";
    let inch = tmf_package(&model_xml("inch", &cube_object_xml(1, 1.0), build));
    let o = ImportOptions { unit: Unit::Cm, ..opts() };
    let part = import_bytes("u", &inch, "3mf", &o).unwrap();
    assert_eq!(part.units, "in");
    assert_eq!(part.mesh.extent(), [25_400_000; 3]);
    assert_eq!(part.report.notes.len(), 1, "the overridden setting is noted");

    for (name, unit, extent) in [
        ("micron", Unit::Um, 1_000),
        ("millimeter", Unit::Mm, 1_000_000),
        ("centimeter", Unit::Cm, 10_000_000),
        ("meter", Unit::M, 1_000_000_000),
    ] {
        let bytes = tmf_package(&model_xml(name, &cube_object_xml(1, 1.0), build));
        assert_eq!(read_raw_bytes(&bytes, "3mf").unwrap().2, Some(unit));
        assert_eq!(import_bytes("u", &bytes, "3mf", &opts()).unwrap().mesh.extent(), [extent; 3]);
    }
    // Feet have no `Unit`: positions are scaled to millimetres instead.
    let foot = tmf_package(&model_xml("foot", &cube_object_xml(1, 1.0), build));
    let (raw, _, unit) = read_raw_bytes(&foot, "3mf").unwrap();
    assert_eq!(unit, Some(Unit::Mm));
    assert_eq!(bbox_f(&raw).1, [304.8; 3]);
    let bad = tmf_package(&model_xml("cubit", &cube_object_xml(1, 1.0), build));
    assert!(import_bytes("u", &bad, "3mf", &opts()).is_err());
}

#[test]
fn tmf_components_are_flattened() {
    let resources = format!(
        "{}<object id=\"7\"><components><component objectid=\"1\"/>\
         <component objectid=\"1\" transform=\"1 0 0 0 1 0 0 0 1 3 0 0\"/></components></object>",
        cube_object_xml(1, 1.0)
    );
    let build = "<build><item objectid=\"7\" transform=\"2 0 0 0 2 0 0 0 2 10 0 0\" printable=\"1\"/></build>";
    let bytes = tmf_package(&model_xml("millimeter", &resources, build));
    let (raw, _, _) = read_raw_bytes(&bytes, "3mf").unwrap();
    assert_eq!(raw.triangles.len(), 24);
    assert_eq!(bbox_f(&raw), ([10.0, 0.0, 0.0], [18.0, 2.0, 2.0]));
    let part = import_bytes("c", &bytes, "3mf", &opts()).unwrap();
    assert_eq!(part.report.shells, 2);
    assert_eq!(part.mesh.signed_volume6(), 2 * vol6_mm(2.0));

    // A mirrored item keeps its outward winding.
    let build = "<build><item objectid=\"1\" transform=\"-1 0 0 0 1 0 0 0 1 0 0 0\"/></build>";
    let bytes = tmf_package(&model_xml("millimeter", &cube_object_xml(1, 4.0), build));
    let part = import_bytes("m", &bytes, "3mf", &opts()).unwrap();
    assert_eq!(part.report.flipped_triangles, 0);
    assert_eq!(part.mesh.signed_volume6(), vol6_mm(4.0));

    // No build section: every mesh object is used.
    let two = format!(
        "{}{}",
        cube_object_xml(1, 1.0),
        cube_object_xml(2, 1.0).replace("x=\"", "x=\"5")
    );
    let bytes = tmf_package(&model_xml("millimeter", &two, ""));
    assert_eq!(import_bytes("n", &bytes, "3mf", &opts()).unwrap().report.shells, 2);
}

#[test]
fn tmf_model_part_is_found_without_or_through_rels() {
    let model = model_xml("millimeter", &cube_object_xml(1, 2.0), "<build><item objectid=\"1\"/></build>");
    let no_rels = zip_with(&[("3D/3dmodel.model", model.as_bytes())]);
    assert_eq!(import_bytes("a", &no_rels, "3mf", &opts()).unwrap().mesh.extent(), [2_000_000; 3]);
    let custom = zip_with(&[
        ("_rels/.rels", RELS.replace("3dmodel.model", "part one.model").as_bytes()),
        ("3D/part one.model", model.as_bytes()),
    ]);
    assert_eq!(import_bytes("b", &custom, "3mf", &opts()).unwrap().mesh.extent(), [2_000_000; 3]);
}

#[test]
fn tmf_problems_are_errors() {
    let cube1 = cube_object_xml(1, 1.0);
    let cases: Vec<(String, &str)> = vec![
        // production extension: object in another model file
        (model_xml("millimeter", &cube1, "<build><item objectid=\"1\" p:path=\"/3D/other.model\"/></build>"), "production"),
        // components that contain each other
        (
            model_xml(
                "millimeter",
                "<object id=\"1\"><components><component objectid=\"2\"/></components></object>\
                 <object id=\"2\"><components><component objectid=\"1\"/></components></object>",
                "<build><item objectid=\"1\"/></build>",
            ),
            "contains itself",
        ),
        (model_xml("millimeter", &cube1, "<build><item objectid=\"9\"/></build>"), "does not exist"),
        (model_xml("millimeter", &cube1.replace("v3=\"2\"", "v3=\"8\""), ""), "refers to vertex 8"),
        (model_xml("millimeter", &cube1.replace("x=\"1\"", "x=\"NaN\""), ""), "finite"),
        (model_xml("millimeter", &cube1, "<build><item objectid=\"1\" transform=\"1 0 0\"/></build>"), "12 numbers"),
        (model_xml("millimeter", &cube1, "").replace("</model>", ""), "truncated"),
        (model_xml("millimeter", "", ""), "no triangles"),
        ("<notamodel/>".to_string(), "<model>"),
    ];
    for (xml, needle) in cases {
        let err = import_bytes("bad", &tmf_package(&xml), "3mf", &opts()).unwrap_err();
        let text = err.to_string();
        assert!(text.starts_with("bad.3mf: "), "{text}");
        assert!(text.contains(needle), "expected {needle:?} in {text:?}");
    }
    // Deep component chains are refused instead of recursing without bound.
    let mut res = cube_object_xml(1, 1.0);
    for id in 2..200 {
        res.push_str(&format!(
            "<object id=\"{id}\"><components><component objectid=\"{}\"/></components></object>",
            id - 1
        ));
    }
    let build: String = (1..200).map(|id| format!("<item objectid=\"{id}\"/>")).collect();
    let bytes = tmf_package(&model_xml("millimeter", &res, &format!("<build>{build}</build>")));
    assert!(import_bytes("deep", &bytes, "3mf", &opts()).unwrap_err().to_string().contains("levels deep"));
    // Exponential instancing is refused before anything is allocated.
    let mut res = cube_object_xml(1, 1.0);
    for id in 2..30 {
        let c = format!("<component objectid=\"{}\"/>", id - 1).repeat(10);
        res.push_str(&format!("<object id=\"{id}\"><components>{c}</components></object>"));
    }
    let bytes = tmf_package(&model_xml("millimeter", &res, "<build><item objectid=\"29\"/></build>"));
    assert!(import_bytes("bomb", &bytes, "3mf", &opts()).unwrap_err().to_string().contains("million triangles"));
}

#[test]
fn a_zip_that_is_not_3mf_is_an_error() {
    let bytes = zip_with(&[("hello.txt", b"hi"), ("docs/readme.md", b"nothing to see")]);
    let err = import_bytes("archive", &bytes, "zip", &opts()).unwrap_err();
    assert!(matches!(err.root(), ImportError::Malformed { format: Format::ThreeMf, .. }));
    assert!(err.to_string().contains("not a 3MF file"), "{err}");
}

#[test]
fn write_3mf_rejects_bad_arguments() {
    let (mesh, _) = import(&cube([0.0; 3], 1.0));
    let ident = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]];
    let objs = [TmfObject { name: "a", mesh: &mesh }];
    let r = write_3mf(&objs, &[TmfItem { object: 1, transform: ident }], Cursor::new(Vec::new()));
    assert!(matches!(r, Err(ImportError::Write { .. })));
    let mut nan = ident;
    nan[3][1] = f64::NAN;
    let r = write_3mf(&objs, &[TmfItem { object: 0, transform: nan }], Cursor::new(Vec::new()));
    assert!(matches!(r, Err(ImportError::Write { .. })));
}

// ------------------------------------------------------------- repair

#[test]
fn duplicate_vertices_are_merged() {
    let (mesh, r) = import(&soup(&cube([0.0; 3], 10.0)));
    assert_eq!(mesh.vertices.len(), 8);
    assert_eq!(r.merged_vertices, 28);
    assert!(!r.repaired());
    // Vertices closer than half a nanometre land on the same lattice point.
    let mut jitter = soup(&cube([0.0; 3], 10.0));
    for (i, p) in jitter.positions.iter_mut().enumerate() {
        p[i % 3] += 2e-7 * ((i % 5) as f64 - 2.0) / 2.0;
    }
    let (mesh2, r2) = import(&jitter);
    assert_eq!(r2.merged_vertices, 28);
    assert_eq!(mesh2, mesh);
}

#[test]
fn bounding_box_minimum_moves_to_the_origin() {
    let (mesh, _) = import(&cube([-50.0, 20.0, 1000.0], 10.0));
    assert_eq!(mesh.bbox().unwrap(), ([0, 0, 0], [10_000_000; 3]));
    let (reference, _) = import(&cube([0.0; 3], 10.0));
    assert_eq!(mesh, reference);
}

#[test]
fn one_flipped_triangle_is_fixed_and_counted() {
    for which in [0usize, 5, 11] {
        let mut raw = cube([0.0; 3], 10.0);
        raw.triangles[which].swap(1, 2);
        let (mesh, r) = import(&raw);
        assert_valid(&mesh);
        assert_eq!(r.flipped_triangles, 1, "triangle {which}");
        assert_eq!(mesh.signed_volume6(), vol6_mm(10.0));
        assert!(r.repaired());
        assert!(r.summary().unwrap().contains("winding of 1"));
    }
}

#[test]
fn fully_inverted_cube_is_fixed() {
    let (mesh, r) = import(&inverted(&cube([0.0; 3], 10.0)));
    assert_valid(&mesh);
    assert_eq!(r.flipped_triangles, 12);
    assert_eq!(mesh.signed_volume6(), vol6_mm(10.0));
    assert_eq!((r.shells, r.removed_void_shells), (1, 0));
}

#[test]
fn degenerate_and_duplicate_triangles_are_removed() {
    let mut raw = cube([0.0; 3], 10.0);
    raw.triangles.push([0, 1, 2]); // duplicate of triangle 0, other winding and rotation
    raw.triangles.push([6, 4, 5]); // duplicate of triangle 2, rotated
    raw.positions.push([5.0, 0.0, 0.0]);
    raw.triangles.push([0, 8, 1]); // three collinear points
    raw.triangles.push([3, 3, 7]); // repeated index
    let (mesh, r) = import(&raw);
    assert_valid(&mesh);
    assert_eq!((r.removed_degenerate, r.removed_duplicates), (2, 2));
    assert_eq!((mesh.vertices.len(), mesh.triangles.len()), (8, 12));
    assert_eq!(r.source_triangles, 16);
    assert_eq!(r.flipped_triangles, 0);
}

#[test]
fn one_missing_triangle_is_closed() {
    for missing in 0..12 {
        let mut raw = soup(&cube([0.0; 3], 10.0));
        raw.triangles.remove(missing);
        let (mesh, r) = import(&raw);
        assert_valid(&mesh);
        assert_eq!((r.filled_holes, r.hole_triangles_added), (1, 1));
        assert_eq!(r.flipped_triangles, 0);
        assert_eq!(mesh.triangles.len(), 12);
        assert_eq!(mesh.signed_volume6(), vol6_mm(10.0));
        assert!(r.summary().unwrap().contains("closed 1 hole"));
    }
}

#[test]
fn a_hole_with_collinear_boundary_points_is_closed() {
    // The whole top face of a 4 x 4 gridded box is missing: 16 boundary
    // edges, 12 of whose vertices lie on straight sides.
    let (mesh, r) = import(&grid_box(4, 8.0, true));
    assert_valid(&mesh);
    assert_eq!((r.filled_holes, r.hole_triangles_added), (1, 14));
    assert_eq!(mesh.signed_volume6(), vol6_mm(8.0));
    assert_eq!(mesh.triangles.len(), 5 * 32 + 14);
    // Two separate holes in an otherwise complete box.
    let mut raw = grid_box(4, 8.0, false);
    raw.triangles.remove(100);
    raw.triangles.remove(3);
    let (mesh, r) = import(&raw);
    assert_valid(&mesh);
    assert_eq!((r.filled_holes, r.hole_triangles_added), (2, 2));
    assert_eq!(mesh.signed_volume6(), vol6_mm(8.0));
}

#[test]
fn a_concave_hole_is_closed_without_overlapping_triangles() {
    // A prism over an eight-pointed star, with its top cap missing. The hole
    // is a concave 16-gon; a fan from any corner would fold over itself.
    let k = 16usize;
    let ring: Vec<[f64; 2]> = (0..k)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / k as f64;
            let r = if i % 2 == 0 { 10.0 } else { 4.0 };
            [(r * a.cos() * 1e6).round() / 1e6, (r * a.sin() * 1e6).round() / 1e6]
        })
        .collect();
    let mut raw = RawMesh::default();
    for p in &ring {
        raw.positions.push([p[0], p[1], 0.0]);
        raw.positions.push([p[0], p[1], 5.0]);
    }
    raw.positions.push([0.0, 0.0, 0.0]);
    let centre = 2 * k as u32;
    for i in 0..k as u32 {
        let j = (i + 1) % k as u32;
        let (a0, a1, b0, b1) = (2 * i, 2 * i + 1, 2 * j, 2 * j + 1);
        raw.triangles.push([a0, b0, b1]);
        raw.triangles.push([a0, b1, a1]);
        raw.triangles.push([centre, b0, a0]);
    }
    let (mesh, r) = import(&raw);
    assert_valid(&mesh);
    assert_eq!((r.filled_holes, r.hole_triangles_added, r.flipped_triangles), (1, k - 2, 0));
    // Shoelace area of the star, and the perimeter, from the snapped points.
    let mut area = 0.0;
    let mut perimeter = 0.0;
    for i in 0..k {
        let (p, q) = (ring[i], ring[(i + 1) % k]);
        area += (p[0] * q[1] - q[0] * p[1]) / 2.0;
        perimeter += ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt();
    }
    assert!((mesh.volume_mm3() - area * 5.0).abs() < 1e-6);
    // The surface area is right only if no cap triangle overlaps another.
    assert!((mesh.area_mm2() - (2.0 * area + perimeter * 5.0)).abs() < 1e-6, "{}", mesh.area_mm2());
    // Every triangle of the new cap faces up.
    let top: Vec<&[u32; 3]> = mesh
        .triangles
        .iter()
        .filter(|t| t.iter().all(|&i| mesh.vertices[i as usize][2] == 5_000_000))
        .collect();
    assert_eq!(top.len(), k - 2);
    for t in top {
        let p: Vec<[i64; 3]> =
            t.iter().map(|&i| mesh.vertices[i as usize].map(|c| c as i64)).collect();
        let nz = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
        assert!(nz > 0);
    }
}

#[test]
fn a_curved_hole_is_closed() {
    // A 3 x 3 patch of quads cut out of a torus: a non-planar 12-edge loop.
    let (nu, nv) = (24usize, 12usize);
    let full = torus([0.0; 3], 10.0, 3.0, nu, nv);
    let mut raw = full.clone();
    let patch = |t: usize| {
        let (i, j) = ((t / 2) / nv, (t / 2) % nv);
        (5..8).contains(&i) && (2..5).contains(&j)
    };
    let mut t = 0;
    raw.triangles.retain(|_| {
        t += 1;
        !patch(t - 1)
    });
    assert_eq!(raw.triangles.len(), full.triangles.len() - 18);
    let (mesh, r) = import(&raw);
    assert_valid(&mesh);
    assert_eq!((r.filled_holes, r.hole_triangles_added, r.shells), (1, 10, 1));
    let (reference, _) = import(&full);
    let ratio = mesh.volume_mm3() / reference.volume_mm3();
    assert!(ratio > 0.97 && ratio < 1.0, "{ratio}");
    assert_eq!(mesh.vertices.len(), reference.vertices.len() - 4);
}

#[test]
fn point_in_solid_agrees_with_brute_force_and_geometry() {
    use crate::solid::{ray_crossing, SolidIndex};
    let wide = |m: &Mesh| -> Vec<[i64; 3]> {
        m.vertices.iter().map(|v| v.map(|c| c as i64)).collect()
    };
    // A box of 4 x 4 x 4 cells of 2 nm: rays from lattice points run exactly
    // along grid lines, through vertices and along edges.
    let (boxed, _) = import(&grid_box(4, 8e-6, false));
    assert_eq!(boxed.extent(), [8, 8, 8]);
    let verts = wide(&boxed);
    let ids: Vec<u32> = (0..boxed.triangles.len() as u32).collect();
    let index = SolidIndex::build(&verts, &boxed.triangles, &ids);
    for x in -2..=10i64 {
        for y in -2..=10i64 {
            for z in -2..=10i64 {
                let p = [x, y, z];
                let inside = p.iter().all(|&c| c > 0 && c < 8);
                let outside = p.iter().any(|c| !(0..=8).contains(c));
                let got = index.contains(&verts, &boxed.triangles, p);
                if inside {
                    assert!(got, "{p:?} is inside");
                } else if outside {
                    assert!(!got, "{p:?} is outside");
                }
            }
        }
    }
    // A torus: compare the grid with a sum over every triangle, and with the
    // analytic surface where the point is clearly on one side of it.
    let (big, small, nu, nv) = (10.0f64, 3.0f64, 40usize, 20usize);
    let (mesh, _) = import(&torus([0.0; 3], big, small, nu, nv));
    let verts = wide(&mesh);
    let ids: Vec<u32> = (0..mesh.triangles.len() as u32).collect();
    let index = SolidIndex::build(&verts, &mesh.triangles, &ids);
    let (lo, hi) = mesh.bbox().unwrap();
    let centre = [(hi[0] / 2) as f64, (hi[1] / 2) as f64, (hi[2] / 2) as f64];
    // The facets are chords of the analytic surface: across the tube they
    // cut inside it, and around the axis they sag towards the axis, which on
    // the inner half of the torus is outward. Allow for both.
    let sag = (big + small) * (1.0 - (std::f64::consts::PI / nu as f64).cos());
    let inner = small * (std::f64::consts::PI / nv as f64).cos() - sag;
    let outer = small + sag;
    let mut rng = Rng(0x5EED_0003);
    let (mut n_in, mut n_out) = (0, 0);
    for round in 0..20_000 {
        let mut p = [0i64; 3];
        for a in 0..3 {
            let span = (hi[a] - lo[a]) as usize;
            p[a] = rng.below(span + 2_000_000) as i64 - 1_000_000;
        }
        if round % 4 == 0 {
            // Aim the ray exactly at a mesh vertex.
            let v = verts[rng.below(verts.len())];
            p[1] = v[1];
            p[2] = v[2];
        }
        let got = index.contains(&verts, &mesh.triangles, p);
        let brute: i32 = mesh
            .triangles
            .iter()
            .map(|t| ray_crossing(verts[t[0] as usize], verts[t[1] as usize], verts[t[2] as usize], p))
            .sum();
        assert_eq!(got, brute != 0, "{p:?}");
        assert!(brute == 0 || brute == 1, "winding {brute} at {p:?}");
        let q = [(p[0] as f64 - centre[0]) / 1e6, (p[1] as f64 - centre[1]) / 1e6, (p[2] as f64 - centre[2]) / 1e6];
        let d = ((q[0].hypot(q[1]) - big).powi(2) + q[2] * q[2]).sqrt();
        if d < inner * 0.98 {
            assert!(got, "{p:?} is {d} mm from the tube centre");
            n_in += 1;
        } else if d > outer * 1.001 {
            assert!(!got, "{p:?} is {d} mm from the tube centre");
            n_out += 1;
        }
    }
    assert!(n_in > 1000 && n_out > 1000, "{n_in} {n_out}");
}

#[test]
fn a_large_hole_is_rejected_with_an_actionable_message() {
    let raw = grid_box(20, 20.0, true);
    let err = import_err(&raw);
    assert_eq!(
        err,
        ImportError::OpenMesh { open_edges: 80, holes: 1, largest_hole_edges: 80, max_hole_edges: 64 }
    );
    let bytes = stl_binary(&raw, b"open box");
    let text = import_bytes("part", &bytes, "stl", &opts()).unwrap_err().to_string();
    assert_eq!(
        text,
        "part.stl: the mesh has 1 hole (80 open edges); the largest has 80 edges, which is too \
         large to close safely (the limit is 64). Repair the model in CAD and re-export."
    );
    // The limit is the caller's to raise.
    let o = ImportOptions { max_hole_edges: 80, ..opts() };
    let (mesh, r) = import_raw(&raw, 1.0, &o).unwrap();
    assert_valid(&mesh);
    assert_eq!((r.filled_holes, r.hole_triangles_added), (1, 78));
    assert_eq!(mesh.signed_volume6(), vol6_mm(20.0));
    // And a limit of zero closes nothing.
    let mut one = cube([0.0; 3], 1.0);
    one.triangles.pop();
    let o = ImportOptions { max_hole_edges: 0, ..opts() };
    assert!(matches!(import_raw(&one, 1.0, &o), Err(ImportError::OpenMesh { .. })));
}

#[test]
fn a_non_manifold_edge_is_rejected() {
    let mut raw = cube([0.0; 3], 10.0);
    raw.positions.push([5.0, -5.0, -5.0]);
    raw.triangles.push([0, 1, 8]); // third triangle on edge 0-1
    let err = import_err(&raw);
    assert_eq!(err, ImportError::NonManifold { edges: 1 });
    let text = err.to_string();
    assert!(text.contains("1 non-manifold edge") && text.contains("Repair the model in CAD"), "{text}");
    // Two cubes sharing an edge: four triangles on it.
    let mut two = cube([0.0; 3], 10.0);
    append(&mut two, &cube([10.0, 10.0, 0.0], 10.0));
    assert_eq!(import_err(&two), ImportError::NonManifold { edges: 1 });
}

#[test]
fn a_boundary_that_is_not_a_simple_loop_is_rejected() {
    // Two triangles that touch at one vertex: it has four open edges.
    let raw = RawMesh {
        positions: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [-1., 0., 1.], [0., -1., 1.]],
        triangles: vec![[0, 1, 2], [0, 3, 4]],
    };
    assert_eq!(import_err(&raw), ImportError::BadBoundary { open_edges: 6 });
}

#[test]
fn a_one_sided_surface_is_rejected() {
    // The six-vertex triangulation of the projective plane: every edge is
    // shared by exactly two triangles, but there is no consistent winding.
    let raw = RawMesh {
        positions: vec![
            [0., 0., 0.], [7., 1., 0.], [2., 8., 1.], [-5., 3., 6.], [-3., -6., 4.], [4., -4., 9.],
        ],
        triangles: vec![
            [0, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 5], [0, 5, 1],
            [1, 2, 4], [2, 3, 5], [3, 4, 1], [4, 5, 2], [5, 1, 3],
        ],
    };
    assert_eq!(import_err(&raw), ImportError::NotOrientable);
}

#[test]
fn two_disjoint_cubes_are_two_shells() {
    let mut raw = cube([0.0; 3], 10.0);
    append(&mut raw, &cube([30.0, 5.0, -5.0], 4.0));
    let (mesh, r) = import(&raw);
    assert_valid(&mesh);
    assert_eq!((r.shells, r.removed_void_shells), (2, 0));
    assert_eq!(mesh.signed_volume6(), vol6_mm(10.0) + vol6_mm(4.0));
    assert!(!r.repaired());
}

#[test]
fn an_inward_wound_inner_cube_is_removed_as_a_void() {
    let mut raw = cube([0.0; 3], 20.0);
    append(&mut raw, &inverted(&cube([5.0, 6.0, 7.0], 8.0)));
    let (mesh, r) = import(&raw);
    assert_valid(&mesh);
    assert_eq!((r.shells, r.removed_void_shells), (1, 1));
    assert_eq!(r.flipped_triangles, 0, "a void's inward winding is not a winding repair");
    assert_eq!(mesh.signed_volume6(), vol6_mm(20.0));
    assert_eq!((mesh.vertices.len(), mesh.triangles.len()), (8, 12));
    assert!(r.notes[0].contains("1 inward-wound void(s) and 0 solid shell(s)"), "{:?}", r.notes);
    assert!(r.summary().unwrap().contains("filled 1 internal void"));
    // The order of the shells in the file does not matter.
    let mut raw = inverted(&cube([5.0, 6.0, 7.0], 8.0));
    append(&mut raw, &cube([0.0; 3], 20.0));
    let (mesh2, r2) = import(&raw);
    assert_eq!(mesh2.signed_volume6(), vol6_mm(20.0));
    assert_eq!((r2.shells, r2.removed_void_shells, r2.flipped_triangles), (1, 1, 0));
}

#[test]
fn an_outward_wound_inner_cube_is_removed() {
    let mut raw = cube([0.0; 3], 20.0);
    append(&mut raw, &cube([5.0, 6.0, 7.0], 8.0));
    let (mesh, r) = import(&raw);
    assert_valid(&mesh);
    assert_eq!((r.shells, r.removed_void_shells, r.flipped_triangles), (1, 1, 0));
    assert_eq!(mesh.signed_volume6(), vol6_mm(20.0));
    assert!(r.notes[0].contains("0 inward-wound void(s) and 1 solid shell(s)"), "{:?}", r.notes);
}

#[test]
fn nested_shells_are_all_removed() {
    // solid 30 > void 20 > island 10 > void 2, plus a separate cube outside.
    let mut raw = cube([0.0; 3], 30.0);
    append(&mut raw, &inverted(&cube([5.0; 3], 20.0)));
    append(&mut raw, &cube([10.0; 3], 10.0));
    append(&mut raw, &inverted(&cube([14.0; 3], 2.0)));
    append(&mut raw, &cube([40.0, 0.0, 0.0], 3.0));
    let (mesh, r) = import(&soup(&raw));
    assert_valid(&mesh);
    assert_eq!((r.shells, r.removed_void_shells, r.flipped_triangles), (2, 3, 0));
    assert_eq!(mesh.signed_volume6(), vol6_mm(30.0) + vol6_mm(3.0));
    assert!(r.notes[0].contains("2 inward-wound void(s) and 1 solid shell(s)"), "{:?}", r.notes);
}

#[test]
fn containment_is_tested_against_the_solid_not_the_bounding_box() {
    // A cube in the hole of a torus is inside its bounding box but not
    // inside its solid; a cube inside the tube is.
    let t = torus([0.0; 3], 10.0, 3.0, 32, 16);
    let mut in_hole = t.clone();
    append(&mut in_hole, &cube([-0.5; 3], 1.0));
    let (mesh, r) = import(&in_hole);
    assert_valid(&mesh);
    assert_eq!((r.shells, r.removed_void_shells), (2, 0));

    let mut in_tube = t.clone();
    append(&mut in_tube, &cube([9.5, -0.5, -0.5], 1.0));
    append(&mut in_tube, &inverted(&cube([-0.5, -10.5, -0.5], 1.0)));
    let (mesh, r) = import(&in_tube);
    assert_valid(&mesh);
    assert_eq!((r.shells, r.removed_void_shells, r.flipped_triangles), (1, 2, 0));
    let (alone, _) = import(&t);
    assert_eq!(mesh, alone);
}

#[test]
fn a_flat_mesh_is_rejected() {
    let square = RawMesh {
        positions: vec![[0., 0., 0.], [10., 0., 0.], [10., 10., 0.], [0., 10., 0.]],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
    };
    let err = import_err(&square);
    assert_eq!(err, ImportError::ZeroVolume);
    assert!(err.to_string().contains("zero or negative volume"));
    // A single triangle and a two-sided flap are no better.
    let one = RawMesh { positions: square.positions.clone(), triangles: vec![[0, 1, 2]] };
    assert!(import_raw(&one, 1.0, &opts()).is_err());
    let flap = RawMesh { positions: square.positions.clone(), triangles: vec![[0, 1, 2], [0, 2, 1]] };
    assert!(import_raw(&flap, 1.0, &opts()).is_err());
    // A flat 3 x 3 grid of quads.
    let mut sheet = grid_box(3, 9.0, false);
    sheet.triangles.truncate(18);
    sheet.positions.truncate(54);
    assert!(import_raw(&sheet, 1.0, &opts()).is_err());
}

#[test]
fn an_oversize_part_is_rejected_with_a_units_hint() {
    let err = import_err(&cube([0.0; 3], 3000.0));
    assert!(matches!(err, ImportError::TooBig { .. }));
    let text = err.to_string();
    assert!(text.contains("3000.0 x 3000.0 x 3000.0 mm"), "{text}");
    assert!(text.contains("wrong units"), "{text}");
    // 3 "millimetres" read as metres.
    assert!(matches!(
        import_raw(&cube([0.0; 3], 3.0), Unit::M.mm_per_unit(), &opts()),
        Err(ImportError::TooBig { .. })
    ));
    // Exactly at the limit is fine; far beyond any integer range is not a panic.
    assert!(import_raw(&cube([0.0; 3], 2000.0), 1.0, &opts()).is_ok());
    for huge in [1e13, 1e30, 1e300, f64::MAX] {
        let e = import_raw(&cube([0.0; 3], huge), 1.0, &opts()).unwrap_err();
        assert!(matches!(e, ImportError::TooBig { .. }), "{huge}");
        assert!(e.to_string().contains("units"));
    }
    // A part far from the origin but of ordinary size is accepted.
    let (mesh, _) = import(&cube([1.0e9, -1.0e9, 5.0e8], 10.0));
    assert_eq!(mesh.extent(), [10_000_000; 3]);
    // Too small to have any size on the lattice.
    assert_eq!(import_err(&cube([0.0; 3], 1e-10)), ImportError::ZeroSize);
    for scale in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(import_raw(&cube([0.0; 3], 1.0), scale, &opts()), Err(ImportError::BadScale));
    }
}

#[test]
fn import_is_deterministic() {
    let mut raw = torus([1.0, 2.0, 3.0], 10.0, 3.0, 24, 12);
    append(&mut raw, &inverted(&cube([9.5, 1.5, 2.5], 1.0)));
    raw.triangles.remove(17);
    raw.triangles[40].swap(0, 1);
    let bytes = stl_binary(&soup(&raw), b"t");
    let a = import_bytes("t", &bytes, "stl", &opts()).unwrap();
    let b = import_bytes("t", &bytes, "stl", &opts()).unwrap();
    assert_eq!(a.mesh_hash, b.mesh_hash);
    assert_eq!(a.source_hash, b.source_hash);
    assert_eq!(a.report, b.report);
    assert_eq!(*a.mesh, *b.mesh);
    assert_valid(&a.mesh);
    assert_eq!((a.report.filled_holes, a.report.flipped_triangles, a.report.removed_void_shells), (1, 1, 1));
}

#[test]
fn raw_from_mesh_round_trips() {
    let (mesh, _) = import(&torus([0.0; 3], 7.0, 2.0, 16, 8));
    let raw = raw_from_mesh(&mesh);
    assert_eq!(raw.positions.len(), mesh.vertices.len());
    let (again, r) = import(&raw);
    assert_eq!(again, mesh);
    assert!(!r.repaired());
    assert_eq!(r.merged_vertices, 0);
}

// ------------------------------------------------------------- bad input

#[test]
fn empty_and_unrecognised_files_are_errors() {
    for ext in ["stl", "obj", "3mf", ""] {
        let err = import_bytes("e", b"", ext, &opts()).unwrap_err();
        assert_eq!(err.root(), &ImportError::EmptyFile);
    }
    let junk = [0x8fu8, 0x12, 0xee, 0x03, 0x7a, 0xc4, 0x51, 0x00, 0x9d, 0x2b];
    for ext in ["stl", ".STL", "obj", "3mf", "", "txt"] {
        assert!(import_bytes("junk", &junk, ext, &opts()).is_err(), "ext {ext:?}");
    }
    let err = import_bytes("junk", &junk, "dwg", &opts()).unwrap_err();
    assert_eq!(err.root(), &ImportError::UnknownFormat { ext: "dwg".into() });
    assert!(err.to_string().contains("STL (binary or ASCII), OBJ and 3MF"));
    assert!(import_bytes("ws", b"  \n\t \n", "stl", &opts()).is_err());
    assert!(import_bytes("s", b"solid nothing\nendsolid nothing\n", "stl", &opts()).is_err());
    assert!(import_bytes("o", b"v 0 0 0\nv 1 0 0\nv 0 1 0\n", "obj", &opts()).is_err());
}

#[test]
fn truncated_and_lying_binary_stl_are_errors() {
    let good = stl_binary(&soup(&cube([0.0; 3], 10.0)), b"cube");
    for cut in [1usize, 10, 49, 50, 51, 300, 600, 683] {
        let err = import_bytes("t", &good[..good.len() - cut], "stl", &opts()).unwrap_err();
        assert!(err.to_string().contains("truncated"), "cut {cut}: {err}");
    }
    assert!(import_bytes("t", &good[..40], "stl", &opts()).is_err());
    // A truncated binary file whose header starts with "solid" is still
    // reported as a truncated binary file, not as bad ASCII.
    let solid = stl_binary(&soup(&cube([0.0; 3], 10.0)), b"solid made by a CAD tool");
    let err = import_bytes("t", &solid[..solid.len() - 7], "stl", &opts()).unwrap_err();
    assert!(matches!(err.root(), ImportError::Malformed { format: Format::StlBinary, .. }), "{err}");
    assert!(err.to_string().contains("truncated"), "{err}");
    // A header that declares four billion triangles in a 134-byte file.
    let mut lying = good[..134].to_vec();
    lying[80..84].copy_from_slice(&u32::MAX.to_le_bytes());
    let err = import_bytes("big", &lying, "stl", &opts()).unwrap_err();
    assert!(err.to_string().contains("4294967295 triangles"), "{err}");
    // Zero triangles.
    let mut none = vec![0u8; 84];
    none[0] = b'x';
    assert_eq!(import_bytes("z", &none, "stl", &opts()).unwrap_err().root(), &ImportError::EmptyMesh);
}

#[test]
fn nan_and_infinite_coordinates_are_errors() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut raw = soup(&cube([0.0; 3], 10.0));
        raw.positions[7][1] = bad;
        assert_eq!(import_raw(&raw, 1.0, &opts()), Err(ImportError::NonFinite));
        let bytes = stl_binary(&raw, b"nan");
        assert_eq!(import_bytes("n", &bytes, "stl", &opts()).unwrap_err().root(), &ImportError::NonFinite);
    }
    let text = stl_ascii(&cube([0.0; 3], 10.0), 1);
    for word in ["nan", "inf", "-Infinity", "1e999"] {
        let bad = text.replacen("vertex 0e0", &format!("vertex {word}"), 1);
        assert_ne!(bad, text);
        assert!(import_bytes("n", bad.as_bytes(), "stl", &opts()).is_err(), "{word}");
    }
    let obj = obj_text(&cube([0.0; 3], 10.0)).replacen("v 10 0 0", "v NaN 0 0", 1);
    assert_eq!(import_bytes("n", obj.as_bytes(), "obj", &opts()).unwrap_err().root(), &ImportError::NonFinite);
    assert!(import_bytes("n", b"solid x\nfacet\nvertex 0 0 zero\n", "stl", &opts()).is_err());
}

#[test]
fn out_of_range_indices_are_errors() {
    let base = obj_text(&cube([0.0; 3], 10.0));
    for face in ["f 1 2 9", "f 0 1 2", "f -9 1 2", "f 1 2", "f 1 2 x", "f 1 2 99999999999"] {
        let text = format!("{base}{face}\n");
        let err = import_bytes("o", text.as_bytes(), "obj", &opts()).unwrap_err();
        assert!(err.to_string().starts_with("o.obj: not a valid OBJ file: line 23:"), "{face}: {err}");
    }
    let mut raw = cube([0.0; 3], 1.0);
    raw.triangles[4][2] = 8;
    assert_eq!(import_err(&raw), ImportError::IndexOutOfRange { index: 8, vertices: 8 });
    assert_eq!(import_err(&RawMesh::default()), ImportError::EmptyMesh);
}

#[test]
fn import_file_fills_the_source() {
    let dir = std::env::temp_dir();
    let path = dir.join(format!("pn_io_test_{}_bracket.STL", std::process::id()));
    std::fs::write(&path, stl_binary(&soup(&cube([0.0; 3], 10.0)), b"cube")).unwrap();
    let part = import_file(&path, &opts());
    let _ = std::fs::remove_file(&path);
    let part = part.unwrap();
    assert_eq!(part.name, format!("pn_io_test_{}_bracket", std::process::id()));
    assert_eq!(part.source.as_deref(), Some(path.display().to_string().as_str()));
    assert_eq!(part.mesh.signed_volume6(), vol6_mm(10.0));
    assert_eq!(part.mesh_hash, part.mesh.content_hash());

    let missing = dir.join("pn_io_test_this_file_does_not_exist.stl");
    assert!(matches!(import_file(&missing, &opts()), Err(ImportError::Io { .. })));
    assert!(matches!(import_file(&dir, &opts()), Err(ImportError::Io { .. })));

    let bad = dir.join(format!("pn_io_test_{}_bad.stl", std::process::id()));
    std::fs::write(&bad, b"not an stl at all").unwrap();
    let err = import_file(&bad, &opts());
    let _ = std::fs::remove_file(&bad);
    let text = err.unwrap_err().to_string();
    assert!(text.starts_with(&format!("pn_io_test_{}_bad.stl: ", std::process::id())), "{text}");
}

// ------------------------------------------------------------- fuzz

/// Mutations per corpus; set PN_IO_FUZZ_ITERS for a longer soak.
fn fuzz_iterations(default: usize) -> usize {
    std::env::var("PN_IO_FUZZ_ITERS").ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// Import must return, without panicking, for any bytes at all.
fn import_must_not_panic(bytes: &[u8], ext: &str) -> bool {
    let result = std::panic::catch_unwind(|| {
        let a = import_bytes("fuzz", bytes, ext, &ImportOptions::default());
        let b = import_bytes("fuzz", bytes, "", &ImportOptions::default());
        if let Ok(part) = &a {
            assert_valid(&part.mesh);
        }
        a.is_ok() || b.is_ok()
    });
    match result {
        Ok(ok) => ok,
        Err(_) => panic!("import panicked on a mutated .{ext} input of {} bytes", bytes.len()),
    }
}

fn mutate(rng: &mut Rng, src: &[u8], text: bool) -> Vec<u8> {
    let mut m = src.to_vec();
    for _ in 0..1 + rng.below(3) {
        if m.is_empty() {
            break;
        }
        match rng.below(if text { 7 } else { 5 }) {
            0 => {
                // flip a few bytes
                for _ in 0..1 + rng.below(4) {
                    let i = rng.below(m.len());
                    m[i] ^= 1 << rng.below(8);
                }
            }
            1 => {
                // overwrite a short run with random bytes
                let i = rng.below(m.len());
                let n = (1 + rng.below(8)).min(m.len() - i);
                for b in &mut m[i..i + n] {
                    *b = rng.next() as u8;
                }
            }
            2 => m.truncate(rng.below(m.len())),
            3 => {
                // duplicate a chunk somewhere else
                let i = rng.below(m.len());
                let n = (1 + rng.below(200)).min(m.len() - i);
                let chunk = m[i..i + n].to_vec();
                let at = rng.below(m.len() + 1);
                m.splice(at..at, chunk);
            }
            4 => {
                // delete a chunk
                let i = rng.below(m.len());
                let n = (1 + rng.below(100)).min(m.len() - i);
                m.drain(i..i + n);
            }
            5 => {
                // change a digit, keeping the text well formed
                let digits: Vec<usize> =
                    (0..m.len()).filter(|&i| m[i].is_ascii_digit()).collect();
                if !digits.is_empty() {
                    let i = digits[rng.below(digits.len())];
                    m[i] = b'0' + rng.below(10) as u8;
                }
            }
            _ => {
                // insert a troublesome token
                let tokens: [&[u8]; 10] =
                    [b"-", b"e99", b"nan", b"/", b"<", b"\"", b" 1e308 ", b"\n", b"-1", b"0"];
                let at = rng.below(m.len() + 1);
                m.splice(at..at, tokens[rng.below(tokens.len())].iter().copied());
            }
        }
    }
    m
}

#[test]
fn mutated_files_never_panic() {
    let cube10 = cube([0.0; 3], 10.0);
    let mut two = torus([0.0; 3], 6.0, 2.0, 8, 6);
    append(&mut two, &inverted(&cube([5.5, -0.5, -0.5], 1.0)));
    let (mesh, _) = import(&cube10);
    let turn = [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [30.0, 0.0, 0.5]];
    let ident = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]];
    let mut tmf = Cursor::new(Vec::new());
    write_3mf(
        &[TmfObject { name: "cube", mesh: &mesh }],
        &[TmfItem { object: 0, transform: ident }, TmfItem { object: 0, transform: turn }],
        &mut tmf,
    )
    .unwrap();
    let tmf = tmf.into_inner();
    let model = model_xml(
        "millimeter",
        &format!(
            "{}<object id=\"2\"><components><component objectid=\"1\" transform=\"1 0 0 0 1 0 0 0 1 3 0 0\"/></components></object>",
            cube_object_xml(1, 2.0)
        ),
        "<build><item objectid=\"1\"/><item objectid=\"2\"/></build>",
    );

    let corpora: Vec<(&str, Vec<u8>, bool)> = vec![
        ("stl", stl_binary(&soup(&two), b"binary"), false),
        ("stl", stl_ascii(&two, 2).into_bytes(), true),
        ("obj", obj_text(&two).into_bytes(), true),
        ("3mf", tmf, false),
    ];
    let iterations = fuzz_iterations(300);
    let mut rng = Rng(0x5EED_0001);
    let mut accepted = 0usize;
    for (ext, src, text) in &corpora {
        assert!(import_must_not_panic(src, ext), "the unmutated .{ext} file must import");
        for _ in 0..iterations {
            let m = mutate(&mut rng, src, *text);
            accepted += import_must_not_panic(&m, ext) as usize;
        }
    }
    // The 3MF model XML is mutated before zipping, so the XML and flattening
    // code sees damaged input too (a damaged zip mostly fails its checksum).
    assert!(import_must_not_panic(&tmf_package(&model), "3mf"));
    for _ in 0..iterations {
        let m = mutate(&mut rng, model.as_bytes(), true);
        let pkg = zip_with(&[("_rels/.rels", RELS.as_bytes()), ("3D/3dmodel.model", &m)]);
        accepted += import_must_not_panic(&pkg, "3mf") as usize;
    }
    // Some mutations are harmless; make sure the loop is not rejecting everything.
    eprintln!("mutated files accepted: {accepted} of {}", iterations * 5);
    assert!(accepted > 20, "only {accepted} mutated files were accepted");
}

#[test]
fn random_triangle_soups_never_panic_and_accepted_meshes_are_valid() {
    let mut rng = Rng(0x5EED_0002);
    let mut accepted = 0usize;
    let rounds = fuzz_iterations(300) * 10;
    for round in 0..rounds {
        let raw = if round % 3 == 0 {
            // Random triangles over a handful of lattice points: every kind
            // of bad topology turns up.
            let nv = 4 + rng.below(6);
            let positions: Vec<[f64; 3]> = (0..nv)
                .map(|_| [rng.below(3) as f64, rng.below(3) as f64, rng.below(3) as f64])
                .collect();
            let nt = 1 + rng.below(14);
            let triangles =
                (0..nt).map(|_| [rng.below(nv) as u32, rng.below(nv) as u32, rng.below(nv) as u32]).collect();
            RawMesh { positions, triangles }
        } else {
            // A good mesh, damaged: triangles removed, flipped, duplicated,
            // vertices nudged onto each other.
            let mut raw = match rng.below(4) {
                0 => cube([0.0; 3], 4.0),
                1 => grid_box(3, 6.0, rng.below(2) == 0),
                2 => torus([0.0; 3], 5.0, 2.0, 6 + rng.below(4), 4 + rng.below(4)),
                _ => {
                    let mut r = cube([0.0; 3], 9.0);
                    let inner = cube([2.0 + rng.below(6) as f64, 3.0, 3.0], 2.0);
                    append(&mut r, &if rng.below(2) == 0 { inverted(&inner) } else { inner });
                    r
                }
            };
            for _ in 0..rng.below(5) {
                let nt = raw.triangles.len();
                match rng.below(5) {
                    0 => {
                        raw.triangles.remove(rng.below(nt));
                    }
                    1 => raw.triangles[rng.below(nt)].swap(1, 2),
                    2 => {
                        let t = raw.triangles[rng.below(nt)];
                        raw.triangles.push(t);
                    }
                    3 => {
                        let np = raw.positions.len();
                        raw.positions[rng.below(np)] = raw.positions[rng.below(np)];
                    }
                    _ => {
                        let np = raw.positions.len() as u32;
                        raw.triangles[rng.below(nt)][rng.below(3)] = rng.below(np as usize) as u32;
                    }
                }
            }
            raw
        };
        let result = std::panic::catch_unwind(|| import_raw(&raw, 1.0, &ImportOptions::default()));
        let Ok(result) = result else {
            panic!("import_raw panicked in round {round}: {raw:?}");
        };
        if let Ok((mesh, report)) = result {
            assert_valid(&mesh);
            assert!(report.shells >= 1);
            // Importing the result again changes nothing.
            let (again, r2) = import(&raw_from_mesh(&mesh));
            assert_eq!(again, mesh, "round {round}");
            assert!(!r2.repaired(), "round {round}: {r2:?}");
            accepted += 1;
        }
    }
    eprintln!("random soups accepted: {accepted} of {rounds}");
    assert!(accepted > rounds / 10, "only {accepted} soups were accepted");
}
