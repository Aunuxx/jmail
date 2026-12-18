//! Best-effort RFC 5322 / MIME parser.
//!
//! The parser is deliberately lenient: malformed structure degrades to empty
//! parts or U+FFFD characters instead of failing, which matches how real mail
//! stores tolerate broken messages. `parse_message` returns `None` only when
//! no header fields at all could be extracted (i.e., the blob is not a
//! message).

use super::decode::{decode_charset, decode_encoded_words, decode_transfer_encoding};
use crate::types::objects::{EmailBodyPart, EmailHeader};

/// A MIME part as parsed from the wire, before JMAP conversion.
#[derive(Debug, Clone)]
pub struct RawPart {
    /// Raw (unfolded) header fields of this part, in message order.
    pub headers: Vec<(String, String)>,
    /// Lowercased media type with parameters stripped, e.g. "text/plain".
    pub mime_type: String,
    /// Content-Type parameters (names lowercased).
    pub ct_params: Vec<(String, String)>,
    /// Lowercased Content-Disposition value with parameters stripped.
    pub disposition: Option<String>,
    /// Content-Disposition parameters (names lowercased).
    pub cd_params: Vec<(String, String)>,
    /// Content-ID without angle brackets.
    pub content_id: Option<String>,
    /// Raw Content-Language value.
    pub content_language: Option<String>,
    /// Raw Content-Location value.
    pub content_location: Option<String>,
    /// Lowercased Content-Transfer-Encoding, "" when absent.
    pub transfer_encoding: String,
    /// Raw (still transfer-encoded) body bytes.
    pub content: Vec<u8>,
    /// Child parts when the type is multipart/*.
    pub sub_parts: Vec<RawPart>,
}

#[derive(Debug, Clone)]
pub struct ParsedMessage {
    /// Raw (unfolded) header fields of the message, in message order.
    pub headers: Vec<(String, String)>,
    /// The top-level part.
    pub root: RawPart,
}

/// Parse a raw RFC 5322 message. Returns None when no header fields can be
/// extracted at all.
pub fn parse_message(bytes: &[u8]) -> Option<ParsedMessage> {
    let (header_bytes, body) = split_header_body(bytes);
    let headers = parse_header_block(&header_bytes);
    if headers.is_empty() {
        return None;
    }
    let root = parse_part(&headers, body, false);
    Some(ParsedMessage { headers, root })
}

/// Split a message into its header block and body at the first blank line.
fn split_header_body(bytes: &[u8]) -> (Vec<u8>, &[u8]) {
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'\n' {
            i += 1;
            continue;
        }
        // LF LF.
        if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
            return (bytes[..i].to_vec(), &bytes[i + 2..]);
        }
        // CRLF CRLF.
        if i > 0
            && bytes[i - 1] == b'\r'
            && i + 2 < bytes.len()
            && bytes[i + 1] == b'\r'
            && bytes[i + 2] == b'\n'
        {
            return (bytes[..i - 1].to_vec(), &bytes[i + 3..]);
        }
        i += 1;
    }
    (bytes.to_vec(), &[])
}

/// Parse a header block into (name, raw value) fields. Folding whitespace is
/// unfolded (CRLF removed, leading whitespace of the continuation kept as a
/// single separating space). Malformed lines are skipped.
fn parse_header_block(bytes: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(bytes);
    let mut fields: Vec<(String, String)> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(last) = fields.last_mut() {
                last.1.push(' ');
                last.1.push_str(line.trim_start());
            }
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            continue;
        }
        fields.push((name.to_owned(), value.trim().to_owned()));
    }
    fields
}

/// Last instance of a header field, matched case-insensitively (RFC 8621
/// §4.1.3: properties without `:all` use the last instance).
pub fn header_lookup<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .rev()
        .find(|(field, _)| field.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// All instances of a header field, matched case-insensitively.
pub fn header_lookup_all<'a>(headers: &'a [(String, String)], name: &str) -> Vec<&'a str> {
    headers
        .iter()
        .filter(|(field, _)| field.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
        .collect()
}

fn parse_content_type(value: &str) -> (String, Vec<(String, String)>) {
    let mut segments = value.split(';');
    let mime_type = segments
        .next()
        .unwrap_or("")
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase();
    let params = parse_params(segments);
    (mime_type, params)
}

fn parse_content_disposition(value: &str) -> (Option<String>, Vec<(String, String)>) {
    let mut segments = value.split(';');
    let disposition = segments
        .next()
        .unwrap_or("")
        .split_whitespace()
        .next()
        .map(|s| s.to_lowercase())
        .filter(|s| !s.is_empty());
    let params = parse_params(segments);
    (disposition, params)
}

fn parse_params<'a>(segments: impl Iterator<Item = &'a str>) -> Vec<(String, String)> {
    let mut params = Vec::new();
    for segment in segments {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        let Some((name, value)) = segment.split_once('=') else {
            continue;
        };
        let name = name.trim().to_lowercase();
        if name.is_empty() {
            continue;
        }
        params.push((name, decode_param_value(value.trim())));
    }
    merge_rfc2231_params(params)
}

/// Decode a single parameter value: quoted strings are unquoted (with
/// quoted-pair decoding) and RFC 2047 encoded words are decoded.
fn decode_param_value(value: &str) -> String {
    let unquoted = if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        let inner = &value[1..value.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        value.to_owned()
    };
    decode_encoded_words(&unquoted)
}

enum Slot {
    Plain(String),
    Encoded(String),
    Continuation(Vec<(u32, String)>),
}

/// Merge RFC 2231 continuation and encoded parameters: `name*0`, `name*1`,
/// ... and `name*=charset'lang'value` each collapse into a single `name`
/// parameter.
fn merge_rfc2231_params(params: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut order: Vec<String> = Vec::new();
    let mut map: Vec<(String, Slot)> = Vec::new();
    for (name, value) in params {
        if let Some(base) = name.strip_suffix('*') {
            let slot = slot_for(&mut map, &mut order, base);
            *slot = Slot::Encoded(value);
            continue;
        }
        if let Some(star) = name.rfind('*') {
            let (base, index_part) = (&name[..star], &name[star + 1..]);
            if !index_part.is_empty() && index_part.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(index) = index_part.parse::<u32>() {
                    if let Slot::Continuation(list) = slot_for(&mut map, &mut order, base) {
                        list.push((index, value));
                        continue;
                    }
                }
            }
        }
        let slot = slot_for(&mut map, &mut order, &name);
        *slot = Slot::Plain(value);
    }
    let mut result = Vec::with_capacity(order.len());
    for base in &order {
        let Some((_, slot)) = map.iter().find(|(n, _)| n == base) else {
            continue;
        };
        match slot {
            Slot::Plain(value) => result.push((base.clone(), value.clone())),
            Slot::Encoded(value) => {
                result.push((base.clone(), decode_rfc2231_encoded(value)));
            }
            Slot::Continuation(list) => {
                let mut list = list.clone();
                list.sort_by_key(|(index, _)| *index);
                let merged: String = list.into_iter().map(|(_, value)| value).collect();
                result.push((base.clone(), percent_decode(&merged)));
            }
        }
    }
    result
}

fn slot_for<'a>(
    map: &'a mut Vec<(String, Slot)>,
    order: &'a mut Vec<String>,
    base: &str,
) -> &'a mut Slot {
    if let Some(pos) = map.iter().position(|(name, _)| name == base) {
        return &mut map[pos].1;
    }
    order.push(base.to_owned());
    map.push((base.to_owned(), Slot::Continuation(Vec::new())));
    let last = map.len() - 1;
    &mut map[last].1
}

/// Decode an RFC 2231 extended value: `charset[-lang]'percent-encoded`.
/// The value after the second quote is percent-decoded.
fn decode_rfc2231_encoded(value: &str) -> String {
    let after_charset = value.find('\'');
    let value_start = after_charset.and_then(|first| {
        value[first + 1..]
            .find('\'')
            .map(|second| first + 1 + second)
    });
    match value_start {
        Some(quote) => percent_decode(&value[quote + 1..]),
        None => value.to_owned(),
    }
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_part(headers: &[(String, String)], body: &[u8], in_digest: bool) -> RawPart {
    let (mime_type, ct_params) = match header_lookup(headers, "content-type") {
        Some(value) => parse_content_type(value),
        None if in_digest => ("message/rfc822".to_owned(), Vec::new()),
        None => ("text/plain".to_owned(), Vec::new()),
    };
    let (disposition, cd_params) = header_lookup(headers, "content-disposition")
        .map(parse_content_disposition)
        .unwrap_or((None, Vec::new()));
    let transfer_encoding = header_lookup(headers, "content-transfer-encoding")
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let content_id = header_lookup(headers, "content-id")
        .map(|v| v.trim().trim_start_matches('<').trim_end_matches('>').to_owned())
        .filter(|v| !v.is_empty());
    let content_language = header_lookup(headers, "content-language").map(str::to_owned);
    let content_location = header_lookup(headers, "content-location").map(str::to_owned);

    let mut sub_parts = Vec::new();
    if mime_type.starts_with("multipart/") {
        let boundary = ct_params
            .iter()
            .find(|(name, _)| name == "boundary")
            .map(|(_, value)| value.clone());
        if let Some(boundary) = boundary {
            let sub_in_digest = mime_type == "multipart/digest";
            for chunk in split_multipart(body, &boundary) {
                let (chunk_headers, chunk_body) = split_header_body(&chunk);
                let chunk_headers = parse_header_block(&chunk_headers);
                if chunk_headers.is_empty() && chunk_body.is_empty() {
                    continue;
                }
                sub_parts.push(parse_part(&chunk_headers, chunk_body, sub_in_digest));
            }
        }
    }

    RawPart {
        headers: headers.to_vec(),
        mime_type,
        ct_params,
        disposition,
        cd_params,
        content_id,
        content_language,
        content_location,
        transfer_encoding,
        content: body.to_vec(),
        sub_parts,
    }
}

/// Split a multipart body into part chunks delimited by `--boundary` lines.
/// Preamble and epilogue are discarded.
fn split_multipart(body: &[u8], boundary: &str) -> Vec<Vec<u8>> {
    let delim = format!("--{boundary}");
    let close = format!("--{boundary}--");
    let mut chunks: Vec<Vec<u8>> = Vec::new();
    let mut current: Option<Vec<u8>> = None;
    let mut seen_first = false;
    for line in body.split(|&b| b == b'\n') {
        // Boundary comparison ignores the trailing CR of a CRLF line and any
        // trailing whitespace; content accumulation keeps the original bytes.
        let mut l = line;
        if l.last() == Some(&b'\r') {
            l = &l[..l.len() - 1];
        }
        let mut end = l.len();
        while end > 0 && (l[end - 1] == b' ' || l[end - 1] == b'\t') {
            end -= 1;
        }
        let cmp = std::str::from_utf8(&l[..end]).unwrap_or("");
        if cmp == close {
            if let Some(mut c) = current.take() {
                strip_trailing_line_break(&mut c);
                chunks.push(c);
            }
            break;
        }
        if cmp == delim {
            if let Some(mut c) = current.take() {
                strip_trailing_line_break(&mut c);
                chunks.push(c);
            }
            seen_first = true;
            current = Some(Vec::new());
            continue;
        }
        if seen_first {
            if let Some(c) = current.as_mut() {
                // The CRLF preceding a boundary belongs to the delimiter
                // (RFC 2045), but interior line endings are part content.
                c.extend_from_slice(line);
                c.push(b'\n');
            }
        }
    }
    if let Some(mut c) = current {
        strip_trailing_line_break(&mut c);
        chunks.push(c);
    }
    chunks.retain(|c| !c.is_empty() && !c.iter().all(|b| *b == b'\n' || *b == b'\r'));
    chunks
}

/// The CRLF (or LF) immediately preceding a boundary delimiter belongs to
/// the delimiter, not the part content.
fn strip_trailing_line_break(chunk: &mut Vec<u8>) {
    if chunk.ends_with(b"\r\n") {
        chunk.truncate(chunk.len() - 2);
    } else if chunk.ends_with(b"\n") {
        chunk.truncate(chunk.len() - 1);
    }
}

/// Decoded body bytes for a part (Content-Transfer-Encoding applied).
pub fn decoded_content(part: &RawPart) -> (Vec<u8>, bool) {
    decode_transfer_encoding(&part.content, &part.transfer_encoding)
}

/// Body value text for a part: CTE decode, charset decode, CRLF → LF.
/// Returns the text and whether decoding had problems.
pub fn body_value_text(part: &RawPart) -> (String, bool) {
    let (bytes, cte_problem) = decoded_content(part);
    let charset = part
        .ct_params
        .iter()
        .find(|(name, _)| name == "charset")
        .map(|(_, value)| value.as_str());
    let (text, charset_problem) = decode_charset(&bytes, charset);
    (text.replace("\r\n", "\n"), cte_problem || charset_problem)
}

/// Filename for a part: decoded Content-Disposition "filename" parameter,
/// else the decoded Content-Type "name" parameter.
pub fn part_filename(part: &RawPart) -> Option<String> {
    part.cd_params
        .iter()
        .find(|(name, _)| name == "filename")
        .or_else(|| part.ct_params.iter().find(|(name, _)| name == "name"))
        .map(|(_, value)| value.clone())
        .filter(|value| !value.is_empty())
}

/// Convert a parsed part tree into the JMAP EmailBodyPart tree with
/// conventional hierarchical part ids ("1", "1.1", ...). Multipart parts get
/// `part_id: None` per RFC 8621 §4.1.4. `blob_id` is left None; the caller
/// fills it in when decoded part content is persisted.
pub fn part_to_email_body_part(raw: &RawPart, conventional_id: &str) -> EmailBodyPart {
    let (bytes, _) = decoded_content(raw);
    let is_multipart = raw.mime_type.starts_with("multipart/");
    // charset is only meaningful for text/* parts (RFC 8621 §4.1.4); the
    // implicit MIME charset for text is us-ascii.
    let charset = if raw.mime_type.starts_with("text/") {
        Some(
            raw.ct_params
                .iter()
                .find(|(name, _)| name == "charset")
                .map(|(_, value)| value.clone())
                .unwrap_or_else(|| "us-ascii".to_owned()),
        )
    } else {
        None
    };
    let language = raw
        .content_language
        .as_deref()
        .map(|value| {
            value
                .split(',')
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .map(str::to_owned)
                .collect::<Vec<String>>()
        })
        .filter(|tags| !tags.is_empty());
    let sub_parts = if is_multipart {
        Some(
            raw.sub_parts
                .iter()
                .enumerate()
                .map(|(index, sub)| {
                    part_to_email_body_part(sub, &format!("{conventional_id}.{}", index + 1))
                })
                .collect(),
        )
    } else {
        None
    };
    EmailBodyPart {
        part_id: if is_multipart {
            None
        } else {
            Some(conventional_id.to_owned())
        },
        blob_id: None,
        size: u32::try_from(bytes.len()).unwrap_or(u32::MAX),
        headers: raw
            .headers
            .iter()
            .map(|(name, value)| EmailHeader {
                name: name.clone(),
                value: value.clone(),
            })
            .collect(),
        name: part_filename(raw),
        part_type: raw.mime_type.clone(),
        charset,
        disposition: raw.disposition.clone(),
        cid: raw.content_id.clone(),
        language,
        location: raw.content_location.clone(),
        sub_parts,
    }
}

/// Build the full JMAP bodyStructure tree for a parsed message.
pub fn build_structure(message: &ParsedMessage) -> EmailBodyPart {
    part_to_email_body_part(&message.root, "1")
}

fn is_inline_media_type(mime: &str) -> bool {
    mime.starts_with("image/") || mime.starts_with("audio/") || mime.starts_with("video/")
}

/// Decompose a bodyStructure tree into textBody, htmlBody, attachments, and
/// hasAttachment, following the reference algorithm in RFC 8621 §4.1.4.
pub fn decompose(
    root: &EmailBodyPart,
) -> (
    Vec<EmailBodyPart>,
    Vec<EmailBodyPart>,
    Vec<EmailBodyPart>,
    bool,
) {
    let mut accumulator = Decompose {
        text_body: Some(Vec::new()),
        html_body: Some(Vec::new()),
        attachments: Vec::new(),
    };
    accumulator.parse_structure(std::slice::from_ref(root), "mixed", false);
    let has_attachment = accumulator
        .attachments
        .iter()
        .any(|part| part.disposition.as_deref() != Some("inline"));
    let text_body = accumulator.text_body.take().unwrap_or_default();
    let html_body = accumulator.html_body.take().unwrap_or_default();
    let attachments = std::mem::take(&mut accumulator.attachments);
    (text_body, html_body, attachments, has_attachment)
}

struct Decompose {
    text_body: Option<Vec<EmailBodyPart>>,
    html_body: Option<Vec<EmailBodyPart>>,
    attachments: Vec<EmailBodyPart>,
}

impl Decompose {
    fn parse_structure(
        &mut self,
        parts: &[EmailBodyPart],
        multipart_type: &str,
        in_alternative: bool,
    ) {
        // Lengths at entry let the alternative fix-up below detect which
        // version lists grew during this call.
        let text_length = self.text_body.as_ref().map(|list| list.len());
        let html_length = self.html_body.as_ref().map(|list| list.len());

        for (index, part) in parts.iter().enumerate() {
            let is_multipart = part.part_type.starts_with("multipart/");
            // A part is body (not attachment) when it is not an explicit
            // attachment, is an allowed inline type, and either leads its
            // container or is inline media / has no filename (related
            // containers only allow the first part inline).
            let is_inline = part.disposition.as_deref() != Some("attachment")
                && (part.part_type == "text/plain"
                    || part.part_type == "text/html"
                    || is_inline_media_type(&part.part_type))
                && (index == 0
                    || (multipart_type != "related"
                        && (is_inline_media_type(&part.part_type) || part.name.is_none())));

            if is_multipart {
                let sub_type = part.part_type.split('/').nth(1).unwrap_or("mixed");
                let sub_parts = part.sub_parts.clone().unwrap_or_default();
                self.parse_structure(
                    &sub_parts,
                    sub_type,
                    in_alternative || sub_type == "alternative",
                );
                continue;
            }
            if is_inline {
                if multipart_type == "alternative" {
                    match part.part_type.as_str() {
                        "text/plain" => {
                            if let Some(list) = self.text_body.as_mut() {
                                list.push(part.clone());
                            }
                        }
                        "text/html" => {
                            if let Some(list) = self.html_body.as_mut() {
                                list.push(part.clone());
                            }
                        }
                        _ => self.attachments.push(part.clone()),
                    }
                    continue;
                } else if in_alternative {
                    if part.part_type == "text/plain" {
                        self.html_body = None;
                    }
                    if part.part_type == "text/html" {
                        self.text_body = None;
                    }
                }
                if let Some(list) = self.text_body.as_mut() {
                    list.push(part.clone());
                }
                if let Some(list) = self.html_body.as_mut() {
                    list.push(part.clone());
                }
                if (self.text_body.is_none() || self.html_body.is_none())
                    && is_inline_media_type(&part.part_type)
                {
                    self.attachments.push(part.clone());
                }
            } else {
                self.attachments.push(part.clone());
            }
        }

        if multipart_type == "alternative" {
            // When only one version was found inside an alternative, the
            // other list is completed with the items found (RFC 8621 §4.1.4
            // reference algorithm).
            if let (Some(text_length), Some(html_length)) = (text_length, html_length) {
                if let (Some(text_body), Some(html_body)) =
                    (self.text_body.as_mut(), self.html_body.as_mut())
                {
                    if text_length == text_body.len() && html_length != html_body.len() {
                        let extra: Vec<EmailBodyPart> =
                            html_body.iter().skip(html_length).cloned().collect();
                        text_body.extend(extra);
                    } else if html_length == html_body.len() && text_length != text_body.len() {
                        let extra: Vec<EmailBodyPart> =
                            text_body.iter().skip(text_length).cloned().collect();
                        html_body.extend(extra);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> ParsedMessage {
        parse_message(text.as_bytes()).expect("message should parse")
    }

    #[test]
    fn parses_simple_message_with_unfolding() {
        let message = parse(
            "From: Alice <alice@example.com>\r\nSubject: Hello\r\n  World\r\n\r\nBody text\r\n",
        );
        assert_eq!(message.headers.len(), 2);
        assert_eq!(message.headers[0].0, "From");
        assert_eq!(message.headers[1].1, "Hello World");
        assert_eq!(message.root.mime_type, "text/plain");
        assert_eq!(message.root.content, b"Body text\r\n");
    }

    #[test]
    fn parses_multipart_alternative() {
        let message = parse(concat!(
            "Subject: Multi\r\n",
            "Content-Type: multipart/alternative; boundary=\"b1\"\r\n",
            "\r\n",
            "preamble\r\n",
            "--b1\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "\r\n",
            "plain part\r\n",
            "--b1\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "\r\n",
            "<p>html part</p>\r\n",
            "--b1--\r\n",
            "epilogue\r\n"
        ));
        assert_eq!(message.root.mime_type, "multipart/alternative");
        assert_eq!(message.root.sub_parts.len(), 2);
        assert_eq!(message.root.sub_parts[0].mime_type, "text/plain");
        assert_eq!(message.root.sub_parts[1].mime_type, "text/html");
        // The CRLF before the closing boundary belongs to the delimiter.
        assert_eq!(message.root.sub_parts[1].content, b"<p>html part</p>");
    }

    #[test]
    fn parses_nested_mixed_with_attachment() {
        let message = parse(concat!(
            "Content-Type: multipart/mixed; boundary=outer\r\n",
            "\r\n",
            "--outer\r\n",
            "Content-Type: text/plain\r\n",
            "\r\n",
            "text\r\n",
            "--outer\r\n",
            "Content-Type: application/pdf; name=\"doc.pdf\"\r\n",
            "Content-Disposition: attachment; filename=\"report.pdf\"\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "aGVsbG8=\r\n",
            "--outer--\r\n"
        ));
        assert_eq!(message.root.sub_parts.len(), 2);
        let attachment = &message.root.sub_parts[1];
        assert_eq!(attachment.mime_type, "application/pdf");
        assert_eq!(attachment.disposition.as_deref(), Some("attachment"));
        assert_eq!(part_filename(attachment).as_deref(), Some("report.pdf"));
        let (decoded, problem) = decoded_content(attachment);
        assert_eq!(decoded, b"hello");
        assert!(!problem);
    }

    #[test]
    fn body_structure_uses_conventional_ids_and_null_multipart_ids() {
        let message = parse(concat!(
            "Content-Type: multipart/alternative; boundary=b\r\n",
            "\r\n",
            "--b\r\n",
            "Content-Type: text/plain\r\n",
            "\r\n",
            "one\r\n",
            "--b\r\n",
            "Content-Type: text/html\r\n",
            "\r\n",
            "<b>two</b>\r\n",
            "--b--\r\n"
        ));
        let structure = build_structure(&message);
        assert!(structure.part_id.is_none());
        let sub_parts = structure.sub_parts.as_ref().unwrap();
        assert_eq!(sub_parts.len(), 2);
        assert_eq!(sub_parts[0].part_id.as_deref(), Some("1.1"));
        assert_eq!(sub_parts[1].part_id.as_deref(), Some("1.2"));
        assert_eq!(sub_parts[0].charset.as_deref(), Some("us-ascii"));
    }

    #[test]
    fn decompose_splits_alternative_and_collects_attachments() {
        let message = parse(concat!(
            "Content-Type: multipart/mixed; boundary=m\r\n",
            "\r\n",
            "--m\r\n",
            "Content-Type: multipart/alternative; boundary=a\r\n",
            "\r\n",
            "--a\r\n",
            "Content-Type: text/plain\r\n",
            "\r\n",
            "plain\r\n",
            "--a\r\n",
            "Content-Type: text/html\r\n",
            "\r\n",
            "<p>html</p>\r\n",
            "--a--\r\n",
            "--m\r\n",
            "Content-Type: image/png\r\n",
            "Content-Disposition: attachment; filename=x.png\r\n",
            "\r\n",
            "PNGDATA\r\n",
            "--m--\r\n"
        ));
        let structure = build_structure(&message);
        let (text_body, html_body, attachments, has_attachment) = decompose(&structure);
        assert_eq!(text_body.len(), 1);
        assert_eq!(html_body.len(), 1);
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].part_type, "image/png");
        assert!(has_attachment);
    }

    #[test]
    fn decompose_completes_missing_version_in_alternative() {
        // An alternative containing only text/html: the reference algorithm
        // copies the html part into textBody so clients always have both.
        let message = parse(concat!(
            "Content-Type: multipart/alternative; boundary=a\r\n",
            "\r\n",
            "--a\r\n",
            "Content-Type: text/html\r\n",
            "\r\n",
            "<p>hi <img src=\"cid:x\"></p>\r\n",
            "--a--\r\n"
        ));
        let structure = build_structure(&message);
        let (text_body, html_body, attachments, has_attachment) = decompose(&structure);
        assert_eq!(text_body.len(), 1);
        assert_eq!(html_body.len(), 1);
        assert!(attachments.is_empty());
        assert!(!has_attachment);
    }

    #[test]
    fn inline_media_without_alternative_pair_goes_to_attachments() {
        // A lone text/plain alternative: htmlBody gets the part copied in,
        // but a non-text inline part with no counterpart lands in
        // attachments per the reference algorithm.
        let message = parse(concat!(
            "Content-Type: multipart/alternative; boundary=a\r\n",
            "\r\n",
            "--a\r\n",
            "Content-Type: text/plain\r\n",
            "\r\n",
            "hi\r\n",
            "--a\r\n",
            "Content-Type: image/png\r\n",
            "\r\n",
            "PNG\r\n",
            "--a--\r\n"
        ));
        let structure = build_structure(&message);
        let (text_body, html_body, attachments, has_attachment) = decompose(&structure);
        assert_eq!(text_body.len(), 1);
        // The text-only alternative completes htmlBody with the plain part;
        // the unpaired image lands in attachments.
        assert_eq!(html_body.len(), 1);
        assert_eq!(attachments.len(), 1);
        assert!(has_attachment);
    }

    #[test]
    fn rejects_non_message_blobs() {
        assert!(parse_message(b"\x00\x01\x02 binary garbage").is_none());
        assert!(parse_message(b"").is_none());
    }

    #[test]
    fn content_id_and_language_are_extracted() {
        let message = parse(concat!(
            "Content-Type: text/html\r\n",
            "Content-ID: <abc123@example.com>\r\n",
            "Content-Language: en, fr\r\n",
            "\r\n",
            "<p>x</p>\r\n"
        ));
        assert_eq!(message.root.content_id.as_deref(), Some("abc123@example.com"));
        assert_eq!(message.root.content_language.as_deref(), Some("en, fr"));
        let part = part_to_email_body_part(&message.root, "1");
        assert_eq!(part.language.as_ref().unwrap(), &vec!["en".to_owned(), "fr".to_owned()]);
    }

    #[test]
    fn rfc2231_parameters_are_merged() {
        let merged = merge_rfc2231_params(vec![
            ("filename*".to_owned(), "utf-8''%E2%82%AC".to_owned()),
        ]);
        assert_eq!(merged[0], ("filename".to_owned(), "€".to_owned()));

        let merged = merge_rfc2231_params(vec![
            ("filename*0".to_owned(), "report".to_owned()),
            ("filename*1".to_owned(), "-2026".to_owned()),
        ]);
        assert_eq!(merged[0], ("filename".to_owned(), "report-2026".to_owned()));
    }
}