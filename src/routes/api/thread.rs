use crate::auth::api::API;
use crate::data::Data;
use crate::types::responses::Responses;

pub async fn get(data: &Data, api: &API, args: serde_json::Value) -> worker::Result<Responses> {
    let account_id: crate::types::internal::Id = serde_json::from_value(args["accountId"].clone())?;
    let ids = args["ids"]
        .as_array()
        .map(|ids| {
            ids.iter()
                .cloned()
                .map(serde_json::from_value)
                .collect::<Result<Vec<crate::types::internal::Id>, _>>()
        })
        .transpose()?;
    let (threads, not_found) = data.get_threads(&account_id, ids.as_deref()).await?;
    let state = data.get_state(api, "thread").await?;
    let list: Vec<_> = threads
        .into_iter()
        .map(|(id, email_ids)| serde_json::json!({"id": id, "emailIds": email_ids}))
        .collect();
    Ok(Responses::JsonResponse(serde_json::json!({
        "accountId": account_id,
        "state": state,
        "list": list,
        "notFound": not_found
    })))
}

pub async fn changes(data: &Data, api: &API, args: serde_json::Value) -> worker::Result<Responses> {
    super::changes::get(data, api, args, "thread").await
}
