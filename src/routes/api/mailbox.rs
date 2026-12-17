use crate::data::Data;
use crate::auth::api::API;
use crate::types::{requests, responses};
use responses::Responses;


pub async fn get(data: &Data, api: &API, args: serde_json::Value) -> Result<Responses, worker::Error> {
    let get_request: requests::GetRequest = serde_json::from_value(args)?;
    let (mailboxes, not_found) =
        data.get_mailboxes(&get_request.account_id, get_request.ids.as_deref()).await?;
    let state = data.get_state(api, "mailbox").await?;
    Ok(Responses::MailboxGetResponse(responses::GetResponse {
        account_id: get_request.account_id,
        state,
        list: mailboxes,
        not_found,
    }))
}