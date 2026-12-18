//! Parsed forms of header fields per RFC 8621 §4.1.2: Addresses,
//! GroupedAddresses, MessageIds, URLs, and Date.
//!
//! Parsing is best-effort by design (the RFC requires accommodating invalid
//! messages and semi-complete drafts).

use super::decode::decode_encoded_words;
use crate::types::objects::{EmailAddress, EmailAddressGroup};

/// One parsed mailbox: display name (if any) plus the addr-spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAddress {
    pub name: Option<String>,
    pub email: String,
}

#[derive(Debug, Clone)]
pub enum AddressEntry {
    Address(ParsedAddress),
    Group {
        name: Option<String>,
        members: Vec<AddressEntry>,
    },
}

/// Remove RFC 5322 comments (parenthesised sections, possibly nested).
fn strip_comments(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut paren: u32 = 0;
    for ch in value.chars() {
        match ch {
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            _ if paren == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

struct ScanItem {
    text: String,
    comment: Option<String>,
    group_name: Option<String>,
    terminator: char,
}

/// Split a decoded address-list value into items at top-level ',' and ';',
/// detecting group syntax (`name:` at top level) and capturing comments for
/// the display-name fallback.
fn scan_items(decoded: &str) -> Vec<ScanItem> {
    let mut items = Vec::new();
    let mut buf = String::new();
    let mut comment_acc = String::new();
    let mut comment: Option<String> = None;
    let mut group_name: Option<String> = None;
    let mut in_quotes = false;
    let mut escaped = false;
    let mut angle: u32 = 0;
    let mut paren: u32 = 0;

    for ch in decoded.chars() {
        if escaped {
            buf.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => {
                buf.push(ch);
                escaped = true;
            }
            '"' => {
                in_quotes = !in_quotes;
                if paren == 0 {
                    buf.push(ch);
                }
            }
            '<' if !in_quotes && paren == 0 => {
                angle += 1;
                buf.push(ch);
            }
            '>' if !in_quotes && paren == 0 && angle > 0 => {
                angle -= 1;
                buf.push(ch);
            }
            '(' if !in_quotes => paren += 1,
            ')' if !in_quotes && paren > 0 => {
                paren -= 1;
                if comment.is_none() && !comment_acc.trim().is_empty() {
                    comment = Some(comment_acc.trim().to_owned());
                }
                comment_acc.clear();
            }
            ':' if !in_quotes && angle == 0 && paren == 0 && group_name.is_none() => {
                group_name = Some(buf.trim().to_owned());
                buf.clear();
            }
            ',' | ';' if !in_quotes && angle == 0 && paren == 0 => {
                items.push(ScanItem {
                    text: std::mem::take(&mut buf),
                    comment: comment.take(),
                    group_name: group_name.take(),
                    terminator: ch,
                });
                comment_acc.clear();
            }
            _ => {
                if paren > 0 {
                    comment_acc.push(ch);
                } else {
                    buf.push(ch);
                }
            }
        }
    }
    if !buf.trim().is_empty() || comment.is_some() {
        items.push(ScanItem {
            text: buf,
            comment,
            group_name,
            terminator: ',',
        });
    }
    items
}

fn unquote_name(name: &str) -> String {
    let name = name.trim();
    if name.len() >= 2 && name.starts_with('"') && name.ends_with('"') {
        let inner = &name[1..name.len() - 1];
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
        out.trim().to_owned()
    } else {
        name.to_owned()
    }
}

fn find_top_level_angle(text: &str) -> Option<usize> {
    let mut in_quotes = false;
    let mut escaped = false;
    let mut paren: u32 = 0;
    for (index, ch) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escaped = true,
            '"' => in_quotes = !in_quotes,
            '(' if !in_quotes => paren += 1,
            ')' if !in_quotes => paren = paren.saturating_sub(1),
            '<' if !in_quotes && paren == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

fn parse_single_address(text: &str, comment: Option<String>) -> Option<ParsedAddress> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(angle_start) = find_top_level_angle(trimmed) {
        let name_part = trimmed[..angle_start].trim();
        let after = &trimmed[angle_start + 1..];
        let angle_end = after.find('>').unwrap_or(after.len());
        let email = strip_comments(&after[..angle_end]).trim().to_owned();
        let name = if name_part.is_empty() {
            comment
        } else {
            Some(unquote_name(name_part))
        };
        if email.is_empty() {
            return None;
        }
        Some(ParsedAddress {
            name: name.filter(|n| !n.is_empty()),
            email,
        })
    } else {
        let email = strip_comments(trimmed).trim().to_owned();
        if email.is_empty() {
            None
        } else {
            Some(ParsedAddress {
                name: comment.filter(|c| !c.is_empty()),
                email,
            })
        }
    }
}

/// Parse an address-list value into entries, preserving group structure.
pub fn parse_address_entries(value: &str) -> Vec<AddressEntry> {
    let decoded = decode_encoded_words(value);
    let items = scan_items(&decoded);
    let mut result = Vec::new();
    let mut i = 0;
    while i < items.len() {
        let item = &items[i];
        if item.group_name.is_some() {
            let mut members = Vec::new();
            if let Some(address) = parse_single_address(&item.text, item.comment.clone()) {
                members.push(AddressEntry::Address(address));
            }
            let mut j = i + 1;
            while j < items.len() {
                let ends_group = items[j].terminator == ';' && items[j].group_name.is_none();
                if let Some(address) = parse_single_address(&items[j].text, items[j].comment.clone())
                {
                    members.push(AddressEntry::Address(address));
                }
                j += 1;
                if ends_group {
                    break;
                }
            }
            result.push(AddressEntry::Group {
                name: item.group_name.clone().filter(|n| !n.is_empty()),
                members,
            });
            i = j;
        } else {
            if let Some(address) = parse_single_address(&item.text, item.comment.clone()) {
                result.push(AddressEntry::Address(address));
            }
            i += 1;
        }
    }
    result
}

fn flatten_addresses(entries: &[AddressEntry], out: &mut Vec<ParsedAddress>) {
    for entry in entries {
        match entry {
            AddressEntry::Address(address) => out.push(address.clone()),
            AddressEntry::Group { members, .. } => flatten_addresses(members, out),
        }
    }
}

/// Parse an address-list value into the Addresses form (groups flattened).
pub fn parse_addresses(value: &str) -> Vec<EmailAddress> {
    let mut parsed = Vec::new();
    flatten_addresses(&parse_address_entries(value), &mut parsed);
    parsed
        .into_iter()
        .map(|address| EmailAddress {
            name: address.name,
            email: address.email,
            params: None,
        })
        .collect()
}

/// Parse an address-list value into the GroupedAddresses form. Ungrouped
/// mailboxes become single-address groups with a null name.
pub fn parse_grouped_addresses(value: &str) -> Vec<EmailAddressGroup> {
    fn convert(entries: &[AddressEntry]) -> Vec<EmailAddressGroup> {
        let mut result = Vec::new();
        for entry in entries {
            match entry {
                AddressEntry::Address(address) => result.push(EmailAddressGroup {
                    name: None,
                    addresses: vec![EmailAddress {
                        name: address.name.clone(),
                        email: address.email.clone(),
                        params: None,
                    }],
                }),
                AddressEntry::Group { name, members } => result.push(EmailAddressGroup {
                    name: name.clone(),
                    addresses: convert(members)
                        .into_iter()
                        .flat_map(|group| group.addresses)
                        .collect(),
                }),
            }
        }
        result
    }
    convert(&parse_address_entries(value))
}

/// Parse the MessageIds form: a list of msg-id values (RFC 5322 requires the
/// angle-bracketed form) with comments removed. None when no ids were found.
pub fn parse_message_ids(value: &str) -> Option<Vec<String>> {
    let decoded = decode_encoded_words(value);
    let cleaned = strip_comments(&decoded);
    let mut ids = Vec::new();
    let mut rest = cleaned.as_str();
    while let Some(start) = rest.find('<') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('>') else {
            break;
        };
        let id = after[..end].trim();
        if !id.is_empty() {
            ids.push(id.to_owned());
        }
        rest = &after[end + 1..];
    }
    if ids.is_empty() {
        None
    } else {
        Some(ids)
    }
}

/// Parse the URLs form (RFC 2369 List-* headers). None when no URLs were
/// found.
pub fn parse_urls(value: &str) -> Option<Vec<String>> {
    let decoded = decode_encoded_words(value);
    let cleaned = strip_comments(&decoded);
    let mut urls = Vec::new();
    for piece in cleaned.split(',') {
        let piece = piece
            .trim()
            .trim_start_matches('<')
            .trim_end_matches('>')
            .trim();
        if !piece.is_empty() {
            urls.push(piece.to_owned());
        }
    }
    if urls.is_empty() {
        None
    } else {
        Some(urls)
    }
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

fn month_from_name(name: &str) -> Option<u32> {
    let name = name.to_ascii_lowercase();
    let name = name.get(..3).unwrap_or(&name);
    MONTHS
        .iter()
        .position(|month| *month == name)
        .map(|position| position as u32 + 1)
}

fn parse_time(value: &str) -> Option<(u32, u32, u32)> {
    let parts: Vec<&str> = value.split(':').collect();
    match parts.len() {
        2..=3 => {
            let hour: u32 = parts[0].parse().ok()?;
            let minute: u32 = parts[1].parse().ok()?;
            let second = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
            if hour < 24 && minute < 60 && second < 60 {
                Some((hour, minute, second))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn parse_zone(value: &str) -> Option<i64> {
    let value = value.trim();
    if value.is_empty() {
        return Some(0);
    }
    let bytes = value.as_bytes();
    if bytes[0] == b'+' || bytes[0] == b'-' {
        if bytes.len() < 3 || bytes.len() > 5 {
            return Some(0);
        }
        let digits = &value[1..];
        if !digits.chars().all(|c| c.is_ascii_digit()) {
            return Some(0);
        }
        let (hours, minutes) = if digits.len() >= 4 {
            (
                digits[..2].parse::<i64>().unwrap_or(0),
                digits[2..4].parse::<i64>().unwrap_or(0),
            )
        } else {
            (digits.parse::<i64>().unwrap_or(0), 0)
        };
        let offset = hours * 60 + minutes;
        return Some(if bytes[0] == b'-' { -offset } else { offset });
    }
    // Named time zones (best effort).
    Some(match value.to_ascii_uppercase().as_str() {
        "UT" | "UTC" | "GMT" | "Z" => 0,
        "EST" => -5 * 60,
        "EDT" => -4 * 60,
        "CST" => -6 * 60,
        "CDT" => -5 * 60,
        "MST" => -7 * 60,
        "MDT" => -6 * 60,
        "PST" => -8 * 60,
        "PDT" => -7 * 60,
        _ if value.len() == 1 => 0, // military zones: undefined, treat as UTC
        _ => 0,
    })
}

/// Days since the Unix epoch for a civil (proleptic Gregorian) date
/// (Howard Hinnant's `days_from_civil` algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let march_based_month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * march_based_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146097 + day_of_era - 719468
}

/// Inverse of `days_from_civil`.
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719468;
    let era = if shifted >= 0 { shifted } else { shifted - 146096 } / 146097;
    let day_of_era = shifted - era * 146097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month =
        (if shifted_month < 10 {
            shifted_month + 3
        } else {
            shifted_month - 9
        }) as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

/// Parse an RFC 5322 date-time into a UTCDate ("YYYY-MM-DDTHH:MM:SSZ").
pub fn parse_http_date(value: &str) -> Option<String> {
    let cleaned = strip_comments(value);
    let mut tokens: Vec<&str> = cleaned.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }
    // Optional leading day-of-week (alphabetic, possibly comma-suffixed).
    if tokens.len() >= 5 {
        let first = tokens[0].trim_end_matches(',');
        if !first.is_empty() && first.chars().all(|c| c.is_ascii_alphabetic()) {
            tokens.remove(0);
        }
    }
    if tokens.len() < 4 {
        return None;
    }
    let day: u32 = tokens[0].parse().ok()?;
    let month = month_from_name(tokens[1])?;
    let mut year: i64 = tokens[2].parse().ok()?;
    if tokens[2].len() == 2 {
        year = if year >= 70 { 1900 + year } else { 2000 + year };
    }
    let (hour, minute, second) = parse_time(tokens[3])?;
    let offset = parse_zone(tokens.get(4).copied().unwrap_or("+0000"))?;
    if day < 1 || day > 31 {
        return None;
    }

    let local_seconds =
        i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second) - offset * 60;
    let base_seconds = days_from_civil(year, i64::from(month), i64::from(day)) * 86400;
    let utc_days = (base_seconds + local_seconds).div_euclid(86400);
    let time_of_day = (base_seconds + local_seconds).rem_euclid(86400);
    let (utc_year, utc_month, utc_day) = civil_from_days(utc_days);
    Some(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        utc_year,
        utc_month,
        utc_day,
        time_of_day / 3600,
        (time_of_day % 3600) / 60,
        time_of_day % 60
    ))
}

/// Format a UTCDate as an RFC 5322 date-time in UTC.
pub fn format_rfc5322_date(utc_date: &str) -> String {
    // Input shape "YYYY-MM-DDTHH:MM:SS[.fff]Z" is validated upstream.
    let year: i64 = utc_date
        .get(0..4)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1970);
    let month: u32 = utc_date
        .get(5..7)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .clamp(1, 12);
    let day: u32 = utc_date
        .get(8..10)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
        .clamp(1, 31);
    let hour: u32 = utc_date.get(11..13).and_then(|s| s.parse().ok()).unwrap_or(0);
    let minute: u32 = utc_date.get(14..16).and_then(|s| s.parse().ok()).unwrap_or(0);
    let second: u32 = utc_date.get(17..19).and_then(|s| s.parse().ok()).unwrap_or(0);
    let days = days_from_civil(year, i64::from(month), i64::from(day));
    // 1970-01-01 (days == 0) was a Thursday; WEEKDAYS is Sunday-first.
    let weekday = WEEKDAYS[((days + 4).rem_euclid(7)) as usize];
    let month_name = capitalize(MONTHS[(month - 1) as usize]);
    format!(
        "{weekday}, {day:02} {month_name} {year:04} {hour:02}:{minute:02}:{second:02} +0000"
    )
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quoted_and_angle_addresses() {
        let addresses = parse_addresses("\"  James Smythe\" <james@example.com>, jane@example.com");
        assert_eq!(addresses.len(), 2);
        assert_eq!(addresses[0].name.as_deref(), Some("James Smythe"));
        assert_eq!(addresses[0].email, "james@example.com");
        assert_eq!(addresses[1].name, None);
        assert_eq!(addresses[1].email, "jane@example.com");
    }

    #[test]
    fn parses_encoded_word_display_names() {
        let addresses =
            parse_addresses("=?UTF-8?Q?John_Sm=C3=AEth?= <john@example.com>");
        assert_eq!(addresses.len(), 1);
        assert_eq!(addresses[0].email, "john@example.com");
        // =C3=AE is U+00EE (î); Q-encoding decodes mechanically per RFC 2047.
        assert_eq!(addresses[0].name.as_deref(), Some("John Smîth"));
    }

    #[test]
    fn comment_after_addr_spec_becomes_name_fallback() {
        let addresses = parse_addresses("jane@example.com (Jane Doe)");
        assert_eq!(addresses.len(), 1);
        assert_eq!(addresses[0].name.as_deref(), Some("Jane Doe"));
        assert_eq!(addresses[0].email, "jane@example.com");
    }

    #[test]
    fn parses_group_syntax() {
        let entries = parse_address_entries("Friends: jane@example.com, john@example.com;");
        assert_eq!(entries.len(), 1);
        match &entries[0] {
            AddressEntry::Group { name, members } => {
                assert_eq!(name.as_deref(), Some("Friends"));
                assert_eq!(members.len(), 2);
            }
            other => panic!("expected group, got {other:?}"),
        }
        let grouped = parse_grouped_addresses(
            "\"  James Smythe\" <james@example.com>, Friends: jane@example.com;",
        );
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].name, None);
        assert_eq!(grouped[0].addresses[0].email, "james@example.com");
        assert_eq!(grouped[1].name.as_deref(), Some("Friends"));
        assert_eq!(grouped[1].addresses.len(), 1);
    }

    #[test]
    fn parses_message_ids_and_urls() {
        assert_eq!(
            parse_message_ids("<message1@example.com>").as_deref(),
            Some(&["message1@example.com".to_owned()][..])
        );
        assert_eq!(
            parse_message_ids("<a@x> <b@y>").as_deref(),
            Some(&["a@x".to_owned(), "b@y".to_owned()][..])
        );
        assert_eq!(parse_message_ids("not an id list <>"), None);
        assert_eq!(
            parse_urls("<https://example.com/unsub>, <https://example.com/info>")
                .as_deref(),
            Some(
                &[
                    "https://example.com/unsub".to_owned(),
                    "https://example.com/info".to_owned()
                ][..]
            )
        );
    }

    #[test]
    fn parses_rfc5322_dates_to_utc() {
        assert_eq!(
            parse_http_date("Thu, 01 Jan 2026 00:00:00 +0000").as_deref(),
            Some("2026-01-01T00:00:00Z")
        );
        assert_eq!(
            parse_http_date("Wed, 11 Sep 2026 14:30:00 -0500").as_deref(),
            Some("2026-09-11T19:30:00Z")
        );
        assert_eq!(
            parse_http_date("01 Jan 2026 00:00:00 +0000").as_deref(),
            Some("2026-01-01T00:00:00Z")
        );
        assert_eq!(
            parse_http_date("Thu, 01 Jan 26 00:00:00 GMT").as_deref(),
            Some("2026-01-01T00:00:00Z")
        );
        assert_eq!(parse_http_date("nonsense"), None);
    }

    #[test]
    fn formats_rfc5322_dates() {
        assert_eq!(
            format_rfc5322_date("2026-01-01T00:00:00Z"),
            "Thu, 01 Jan 2026 00:00:00 +0000"
        );
        assert_eq!(
            format_rfc5322_date("2026-09-11T14:30:00Z"),
            "Fri, 11 Sep 2026 14:30:00 +0000"
        );
    }

    #[test]
    fn civil_date_round_trip() {
        for (year, month, day) in [
            (1970, 1, 1),
            (2000, 2, 29),
            (2026, 9, 11),
            (1900, 3, 1),
            (2100, 12, 31),
        ] {
            let days = days_from_civil(i64::from(year), i64::from(month), i64::from(day));
            assert_eq!(
                civil_from_days(days),
                (i64::from(year), month as u32, day as u32)
            );
        }
    }
}