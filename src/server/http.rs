use alloc::{
    string::{String, ToString},
    vec::Vec,
};
use core::{
    fmt::{self, Display, Formatter},
    num::NonZeroUsize,
    option::Option::{self, None, Some},
    primitive::{str, u8, u16, usize},
    result::Result::{self, Err, Ok},
    str::from_utf8,
};

use crate::{Input, Output, WireError};

const CRLF: &[u8] = b"\r\n";
const HEADER_END: &[u8] = b"\r\n\r\n";

#[derive(Debug, PartialEq)]
pub enum HttpError {
    RequestLine,
    Version,
    Header,
    HeaderTooLarge,
    BodyTooLarge,
    ContentLength,
    TransferEncoding,
}

impl Display for HttpError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl WireError for HttpError {
    fn identifiers(&self, path: &mut Vec<u16>) {
        path.push(match self {
            HttpError::RequestLine => 1,
            HttpError::Version => 4,
            HttpError::Header => 5,
            HttpError::HeaderTooLarge => 6,
            HttpError::BodyTooLarge => 7,
            HttpError::ContentLength => 8,
            HttpError::TransferEncoding => 9,
        });
    }

    fn detail(&self) -> String {
        self.to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Delete = 1,
    Get,
    Post,
    Put,
}

impl Method {
    fn parse(token: &[u8]) -> Option<Self> {
        match token {
            b"DELETE" => Some(Method::Delete),
            b"GET" => Some(Method::Get),
            b"POST" => Some(Method::Post),
            b"PUT" => Some(Method::Put),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Message<'a> {
    pub method:  Method,
    pub path:    String,
    pub query:   Option<String>,
    pub headers: Vec<(String, String)>,
    pub body:    &'a [u8],
}

#[derive(Debug, PartialEq)]
pub struct Frame {
    pub length:     usize,
    pub keep_alive: bool,
}

impl Message<'_> {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(field, _)| field == name).map(|(_, value)| value.as_str())
    }

    pub fn segments(&self) -> impl Iterator<Item = &str> {
        self.path.split('/').filter(|segment| !segment.is_empty())
    }
}

pub(crate) fn is_token(byte: u8) -> bool {
    matches!(byte, b'!' | b'#'..=b'\'' | b'*' | b'+' | b'-' | b'.' | b'0'..=b'9' | b'A'..=b'Z' | b'^'..=b'z' | b'|' | b'~')
}

fn is_target(byte: u8) -> bool {
    byte.is_ascii_graphic() && byte != b'#'
}

fn parse_target(bytes: &[u8]) -> Option<(String, Option<String>)> {
    if bytes.first() != Some(&b'/') || !bytes.iter().all(|byte| is_target(*byte)) {
        return None;
    }
    let text = from_utf8(bytes).ok()?;
    let (path, query) = match text.split_once('?') {
        Some((path, query)) => (path, Some(query.to_string())),
        None => (text, None),
    };
    if path.split('/').any(|segment| segment == "." || segment == "..") {
        return None;
    }
    Some((path.to_string(), query))
}

fn parse_header(line: &[u8]) -> Result<(String, String), HttpError> {
    let colon = line.iter().position(|byte| *byte == b':').ok_or(HttpError::Header)?;
    let name = &line[..colon];
    if name.is_empty() || !name.iter().all(|byte| is_token(*byte)) {
        return Err(HttpError::Header);
    }
    let value = &line[colon + 1..];
    let value = value.trim_ascii();
    if !value.iter().all(|byte| *byte == b'\t' || (*byte >= 0x20 && *byte != 0x7f)) {
        return Err(HttpError::Header);
    }
    let name = from_utf8(name).map_err(|_| HttpError::Header)?.to_ascii_lowercase();
    let value = from_utf8(value).map_err(|_| HttpError::Header)?.to_string();
    Ok((name, value))
}

fn find(part: &[u8], whole: &[u8]) -> Option<usize> {
    if part.is_empty() || whole.len() < part.len() {
        return None;
    }
    whole.windows(part.len()).position(|window| window == part)
}

fn split_lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|byte| *byte == b'\n').map(|line| line.strip_suffix(b"\r").unwrap_or(line))
}

pub fn frame(
    buffer: &[u8],
    body_size_max: NonZeroUsize,
    header_count_max: NonZeroUsize,
    header_size_max: NonZeroUsize,
) -> Result<Option<Frame>, HttpError> {
    let header_end = match find(HEADER_END, &buffer[..buffer.len().min(header_size_max.get())]) {
        Some(at) => at,
        None if buffer.len() >= header_size_max.get() => return Err(HttpError::HeaderTooLarge),
        None => return Ok(None),
    };
    let mut lines = split_lines(&buffer[..header_end]);
    let request_line = lines.next().ok_or(HttpError::RequestLine)?;
    let parts: Vec<&[u8]> = request_line.split(|byte| *byte == b' ').collect();
    let [_, _, version] = parts.as_slice() else {
        return Err(HttpError::RequestLine);
    };
    let mut keep_alive = match *version {
        b"HTTP/1.1" => true,
        b"HTTP/1.0" => false,
        _ => return Err(HttpError::Version),
    };

    let mut count = 0usize;
    let mut length = 0usize;
    for line in lines {
        count += 1;
        if count > header_count_max.get() {
            return Err(HttpError::HeaderTooLarge);
        }
        let (name, value) = parse_header(line)?;
        match name.as_str() {
            "content-length" => {
                length = value.parse().map_err(|_| HttpError::ContentLength)?;
                if length > body_size_max.get() {
                    return Err(HttpError::BodyTooLarge);
                }
            }
            "transfer-encoding" => return Err(HttpError::TransferEncoding),
            "connection" => {
                keep_alive = match value.to_ascii_lowercase().as_str() {
                    "close" => false,
                    "keep-alive" => true,
                    _ => keep_alive,
                };
            }
            _ => {}
        }
    }

    let total = header_end + HEADER_END.len() + length;
    if buffer.len() < total {
        return Ok(None);
    }
    Ok(Some(Frame { length: total, keep_alive }))
}

impl<'a> Input<'a> for Message<'a> {
    fn decode(input: &mut &'a [u8]) -> Option<Self> {
        let whole: &'a [u8] = input;
        let header_end = find(HEADER_END, whole)?;
        let mut lines = split_lines(&whole[..header_end]);
        let mut parts = lines.next()?.split(|byte| *byte == b' ');
        let method = Method::parse(parts.next()?)?;
        let (path, query) = parse_target(parts.next()?)?;
        parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        let headers =
            lines.map(|line| parse_header(line).ok()).collect::<Option<Vec<(String, String)>>>()?;
        let length = match headers.iter().find(|(name, _)| name == "content-length") {
            Some((_, value)) => value.parse().ok()?,
            None => 0,
        };
        let (body, rest) = whole[header_end + HEADER_END.len()..].split_at_checked(length)?;
        *input = rest;
        Some(Self { method, path, query, headers, body })
    }
}

pub struct Response {
    pub status:  u16,
    pub headers: Vec<(String, String)>,
    pub body:    Vec<u8>,
}

impl Response {
    pub fn new(status: u16) -> Self {
        Self { status, headers: Vec::new(), body: Vec::new() }
    }

    pub fn body(mut self, body: Vec<u8>) -> Self {
        self.body = body;
        self
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    pub fn reason(status: u16) -> &'static str {
        match status {
            200 => "OK",
            201 => "Created",
            204 => "No Content",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            405 => "Method Not Allowed",
            409 => "Conflict",
            411 => "Length Required",
            413 => "Content Too Large",
            429 => "Too Many Requests",
            431 => "Request Header Fields Too Large",
            500 => "Internal Server Error",
            505 => "HTTP Version Not Supported",
            _ => "",
        }
    }
}

impl Output for Response {
    fn encode(&self, output: &mut Vec<u8>) {
        output.reserve(128 + self.body.len());
        output.extend_from_slice(b"HTTP/1.1 ");
        output.extend_from_slice(self.status.to_string().as_bytes());
        output.push(b' ');
        output.extend_from_slice(Self::reason(self.status).as_bytes());
        output.extend_from_slice(CRLF);
        output.extend_from_slice(b"Content-Length: ");
        output.extend_from_slice(self.body.len().to_string().as_bytes());
        output.extend_from_slice(CRLF);
        if !self.body.is_empty() {
            output.extend_from_slice(b"Content-Type: application/octet-stream\r\n");
        }
        output.extend_from_slice(b"Cache-Control: no-store\r\n");
        for (name, value) in &self.headers {
            output.extend_from_slice(name.as_bytes());
            output.extend_from_slice(b": ");
            output.extend_from_slice(value.as_bytes());
            output.extend_from_slice(CRLF);
        }
        output.extend_from_slice(CRLF);
        output.extend_from_slice(&self.body);
    }
}

#[cfg(test)]
pub fn raw_request(method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    use alloc::format;

    let mut raw = format!("{method} {path} HTTP/1.1\r\nContent-Length: {}\r\n", body.len());
    for (name, value) in headers {
        raw.push_str(&format!("{name}: {value}\r\n"));
    }
    raw.push_str("\r\n");
    let mut bytes = raw.into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY_SIZE_MAX: NonZeroUsize = NonZeroUsize::new(1024 * 1024).unwrap();
    const HEADER_COUNT_MAX: NonZeroUsize = NonZeroUsize::new(32).unwrap();
    const HEADER_SIZE_MAX: NonZeroUsize = NonZeroUsize::new(8 * 1024).unwrap();

    fn decode(raw: &[u8]) -> Option<Message<'_>> {
        Message::decode(&mut &raw[..])
    }

    fn frame(buffer: &[u8]) -> Result<Option<Frame>, HttpError> {
        super::frame(buffer, BODY_SIZE_MAX, HEADER_COUNT_MAX, HEADER_SIZE_MAX)
    }

    #[test]
    fn a_message_decodes_its_method_target_headers_and_body() {
        let raw = b"GET /api/v1/health?x=1 HTTP/1.1\r\nHost: localhost\r\nX-Forwarded-For: 127.0.0.1\r\n\r\n";
        let message = decode(raw).unwrap();
        assert_eq!(message.method, Method::Get);
        assert_eq!(message.path, "/api/v1/health");
        assert_eq!(message.query.as_deref(), Some("x=1"));
        assert_eq!(message.header("host"), Some("localhost"));
        assert_eq!(message.segments().collect::<Vec<_>>(), ["api", "v1", "health"]);

        let mut input = &b"POST /a HTTP/1.0\r\nContent-Length: 3\r\n\r\nabcNEXT"[..];
        assert_eq!(Message::decode(&mut input).unwrap().body, b"abc");
        assert_eq!(input, b"NEXT");
    }

    #[test]
    fn a_malformed_message_does_not_decode() {
        assert_eq!(decode(b"PATCH / HTTP/1.1\r\n\r\n"), None);
        assert_eq!(decode(b"GET a HTTP/1.1\r\n\r\n"), None);
        assert_eq!(decode(b"GET /../x HTTP/1.1\r\n\r\n"), None);
        assert_eq!(decode(b"GET / HTTP/1.1\r\nBad\r\n\r\n"), None);
        assert_eq!(decode(b"POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\nab"), None);
    }

    #[test]
    fn a_frame_spans_the_headers_and_the_declared_body() {
        let raw = b"POST /a HTTP/1.0\r\nContent-Length: 3\r\n\r\nabcNEXT";
        assert_eq!(frame(raw), Ok(Some(Frame { length: raw.len() - 4, keep_alive: false })));
        assert_eq!(
            frame(b"GET / HTTP/1.0\r\nConnection: keep-alive\r\n\r\n"),
            Ok(Some(Frame { length: 42, keep_alive: true }))
        );
        assert_eq!(frame(b"GET / HTTP/1.1\r\nHost: x\r\n"), Ok(None));
        assert_eq!(frame(b"POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\nab"), Ok(None));
    }

    #[test]
    fn a_frame_rejects_what_cannot_be_delimited() {
        assert_eq!(frame(b"GET /\r\n\r\n"), Err(HttpError::RequestLine));
        assert_eq!(frame(b"GET / HTTP/2\r\n\r\n"), Err(HttpError::Version));
        assert_eq!(frame(b"GET / HTTP/1.1\r\nBad\r\n\r\n"), Err(HttpError::Header));
        assert_eq!(
            frame(b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n"),
            Err(HttpError::TransferEncoding)
        );
        assert_eq!(
            frame(b"POST / HTTP/1.1\r\nContent-Length: 2000000\r\n\r\n"),
            Err(HttpError::BodyTooLarge)
        );
        let mut oversized = b"GET / HTTP/1.1\r\n".to_vec();
        oversized.resize(HEADER_SIZE_MAX.get() + 1, b'a');
        assert_eq!(frame(&oversized), Err(HttpError::HeaderTooLarge));
    }

    #[test]
    fn a_response_serializes_its_status_headers_and_body() {
        let bytes = Response::new(404).body(b"xy".to_vec()).header("Set-Cookie", "a=b").to_bytes();
        let text = from_utf8(&bytes).unwrap();
        assert!(text.starts_with("HTTP/1.1 404 Not Found\r\nContent-Length: 2\r\n"));
        assert!(text.contains("Content-Type: application/octet-stream\r\n"));
        assert!(text.contains("Set-Cookie: a=b\r\n"));
        assert!(text.ends_with("\r\n\r\nxy"));
        let empty = Response::new(204).to_bytes();
        assert!(!from_utf8(&empty).unwrap().contains("Content-Type"));
    }
}
