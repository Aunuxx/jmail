use crate::auth::api::API;
use crate::data::{Data, EmailQueryRow};
use crate::mime::decode::decode_encoded_words;
use crate::mime::fields::civil_from_days;
use crate::mime::{
    ParsedMessage, PartContent, PartSpec, build_message, build_structure, decoded_content,
    decompose, encode_address_list, encode_header_text, format_rfc5322_date, header_lookup,
    parse_addresses, parse_http_date, parse_message, parse_message_ids,
};
use crate::types::header_properties::{
    HeaderProperty, form_allowed, header_property_value, parse_header_property,
};
use crate::types::internal::{Id, UTCDate};
use crate::types::objects::{Email, EmailAddress, EmailBodyValue, EmailHeader, Mailbox};
use crate::types::{requests, responses};
use responses::Responses;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

const DEFAULT_EMAIL_PROPERTIES: &[&str] = &[
    "id",
    "blobId",
    "threadId",
    "mailboxIds",
    "keywords",
    "size",
    "receivedAt",
    "messageId",
    "inReplyTo",
    "references",
    "sender",
    "from",
    "to",
    "cc",
    "bcc",
    "replyTo",
    "subject",
    "sentAt",
    "hasAttachment",
    "preview",
    "bodyValues",
    "textBody",
    "htmlBody",
    "attachments",
];

const DEFAULT_BODY_PROPERTIES: &[&str] = &[
    "partId",
    "blobId",
    "size",
    "name",
    "type",
    "charset",
    "disposition",
    "cid",
    "language",
    "location",
];

fn project_body_parts(parts: &mut serde_json::Value, properties: &[String]) {
    match parts {
        serde_json::Value::Array(parts) => {
            for part in parts {
                project_body_parts(part, properties);
            }
        }
        serde_json::Value::Object(object) => {
            object.retain(|property, _| {
                property == "subParts" || properties.iter().any(|requested| requested == property)
            });
            if let Some(sub_parts) = object.get_mut("subParts") {
                project_body_parts(sub_parts, properties);
            }
        }
        _ => {}
    }
}

fn collect_body_part_ids(value: &serde_json::Value, ids: &mut HashSet<String>) {
    match value {
        serde_json::Value::Array(parts) => {
            for part in parts {
                collect_body_part_ids(part, ids);
            }
        }
        serde_json::Value::Object(object) => {
            if let Some(part_id) = object.get("partId").and_then(serde_json::Value::as_str) {
                ids.insert(part_id.to_owned());
            }
            if let Some(sub_parts) = object.get("subParts") {
                collect_body_part_ids(sub_parts, ids);
            }
        }
        _ => {}
    }
}

fn body_part_ids(value: &serde_json::Value) -> HashSet<String> {
    let mut ids = HashSet::new();
    collect_body_part_ids(value, &mut ids);
    ids
}

fn truncate_body_value(value: &mut serde_json::Value, max_bytes: usize) {
    if max_bytes == 0 {
        return;
    }
    let Some(object) = value.as_object_mut() else {
        return;
    };
    let Some(text) = object.get("value").and_then(serde_json::Value::as_str) else {
        return;
    };
    if text.len() <= max_bytes {
        return;
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    object.insert(
        "value".to_owned(),
        serde_json::Value::String(text[..end].to_owned()),
    );
    object.insert("isTruncated".to_owned(), serde_json::Value::Bool(true));
}

pub async fn get(
    data: &Data,
    api: &API,
    args: serde_json::Value,
) -> worker::Result<Responses, worker::Error> {
    let get_request: requests::EmailGetRequest = serde_json::from_value(args)?;
    let (emails, not_found) = data.get_emails(&get_request).await?;
    let state = data.get_state(api, "email").await?;
    let requested_properties = get_request
        .get_request
        .properties
        .as_deref()
        .unwrap_or(&[])
        .to_vec();
    let properties: Vec<String> = if get_request.get_request.properties.is_none() {
        DEFAULT_EMAIL_PROPERTIES
            .iter()
            .map(|property| (*property).to_owned())
            .collect()
    } else {
        requested_properties
    };
    let body_properties: Vec<String> = get_request.body_properties.clone().unwrap_or_else(|| {
        DEFAULT_BODY_PROPERTIES
            .iter()
            .map(|property| (*property).to_owned())
            .collect()
    });
    // header:{name}[:as{form}][:all] properties (RFC 8621 §4.1.3); a
    // forbidden parsed form rejects the whole method call.
    let header_props: Vec<HeaderProperty> = properties
        .iter()
        .map(|property| property.as_str())
        .filter_map(parse_header_property)
        .collect();
    for header_prop in &header_props {
        if let Some(form) = header_prop.form
            && !form_allowed(&header_prop.name, form)
        {
            return Ok(Responses::ErrorResponse(responses::MethodError {
                type_: "invalidArguments".to_owned(),
                description: Some(format!(
                    "Header form is not allowed for field {}",
                    header_prop.name
                )),
            }));
        }
    }
    let list: Vec<_> = emails
        .into_iter()
        .map(|email| {
            let headers = email.headers.clone();
            let mut value = serde_json::to_value(email)?;
            if let Some(properties) = &get_request.get_request.properties {
                if let Some(object) = value.as_object_mut() {
                    object.retain(|property, _| {
                        property == "id" || properties.iter().any(|requested| requested == property)
                    });
                }
            } else if let Some(object) = value.as_object_mut() {
                object.retain(|property, _| {
                    property == "id" || properties.iter().any(|requested| requested == property)
                });
            }
            let mut selected_part_ids = HashSet::new();
            if get_request.fetch_all_body_values.unwrap_or(false)
                && properties.iter().any(|property| property == "bodyValues")
            {
                if let Some(body_structure) = value.get("bodyStructure") {
                    selected_part_ids.extend(body_part_ids(body_structure));
                }
            }
            if get_request.fetch_text_body_values.unwrap_or(false)
                && properties.iter().any(|property| property == "bodyValues")
            {
                if let Some(text_body) = value.get("textBody") {
                    selected_part_ids.extend(body_part_ids(text_body));
                }
            }
            if get_request.fetch_html_body_values.unwrap_or(false)
                && properties.iter().any(|property| property == "bodyValues")
            {
                if let Some(html_body) = value.get("htmlBody") {
                    selected_part_ids.extend(body_part_ids(html_body));
                }
            }
            for property in ["bodyStructure", "textBody", "htmlBody", "attachments"] {
                if let Some(parts) = value.get_mut(property) {
                    project_body_parts(parts, &body_properties);
                }
            }
            if let Some(body_values) = value.get_mut("bodyValues") {
                if selected_part_ids.is_empty() {
                    *body_values = serde_json::json!({});
                } else if let Some(values) = body_values.as_object_mut() {
                    values.retain(|part_id, _| selected_part_ids.contains(part_id));
                    for body_value in values.values_mut() {
                        truncate_body_value(
                            body_value,
                            get_request.max_body_value_bytes.unwrap_or(0) as usize,
                        );
                    }
                }
            }
            // Response keys keep the capitalization used in the request.
            if let Some(object) = value.as_object_mut() {
                for header_prop in &header_props {
                    object.insert(
                        header_prop.raw.clone(),
                        header_property_value(&headers, header_prop),
                    );
                }
            }
            Ok(value)
        })
        .collect::<Result<_, serde_json::Error>>()?;
    Ok(Responses::JsonResponse(serde_json::json!({
        "accountId": get_request.get_request.account_id,
        "state": state,
        "list": list,
        "notFound": not_found
    })))
}

pub async fn changes(
    data: &Data,
    api: &API,
    args: serde_json::Value,
) -> Result<Responses, worker::Error> {
    super::changes::get(data, api, args, "email").await
}

pub async fn query(
    data: &Data,
    api: &API,
    args: serde_json::Value,
) -> Result<Responses, worker::Error> {
    if requests::email_query_has_unknown_argument(&args) {
        return Ok(email_query_error("invalidArguments"));
    }
    let has_unknown_filter_property = requests::email_filter_has_unknown_property(&args);
    let request: requests::EmailQueryRequest = match serde_json::from_value(args.clone()) {
        Ok(request) => request,
        Err(_) => {
            let error_type = if has_unknown_filter_property {
                "unsupportedFilter"
            } else {
                "invalidArguments"
            };
            return Ok(email_query_error(error_type));
        }
    };
    if let Err(error) = request.validate() {
        let error_type = match error {
            requests::EmailQueryValidationError::InvalidArguments => "invalidArguments",
            requests::EmailQueryValidationError::UnsupportedFilter => "unsupportedFilter",
            requests::EmailQueryValidationError::UnsupportedSort => "unsupportedSort",
        };
        return Ok(email_query_error(error_type));
    }
    let rows = data.query_emails(&request).await?;
    let mut seen_threads = HashSet::new();
    let all_ids: Vec<Id> = rows
        .iter()
        .filter(|row| !request.collapse_threads || seen_threads.insert(row.thread_id.clone()))
        .map(|row| row.id.clone())
        .collect();
    let page = match email_query_page(rows, &request) {
        Ok(page) => page,
        Err(error_type) => return Ok(email_query_error(error_type)),
    };
    let query_state = data.get_state(api, "email").await?;
    // Remember the query so Email/queryChanges can re-run it and diff ids.
    let snapshot_args = json!({
        "filter": args.get("filter").cloned().unwrap_or(Value::Null),
        "sort": args.get("sort").cloned().unwrap_or(Value::Null),
        "collapseThreads": request.collapse_threads,
    })
    .to_string();
    let mut hasher = Sha256::new();
    hasher.update(snapshot_args.as_bytes());
    let query_hash = hex::encode(hasher.finalize());
    if let Ok(state_number) = query_state.0.parse::<u64>() {
        data.save_query_snapshot(
            api,
            &request.query_request.account_id,
            "email",
            &query_hash,
            state_number,
            &all_ids,
            &snapshot_args,
        )
        .await?;
    }
    Ok(Responses::QueryResponse(responses::QueryResponse {
        account_id: request.query_request.account_id,
        query_state,
        can_calculate_changes: true,
        position: page.position,
        ids: page.ids,
        total: request.query_request.calculate_total.then_some(page.total),
        limit: page.limit,
    }))
}

#[derive(Debug)]
struct EmailQueryPage {
    ids: Vec<crate::types::internal::Id>,
    position: u32,
    total: u32,
    limit: Option<u32>,
}

fn email_query_page(
    rows: Vec<EmailQueryRow>,
    request: &requests::EmailQueryRequest,
) -> Result<EmailQueryPage, &'static str> {
    let mut seen_threads = HashSet::new();
    let ids = rows
        .into_iter()
        .filter(|row| !request.collapse_threads || seen_threads.insert(row.thread_id.clone()))
        .map(|row| row.id)
        .collect::<Vec<_>>();
    let total = u32::try_from(ids.len()).unwrap_or(u32::MAX);
    let query = &request.query_request;
    let start = if let Some(anchor) = &query.anchor {
        let anchor_position = ids
            .iter()
            .position(|id| id == anchor)
            .ok_or("anchorNotFound")?;
        i64::try_from(anchor_position)
            .unwrap_or(i64::MAX)
            .saturating_add(i64::from(query.anchor_offset.unwrap_or_default()))
            .max(0)
    } else if query.position < 0 {
        i64::from(total)
            .saturating_add(i64::from(query.position))
            .max(0)
    } else {
        i64::from(query.position)
    };
    let position = u32::try_from(start).unwrap_or(u32::MAX);
    let start_index = usize::try_from(start).unwrap_or(usize::MAX).min(ids.len());
    let remaining = ids.len() - start_index;
    let limit = query.limit.map(|limit| limit.min(500));
    let end_index = start_index
        .saturating_add(limit.map_or(remaining, |limit| limit as usize))
        .min(ids.len());
    Ok(EmailQueryPage {
        ids: ids[start_index..end_index].to_vec(),
        position,
        total,
        limit: query.limit.filter(|limit| *limit > 500).map(|_| 500),
    })
}

fn email_query_error(error_type: &str) -> Responses {
    Responses::ErrorResponse(responses::MethodError {
        type_: error_type.to_owned(),
        description: None,
    })
}

pub async fn set(
    data: &Data,
    api: &API,
    args: serde_json::Value,
) -> Result<Responses, worker::Error> {
    let Some(account_id) = args
        .get("accountId")
        .cloned()
        .and_then(|value| serde_json::from_value::<crate::types::internal::Id>(value).ok())
    else {
        return Ok(email_set_error(
            "invalidArguments",
            Some("accountId is required"),
        ));
    };
    let old_state = data.get_state(api, "email").await?;
    if args
        .get("ifInState")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|state| state != old_state.0)
    {
        return Ok(email_set_error("stateMismatch", None));
    }

    let current = data.get_all_mailboxes(&account_id).await?;
    let mailbox_ids: HashSet<_> = current.iter().map(|mailbox| mailbox.id.clone()).collect();
    let default_mailbox_ids = default_create_mailbox_ids(&current);
    let mut created = serde_json::Map::new();
    let mut not_created = serde_json::Map::new();
    let mut updated = serde_json::Map::new();
    let mut not_updated = serde_json::Map::new();
    let mut destroyed = Vec::new();
    let mut not_destroyed = serde_json::Map::new();

    if let Some(create) = args.get("create").and_then(serde_json::Value::as_object) {
        for (creation_id, value) in create {
            let Some(object) = value.as_object() else {
                not_created.insert(
                    creation_id.clone(),
                    serde_json::json!({"type":"invalidProperties"}),
                );
                continue;
            };
            match create_email(data, api, &account_id, object, &mailbox_ids, &default_mailbox_ids)
                .await
            {
                Ok(creation) => {
                    created.insert(creation_id.clone(), creation);
                }
                Err(error) => {
                    not_created.insert(creation_id.clone(), error.to_set_error());
                }
            }
        }
    }

    if let Some(updates) = args.get("update").and_then(serde_json::Value::as_object) {
        let requested_ids = updates
            .keys()
            .filter_map(|id| crate::types::internal::Id::try_from(id.clone()).ok())
            .collect::<Vec<_>>();
        let get_request = requests::EmailGetRequest {
            get_request: requests::GetRequest {
                account_id: account_id.clone(),
                ids: Some(requested_ids),
                properties: None,
            },
            body_properties: None,
            fetch_text_body_values: None,
            fetch_html_body_values: None,
            fetch_all_body_values: None,
            max_body_value_bytes: None,
        };
        let (emails, _) = data.get_emails(&get_request).await?;
        for (id, patch) in updates {
            let Ok(email_id) = crate::types::internal::Id::try_from(id.clone()) else {
                not_updated.insert(id.clone(), serde_json::json!({"type":"notFound"}));
                continue;
            };
            let Some(mut email) = emails.iter().find(|email| email.id == email_id).cloned() else {
                not_updated.insert(id.clone(), serde_json::json!({"type":"notFound"}));
                continue;
            };
            let previous_mailbox_ids = email
                .mailbox_ids
                .iter()
                .filter(|(_, included)| **included)
                .map(|(mailbox_id, _)| mailbox_id.clone())
                .collect::<HashSet<_>>();
            let previous_seen = email.keywords.get("$seen").copied().unwrap_or(false);
            let Some(patch) = patch.as_object() else {
                not_updated.insert(id.clone(), serde_json::json!({"type":"invalidProperties"}));
                continue;
            };
            let mut changed_properties = Vec::new();
            let mut invalid_properties = Vec::new();
            for (property, value) in patch {
                match property.as_str() {
                    "mailboxIds" => {
                        // RFC 8620 §3.4 and §5.3: an object-valued patch merges
                        // into the stored object.  true adds a membership, false
                        // and null remove it, and Mailboxes the patch leaves out
                        // keep whatever they had.
                        let Some(values) = value.as_object() else {
                            mark_invalid(&mut invalid_properties, property);
                            continue;
                        };
                        let mut changed = false;
                        for (mailbox_id, is_present) in values {
                            let Ok(mailbox_id) =
                                crate::types::internal::Id::try_from(mailbox_id.clone())
                            else {
                                mark_invalid(&mut invalid_properties, property);
                                continue;
                            };
                            if !mailbox_ids.contains(&mailbox_id) {
                                mark_invalid(&mut invalid_properties, property);
                                continue;
                            }
                            let present = match is_present {
                                serde_json::Value::Bool(present) => *present,
                                serde_json::Value::Null => false,
                                _ => {
                                    mark_invalid(&mut invalid_properties, property);
                                    continue;
                                }
                            };
                            changed |= if present {
                                email.mailbox_ids.insert(mailbox_id, true) != Some(true)
                            } else {
                                email.mailbox_ids.remove(&mailbox_id).is_some()
                            };
                        }
                        if changed {
                            changed_properties.push("mailboxIds".to_owned());
                        }
                    }
                    "keywords" => {
                        let Some(values) = value.as_object() else {
                            mark_invalid(&mut invalid_properties, property);
                            continue;
                        };
                        let mut changed = false;
                        for (keyword, is_present) in values {
                            if !valid_keyword(keyword) {
                                mark_invalid(&mut invalid_properties, property);
                                continue;
                            }
                            let present = match is_present {
                                serde_json::Value::Bool(present) => *present,
                                serde_json::Value::Null => false,
                                _ => {
                                    mark_invalid(&mut invalid_properties, property);
                                    continue;
                                }
                            };
                            changed |= if present {
                                email.keywords.insert(keyword.clone(), true) != Some(true)
                            } else {
                                email.keywords.remove(keyword).is_some()
                            };
                        }
                        if changed {
                            changed_properties.push("keywords".to_owned());
                        }
                    }
                    property if property.starts_with("mailboxIds/") => {
                        let raw_id = property.trim_start_matches("mailboxIds/");
                        let mailbox_id = unescape_json_pointer(raw_id);
                        let Ok(mailbox_id) = crate::types::internal::Id::try_from(mailbox_id)
                        else {
                            mark_invalid(&mut invalid_properties, property);
                            continue;
                        };
                        // RFC 8620 §5.3: a null patch value removes the entry;
                        // when it is absent already, the patch is a no-op.
                        let remove = match value {
                            serde_json::Value::Null | serde_json::Value::Bool(false) => true,
                            serde_json::Value::Bool(true) => false,
                            _ => {
                                mark_invalid(&mut invalid_properties, property);
                                continue;
                            }
                        };
                        if !mailbox_ids.contains(&mailbox_id) {
                            mark_invalid(&mut invalid_properties, property);
                            continue;
                        }
                        let existed = email.mailbox_ids.remove(&mailbox_id).is_some();
                        if !remove {
                            email.mailbox_ids.insert(mailbox_id, true);
                        }
                        if existed || !remove {
                            changed_properties.push(property.to_owned());
                        }
                    }
                    property if property.starts_with("keywords/") => {
                        let keyword =
                            unescape_json_pointer(property.trim_start_matches("keywords/"));
                        if !valid_keyword(&keyword) {
                            mark_invalid(&mut invalid_properties, property);
                            continue;
                        }
                        let remove = match value {
                            serde_json::Value::Null | serde_json::Value::Bool(false) => true,
                            serde_json::Value::Bool(true) => false,
                            _ => {
                                mark_invalid(&mut invalid_properties, property);
                                continue;
                            }
                        };
                        let existed = email.keywords.remove(&keyword).is_some();
                        if !remove {
                            email.keywords.insert(keyword, true);
                        }
                        if existed || !remove {
                            changed_properties.push(property.to_owned());
                        }
                    }
                    _ => mark_invalid(&mut invalid_properties, property),
                }
            }
            if !invalid_properties.is_empty() {
                not_updated.insert(
                    id.clone(),
                    serde_json::json!({"type":"invalidProperties","properties":invalid_properties}),
                );
                continue;
            }
            // Checked once the whole patch is applied: a move removes one
            // mailbox and adds another in the same patch, so the email is
            // briefly mailbox-less partway through the loop.  An Email with no
            // Mailbox is unreachable through Email/get, so it is rejected
            // rather than left as a row nothing can find.
            if !email.mailbox_ids.values().any(|present| *present) {
                not_updated.insert(
                    id.clone(),
                    serde_json::json!({"type":"invalidProperties","properties":["mailboxIds"]}),
                );
                continue;
            }
            if changed_properties.is_empty() {
                updated.insert(id.clone(), serde_json::Value::Null);
                continue;
            }
            if !data.save_email_update(&account_id, &email).await? {
                not_updated.insert(id.clone(), serde_json::json!({"type":"notFound"}));
                continue;
            }
            data.record_change(
                api,
                &account_id,
                "email",
                &email_id,
                "updated",
                Some(&changed_properties),
            )
            .await?;
            let new_mailbox_ids = email
                .mailbox_ids
                .iter()
                .filter(|(_, included)| **included)
                .map(|(mailbox_id, _)| mailbox_id.clone())
                .collect::<HashSet<_>>();
            let membership_changed = previous_mailbox_ids != new_mailbox_ids;
            let seen_changed =
                previous_seen != email.keywords.get("$seen").copied().unwrap_or(false);
            if membership_changed || seen_changed {
                let mut affected_mailboxes = previous_mailbox_ids;
                affected_mailboxes.extend(new_mailbox_ids);
                let properties = if membership_changed {
                    vec![
                        "totalEmails".to_owned(),
                        "unreadEmails".to_owned(),
                        "totalThreads".to_owned(),
                        "unreadThreads".to_owned(),
                    ]
                } else {
                    vec!["unreadEmails".to_owned(), "unreadThreads".to_owned()]
                };
                for mailbox_id in affected_mailboxes {
                    data.record_change(
                        api,
                        &account_id,
                        "mailbox",
                        &mailbox_id,
                        "updated",
                        Some(&properties),
                    )
                    .await?;
                }
            }
            // RFC 8620 3.4: an "updated" value is a Foo object holding only
            // properties that changed outside the PatchObject, or null.  A
            // patch never changes anything else, so this stays null.
            updated.insert(id.clone(), serde_json::Value::Null);
        }
    }

    if let Some(ids) = args.get("destroy").and_then(serde_json::Value::as_array) {
        for id in ids {
            let Some(id) = id.as_str() else {
                return Ok(email_set_error(
                    "invalidArguments",
                    Some("destroy must contain IDs"),
                ));
            };
            let Ok(email_id) = crate::types::internal::Id::try_from(id.to_owned()) else {
                not_destroyed.insert(id.to_owned(), serde_json::json!({"type":"notFound"}));
                continue;
            };
            let get_request = requests::EmailGetRequest {
                get_request: requests::GetRequest {
                    account_id: account_id.clone(),
                    ids: Some(vec![email_id.clone()]),
                    properties: None,
                },
                body_properties: None,
                fetch_text_body_values: None,
                fetch_html_body_values: None,
                fetch_all_body_values: None,
                max_body_value_bytes: None,
            };
            let (existing_emails, _) = data.get_emails(&get_request).await?;
            let Some(email) = existing_emails.first() else {
                not_destroyed.insert(id.to_owned(), serde_json::json!({"type":"notFound"}));
                continue;
            };
            let thread_id = email.thread_id.clone();
            let mailbox_ids = email
                .mailbox_ids
                .iter()
                .filter(|(_, included)| **included)
                .map(|(mailbox_id, _)| mailbox_id.clone())
                .collect::<HashSet<_>>();
            if data.delete_email(&account_id, &email_id).await? {
                data.record_change(api, &account_id, "email", &email_id, "destroyed", None)
                    .await?;
                let mailbox_properties = vec![
                    "totalEmails".to_owned(),
                    "unreadEmails".to_owned(),
                    "totalThreads".to_owned(),
                    "unreadThreads".to_owned(),
                ];
                for mailbox_id in mailbox_ids {
                    data.record_change(
                        api,
                        &account_id,
                        "mailbox",
                        &mailbox_id,
                        "updated",
                        Some(&mailbox_properties),
                    )
                    .await?;
                }
                let (threads, _) = data
                    .get_threads(&account_id, Some(std::slice::from_ref(&thread_id)))
                    .await?;
                let thread_change = if threads.is_empty() {
                    "destroyed"
                } else {
                    "updated"
                };
                data.record_change(api, &account_id, "thread", &thread_id, thread_change, None)
                    .await?;
                destroyed.push(email_id);
            } else {
                not_destroyed.insert(id.to_owned(), serde_json::json!({"type":"notFound"}));
            }
        }
    }

    Ok(Responses::JsonResponse(serde_json::json!({
        "accountId": account_id,
        "oldState": old_state,
        "newState": data.get_state(api, "email").await?,
        "created": created,
        "notCreated": not_created,
        "updated": updated,
        "notUpdated": not_updated,
        "destroyed": destroyed,
        "notDestroyed": not_destroyed
    })))
}

/// Record a rejected patch property once.  A patch may name the same
/// object-valued property several times over, and an invalidProperties
/// response lists each offending property a single time.
fn mark_invalid(invalid_properties: &mut Vec<String>, property: &str) {
    if !invalid_properties.iter().any(|name| name == property) {
        invalid_properties.push(property.to_owned());
    }
}

fn email_set_error(error_type: &str, description: Option<&str>) -> Responses {
    Responses::ErrorResponse(responses::MethodError {
        type_: error_type.to_owned(),
        description: description.map(str::to_owned),
    })
}

fn valid_keyword(keyword: &str) -> bool {
    if keyword.is_empty() || keyword.chars().any(char::is_control) {
        return false;
    }
    if keyword.starts_with('$') {
        matches!(
            keyword,
            "$seen" | "$flagged" | "$answered" | "$draft" | "$forwarded" | "$junk"
        )
    } else {
        !keyword.starts_with('\\') && !keyword.contains(' ')
    }
}

fn unescape_json_pointer(value: &str) -> String {
    value.replace("~1", "/").replace("~0", "~")
}

fn method_error(error_type: &str, description: Option<&str>) -> Responses {
    Responses::ErrorResponse(responses::MethodError {
        type_: error_type.to_owned(),
        description: description.map(str::to_owned),
    })
}

pub(crate) fn now_utc_date() -> UTCDate {
    utc_date_from_millis(worker::js_sys::Date::now() as i64)
}

fn utc_date_from_millis(millis: i64) -> UTCDate {
    let days = millis.div_euclid(86_400_000);
    let secs_of_day = millis.rem_euclid(86_400_000) / 1000;
    let (year, month, day) = civil_from_days(days);
    UTCDate(format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        secs_of_day % 60
    ))
}

/// Properties settable on Email/set creation besides header field
/// properties (RFC 8621 §4.6).
const CREATE_PROPERTIES: &[&str] = &[
    "mailboxIds",
    "keywords",
    "preview",
    "textBody",
    "htmlBody",
    "attachments",
    "bodyStructure",
    "bodyValues",
    "receivedAt",
];

/// Convenience header properties and the header field each represents.
const HEADER_PROPERTIES: &[(&str, &str)] = &[
    ("from", "From"),
    ("to", "To"),
    ("cc", "Cc"),
    ("bcc", "Bcc"),
    ("sender", "Sender"),
    ("replyTo", "Reply-To"),
    ("subject", "Subject"),
    ("sentAt", "Date"),
    ("messageId", "Message-ID"),
    ("inReplyTo", "In-Reply-To"),
    ("references", "References"),
];

const PART_PROPERTIES: &[&str] = &[
    "partId",
    "blobId",
    "type",
    "charset",
    "name",
    "disposition",
    "cid",
    "language",
    "location",
    "subParts",
];

enum CreateError {
    InvalidProperties(Vec<String>),
    BlobNotFound(Vec<Id>),
    ServerFail(String),
}

impl CreateError {
    fn to_set_error(self) -> Value {
        match self {
            CreateError::InvalidProperties(properties) => {
                json!({"type": "invalidProperties", "properties": properties})
            }
            CreateError::BlobNotFound(not_found) => {
                json!({"type": "blobNotFound", "notFound": not_found})
            }
            CreateError::ServerFail(description) => {
                json!({"type": "serverFail", "description": description})
            }
        }
    }
}

/// Mailbox a newly created Email lands in when the client names none.
/// Prefers the inbox role so a multi-mailbox account still defaults to the
/// inbox; falls back to the first mailbox because a seeded account may leave
/// `role` unset on its inbox.
fn default_create_mailbox_ids(mailboxes: &[Mailbox]) -> HashMap<Id, bool> {
    mailboxes
        .iter()
        .find(|mailbox| mailbox.roll.as_deref() == Some("inbox"))
        .or_else(|| mailboxes.first())
        .map(|mailbox| {
            let mut map = HashMap::new();
            map.insert(mailbox.id.clone(), true);
            map
        })
        .unwrap_or_default()
}

fn parse_create_mailbox_ids(
    value: Option<&Value>,
    valid_mailbox_ids: &HashSet<Id>,
    default_mailbox_ids: &HashMap<Id, bool>,
) -> Result<HashMap<Id, bool>, CreateError> {
    let invalid = || CreateError::InvalidProperties(vec!["mailboxIds".to_owned()]);
    // An empty default means the account has no mailboxes to fall back to.
    let defaulted = || {
        if default_mailbox_ids.is_empty() {
            Err(invalid())
        } else {
            Ok(default_mailbox_ids.clone())
        }
    };
    let Some(object) = value.and_then(Value::as_object) else {
        return defaulted();
    };
    if object.is_empty() {
        return defaulted();
    }
    let mut mailbox_ids = HashMap::new();
    for (mailbox_id, present) in object {
        let Ok(id) = Id::try_from(mailbox_id.clone()) else {
            return Err(invalid());
        };
        let Some(present) = present.as_bool() else {
            return Err(invalid());
        };
        if !valid_mailbox_ids.contains(&id) {
            return Err(invalid());
        }
        if present {
            mailbox_ids.insert(id, true);
        }
    }
    if mailbox_ids.is_empty() {
        // An Email must be in at least one Mailbox.
        return Err(invalid());
    }
    Ok(mailbox_ids)
}

fn parse_create_keywords(value: Option<&Value>) -> Result<HashMap<String, bool>, CreateError> {
    let Some(value) = value else {
        return Ok(HashMap::new());
    };
    let invalid = || CreateError::InvalidProperties(vec!["keywords".to_owned()]);
    let Some(object) = value.as_object() else {
        return Err(invalid());
    };
    let mut keywords = HashMap::new();
    for (keyword, present) in object {
        if !valid_keyword(keyword) || !present.is_boolean() {
            return Err(invalid());
        }
        if present.as_bool() == Some(true) {
            keywords.insert(keyword.clone(), true);
        }
    }
    Ok(keywords)
}

fn wrap_angle_bracketed(ids: &[Value]) -> Result<String, CreateError> {
    let mut wrapped = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(id) = id.as_str() else {
            return Err(CreateError::InvalidProperties(Vec::new()));
        };
        wrapped.push(format!("<{}>", id.trim_matches(|c| c == '<' || c == '>')));
    }
    Ok(wrapped.join(" "))
}

fn encode_convenience_value(property: &str, value: &Value) -> Result<String, CreateError> {
    let invalid = || CreateError::InvalidProperties(vec![property.to_owned()]);
    match property {
        "from" | "to" | "cc" | "bcc" | "sender" | "replyTo" => {
            let addresses: Vec<EmailAddress> =
                serde_json::from_value(value.clone()).map_err(|_| invalid())?;
            Ok(encode_address_list(&addresses))
        }
        "subject" => value
            .as_str()
            .map(|value| encode_header_text(value))
            .ok_or_else(invalid),
        "sentAt" => {
            let value = value.as_str().ok_or_else(invalid)?;
            UTCDate::try_from(value.to_owned())
                .map(|date| format_rfc5322_date(&date.0))
                .map_err(|_| invalid())
        }
        "messageId" | "inReplyTo" | "references" => {
            let Some(items) = value.as_array() else {
                return Err(invalid());
            };
            wrap_angle_bracketed(items).map_err(|_| invalid())
        }
        _ => Err(invalid()),
    }
}

fn encode_header_value(
    header_property: &HeaderProperty,
    value: &Value,
) -> Result<String, CreateError> {
    use crate::types::header_properties::HeaderForm;
    let invalid = || CreateError::InvalidProperties(vec![header_property.raw.clone()]);
    match header_property.form {
        None | Some(HeaderForm::Text) => value
            .as_str()
            .map(|value| encode_header_text(value))
            .ok_or_else(invalid),
        Some(HeaderForm::Addresses) => {
            let addresses: Vec<EmailAddress> =
                serde_json::from_value(value.clone()).map_err(|_| invalid())?;
            Ok(encode_address_list(&addresses))
        }
        Some(HeaderForm::MessageIds) => {
            let items = match value {
                Value::Array(items) => items.clone(),
                Value::String(_) => vec![value.clone()],
                _ => return Err(invalid()),
            };
            wrap_angle_bracketed(&items).map_err(|_| invalid())
        }
        Some(HeaderForm::Date) => {
            let value = value.as_str().ok_or_else(invalid)?;
            Ok(match UTCDate::try_from(value.to_owned()) {
                Ok(date) => format_rfc5322_date(&date.0),
                Err(_) => value.to_owned(),
            })
        }
        Some(HeaderForm::Urls) => {
            let items = match value {
                Value::Array(items) => items.clone(),
                Value::String(_) => vec![value.clone()],
                _ => return Err(invalid()),
            };
            let mut urls = Vec::with_capacity(items.len());
            for item in items {
                let Some(url) = item.as_str() else {
                    return Err(invalid());
                };
                urls.push(format!("<{}>", url.trim_matches(|c| c == '<' || c == '>')));
            }
            Ok(urls.join(", "))
        }
        Some(HeaderForm::GroupedAddresses) => Err(invalid()),
    }
}

fn collect_part_blob_ids(value: &Value, blob_ids: &mut Vec<String>) {
    match value {
        Value::Array(items) => {
            for item in items {
                collect_part_blob_ids(item, blob_ids);
            }
        }
        Value::Object(object) => {
            if let Some(blob_id) = object.get("blobId").and_then(Value::as_str) {
                blob_ids.push(blob_id.to_owned());
            }
            if let Some(sub_parts) = object.get("subParts") {
                collect_part_blob_ids(sub_parts, blob_ids);
            }
        }
        _ => {}
    }
}

fn part_spec_from_value(
    value: &Value,
    body_values: Option<&Map<String, Value>>,
    blobs: &HashMap<String, Vec<u8>>,
) -> Result<PartSpec, CreateError> {
    let Some(object) = value.as_object() else {
        return Err(CreateError::InvalidProperties(Vec::new()));
    };
    for key in object.keys() {
        if !PART_PROPERTIES.contains(&key.as_str()) {
            return Err(CreateError::InvalidProperties(vec![key.clone()]));
        }
    }
    let Some(content_type) = object.get("type").and_then(Value::as_str) else {
        return Err(CreateError::InvalidProperties(vec!["type".to_owned()]));
    };
    let content_type = content_type.to_owned();
    let is_multipart = content_type.starts_with("multipart/");
    let part_id = object.get("partId").and_then(Value::as_str);
    let blob_id = object.get("blobId").and_then(Value::as_str);
    let charset = object.get("charset").and_then(Value::as_str);
    if !is_multipart {
        if part_id.is_some() == blob_id.is_some() {
            return Err(CreateError::InvalidProperties(vec![
                "partId".to_owned(),
                "blobId".to_owned(),
            ]));
        }
        if part_id.is_some() && charset.is_some() {
            // charset must be omitted when a partId is given.
            return Err(CreateError::InvalidProperties(vec!["charset".to_owned()]));
        }
    }
    let (content, sub_parts) = if is_multipart {
        let Some(sub_values) = object.get("subParts").and_then(Value::as_array) else {
            return Err(CreateError::InvalidProperties(vec!["subParts".to_owned()]));
        };
        let mut sub_parts = Vec::with_capacity(sub_values.len());
        for sub_value in sub_values {
            sub_parts.push(part_spec_from_value(sub_value, body_values, blobs)?);
        }
        (PartContent::Empty, sub_parts)
    } else if let Some(blob_id) = blob_id {
        let Some(bytes) = blobs.get(blob_id) else {
            return Err(CreateError::InvalidProperties(vec!["blobId".to_owned()]));
        };
        (PartContent::Bytes(bytes.clone()), Vec::new())
    } else {
        let Some(part_id) = part_id else {
            return Err(CreateError::InvalidProperties(Vec::new()));
        };
        let Some(body_value) = body_values.and_then(|values| values.get(part_id)) else {
            // A partId must be present in the bodyValues property.
            return Err(CreateError::InvalidProperties(vec!["partId".to_owned()]));
        };
        for flag in ["isEncodingProblem", "isTruncated"] {
            if body_value.get(flag).and_then(Value::as_bool) == Some(true) {
                return Err(CreateError::InvalidProperties(vec![
                    "bodyValues".to_owned(),
                ]));
            }
        }
        let Some(text) = body_value.get("value").and_then(Value::as_str) else {
            return Err(CreateError::InvalidProperties(vec![
                "bodyValues".to_owned(),
            ]));
        };
        (PartContent::Text(text.to_owned()), Vec::new())
    };
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok(PartSpec {
        content_type,
        charset: charset.map(str::to_owned),
        name: name.clone(),
        disposition: object
            .get("disposition")
            .and_then(Value::as_str)
            .map(str::to_owned),
        filename: name,
        cid: object.get("cid").and_then(Value::as_str).map(str::to_owned),
        language: object
            .get("language")
            .and_then(Value::as_array)
            .map(|tags| {
                tags.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(",")
            }),
        location: object
            .get("location")
            .and_then(Value::as_str)
            .map(str::to_owned),
        extra_headers: Vec::new(),
        content,
        sub_parts,
    })
}

fn multipart_spec(content_type: &str, sub_parts: Vec<PartSpec>) -> PartSpec {
    PartSpec {
        content_type: content_type.to_owned(),
        charset: None,
        name: None,
        disposition: None,
        filename: None,
        cid: None,
        language: None,
        location: None,
        extra_headers: Vec::new(),
        content: PartContent::Empty,
        sub_parts,
    }
}

fn build_root_part(
    properties: &Map<String, Value>,
    body_values: Option<&Map<String, Value>>,
    blobs: &HashMap<String, Vec<u8>>,
) -> Result<Option<PartSpec>, CreateError> {
    if properties.contains_key("bodyStructure")
        && (properties.contains_key("textBody")
            || properties.contains_key("htmlBody")
            || properties.contains_key("attachments"))
    {
        return Err(CreateError::InvalidProperties(vec![
            "bodyStructure".to_owned(),
            "textBody".to_owned(),
            "htmlBody".to_owned(),
            "attachments".to_owned(),
        ]));
    }
    if let Some(structure) = properties.get("bodyStructure") {
        return Ok(Some(part_spec_from_value(structure, body_values, blobs)?));
    }
    let mut body_parts = Vec::new();
    if let Some(text_body) = properties.get("textBody") {
        let Some(parts) = text_body.as_array() else {
            return Err(CreateError::InvalidProperties(vec!["textBody".to_owned()]));
        };
        if parts.len() != 1 {
            return Err(CreateError::InvalidProperties(vec!["textBody".to_owned()]));
        }
        let part = part_spec_from_value(&parts[0], body_values, blobs)?;
        if part.content_type != "text/plain" {
            return Err(CreateError::InvalidProperties(vec!["textBody".to_owned()]));
        }
        body_parts.push(part);
    }
    if let Some(html_body) = properties.get("htmlBody") {
        let Some(parts) = html_body.as_array() else {
            return Err(CreateError::InvalidProperties(vec!["htmlBody".to_owned()]));
        };
        if parts.len() != 1 {
            return Err(CreateError::InvalidProperties(vec!["htmlBody".to_owned()]));
        }
        let part = part_spec_from_value(&parts[0], body_values, blobs)?;
        if part.content_type != "text/html" {
            return Err(CreateError::InvalidProperties(vec!["htmlBody".to_owned()]));
        }
        body_parts.push(part);
    }
    let mut attachment_parts = Vec::new();
    if let Some(attachments) = properties.get("attachments") {
        let Some(parts) = attachments.as_array() else {
            return Err(CreateError::InvalidProperties(vec![
                "attachments".to_owned(),
            ]));
        };
        for part_value in parts {
            attachment_parts.push(part_spec_from_value(part_value, body_values, blobs)?);
        }
    }
    match (body_parts.len(), attachment_parts.len()) {
        (1, 0) => Ok(Some(body_parts.pop().expect("one body part"))),
        (0, 0) => Ok(None),
        _ => {
            let mut sub_parts = body_parts;
            if sub_parts.len() == 2 {
                sub_parts = vec![multipart_spec("multipart/alternative", sub_parts)];
            }
            sub_parts.extend(attachment_parts);
            Ok(Some(multipart_spec("multipart/mixed", sub_parts)))
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn create_email(
    data: &Data,
    api: &API,
    account_id: &Id,
    properties: &Map<String, Value>,
    valid_mailbox_ids: &HashSet<Id>,
    default_mailbox_ids: &HashMap<Id, bool>,
) -> Result<Value, CreateError> {
    let mailbox_ids = parse_create_mailbox_ids(
        properties.get("mailboxIds"),
        valid_mailbox_ids,
        default_mailbox_ids,
    )?;
    let keywords = parse_create_keywords(properties.get("keywords"))?;

    // Header fields from convenience properties and header:{name} properties.
    let mut header_fields: Vec<(String, String)> = Vec::new();
    let mut seen_fields: HashSet<String> = HashSet::new();
    let mut invalid_properties = Vec::new();
    for (property, value) in properties {
        if let Some((_, header_name)) = HEADER_PROPERTIES
            .iter()
            .find(|(name, _)| *name == property.as_str())
        {
            if !seen_fields.insert(header_name.to_ascii_lowercase()) {
                invalid_properties.push(property.clone());
                continue;
            }
            header_fields.push((
                (*header_name).to_owned(),
                encode_convenience_value(property, value)?,
            ));
            continue;
        }
        if property.starts_with("header:") {
            let Some(header_property) = parse_header_property(property) else {
                invalid_properties.push(property.clone());
                continue;
            };
            if header_property
                .name
                .to_ascii_lowercase()
                .starts_with("content-")
            {
                // Content-* fields belong on parts, not the Email object.
                return Err(CreateError::InvalidProperties(vec![property.clone()]));
            }
            if let Some(form) = header_property.form
                && !form_allowed(&header_property.name, form)
            {
                return Err(CreateError::InvalidProperties(vec![property.clone()]));
            }
            if !seen_fields.insert(header_property.name.to_ascii_lowercase()) {
                invalid_properties.push(property.clone());
                continue;
            }
            header_fields.push((
                header_property.name.clone(),
                encode_header_value(&header_property, value)?,
            ));
            continue;
        }
        if property == "headers" {
            // The headers property must not be given on creation.
            return Err(CreateError::InvalidProperties(vec![property.clone()]));
        }
        if CREATE_PROPERTIES.contains(&property.as_str()) {
            continue;
        }
        invalid_properties.push(property.clone());
    }
    if !invalid_properties.is_empty() {
        return Err(CreateError::InvalidProperties(invalid_properties));
    }

    let email_id = data
        .new_id("E")
        .await
        .map_err(|error| CreateError::ServerFail(error.to_string()))?;
    let accounts = data
        .get_accounts(api)
        .await
        .map_err(|error| CreateError::ServerFail(error.to_string()))?;
    let account_email = accounts
        .iter()
        .find(|account| account.id == account_id.0)
        .map(|account| account.email.clone())
        .unwrap_or_default();
    // Outbound submission requires the From header to match the envelope
    // sender, so a draft without one can never be sent.
    if account_email.contains('@')
        && !header_fields
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("From"))
    {
        header_fields.push(("From".to_owned(), account_email.clone()));
    }
    if !header_fields
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("Message-ID"))
    {
        let domain = account_email
            .split('@')
            .nth(1)
            .map(str::to_owned)
            .unwrap_or_else(|| "jmail.local".to_owned());
        header_fields.push((
            "Message-ID".to_owned(),
            format!("<{}@{}>", email_id.0, domain),
        ));
    }
    if !header_fields
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("Date"))
    {
        header_fields.push(("Date".to_owned(), format_rfc5322_date(&now_utc_date().0)));
    }

    // Every blob referenced by a body part must exist.
    let mut blob_id_list = Vec::new();
    for property in ["bodyStructure", "textBody", "htmlBody", "attachments"] {
        if let Some(value) = properties.get(property) {
            collect_part_blob_ids(value, &mut blob_id_list);
        }
    }
    let mut blobs: HashMap<String, Vec<u8>> = HashMap::new();
    let mut missing_blobs = Vec::new();
    for blob_id in blob_id_list {
        let id = Id::try_from(blob_id.clone())
            .map_err(|_| CreateError::InvalidProperties(vec!["blobId".to_owned()]))?;
        match data
            .read_blob(&account_id.0, &blob_id)
            .await
            .map_err(|error| CreateError::ServerFail(error.to_string()))?
        {
            Some(bytes) => {
                blobs.insert(blob_id, bytes);
            }
            None => missing_blobs.push(id),
        }
    }
    if !missing_blobs.is_empty() {
        return Err(CreateError::BlobNotFound(missing_blobs));
    }
    let body_values = properties.get("bodyValues").and_then(Value::as_object);
    let root_part = build_root_part(properties, body_values, &blobs)?;

    let message = build_message(&header_fields, root_part.as_ref(), &email_id.0);
    let blob_id = Data::new_blob_id(&account_id.0, &message);
    data.upload_blob(&account_id.0, &blob_id, message.clone(), "message/rfc822")
        .await
        .map_err(|error| CreateError::ServerFail(error.to_string()))?;
    let Some(parsed) = parse_message(&message) else {
        return Err(CreateError::ServerFail(
            "Generated message failed to parse".to_owned(),
        ));
    };
    let thread_id = data
        .new_id("T")
        .await
        .map_err(|error| CreateError::ServerFail(error.to_string()))?;
    let received_at = properties
        .get("receivedAt")
        .and_then(Value::as_str)
        .and_then(|value| UTCDate::try_from(value.to_owned()).ok())
        .unwrap_or_else(now_utc_date);
    let email = email_from_parsed(
        data,
        account_id,
        email_id.clone(),
        Id::try_from(blob_id.clone()).map_err(|error| CreateError::ServerFail(error))?,
        thread_id,
        received_at,
        keywords,
        mailbox_ids,
        properties
            .get("preview")
            .and_then(Value::as_str)
            .map(str::to_owned),
        &parsed,
        u32::try_from(message.len()).unwrap_or(u32::MAX),
    )
    .await
    .map_err(|error| CreateError::ServerFail(error.to_string()))?;
    data.save_email(account_id, &email)
        .await
        .map_err(|error| CreateError::ServerFail(error.to_string()))?;
    data.record_change(api, account_id, "email", &email_id, "created", None)
        .await
        .map_err(|error| CreateError::ServerFail(error.to_string()))?;
    let mailbox_properties = [
        "totalEmails".to_owned(),
        "unreadEmails".to_owned(),
        "totalThreads".to_owned(),
        "unreadThreads".to_owned(),
    ];
    for mailbox_id in email.mailbox_ids.keys() {
        data.record_change(
            api,
            account_id,
            "mailbox",
            mailbox_id,
            "updated",
            Some(&mailbox_properties),
        )
        .await
        .map_err(|error| CreateError::ServerFail(error.to_string()))?;
    }
    Ok(json!({
        "id": email.id,
        "blobId": email.blob_id,
        "threadId": email.thread_id,
        "size": email.size,
    }))
}

/// Fill in each leaf part's blob id (uploading the decoded content) and
/// collect body values for text parts. Walks the raw and JMAP trees in
/// parallel; both have the same shape by construction.
async fn fill_structure_blobs(
    data: &Data,
    account_id: &Id,
    raw: &crate::mime::RawPart,
    part: &mut crate::types::objects::EmailBodyPart,
    body_values: &mut HashMap<String, EmailBodyValue>,
) -> Result<(), worker::Error> {
    if raw.mime_type.starts_with("multipart/") {
        if let (Some(sub_parts), raw_sub_parts) =
            (part.sub_parts.as_mut(), raw.sub_parts.as_slice())
        {
            for (sub_part, raw_sub_part) in sub_parts.iter_mut().zip(raw_sub_parts) {
                Box::pin(fill_structure_blobs(
                    data,
                    account_id,
                    raw_sub_part,
                    sub_part,
                    body_values,
                ))
                .await?;
            }
        }
        return Ok(());
    }
    let (bytes, cte_problem) = decoded_content(raw);
    let blob_id = Data::new_blob_id(&account_id.0, &bytes);
    data.upload_blob(
        &account_id.0,
        &blob_id,
        bytes.clone(),
        "application/octet-stream",
    )
    .await?;
    part.blob_id = Some(Id::try_from(blob_id).map_err(worker::Error::RustError)?);
    part.size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    if raw.mime_type.starts_with("text/")
        && let Some(part_id) = part.part_id.clone()
    {
        let (text, charset_problem) = crate::mime::body_value_text(raw);
        body_values.insert(
            part_id,
            EmailBodyValue {
                value: text,
                is_encoding_problem: cte_problem || charset_problem,
                is_truncated: false,
            },
        );
    }
    Ok(())
}

/// Builds a stored Email from an already-parsed message: uploads every leaf
/// part as its own blob, derives the JMAP structure/body properties, and
/// parses the address and message-id headers. Shared by Email/set creation and
/// inbound mail delivery.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn email_from_parsed(
    data: &Data,
    account_id: &Id,
    email_id: Id,
    blob_id: Id,
    thread_id: Id,
    received_at: UTCDate,
    keywords: HashMap<String, bool>,
    mailbox_ids: HashMap<Id, bool>,
    preview: Option<String>,
    parsed: &ParsedMessage,
    size: u32,
) -> Result<Email, worker::Error> {
    let mut structure = build_structure(parsed);
    let mut body_values: HashMap<String, EmailBodyValue> = HashMap::new();
    fill_structure_blobs(
        data,
        account_id,
        &parsed.root,
        &mut structure,
        &mut body_values,
    )
    .await?;
    let (text_body, html_body, attachments, has_attachment) = decompose(&structure);
    let parse_addresses_field = |name: &str| -> Option<Vec<EmailAddress>> {
        header_lookup(&parsed.headers, name).map(parse_addresses)
    };
    let parse_ids_field = |name: &str| -> Option<Vec<String>> {
        header_lookup(&parsed.headers, name).and_then(parse_message_ids)
    };
    let preview = preview.unwrap_or_else(|| {
        text_body
            .first()
            .and_then(|part| part.part_id.as_ref())
            .and_then(|part_id| body_values.get(part_id))
            .map(|body_value| {
                let collapsed = body_value
                    .value
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut end = collapsed.len().min(256);
                while !collapsed.is_char_boundary(end) {
                    end -= 1;
                }
                collapsed[..end].to_owned()
            })
            .unwrap_or_default()
    });
    Ok(Email {
        id: email_id,
        blob_id,
        thread_id,
        mailbox_ids,
        keywords,
        size,
        received_at,
        message_id: parse_ids_field("Message-ID"),
        in_reply_to: parse_ids_field("In-Reply-To"),
        references: parse_ids_field("References"),
        sender: parse_addresses_field("Sender"),
        from: parse_addresses_field("From"),
        to: parse_addresses_field("To"),
        cc: parse_addresses_field("Cc"),
        bcc: parse_addresses_field("Bcc"),
        reply_to: parse_addresses_field("Reply-To"),
        subject: header_lookup(&parsed.headers, "Subject").map(decode_encoded_words),
        sent_at: header_lookup(&parsed.headers, "Date")
            .and_then(parse_http_date)
            .map(UTCDate),
        headers: parsed
            .headers
            .iter()
            .map(|(name, value)| EmailHeader {
                name: name.clone(),
                value: value.clone(),
            })
            .collect(),
        body_structure: structure,
        body_values,
        text_body,
        html_body,
        attachments,
        has_attachment,
        preview,
    })
}

/// Email/copy (RFC 8621 §4.7 / RFC 8620 §5.4). Returns the copy response
/// plus, when onSuccessDestroyOriginal is true, the implicit Email/set
/// response destroying the originals. Each response carries its method
/// name because the second one is reported as "Email/set".
pub async fn copy(
    data: &Data,
    api: &API,
    args: serde_json::Value,
) -> worker::Result<Vec<(String, Responses)>, worker::Error> {
    let parse_id = |property: &str| -> Option<Id> {
        args.get(property)
            .and_then(Value::as_str)
            .and_then(|value| Id::try_from(value.to_owned()).ok())
    };
    let Some(from_account_id) = parse_id("fromAccountId") else {
        return Ok(vec![(
            "Email/copy".to_owned(),
            method_error("invalidArguments", Some("fromAccountId is required")),
        )]);
    };
    let Some(account_id) = parse_id("accountId") else {
        return Ok(vec![(
            "Email/copy".to_owned(),
            method_error("invalidArguments", Some("accountId is required")),
        )]);
    };
    if from_account_id == account_id {
        return Ok(vec![(
            "Email/copy".to_owned(),
            method_error(
                "invalidArguments",
                Some("accountId must differ from fromAccountId"),
            ),
        )]);
    }
    let accounts = data.get_accounts(api).await?;
    if !accounts
        .iter()
        .any(|account| account.id == from_account_id.0 && account.can_read)
    {
        return Ok(vec![(
            "Email/copy".to_owned(),
            method_error("accountNotFound", None),
        )]);
    }
    let old_state = data.get_state(api, "email").await?;
    if args
        .get("ifFromInState")
        .and_then(Value::as_str)
        .is_some_and(|state| state != old_state.0)
        || args
            .get("ifInState")
            .and_then(Value::as_str)
            .is_some_and(|state| state != old_state.0)
    {
        return Ok(vec![(
            "Email/copy".to_owned(),
            method_error("stateMismatch", None),
        )]);
    }

    let dest_mailboxes = data.get_all_mailboxes(&account_id).await?;
    let dest_mailbox_ids: HashSet<Id> = dest_mailboxes
        .iter()
        .map(|mailbox| mailbox.id.clone())
        .collect();
    let default_mailbox_ids = default_create_mailbox_ids(&dest_mailboxes);

    let mut created = Map::new();
    let mut not_created = Map::new();
    // (original id, source mailbox ids, thread id) for implicit destroys.
    let mut destroy_candidates: Vec<(Id, Vec<Id>, Id)> = Vec::new();
    if let Some(create) = args.get("create").and_then(Value::as_object) {
        for (creation_id, value) in create {
            let Some(object) = value.as_object() else {
                not_created.insert(creation_id.clone(), json!({"type": "invalidProperties"}));
                continue;
            };
            if object.keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "id" | "mailboxIds" | "keywords" | "receivedAt"
                )
            }) {
                not_created.insert(creation_id.clone(), json!({"type": "invalidProperties"}));
                continue;
            }
            let Some(source_email_id) = object
                .get("id")
                .and_then(Value::as_str)
                .and_then(|value| Id::try_from(value.to_owned()).ok())
            else {
                not_created.insert(
                    creation_id.clone(),
                    json!({"type": "invalidProperties", "properties": ["id"]}),
                );
                continue;
            };
            let get_request = requests::EmailGetRequest {
                get_request: requests::GetRequest {
                    account_id: from_account_id.clone(),
                    ids: Some(vec![source_email_id.clone()]),
                    properties: None,
                },
                body_properties: None,
                fetch_text_body_values: None,
                fetch_html_body_values: None,
                fetch_all_body_values: None,
                max_body_value_bytes: None,
            };
            let (source_emails, _) = data.get_emails(&get_request).await?;
            let Some(source_email) = source_emails.first() else {
                not_created.insert(creation_id.clone(), json!({"type": "notFound"}));
                continue;
            };
            let Some(bytes) = data
                .read_blob(&from_account_id.0, &source_email.blob_id.0)
                .await?
            else {
                not_created.insert(
                    creation_id.clone(),
                    json!({"type": "blobNotFound", "notFound": [source_email.blob_id]}),
                );
                continue;
            };
            let dest_blob_id = Data::new_blob_id(&account_id.0, &bytes);
            if let Some(existing_id) = data.email_id_by_blob(&account_id, &dest_blob_id).await? {
                not_created.insert(
                    creation_id.clone(),
                    json!({"type": "alreadyExists", "existingId": existing_id}),
                );
                continue;
            }
            let mailbox_ids =
                match parse_create_mailbox_ids(
                    object.get("mailboxIds"),
                    &dest_mailbox_ids,
                    &default_mailbox_ids,
                ) {
                    Ok(mailbox_ids) => mailbox_ids,
                    Err(_) => {
                        not_created.insert(
                            creation_id.clone(),
                            json!({"type": "invalidProperties", "properties": ["mailboxIds"]}),
                        );
                        continue;
                    }
                };
            let keywords = match object.get("keywords") {
                Some(value) => match parse_create_keywords(Some(value)) {
                    Ok(keywords) => keywords,
                    Err(_) => {
                        not_created.insert(
                            creation_id.clone(),
                            json!({"type": "invalidProperties", "properties": ["keywords"]}),
                        );
                        continue;
                    }
                },
                None => source_email.keywords.clone(),
            };
            let received_at = match object.get("receivedAt") {
                Some(value) => match value
                    .as_str()
                    .and_then(|value| UTCDate::try_from(value.to_owned()).ok())
                {
                    Some(received_at) => received_at,
                    None => {
                        not_created.insert(
                            creation_id.clone(),
                            json!({"type": "invalidProperties", "properties": ["receivedAt"]}),
                        );
                        continue;
                    }
                },
                None => source_email.received_at.clone(),
            };
            data.upload_blob(&account_id.0, &dest_blob_id, bytes, "message/rfc822")
                .await?;
            let email_id = data.new_id("E").await?;
            let mut email = source_email.clone();
            email.id = email_id.clone();
            email.blob_id = Id::try_from(dest_blob_id.clone())
                .map_err(|error| worker::Error::RustError(error))?;
            email.mailbox_ids = mailbox_ids;
            email.keywords = keywords;
            email.received_at = received_at;
            let source_mailbox_ids = source_email
                .mailbox_ids
                .iter()
                .filter(|(_, included)| **included)
                .map(|(mailbox_id, _)| mailbox_id.clone())
                .collect::<Vec<_>>();
            let source_thread_id = source_email.thread_id.clone();
            data.save_email(&account_id, &email).await?;
            data.record_change(api, &account_id, "email", &email_id, "created", None)
                .await?;
            let mailbox_properties = [
                "totalEmails".to_owned(),
                "unreadEmails".to_owned(),
                "totalThreads".to_owned(),
                "unreadThreads".to_owned(),
            ];
            for mailbox_id in email.mailbox_ids.keys() {
                data.record_change(
                    api,
                    &account_id,
                    "mailbox",
                    mailbox_id,
                    "updated",
                    Some(&mailbox_properties),
                )
                .await?;
            }
            created.insert(
                creation_id.clone(),
                json!({
                    "id": email.id,
                    "blobId": email.blob_id,
                    "threadId": email.thread_id,
                    "size": email.size,
                }),
            );
            destroy_candidates.push((source_email_id, source_mailbox_ids, source_thread_id));
        }
    }
    let new_state = data.get_state(api, "email").await?;
    let mut responses = vec![(
        "Email/copy".to_owned(),
        Responses::JsonResponse(json!({
            "fromAccountId": from_account_id,
            "accountId": account_id,
            "oldState": old_state,
            "newState": new_state,
            "created": if created.is_empty() { Value::Null } else { Value::Object(created) },
            "notCreated": if not_created.is_empty() { Value::Null } else { Value::Object(not_created) },
        })),
    )];
    if args
        .get("onSuccessDestroyOriginal")
        .and_then(Value::as_bool)
        == Some(true)
        && !destroy_candidates.is_empty()
    {
        let source_old_state = data.get_state(api, "email").await?;
        let mut destroyed = Vec::new();
        let mut not_destroyed = Map::new();
        for (original_id, mailbox_ids, thread_id) in destroy_candidates {
            if data.delete_email(&from_account_id, &original_id).await? {
                data.record_change(
                    api,
                    &from_account_id,
                    "email",
                    &original_id,
                    "destroyed",
                    None,
                )
                .await?;
                let mailbox_properties = [
                    "totalEmails".to_owned(),
                    "unreadEmails".to_owned(),
                    "totalThreads".to_owned(),
                    "unreadThreads".to_owned(),
                ];
                for mailbox_id in mailbox_ids {
                    data.record_change(
                        api,
                        &from_account_id,
                        "mailbox",
                        &mailbox_id,
                        "updated",
                        Some(&mailbox_properties),
                    )
                    .await?;
                }
                let (threads, _) = data
                    .get_threads(&from_account_id, Some(std::slice::from_ref(&thread_id)))
                    .await?;
                let thread_change = if threads.is_empty() {
                    "destroyed"
                } else {
                    "updated"
                };
                data.record_change(
                    api,
                    &from_account_id,
                    "thread",
                    &thread_id,
                    thread_change,
                    None,
                )
                .await?;
                destroyed.push(original_id);
            } else {
                not_destroyed.insert(original_id.0.clone(), json!({"type": "notFound"}));
            }
        }
        let source_new_state = data.get_state(api, "email").await?;
        responses.push((
            "Email/set".to_owned(),
            Responses::JsonResponse(json!({
                "accountId": from_account_id,
                "oldState": source_old_state,
                "newState": source_new_state,
                "created": {},
                "notCreated": {},
                "updated": {},
                "notUpdated": {},
                "destroyed": destroyed,
                "notDestroyed": if not_destroyed.is_empty() { Value::Null } else { Value::Object(not_destroyed) },
            })),
        ));
    }
    Ok(responses)
}

/// The most recent Received header date, used as the default import
/// receivedAt (RFC 8621 §4.8).
fn latest_received_at(parsed: &ParsedMessage) -> Option<UTCDate> {
    parsed
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("Received"))
        .filter_map(|(_, value)| {
            let after_semi = value.rsplit(';').next().unwrap_or(value);
            parse_http_date(after_semi.trim())
        })
        .max()
        .map(UTCDate)
}

/// Email/import (RFC 8621 §4.8).
pub async fn import(
    data: &Data,
    api: &API,
    args: serde_json::Value,
) -> worker::Result<Responses, worker::Error> {
    let Some(account_id) = args
        .get("accountId")
        .cloned()
        .and_then(|value| serde_json::from_value::<Id>(value).ok())
    else {
        return Ok(method_error(
            "invalidArguments",
            Some("accountId is required"),
        ));
    };
    let old_state = data.get_state(api, "email").await?;
    if args
        .get("ifInState")
        .and_then(Value::as_str)
        .is_some_and(|state| state != old_state.0)
    {
        return Ok(method_error("stateMismatch", None));
    }
    let mailboxes = data.get_all_mailboxes(&account_id).await?;
    let valid_mailbox_ids: HashSet<Id> = mailboxes
        .iter()
        .map(|mailbox| mailbox.id.clone())
        .collect();
    let default_mailbox_ids = default_create_mailbox_ids(&mailboxes);
    let mut created = Map::new();
    let mut not_created = Map::new();
    if let Some(emails) = args.get("emails").and_then(Value::as_object) {
        for (creation_id, value) in emails {
            let Some(object) = value.as_object() else {
                not_created.insert(creation_id.clone(), json!({"type": "invalidProperties"}));
                continue;
            };
            if object.keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "blobId" | "mailboxIds" | "keywords" | "receivedAt"
                )
            }) {
                not_created.insert(creation_id.clone(), json!({"type": "invalidProperties"}));
                continue;
            }
            let Some(blob_id) = object
                .get("blobId")
                .and_then(Value::as_str)
                .and_then(|value| Id::try_from(value.to_owned()).ok())
            else {
                not_created.insert(
                    creation_id.clone(),
                    json!({"type": "invalidProperties", "properties": ["blobId"]}),
                );
                continue;
            };
            let mailbox_ids =
                match parse_create_mailbox_ids(
                    object.get("mailboxIds"),
                    &valid_mailbox_ids,
                    &default_mailbox_ids,
                ) {
                    Ok(mailbox_ids) => mailbox_ids,
                    Err(_) => {
                        not_created.insert(
                            creation_id.clone(),
                            json!({"type": "invalidProperties", "properties": ["mailboxIds"]}),
                        );
                        continue;
                    }
                };
            let keywords = match parse_create_keywords(object.get("keywords")) {
                Ok(keywords) => keywords,
                Err(_) => {
                    not_created.insert(
                        creation_id.clone(),
                        json!({"type": "invalidProperties", "properties": ["keywords"]}),
                    );
                    continue;
                }
            };
            let received_at = match object.get("receivedAt") {
                Some(value) => match value
                    .as_str()
                    .and_then(|value| UTCDate::try_from(value.to_owned()).ok())
                {
                    Some(received_at) => Some(received_at),
                    None => {
                        not_created.insert(
                            creation_id.clone(),
                            json!({"type": "invalidProperties", "properties": ["receivedAt"]}),
                        );
                        continue;
                    }
                },
                None => None,
            };
            if let Some(existing_id) = data.email_id_by_blob(&account_id, &blob_id.0).await? {
                not_created.insert(
                    creation_id.clone(),
                    json!({"type": "alreadyExists", "existingId": existing_id}),
                );
                continue;
            }
            let Some(bytes) = data.read_blob(&account_id.0, &blob_id.0).await? else {
                not_created.insert(
                    creation_id.clone(),
                    json!({"type": "invalidProperties", "properties": ["blobId"]}),
                );
                continue;
            };
            let Some(parsed) = parse_message(&bytes) else {
                not_created.insert(creation_id.clone(), json!({"type": "invalidEmail"}));
                continue;
            };
            let received_at = received_at
                .or_else(|| latest_received_at(&parsed))
                .unwrap_or_else(now_utc_date);
            let email_id = data.new_id("E").await?;
            let thread_id = data.new_id("T").await?;
            let email = email_from_parsed(
                data,
                &account_id,
                email_id.clone(),
                blob_id.clone(),
                thread_id,
                received_at,
                keywords,
                mailbox_ids,
                None,
                &parsed,
                u32::try_from(bytes.len()).unwrap_or(u32::MAX),
            )
            .await?;
            data.save_email(&account_id, &email).await?;
            data.record_change(api, &account_id, "email", &email_id, "created", None)
                .await?;
            let mailbox_properties = [
                "totalEmails".to_owned(),
                "unreadEmails".to_owned(),
                "totalThreads".to_owned(),
                "unreadThreads".to_owned(),
            ];
            for mailbox_id in email.mailbox_ids.keys() {
                data.record_change(
                    api,
                    &account_id,
                    "mailbox",
                    mailbox_id,
                    "updated",
                    Some(&mailbox_properties),
                )
                .await?;
            }
            created.insert(
                creation_id.clone(),
                json!({
                    "id": email.id,
                    "blobId": email.blob_id,
                    "threadId": email.thread_id,
                    "size": email.size,
                }),
            );
        }
    }
    let new_state = data.get_state(api, "email").await?;
    Ok(Responses::JsonResponse(json!({
        "accountId": account_id,
        "oldState": old_state,
        "newState": new_state,
        "created": if created.is_empty() { Value::Null } else { Value::Object(created) },
        "notCreated": if not_created.is_empty() { Value::Null } else { Value::Object(not_created) },
    })))
}

/// Default Email/parse properties (RFC 8621 §4.9).
const DEFAULT_PARSE_PROPERTIES: &[&str] = &[
    "messageId",
    "inReplyTo",
    "references",
    "sender",
    "from",
    "to",
    "cc",
    "bcc",
    "replyTo",
    "subject",
    "sentAt",
    "hasAttachment",
    "preview",
    "bodyValues",
    "textBody",
    "htmlBody",
    "attachments",
];

/// Email/parse (RFC 8621 §4.9): parse blobs as Email objects without
/// importing them.
pub async fn parse(
    data: &Data,
    _api: &API,
    args: serde_json::Value,
) -> worker::Result<Responses, worker::Error> {
    let Some(account_id) = args
        .get("accountId")
        .cloned()
        .and_then(|value| serde_json::from_value::<Id>(value).ok())
    else {
        return Ok(method_error(
            "invalidArguments",
            Some("accountId is required"),
        ));
    };
    let Some(blob_ids) = args.get("blobIds").and_then(Value::as_array) else {
        return Ok(method_error(
            "invalidArguments",
            Some("blobIds must be an array"),
        ));
    };
    let mut ids = Vec::with_capacity(blob_ids.len());
    for blob_id in blob_ids {
        let Some(blob_id) = blob_id
            .as_str()
            .and_then(|value| Id::try_from(value.to_owned()).ok())
        else {
            return Ok(method_error(
                "invalidArguments",
                Some("blobIds contains an invalid ID"),
            ));
        };
        ids.push(blob_id);
    }
    let properties: Vec<String> = args
        .get("properties")
        .and_then(Value::as_array)
        .map(|properties| {
            properties
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_else(|| {
            DEFAULT_PARSE_PROPERTIES
                .iter()
                .map(|property| (*property).to_owned())
                .collect()
        });
    let body_properties: Vec<String> = args
        .get("bodyProperties")
        .and_then(Value::as_array)
        .map(|properties| {
            properties
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_else(|| {
            DEFAULT_BODY_PROPERTIES
                .iter()
                .map(|property| (*property).to_owned())
                .collect()
        });
    let header_props: Vec<HeaderProperty> = properties
        .iter()
        .map(|property| property.as_str())
        .filter_map(parse_header_property)
        .collect();
    for header_prop in &header_props {
        if let Some(form) = header_prop.form
            && !form_allowed(&header_prop.name, form)
        {
            // A forbidden parsed form rejects the whole call.
            return Ok(method_error(
                "invalidArguments",
                Some(&format!(
                    "Header form is not allowed for field {}",
                    header_prop.name
                )),
            ));
        }
    }
    let fetch_text = args
        .get("fetchTextBodyValues")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let fetch_html = args
        .get("fetchHTMLBodyValues")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let fetch_all = args
        .get("fetchAllBodyValues")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let max_body_value_bytes = args
        .get("maxBodyValueBytes")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;

    let mut parsed_map = Map::new();
    let mut not_parsable = Vec::new();
    let mut not_found = Vec::new();
    for blob_id in ids {
        let Some(bytes) = data.read_blob(&account_id.0, &blob_id.0).await? else {
            not_found.push(blob_id.clone());
            continue;
        };
        let Some(parsed) = parse_message(&bytes) else {
            not_parsable.push(blob_id.clone());
            continue;
        };
        let mut structure = build_structure(&parsed);
        let mut body_values: HashMap<String, EmailBodyValue> = HashMap::new();
        fill_structure_blobs(
            data,
            &account_id,
            &parsed.root,
            &mut structure,
            &mut body_values,
        )
        .await?;
        let (text_body, html_body, attachments, has_attachment) = decompose(&structure);
        let headers: Vec<EmailHeader> = parsed
            .headers
            .iter()
            .map(|(name, value)| EmailHeader {
                name: name.clone(),
                value: value.clone(),
            })
            .collect();
        let preview = text_body
            .first()
            .and_then(|part| part.part_id.as_ref())
            .and_then(|part_id| body_values.get(part_id))
            .map(|body_value| {
                let collapsed = body_value
                    .value
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut end = collapsed.len().min(256);
                while !collapsed.is_char_boundary(end) {
                    end -= 1;
                }
                collapsed[..end].to_owned()
            });
        let mut selected_part_ids = HashSet::new();
        if fetch_all {
            collect_body_part_ids(
                &serde_json::to_value(&structure).unwrap_or_else(|_| json!({})),
                &mut selected_part_ids,
            );
        }
        if fetch_text {
            collect_body_part_ids(
                &serde_json::to_value(&text_body).unwrap_or_else(|_| json!([])),
                &mut selected_part_ids,
            );
        }
        if fetch_html {
            collect_body_part_ids(
                &serde_json::to_value(&html_body).unwrap_or_else(|_| json!([])),
                &mut selected_part_ids,
            );
        }
        let mut body_values_json = Map::new();
        for (part_id, body_value) in body_values {
            if selected_part_ids.contains(&part_id) {
                let mut value = serde_json::to_value(body_value).unwrap_or_else(|_| json!({}));
                truncate_body_value(&mut value, max_body_value_bytes);
                body_values_json.insert(part_id, value);
            }
        }
        let mut value = json!({
            "id": Value::Null,
            "blobId": blob_id,
            "threadId": Value::Null,
            "mailboxIds": Value::Null,
            "keywords": Value::Null,
            "size": bytes.len(),
            "receivedAt": Value::Null,
            "messageId": header_lookup(&parsed.headers, "Message-ID").and_then(parse_message_ids),
            "inReplyTo": header_lookup(&parsed.headers, "In-Reply-To").and_then(parse_message_ids),
            "references": header_lookup(&parsed.headers, "References").and_then(parse_message_ids),
            "sender": header_lookup(&parsed.headers, "Sender").map(parse_addresses),
            "from": header_lookup(&parsed.headers, "From").map(parse_addresses),
            "to": header_lookup(&parsed.headers, "To").map(parse_addresses),
            "cc": header_lookup(&parsed.headers, "Cc").map(parse_addresses),
            "bcc": header_lookup(&parsed.headers, "Bcc").map(parse_addresses),
            "replyTo": header_lookup(&parsed.headers, "Reply-To").map(parse_addresses),
            "subject": header_lookup(&parsed.headers, "Subject").map(decode_encoded_words),
            "sentAt": header_lookup(&parsed.headers, "Date").and_then(parse_http_date),
            "headers": headers,
            "bodyStructure": structure,
            "bodyValues": body_values_json,
            "textBody": text_body,
            "htmlBody": html_body,
            "attachments": attachments,
            "hasAttachment": has_attachment,
            "preview": preview,
        });
        for property in ["bodyStructure", "textBody", "htmlBody", "attachments"] {
            if let Some(parts) = value.get_mut(property) {
                project_body_parts(parts, &body_properties);
            }
        }
        if let Some(object) = value.as_object_mut() {
            object.retain(|property, _| properties.iter().any(|requested| requested == property));
            for header_prop in &header_props {
                object.insert(
                    header_prop.raw.clone(),
                    header_property_value(&headers, header_prop),
                );
            }
        }
        parsed_map.insert(blob_id.0.clone(), value);
    }
    Ok(Responses::JsonResponse(json!({
        "accountId": account_id,
        "parsed": if parsed_map.is_empty() { Value::Null } else { Value::Object(parsed_map) },
        "notParsable": if not_parsable.is_empty() { Value::Null } else { json!(not_parsable) },
        "notFound": if not_found.is_empty() { Value::Null } else { json!(not_found) },
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_part_projection_keeps_nested_structure_and_only_requested_properties() {
        let mut parts = serde_json::json!([{
            "partId": "1",
            "type": "multipart/mixed",
            "size": 20,
            "subParts": [{
                "partId": "1.1",
                "type": "text/plain",
                "blobId": "blob1",
                "size": 10
            }]
        }]);
        project_body_parts(&mut parts, &["partId".to_owned(), "type".to_owned()]);
        assert_eq!(parts[0]["partId"], "1");
        assert_eq!(parts[0]["subParts"][0]["partId"], "1.1");
        assert!(parts[0].get("size").is_none());
        assert!(parts[0]["subParts"][0].get("blobId").is_none());
    }

    #[test]
    fn body_value_truncation_respects_utf8_boundaries() {
        let mut value = serde_json::json!({
            "value": "aéz",
            "isTruncated": false,
            "isEncodingProblem": false
        });
        truncate_body_value(&mut value, 2);
        assert_eq!(value["value"], "a");
        assert_eq!(value["isTruncated"], true);
    }

    #[test]
    fn query_collapses_threads_before_negative_position_pagination() {
        let rows = vec![
            EmailQueryRow {
                id: crate::types::internal::Id("email2".to_owned()),
                thread_id: crate::types::internal::Id("thread1".to_owned()),
            },
            EmailQueryRow {
                id: crate::types::internal::Id("email1".to_owned()),
                thread_id: crate::types::internal::Id("thread1".to_owned()),
            },
            EmailQueryRow {
                id: crate::types::internal::Id("email3".to_owned()),
                thread_id: crate::types::internal::Id("thread2".to_owned()),
            },
        ];
        let request: requests::EmailQueryRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "collapseThreads": true,
            "position": -1,
            "limit": 1
        }))
        .unwrap();

        let page = email_query_page(rows, &request).unwrap();
        assert_eq!(
            page.ids,
            vec![crate::types::internal::Id("email3".to_owned())]
        );
        assert_eq!(page.position, 1);
        assert_eq!(page.total, 2);
        assert_eq!(page.limit, None);
    }

    #[test]
    fn query_anchor_offset_is_relative_and_missing_anchor_fails() {
        let rows = vec![
            EmailQueryRow {
                id: crate::types::internal::Id("email1".to_owned()),
                thread_id: crate::types::internal::Id("thread1".to_owned()),
            },
            EmailQueryRow {
                id: crate::types::internal::Id("email2".to_owned()),
                thread_id: crate::types::internal::Id("thread2".to_owned()),
            },
        ];
        let request: requests::EmailQueryRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "anchor": "email2",
            "anchorOffset": -1
        }))
        .unwrap();
        let page = email_query_page(rows, &request).unwrap();
        assert_eq!(page.position, 0);
        assert_eq!(
            page.ids,
            vec![
                crate::types::internal::Id("email1".to_owned()),
                crate::types::internal::Id("email2".to_owned())
            ]
        );

        let missing: requests::EmailQueryRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "anchor": "missing"
        }))
        .unwrap();
        let rows = vec![EmailQueryRow {
            id: crate::types::internal::Id("email1".to_owned()),
            thread_id: crate::types::internal::Id("thread1".to_owned()),
        }];
        assert_eq!(
            email_query_page(rows, &missing).unwrap_err(),
            "anchorNotFound"
        );
    }
}
