//! SearchSnippet/get (RFC 8621 §5.1): subject and body previews with the
//! filter's search terms wrapped in `<mark>` tags.

use crate::auth::api::API;
use crate::data::Data;
use crate::types::internal::Id;
use crate::types::objects::Email;
use crate::types::{requests, responses};
use responses::Responses;
use serde_json::{Value, json};

/// The maximum number of emailIds processed in a single method call.
const MAX_SNIPPET_IDS: usize = 500;
/// The preview MUST NOT be bigger than 255 octets (RFC 8621 §5).
const MAX_PREVIEW_OCTETS: usize = 255;
/// Context kept before and after the first match when building a preview.
const PREVIEW_CONTEXT_BYTES: usize = 96;
const PREVIEW_TRAILING_BYTES: usize = 150;

fn error_response(error_type: &str) -> Responses {
    Responses::ErrorResponse(responses::MethodError {
        type_: error_type.to_owned(),
        description: None,
    })
}

/// Collect the searchable strings from an Email/query filter: the text-like
/// condition values plus any header filter value.
fn collect_filter_terms(filter: &Value, terms: &mut Vec<String>) {
    let Some(object) = filter.as_object() else {
        return;
    };
    if let Some(conditions) = object.get("conditions").and_then(Value::as_array) {
        for condition in conditions {
            collect_filter_terms(condition, terms);
        }
        return;
    }
    for property in ["text", "subject", "body", "from", "to", "cc", "bcc"] {
        if let Some(value) = object.get(property).and_then(Value::as_str)
            && !value.is_empty()
        {
            terms.push(value.to_owned());
        }
    }
    if let Some(header) = object.get("header").and_then(Value::as_array)
        && let Some(value) = header.get(1).and_then(Value::as_str)
        && !value.is_empty()
    {
        terms.push(value.to_owned());
    }
}

fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// Mark every occurrence of any term in `text`, leftmost-longest first,
/// HTML-escaping everything around the matches. None when no term matches.
fn mark_snippet(text: &str, terms: &[String]) -> Option<String> {
    if terms.is_empty() {
        return None;
    }
    let mut marked = String::with_capacity(text.len() + 32);
    let mut copied = 0;
    let mut index = 0;
    let mut matched = false;
    while index < text.len() {
        let mut best_length = None;
        for term in terms {
            if term.is_empty() {
                continue;
            }
            let end = index + term.len();
            if end > text.len() {
                continue;
            }
            if let Some(slice) = text.get(index..end)
                && slice.eq_ignore_ascii_case(term)
                && best_length.is_none_or(|best| term.len() > best)
            {
                best_length = Some(term.len());
            }
        }
        if let Some(length) = best_length {
            marked.push_str(&escape_html(&text[copied..index]));
            marked.push_str("<mark>");
            marked.push_str(&escape_html(&text[index..index + length]));
            marked.push_str("</mark>");
            copied = index + length;
            index += length;
            matched = true;
        } else {
            index += 1;
        }
    }
    if !matched {
        return None;
    }
    marked.push_str(&escape_html(&text[copied..]));
    Some(marked)
}

/// The first byte range where any term matches.
fn find_first_match(text: &str, terms: &[String]) -> Option<(usize, usize)> {
    for (start, _) in text.char_indices() {
        for term in terms {
            if term.is_empty() {
                continue;
            }
            let end = start + term.len();
            if end > text.len() {
                continue;
            }
            if let Some(slice) = text.get(start..end)
                && slice.eq_ignore_ascii_case(term)
            {
                return Some((start, end));
            }
        }
    }
    None
}

fn boundary_before(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// The relevant section of the body around the first match, marked and
/// HTML-escaped, never bigger than 255 octets. None when no term matches or
/// the match cannot fit.
fn preview_snippet(text: &str, terms: &[String]) -> Option<String> {
    let (first_start, first_end) = find_first_match(text, terms)?;
    let start = boundary_before(text, first_start.saturating_sub(PREVIEW_CONTEXT_BYTES));
    let mut end = boundary_before(text, (first_end + PREVIEW_TRAILING_BYTES).min(text.len()));
    while end > first_start {
        // Internal newlines are useful context, but the window must not start
        // or end on body whitespace.
        if let Some(marked) =
            mark_snippet(&text[start..end], terms).map(|marked| marked.trim().to_owned())
            && marked.len() <= MAX_PREVIEW_OCTETS
        {
            return Some(marked);
        }
        let next_end = boundary_before(text, end.saturating_sub(1));
        if next_end >= end {
            break;
        }
        end = next_end;
    }
    None
}

fn body_text(email: &Email) -> Option<&str> {
    let part_id = email.text_body.first()?.part_id.as_ref()?;
    let body_value = email.body_values.get(part_id)?;
    Some(&body_value.value)
}

pub async fn get(data: &Data, _api: &API, args: serde_json::Value) -> worker::Result<Responses> {
    let account_id: Id = serde_json::from_value(args["accountId"].clone())?;
    let Some(email_ids) = args["emailIds"].as_array() else {
        return Ok(Responses::ErrorResponse(responses::MethodError {
            type_: "invalidArguments".to_owned(),
            description: Some("emailIds must be an array".to_owned()),
        }));
    };
    if email_ids.len() > MAX_SNIPPET_IDS {
        return Ok(error_response("requestTooLarge"));
    }
    let ids: Vec<Id> = email_ids
        .iter()
        .cloned()
        .map(serde_json::from_value)
        .collect::<Result<_, _>>()?;
    // The filter is the same as for Email/query; a filter the server cannot
    // process is an unsupportedFilter error (RFC 8621 §5.1).
    let mut terms = Vec::new();
    match args.get("filter") {
        None | Some(Value::Null) => {}
        Some(filter) => {
            let Ok(parsed) = serde_json::from_value::<requests::FilterOpCo>(filter.clone()) else {
                return Ok(error_response("unsupportedFilter"));
            };
            if requests::validate_email_filter(&parsed).is_err() {
                return Ok(error_response("unsupportedFilter"));
            }
            collect_filter_terms(filter, &mut terms);
        }
    }
    let request = requests::EmailGetRequest {
        get_request: requests::GetRequest {
            account_id: account_id.clone(),
            ids: Some(ids),
            properties: None,
        },
        body_properties: None,
        fetch_text_body_values: None,
        fetch_html_body_values: None,
        fetch_all_body_values: None,
        max_body_value_bytes: None,
    };
    let (emails, not_found) = data.get_emails(&request).await?;
    let list: Vec<_> = emails
        .into_iter()
        .map(|email| {
            let subject = email
                .subject
                .as_deref()
                .and_then(|subject| mark_snippet(subject, &terms));
            let preview = body_text(&email).and_then(|text| preview_snippet(text, &terms));
            json!({
                "emailId": email.id,
                "subject": subject,
                "preview": preview
            })
        })
        .collect();
    let not_found = if not_found.is_empty() {
        Value::Null
    } else {
        json!(not_found)
    };
    Ok(Responses::JsonResponse(json!({
        "accountId": account_id,
        "list": list,
        "notFound": not_found
    })))
}
