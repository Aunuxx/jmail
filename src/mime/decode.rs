//! Content-Transfer-Encoding, charset, and RFC 2047 decoding primitives.
//!
//! Everything here is best-effort: malformed input yields U+FFFD replacement
//! characters and a "problem" flag rather than an error, matching the
//! best-effort decoding posture RFC 8621 expects.

/// Decode a base64 payload, ignoring whitespace. Returns None when the input
/// is not valid base64.
pub fn decode_base64(input: &[u8]) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut clean = Vec::with_capacity(input.len());
    for &b in input {
        match b {
            b'=' => break,
            b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => clean.push(val(b)?),
        }
    }
    if clean.is_empty() {
        return Some(Vec::new());
    }
    if clean.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        let mut triple: u32 = 0;
        for &v in chunk {
            triple = (triple << 6) | u32::from(v);
        }
        // Left-align the quantum's significant bits to 24.
        triple <<= 24 - 6 * chunk.len() as u32;
        out.push((triple >> 16) as u8);
        if chunk.len() > 2 {
            out.push((triple >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(triple as u8);
        }
    }
    Some(out)
}

/// Encode bytes as base64 (single line; parsers accept unwrapped base64).
pub fn encode_base64(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((triple >> 18) & 0x3F) as usize] as char);
        out.push(ALPHABET[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Decode quoted-printable content. Soft line breaks (=CRLF, =LF, =CR) are
/// removed; invalid escape sequences are passed through literally.
pub fn decode_quoted_printable(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        let b = input[i];
        if b == b'=' {
            if i + 2 < input.len()
                && input[i + 1].is_ascii_hexdigit()
                && input[i + 2].is_ascii_hexdigit()
            {
                let hi = (input[i + 1] as char).to_digit(16).unwrap_or(0);
                let lo = (input[i + 2] as char).to_digit(16).unwrap_or(0);
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
            // Soft line breaks: "=" followed by CRLF, CR, or LF.
            if i + 1 < input.len() && input[i + 1] == b'\r' {
                i += if i + 2 < input.len() && input[i + 2] == b'\n' {
                    3
                } else {
                    2
                };
                continue;
            }
            if i + 1 < input.len() && input[i + 1] == b'\n' {
                i += 2;
                continue;
            }
        }
        out.push(b);
        i += 1;
    }
    out
}

/// Apply Content-Transfer-Encoding decoding. Returns the decoded bytes and
/// whether the transfer encoding was unknown or malformed.
pub fn decode_transfer_encoding(content: &[u8], transfer_encoding: &str) -> (Vec<u8>, bool) {
    match transfer_encoding {
        "base64" => match decode_base64(content) {
            Some(decoded) => (decoded, false),
            None => (content.to_vec(), true),
        },
        "quoted-printable" => (decode_quoted_printable(content), false),
        "7bit" | "8bit" | "binary" | "" => (content.to_vec(), false),
        _ => (content.to_vec(), true),
    }
}

/// Decode bytes with the named charset. Unknown charsets fall back to
/// UTF-8 (lossy). Returns the decoded string and whether decoding had
/// problems.
pub fn decode_charset(bytes: &[u8], charset: Option<&str>) -> (String, bool) {
    let charset = charset
        .map(|c| c.trim().to_lowercase())
        .filter(|c| !c.is_empty());
    match charset.as_deref() {
        None | Some("utf-8") | Some("utf8") => {
            let text = String::from_utf8_lossy(bytes);
            let problem = text.contains('\u{FFFD}');
            (text.into_owned(), problem)
        }
        Some("us-ascii") | Some("ascii") => {
            let mut out = String::with_capacity(bytes.len());
            let mut problem = false;
            for &b in bytes {
                if b < 0x80 {
                    out.push(b as char);
                } else {
                    out.push('\u{FFFD}');
                    problem = true;
                }
            }
            (out, problem)
        }
        Some("iso-8859-1") | Some("latin1") | Some("iso_8859-1") | Some("iso-8859-1:1987") => {
            // ISO-8859-1 maps bytes 1:1 onto U+0000..U+00FF.
            let out: String = bytes.iter().map(|&b| char::from(b)).collect();
            (out, false)
        }
        Some("windows-1252") | Some("cp1252") => {
            let out: String = bytes.iter().map(|&b| char::from(b)).collect();
            (out, false)
        }
        Some(_) => {
            // Unknown charset: best-effort UTF-8, flag the problem.
            let text = String::from_utf8_lossy(bytes);
            let problem = text.contains('\u{FFFD}');
            (text.into_owned(), problem)
        }
    }
}

/// Parse an RFC 2047 encoded word starting at `start` (which must point at
/// "=?"). Returns the inner "charset?encoding?text" and the end offset
/// (past the closing "?=").
fn parse_encoded_word(input: &str, start: usize) -> Option<(String, usize)> {
    let rest = input.get(start..).and_then(|s| s.strip_prefix("=?"))?;
    let q1 = rest.find('?')?;
    let charset = &rest[..q1];
    let rest2 = rest.get(q1 + 1..)?;
    let q2 = rest2.find('?')?;
    let encoding = &rest2[..q2];
    let rest3 = rest2.get(q2 + 1..)?;
    let end = rest3.find("?=")?;
    let encoded = &rest3[..end];

    if charset.is_empty()
        || !charset
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        return None;
    }
    if !encoding.eq_ignore_ascii_case("b") && !encoding.eq_ignore_ascii_case("q") {
        return None;
    }
    if encoded.is_empty() || encoded.contains('?') {
        return None;
    }
    Some((
        format!("{charset}?{encoding}?{encoded}"),
        start + 2 + q1 + 1 + q2 + 1 + end + 2,
    ))
}

/// Decode one "charset?encoding?text" encoded word body. Returns None when
/// the encoding is unusable.
fn decode_one_encoded_word(word: &str) -> Option<String> {
    let mut parts = word.splitn(3, '?');
    let charset = parts.next()?;
    let encoding = parts.next()?.to_lowercase();
    let encoded = parts.next()?;
    let decoded_bytes = match encoding.as_str() {
        "b" => decode_base64(encoded.as_bytes())?,
        "q" => {
            let mut raw = Vec::with_capacity(encoded.len());
            let bytes = encoded.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                match bytes[i] {
                    b'=' if i + 2 < bytes.len()
                        && bytes[i + 1].is_ascii_hexdigit()
                        && bytes[i + 2].is_ascii_hexdigit() =>
                    {
                        let hi = (bytes[i + 1] as char).to_digit(16)?;
                        let lo = (bytes[i + 2] as char).to_digit(16)?;
                        raw.push((hi * 16 + lo) as u8);
                        i += 3;
                    }
                    b'_' => {
                        raw.push(b' ');
                        i += 1;
                    }
                    b'=' => i += 1,
                    other => {
                        raw.push(other);
                        i += 1;
                    }
                }
            }
            raw
        }
        _ => return None,
    };
    let (text, _) = decode_charset(&decoded_bytes, Some(charset));
    // Drop NUL and control characters per RFC 2047 §5.
    Some(text
        .chars()
        .filter(|c| !c.is_control() || *c == '\t')
        .collect())
}

/// Decode RFC 2047 encoded-words in a header value.
///
/// Encoded words (`=?charset?B|Q?text?=`) are decoded; whitespace between two
/// adjacent encoded words is removed (RFC 2047 §6.2). Text that looks like an
/// encoded word but is malformed is left literal. NFC normalization is not
/// applied (no Unicode normalization is available without extra dependencies);
/// in practice mail headers are almost always already NFC.
pub fn decode_encoded_words(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    // Whitespace held back in case the next token turns out to be an encoded
    // word adjacent to a previous one (in which case it is dropped).
    let mut pending_ws = String::new();
    let mut last_was_encoded = false;

    while i < bytes.len() {
        if bytes[i] == b'=' && i + 1 < bytes.len() && bytes[i + 1] == b'?' {
            if let Some((word, end)) = parse_encoded_word(input, i)
                && let Some(decoded) = decode_one_encoded_word(&word)
            {
                if !last_was_encoded {
                    out.push_str(&pending_ws);
                }
                pending_ws.clear();
                out.push_str(&decoded);
                last_was_encoded = true;
                i = end;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap_or('=');
        if ch.is_whitespace() {
            // Whitespace does not reset `last_was_encoded`: it is held
            // pending and dropped if another encoded word follows directly.
            pending_ws.push(ch);
        } else {
            out.push_str(&pending_ws);
            pending_ws.clear();
            out.push(ch);
            last_was_encoded = false;
        }
        i += ch.len_utf8();
    }
    out.push_str(&pending_ws);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_decodes_with_whitespace_and_rejects_garbage() {
        assert_eq!(decode_base64(b"aGVs\nbG8=").as_deref(), Some(&b"hello"[..]));
        assert_eq!(decode_base64(b"".as_ref()).as_deref(), Some(&b""[..]));
        assert!(decode_base64(b"a").is_none());
        assert!(decode_base64(b"a!@#").is_none());
    }

    #[test]
    fn base64_round_trips() {
        for input in [&b""[..], b"f", b"fo", b"foo", b"hello world", &[0u8, 1, 255][..]] {
            let encoded = encode_base64(input);
            assert_eq!(decode_base64(encoded.as_bytes()).as_deref(), Some(input));
        }
    }

    #[test]
    fn quoted_printable_handles_soft_breaks_and_escapes() {
        assert_eq!(
            decode_quoted_printable(b"caf=C3=A9=20soft=\nbreak=end"),
            b"caf\xc3\xa9 softbreak=end".to_vec()
        );
        assert_eq!(decode_quoted_printable(b"=ZZ literal"), b"=ZZ literal".to_vec());
    }

    #[test]
    fn transfer_encoding_flags_unknown() {
        let (bytes, problem) = decode_transfer_encoding(b"x", "x-custom");
        assert_eq!(bytes, b"x");
        assert!(problem);
        let (bytes, problem) = decode_transfer_encoding(b"x", "7bit");
        assert_eq!(bytes, b"x");
        assert!(!problem);
    }

    #[test]
    fn charset_decoding_covers_common_charsets() {
        let (text, problem) = decode_charset("héllo".as_bytes(), Some("utf-8"));
        assert_eq!(text, "héllo");
        assert!(!problem);
        let (text, problem) = decode_charset(b"h\xe9llo", Some("iso-8859-1"));
        assert_eq!(text, "héllo");
        assert!(!problem);
        let (text, problem) = decode_charset(b"hi\xff", Some("utf-8"));
        assert!(text.contains('\u{FFFD}'));
        assert!(problem);
        let (text, _) = decode_charset(b"plain", None);
        assert_eq!(text, "plain");
    }

    #[test]
    fn encoded_words_decode_b_and_q() {
        assert_eq!(
            decode_encoded_words("=?UTF-8?B?SGVsbG8gV29ybGQ=?="),
            "Hello World"
        );
        assert_eq!(
            decode_encoded_words("=?UTF-8?Q?John_Sm=C3=AEth?="),
            "John Smîth"
        );
        // Adjacent encoded words join without the separating whitespace.
        assert_eq!(
            decode_encoded_words("=?UTF-8?Q?Hello=?= =?UTF-8?Q?_World?="),
            "Hello World"
        );
        // Whitespace around plain text is preserved.
        assert_eq!(
            decode_encoded_words("Say =?UTF-8?Q?Hi?= now"),
            "Say Hi now"
        );
    }

    #[test]
    fn malformed_encoded_words_stay_literal() {
        assert_eq!(decode_encoded_words("=?not-an-encoding?x?="), "=?not-an-encoding?x?=");
        assert_eq!(decode_encoded_words("100% =? UTF-8?B?x?="), "100% =? UTF-8?B?x?=");
        assert_eq!(decode_encoded_words("plain text"), "plain text");
    }

    #[test]
    fn encoded_word_drops_control_characters() {
        assert_eq!(decode_encoded_words("=?UTF-8?B?AQID?="), "");
    }
}