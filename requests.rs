use std::borrow::Cow;
use std::collections::HashMap;
use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::str::FromStr;
// use std::io::Read;

use crate::utils::{esc, find_crlf, generate_headers_as_vec, trim_header_value};
use crate::utils::{hexval, is_token};

// TODO: Rewrite all, so i can call decode function only

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    Both,
    Truncated,
    Incomplete,
    LineEnding,
    BadName,
    BadEncoding,
    BadChunk,
    BadLength,
    NoColon,
    Host,
    UnsupportedVersion,
    UnsupportedMethod(String),
    BadRequest(String),
}

impl ParseError {
    pub fn is_incomplete(&self) -> bool {
        matches!(self, Self::Incomplete | Self::Truncated)
    }

    pub fn status_code(&self) -> u16 {
        match self {
            Self::BadEncoding | Self::UnsupportedMethod(_) => 501,
            Self::UnsupportedVersion => 505,
            _ => 400,
        }
    }

    pub fn as_str(&self) -> Cow<'_, str> {
        match self {
            ParseError::Both => Cow::Borrowed("both Content-Length and Transfer-Encoding present"),
            ParseError::Truncated => Cow::Borrowed("body truncated"),
            ParseError::Incomplete => Cow::Borrowed("incomplete headers"),
            ParseError::LineEnding => Cow::Borrowed("invalid line ending(expected CLRL"),
            ParseError::BadName => Cow::Borrowed("invalid header field name"),
            ParseError::BadEncoding => Cow::Borrowed("unsupported or invalid Transfer-Encoding"),
            ParseError::BadChunk => Cow::Borrowed("malformed chunked encoding"),
            ParseError::BadLength => Cow::Borrowed("invalid Content-Length"),
            ParseError::NoColon => Cow::Borrowed("header missing colon"),
            ParseError::Host => Cow::Borrowed("missing or invalid Host header"),
            ParseError::UnsupportedMethod(method) => {
                Cow::Owned(format!("unsupported method {}", method))
            }
            ParseError::UnsupportedVersion => Cow::Borrowed("unsupported HTTP version"),
            ParseError::BadRequest(msg) => Cow::Borrowed(msg.as_str()),
        }
    }
}

impl Display for ParseError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.status_code(), self.as_str())
    }
}

impl Error for ParseError {}

#[derive(Debug)]
pub struct RequestLine {
    pub method: String,
    pub target: String,
    pub version: String,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Method {
    GET,
    POST,
    PATCH,
    PUT,
    DELETE,
    HEAD,
    OPTIONS,
}

impl FromStr for Method {
    type Err = ParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "GET" => Ok(Self::GET),
            "HEAD" => Ok(Self::HEAD),
            "POST" => Ok(Self::POST),
            "PATCH" => Ok(Self::PATCH),
            "PUT" => Ok(Self::PUT),
            "DELETE" => Ok(Self::DELETE),
            "OPTIONS" => Ok(Self::OPTIONS),
            _ => Err(ParseError::BadRequest(format!("unsupported method {}", s))),
        }
    }
}

#[derive(Debug)]
pub struct Request {
    pub method: Method,
    pub line: RequestLine,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn parse(raw: &[u8]) -> Result<(Self, u8), ParseError> {
        todo!()
    }

    fn parse_request_line(buf: &[u8]) -> Result<(RequestLine, usize), ParseError> {
        let end = match buf.windows(2).position(|b| b == b"\r\n") {
            Some(pos) => pos,
            None => {
                if buf.contains(&b'\n') {
                    return Err(ParseError::LineEnding);
                }
                return Err(ParseError::Incomplete);
            }
        };

        let line_bytes = &buf[..end];
        // a CR or LF left inside the line means it was not terminated by CRLF -> "400".
        if line_bytes.contains(&b'\n') || line_bytes.contains(&b'\r') {
            return Err(ParseError::LineEnding);
        }

        let line = str::from_utf8(line_bytes).map_err(|_| {
            ParseError::BadRequest(String::from("invalid encoding in request line"))
        })?;

        let mut parts = line.split(' ');
        // Exactly three non-empty fields separated by single spaces -> else "400".
        let method_str = parts
            .next()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ParseError::BadRequest(String::from("missing method")))?;
        let target = parts
            .next()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ParseError::BadRequest(String::from("missing path/target")))?;
        let version = parts
            .next()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ParseError::BadRequest(String::from("missing version")))?;

        if parts.next().is_some() {
            return Err(ParseError::BadRequest(String::from(
                "too many parts in the request line",
            )));
        }
        // Method only A-Z; target starts with '/' (or is "*" for OPTIONS) and every byte
        //         is 0x21..0x7e; version is HTTP/<digit>.<digit>  -> any failure is "400".
        let is_valid_method =
            !method_str.is_empty() && method_str.bytes().all(|b| b.is_ascii_uppercase());
        if !is_valid_method {
            return Err(ParseError::BadRequest(String::from("invalid HTTP method")));
        }

        let valid_path_chars = target.bytes().all(|p| (0x21..=0x7e).contains(&p));
        let valid_path_prefix =
            target.starts_with("/") || (method_str == "OPTIONS" && target == "*");
        if !valid_path_chars || !valid_path_prefix {
            return Err(ParseError::BadRequest("invalid request target".into()));
        }

        let v_bytes = version.as_bytes();
        let valid_version = v_bytes.len() == 8
            // Starts with HTTP/
            && v_bytes.starts_with(b"HTTP/")
            // Is a digit
            && v_bytes[5].is_ascii_digit()
            // Is a dot
            && v_bytes[6] == b'.'
            // Is a digit
            && v_bytes[7].is_ascii_digit();
        if !valid_version {
            return Err(ParseError::BadRequest("invalid HTTP version".into()));
        }

        // Method not in GET HEAD POST PUT DELETE OPTIONS PATCH
        method_str.parse::<Method>()?;

        // Version not HTTP/1.0 or HTTP/1.1 -> "505".
        if version != "HTTP/1.0" && version != "HTTP/1.1" {
            return Err(ParseError::UnsupportedVersion);
        }
        Ok((
            RequestLine {
                method: method_str.into(),
                target: target.into(),
                version: version.into(),
            },
            (end + 2),
        ))
    }

    fn parse_headers(buf: &[u8]) -> Result<(HashMap<String, String>, u8), ParseError> {
        todo!()
    }

    fn parse_request_body(buf: &[u8]) -> Result<(&[u8], u8), ParseError> {
        todo!()
    }
}

// NOTE: Now it just returned a string response
// Should rewrite to truly just parse request line
// With return Result<(RequestLine, leftover: &[u8]), Box<dyn Err>>
pub fn parse_request_line(line: &[u8]) -> String {
    // a CR or LF left inside the line means it was not terminated by CRLF -> "400".
    if line.contains(&b'\r') || line.contains(&b'\n') {
        return "400".to_string();
    }
    // Exactly three non-empty fields separated by single spaces -> else "400".
    let requests = line.split(|&b| b == b' ').collect::<Vec<&[u8]>>();
    if requests.len() != 3 || requests.iter().any(|req| req.is_empty()) {
        return "400".to_string();
    }

    let (method, path, version) = (requests[0], requests[1], requests[2]);

    // Method only A-Z; target starts with '/' (or is "*" for OPTIONS) and every byte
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
        // Starts with HTTP/
        && version.starts_with(b"HTTP/")
        // Is a digit
        && version[5].is_ascii_digit()
        // Is a dot
        && version[6] == b'.'
        // Is a digit
        && version[7].is_ascii_digit();
    if !valid_version {
        return "400".to_string();
    }

    // Method not in GET HEAD POST PUT DELETE OPTIONS PATCH -> "501".
    let allowed_methods: &[&[u8]] = &[
        b"GET", b"HEAD", b"POST", b"PUT", b"DELETE", b"OPTIONS", b"PATCH",
    ];

    if !allowed_methods.contains(&method) {
        return "501".to_string();
    }

    // Version not HTTP/1.0 or HTTP/1.1 -> "505".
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

pub fn parse_headers(data: &[u8]) -> Vec<u8> {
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

        // CR or LF inside the line -> "400 line-ending"
        if line.contains(&b'\r') || line.contains(&b'\n') {
            return b"400 line-ending".to_vec();
        }

        // Line starts with space or tab -> "400 fold"
        if line.starts_with(b" ") || line.starts_with(b"\t") {
            return b"400 fold".to_vec();
        }

        // No colon -> "400 no-colon"
        let colon = match line.iter().position(|&b| b == b':') {
            Some(idx) => idx,
            None => return b"400 no-colon".to_vec(),
        };

        // Split at the FIRST colon; empty name or a byte failing is_token -> "400 bad-name"
        let name = &line[..colon];
        let raw_value = &line[colon + 1..];
        if name.is_empty() || !name.iter().all(|&n| is_token(n)) {
            return b"400 bad-name".to_vec();
        }

        // Lowercase the name, trim spaces and tabs from both ends of the value, and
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
    // "host" must have appeared exactly once, otherwise "400 host"
    let valid_host = hs
        .iter()
        .find(|(n, _, _)| n == b"host")
        .is_some_and(|(_, _, count)| *count == 1);
    if !valid_host {
        return b"400 host".to_vec();
    }

    // one line per header: "name: value", or just "name:" when the value is empty
    generate_headers_as_vec(hs)
}

pub fn parse_request_body(data: &[u8]) -> String {
    let mut cl: Vec<Vec<u8>> = Vec::new();
    let mut te: Vec<Vec<u8>> = Vec::new();
    let mut pos = 0;
    loop {
        let end = match find_crlf(data, pos) {
            Some(e) => e,
            None => return "400 truncated".to_string(),
        };
        let line = &data[pos..end];
        pos = end + 2;
        if line.is_empty() {
            break;
        }
        let colon = match line.iter().position(|&b| b == b':') {
            Some(c) => c,
            None => continue,
        };
        let name: Vec<u8> = line[..colon]
            .iter()
            .map(|b| b.to_ascii_lowercase())
            .collect();
        let value = trim_header_value(&line[colon + 1..]).to_vec();
        if name == b"content-length".to_vec() {
            cl.push(value);
        } else if name == b"transfer-encoding".to_vec() {
            te.push(value);
        }
    }
    // pos is now the index of the first byte after the empty line.

    // TODO 1: both headers present -> "400 both"
    if !cl.is_empty() && !te.is_empty() {
        return "400 both".to_string();
    }
    // TODO 2: Transfer-Encoding present: exactly one header equal to "chunked"
    //         (case-insensitive) else "400 bad-encoding". Then decode the chunks:
    //         hexval of the size line (ignore ";extension"), that many data bytes, CRLF.
    //         Zero chunk: consume trailer lines up to the empty line.
    //         "400 bad-chunk" for a bad size or a missing CRLF, "400 truncated" for short input.
    //         Success: "framing: chunked\nbody: \"...\"\nrest: N"   (esc for the body)
    if !te.is_empty() {
        if te.len() != 1 || !te[0].eq_ignore_ascii_case(b"chunked") {
            return "400 bad-encoding".to_string();
        }

        let mut body: Vec<u8> = Vec::new();
        loop {
            let end = match find_crlf(data, pos) {
                Some(e) => e,
                None => return "400 truncated".to_string(),
            };
            let size_line = &data[pos..end];
            pos = end + 2;

            let size_bytes = match size_line.iter().position(|&b| b == b';') {
                Some(semi) => &size_line[..semi],
                None => size_line,
            };

            let size = match hexval(size_bytes) {
                Some(s) => s,
                None => return "400 bad-chunk".to_string(),
            };

            if size == 0 {
                // Konsumsi trailer lines hingga bertemu baris kosong (\r\n)
                loop {
                    let trailer_end = match find_crlf(data, pos) {
                        Some(e) => e,
                        None => return "400 truncated".to_string(),
                    };
                    let trailer_line = &data[pos..trailer_end];
                    pos = trailer_end + 2;
                    if trailer_line.is_empty() {
                        break;
                    }
                }
                break;
            }

            // Pastikan sisa byte cukup untuk `size` byte data + 2 byte CRLF
            if data.len().saturating_sub(pos) < size + 2 {
                return "400 truncated".to_string();
            }

            // Ambil data chunk dan validasi bahwa tepat setelahnya adalah \r\n
            body.extend_from_slice(&data[pos..pos + size]);
            pos += size;

            if &data[pos..pos + 2] != b"\r\n" {
                return "400 bad-chunk".to_string();
            }
            pos += 2;
        }
        format!(
            "framing: chunked\nbody: \"{}\"\nrest: {}",
            esc(&body),
            data.len() - pos
        )
    }
    // TODO 3: Content-Length present: every value digits only and all equal else
    //         "400 bad-length"; fewer bytes available than promised -> "400 truncated".
    else if !cl.is_empty() {
        for val in &cl {
            if val.is_empty() || !val.iter().all(|b| b.is_ascii_digit()) {
                return "400 bad-length".to_string();
            }
        }

        if !cl.windows(2).all(|w| w[0] == w[1]) {
            return "400 bad-length".to_string();
        }

        let size: usize = match std::str::from_utf8(&cl[0])
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
        {
            Some(n) => n,
            None => return "400 truncated".to_string(),
        };

        if data.len() - pos < size {
            return "400 truncated".to_string();
        }

        let body = &data[pos..pos + size];
        pos += size;
        format!(
            "framing: content-length\nbody: \"{}\"\nrest: {}",
            esc(body), // sesuaikan dengan nama fungsi escape di template Anda
            data.len() - pos
        )
    } else {
        // TODO 4: neither: framing none
        format!("framing: none\nbody: \"\"\nrest: {}", data.len() - pos)
    }
    // TODO 4: neither: framing none (the line below already handles it)
}

pub fn decode() {
    todo!()
}
