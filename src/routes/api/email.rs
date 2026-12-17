use crate::data::Data;
use crate::auth::api::API;
use crate::types::{requests, responses};
use responses::Responses;

pub async fn get(data: &Data, api: &API, args: serde_json::Value) -> worker::Result<Responses, worker::Error> {
    let get_request: requests::EmailGetRequest = serde_json::from_value(args)?;
    let (emails, not_found) = data.get_emails(&get_request).await?;
    let state = data.get_state(api, "email").await?;
    Ok(Responses::EmailGetResponse(responses::GetResponse {
        account_id: get_request.get_request.account_id,
        state,
        list: emails,
        not_found,
    }))
}

pub async fn query(data: &Data, api: &API, args: serde_json::Value) -> Result<Responses, worker::Error> {
    let request: requests::EmailQueryRequest = serde_json::from_value(args)?;
    let ids = data.query_emails(&request).await?;
    let query_state = data.get_state(api, "email").await?;
    let position = request.query_request.position.max(0) as u32;
    let total = if request.query_request.calculate_total {
        Some(ids.len() as u32)
    } else {
        None
    };
    let limit = request.query_request.limit.map(|limit| limit.min(500));
    Ok(Responses::QueryResponse(responses::QueryResponse {
        account_id: request.query_request.account_id,
        query_state,
        can_calculate_changes: false,
        position,
        ids,
        total,
        limit,
    }))
}