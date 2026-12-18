//! Construction of RFC 5322 / MIME messages from JMAP creation properties.
//!
//! The builder is intentionally simple: ASCII text parts are written as-is
//! (7bit), non-ASCII text and binary content are base64-encoded, and
//! multipart containers derive their boundary from a caller-provided unique
//! seed.

use super::decode::encode_base64;
use crate::types::objects::EmailAddress;

/// A MIME part to serialize.
#[derive(Debug, Clone)]
pub struct PartSpec {
    /// Media type, e.g. "text/plain".
    pub content_type: String,
    /// charset parameter (text parts).
    pub charset: Option<String>,
    /// Content-Type "name" parameter (filename compatibility).
    pub name: Option<String>,
    /// Content-Disposition value, e.g. "attachment".
    pub disposition: Option<String>,
    /// Content-Disposition "filename" parameter.
    pub filename: Option<String>,
    /// Content-ID value (without angle brackets).
    pub cid: Option<String>,
    /// Content-Language value.
    pub language: Option<String>,
    /// Content-Location value.
    pub location: Option<String>,
    /// Additional raw part headers.
    pub extra_headers: Vec<(String, String)>,
    /// Part content.
    pub content: PartContent,
    /// Child parts for multipart types.
    pub sub_parts: Vec<PartSpec>,
}

#[derive(Debug, Clone)]
pub enum PartContent {
    /// Text content; written as 7bit when ASCII, base64 otherwise.
    Text(String),
    /// Binary content; always base64-encoded.
    Bytes(Vec<u8>),
    /// Empty part.
    Empty,
}

impl PartSpec {
    pub fn text(content_type: &str, charset: Option<&str>, text: String) -> Self {
        PartSpec {
            content_type: content_type.to_owned(),
            charset: charset.map(str::to_owned),
            name: None,
            disposition: None,
            filename: None,
            cid: None,
            language: None,
            location: None,
            extra_headers: Vec::new(),
            content: PartContent::Text(text),
            sub_parts: Vec::new(),
        }
    }

    pub fn is_multipart(&self) -> bool {
        self.content_type.starts_with("multipart/")
    }
}

/// Quote a parameter value when it contains special characters; non-ASCII
/// values use RFC 2047 encoding (the common interoperable pattern).
pub fn quote_parameter_value(value: &str) -> String {
    if !value.is_ascii() {
        return format!("=?UTF-8?B?{}?=", encode_base64(value.as_bytes()));
    }
    if value
        .chars()
        .any(|c| !(c.is_ascii_graphic() && c != '"') && c != ' ')
    {
        let mut quoted = String::with_capacity(value.len() + 2);
        quoted.push('"');
        for c in value.chars() {
            if c == '"' || c == '\\' {
                quoted.push('\\');
            }
            quoted.push(c);
        }
        quoted.push('"');
        return quoted;
    }
    if value.contains(' ') || value.is_empty() {
        return format!("\"{value}\"");
    }
    value.to_owned()
}

/// Encode one EmailAddress as an RFC 5322 address value element.
pub fn encode_address(address: &EmailAddress) -> String {
    match address.name.as_deref().filter(|name| !name.is_empty()) {
        Some(name) => {
            let encoded_name = if name.chars().all(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(c, '-' | '_' | '\'' | '.' | '!' | '$' | '%' | '*' | '+' | '/' | '=' | '?' | '^' | '`' | '{' | '|' | '}')
            }) {
                // Safe atom display-name.
                name.to_owned()
            } else if !name.is_ascii() {
                format!("=?UTF-8?B?{}?=", encode_base64(name.as_bytes()))
            } else {
                let mut quoted = String::with_capacity(name.len() + 2);
                quoted.push('"');
                for c in name.chars() {
                    if c == '"' || c == '\\' {
                        quoted.push('\\');
                    }
                    quoted.push(c);
                }
                quoted.push('"');
                quoted
            };
            format!("{encoded_name} <{}>", address.email)
        }
        None => address.email.clone(),
    }
}

/// Encode an address list as a header value.
pub fn encode_address_list(addresses: &[EmailAddress]) -> String {
    addresses
        .iter()
        .map(encode_address)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Encode a header text value (e.g. Subject): raw when it is safe ASCII,
/// RFC 2047 B-encoded otherwise.
pub fn encode_header_text(value: &str) -> String {
    let needs_encoding =
        !value.is_ascii() || value.chars().any(char::is_control) || value != value.trim();
    if needs_encoding {
        format!("=?UTF-8?B?{}?=", encode_base64(value.as_bytes()))
    } else {
        value.to_owned()
    }
}

/// Serialize a message: raw header fields, blank line, then the body part.
/// `boundary_seed` makes multipart boundaries unique per message.
pub fn build_message(
    headers: &[(String, String)],
    body: Option<&PartSpec>,
    boundary_seed: &str,
) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, value) in headers {
        write_header_line(&mut out, name, value);
    }
    if let Some(part) = body {
        // The top-level part's header fields are the message's header fields
        // (RFC 5322): they belong in the message header block, not the body.
        let boundary = part
            .is_multipart()
            .then(|| format!("----=_jmail_{boundary_seed}"));
        let transfer_encoding = if part.is_multipart() {
            None
        } else {
            encode_leaf_content(part).1
        };
        let content_type = part_content_type(part, boundary.as_deref());
        write_part_headers(&mut out, part, &content_type, transfer_encoding);
    }
    out.extend_from_slice(b"\r\n");
    if let Some(part) = body {
        let mut counter = 0usize;
        write_body(&mut out, part, boundary_seed, &mut counter);
    }
    out
}

/// The encoded body bytes of a leaf part plus the Content-Transfer-Encoding
/// header value that applies to them.
fn encode_leaf_content(part: &PartSpec) -> (Vec<u8>, Option<&'static str>) {
    match &part.content {
        PartContent::Text(text) => {
            let normalized = text.replace("\r\n", "\n").replace('\n', "\r\n");
            if normalized.is_ascii() {
                (normalized.into_bytes(), None)
            } else {
                (
                    encode_base64(normalized.as_bytes()).into_bytes(),
                    Some("base64"),
                )
            }
        }
        PartContent::Bytes(bytes) => (encode_base64(bytes).into_bytes(), Some("base64")),
        PartContent::Empty => (Vec::new(), None),
    }
}

/// The Content-Type header value for a part, with boundary/charset/name
/// parameters.
fn part_content_type(part: &PartSpec, boundary: Option<&str>) -> String {
    let mut content_type = part.content_type.clone();
    match boundary {
        Some(boundary) => {
            content_type.push_str("; boundary=\"");
            content_type.push_str(boundary);
            content_type.push('"');
        }
        None => {
            if let Some(charset) = &part.charset {
                content_type.push_str("; charset=");
                content_type.push_str(charset);
            }
            if let Some(name) = &part.name {
                content_type.push_str("; name=");
                content_type.push_str(&quote_parameter_value(name));
            }
        }
    }
    content_type
}

fn write_body(out: &mut Vec<u8>, part: &PartSpec, boundary_seed: &str, counter: &mut usize) {
    if part.is_multipart() {
        let boundary = format!("----=_jmail_{boundary_seed}");
        write_multipart_body(out, part, &boundary, boundary_seed, counter);
        return;
    }
    let (encoded, _) = encode_leaf_content(part);
    out.extend_from_slice(&encoded);
    if !encoded.is_empty() && !encoded.ends_with(b"\n") {
        out.extend_from_slice(b"\r\n");
    }
}

fn write_multipart_body(
    out: &mut Vec<u8>,
    part: &PartSpec,
    boundary: &str,
    boundary_seed: &str,
    counter: &mut usize,
) {
    for sub in &part.sub_parts {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        write_complete_part(out, sub, boundary_seed, counter);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
}

/// Write a nested (non-root) part: its own header block, blank line, body.
fn write_complete_part(out: &mut Vec<u8>, part: &PartSpec, boundary_seed: &str, counter: &mut usize) {
    if part.is_multipart() {
        // Every multipart container needs a distinct boundary.
        *counter += 1;
        let boundary = format!("----=_jmail_{boundary_seed}_{counter}");
        let content_type = part_content_type(part, Some(&boundary));
        write_part_headers(out, part, &content_type, None);
        out.extend_from_slice(b"\r\n");
        write_multipart_body(out, part, &boundary, boundary_seed, counter);
    } else {
        let (encoded, transfer_encoding) = encode_leaf_content(part);
        let content_type = part_content_type(part, None);
        write_part_headers(out, part, &content_type, transfer_encoding);
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(&encoded);
        if !encoded.is_empty() && !encoded.ends_with(b"\n") {
            out.extend_from_slice(b"\r\n");
        }
    }
}

fn write_header_line(out: &mut Vec<u8>, name: &str, value: &str) {
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(b": ");
    out.extend_from_slice(value.as_bytes());
    out.extend_from_slice(b"\r\n");
}

fn write_part_headers(
    out: &mut Vec<u8>,
    part: &PartSpec,
    content_type: &str,
    transfer_encoding: Option<&str>,
) {
    write_header_line(out, "Content-Type", content_type);
    if let Some(transfer_encoding) = transfer_encoding {
        write_header_line(out, "Content-Transfer-Encoding", transfer_encoding);
    }
    if let Some(disposition) = &part.disposition {
        let mut disposition = disposition.clone();
        if let Some(filename) = &part.filename {
            disposition.push_str("; filename=");
            disposition.push_str(&quote_parameter_value(filename));
        }
        write_header_line(out, "Content-Disposition", &disposition);
    }
    if let Some(cid) = &part.cid {
        write_header_line(out, "Content-ID", &format!("<{cid}>"));
    }
    if let Some(language) = &part.language {
        write_header_line(out, "Content-Language", language);
    }
    if let Some(location) = &part.location {
        write_header_line(out, "Content-Location", location);
    }
    for (name, value) in &part.extra_headers {
        write_header_line(out, name, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mime::parse::{body_value_text, build_structure, decompose, parse_message};

    #[test]
    fn encodes_addresses_safely() {
        let plain = EmailAddress {
            name: None,
            email: "jane@example.com".to_owned(),
            params: None,
        };
        assert_eq!(encode_address(&plain), "jane@example.com");

        let quoted = EmailAddress {
            name: Some("Smith, Jane".to_owned()),
            email: "jane@example.com".to_owned(),
            params: None,
        };
        assert_eq!(encode_address(&quoted), "\"Smith, Jane\" <jane@example.com>");

        let unicode = EmailAddress {
            name: Some("Jane Žemaitytė".to_owned()),
            email: "jane@example.com".to_owned(),
            params: None,
        };
        let encoded = encode_address(&unicode);
        assert!(encoded.starts_with("=?UTF-8?B?"));
        assert!(encoded.ends_with(" <jane@example.com>"));
    }

    #[test]
    fn encodes_header_text() {
        assert_eq!(encode_header_text("Hello"), "Hello");
        assert!(encode_header_text("Héllo").starts_with("=?UTF-8?B?"));
    }

    #[test]
    fn builds_and_reparses_simple_text_message() {
        let message = build_message(
            &[
                ("From".to_owned(), "test@example.com".to_owned()),
                ("Subject".to_owned(), "Hi".to_owned()),
            ],
            Some(&PartSpec::text("text/plain", Some("utf-8"), "Body\nline two".to_owned())),
            "seed1",
        );
        let parsed = parse_message(&message).expect("built message should parse");
        assert_eq!(parsed.root.mime_type, "text/plain");
        let (text, problem) = body_value_text(&parsed.root);
        // Text bodies conventionally end with a newline.
        assert_eq!(text, "Body\nline two\n");
        assert!(!problem);
    }

    #[test]
    fn builds_and_reparses_multipart_alternative() {
        let mut root = PartSpec {
            content_type: "multipart/alternative".to_owned(),
            charset: None,
            name: None,
            disposition: None,
            filename: None,
            cid: None,
            language: None,
            location: None,
            extra_headers: Vec::new(),
            content: PartContent::Empty,
            sub_parts: vec![
                PartSpec::text("text/plain", Some("utf-8"), "plain".to_owned()),
                PartSpec::text("text/html", Some("utf-8"), "<p>html</p>".to_owned()),
            ],
        };
        root.sub_parts[1].disposition = Some("inline".to_owned());
        let message = build_message(&[("Subject".to_owned(), "Alt".to_owned())], Some(&root), "seed2");
        let parsed = parse_message(&message).expect("built message should parse");
        let structure = build_structure(&parsed);
        let (text_body, html_body, attachments, has_attachment) = decompose(&structure);
        assert_eq!(text_body.len(), 1);
        assert_eq!(html_body.len(), 1);
        assert!(attachments.is_empty());
        assert!(!has_attachment);
    }

    #[test]
    fn non_ascii_text_round_trips_through_base64() {
        let text = "Grüße aus München — Héllo, wörld! 🌍";
        let message = build_message(
            &[("Subject".to_owned(), encode_header_text("Greeting"))],
            Some(&PartSpec::text("text/plain", Some("utf-8"), text.to_owned())),
            "seed3",
        );
        let parsed = parse_message(&message).expect("built message should parse");
        let (decoded, problem) = body_value_text(&parsed.root);
        // Base64 decoding ignores the trailing CRLF the builder appended.
        assert_eq!(decoded, text);
        assert!(!problem);
    }

    #[test]
    fn binary_attachment_round_trips() {
        let bytes = vec![0u8, 1, 2, 253, 254, 255];
        let attachment = PartSpec {
            content_type: "application/octet-stream".to_owned(),
            charset: None,
            name: Some("data.bin".to_owned()),
            disposition: Some("attachment".to_owned()),
            filename: Some("data.bin".to_owned()),
            cid: None,
            language: None,
            location: None,
            extra_headers: Vec::new(),
            content: PartContent::Bytes(bytes.clone()),
            sub_parts: Vec::new(),
        };
        let root = PartSpec {
            content_type: "multipart/mixed".to_owned(),
            charset: None,
            name: None,
            disposition: None,
            filename: None,
            cid: None,
            language: None,
            location: None,
            extra_headers: Vec::new(),
            content: PartContent::Empty,
            sub_parts: vec![
                PartSpec::text("text/plain", Some("utf-8"), "see attached".to_owned()),
                attachment,
            ],
        };
        let message = build_message(&[], Some(&root), "seed4");
        let parsed = parse_message(&message).expect("built message should parse");
        let structure = build_structure(&parsed);
        let (text_body, _, attachments, has_attachment) = decompose(&structure);
        assert_eq!(text_body.len(), 1);
        assert_eq!(attachments.len(), 1);
        assert!(has_attachment);
        let raw = &parsed.root.sub_parts[1];
        let (decoded, problem) =
            crate::mime::decode::decode_transfer_encoding(&raw.content, &raw.transfer_encoding);
        assert_eq!(decoded, bytes);
        assert!(!problem);
    }
}