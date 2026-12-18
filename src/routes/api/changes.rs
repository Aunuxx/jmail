use crate::auth::api::API;
use crate::data::Data;
use crate::types::{
    internal::Id,
    responses::{MethodError, Responses},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct NetChange {
    kind: Option<&'static str>,
    properties: BTreeSet<String>,
    properties_unknown: bool,
}

fn merge_change(change: &mut NetChange, kind: &str, properties: Option<&str>) {
    change.kind = match (change.kind, kind) {
        (None, "created") => Some("created"),
        (None, "updated") => Some("updated"),
        (None, "destroyed") => Some("destroyed"),
        (Some("created"), "updated") => Some("created"),
        (Some("created"), "destroyed") => None,
        (Some("updated"), "destroyed") => Some("destroyed"),
        (Some("destroyed"), "created") => Some("updated"),
        (Some(current), _) => Some(current),
        (None, _) => None,
    };
    if kind == "updated" {
        if let Some(properties) = properties
            && let Ok(properties) = serde_json::from_str::<Vec<String>>(properties)
        {
            if !change.properties_unknown {
                change.properties.extend(properties);
            }
        } else {
            change.properties.clear();
            change.properties_unknown = true;
        }
    } else {
        change.properties.clear();
        change.properties_unknown = true;
    }
}

pub async fn get(
    data: &Data,
    api: &API,
    args: serde_json::Value,
    object_type: &str,
) -> worker::Result<Responses> {
    let account_id: Id = match serde_json::from_value(args["accountId"].clone()) {
        Ok(account_id) => account_id,
        Err(_) => {
            return Ok(Responses::ErrorResponse(MethodError {
                type_: "invalidArguments".to_owned(),
                description: Some("accountId is required".to_owned()),
            }));
        }
    };
    let Some(since_state) = args["sinceState"]
        .as_str()
        .and_then(|state| state.parse::<u64>().ok())
    else {
        return Ok(Responses::ErrorResponse(MethodError {
            type_: "cannotCalculateChanges".to_owned(),
            description: None,
        }));
    };
    let max_changes = match args.get("maxChanges") {
        None | Some(serde_json::Value::Null) => 1000,
        Some(value) => match value.as_u64().filter(|value| *value > 0) {
            Some(value) => value.min(1000) as usize,
            None => {
                return Ok(Responses::ErrorResponse(MethodError {
                    type_: "invalidArguments".to_owned(),
                    description: Some("maxChanges must be a positive unsigned integer".to_owned()),
                }));
            }
        },
    };
    let new_state = data.get_state(api, object_type).await?;
    let current_state = match new_state.0.parse::<u64>() {
        Ok(state) => state,
        Err(_) => {
            return Ok(Responses::ErrorResponse(MethodError {
                type_: "cannotCalculateChanges".to_owned(),
                description: None,
            }));
        }
    };
    if since_state > current_state {
        return Ok(Responses::ErrorResponse(MethodError {
            type_: "cannotCalculateChanges".to_owned(),
            description: None,
        }));
    }
    let (rows, has_more, history_gap) = data
        .get_changes_since(api, &account_id, object_type, since_state, max_changes)
        .await?;
    if history_gap {
        return Ok(Responses::ErrorResponse(MethodError {
            type_: "cannotCalculateChanges".to_owned(),
            description: None,
        }));
    }

    let mut changes = BTreeMap::<Id, NetChange>::new();
    for row in &rows {
        merge_change(
            changes.entry(row.object_id.clone()).or_default(),
            &row.change_type,
            row.updated_properties.as_deref(),
        );
    }
    let mut created = Vec::new();
    let mut updated = Vec::new();
    let mut destroyed = Vec::new();
    let mut changed_properties = BTreeSet::new();
    let mut only_count_properties = true;
    for (id, change) in changes {
        match change.kind {
            Some("created") => created.push(id),
            Some("updated") => {
                if change.properties.is_empty()
                    || change.properties_unknown
                    || change.properties.iter().any(|property| {
                        !matches!(
                            property.as_str(),
                            "totalEmails" | "unreadEmails" | "totalThreads" | "unreadThreads"
                        )
                    })
                {
                    only_count_properties = false;
                }
                changed_properties.extend(change.properties);
                updated.push(id);
            }
            Some("destroyed") => destroyed.push(id),
            _ => {}
        }
    }
    let last_processed_state = rows.last().map(|row| row.state).unwrap_or(since_state);
    let reported_state = if has_more {
        last_processed_state.to_string()
    } else {
        current_state.to_string()
    };
    let mut result = serde_json::json!({
        "accountId": account_id,
        "oldState": since_state.to_string(),
        "newState": reported_state,
        "hasMoreChanges": has_more,
        "created": created,
        "updated": updated,
        "destroyed": destroyed
    });
    match object_type {
        "mailbox" => {
            result["updatedProperties"] = if only_count_properties && !changed_properties.is_empty()
            {
                serde_json::json!(changed_properties.into_iter().collect::<Vec<_>>())
            } else {
                serde_json::Value::Null
            };
        }
        "email" => {
            result["updatedProperties"] =
                serde_json::json!(changed_properties.into_iter().collect::<Vec<_>>());
        }
        _ => {}
    }
    Ok(Responses::JsonResponse(result))
}
