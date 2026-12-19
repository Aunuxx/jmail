//! RFC 8621 §4.1.3 header fields properties: `header:{name}[:as{form}][:all]`.
//!
//! Header field names are matched case-insensitively; the response key must
//! keep the capitalization used in the request (stored in [`HeaderProperty::raw`]).
//! Parsed forms may only be used on header fields where they make sense;
//! fields outside the RFC 5322 / RFC 2369 / restricted sets are treated as
//! non-standard and accept every form.

use crate::mime::decode::decode_encoded_words;
use crate::mime::fields::{
    parse_addresses, parse_grouped_addresses, parse_http_date, parse_message_ids, parse_urls,
};
use crate::types::objects::EmailHeader;
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderForm {
    Text,
    Addresses,
    GroupedAddresses,
    MessageIds,
    Date,
    Urls,
}

#[derive(Debug, Clone)]
pub struct HeaderProperty {
    /// The property exactly as requested; response keys must match.
    pub raw: String,
    /// Header field name, capitalization as requested.
    pub name: String,
    /// Parsed form, or None for the raw form.
    pub form: Option<HeaderForm>,
    /// True when the `:all` suffix is present (array of every instance).
    pub all: bool,
}

/// Parse a `header:{name}[:as{form}][:all]` property name. Returns None when
/// the string is not a syntactically valid header property.
pub fn parse_header_property(spec: &str) -> Option<HeaderProperty> {
    let rest = spec.strip_prefix("header:")?;
    let name_end = rest.find(':').unwrap_or(rest.len());
    let name = &rest[..name_end];
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_graphic() && c != ':') {
        return None;
    }
    let mut form = None;
    let mut all = false;
    let suffix = &rest[name_end..];
    if !suffix.is_empty() {
        let after_colon = suffix.strip_prefix(':')?;
        match after_colon.strip_prefix("as") {
            Some(after_as) => {
                let (form_name, after_form) = match after_as.split_once(':') {
                    Some((form_name, after_form)) => (form_name, Some(after_form)),
                    None => (after_as, None),
                };
                form = Some(match form_name {
                    "Text" => HeaderForm::Text,
                    "Addresses" => HeaderForm::Addresses,
                    "GroupedAddresses" => HeaderForm::GroupedAddresses,
                    "MessageIds" => HeaderForm::MessageIds,
                    "Date" => HeaderForm::Date,
                    "URLs" => HeaderForm::Urls,
                    _ => return None,
                });
                match after_form {
                    Some("all") => all = true,
                    Some(_) => return None,
                    None => {}
                }
            }
            None => {
                if after_colon != "all" {
                    return None;
                }
                all = true;
            }
        }
    }
    Some(HeaderProperty {
        raw: spec.to_owned(),
        name: name.to_owned(),
        form,
        all,
    })
}

const TEXT_FORM_FIELDS: &[&str] = &["subject", "comments", "keywords", "list-id"];
const ADDRESS_FORM_FIELDS: &[&str] = &[
    "from",
    "sender",
    "reply-to",
    "to",
    "cc",
    "bcc",
    "resent-from",
    "resent-sender",
    "resent-reply-to",
    "resent-to",
    "resent-cc",
    "resent-bcc",
];
const MESSAGE_ID_FORM_FIELDS: &[&str] =
    &["message-id", "in-reply-to", "references", "resent-message-id"];
const DATE_FORM_FIELDS: &[&str] = &["date", "resent-date"];
const URL_FORM_FIELDS: &[&str] = &[
    "list-help",
    "list-unsubscribe",
    "list-subscribe",
    "list-post",
    "list-owner",
    "list-archive",
];

/// Header fields with form restrictions. Anything outside this set is
/// considered non-standard and accepts every parsed form.
const RESTRICTED_FIELDS: &[&str] = &[
    "subject",
    "comments",
    "keywords",
    "list-id",
    "from",
    "sender",
    "reply-to",
    "to",
    "cc",
    "bcc",
    "resent-from",
    "resent-sender",
    "resent-reply-to",
    "resent-to",
    "resent-cc",
    "resent-bcc",
    "message-id",
    "in-reply-to",
    "references",
    "resent-message-id",
    "date",
    "resent-date",
    "list-help",
    "list-unsubscribe",
    "list-subscribe",
    "list-post",
    "list-owner",
    "list-archive",
];

/// Fields defined outside the form-specific lists that still may not use
/// parsed forms (RFC 5322 trace/format fields).
const OTHER_DEFINED_FIELDS: &[&str] = &["received", "return-path", "mime-version"];

/// Whether a parsed form may be used on the given header field (RFC 8621
/// §4.1.2.x). Fetching a forbidden form is an invalidArguments error.
pub fn form_allowed(field: &str, form: HeaderForm) -> bool {
    let field = field.to_ascii_lowercase();
    if !RESTRICTED_FIELDS.contains(&field.as_str())
        && !OTHER_DEFINED_FIELDS.contains(&field.as_str())
    {
        return true;
    }
    match form {
        HeaderForm::Text => TEXT_FORM_FIELDS.contains(&field.as_str()),
        HeaderForm::Addresses | HeaderForm::GroupedAddresses => {
            ADDRESS_FORM_FIELDS.contains(&field.as_str())
        }
        HeaderForm::MessageIds => MESSAGE_ID_FORM_FIELDS.contains(&field.as_str()),
        HeaderForm::Date => DATE_FORM_FIELDS.contains(&field.as_str()),
        HeaderForm::Urls => URL_FORM_FIELDS.contains(&field.as_str()),
    }
}

/// Evaluate a header property against a message's raw header fields.
/// Single instance: the last matching field, or null. With `:all`: an array
/// of every matching field (empty when none match).
pub fn header_property_value(headers: &[EmailHeader], property: &HeaderProperty) -> Value {
    let convert = |value: &str| -> Value {
        match property.form {
            None => json!(value),
            Some(HeaderForm::Text) => json!(decode_encoded_words(value)),
            Some(HeaderForm::Addresses) => {
                serde_json::to_value(parse_addresses(value)).unwrap_or_else(|_| json!([]))
            }
            Some(HeaderForm::GroupedAddresses) => {
                serde_json::to_value(parse_grouped_addresses(value)).unwrap_or_else(|_| json!([]))
            }
            Some(HeaderForm::MessageIds) => match parse_message_ids(value) {
                Some(ids) => json!(ids),
                None => Value::Null,
            },
            Some(HeaderForm::Date) => match parse_http_date(value) {
                Some(date) => json!(date),
                None => Value::Null,
            },
            Some(HeaderForm::Urls) => match parse_urls(value) {
                Some(urls) => json!(urls),
                None => Value::Null,
            },
        }
    };
    let instances: Vec<&EmailHeader> = headers
        .iter()
        .filter(|header| header.name.eq_ignore_ascii_case(&property.name))
        .collect();
    if property.all {
        json!(
            instances
                .iter()
                .map(|header| convert(&header.value))
                .collect::<Vec<_>>()
        )
    } else {
        instances
            .last()
            .map_or(Value::Null, |header| convert(&header.value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(name: &str, value: &str) -> EmailHeader {
        EmailHeader {
            name: name.to_owned(),
            value: value.to_owned(),
        }
    }

    #[test]
    fn parses_property_syntax() {
        let plain = parse_header_property("header:subject").unwrap();
        assert_eq!(plain.name, "subject");
        assert_eq!(plain.form, None);
        assert!(!plain.all);

        let complex = parse_header_property("header:Resent-To:asAddresses:all").unwrap();
        assert_eq!(complex.name, "Resent-To");
        assert_eq!(complex.form, Some(HeaderForm::Addresses));
        assert!(complex.all);

        let urls = parse_header_property("header:List-Unsubscribe:asURLs").unwrap();
        assert_eq!(urls.form, Some(HeaderForm::Urls));

        let x_all = parse_header_property("header:X:all").unwrap();
        assert_eq!(x_all.name, "X");
        assert_eq!(x_all.form, None);
        assert!(x_all.all);

        assert!(parse_header_property("header:").is_none());
        assert!(parse_header_property("header:bad name").is_none());
        assert!(parse_header_property("header:X:asNope").is_none());
        assert!(parse_header_property("header:X:asText:all:extra").is_none());
        assert!(parse_header_property("header:X:asText:nope").is_none());
        assert!(parse_header_property("subject").is_none());
    }

    #[test]
    fn form_restrictions_cover_standard_and_non_standard_fields() {
        assert!(form_allowed("From", HeaderForm::Addresses));
        assert!(!form_allowed("From", HeaderForm::Date));
        assert!(!form_allowed("Subject", HeaderForm::Addresses));
        assert!(form_allowed("Subject", HeaderForm::Text));
        assert!(form_allowed("Date", HeaderForm::Date));
        assert!(!form_allowed("Message-ID", HeaderForm::Text));
        assert!(form_allowed("Message-ID", HeaderForm::MessageIds));
        assert!(form_allowed("List-Unsubscribe", HeaderForm::Urls));
        assert!(!form_allowed("Received", HeaderForm::Addresses));
        // Non-standard fields accept every form.
        assert!(form_allowed("X-Custom", HeaderForm::Date));
        assert!(form_allowed("X-Custom", HeaderForm::Addresses));
    }

    #[test]
    fn evaluates_raw_text_and_parsed_forms() {
        let headers = vec![
            header("From", "\"Bob\" <bob@example.com>"),
            header("X-Test", "one"),
            header("X-Test", "=?UTF-8?Q?two?="),
        ];
        // Raw form keeps the value exactly as it appears in the message.
        let raw = parse_header_property("header:x-test").unwrap();
        assert_eq!(
            header_property_value(&headers, &raw),
            json!("=?UTF-8?Q?two?=")
        );
        let all = parse_header_property("header:x-test:all").unwrap();
        assert_eq!(
            header_property_value(&headers, &all),
            json!(["one", "=?UTF-8?Q?two?="])
        );
        let text = parse_header_property("header:x-test:asText").unwrap();
        assert_eq!(header_property_value(&headers, &text), json!("two"));

        let missing = parse_header_property("header:nope").unwrap();
        assert_eq!(header_property_value(&headers, &missing), Value::Null);
        let missing_all = parse_header_property("header:nope:all").unwrap();
        assert_eq!(header_property_value(&headers, &missing_all), json!([]));

        let from = parse_header_property("header:from:asAddresses").unwrap();
        assert_eq!(
            header_property_value(&headers, &from),
            json!([{"name": "Bob", "email": "bob@example.com"}])
        );
    }

    #[test]
    fn evaluates_date_and_message_id_forms() {
        let headers = vec![
            header("Date", "Thu, 01 Jan 2026 00:00:00 +0000"),
            header("Message-ID", "<abc@example.com>"),
            header("Message-ID", "not a msg id"),
        ];
        let date = parse_header_property("header:date:asDate").unwrap();
        assert_eq!(
            header_property_value(&headers, &date),
            json!("2026-01-01T00:00:00Z")
        );
        let ids = parse_header_property("header:message-id:asMessageIds").unwrap();
        // Last instance wins; it fails to parse, so null.
        assert_eq!(header_property_value(&headers, &ids), Value::Null);
        let ids_all = parse_header_property("header:message-id:asMessageIds:all").unwrap();
        assert_eq!(
            header_property_value(&headers, &ids_all),
            json!([["abc@example.com"], null])
        );
    }
}