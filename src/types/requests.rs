use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use crate::types::internal::{Id, deserialize_bool};
use crate::types::filter_conditions::*;


#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub using: Vec<String>,
    pub method_calls: Vec<(Method, serde_json::Value, Id)>, // TODO
    pub created_ids: Option<HashMap<Id, Id>>,
}


pub type MethodCall = (
    Method,
    serde_json::Value,
    Id
);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum MethodObjects {
    Mailbox,
    Email,
    Core,
    Unknown,
}
impl TryFrom<&str> for MethodObjects {
    type Error = String;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "Mailbox" => Ok(MethodObjects::Mailbox),
            "Email" => Ok(MethodObjects::Email),
            "Core" => Ok(MethodObjects::Core),
            _ => Ok(MethodObjects::Unknown),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MethodTypes {
    Get,
    Query,
    Echo,
    Changes,
    Set,
    Copy,
    Import,
    Parse,
    Validate,
    Upload,
    Submission,
    Unknown,
}

impl TryFrom<&str> for MethodTypes {
    type Error = String;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "get" => Ok(MethodTypes::Get),
            "query" => Ok(MethodTypes::Query),
            "echo" => Ok(MethodTypes::Echo),
            "changes" => Ok(MethodTypes::Changes),
            "set" => Ok(MethodTypes::Set),
            "copy" => Ok(MethodTypes::Copy),
            "import" => Ok(MethodTypes::Import),
            "parse" => Ok(MethodTypes::Parse),
            "validate" => Ok(MethodTypes::Validate),
            "upload" => Ok(MethodTypes::Upload),
            "submission" => Ok(MethodTypes::Submission),
            _ => Ok(MethodTypes::Unknown),
        }
    }
}


#[derive(Debug, Clone, Serialize)]
pub struct Method {
    pub object: MethodObjects,
    pub type_: MethodTypes,
    pub str: String,
}


impl<'de> Deserialize<'de> for Method {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        let (object, type_) = s
            .split_once('/')
            .unwrap_or(("", ""));
        let object = MethodObjects::try_from(object).map_err(serde::de::Error::custom)?;
        let type_ = MethodTypes::try_from(type_).map_err(serde::de::Error::custom)?;
        Ok(Method {
            object,
            type_,
            str: s,
        })
    }
}

// GET
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetRequest {
    pub account_id: Id,
    pub ids: Option<Vec<Id>>,
    pub properties: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailGetRequest {
    #[serde(flatten)]
    pub get_request: GetRequest,
    // [ "id", "blobId", "threadId", "mailboxIds", "keywords", "size",
    //  "receivedAt", "messageId", "inReplyTo", "references", "sender", "from",
    //  "to", "cc", "bcc", "replyTo", "subject", "sentAt", "hasAttachment",
    //  "preview", "bodyValues", "textBody", "htmlBody", "attachments" ]
    pub body_properties: Option<Vec<String>>,
    // [ "partId", "blobId", "size", "name", "type", "charset",
    //            "disposition", "cid", "language", "location" ]
    pub fetch_text_body_values: Option<bool>, // false
    #[serde(rename = "fetchHTMLBodyValues")]
    pub fetch_html_body_values: Option<bool>, // false
    pub fetch_all_body_values: Option<bool>, // false
    pub max_body_value_bytes: Option<u32>, // 0

}


// QUERY
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryRequest {
    pub account_id: Id,
    #[serde(default)]
    pub filter: Option<FilterOpCo>,
    #[serde(default)]
    pub sort: Option<Vec<Comparator>>,
    #[serde(default)]
    pub position: i32,
    #[serde(default)]
    pub anchor: Option<Id>,
    #[serde(default)]
    pub anchor_offset: Option<i32>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    #[serde(deserialize_with = "deserialize_bool")]
    pub calculate_total: bool,
}


#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Operator {
    AND,
    OR,
    NOT
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FilterOpCo {
    FilterOperator(FilterOperator),
    EmailFilterCondition(EmailFilterCondition),
}


#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterOperator {
    pub operator: Operator,
    pub conditions: Vec<FilterOpCo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ComparatorProperty {
    ReceivedAt,
    Size,
    From,
    To,
    Subject,
    SentAt,
    HasKeyword,
    AllInThreadHaveKeyword,
    SomeInThreadHaveKeyword,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparator {
    pub property: ComparatorProperty,
    #[serde(deserialize_with = "deserialize_bool")]
    pub is_ascending: bool,
    pub collation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailQueryRequest {
    #[serde(flatten)]
    pub query_request: QueryRequest,
    #[serde(default)]
    #[serde(deserialize_with = "deserialize_bool")]
    pub collapse_threads: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserializes_core_and_mail_method_names() {
        let method: Method = serde_json::from_value(serde_json::json!("Core/echo")).unwrap();
        assert!(matches!(method.object, MethodObjects::Core));
        assert!(matches!(method.type_, MethodTypes::Echo));

        let mailbox: Method = serde_json::from_value(serde_json::json!("Mailbox/get")).unwrap();
        assert!(matches!(mailbox.object, MethodObjects::Mailbox));
        assert!(matches!(mailbox.type_, MethodTypes::Get));
    }

    #[test]
    fn unknown_methods_are_preserved_as_unknown() {
        let method: Method = serde_json::from_value(serde_json::json!("Future/change")).unwrap();
        assert!(matches!(method.object, MethodObjects::Unknown));
        assert!(matches!(method.type_, MethodTypes::Unknown));
        assert_eq!(method.str, "Future/change");
    }

    #[test]
    fn deserializes_get_request_with_optional_fields() {
        let request: GetRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "ids": ["mb1", "mb2"],
            "properties": ["id", "name"]
        })).unwrap();
        assert_eq!(request.account_id.as_str(), "a");
        assert_eq!(request.ids.unwrap().len(), 2);
    }

    #[test]
    fn deserializes_email_query_request() {
        let request: EmailQueryRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "filter": {"inMailbox": "mb1"},
            "position": 0,
            "limit": 25,
            "calculateTotal": true,
            "collapseThreads": false
        })).unwrap();
        assert_eq!(request.query_request.account_id.as_str(), "a");
        assert_eq!(request.query_request.limit, Some(25));
        assert!(request.query_request.calculate_total);
        assert!(!request.collapse_threads);
    }
}
