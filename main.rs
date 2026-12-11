use std::io::{self, Read, Write};

// Decide what to print for ONE line (already cut at CRLF, CRLF not included).
// Return "OK <method> <target> <version>", "400", "501" or "505".
fn judge(line: &[u8]) -> String {
    // TODO 1: a CR or LF left inside the line means it was not terminated by CRLF -> "400".
    // TODO 2: exactly three non-empty fields separated by single spaces -> else "400".
    // TODO 3: method only A-Z; target starts with '/' (or is "*" for OPTIONS) and every byte
    //         is 0x21..0x7e; version is HTTP/<digit>.<digit>  -> any failure is "400".
    // TODO 4: method not in GET HEAD POST PUT DELETE OPTIONS PATCH -> "501".
    // TODO 5: version not HTTP/1.0 or HTTP/1.1 -> "505".
    format!("OK {}", String::from_utf8_lossy(line))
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
