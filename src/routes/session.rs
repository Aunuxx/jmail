use worker::{Method, Request, Response};
use serde_json::{json, Map};
use crate::data::Data;
use crate::auth::api::API;

pub async fn handle(
    req: Request,
    data: Data
) -> worker::Result<Response> {
    if !matches!(req.method(), Method::Get | Method::Head) {
        return Response::error("JMAP session discovery requires GET or HEAD", 405);
    }
    let api = match API::try_new(&req) {
        Some(api) => api,
        None => return Response::error("API format invalid", 401),
    };
    let accounts = data.get_accounts(&api).await?;
    if accounts.is_empty() {
        return Response::error("Invalid API key", 401);
    }
    let primary =  match accounts.iter().find(|account|account.is_primary).cloned() {
        Some(account) => account,
        None => return Response::error("No Primary Account", 403),
    };

    let state = data.get_state(&api, "session").await?;
    let request_url = req.url()?.to_string();
    let origin = match request_url.find("://") {
        Some(scheme_end) => {
            let rest = &request_url[scheme_end + 3..];
            let scheme = &request_url[..scheme_end + 3];
            format!("{}{}", scheme, rest.split('/').next().unwrap_or(""))
        }
        None => request_url,
    };

    let mut account_map = Map::new();

    for account in accounts {
        account_map.insert(
            account.id,
            json!({
                "name": account.email,
                "isReadOnly": !account.can_write,
                "isPersonal": true,
                "accountCapabilities": {
                    "urn:ietf:params:jmap:mail": {
                        "maxMailboxesPerMailbox": null,
                        "maxMailboxDepth": null,
                        "maxSizeMailboxName": 255,
                        "maxSizeAttachmentsPerEmail": 50000000,
                        "emailQuerySortOptions": [
                            "receivedAt",
                            "size",
                            "from",
                            "to",
                            "subject",
                            "sentAt"
                        ],
                        "mayCreateTopLevelMailbox": account.can_write
                    }
                }
            }),
        );
    }
    let response =
        json!({
            "capabilities": {
                "urn:ietf:params:jmap:core": {
                    "maxSizeUpload": 50000000,
                    "maxConcurrentUpload": 4,
                    "maxSizeRequest": 10000000,
                    "maxConcurrentRequests": 4,
                    "maxCallsInRequest": 16,
                    "maxObjectsInGet": 500,
                    "maxObjectsInSet": 500,
                    "collationAlgorithms": []
                },
                "urn:ietf:params:jmap:mail": {}
            },
            "accounts": account_map,
            "primaryAccounts": {
                "urn:ietf:params:jmap:mail": primary.id
            },
            "username": primary.email,
            "apiUrl": format!("{origin}/api"),
            "downloadUrl": format!("{origin}/download/{{accountId}}/{{blobId}}/{{name}}?accept={{type}}"),
            "uploadUrl": format!("{origin}/upload/{{accountId}}/"),
            "eventSourceUrl": null,
            "state": state,
        });

    Response::from_json(&response)
}