mod changes;
mod email;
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

fn resolve_back_references(
    value: &mut serde_json::Value,
    previous: &[(Id, String, serde_json::Value)],
) {
    match value {
        serde_json::Value::Object(map) => {
            if map.contains_key("resultOf") && map.contains_key("name") && map.contains_key("path")
            {
                if let (Some(result_of), Some(path)) = (
                    map.get("resultOf").and_then(|v| v.as_str()),
                    map.get("path").and_then(|v| v.as_str()),
                ) {
                    let reference_name = map.get("name").and_then(|name| name.as_str());
                    if let Some(reference_name) = reference_name
                        && let Ok(result_id) = Id::try_from(result_of.to_owned())
                    {
                        if let Some((_, _, response)) =
                            previous.iter().find(|(id, method_name, _)| {
                                *id == result_id && method_name == reference_name
                            })
                        {
                            if let Some(resolved) = response.pointer(path) {
                                *value = resolved.clone();
                                return;
                            }
                        }
                    }
                }
            }
            for nested in map.values_mut() {
                resolve_back_references(nested, previous);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                resolve_back_references(item, previous);
            }
        }
        _ => {}
    }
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
        resolve_back_references(&mut args, &previous_responses);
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

    #[test]
    fn resolves_result_back_references() {
        let mut args = serde_json::json!({
            "ids": {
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
        resolve_back_references(&mut args, &previous);
        assert_eq!(args["ids"], serde_json::json!(["email1", "email2"]));
    }

    #[test]
    fn leaves_unknown_back_references_unresolved() {
        let mut args = serde_json::json!({
            "ids": {
                "resultOf": "missing",
                "name": "Email/query",
                "path": "/ids"
            }
        });
        resolve_back_references(&mut args, &[]);
        assert_eq!(args["ids"]["resultOf"], "missing");
    }

    #[test]
    fn does_not_resolve_reference_for_different_method_name() {
        let mut args = serde_json::json!({
            "ids": {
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
        resolve_back_references(&mut args, &previous);
        assert_eq!(args["ids"]["name"], "Mailbox/query");
    }
}
