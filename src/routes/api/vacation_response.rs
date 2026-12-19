use crate::auth::api::API;
use crate::data::Data;
use crate::types::{
    internal::Id,
    objects::VacationResponse,
    responses::{MethodError, Responses},
};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

const PROPERTIES: &[&str] = &[
    "id",
    "isEnabled",
    "fromDate",
    "toDate",
    "subject",
    "textBody",
    "htmlBody",
];

pub async fn get(data: &Data, api: &API, args: Value) -> worker::Result<Responses> {
    let Some(account_id) = args
        .get("accountId")
        .cloned()
        .and_then(|value| serde_json::from_value::<Id>(value).ok())
    else {
        return Ok(Responses::ErrorResponse(MethodError {
            type_: "invalidArguments".to_owned(),
            description: Some("VacationResponse/get requires accountId".to_owned()),
        }));
    };
    let ids = match args.get("ids") {
        None | Some(Value::Null) => None,
        Some(Value::Array(ids)) => Some(ids),
        _ => {
            return Ok(Responses::ErrorResponse(MethodError {
                type_: "invalidArguments".to_owned(),
                description: Some("ids must be an array or null".to_owned()),
            }));
        }
    };
    let response = data.get_vacation_response(&account_id).await?;
    let requested_ids = ids.map_or(&[][..], Vec::as_slice);
    let not_found = requested_ids
        .iter()
        .filter(|requested| requested.as_str() != Some("singleton"))
        .cloned()
        .collect::<Vec<_>>();
    let list = if ids.is_none_or(|ids| ids.iter().any(|id| id.as_str() == Some("singleton"))) {
        vec![serde_json::to_value(response)?]
    } else {
        vec![]
    };
    let state = data.get_state(api, "vacation_response").await?;
    let properties = args.get("properties").and_then(Value::as_array);
    let list: Vec<_> = list
        .into_iter()
        .map(|mut object| {
            if let Some(properties) = properties
                && let Some(map) = object.as_object_mut()
            {
                map.retain(|property, _| {
                    property == "id"
                        || properties
                            .iter()
                            .any(|requested| requested.as_str() == Some(property))
                });
            }
            object
        })
        .collect();
    Ok(Responses::JsonResponse(serde_json::json!({
        "accountId": account_id,
        "state": state,
        "list": list,
        "notFound": not_found
    })))
}

pub async fn set(data: &Data, api: &API, args: Value) -> worker::Result<Responses> {
    let Some(account_id) = args
        .get("accountId")
        .cloned()
        .and_then(|value| serde_json::from_value::<Id>(value).ok())
    else {
        return Ok(Responses::ErrorResponse(MethodError {
            type_: "invalidArguments".to_owned(),
            description: Some("VacationResponse/set requires accountId".to_owned()),
        }));
    };
    let old_state = data.get_state(api, "vacation_response").await?;
    if args
        .get("ifInState")
        .and_then(Value::as_str)
        .is_some_and(|state| state != old_state.0)
    {
        return Ok(Responses::ErrorResponse(MethodError {
            type_: "stateMismatch".to_owned(),
            description: None,
        }));
    }

    let mut updated = Map::new();
    let mut not_updated = Map::new();
    let current = data.get_vacation_response(&account_id).await?;
    if let Some(updates) = args.get("update").and_then(Value::as_object) {
        for (id, patch) in updates {
            if id != "singleton" {
                not_updated.insert(id.clone(), serde_json::json!({"type":"notFound"}));
                continue;
            }
            let Some(patch) = patch.as_object() else {
                not_updated.insert(id.clone(), serde_json::json!({"type":"invalidProperties"}));
                continue;
            };
            let invalid: Vec<_> = patch
                .keys()
                .filter(|property| {
                    PROPERTIES
                        .get(1..)
                        .is_some_and(|properties| !properties.contains(&property.as_str()))
                })
                .cloned()
                .collect();
            if !invalid.is_empty() {
                not_updated.insert(
                    id.clone(),
                    serde_json::json!({"type":"invalidProperties","properties":invalid}),
                );
                continue;
            }
            let mut value = serde_json::to_value(&current)?;
            for (property, patch_value) in patch {
                value[property] = patch_value.clone();
            }
            let vacation: VacationResponse = match serde_json::from_value(value) {
                Ok(vacation) => vacation,
                Err(_) => {
                    not_updated.insert(id.clone(), serde_json::json!({"type":"invalidProperties"}));
                    continue;
                }
            };
            data.save_vacation_response(&account_id, &vacation).await?;
            let changed: BTreeSet<_> = patch.keys().cloned().collect();
            data.record_change(
                api,
                &account_id,
                "vacation_response",
                &Id("singleton".to_owned()),
                "updated",
                Some(&changed.into_iter().collect::<Vec<_>>()),
            )
            .await?;
            updated.insert(id.clone(), Value::Null);
        }
    }
    let new_state = data.get_state(api, "vacation_response").await?;
    let mut result = serde_json::json!({
        "accountId": account_id,
        "oldState": old_state,
        "newState": new_state,
        "updated": updated
    });
    if !not_updated.is_empty() {
        result["notUpdated"] = serde_json::json!(not_updated);
    }
    Ok(Responses::JsonResponse(result))
}
