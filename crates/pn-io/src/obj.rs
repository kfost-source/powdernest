//! Wavefront OBJ reading. Only `v` and `f` are used; every object and group
//! in the file is merged into one part.

use crate::{Format, ImportError};
use pn_model::RawMesh;

pub(crate) fn read(bytes: &[u8]) -> Result<RawMesh, ImportError> {
    let bad = |line: usize, m: String| {
        ImportError::malformed(Format::Obj, format!("line {line}: {m}. Export the part again."))
    };
    let too_many = || {
        ImportError::unsupported(
            "the file has more vertices than this importer can index. Export the part with a \
             coarser mesh.",
        )
    };
    let mut positions: Vec<[f64; 3]> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    // Line of the face with the largest absolute index, for the error message.
    let mut max_index: u32 = 0;
    let mut max_index_line = 0usize;
    let mut poly: Vec<u32> = Vec::new();
    let mut joined: Vec<u8> = Vec::new();

    for (ln, raw_line) in bytes.split(|&c| c == b'\n').enumerate() {
        let line_no = ln + 1;
        let mut line = raw_line;
        if let Some(i) = line.iter().position(|&c| c == b'#') {
            line = &line[..i];
        }
        while let Some((last, rest)) = line.split_last() {
            if last.is_ascii_whitespace() {
                line = rest;
            } else {
                break;
            }
        }
        // A trailing backslash continues the statement on the next line.
        if let Some(rest) = line.strip_suffix(b"\\") {
            joined.extend_from_slice(rest);
            joined.push(b' ');
            continue;
        }
        let full: &[u8] = if joined.is_empty() {
            line
        } else {
            joined.extend_from_slice(line);
            &joined
        };
        let mut toks = full.split(|c| c.is_ascii_whitespace()).filter(|t| !t.is_empty());
        match toks.next() {
            Some(b"v") => {
                let mut p = [0.0f64; 3];
                for slot in p.iter_mut() {
                    let Some(t) = toks.next() else {
                        return Err(bad(line_no, "a vertex has fewer than three coordinates".into()));
                    };
                    let Ok(v) = std::str::from_utf8(t).unwrap_or("?").parse::<f64>() else {
                        return Err(bad(line_no, "a vertex coordinate is not a number".into()));
                    };
                    if !v.is_finite() {
                        return Err(ImportError::NonFinite);
                    }
                    *slot = v;
                }
                if positions.len() >= u32::MAX as usize - 1 {
                    return Err(too_many());
                }
                positions.push(p);
            }
            Some(b"f") => {
                poly.clear();
                for tok in toks {
                    let first = tok.split(|&c| c == b'/').next().unwrap_or(tok);
                    let idx: Option<i64> =
                        std::str::from_utf8(first).ok().and_then(|s| s.parse().ok());
                    let Some(idx) = idx else {
                        return Err(bad(line_no, "a face index is not a whole number".into()));
                    };
                    let count = positions.len() as i64;
                    let zero_based = if idx > 0 {
                        idx - 1
                    } else if idx < 0 {
                        count + idx
                    } else {
                        return Err(bad(line_no, "a face uses vertex index 0 (indices start at 1)".into()));
                    };
                    if zero_based < 0 {
                        return Err(bad(
                            line_no,
                            format!(
                                "a face refers to vertex {idx} but only {count} vertices have been \
                                 defined at that point"
                            ),
                        ));
                    }
                    if zero_based >= u32::MAX as i64 {
                        return Err(bad(
                            line_no,
                            format!("a face refers to vertex {idx}, which does not exist"),
                        ));
                    }
                    let z = zero_based as u32;
                    if z >= max_index {
                        max_index = z;
                        max_index_line = line_no;
                    }
                    poly.push(z);
                }
                if poly.len() < 3 {
                    return Err(bad(line_no, "a face has fewer than three vertices".into()));
                }
                for i in 1..poly.len() - 1 {
                    triangles.push([poly[0], poly[i], poly[i + 1]]);
                }
            }
            _ => {}
        }
        joined.clear();
    }

    if triangles.is_empty() {
        return Err(ImportError::malformed(
            Format::Obj,
            "the file has no faces. Export the part again as a mesh.",
        ));
    }
    // Positive indices may legally refer only to vertices already defined, but
    // files that list faces first exist, so the range is checked at the end.
    if max_index as usize >= positions.len() {
        return Err(bad(
            max_index_line,
            format!(
                "a face refers to vertex {} but the file has only {} vertices",
                max_index as u64 + 1,
                positions.len()
            ),
        ));
    }
    Ok(RawMesh { positions, triangles })
}
