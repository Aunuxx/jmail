use crate::auth::api::API;
use crate::data::Data;
use crate::data::SubmissionRow;
use crate::types::internal::{Id, UTCDate};
use crate::types::responses::{MethodError, Responses};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

fn error(error_type: &str, description: Option<&str>) -> Responses {
    Responses::ErrorResponse(MethodError {
        type_: error_type.to_owned(),
        description: description.map(str::to_owned),
    })
}

fn get_id(value: &Value, property: &str) -> Option<Id> {
    value
        .get(property)
        .and_then(Value::as_str)
        .and_then(|value| Id::try_from(value.to_owned()).ok())
}

pub async fn get(data: &Data, api: &API, args: Value) -> worker::Result<Responses> {
    let Some(account_id) = get_id(&args, "accountId") else {
        return Ok(error(
            "invalidArguments",
            Some("EmailSubmission/get requires accountId"),
        ));
    };
    let ids = match args.get("ids") {
        Some(Value::Array(values)) => {
            let mut parsed = Vec::with_capacity(values.len());
            for value in values {
                let Some(value) = value.as_str() else {
                    return Ok(error("invalidArguments", Some("ids must contain only IDs")));
                };
                let Ok(id) = Id::try_from(value.to_owned()) else {
                    return Ok(error(
                        "invalidArguments",
                        Some("ids contains an invalid ID"),
                    ));
                };
                parsed.push(id);
            }
            Some(parsed)
        }
        Some(_) => return Ok(error("invalidArguments", Some("ids must be an array"))),
        None => None,
    };
    if args
        .get("properties")
        .is_some_and(|properties| !properties.is_array())
    {
        return Ok(error(
            "invalidArguments",
            Some("properties must be an array"),
        ));
    }
    const PROPERTIES: &[&str] = &[
        "id",
        "identityId",
        "emailId",
        "threadId",
        "envelope",
        "sendAt",
        "undoStatus",
        "deliveryStatus",
        "dsnBlobIds",
        "mdnBlobIds",
    ];
    if args
        .get("properties")
        .and_then(Value::as_array)
        .is_some_and(|properties| {
            properties.iter().any(|property| {
                !property
                    .as_str()
                    .is_some_and(|name| PROPERTIES.contains(&name))
            })
        })
    {
        return Ok(error(
            "invalidArguments",
            Some("Unknown EmailSubmission property"),
        ));
    }
    let properties = args.get("properties").and_then(Value::as_array);
    let (mut list, not_found) = data
        .get_email_submissions(&account_id, ids.as_deref())
        .await?;
    if let Some(properties) = properties {
        for item in &mut list {
            if let Some(object) = item.as_object_mut() {
                object.retain(|name, _| {
                    name == "id"
                        || properties
                            .iter()
                            .any(|property| property.as_str() == Some(name))
                });
            }
        }
    }
    Ok(Responses::JsonResponse(serde_json::json!({
        "accountId": account_id,
        "state": data.get_state(api, "email_submission").await?,
        "list": list,
        "notFound": not_found
    })))
}

/// Filter EmailSubmission ids without pagination.  Shared by
/// EmailSubmission/query and EmailSubmission/queryChanges; callers validate
/// the filter and sort arguments before calling.
pub async fn query_ids(data: &Data, account_id: &Id, args: &Value) -> worker::Result<Vec<Id>> {
    let email_ids = args
        .get("filter")
        .and_then(|filter| filter.get("emailIds"))
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .collect::<std::collections::HashSet<_>>()
        });
    let (submissions, _) = data.get_email_submissions(account_id, None).await?;
    Ok(submissions
        .iter()
        .filter(|submission| {
            email_ids.as_ref().is_none_or(|email_ids| {
                submission
                    .get("emailId")
                    .and_then(Value::as_str)
                    .is_some_and(|email_id| email_ids.contains(email_id))
            })
        })
        .filter_map(|submission| submission.get("id").and_then(Value::as_str))
        .filter_map(|id| Id::try_from(id.to_owned()).ok())
        .collect())
}

pub async fn query(data: &Data, api: &API, args: Value) -> worker::Result<Responses> {
    let Some(account_id) = get_id(&args, "accountId") else {
        return Ok(error(
            "invalidArguments",
            Some("EmailSubmission/query requires accountId"),
        ));
    };
    if args
        .get("sort")
        .and_then(Value::as_array)
        .is_some_and(|sort| !sort.is_empty())
    {
        return Ok(error(
            "unsupportedSort",
            Some("EmailSubmission sort options are not supported"),
        ));
    }
    let filter = args.get("filter").and_then(Value::as_object);
    if filter.is_some_and(|filter| filter.keys().any(|property| property != "emailIds")) {
        return Ok(error(
            "unsupportedFilter",
            Some("Only emailIds filtering is supported"),
        ));
    }
    match filter.and_then(|filter| filter.get("emailIds")) {
        Some(value) if !value.is_array() => {
            return Ok(error(
                "invalidArguments",
                Some("filter.emailIds must be an array"),
            ));
        }
        None if args.get("filter").is_some_and(|filter| {
            !filter.is_null() && !filter.as_object().is_some_and(Map::is_empty)
        }) =>
        {
            return Ok(error(
                "unsupportedFilter",
                Some("Only emailIds filtering is supported"),
            ));
        }
        _ => {}
    }
    let ids = query_ids(data, &account_id, &args).await?;
    let query_state = data.get_state(api, "email_submission").await?;
    // Remember the query so EmailSubmission/queryChanges can re-run it and
    // diff ids.
    let snapshot_args =
        serde_json::json!({"filter": args.get("filter").cloned().unwrap_or(Value::Null)}).to_string();
    let mut hasher = Sha256::new();
    hasher.update(snapshot_args.as_bytes());
    let query_hash = hex::encode(hasher.finalize());
    if let Ok(state_number) = query_state.0.parse::<u64>() {
        data.save_query_snapshot(
            api,
            &account_id,
            "email_submission",
            &query_hash,
            state_number,
            &ids,
            &snapshot_args,
        )
        .await?;
    }
    let total_count = ids.len();
    let mut page = ids;
    if let Some(position) = args.get("position").and_then(Value::as_u64) {
        page = page.into_iter().skip(position as usize).collect();
    }
    if let Some(limit) = args.get("limit").and_then(Value::as_u64) {
        page.truncate(limit as usize);
    }
    let total = args
        .get("calculateTotal")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        .then_some(total_count);
    Ok(Responses::JsonResponse(serde_json::json!({
        "accountId": account_id,
        "queryState": query_state,
        "canCalculateChanges": true,
        "position": args.get("position").and_then(Value::as_u64).unwrap_or(0),
        "ids": page,
        "total": total
    })))
}

pub async fn set(data: &Data, api: &API, args: Value) -> worker::Result<Responses> {
    let Some(account_id) = get_id(&args, "accountId") else {
        return Ok(error(
            "invalidArguments",
            Some("EmailSubmission/set requires accountId"),
        ));
    };
    let old_state = data.get_state(api, "email_submission").await?;
    if args
        .get("ifInState")
        .and_then(Value::as_str)
        .is_some_and(|state| state != old_state.0)
    {
        return Ok(error("stateMismatch", None));
    }

    let mut created = Map::new();
    let mut not_created = Map::new();
    let mut not_updated = Map::new();
    let mut not_destroyed = Map::new();
    if let Some(create) = args.get("create").and_then(Value::as_object) {
        for (creation_id, value) in create {
            let result = create_submission(data, api, &account_id, value).await;
            match result {
                Ok(submission) => {
                    created.insert(creation_id.clone(), submission);
                }
                Err((error_type, description)) => {
                    let mut error = serde_json::json!({"type": error_type});
                    if let Some(description) = description {
                        error["description"] = Value::String(description);
                    }
                    not_created.insert(creation_id.clone(), error);
                }
            }
        }
    }
    if let Some(update) = args.get("update").and_then(Value::as_object) {
        for id in update.keys() {
            not_updated.insert(id.clone(), serde_json::json!({"type": "cannotUpdate"}));
        }
    }
    if let Some(destroy) = args.get("destroy").and_then(Value::as_array) {
        for id in destroy {
            let Some(id) = id.as_str() else {
                return Ok(error(
                    "invalidArguments",
                    Some("destroy must contain only IDs"),
                ));
            };
            not_destroyed.insert(id.to_owned(), serde_json::json!({"type": "cannotUndo"}));
        }
    }
    let new_state = data.get_state(api, "email_submission").await?;
    Ok(Responses::JsonResponse(serde_json::json!({
        "accountId": account_id,
        "oldState": old_state,
        "newState": new_state,
        "created": created,
        "notCreated": not_created,
        "updated": {},
        "notUpdated": not_updated,
        "destroyed": [],
        "notDestroyed": not_destroyed
    })))
}

async fn create_submission(
    data: &Data,
    api: &API,
    account_id: &Id,
    value: &Value,
) -> Result<Value, (String, Option<String>)> {
    let Some(object) = value.as_object() else {
        return Err(("invalidProperties".to_owned(), None));
    };
    if object.keys().any(|key| {
        !matches!(
            key.as_str(),
            "identityId" | "emailId" | "envelope" | "sendAt"
        )
    }) {
        return Err(("invalidProperties".to_owned(), None));
    }
    let Some(identity_id) = get_id(value, "identityId") else {
        return Err((
            "invalidProperties".to_owned(),
            Some("identityId is required".to_owned()),
        ));
    };
    let Some(email_id) = get_id(value, "emailId") else {
        return Err((
            "invalidProperties".to_owned(),
            Some("emailId is required".to_owned()),
        ));
    };
    let (identities, _) = data
        .get_identities(account_id, Some(std::slice::from_ref(&identity_id)))
        .await
        .map_err(|error| ("serverFail".to_owned(), Some(error.to_string())))?;
    let Some(identity) = identities.first() else {
        return Err((
            "invalidProperties".to_owned(),
            Some("Identity not found".to_owned()),
        ));
    };
    let authorized_senders = data
        .get_accounts(api)
        .await
        .map_err(|error| ("serverFail".to_owned(), Some(error.to_string())))?;
    if !authorized_senders
        .iter()
        .any(|account| account.can_write && account.email == identity.email)
    {
        return Err(("forbiddenFrom".to_owned(), None));
    }
    let Some((_, thread_id, blob_id, to_json, cc_json, bcc_json)) = data
        .get_email_for_submission(account_id, &email_id)
        .await
        .map_err(|error| ("serverFail".to_owned(), Some(error.to_string())))?
    else {
        return Err((
            "invalidProperties".to_owned(),
            Some("Email not found".to_owned()),
        ));
    };
    let raw = data
        .read_blob(&account_id.0, &blob_id)
        .await
        .map_err(|error| ("serverFail".to_owned(), Some(error.to_string())))?
        .ok_or_else(|| {
            (
                "invalidProperties".to_owned(),
                Some("Email blob not found".to_owned()),
            )
        })?;
    let raw = String::from_utf8(raw).map_err(|_| {
        (
            "invalidProperties".to_owned(),
            Some("Email blob is not UTF-8".to_owned()),
        )
    })?;

    let envelope = value.get("envelope").cloned().unwrap_or_else(|| {
        serde_json::json!({
            "mailFrom": {"email": identity.email},
            "rcptTo": addresses(&[to_json, cc_json, bcc_json])
        })
    });
    let Some(sender) = envelope
        .get("mailFrom")
        .and_then(|address| address.get("email"))
        .and_then(Value::as_str)
    else {
        return Err((
            "invalidProperties".to_owned(),
            Some("envelope.mailFrom.email is required".to_owned()),
        ));
    };
    if sender != identity.email {
        return Err(("forbiddenFrom".to_owned(), None));
    }
    let recipients = envelope
        .get("rcptTo")
        .and_then(Value::as_array)
        .map(|addresses| {
            addresses
                .iter()
                .filter_map(|address| address.get("email").and_then(Value::as_str))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if recipients.is_empty() {
        return Err((
            "invalidProperties".to_owned(),
            Some("At least one envelope recipient is required".to_owned()),
        ));
    }
    if let Some(send_at) = value.get("sendAt").filter(|value| !value.is_null()) {
        let Some(send_at) = send_at.as_str() else {
            return Err((
                "invalidProperties".to_owned(),
                Some("sendAt must be a date-time or null".to_owned()),
            ));
        };
        if UTCDate::try_from(send_at.to_owned()).is_err() {
            return Err((
                "invalidProperties".to_owned(),
                Some("sendAt must be a UTC date-time".to_owned()),
            ));
        }
        let timestamp = worker::js_sys::Date::parse(send_at);
        if !timestamp.is_finite() {
            return Err((
                "invalidProperties".to_owned(),
                Some("sendAt must be a valid date-time".to_owned()),
            ));
        }
        if timestamp > worker::js_sys::Date::now() {
            return Err((
                "invalidProperties".to_owned(),
                Some("Scheduled sending is not supported".to_owned()),
            ));
        }
    }
    for recipient in recipients {
        data.send_email(sender, recipient, &raw)
            .await
            .map_err(|error| ("sendFailed".to_owned(), Some(error.to_string())))?;
    }
    let submission_id = data
        .new_id("S")
        .await
        .map_err(|error| ("serverFail".to_owned(), Some(error.to_string())))?;
    let send_at = worker::js_sys::Date::new_0().to_iso_string().into();
    let row = SubmissionRow {
        id: submission_id.clone(),
        identity_id,
        email_id,
        thread_id,
        envelope: serde_json::to_string(&envelope).ok(),
        send_at,
        undo_status: "final".to_owned(),
        delivery_status: None,
        dsn_blob_ids: "[]".to_owned(),
        mdn_blob_ids: "[]".to_owned(),
    };
    data.save_email_submission(account_id, &row)
        .await
        .map_err(|error| ("serverFail".to_owned(), Some(error.to_string())))?;
    data.record_change(
        api,
        account_id,
        "email_submission",
        &submission_id,
        "created",
        None,
    )
    .await
    .map_err(|error| ("serverFail".to_owned(), Some(error.to_string())))?;

    // The message is on its way, so the Email it came from stops being a draft:
    // leave Drafts for Sent. An account with no Sent Mailbox keeps the Email
    // where it is rather than losing the only record of what was sent.
    if let Some(affected) = data
        .move_email_between_rolls(account_id, &row.email_id, "drafts", "sent")
        .await
        .map_err(|error| ("serverFail".to_owned(), Some(error.to_string())))?
    {
        data.record_change(
            api,
            account_id,
            "email",
            &row.email_id,
            "updated",
            Some(&["mailboxIds".to_string()]),
        )
        .await
        .map_err(|error| ("serverFail".to_owned(), Some(error.to_string())))?;
        let properties = [
            "totalEmails".to_string(),
            "unreadEmails".to_string(),
            "totalThreads".to_string(),
            "unreadThreads".to_string(),
        ];
        for mailbox_id in affected {
            data.record_change(
                api,
                account_id,
                "mailbox",
                &mailbox_id,
                "updated",
                Some(&properties),
            )
            .await
            .map_err(|error| ("serverFail".to_owned(), Some(error.to_string())))?;
        }
    }

    let response = row
        .clone()
        .into_value()
        .map_err(|error| ("serverFail".to_owned(), Some(error.to_string())))?;
    Ok(response)
}

fn addresses(json_fields: &[String]) -> Vec<Value> {
    json_fields
        .iter()
        .filter_map(|field| serde_json::from_str::<Vec<Value>>(field).ok())
        .flatten()
        .filter(|address| address.get("email").and_then(Value::as_str).is_some())
        .map(|address| serde_json::json!({"email": address["email"]}))
        .collect()
}
