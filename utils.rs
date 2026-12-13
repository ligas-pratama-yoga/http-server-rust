pub fn trim_header_value(text: &[u8]) -> &[u8] {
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

pub fn is_token(c: u8) -> bool {
    c.is_ascii_digit()
        || c.is_ascii_uppercase()
        || c.is_ascii_lowercase()
        || b"!#$%&'*+-.^_`|~".contains(&c)
}

pub fn generate_headers_as_vec(hs: Vec<(Vec<u8>, Vec<u8>, u32)>) -> Vec<u8> {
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

pub fn find_crlf(data: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i + 1 < data.len() {
        if data[i] == b'\r' && data[i + 1] == b'\n' {
            return Some(i);
        }
        i += 1;
    }
    None
}

pub fn hexval(s: &[u8]) -> Option<usize> {
    if s.is_empty() || s.len() > 8 {
        return None;
    }
    let mut v: usize = 0;
    for &c in s {
        let d = if c.is_ascii_digit() {
            (c - b'0') as usize
        } else if (b'a'..=b'f').contains(&c) {
            (c - b'a') as usize + 10
        } else if (b'A'..=b'F').contains(&c) {
            (c - b'A') as usize + 10
        } else {
            return None;
        };
        v = v * 16 + d;
    }
    Some(v)
}

// Escape for the body line: \ \r \n \t and non-printing bytes as \xNN.
pub fn esc(s: &[u8]) -> String {
    let mut out = String::new();
    for &c in s {
        if c == b'\\' {
            out.push_str("\\\\");
        } else if c == b'\r' {
            out.push_str("\\r");
        } else if c == b'\n' {
            out.push_str("\\n");
        } else if c == b'\t' {
            out.push_str("\\t");
        } else if !(0x20..=0x7e).contains(&c) {
            out.push_str(&format!("\\x{:02x}", c));
        } else {
            out.push(c as char);
        }
    }
    out
}
