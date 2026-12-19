use crate::types::internal::{Id, State, deserialize_bool};
use crate::types::objects::{Email, Mailbox};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetResponse<T> {
    pub account_id: Id,
    pub state: State,
    pub list: Vec<T>,
    pub not_found: Vec<Id>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryResponse {
    pub account_id: Id,
    pub query_state: State,
    #[serde(deserialize_with = "deserialize_bool")]
    pub can_calculate_changes: bool,
    pub position: u32,
    pub ids: Vec<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MethodError {
    #[serde(rename = "type")]
    pub type_: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Responses {
    MailboxGetResponse(GetResponse<Mailbox>),
    EmailGetResponse(GetResponse<Email>),
    QueryResponse(QueryResponse),
    EchoResponse(serde_json::Value),
    ErrorResponse(MethodError),
    JsonResponse(serde_json::Value),
}

pub type MethodResponse = (String, Responses, Id);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub method_responses: Vec<MethodResponse>,
    // RFC 8620 §5.1: optional, and only returned when the request supplied
    // it.  Emitting `"createdIds": null` makes strict clients reject the
    // whole response.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_ids: Option<HashMap<Id, Id>>,
    pub session_state: State,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn method_error_serializes_type_field() {
        let error = Responses::ErrorResponse(MethodError {
            type_: "unknownMethod".to_owned(),
            description: Some("Not supported".to_owned()),
        });
        let value = serde_json::to_value(error).unwrap();
        assert_eq!(value["type"], "unknownMethod");
        assert_eq!(value["description"], "Not supported");
    }

    #[test]
    fn query_response_serializes_account_and_ids() {
        let response = QueryResponse {
            account_id: Id("a".to_owned()),
            query_state: State("1".to_owned()),
            can_calculate_changes: false,
            position: 0,
            ids: vec![Id("email1".to_owned())],
            total: Some(1),
            limit: Some(25),
        };
        let value = serde_json::to_value(response).unwrap();
        assert_eq!(value["accountId"], "a");
        assert_eq!(value["queryState"], "1");
        assert_eq!(value["ids"][0], "email1");
    }

    #[test]
    fn created_ids_is_omitted_when_the_request_did_not_supply_it() {
        let response = Response {
            method_responses: vec![],
            created_ids: None,
            session_state: State("1".to_owned()),
        };
        let value = serde_json::to_value(&response).unwrap();
        assert!(value.get("createdIds").is_none());

        let response = Response {
            created_ids: Some(HashMap::from([(
                Id("c1".to_owned()),
                Id("E1".to_owned()),
            )])),
            ..response
        };
        let value = serde_json::to_value(response).unwrap();
        assert_eq!(value["createdIds"]["c1"], "E1");
    }
}
