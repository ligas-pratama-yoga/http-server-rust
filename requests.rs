use std::borrow::Cow;
use std::collections::HashMap;
use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::str::FromStr;

use crate::utils::{find_crlf, hexval, is_token, trim_header_value};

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
    pub line: RequestLine,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, key: &str) -> Option<&str> {
        self.headers
            .get(&key.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn method(&self) -> &String {
        &self.line.method
    }

    pub fn parse(raw: &[u8]) -> Result<(Self, usize), ParseError> {
        let mut total_bytes: usize = 0;
        let (request_line, bytes_read) = Self::parse_request_line(raw)?;
        total_bytes += bytes_read;
        let (headers, bytes_read) = Self::parse_headers(&raw[total_bytes..])?;
        total_bytes += bytes_read;
        let (body, bytes_read) = Self::parse_request_body(&raw[total_bytes..], &headers)?;
        total_bytes += bytes_read;

        Ok((
            Request {
                line: request_line,
                headers,
                body,
            },
            total_bytes,
        ))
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
        headers: &HashMap<String, String>,
    ) -> Result<(Vec<u8>, usize), ParseError> {
        let transfer = headers.get("transfer-encoding");
        let length = headers.get("content-length");
        let mut body = Vec::new();
        let mut pos = 0;

        if transfer.is_some() && length.is_some() {
            return Err(ParseError::Both);
        }

        if let Some(value) = transfer {
            if !value.eq_ignore_ascii_case("chunked") {
                return Err(ParseError::BadEncoding);
            }

            loop {
                let end = find_crlf(buf, pos).ok_or(ParseError::Truncated)?;
                let size_line = &buf[pos..end];
                pos = end + 2;

                let size_bytes = size_line.split(|&b| b == b';').next().unwrap_or_default();
                let size = hexval(size_bytes).ok_or(ParseError::BadChunk)?;

                if size == 0 {
                    loop {
                        let end = find_crlf(buf, pos).ok_or(ParseError::Truncated)?;
                        let empty = end == pos;
                        pos = end + 2;
                        if empty {
                            break;
                        }
                    }
                    break;
                }

                if buf.len() - pos < size {
                    return Err(ParseError::Truncated);
                }
                body.extend_from_slice(&buf[pos..pos + size]);
                pos += size;

                let after = &buf[pos..];
                if !after.starts_with(b"\r\n") {
                    return Err(if b"\r\n".starts_with(after) {
                        ParseError::Truncated
                    } else {
                        ParseError::BadChunk
                    });
                }
                pos += 2;
            }
        } else if let Some(value) = length {
            let mut parts = value.split(',').map(str::trim);
            let first = parts.next().unwrap_or("");

            if first.is_empty()
                || !first.bytes().all(|b| b.is_ascii_digit())
                || !parts.all(|p| p == first)
            {
                return Err(ParseError::BadLength);
            }

            let size: usize = first.parse().map_err(|_| ParseError::BadLength)?;
            if buf.len() - pos < size {
                return Err(ParseError::Truncated);
            }
            body.extend_from_slice(&buf[pos..pos + size]);
            pos += size;
        }

        // neither header: empty body
        Ok((body, pos))
    }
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

    fn headers(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
    #[test]
    fn test_body_none_and_both() {
        assert_eq!(
            Request::parse_request_body(b"leftover", &headers(&[])),
            Ok((Vec::new(), 0))
        );

        let both = headers(&[("content-length", "5"), ("transfer-encoding", "chunked")]);
        assert_eq!(
            Request::parse_request_body(b"hello", &both),
            Err(ParseError::Both)
        );
    }

    #[test]
    fn test_body_content_length() {
        for value in ["5", "5, 5"] {
            let h = headers(&[("content-length", value)]);
            assert_eq!(
                Request::parse_request_body(b"helloEXTRA", &h),
                Ok((b"hello".to_vec(), 5)),
                "value: {value:?}"
            );
        }

        for value in [
            "",
            "abc",
            "+5",
            "-1",
            "5, 6",
            "5,",
            "99999999999999999999999",
        ] {
            let h = headers(&[("content-length", value)]);
            assert_eq!(
                Request::parse_request_body(b"hello", &h),
                Err(ParseError::BadLength),
                "value: {value:?}"
            );
        }

        let h = headers(&[("content-length", "10")]);
        assert_eq!(
            Request::parse_request_body(b"hello", &h),
            Err(ParseError::Truncated)
        );
    }

    #[test]
    fn test_body_chunked_valid() {
        let h = headers(&[("transfer-encoding", "Chunked")]);
        let raw: &[u8] = b"5;x=y\r\nhello\r\n6\r\n world\r\n0\r\nX-Trailer: 1\r\n\r\nabc";

        let (body, read) = Request::parse_request_body(raw, &h).unwrap();

        assert_eq!(body, b"hello world");
        assert_eq!(&raw[read..], b"abc");
    }

    #[test]
    fn test_body_chunked_errors() {
        let h = headers(&[("transfer-encoding", "chunked")]);
        let cases: [(&[u8], ParseError); 8] = [
            (b"5", ParseError::Truncated),
            (b"5\r\nhel", ParseError::Truncated),
            (b"5\r\nhello", ParseError::Truncated),
            (b"5\r\nhello\r", ParseError::Truncated),
            (b"0\r\n", ParseError::Truncated),
            (b"zz\r\n", ParseError::BadChunk),
            (b"\r\n", ParseError::BadChunk),
            (b"5\r\nhelloX\r\n", ParseError::BadChunk),
        ];

        for (raw, expected) in cases {
            assert_eq!(
                Request::parse_request_body(raw, &h),
                Err(expected),
                "input: {:?}",
                String::from_utf8_lossy(raw)
            );
        }

        let gzip = headers(&[("transfer-encoding", "gzip")]);
        assert_eq!(
            Request::parse_request_body(b"", &gzip),
            Err(ParseError::BadEncoding)
        );
    }

    #[test]
    fn test_parse_without_body() {
        let raw = b"GET /index.html HTTP/1.1\r\nHost: example.com\r\n\r\n";

        let (request, read) = Request::parse(raw).unwrap();

        assert_eq!(request.line.method, "GET");
        assert_eq!(request.line.target, "/index.html");
        assert_eq!(request.line.version, "HTTP/1.1");
        assert_eq!(request.headers.get("host").unwrap(), "example.com");
        assert!(request.body.is_empty());
        assert_eq!(read, raw.len());
    }

    #[test]
    fn test_parse_pipelined_requests() {
        let first: &[u8] = b"POST /a HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\n\r\nhello";
        let second: &[u8] =
            b"POST /b HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n";
        let raw = [first, second].concat();

        let (request, read) = Request::parse(&raw).unwrap();
        assert_eq!(request.line.target, "/a");
        assert_eq!(request.body, b"hello");
        assert_eq!(read, first.len());

        let (request, read) = Request::parse(&raw[read..]).unwrap();
        assert_eq!(request.line.target, "/b");
        assert_eq!(request.body, b"abc");
        assert_eq!(read, second.len());
    }

    #[test]
    fn test_parse_every_prefix_is_incomplete() {
        let raw: &[u8] =
            b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n";

        for end in 0..raw.len() {
            assert!(
                matches!(Request::parse(&raw[..end]), Err(e) if e.is_incomplete()),
                "prefix length: {end}"
            );
        }
        assert!(Request::parse(raw).is_ok());
    }
}
