use crate::auth::api::API;
use crate::data::Data;
use serde_json::{Map, json};
use worker::{Method, Request, Response};

pub async fn handle(req: Request, data: Data) -> worker::Result<Response> {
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
    let primary = match accounts.iter().find(|account| account.is_primary).cloned() {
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

    let supports_submission = data.supports_submission();
    let mut account_map = Map::new();
    for account in accounts {
        let mut account_capabilities = Map::new();
        account_capabilities.insert(
            "urn:ietf:params:jmap:mail".to_owned(),
            json!({
                "maxMailboxesPerEmail": null,
                "maxMailboxDepth": null,
                "maxSizeMailboxName": 255,
                "maxSizeAttachmentsPerEmail": 50000000,
                "emailQuerySortOptions": [
                    "receivedAt",
                    "size",
                    "sentAt",
                    "from",
                    "to",
                    "subject",
                    "hasKeyword",
                    "allInThreadHaveKeyword",
                    "someInThreadHaveKeyword"
                ],
                "mayCreateTopLevelMailbox": account.can_write
            }),
        );
        if supports_submission {
            account_capabilities.insert(
                "urn:ietf:params:jmap:submission".to_owned(),
                json!({"maxDelayedSend": 0, "submissionExtensions": {}}),
            );
        }
        account_capabilities.insert(
            "urn:ietf:params:jmap:vacationresponse".to_owned(),
            json!({}),
        );
        account_map.insert(
            account.id,
            json!({
                "name": account.email,
                "isReadOnly": !account.can_write,
                "isPersonal": true,
                "accountCapabilities": account_capabilities
            }),
        );
    }

    let mut capabilities = Map::new();
    capabilities.insert(
        "urn:ietf:params:jmap:core".to_owned(),
        json!({
            "maxSizeUpload": 50000000,
            "maxConcurrentUpload": 4,
            "maxSizeRequest": 10000000,
            "maxConcurrentRequests": 4,
            "maxCallsInRequest": 16,
            "maxObjectsInGet": 500,
            "maxObjectsInSet": 500,
            "collationAlgorithms": []
        }),
    );
    capabilities.insert("urn:ietf:params:jmap:mail".to_owned(), json!({}));
    capabilities.insert(
        "urn:ietf:params:jmap:vacationresponse".to_owned(),
        json!({}),
    );
    let mut primary_accounts = Map::new();
    primary_accounts.insert("urn:ietf:params:jmap:mail".to_owned(), json!(primary.id));
    primary_accounts.insert(
        "urn:ietf:params:jmap:vacationresponse".to_owned(),
        json!(primary.id),
    );
    if supports_submission {
        capabilities.insert("urn:ietf:params:jmap:submission".to_owned(), json!({}));
        primary_accounts.insert(
            "urn:ietf:params:jmap:submission".to_owned(),
            json!(primary.id),
        );
    }
    let response = json!({
        "capabilities": capabilities,
        "accounts": account_map,
        "primaryAccounts": primary_accounts,
        "username": primary.email,
        "apiUrl": format!("{origin}/api"),
        "downloadUrl": format!("{origin}/download/{{accountId}}/{{blobId}}/{{name}}?accept={{type}}"),
        "uploadUrl": format!("{origin}/upload/{{accountId}}/"),
        "eventSourceUrl": format!(
            "{origin}/eventsource/?types={{types}}&closeafter={{closeafter}}&ping={{ping}}"
        ),
        "state": state,
    });

    Response::from_json(&response)
}
