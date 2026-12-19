use crate::auth::api::API;
use crate::data::Data;
use crate::types::internal::Id;
use crate::types::{requests, responses};
use responses::Responses;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

fn mailbox_matches_filter(
    filter: &serde_json::Value,
    mailbox: &crate::types::objects::Mailbox,
) -> bool {
    let Some(object) = filter.as_object() else {
        return true;
    };
    if let Some(operator) = object.get("operator").and_then(serde_json::Value::as_str) {
        let conditions = object["conditions"].as_array().cloned().unwrap_or_default();
        return match operator {
            "AND" => conditions
                .iter()
                .all(|condition| mailbox_matches_filter(condition, mailbox)),
            "OR" => conditions
                .iter()
                .any(|condition| mailbox_matches_filter(condition, mailbox)),
            "NOT" => conditions
                .first()
                .is_some_and(|condition| !mailbox_matches_filter(condition, mailbox)),
            _ => false,
        };
    }
    if let Some(name) = object.get("name").and_then(serde_json::Value::as_str)
        && !mailbox.name.to_lowercase().contains(&name.to_lowercase())
    {
        return false;
    }
    if let Some(role) = object.get("role") {
        let matches = match role.as_str() {
            Some(role) => mailbox.roll.as_deref() == Some(role),
            None => mailbox.roll.is_none(),
        };
        if !matches {
            return false;
        }
    }
    if let Some(parent_id) = object.get("parentId") {
        let matches = match parent_id.as_str() {
            Some(parent_id) => mailbox
                .parent_id
                .as_ref()
                .is_some_and(|id| id.as_str() == parent_id),
            None => mailbox.parent_id.is_none(),
        };
        if !matches {
            return false;
        }
    }
    if let Some(has_role) = object
        .get("hasAnyRole")
        .and_then(serde_json::Value::as_bool)
        && mailbox.roll.is_some() != has_role
    {
        return false;
    }
    if let Some(is_subscribed) = object
        .get("isSubscribed")
        .and_then(serde_json::Value::as_bool)
        && mailbox.is_subscribed != is_subscribed
    {
        return false;
    }
    true
}

fn valid_mailbox_filter(filter: &serde_json::Value) -> bool {
    let Some(object) = filter.as_object() else {
        return false;
    };
    if object.contains_key("operator") {
        let Some(operator) = object.get("operator").and_then(serde_json::Value::as_str) else {
            return false;
        };
        let Some(conditions) = object
            .get("conditions")
            .and_then(serde_json::Value::as_array)
        else {
            return false;
        };
        return matches!(operator, "AND" | "OR") && conditions.iter().all(valid_mailbox_filter)
            || operator == "NOT" && conditions.len() == 1 && valid_mailbox_filter(&conditions[0]);
    }
    object.keys().all(|key| {
        matches!(
            key.as_str(),
            "name" | "role" | "parentId" | "hasAnyRole" | "isSubscribed"
        )
    }) && object.get("name").is_none_or(|value| value.is_string())
        && object
            .get("role")
            .is_none_or(|value| value.is_string() || value.is_null())
        && object
            .get("parentId")
            .is_none_or(|value| value.is_string() || value.is_null())
        && object
            .get("hasAnyRole")
            .is_none_or(serde_json::Value::is_boolean)
        && object
            .get("isSubscribed")
            .is_none_or(serde_json::Value::is_boolean)
}

fn compare_mailboxes(
    left: &crate::types::objects::Mailbox,
    right: &crate::types::objects::Mailbox,
    sort: &[serde_json::Value],
) -> Ordering {
    for comparator in sort {
        let property = comparator["property"].as_str().unwrap_or("name");
        let ordering = match property {
            "sortOrder" => left.sort_order.cmp(&right.sort_order),
            _ => left.name.to_lowercase().cmp(&right.name.to_lowercase()),
        };
        let ordering = if comparator["isAscending"].as_bool().unwrap_or(true) {
            ordering
        } else {
            ordering.reverse()
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    left.id.cmp(&right.id)
}

fn mailbox_tree_path(
    mailbox: &crate::types::objects::Mailbox,
    by_id: &HashMap<String, crate::types::objects::Mailbox>,
) -> Vec<String> {
    let mut path = vec![mailbox.id.0.clone()];
    let mut parent_id = mailbox.parent_id.as_ref().map(|id| id.0.clone());
    let mut seen = HashSet::from([mailbox.id.0.clone()]);
    while let Some(id) = parent_id {
        if !seen.insert(id.clone()) {
            break;
        }
        let Some(parent) = by_id.get(&id) else {
            break;
        };
        path.push(id);
        parent_id = parent.parent_id.as_ref().map(|id| id.0.clone());
    }
    path.reverse();
    path
}

fn parent_would_create_cycle(
    mailbox_id: &crate::types::internal::Id,
    parent_id: Option<&crate::types::internal::Id>,
    mailboxes: &[crate::types::objects::Mailbox],
) -> bool {
    let by_id: HashMap<_, _> = mailboxes
        .iter()
        .map(|mailbox| (mailbox.id.clone(), mailbox))
        .collect();
    let mut next = parent_id.cloned();
    let mut visited = HashSet::new();
    while let Some(parent) = next {
        if parent == *mailbox_id || !visited.insert(parent.clone()) {
            return true;
        }
        next = by_id
            .get(&parent)
            .and_then(|mailbox| mailbox.parent_id.clone());
    }
    false
}

pub async fn get(
    data: &Data,
    api: &API,
    args: serde_json::Value,
) -> Result<Responses, worker::Error> {
    let get_request: requests::GetRequest = serde_json::from_value(args)?;
    let (mailboxes, not_found) = data
        .get_mailboxes(&get_request.account_id, get_request.ids.as_deref())
        .await?;
    let state = data.get_state(api, "mailbox").await?;
    let list: Vec<_> = mailboxes
        .into_iter()
        .map(|mailbox| {
            let mut value = serde_json::to_value(mailbox)?;
            if let Some(properties) = &get_request.properties {
                if let Some(object) = value.as_object_mut() {
                    object.retain(|property, _| {
                        property == "id" || properties.iter().any(|p| p == property)
                    });
                }
            }
            Ok(value)
        })
        .collect::<Result<_, serde_json::Error>>()?;
    Ok(Responses::JsonResponse(serde_json::json!({
        "accountId": get_request.account_id,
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
    super::changes::get(data, api, args, "mailbox").await
}

/// Filter and sort mailboxes without pagination.  Shared by Mailbox/query
/// and Mailbox/queryChanges; callers validate the filter and sort arguments
/// before calling.
pub async fn query_ids(
    data: &Data,
    account_id: &Id,
    args: &serde_json::Value,
) -> Result<Vec<Id>, worker::Error> {
    let mut mailboxes = data.get_all_mailboxes(account_id).await?;
    let all_by_id: HashMap<_, _> = mailboxes
        .iter()
        .cloned()
        .map(|mailbox| (mailbox.id.0.clone(), mailbox))
        .collect();
    let filter = &args["filter"];
    mailboxes.retain(|mailbox| mailbox_matches_filter(filter, mailbox));
    let by_id: HashMap<_, _> = mailboxes
        .iter()
        .cloned()
        .map(|mailbox| (mailbox.id.0.clone(), mailbox))
        .collect();
    if args["filterAsTree"].as_bool().unwrap_or(false) {
        let matching_ids: HashSet<_> = mailboxes
            .iter()
            .map(|mailbox| mailbox.id.0.clone())
            .collect();
        mailboxes.retain(|mailbox| {
            let mut parent_id = mailbox.parent_id.as_ref().map(|id| id.0.clone());
            let mut seen = HashSet::new();
            while let Some(id) = parent_id {
                if !seen.insert(id.clone()) || !matching_ids.contains(&id) {
                    return false;
                }
                parent_id = by_id
                    .get(&id)
                    .and_then(|parent| parent.parent_id.as_ref().map(|id| id.0.clone()));
            }
            true
        });
    }
    let mut sort = args["sort"].as_array().cloned().unwrap_or_default();
    if sort.is_empty() {
        sort = vec![serde_json::json!({"property": "name", "isAscending": true})];
    }
    if args["sortAsTree"].as_bool().unwrap_or(false) {
        let paths: HashMap<_, _> = mailboxes
            .iter()
            .map(|mailbox| (mailbox.id.0.clone(), mailbox_tree_path(mailbox, &all_by_id)))
            .collect();
        mailboxes.sort_by(|left, right| {
            let left_path = &paths[&left.id.0];
            let right_path = &paths[&right.id.0];
            for (left_id, right_id) in left_path.iter().zip(right_path) {
                if left_id != right_id {
                    if let (Some(left_node), Some(right_node)) =
                        (all_by_id.get(left_id), all_by_id.get(right_id))
                    {
                        let ordering = compare_mailboxes(left_node, right_node, &sort);
                        if ordering != Ordering::Equal {
                            return ordering;
                        }
                    }
                    return left_id.cmp(right_id);
                }
            }
            left_path.len().cmp(&right_path.len())
        });
    } else {
        mailboxes.sort_by(|left, right| compare_mailboxes(left, right, &sort));
    }
    Ok(mailboxes.into_iter().map(|mailbox| mailbox.id).collect())
}

pub async fn query(
    data: &Data,
    api: &API,
    args: serde_json::Value,
) -> Result<Responses, worker::Error> {
    let account_id: Id = serde_json::from_value(args["accountId"].clone())?;
    let filter = &args["filter"];
    if !filter.is_null() && !valid_mailbox_filter(filter) {
        return Ok(Responses::ErrorResponse(responses::MethodError {
            type_: "invalidArguments".to_owned(),
            description: Some("Invalid Mailbox/query filter".to_owned()),
        }));
    }
    let sort = args["sort"].as_array().cloned().unwrap_or_default();
    if sort.iter().any(|comparator| {
        !matches!(comparator["property"].as_str(), Some("name" | "sortOrder"))
            || comparator
                .get("isAscending")
                .is_some_and(|value| !value.is_boolean())
    }) {
        return Ok(Responses::ErrorResponse(responses::MethodError {
            type_: "unsupportedSort".to_owned(),
            description: None,
        }));
    }
    if args
        .get("position")
        .is_some_and(|position| !position.is_u64())
        || args.get("limit").is_some_and(|limit| !limit.is_u64())
    {
        return Ok(Responses::ErrorResponse(responses::MethodError {
            type_: "invalidArguments".to_owned(),
            description: Some("position and limit must be unsigned integers".to_owned()),
        }));
    }
    let ids = query_ids(data, &account_id, &args).await?;
    let query_state = data.get_state(api, "mailbox").await?;
    // Remember the query so Mailbox/queryChanges can re-run it and diff ids.
    let snapshot_args = serde_json::json!({
        "filter": args.get("filter").cloned().unwrap_or(serde_json::Value::Null),
        "sort": args.get("sort").cloned().unwrap_or(serde_json::Value::Null),
        "filterAsTree": args
            .get("filterAsTree")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        "sortAsTree": args
            .get("sortAsTree")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
    })
    .to_string();
    let mut hasher = Sha256::new();
    hasher.update(snapshot_args.as_bytes());
    let query_hash = hex::encode(hasher.finalize());
    if let Ok(state_number) = query_state.0.parse::<u64>() {
        data.save_query_snapshot(
            api,
            &account_id,
            "mailbox",
            &query_hash,
            state_number,
            &ids,
            &snapshot_args,
        )
        .await?;
    }

    let total = ids.len() as u32;
    let mut position = args["position"].as_u64().unwrap_or(0) as usize;
    if let Some(anchor) = args["anchor"].as_str() {
        let Some(anchor_position) = ids.iter().position(|id| id.as_str() == anchor) else {
            return Ok(Responses::ErrorResponse(responses::MethodError {
                type_: "anchorNotFound".to_owned(),
                description: None,
            }));
        };
        let offset = args["anchorOffset"].as_i64().unwrap_or(0);
        position = (anchor_position as i64 + offset).clamp(0, ids.len() as i64) as usize;
    }
    position = position.min(ids.len());
    let limit = args["limit"].as_u64().map(|limit| limit as usize);
    let page_ids: Vec<_> = ids
        .iter()
        .skip(position)
        .take(limit.unwrap_or(usize::MAX))
        .cloned()
        .collect();
    let mut result = serde_json::json!({
        "accountId": account_id,
        "queryState": query_state,
        "canCalculateChanges": true,
        "position": position,
        "ids": page_ids
    });
    if args["calculateTotal"].as_bool().unwrap_or(false) {
        result["total"] = serde_json::json!(total);
    }
    if let Some(requested_limit) = limit {
        result["limit"] = serde_json::json!(requested_limit);
    }
    Ok(Responses::JsonResponse(result))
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
        return Ok(set_error("invalidArguments", Some("accountId is required")));
    };
    let old_state = data.get_state(api, "mailbox").await?;
    if args
        .get("ifInState")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|state| state != old_state.0)
    {
        return Ok(set_error("stateMismatch", None));
    }

    let mut current = data.get_all_mailboxes(&account_id).await?;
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
                    set_error_value("invalidProperties", None),
                );
                continue;
            };
            if object.keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "name" | "parentId" | "role" | "sortOrder" | "isSubscribed"
                )
            }) {
                not_created.insert(
                    creation_id.clone(),
                    set_error_value("invalidProperties", None),
                );
                continue;
            }
            let Some(name) = object.get("name").and_then(serde_json::Value::as_str) else {
                not_created.insert(
                    creation_id.clone(),
                    serde_json::json!({"type":"invalidProperties","properties":["name"]}),
                );
                continue;
            };
            if name.trim().is_empty() || name.len() > 255 {
                not_created.insert(
                    creation_id.clone(),
                    serde_json::json!({"type":"invalidProperties","properties":["name"]}),
                );
                continue;
            }
            let parent_id = match parse_optional_id(object.get("parentId")) {
                Ok(parent_id) => parent_id,
                Err(()) => {
                    not_created.insert(
                        creation_id.clone(),
                        serde_json::json!({"type":"invalidProperties","properties":["parentId"]}),
                    );
                    continue;
                }
            };
            if parent_id
                .as_ref()
                .is_some_and(|parent| !current.iter().any(|mailbox| mailbox.id == *parent))
            {
                not_created.insert(creation_id.clone(), set_error_value("parentNotFound", None));
                continue;
            }
            let role = match parse_role(object.get("role")) {
                Ok(role) => role,
                Err(()) => {
                    not_created.insert(
                        creation_id.clone(),
                        serde_json::json!({"type":"invalidProperties","properties":["role"]}),
                    );
                    continue;
                }
            };
            if role.as_ref().is_some_and(|role| {
                current
                    .iter()
                    .any(|mailbox| mailbox.roll.as_ref() == Some(role))
            }) {
                not_created.insert(
                    creation_id.clone(),
                    set_error_value("roleAlreadyExists", None),
                );
                continue;
            }
            let sort_order = match object.get("sortOrder") {
                Some(value) => match value.as_u64().and_then(|value| u32::try_from(value).ok()) {
                    Some(value) => value,
                    None => {
                        not_created.insert(
                            creation_id.clone(),
                            serde_json::json!({"type":"invalidProperties","properties":["sortOrder"]}),
                        );
                        continue;
                    }
                },
                None => 0,
            };
            let is_subscribed = match object.get("isSubscribed") {
                Some(value) => match value.as_bool() {
                    Some(value) => value,
                    None => {
                        not_created.insert(
                            creation_id.clone(),
                            serde_json::json!({"type":"invalidProperties","properties":["isSubscribed"]}),
                        );
                        continue;
                    }
                },
                None => true,
            };
            if current
                .iter()
                .any(|mailbox| mailbox.parent_id == parent_id && mailbox.name == name)
            {
                not_created.insert(
                    creation_id.clone(),
                    set_error_value("mailboxNameAlreadyExists", None),
                );
                continue;
            }
            let mailbox = crate::types::objects::Mailbox {
                id: data.new_id("M").await?,
                name: name.to_owned(),
                parent_id,
                roll: role,
                sort_order,
                total_emails: 0,
                unread_emails: 0,
                total_threads: 0,
                unread_threads: 0,
                my_rights: 511_u16.into(),
                is_subscribed,
            };
            data.save_mailbox(&account_id, &mailbox).await?;
            data.record_change(api, &account_id, "mailbox", &mailbox.id, "created", None)
                .await?;
            let result = serde_json::to_value(&mailbox)?;
            current.push(mailbox);
            created.insert(creation_id.clone(), result);
        }
    }

    if let Some(changes) = args.get("update").and_then(serde_json::Value::as_object) {
        for (id, patch) in changes {
            let mailbox_id = match crate::types::internal::Id::try_from(id.clone()) {
                Ok(id) => id,
                Err(_) => {
                    not_updated.insert(id.clone(), set_error_value("notFound", None));
                    continue;
                }
            };
            let Some(index) = current.iter().position(|mailbox| mailbox.id == mailbox_id) else {
                not_updated.insert(id.clone(), set_error_value("notFound", None));
                continue;
            };
            let Some(patch) = patch.as_object() else {
                not_updated.insert(id.clone(), set_error_value("invalidProperties", None));
                continue;
            };
            if patch.keys().any(|property| {
                !matches!(
                    property.as_str(),
                    "name" | "parentId" | "role" | "sortOrder" | "isSubscribed"
                )
            }) {
                not_updated.insert(id.clone(), set_error_value("invalidProperties", None));
                continue;
            }
            let mut mailbox = current[index].clone();
            let mut changed_properties = Vec::new();
            let mut invalid_property = None;
            if let Some(value) = patch.get("name") {
                if let Some(name) = value
                    .as_str()
                    .filter(|name| !name.trim().is_empty() && name.len() <= 255)
                {
                    if mailbox.name != name {
                        mailbox.name = name.to_owned();
                        changed_properties.push("name");
                    }
                } else {
                    invalid_property = Some("name");
                }
            }
            if let Some(value) = patch.get("parentId") {
                match parse_optional_id(Some(value)) {
                    Ok(parent_id) => {
                        if parent_id.as_ref().is_some_and(|parent| {
                            !current.iter().any(|candidate| candidate.id == *parent)
                        }) {
                            invalid_property = Some("parentId");
                        } else if parent_would_create_cycle(
                            &mailbox.id,
                            parent_id.as_ref(),
                            &current,
                        ) {
                            invalid_property = Some("parentId");
                        } else if mailbox.parent_id != parent_id {
                            mailbox.parent_id = parent_id;
                            changed_properties.push("parentId");
                        }
                    }
                    Err(()) => invalid_property = Some("parentId"),
                }
            }
            if let Some(value) = patch.get("role") {
                match parse_role(Some(value)) {
                    Ok(role) => {
                        if role.as_ref().is_some_and(|role| {
                            current.iter().enumerate().any(|(other_index, other)| {
                                other_index != index && other.roll.as_ref() == Some(role)
                            })
                        }) {
                            invalid_property = Some("role");
                        } else if mailbox.roll != role {
                            mailbox.roll = role;
                            changed_properties.push("role");
                        }
                    }
                    Err(()) => invalid_property = Some("role"),
                }
            }
            if let Some(value) = patch.get("sortOrder") {
                if let Some(sort_order) = value.as_u64().and_then(|value| u32::try_from(value).ok())
                {
                    if mailbox.sort_order != sort_order {
                        mailbox.sort_order = sort_order;
                        changed_properties.push("sortOrder");
                    }
                } else {
                    invalid_property = Some("sortOrder");
                }
            }
            if let Some(value) = patch.get("isSubscribed") {
                if let Some(is_subscribed) = value.as_bool() {
                    if mailbox.is_subscribed != is_subscribed {
                        mailbox.is_subscribed = is_subscribed;
                        changed_properties.push("isSubscribed");
                    }
                } else {
                    invalid_property = Some("isSubscribed");
                }
            }
            if let Some(property) = invalid_property {
                not_updated.insert(
                    id.clone(),
                    serde_json::json!({"type":"invalidProperties","properties":[property]}),
                );
                continue;
            }
            if current.iter().enumerate().any(|(other_index, other)| {
                other_index != index
                    && other.parent_id == mailbox.parent_id
                    && other.name == mailbox.name
            }) {
                not_updated.insert(
                    id.clone(),
                    set_error_value("mailboxNameAlreadyExists", None),
                );
                continue;
            }
            if changed_properties.is_empty() {
                updated.insert(id.clone(), serde_json::Value::Null);
                continue;
            }
            data.save_mailbox(&account_id, &mailbox).await?;
            data.record_change(
                api,
                &account_id,
                "mailbox",
                &mailbox.id,
                "updated",
                Some(
                    &changed_properties
                        .iter()
                        .map(|property| property.to_string())
                        .collect::<Vec<_>>(),
                ),
            )
            .await?;
            current[index] = mailbox;
            // RFC 8620 3.4: an "updated" value is a Foo object holding only
            // properties that changed outside the PatchObject, or null.  A
            // patch never changes anything else, so this stays null.
            updated.insert(id.clone(), serde_json::Value::Null);
        }
    }

    if let Some(ids) = args.get("destroy").and_then(serde_json::Value::as_array) {
        let remove_emails = args
            .get("onDestroyRemoveEmails")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        for value in ids {
            let Some(id) = value.as_str() else {
                return Ok(set_error(
                    "invalidArguments",
                    Some("destroy must contain IDs"),
                ));
            };
            let Ok(mailbox_id) = crate::types::internal::Id::try_from(id.to_owned()) else {
                not_destroyed.insert(id.to_owned(), set_error_value("notFound", None));
                continue;
            };
            if let Some(blocker) = data
                .mailbox_destroy_blocker(&account_id, &mailbox_id)
                .await?
            {
                if blocker == "mailboxHasEmail" && remove_emails {
                    // RFC 8621 §2.5: remove the emails from the mailbox;
                    // emails left without any other mailbox are destroyed.
                    let removed =
                        data.remove_emails_from_mailbox(&account_id, &mailbox_id)
                            .await?;
                    for removed_email in removed {
                        if removed_email.destroyed {
                            data.record_change(
                                api,
                                &account_id,
                                "email",
                                &removed_email.id,
                                "destroyed",
                                None,
                            )
                            .await?;
                            let (threads, _) = data
                                .get_threads(
                                    &account_id,
                                    Some(std::slice::from_ref(&removed_email.thread_id)),
                                )
                                .await?;
                            let thread_change =
                                if threads.is_empty() { "destroyed" } else { "updated" };
                            data.record_change(
                                api,
                                &account_id,
                                "thread",
                                &removed_email.thread_id,
                                thread_change,
                                None,
                            )
                            .await?;
                        } else {
                            data.record_change(
                                api,
                                &account_id,
                                "email",
                                &removed_email.id,
                                "updated",
                                Some(&["mailboxIds".to_owned()]),
                            )
                            .await?;
                        }
                    }
                } else {
                    not_destroyed.insert(id.to_owned(), set_error_value(blocker, None));
                    continue;
                }
            }
            if data.delete_mailbox(&account_id, &mailbox_id).await? {
                data.record_change(api, &account_id, "mailbox", &mailbox_id, "destroyed", None)
                    .await?;
                destroyed.push(mailbox_id.clone());
                current.retain(|mailbox| mailbox.id != mailbox_id);
            } else {
                not_destroyed.insert(id.to_owned(), set_error_value("notFound", None));
            }
        }
    }

    Ok(Responses::JsonResponse(serde_json::json!({
        "accountId": account_id,
        "oldState": old_state,
        "newState": data.get_state(api, "mailbox").await?,
        "created": created,
        "notCreated": not_created,
        "updated": updated,
        "notUpdated": not_updated,
        "destroyed": destroyed,
        "notDestroyed": not_destroyed
    })))
}

fn set_error(error_type: &str, description: Option<&str>) -> Responses {
    Responses::ErrorResponse(responses::MethodError {
        type_: error_type.to_owned(),
        description: description.map(str::to_owned),
    })
}

fn set_error_value(error_type: &str, description: Option<&str>) -> serde_json::Value {
    let mut value = serde_json::json!({"type": error_type});
    if let Some(description) = description {
        value["description"] = serde_json::Value::String(description.to_owned());
    }
    value
}

fn parse_optional_id(
    value: Option<&serde_json::Value>,
) -> Result<Option<crate::types::internal::Id>, ()> {
    match value {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(value)) => {
            crate::types::internal::Id::try_from(value.clone())
                .map(Some)
                .map_err(|_| ())
        }
        Some(_) => Err(()),
    }
}

fn parse_role(value: Option<&serde_json::Value>) -> Result<Option<String>, ()> {
    const ROLES: &[&str] = &[
        "inbox",
        "archive",
        "drafts",
        "flagged",
        "junk",
        "sent",
        "trash",
        "important",
    ];
    match value {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(value)) if ROLES.contains(&value.as_str()) => {
            Ok(Some(value.clone()))
        }
        _ => Err(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mailbox(id: &str, name: &str, role: Option<&str>) -> crate::types::objects::Mailbox {
        crate::types::objects::Mailbox {
            id: crate::types::internal::Id(id.to_owned()),
            name: name.to_owned(),
            parent_id: None,
            roll: role.map(str::to_owned),
            sort_order: 0,
            total_emails: 0,
            unread_emails: 0,
            total_threads: 0,
            unread_threads: 0,
            my_rights: 0_u16.into(),
            is_subscribed: true,
        }
    }

    #[test]
    fn mailbox_filter_matches_substrings_and_null_roles() {
        let inbox = mailbox("inbox", "Inbox", Some("inbox"));
        let archive = mailbox("archive", "Archive 2025", None);
        assert!(mailbox_matches_filter(
            &serde_json::json!({"name": "CHIVE", "role": null}),
            &archive
        ));
        assert!(!mailbox_matches_filter(
            &serde_json::json!({"name": "CHIVE", "role": null}),
            &inbox
        ));
    }

    #[test]
    fn mailbox_filter_supports_logical_operators_and_rejects_unknown_fields() {
        let inbox = mailbox("inbox", "Inbox", Some("inbox"));
        let filter = serde_json::json!({
            "operator": "OR",
            "conditions": [{"name": "sent"}, {"role": "inbox"}]
        });
        assert!(valid_mailbox_filter(&filter));
        assert!(mailbox_matches_filter(&filter, &inbox));
        assert!(!valid_mailbox_filter(&serde_json::json!({"unknown": true})));
    }

    #[test]
    fn parent_update_rejects_cycles() {
        let root = mailbox("root", "Root", None);
        let mut child = mailbox("child", "Child", None);
        child.parent_id = Some(root.id.clone());
        let mailboxes = vec![root.clone(), child.clone()];
        assert!(parent_would_create_cycle(
            &root.id,
            Some(&child.id),
            &mailboxes
        ));
        assert!(!parent_would_create_cycle(
            &child.id,
            Some(&root.id),
            &mailboxes
        ));
    }
}
