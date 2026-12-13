pub mod requests;
pub mod utils;

use std::io::{self, Read, Write};

use crate::requests::parse_request_body;

fn main() {
    // Read raw bytes into a Vec<u8>, never a String, so nothing rewrites \r\n.
    // let mut data = Vec::new();
    // io::stdin().read_to_end(&mut data).unwrap();
    // let mut out = parse_headers(&data);
    // out.push(b'\n');
    // io::stdout().write_all(&out).unwrap();
    // parse_request_body( b"Host: a.test\r\nContent-Type: application/json\r\nContent-Length: 26\r\n\r\n{\"title\":\"hello\",\"id\":123}");
    let mut data = Vec::new();
    io::stdin().read_to_end(&mut data).unwrap();
    let out = parse_request_body(&data) + "\n";
    io::stdout().write_all(out.as_bytes()).unwrap();
}
