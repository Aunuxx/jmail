//! Foo/queryChanges (RFC 8620 §5.6): re-run a remembered query and diff the
//! result ids against the old ones stored in the query snapshot.

use crate::auth::api::API;
use crate::data::Data;
use crate::types::internal::Id;
use crate::types::responses::{MethodError, Responses};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

fn method_error(error_type: &str, description: Option<&str>) -> Responses {
    Responses::ErrorResponse(MethodError {
        type_: error_type.to_owned(),
        description: description.map(str::to_owned),
    })
}

/// Query snapshots are keyed by the sha256 of the canonical JSON of their
/// arguments, matching the hash saved by the /query methods.
fn snapshot_hash(snapshot_args: &Value) -> String {
    let mut hasher = Sha256::new();
    hasher.update(snapshot_args.to_string().as_bytes());
    hex::encode(hasher.finalize())
}

pub async fn email(
    data: &Data,
    api: &API,
    args: Value,
) -> worker::Result<Responses, worker::Error> {
    query_changes(data, api, args, "email").await
}

pub async fn mailbox(
    data: &Data,
    api: &API,
    args: Value,
) -> worker::Result<Responses, worker::Error> {
    query_changes(data, api, args, "mailbox").await
}

pub async fn email_submission(
    data: &Data,
    api: &API,
    args: Value,
) -> worker::Result<Responses, worker::Error> {
    query_changes(data, api, args, "email_submission").await
}

async fn query_changes(
    data: &Data,
    api: &API,
    args: Value,
    object_type: &str,
) -> worker::Result<Responses, worker::Error> {
    let Some(account_id) = args
        .get("accountId")
        .and_then(Value::as_str)
        .and_then(|value| Id::try_from(value.to_owned()).ok())
    else {
        return Ok(method_error(
            "invalidArguments",
            Some("accountId is required"),
        ));
    };
    let Some(since_query_state) = args.get("sinceQueryState").and_then(Value::as_str) else {
        return Ok(method_error(
            "invalidArguments",
            Some("sinceQueryState is required"),
        ));
    };
    let Ok(since_state) = since_query_state.parse::<u64>() else {
        return Ok(method_error("cannotCalculateChanges", None));
    };
    let max_changes = match args.get("maxChanges") {
        None | Some(Value::Null) => 1000,
        Some(value) => match value.as_u64() {
            Some(max_changes) if max_changes > 0 => max_changes as usize,
            _ => {
                return Ok(method_error(
                    "invalidArguments",
                    Some("maxChanges must be a positive integer"),
                ))
            }
        },
    };
    let calculate_total = args
        .get("calculateTotal")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // The snapshot arguments must match the structure the /query method
    // saved for this object type.
    let snapshot_args = match object_type {
        "email" => json!({
            "filter": args.get("filter").cloned().unwrap_or(Value::Null),
            "sort": args.get("sort").cloned().unwrap_or(Value::Null),
            "collapseThreads": args
                .get("collapseThreads")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }),
        "mailbox" => json!({
            "filter": args.get("filter").cloned().unwrap_or(Value::Null),
            "sort": args.get("sort").cloned().unwrap_or(Value::Null),
            "filterAsTree": args
                .get("filterAsTree")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            "sortAsTree": args
                .get("sortAsTree")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }),
        _ => json!({
            "filter": args.get("filter").cloned().unwrap_or(Value::Null),
        }),
    };
    let query_hash = snapshot_hash(&snapshot_args);
    // The snapshot was saved with the state at query time, so
    // sinceQueryState identifies it.  When the argument hash does not match,
    // fall back to the most recent snapshot for the state.
    let mut snapshot = data
        .get_query_snapshot(api, &account_id, object_type, since_state, Some(&query_hash))
        .await?;
    if snapshot.is_none() {
        snapshot = data
            .get_query_snapshot(api, &account_id, object_type, since_state, None)
            .await?;
    }
    let Some((old_ids, query_args)) = snapshot else {
        return Ok(method_error("cannotCalculateChanges", None));
    };
    // Re-run the remembered query to get the current result ids.
    let stored_args: Value = serde_json::from_str(&query_args).unwrap_or_default();
    if stored_args.is_null() {
        return Ok(method_error("cannotCalculateChanges", None));
    }
    let new_ids = match object_type {
        "email" => match rerun_email_query(data, &account_id, &stored_args).await? {
            Some(ids) => ids,
            None => return Ok(method_error("cannotCalculateChanges", None)),
        },
        "mailbox" => super::mailbox::query_ids(data, &account_id, &stored_args).await?,
        _ => super::email_submission::query_ids(data, &account_id, &stored_args).await?,
    };
    let old_set: HashSet<String> = old_ids.iter().map(|id| id.0.clone()).collect();
    let new_set: HashSet<String> = new_ids.iter().map(|id| id.0.clone()).collect();
    let removed: Vec<Value> = old_ids
        .iter()
        .filter(|id| !new_set.contains(&id.0))
        .map(|id| json!(id.0.clone()))
        .collect();
    let added: Vec<Value> = new_ids
        .iter()
        .enumerate()
        .filter(|(_, id)| !old_set.contains(&id.0))
        .map(|(index, id)| json!({"id": id.0.clone(), "index": index}))
        .collect();
    if removed.len() + added.len() > max_changes {
        return Ok(method_error("tooManyChanges", None));
    }
    let mut result = json!({
        "accountId": account_id.0.clone(),
        "oldQueryState": since_query_state,
        "newQueryState": data.get_state(api, object_type).await?.0.clone(),
        "removed": removed,
        "added": added,
    });
    if calculate_total {
        result["total"] = json!(new_ids.len());
    }
    Ok(Responses::JsonResponse(result))
}

/// Re-run a remembered Email query and return every matching id (with thread
/// collapsing applied), without pagination.  None when the stored arguments
/// no longer form a valid query.
async fn rerun_email_query(
    data: &Data,
    account_id: &Id,
    args: &Value,
) -> worker::Result<Option<Vec<Id>>, worker::Error> {
    let mut request_args = json!({"accountId": account_id.0.clone()});
    if let Some(object) = args.as_object() {
        for property in ["filter", "sort", "collapseThreads"] {
            if let Some(value) = object.get(property) {
                request_args[property] = value.clone();
            }
        }
    }
    let Ok(request) = serde_json::from_value::<crate::types::requests::EmailQueryRequest>(
        request_args,
    ) else {
        return Ok(None);
    };
    if request.validate().is_err() {
        return Ok(None);
    }
    let rows = data.query_emails(&request).await?;
    let mut seen_threads = HashSet::new();
    let ids = rows
        .iter()
        .filter(|row| !request.collapse_threads || seen_threads.insert(row.thread_id.clone()))
        .map(|row| row.id.clone())
        .collect();
    Ok(Some(ids))
}