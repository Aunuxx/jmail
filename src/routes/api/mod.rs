mod changes;
pub(crate) mod email;
mod email_submission;
mod identity;
mod mailbox;
mod query_changes;
mod search_snippet;
mod thread;
mod vacation_response;

use crate::auth::api::API;
use crate::data::Data;
use crate::types::internal::Id;
use crate::types::requests::{MethodObjects, MethodTypes};
use crate::types::{requests, responses};
use std::sync::OnceLock;
use worker::{Method, Request, Response, console_debug, console_log};

static UNIMPLEMENTED_METHODS_LOGGED: OnceLock<()> = OnceLock::new();

pub fn debug_unimplemented_methods() {
    UNIMPLEMENTED_METHODS_LOGGED.get_or_init(|| {
        console_debug!("Known RFC 8621 limitations:");
        console_debug!("  Mailbox/set destroy is blocked for mailboxes with children");
        console_debug!("  EmailSubmission/set (create only; update and destroy are unsupported)");
        console_debug!("  Email/queryChanges ignores the upToId optimization");
    });
}

/// Resolves a reference `path` (RFC 8620 §3.6): a JSON Pointer whose `*`
/// segments match every key of an object or every element of an array,
/// collecting the matches into an array.
fn resolve_reference_path<'a>(
    value: &'a serde_json::Value,
    path: &str,
) -> Option<serde_json::Value> {
    if path.is_empty() {
        return Some(value.clone());
    }
    let tokens: Vec<String> = path
        .strip_prefix('/')?
        .split('/')
        .map(|token| token.replace("~1", "/").replace("~0", "~"))
        .collect();
    resolve_reference_tokens(value, &tokens)
}

fn resolve_reference_tokens<'a>(
    value: &'a serde_json::Value,
    tokens: &[String],
) -> Option<serde_json::Value> {
    let Some((token, rest)) = tokens.split_first() else {
        return Some(value.clone());
    };
    match value {
        serde_json::Value::Object(map) => resolve_reference_tokens(map.get(token.as_str())?, rest),
        serde_json::Value::Array(items) => {
            if token == "*" {
                let mut resolved = Vec::new();
                for item in items {
                    // RFC 8620 §3.7: a match that is itself an array is spliced
                    // into the output rather than nested, so `/list/*/emailIds`
                    // yields one flat list of ids across every thread.
                    match resolve_reference_tokens(item, rest) {
                        Some(serde_json::Value::Array(nested)) => resolved.extend(nested),
                        Some(value) => resolved.push(value),
                        None => {}
                    }
                }
                Some(serde_json::Value::Array(resolved))
            } else {
                resolve_reference_tokens(items.get(token.parse::<usize>().ok()?)?, rest)
            }
        }
        _ => None,
    }
}

/// Applies the RFC 8620 §3.6 rule that an argument name prefixed with `#` is a
/// back-reference: the referenced value replaces the argument under its plain
/// name. Returns the description of the first error to reject the call with.
fn normalize_reference_arguments(
    args: &mut serde_json::Value,
    previous: &[(Id, String, serde_json::Value)],
) -> Result<(), String> {
    let Some(map) = args.as_object_mut() else {
        return Ok(());
    };
    let entries: Vec<(String, serde_json::Value)> =
        std::mem::take(map).into_iter().collect();
    let plain_names: std::collections::HashSet<String> = entries
        .iter()
        .filter(|(key, _)| !key.starts_with('#'))
        .map(|(key, _)| key.clone())
        .collect();

    let mut normalized = serde_json::Map::new();
    for (key, value) in entries {
        let Some(reference) = key.strip_prefix('#') else {
            normalized.insert(key, value);
            continue;
        };
        let resolved = resolve_back_reference(&value, previous).ok_or_else(|| {
            format!("Cannot resolve result reference for argument {reference}")
        })?;
        if plain_names.contains(reference) {
            return Err(format!("Argument {reference} is given twice"));
        }
        normalized.insert(reference.to_owned(), resolved);
    }
    *map = normalized;
    Ok(())
}

fn resolve_back_reference(
    value: &serde_json::Value,
    previous: &[(Id, String, serde_json::Value)],
) -> Option<serde_json::Value> {
    let map = value.as_object()?;
    if !(map.contains_key("resultOf") && map.contains_key("name") && map.contains_key("path")) {
        return None;
    }
    let result_of = map.get("resultOf")?.as_str()?;
    let path = map.get("path")?.as_str()?;
    let reference_name = map.get("name")?.as_str()?;
    let (_, _, response) = previous.iter().find(|(id, method_name, _)| {
        Id::try_from(result_of.to_owned()).is_ok_and(|result_id| {
            *id == result_id && method_name == reference_name
        })
    })?;
    resolve_reference_path(response, path)
}

pub async fn handle(mut req: Request, data: Data) -> worker::Result<Response> {
    if req.method() != Method::Post {
        return Response::error("JMAP method calls require POST", 405);
    }
    if let Ok(Some(content_type)) = req.headers().get("Content-Type") {
        if !content_type.to_lowercase().starts_with("application/json") {
            return Response::error("Content-Type must be application/json", 415);
        }
    } else {
        return Response::error("Content-Type must be application/json", 415);
    }
    let api = match API::try_new(&req) {
        Some(api) => api,
        None => return Response::error("API format invalid", 401),
    };
    let body = match req.bytes().await {
        Ok(body) => body,
        Err(error) => return Response::error(error.to_string(), 400),
    };
    if body.len() > 10_000_000 {
        return Response::from_json(&serde_json::json!({
            "type": "requestTooLarge",
            "description": "JMAP request exceeds maxSizeRequest"
        }))
        .map(|response| response.with_status(400));
    }
    let request_value: serde_json::Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(error) => {
            return Response::from_json(&serde_json::json!({
                "type": "notJSON",
                "description": error.to_string()
            }))
            .map(|response| response.with_status(400));
        }
    };
    let mut request: requests::Request = match serde_json::from_value(request_value) {
        Ok(request) => request,
        Err(error) => {
            return Response::from_json(&serde_json::json!({
                "type": "notRequest",
                "description": error.to_string()
            }))
            .map(|response| response.with_status(400));
        }
    };
    let accounts = data.get_accounts(&api).await?;
    if accounts.is_empty() {
        return Response::error("Invalid API key", 401);
    }

    for capability in &request.using {
        if capability != "urn:ietf:params:jmap:core"
            && capability != "urn:ietf:params:jmap:mail"
            && capability != "urn:ietf:params:jmap:submission"
            && capability != "urn:ietf:params:jmap:vacationresponse"
            || (capability == "urn:ietf:params:jmap:submission" && !data.supports_submission())
        {
            let error = responses::MethodError {
                type_: "unknownCapability".to_owned(),
                description: Some(format!("Unknown capability: {capability}")),
            };
            return Response::from_json(&serde_json::json!({
                "type": error.type_,
                "description": error.description,
            }))
            .map(|response| response.with_status(400));
        }
    }

    let method_calls = std::mem::take(&mut request.method_calls);
    if method_calls.len() > 16 {
        return Response::from_json(&serde_json::json!({
            "type": "requestTooLarge",
            "description": "A JMAP request may contain at most 16 method calls"
        }))
        .map(|response| response.with_status(400));
    }

    let mut response = responses::Response {
        method_responses: Vec::with_capacity(method_calls.len()),
        created_ids: None,
        session_state: data.get_state(&api, "session").await?,
    };

    let mut created_ids = std::collections::HashMap::new();
    let mut previous_responses: Vec<(Id, String, serde_json::Value)> = Vec::new();
    for (method, mut args, id) in method_calls {
        if let Err(description) = normalize_reference_arguments(&mut args, &previous_responses) {
            response.method_responses.push((
                "error".to_owned(),
                responses::Responses::ErrorResponse(responses::MethodError {
                    type_: "invalidResultReference".to_owned(),
                    description: Some(description),
                }),
                id.clone(),
            ));
            continue;
        }
        let method_name = method.str.clone();
        console_log!("{:?}", method_name);
        let account_error = match method.object {
            MethodObjects::Mailbox
            | MethodObjects::Email
            | MethodObjects::Thread
            | MethodObjects::SearchSnippet
            | MethodObjects::Identity
            | MethodObjects::EmailSubmission
            | MethodObjects::VacationResponse => match args
                .get("accountId")
                .and_then(serde_json::Value::as_str)
                .and_then(|account_id| accounts.iter().find(|account| account.id == account_id))
            {
                Some(account) if !account.can_read => Some("accountNotFound"),
                Some(account)
                    if matches!(
                        &method.type_,
                        MethodTypes::Set | MethodTypes::Copy | MethodTypes::Import
                    ) && !account.can_write =>
                {
                    Some("accountReadOnly")
                }
                Some(_) => None,
                None => Some("accountNotFound"),
            },
            _ => None,
        };
        // Most methods produce one response; Email/copy can produce a second
        // (the implicit Email/set destroying originals) with the same call id
        // but a different method name.
        let results: Vec<(Option<String>, responses::Responses)> =
            if let Some(error_type) = account_error {
                vec![(
                    None,
                    responses::Responses::ErrorResponse(responses::MethodError {
                        type_: error_type.to_owned(),
                        description: None,
                    }),
                )]
            } else {
                match method.object {
                    MethodObjects::Core => match method.type_ {
                        MethodTypes::Echo => vec![(None, responses::Responses::EchoResponse(args))],
                        _ => vec![(
                            None,
                            responses::Responses::ErrorResponse(responses::MethodError {
                                type_: "unknownMethod".to_owned(),
                                description: Some(
                                    "The requested Core method is not supported".to_owned(),
                                ),
                            }),
                        )],
                    },
                    MethodObjects::Mailbox => match method.type_ {
                        MethodTypes::Get => vec![(None, mailbox::get(&data, &api, args).await?)],
                        MethodTypes::Changes => {
                            vec![(None, mailbox::changes(&data, &api, args).await?)]
                        }
                        MethodTypes::Query => vec![(None, mailbox::query(&data, &api, args).await?)],
                        MethodTypes::Set => vec![(None, mailbox::set(&data, &api, args).await?)],
                        MethodTypes::QueryChanges => {
                            vec![(None, query_changes::mailbox(&data, &api, args).await?)]
                        }
                        _ => vec![(
                            None,
                            responses::Responses::ErrorResponse(responses::MethodError {
                                type_: "unknownMethod".to_owned(),
                                description: Some(
                                    "The requested Mailbox method is not supported".to_owned(),
                                ),
                            }),
                        )],
                    },
                    MethodObjects::Email => match method.type_ {
                        MethodTypes::Get => vec![(None, email::get(&data, &api, args).await?)],
                        MethodTypes::Changes => {
                            vec![(None, email::changes(&data, &api, args).await?)]
                        }
                        MethodTypes::Query => vec![(None, email::query(&data, &api, args).await?)],
                        MethodTypes::Set => vec![(None, email::set(&data, &api, args).await?)],
                        MethodTypes::Copy => email::copy(&data, &api, args)
                            .await?
                            .into_iter()
                            .map(|(name, response)| (Some(name), response))
                            .collect(),
                        MethodTypes::Import => {
                            vec![(None, email::import(&data, &api, args).await?)]
                        }
                        MethodTypes::Parse => vec![(None, email::parse(&data, &api, args).await?)],
                        MethodTypes::QueryChanges => {
                            vec![(None, query_changes::email(&data, &api, args).await?)]
                        }
                        _ => vec![(
                            None,
                            responses::Responses::ErrorResponse(responses::MethodError {
                                type_: "unknownMethod".to_owned(),
                                description: Some(
                                    "The requested Email method is not supported".to_owned(),
                                ),
                            }),
                        )],
                    },
                    MethodObjects::Thread => match method.type_ {
                        MethodTypes::Get => vec![(None, thread::get(&data, &api, args).await?)],
                        MethodTypes::Changes => {
                            vec![(None, thread::changes(&data, &api, args).await?)]
                        }
                        _ => vec![(
                            None,
                            responses::Responses::ErrorResponse(responses::MethodError {
                                type_: "unknownMethod".to_owned(),
                                description: Some(
                                    "The requested Thread method is not supported".to_owned(),
                                ),
                            }),
                        )],
                    },
                    MethodObjects::SearchSnippet => match method.type_ {
                        MethodTypes::Get => {
                            vec![(None, search_snippet::get(&data, &api, args).await?)]
                        }
                        _ => vec![(
                            None,
                            responses::Responses::ErrorResponse(responses::MethodError {
                                type_: "unknownMethod".to_owned(),
                                description: Some(
                                    "The requested SearchSnippet method is not supported".to_owned(),
                                ),
                            }),
                        )],
                    },
                    MethodObjects::Identity => match method.type_ {
                        MethodTypes::Get => vec![(None, identity::get(&data, &api, args).await?)],
                        MethodTypes::Changes => {
                            vec![(None, changes::get(&data, &api, args, "identity").await?)]
                        }
                        MethodTypes::Set => vec![(None, identity::set(&data, &api, args).await?)],
                        _ => vec![(
                            None,
                            responses::Responses::ErrorResponse(responses::MethodError {
                                type_: "unknownMethod".to_owned(),
                                description: Some(
                                    "The requested Identity method is not supported".to_owned(),
                                ),
                            }),
                        )],
                    },
                    MethodObjects::VacationResponse => match method.type_ {
                        MethodTypes::Get => {
                            vec![(None, vacation_response::get(&data, &api, args).await?)]
                        }
                        MethodTypes::Set => {
                            vec![(None, vacation_response::set(&data, &api, args).await?)]
                        }
                        _ => vec![(
                            None,
                            responses::Responses::ErrorResponse(responses::MethodError {
                                type_: "unknownMethod".to_owned(),
                                description: Some(
                                    "The requested VacationResponse method is not supported"
                                        .to_owned(),
                                ),
                            }),
                        )],
                    },
                    MethodObjects::EmailSubmission => match method.type_ {
                        MethodTypes::Get => {
                            vec![(None, email_submission::get(&data, &api, args).await?)]
                        }
                        MethodTypes::Query => {
                            vec![(None, email_submission::query(&data, &api, args).await?)]
                        }
                        MethodTypes::Changes => {
                            vec![(
                                None,
                                changes::get(&data, &api, args, "email_submission").await?,
                            )]
                        }
                        MethodTypes::Set => {
                            vec![(None, email_submission::set(&data, &api, args).await?)]
                        }
                        MethodTypes::QueryChanges => {
                            vec![(
                                None,
                                query_changes::email_submission(&data, &api, args).await?,
                            )]
                        }
                        _ => vec![(
                            None,
                            responses::Responses::ErrorResponse(responses::MethodError {
                                type_: "unknownMethod".to_owned(),
                                description: Some(
                                    "The requested EmailSubmission method is not supported"
                                        .to_owned(),
                                ),
                            }),
                        )],
                    },
                    MethodObjects::Unknown => {
                        vec![(
                            None,
                            responses::Responses::ErrorResponse(responses::MethodError {
                                type_: "unknownMethod".to_owned(),
                                description: Some("The requested method is not supported".to_owned()),
                            }),
                        )]
                    }
                }
            };
        for (result_name, result) in results {
            let method_response: responses::MethodResponse = (
                result_name.unwrap_or_else(|| method_name.clone()),
                result,
                id.clone(),
            );
            if let responses::Responses::JsonResponse(value) = &method_response.1
                && let Some(created) = value.get("created").and_then(serde_json::Value::as_object)
            {
                for (creation_id, object) in created {
                    if let (Ok(creation_id), Some(id)) = (
                        Id::try_from(creation_id.clone()),
                        object.get("id").and_then(serde_json::Value::as_str),
                    ) && let Ok(id) = Id::try_from(id.to_owned())
                    {
                        created_ids.insert(creation_id, id);
                    }
                }
            }
            let is_error = matches!(&method_response.1, responses::Responses::ErrorResponse(_));
            if !is_error && let Ok(response_value) = serde_json::to_value(&method_response.1) {
                previous_responses.push((id.clone(), method_name.clone(), response_value));
            }
            if is_error {
                response
                    .method_responses
                    .push(("error".to_owned(), method_response.1, id.clone()));
            } else {
                response.method_responses.push(method_response);
            }
        }
    }
    if !created_ids.is_empty() {
        response.created_ids = Some(created_ids);
    }
    Response::from_json(&response)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread_get_response() -> (Id, String, serde_json::Value) {
        (
            Id("s0".to_owned()),
            "Thread/get".to_owned(),
            serde_json::json!({"list": [{"id": "t1", "emailIds": ["e1", "e2"]}]}),
        )
    }

    #[test]
    fn resolves_hash_prefixed_result_references() {
        let mut args = serde_json::json!({
            "accountId": "a",
            "#ids": {
                "resultOf": "q1",
                "name": "Email/query",
                "path": "/ids"
            }
        });
        let previous = vec![(
            Id("q1".to_owned()),
            "Email/query".to_owned(),
            serde_json::json!({"ids": ["email1", "email2"]}),
        )];
        normalize_reference_arguments(&mut args, &previous).unwrap();
        assert_eq!(args["ids"], serde_json::json!(["email1", "email2"]));
        assert!(args.get("#ids").is_none());
    }

    #[test]
    fn flattens_wildcard_paths_across_threads() {
        let mut args = serde_json::json!({
            "#ids": {
                "resultOf": "s0",
                "name": "Thread/get",
                "path": "/list/*/emailIds"
            }
        });
        let previous = vec![thread_get_response()];
        normalize_reference_arguments(&mut args, &previous).unwrap();
        assert_eq!(args["ids"], serde_json::json!(["e1", "e2"]));
    }

    #[test]
    fn rejects_unresolvable_result_references() {
        let mut args = serde_json::json!({
            "#ids": {
                "resultOf": "missing",
                "name": "Email/query",
                "path": "/ids"
            }
        });
        assert!(normalize_reference_arguments(&mut args, &[]).is_err());
    }

    #[test]
    fn rejects_references_to_a_different_method_name() {
        let mut args = serde_json::json!({
            "#ids": {
                "resultOf": "q1",
                "name": "Mailbox/query",
                "path": "/ids"
            }
        });
        let previous = vec![(
            Id("q1".to_owned()),
            "Email/query".to_owned(),
            serde_json::json!({"ids": ["email1"]}),
        )];
        assert!(normalize_reference_arguments(&mut args, &previous).is_err());
    }

    #[test]
    fn rejects_a_plain_argument_already_supplied() {
        let mut args = serde_json::json!({
            "ids": ["e1"],
            "#ids": {
                "resultOf": "s0",
                "name": "Thread/get",
                "path": "/list/*/emailIds"
            }
        });
        let previous = vec![thread_get_response()];
        assert!(normalize_reference_arguments(&mut args, &previous).is_err());
    }
}
