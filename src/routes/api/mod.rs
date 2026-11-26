mod mailbox;
mod email;

use worker::{console_log, Context, Env, Request, Response};
use crate::data::Data;
use crate::auth::api::API;
use crate::types::{internal, requests, responses};
use crate::types::requests::{MethodObjects, MethodTypes};

pub async fn handle(
    mut req: Request,
    data: Data
) -> worker::Result<Response> {
    let api = match API::try_new(&req) {
        Some(api) => api,
        None => return Response::error("API format invalid", 401),
    };
    let mut request: requests::Request = req.json().await?;
    let method_calls = std::mem::take(&mut request.method_calls);

    let mut response = responses::Response {
        method_responses: Vec::with_capacity(method_calls.len()),
        created_ids: None,
        session_state: data.get_state(&api, "session").await?,
    };

    for (method, args, id) in method_calls {
        console_log!("{:?}", method.str);
        let method_response: responses::MethodResponse = (
            method.str,
            match method.object {
                MethodObjects::Mailbox => {
                    match method.type_ {
                        MethodTypes::Get => {mailbox::get(&data, &api, args).await?},
                        _ => {return Response::error(format!("Type not found for Mailbox: {:?}", method.type_), 404);}
                    }
                }
                MethodObjects::Email => {
                    match method.type_ {
                        MethodTypes::Get => {email::get(&data, &api, args).await?},
                        MethodTypes::Query => {email::query(&data, &api, args).await?},
                        // _ => {return Response::error(format!("Type not found for Email: {:?}", method.type_), 404);}
                    }
                }
                // _ => {
                //     console_log!("{:?} not found", method.object);
                //     return Response::error("Method not found", 404); // TODO
                // }
            },
            id,
        );
        response.method_responses.push(method_response);
    }
    Response::from_json(&response)
}

