use std::{
    fmt::format,
    io::{self, Read, Write},
    os::linux::raw::stat,
};

const REASONS: [(u32, &str); 26] = [
    (101, "Switching Protocols"),
    (200, "OK"),
    (201, "Created"),
    (204, "No Content"),
    (206, "Partial Content"),
    (301, "Moved Permanently"),
    (302, "Found"),
    (304, "Not Modified"),
    (400, "Bad Request"),
    (401, "Unauthorized"),
    (403, "Forbidden"),
    (404, "Not Found"),
    (405, "Method Not Allowed"),
    (408, "Request Timeout"),
    (411, "Length Required"),
    (412, "Precondition Failed"),
    (413, "Content Too Large"),
    (414, "URI Too Long"),
    (415, "Unsupported Media Type"),
    (416, "Range Not Satisfiable"),
    (426, "Upgrade Required"),
    (431, "Request Header Fields Too Large"),
    (500, "Internal Server Error"),
    (501, "Not Implemented"),
    (503, "Service Unavailable"),
    (505, "HTTP Version Not Supported"),
];

// Reason phrase for a status code, "Unknown" if it is not in the table.
fn reason(code: u32) -> &'static str {
    for &(c, t) in REASONS.iter() {
        if c == code {
            return t;
        }
    }
    "Unknown"
}

// Index of the next LF at or after `from`, or b.len() if there is none.
fn find_lf(b: &[u8], from: usize) -> usize {
    let mut i = from;
    while i < b.len() {
        if b[i] == b'\n' {
            return i;
        }
        i += 1;
    }
    b.len()
}

fn main() {
    // Read raw bytes into a Vec<u8>, never a String, so nothing rewrites \r\n.
    let mut data = Vec::new();
    io::stdin().read_to_end(&mut data).unwrap();

    // Parse the handler spec: "METHOD STATUS", header lines, an empty line, then the body.
    let nl = find_lf(&data, 0);
    let first = String::from_utf8_lossy(&data[..nl]).to_string();
    let mut it = first.split(' ');
    let method = it.next().unwrap_or("").to_string();
    let status: u32 = it.next().unwrap_or("0").parse().unwrap_or(0);
    let mut pos = if nl < data.len() { nl + 1 } else { data.len() };

    let mut headers: Vec<&[u8]> = Vec::new(); // the handler's header lines, in order
    loop {
        let e = find_lf(&data, pos);
        let line = &data[pos..e];
        pos = if e < data.len() { e + 1 } else { data.len() };
        if line.is_empty() {
            break;
        }
        headers.push(line);
    }
    let body = &data[pos..]; // everything after the empty line; body.len() counts bytes

    let mut output: Vec<u8> = Vec::new();

    output.extend_from_slice(format!("HTTP/1.1 {} {}\r\n", status, reason(status)).as_bytes());
    // TODO 1: skip every handler header named Content-Length (any letter case)
    for &h in &headers {
        let is_content_length = if let Some(colon) = h.iter().position(|&b| b == b':') {
            h[..colon].eq_ignore_ascii_case(b"content-length")
        } else {
            false
        };

        if !is_content_length {
            output.extend_from_slice(h);
            output.extend_from_slice(b"\r\n");
        }
    }
    // TODO 2: 1xx, 204 and 304 send no Content-Length and no body
    let is_status_without_body = (100..200).contains(&status) || status == 204 || status == 304;
    // TODO 3: otherwise add "Content-Length: <body.len()>" after the other headers
    if !is_status_without_body {
        output.extend_from_slice(format!("Content-Length: {}\r\n", body.len()).as_bytes());
    }
    // TODO 4: every line ends with \r\n; an empty line (\r\n) ends the headers
    output.extend_from_slice(b"\r\n");
    // TODO 5: append the body, except for HEAD
    if !is_status_without_body && method != "HEAD" {
        output.extend_from_slice(body);
    }

    io::stdout().write_all(output.as_slice()).unwrap();
}
