use std::io::{self, Read, Write};

// Decide what to print for ONE line (already cut at CRLF, CRLF not included).
// Return "OK <method> <target> <version>", "400", "501" or "505".
fn judge(line: &[u8]) -> String {
    // TODO 1: a CR or LF left inside the line means it was not terminated by CRLF -> "400".
    if line.contains(&b'\r') || line.contains(&b'\n') {
        return "400".to_string();
    }
    // TODO 2: exactly three non-empty fields separated by single spaces -> else "400".
    let requests = line.split(|&b| b == b' ').collect::<Vec<&[u8]>>();
    if requests.len() != 3 || requests.iter().any(|req| req.is_empty()) {
        return "400".to_string();
    }

    let (method, path, version) = (requests[0], requests[1], requests[2]);

    // TODO 3: method only A-Z; target starts with '/' (or is "*" for OPTIONS) and every byte
    //         is 0x21..0x7e; version is HTTP/<digit>.<digit>  -> any failure is "400".
    if !method.iter().all(|m| m.is_ascii_uppercase()) {
        return "400".to_string();
    }

    let valid_path_chars = path.iter().all(|&p| (0x21..=0x7e).contains(&p));
    let valid_path_prefix = path.starts_with(b"/") || (method == b"OPTIONS" && path == b"*");
    if !valid_path_chars || !valid_path_prefix {
        return "400".to_string();
    }

    let valid_version = version.len() == 8
        && version.starts_with(b"HTTP/")
        && version[5].is_ascii_digit()
        && version[6] == b'.'
        && version[7].is_ascii_digit();
    if !valid_version {
        return "400".to_string();
    }
    // TODO 4: method not in GET HEAD POST PUT DELETE OPTIONS PATCH -> "501".
    let allowed_methods: &[&[u8]] = &[
        b"GET", b"HEAD", b"POST", b"PUT", b"DELETE", b"OPTIONS", b"PATCH",
    ];

    if !allowed_methods.contains(&method) {
        return "501".to_string();
    }

    // TODO 5: version not HTTP/1.0 or HTTP/1.1 -> "505".
    if version != b"HTTP/1.0" && version != b"HTTP/1.1" {
        return "505".to_string();
    }

    format!(
        "OK {} {} {}",
        str::from_utf8(method).unwrap(),
        str::from_utf8(path).unwrap(),
        str::from_utf8(version).unwrap()
    )
}

fn main() {
    // Read raw bytes: Vec<u8>, never a String, so nothing rewrites \r\n.
    let mut data = Vec::new();
    io::stdin().read_to_end(&mut data).unwrap();
    let mut out = String::new();
    let mut start = 0;
    let mut i = 0;
    while i + 1 < data.len() {
        if data[i] == b'\r' && data[i + 1] == b'\n' {
            out.push_str(&judge(&data[start..i]));
            out.push('\n');
            i += 2;
            start = i;
        } else {
            i += 1;
        }
    }
    if start < data.len() {
        out.push_str("400\n"); // an unterminated fragment is a 400
    }
    io::stdout().write_all(out.as_bytes()).unwrap();
}
