use crate::auth::api::API;
use crate::data::Data;
use crate::types::{
    internal::Id,
    objects::Identity,
    requests::GetRequest,
    responses::{MethodError, Responses},
};
use serde_json::{Map, Value};
use std::collections::HashSet;

const IDENTITY_PROPERTIES: &[&str] = &[
    "id",
    "name",
    "email",
    "replyTo",
    "bcc",
    "textSignature",
    "htmlSignature",
    "mayDelete",
];

fn project(value: &mut Value, properties: Option<&[String]>) {
    let Some(properties) = properties else {
        return;
    };
    if let Some(object) = value.as_object_mut() {
        object.retain(|name, _| name == "id" || properties.iter().any(|property| property == name));
    }
}

fn set_error(error_type: &str, description: Option<&str>) -> Value {
    let mut value = serde_json::json!({"type": error_type});
    if let Some(description) = description {
        value["description"] = Value::String(description.to_owned());
    }
    value
}

pub async fn get(data: &Data, api: &API, args: Value) -> worker::Result<Responses> {
    let request: GetRequest = match serde_json::from_value(args) {
        Ok(request) => request,
        Err(_) => {
            return Ok(Responses::ErrorResponse(MethodError {
                type_: "invalidArguments".to_owned(),
                description: Some("Identity/get requires accountId".to_owned()),
            }));
        }
    };
    if request
        .properties
        .as_deref()
        .is_some_and(|properties| !supported_properties(properties))
    {
        return Ok(Responses::ErrorResponse(MethodError {
            type_: "invalidArguments".to_owned(),
            description: Some("Identity/get requested an unknown property".to_owned()),
        }));
    }
    let (identities, not_found) = data
        .get_identities(&request.account_id, request.ids.as_deref())
        .await?;
    let state = data.get_state(api, "identity").await?;
    let mut list = Vec::with_capacity(identities.len());
    for identity in identities {
        let mut value = serde_json::to_value(identity)?;
        project(&mut value, request.properties.as_deref());
        list.push(value);
    }
    Ok(Responses::JsonResponse(serde_json::json!({
        "accountId": request.account_id,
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
            description: Some("Identity/set requires accountId".to_owned()),
        }));
    };
    let old_state = data.get_state(api, "identity").await?;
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

    let mut created = Map::new();
    let mut not_created = Map::new();
    let mut updated = Map::new();
    let mut not_updated = Map::new();
    let mut destroyed = Vec::<Id>::new();
    let mut not_destroyed = Map::new();
    let (mut current, _) = data.get_identities(&account_id, None).await?;
    let allowed_emails: HashSet<_> = data
        .get_accounts(api)
        .await?
        .into_iter()
        .filter(|account| account.can_write)
        .map(|account| account.email)
        .collect();

    if let Some(create) = args.get("create").and_then(Value::as_object) {
        for (creation_id, value) in create {
            let Some(object) = value.as_object() else {
                not_created.insert(creation_id.clone(), set_error("invalidProperties", None));
                continue;
            };
            let invalid: Vec<_> = object
                .keys()
                .filter(|property| {
                    !matches!(
                        property.as_str(),
                        "name" | "email" | "replyTo" | "bcc" | "textSignature" | "htmlSignature"
                    )
                })
                .cloned()
                .collect();
            if !invalid.is_empty() {
                not_created.insert(
                    creation_id.clone(),
                    serde_json::json!({"type":"invalidProperties","properties":invalid}),
                );
                continue;
            }
            let Some(email) = object.get("email").and_then(Value::as_str) else {
                not_created.insert(
                    creation_id.clone(),
                    serde_json::json!({"type":"invalidProperties","properties":["email"]}),
                );
                continue;
            };
            if !allowed_emails.contains(email) {
                not_created.insert(creation_id.clone(), set_error("forbiddenFrom", None));
                continue;
            }
            let identity_id = data.new_id("I").await?;
            let mut identity_value = value.clone();
            identity_value["id"] = serde_json::json!(identity_id);
            identity_value["mayDelete"] = Value::Bool(true);
            for (property, default) in [
                ("name", Value::String(String::new())),
                ("textSignature", Value::String(String::new())),
                ("htmlSignature", Value::String(String::new())),
            ] {
                if identity_value.get(property).is_none() {
                    identity_value[property] = default;
                }
            }
            let identity: Identity = match serde_json::from_value(identity_value) {
                Ok(identity) => identity,
                Err(_) => {
                    not_created.insert(
                        creation_id.clone(),
                        set_error("invalidProperties", Some("Invalid Identity properties")),
                    );
                    continue;
                }
            };
            data.save_identity(&account_id, &identity).await?;
            data.record_change(api, &account_id, "identity", &identity.id, "created", None)
                .await?;
            current.push(identity.clone());
            created.insert(creation_id.clone(), serde_json::to_value(identity)?);
        }
    }

    if let Some(update) = args.get("update").and_then(Value::as_object) {
        for (id, patch) in update {
            let identity_id = match Id::try_from(id.clone()) {
                Ok(id) => id,
                Err(_) => {
                    not_updated.insert(id.clone(), set_error("notFound", None));
                    continue;
                }
            };
            let Some(existing) = current.iter().find(|identity| identity.id == identity_id) else {
                not_updated.insert(id.clone(), set_error("notFound", None));
                continue;
            };
            let Some(patch) = patch.as_object() else {
                not_updated.insert(id.clone(), set_error("invalidProperties", None));
                continue;
            };
            let invalid: Vec<_> = patch
                .keys()
                .filter(|property| {
                    !matches!(
                        property.as_str(),
                        "name" | "replyTo" | "bcc" | "textSignature" | "htmlSignature"
                    )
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
            let mut updated_value = serde_json::to_value(existing)?;
            for (property, value) in patch {
                updated_value[property] = value.clone();
            }
            let identity: Identity = match serde_json::from_value(updated_value) {
                Ok(identity) => identity,
                Err(_) => {
                    not_updated.insert(
                        id.clone(),
                        set_error("invalidProperties", Some("Invalid Identity properties")),
                    );
                    continue;
                }
            };
            data.save_identity(&account_id, &identity).await?;
            let properties: Vec<_> = patch.keys().cloned().collect();
            data.record_change(
                api,
                &account_id,
                "identity",
                &identity.id,
                "updated",
                Some(&properties),
            )
            .await?;
            current.retain(|item| item.id != identity.id);
            current.push(identity);
            updated.insert(id.clone(), Value::Null);
        }
    }

    if let Some(destroy) = args.get("destroy").and_then(Value::as_array) {
        for value in destroy {
            let Some(id) = value.as_str() else {
                continue;
            };
            let Ok(identity_id) = Id::try_from(id.to_owned()) else {
                not_destroyed.insert(id.to_owned(), set_error("notFound", None));
                continue;
            };
            let Some(identity) = current.iter().find(|identity| identity.id == identity_id) else {
                not_destroyed.insert(id.to_owned(), set_error("notFound", None));
                continue;
            };
            if !identity.may_delete {
                not_destroyed.insert(id.to_owned(), set_error("forbidden", None));
                continue;
            }
            if data.delete_identity(&account_id, &identity_id).await? {
                data.record_change(
                    api,
                    &account_id,
                    "identity",
                    &identity_id,
                    "destroyed",
                    None,
                )
                .await?;
                current.retain(|item| item.id != identity_id);
                destroyed.push(identity_id);
            } else {
                not_destroyed.insert(id.to_owned(), set_error("forbidden", None));
            }
        }
    }

    let new_state = data.get_state(api, "identity").await?;
    let mut result = serde_json::json!({
        "accountId": account_id,
        "oldState": old_state,
        "newState": new_state,
        "created": created,
        "updated": updated,
        "destroyed": destroyed
    });
    if !not_created.is_empty() {
        result["notCreated"] = serde_json::json!(not_created);
    }
    if !not_updated.is_empty() {
        result["notUpdated"] = serde_json::json!(not_updated);
    }
    if !not_destroyed.is_empty() {
        result["notDestroyed"] = serde_json::json!(not_destroyed);
    }
    Ok(Responses::JsonResponse(result))
}

pub fn supported_properties(properties: &[String]) -> bool {
    properties
        .iter()
        .all(|property| IDENTITY_PROPERTIES.contains(&property.as_str()))
}
