use std::io::{self, Read, Write};

// True if c may appear in a header NAME (RFC 9110 "token").
fn is_token(c: u8) -> bool {
    c.is_ascii_digit()
        || c.is_ascii_uppercase()
        || c.is_ascii_lowercase()
        || b"!#$%&'*+-.^_`|~".contains(&c)
}

// Index of the next CR LF at or after `from`.
fn find_crlf(data: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i + 1 < data.len() {
        if data[i] == b'\r' && data[i + 1] == b'\n' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn trim_header_value(text: &[u8]) -> &[u8] {
    let start = text
        .iter()
        .position(|&b| b != b' ' && b != b'\t')
        .unwrap_or(text.len());
    let end = text
        .iter()
        .rposition(|&b| b != b' ' && b != b'\t')
        .map_or(start, |p| p + 1);
    &text[start..end]
}

// data is the whole input as raw bytes. Return the text to print (without the final newline).
fn parse_headers(data: &[u8]) -> Vec<u8> {
    // Distinct headers in order of first appearance: (lowercase name, combined value, count).
    let mut hs: Vec<(Vec<u8>, Vec<u8>, u32)> = Vec::new();
    let mut pos = 0;
    loop {
        let end = match find_crlf(data, pos) {
            Some(e) => e,
            None => return b"400 incomplete".to_vec(), // ended before the empty line
        };
        let line = &data[pos..end];
        pos = end + 2;
        if line.is_empty() {
            break; // the empty line: everything after it is not ours
        }
        // TODO 1: CR or LF inside the line -> "400 line-ending"
        if line.contains(&b'\r') || line.contains(&b'\n') {
            return b"400 line-ending".to_vec();
        }
        // TODO 2: line starts with space or tab -> "400 fold"
        if line.starts_with(b" ") || line.starts_with(b"\t") {
            return b"400 fold".to_vec();
        }
        // TODO 3: no colon -> "400 no-colon"
        let colon = match line.iter().position(|&b| b == b':') {
            Some(idx) => idx,
            None => return b"400 no-colon".to_vec(),
        };

        // TODO 4: split at the FIRST colon; empty name or a byte failing is_token -> "400 bad-name"
        let name = &line[..colon];
        let raw_value = &line[colon + 1..];
        if name.is_empty() || !name.iter().all(|&n| is_token(n)) {
            return b"400 bad-name".to_vec();
        }
        // TODO 5: lowercase the name, trim spaces and tabs from both ends of the value, and
        //         record it in hs (join repeated names with ", " in the order received)
        let lower_name = name.to_ascii_lowercase();
        let val = trim_header_value(raw_value);
        if let Some(existing) = hs.iter_mut().find(|(n, _, _)| n == &lower_name) {
            existing.1.extend_from_slice(b", ");
            existing.1.extend_from_slice(val);
            existing.2 += 1;
        } else {
            hs.push((lower_name, val.to_vec(), 1));
        }
    }
    // TODO 6: "host" must have appeared exactly once, otherwise "400 host"
    let valid_host = hs
        .iter()
        .find(|(n, _, _)| n == b"host")
        .is_some_and(|(_, _, count)| *count == 1);
    if !valid_host {
        return b"400 host".to_vec();
    }

    // TODO 7: one line per header: "name: value", or just "name:" when the value is empty
    let mut out = Vec::new();
    for (line_index, (name, value, _)) in hs.iter().enumerate() {
        if line_index > 0 {
            out.push(b'\n');
        }

        out.extend_from_slice(name);
        out.push(b':');
        if !value.is_empty() {
            out.push(b' ');
            out.extend_from_slice(value);
        }
    }

    out
}

fn main() {
    // Read raw bytes into a Vec<u8>, never a String, so nothing rewrites \r\n.
    let mut data = Vec::new();
    io::stdin().read_to_end(&mut data).unwrap();
    let mut out = parse_headers(&data);
    out.push(b'\n');
    io::stdout().write_all(&out).unwrap();
}
