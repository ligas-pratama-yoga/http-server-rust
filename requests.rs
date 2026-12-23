use std::borrow::Cow;
use std::collections::HashMap;
use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::str::FromStr;

use crate::utils::{esc, find_crlf, trim_header_value};
use crate::utils::{hexval, is_token};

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
    Fold,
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
            ParseError::Fold => Cow::Borrowed("unexpected fold line"),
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

#[derive(Debug, PartialEq, Eq)]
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
            _ => Err(ParseError::UnsupportedMethod(s.to_string())),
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
        let mut total_bytes: usize = 0;
        let (_request_line, _bytes_read) = Self::parse_request_line(raw)?;
        total_bytes += _bytes_read;
        let (_headers, _bytes_read) = Self::parse_headers(&raw[total_bytes..])?;
        total_bytes += _bytes_read;
        let (_body, _bytes_read) = Self::parse_request_body(&raw[total_bytes..], _headers)?;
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
            return Err(ParseError::BadRequest("invalid HTTP method".into()));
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
            end + 2,
        ))
    }

    fn parse_headers(buf: &[u8]) -> Result<(HashMap<String, String>, usize), ParseError> {
        let mut headers: HashMap<String, String> = HashMap::new();
        let mut position: usize = 0;
        loop {
            let end = match find_crlf(buf, position) {
                None => {
                    if buf[position..].contains(&b'\n') {
                        return Err(ParseError::LineEnding);
                    }
                    return Err(ParseError::Incomplete);
                }
                Some(e) => e,
            };
            let current_line = &buf[position..end];
            position = end + 2;
            if current_line.is_empty() {
                break;
            }
            // CR or LF inside the line -> "400 line-ending"
            if current_line.contains(&b'\n') || current_line.contains(&b'\r') {
                return Err(ParseError::LineEnding);
            }
            // Line starts with space or tab -> "400 fold"
            if current_line.starts_with(b" ") || current_line.starts_with(b"\t") {
                return Err(ParseError::Fold);
            }
            // No colon -> "400 no-colon"
            let first_colon_index = match current_line.iter().position(|&b| b == b':') {
                None => return Err(ParseError::NoColon),
                Some(index) => index,
            };
            // Split at the FIRST colon; empty name or a byte failing is_token -> "400 bad-name"
            let name = &current_line[..first_colon_index];
            let raw_value = &current_line[first_colon_index + 1..];
            if name.is_empty() || !name.iter().all(|&b| is_token(b)) {
                return Err(ParseError::BadName);
            }
            // Lowercase the name, trim spaces and tabs from both ends of the value, and
            //         record it in hs (join repeated names with ", " in the order received)
            let name = String::from_utf8(name.to_ascii_lowercase())
                .map_err(|_| ParseError::BadRequest("invalid encoding".into()))?;
            let value = str::from_utf8(trim_header_value(raw_value))
                .map_err(|_| ParseError::BadRequest("invalid encoding".into()))?;

            if name == "host" {
                if headers.contains_key(&name) {
                    return Err(ParseError::Host);
                }
                headers.insert(name, value.into());
            } else if name == "content-length" {
                if let Some(existing) = headers.get(&name) {
                    if existing != value {
                        return Err(ParseError::BadLength);
                    }
                } else {
                    headers.insert(name, value.into());
                }
            } else if let Some(existing_value) = headers.get(&name) {
                headers.insert(name, format!("{}, {}", existing_value, value));
            } else {
                headers.insert(name, value.into());
            }
        }

        // "host" must have appeared exactly once, otherwise "400 host"
        if !headers.contains_key("host") {
            return Err(ParseError::Host);
        }
        Ok((headers, position))
    }

    // buf should be slice between the last index of parse_headers and the rest
    // headers should be the headers collected using HashMap<String, String>
    fn parse_request_body(
        buf: &[u8],
        headers: HashMap<String, String>,
    ) -> Result<(&[u8], usize), ParseError> {
        let mut post = 0;
        // pos is now the index of the first byte after the empty line.

        // TODO 1: both headers present -> "400 both"
        if headers.contains_key("content-length") && headers.contains_key("transfer-encoding") {
            return Err(ParseError::Both);
        }
        // TODO 2: Transfer-Encoding present: exactly one header equal to "chunked"
        //         (case-insensitive) else "400 bad-encoding". Then decode the chunks:
        //         hexval of the size line (ignore ";extension"), that many data bytes, CRLF.
        //         Zero chunk: consume trailer lines up to the empty line.
        //         "400 bad-chunk" for a bad size or a missing CRLF, "400 truncated" for short input.
        //         Success: "framing: chunked\nbody: \"...\"\nrest: N"   (esc for the body)
        if let Some(raw_value) = headers.get("transfer-encoding") {
            if !raw_value.eq_ignore_ascii_case("chunked") {
                return Err(ParseError::BadEncoding);
            }
            // TODO: Should find some way to implement this one
        }

        // TODO 3: Content-Length present: every value digits only and all equal else
        //         "400 bad-length"; fewer bytes available than promised -> "400 truncated".
        if let Some(raw_value) = headers.get("content-length") {
            let mut parts = raw_value.split(',').map(str::trim);
            let first = parts.next().unwrap_or("");

            let valid = !first.is_empty()
                && first.bytes().all(|b| b.is_ascii_digit())
                && parts.all(|p| p == first);

            if !valid {
                return Err(ParseError::BadLength);
            }

            let Ok(size) = first.parse::<usize>() else {
                return Err(ParseError::BadLength);
            };

            if buf.len() < size {
                return Err(ParseError::Truncated);
            }
        } else {
            // TODO 4: neither: framing none
        }

        // TODO 4: neither: framing none (the line below already handles it)
        todo!()
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_request_line_valid() {
        let raw = b"GET /api/v1/users?page=1 HTTP/1.1\r\nHost: example.com\r\n\r\n";
        let (req_line, bytes_read) = Request::parse_request_line(raw).unwrap();

        assert_eq!(req_line.method, "GET"); // Disesuaikan dengan String
        assert_eq!(req_line.target, "/api/v1/users?page=1");
        assert_eq!(req_line.version, "HTTP/1.1");
        assert_eq!(bytes_read, 35);
    }

    #[test]
    fn test_request_line_options_asterisk() {
        let raw = b"OPTIONS * HTTP/1.1\r\n";
        let (req_line, _) = Request::parse_request_line(raw).unwrap();
        assert_eq!(req_line.method, "OPTIONS");
        assert_eq!(req_line.target, "*");
    }

    #[test]
    fn test_request_line_errors() {
        assert_eq!(
            Request::parse_request_line(b"GET / HTTP/1.1\r"),
            Err(ParseError::Incomplete)
        );
        assert_eq!(
            Request::parse_request_line(b"GET / HTTP/1.1\n"),
            Err(ParseError::LineEnding)
        );
        assert_eq!(
            Request::parse_request_line(b"GET / HTTP/2.0\r\n"),
            Err(ParseError::UnsupportedVersion)
        );
        // Jika FromStr sudah diubah ke UnsupportedMethod:
        assert_eq!(
            Request::parse_request_line(b"TRACE / HTTP/1.1\r\n"),
            Err(ParseError::UnsupportedMethod("TRACE".into()))
        );
    }

    #[test]
    fn test_headers_valid_and_errors() {
        let raw = concat!(
            "Host: example.com\r\n",
            "User-Agent:   Mozilla/5.0  \t \r\n",
            "X-Custom: val1\r\n",
            "x-custom: val2\r\n",
            "Empty-Header:\r\n",
            "\r\n",
            "body_data_here"
        )
        .as_bytes();

        let (headers, bytes_read) = Request::parse_headers(raw).unwrap();

        assert_eq!(headers.get("host").unwrap(), "example.com");
        assert_eq!(headers.get("user-agent").unwrap(), "Mozilla/5.0");
        assert_eq!(headers.get("x-custom").unwrap(), "val1, val2");
        assert_eq!(headers.get("empty-header").unwrap(), "");
        assert_eq!(&raw[bytes_read..], b"body_data_here");

        assert_eq!(
            Request::parse_headers(b"Host: a.com\r\nHost: b.com\r\n\r\n"),
            Err(ParseError::Host)
        );
        assert_eq!(
            Request::parse_headers(b"User-Agent: curl/8.0\r\n\r\n"),
            Err(ParseError::Host)
        );
        assert_eq!(
            Request::parse_headers(b"Host: a.com\r\n folded\r\n\r\n"),
            Err(ParseError::Fold)
        );
        assert_eq!(
            Request::parse_headers(b"Host: a.com\r\nNoColonLine\r\n\r\n"),
            Err(ParseError::NoColon)
        );
        assert_eq!(
            Request::parse_headers(b"Host : a.com\r\n\r\n"),
            Err(ParseError::BadName)
        );
    }
}
