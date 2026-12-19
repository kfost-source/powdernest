//! STL reading (binary and ASCII) and binary STL writing.

use crate::{Format, ImportError};
use pn_model::{Mesh, RawMesh};
use std::io::{self, Write};

const HEADER: usize = 80;
const RECORD: usize = 50;

/// Parse a decimal number; `None` for anything that is not a finite number.
pub(crate) fn parse_f64(tok: &[u8]) -> Option<f64> {
    let v: f64 = std::str::from_utf8(tok).ok()?.trim().parse().ok()?;
    v.is_finite().then_some(v)
}

fn declared_count(bytes: &[u8]) -> Option<u32> {
    let b = bytes.get(HEADER..HEADER + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn expected_len(count: u32) -> u64 {
    (HEADER + 4) as u64 + RECORD as u64 * count as u64
}

/// True if the length is exactly what the binary header's count implies.
pub(crate) fn binary_size_matches(bytes: &[u8]) -> bool {
    declared_count(bytes).is_some_and(|n| expected_len(n) == bytes.len() as u64)
}

pub(crate) fn read_binary(bytes: &[u8]) -> Result<RawMesh, ImportError> {
    let bad = |m: String| ImportError::malformed(Format::StlBinary, m);
    let Some(count) = declared_count(bytes) else {
        return Err(bad(format!(
            "the file is only {} bytes; a binary STL has at least 84. The file is truncated or \
             is not an STL. Export the part again.",
            bytes.len()
        )));
    };
    let expected = expected_len(count);
    if expected != bytes.len() as u64 {
        return Err(bad(format!(
            "the header declares {count} triangles ({expected} bytes) but the file is {} bytes. \
             The file is truncated or corrupt. Export the part again.",
            bytes.len()
        )));
    }
    if count == 0 {
        return Err(ImportError::EmptyMesh);
    }
    if count > u32::MAX / 3 {
        return Err(ImportError::unsupported(format!(
            "the file has {count} triangles, more than this importer can index. Export the part \
             with a coarser mesh."
        )));
    }
    // `count` is now known to match the real input length, so these
    // allocations are bounded by the size of the file.
    let n = count as usize;
    let mut positions = Vec::with_capacity(n * 3);
    let mut triangles = Vec::with_capacity(n);
    for (t, rec) in bytes[HEADER + 4..].as_chunks::<RECORD>().0.iter().enumerate() {
        for k in 0..3 {
            let mut p = [0.0f64; 3];
            for (a, slot) in p.iter_mut().enumerate() {
                let o = 12 + k * 12 + a * 4;
                let v = f32::from_le_bytes([rec[o], rec[o + 1], rec[o + 2], rec[o + 3]]);
                if !v.is_finite() {
                    return Err(ImportError::NonFinite);
                }
                *slot = v as f64;
            }
            positions.push(p);
        }
        let b = (t * 3) as u32;
        triangles.push([b, b + 1, b + 2]);
    }
    Ok(RawMesh { positions, triangles })
}

pub(crate) fn read_ascii(bytes: &[u8]) -> Result<RawMesh, ImportError> {
    let bad = |line: usize, m: &str| {
        ImportError::malformed(Format::StlAscii, format!("line {line}: {m}. Export the part again."))
    };
    let mut positions: Vec<[f64; 3]> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    let mut in_facet = 0usize; // vertices seen in the current facet
    let mut facet_open = false;
    let mut last_line = 0usize;
    for (ln, outer) in bytes.split(|&c| c == b'\n').enumerate() {
        let line_no = ln + 1;
        last_line = line_no;
        for line in outer.split(|&c| c == b'\r') {
            let mut toks = line.split(|c| c.is_ascii_whitespace()).filter(|t| !t.is_empty());
            while let Some(tok) = toks.next() {
                if tok.eq_ignore_ascii_case(b"solid") || tok.eq_ignore_ascii_case(b"endsolid") {
                    // The rest of the line is a free-form name.
                    break;
                } else if tok.eq_ignore_ascii_case(b"facet") {
                    if facet_open {
                        return Err(bad(line_no, "a facet starts before the previous one ended"));
                    }
                    facet_open = true;
                    in_facet = 0;
                } else if tok.eq_ignore_ascii_case(b"vertex") {
                    if in_facet == 3 {
                        return Err(bad(line_no, "a facet has more than three vertices"));
                    }
                    let mut p = [0.0f64; 3];
                    for slot in p.iter_mut() {
                        let Some(t) = toks.next() else {
                            return Err(bad(line_no, "a vertex has fewer than three coordinates"));
                        };
                        let Ok(text) = std::str::from_utf8(t) else {
                            return Err(bad(line_no, "a vertex coordinate is not a number"));
                        };
                        let Ok(v) = text.parse::<f64>() else {
                            return Err(bad(line_no, "a vertex coordinate is not a number"));
                        };
                        if !v.is_finite() {
                            return Err(ImportError::NonFinite);
                        }
                        *slot = v;
                    }
                    if positions.len() >= u32::MAX as usize - 3 {
                        return Err(ImportError::unsupported(
                            "the file has more vertices than this importer can index. Export the \
                             part with a coarser mesh.",
                        ));
                    }
                    positions.push(p);
                    in_facet += 1;
                    facet_open = true;
                } else if tok.eq_ignore_ascii_case(b"endfacet") {
                    if in_facet != 3 {
                        return Err(bad(line_no, "a facet does not have exactly three vertices"));
                    }
                    let b = (positions.len() - 3) as u32;
                    triangles.push([b, b + 1, b + 2]);
                    in_facet = 0;
                    facet_open = false;
                }
                // "normal", "outer", "loop", "endloop" and stray numbers are ignored.
            }
        }
    }
    if facet_open {
        return Err(bad(last_line, "the file ends in the middle of a facet (it is truncated)"));
    }
    if triangles.is_empty() {
        return Err(ImportError::malformed(
            Format::StlAscii,
            "no facets were found. The file is truncated, empty, or not an STL. Export the part \
             again.",
        ));
    }
    Ok(RawMesh { positions, triangles })
}

/// Write `mesh` as binary STL with coordinates in millimetres.
pub fn write_stl_binary(mesh: &Mesh, w: &mut dyn Write) -> io::Result<()> {
    let invalid = |m: &str| io::Error::new(io::ErrorKind::InvalidInput, m.to_string());
    let count = u32::try_from(mesh.triangles.len())
        .map_err(|_| invalid("too many triangles for a binary STL"))?;
    let mut header = [0u8; HEADER];
    let tag = b"PowderNest binary STL, units: mm";
    header[..tag.len()].copy_from_slice(tag);
    w.write_all(&header)?;
    w.write_all(&count.to_le_bytes())?;
    let mm = |v: &[i32; 3]| [v[0] as f64 / 1e6, v[1] as f64 / 1e6, v[2] as f64 / 1e6];
    let mut buf: Vec<u8> = Vec::with_capacity(RECORD * 1024);
    for t in &mesh.triangles {
        let mut p = [[0.0f64; 3]; 3];
        for k in 0..3 {
            let v = mesh
                .vertices
                .get(t[k] as usize)
                .ok_or_else(|| invalid("a triangle refers to a vertex that does not exist"))?;
            p[k] = mm(v);
        }
        let u = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
        let v = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
        let mut n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if len > 0.0 && len.is_finite() {
            n = [n[0] / len, n[1] / len, n[2] / len];
        } else {
            n = [0.0; 3];
        }
        for c in n {
            buf.extend_from_slice(&(c as f32).to_le_bytes());
        }
        for q in p {
            for c in q {
                buf.extend_from_slice(&(c as f32).to_le_bytes());
            }
        }
        buf.extend_from_slice(&[0, 0]);
        if buf.len() >= RECORD * 1024 {
            w.write_all(&buf)?;
            buf.clear();
        }
    }
    w.write_all(&buf)?;
    w.flush()
}
