mod mailbox;
mod email;

use worker::{console_log, Method, Request, Response};
use crate::data::Data;
use crate::auth::api::API;
use crate::types::{requests, responses};
use crate::types::requests::{MethodObjects, MethodTypes};
use crate::types::internal::Id;

fn resolve_back_references(
    value: &mut serde_json::Value,
    previous: &[(Id, String, serde_json::Value)],
) {
    match value {
        serde_json::Value::Object(map) => {
            if map.contains_key("resultOf") && map.contains_key("name") && map.contains_key("path") {
                if let (Some(result_of), Some(path)) =
                    (map.get("resultOf").and_then(|v| v.as_str()),
                     map.get("path").and_then(|v| v.as_str()))
                {
                    let reference_name = map
                        .get("name")
                        .and_then(|name| name.as_str());
                    if let Some(reference_name) = reference_name
                        && let Ok(result_id) = Id::try_from(result_of.to_owned())
                    {
                        if let Some((_, _, response)) = previous
                            .iter()
                            .find(|(id, method_name, _)| *id == result_id && method_name == reference_name)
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

pub async fn handle(
    mut req: Request,
    data: Data
) -> worker::Result<Response> {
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
        })).map(|response| response.with_status(400));
    }
    let request_value: serde_json::Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(error) => return Response::from_json(&serde_json::json!({
            "type": "notJSON",
            "description": error.to_string()
        })).map(|response| response.with_status(400)),
    };
    let mut request: requests::Request = match serde_json::from_value(request_value) {
        Ok(request) => request,
        Err(error) => return Response::from_json(&serde_json::json!({
            "type": "notRequest",
            "description": error.to_string()
        })).map(|response| response.with_status(400)),
    };

    for capability in &request.using {
        if capability != "urn:ietf:params:jmap:core"
            && capability != "urn:ietf:params:jmap:mail"
        {
            let error = responses::MethodError {
                type_: "unknownCapability".to_owned(),
                description: Some(format!("Unknown capability: {capability}")),
            };
            return Response::from_json(&serde_json::json!({
                "type": error.type_,
                "description": error.description,
            })).map(|response| response.with_status(400));
        }
    }

    let method_calls = std::mem::take(&mut request.method_calls);
    if method_calls.len() > 16 {
        return Response::from_json(&serde_json::json!({
            "type": "requestTooLarge",
            "description": "A JMAP request may contain at most 16 method calls"
        })).map(|response| response.with_status(400));
    }

    let mut response = responses::Response {
        method_responses: Vec::with_capacity(method_calls.len()),
        created_ids: None,
        session_state: data.get_state(&api, "session").await?,
    };

    let mut previous_responses: Vec<(Id, String, serde_json::Value)> = Vec::new();
    for (method, mut args, id) in method_calls {
        resolve_back_references(&mut args, &previous_responses);
        let method_name = method.str.clone();
        console_log!("{:?}", method_name);
        let method_response: responses::MethodResponse = (
            method_name.clone(),
            match method.object {
                MethodObjects::Core => {
                    match method.type_ {
                        MethodTypes::Echo => responses::Responses::EchoResponse(args),
                        _ => responses::Responses::ErrorResponse(responses::MethodError {
                            type_: "unknownMethod".to_owned(),
                            description: Some("The requested Core method is not supported".to_owned()),
                        }),
                    }
                }
                MethodObjects::Mailbox => {
                    match method.type_ {
                        MethodTypes::Get => {mailbox::get(&data, &api, args).await?},
                        _ => responses::Responses::ErrorResponse(responses::MethodError {
                            type_: "unknownMethod".to_owned(),
                            description: Some("The requested Mailbox method is not supported".to_owned()),
                        }),
                    }
                }
                MethodObjects::Email => {
                    match method.type_ {
                        MethodTypes::Get => {email::get(&data, &api, args).await?},
                        MethodTypes::Query => {email::query(&data, &api, args).await?},
                        _ => responses::Responses::ErrorResponse(responses::MethodError {
                            type_: "unknownMethod".to_owned(),
                            description: Some("The requested Email method is not supported".to_owned()),
                        }),
                    }
                }
                MethodObjects::Unknown => responses::Responses::ErrorResponse(responses::MethodError {
                    type_: "unknownMethod".to_owned(),
                    description: Some("The requested method is not supported".to_owned()),
                }),
            },
            id.clone(),
        );
        if let Ok(response_value) = serde_json::to_value(&method_response.1) {
            previous_responses.push((id.clone(), method_name, response_value));
        }
        response.method_responses.push(method_response);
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

