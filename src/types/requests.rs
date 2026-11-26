use std::collections::HashMap;
use std::fmt;
use std::fmt::Formatter;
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
}
impl TryFrom<&str> for MethodObjects {
    type Error = String;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "Mailbox" => Ok(MethodObjects::Mailbox),
            "Email" => Ok(MethodObjects::Email),
            _ => Err(format!("{} is not a valid method object", value)),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MethodTypes {
    Get,
    Query,
}

impl TryFrom<&str> for MethodTypes {
    type Error = String;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "get" => Ok(MethodTypes::Get),
            "query" => Ok(MethodTypes::Query),
            _ => Err(format!("{} is not a valid method type", value)),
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
    pub filter: FilterOpCo,
    pub sort: Option<Vec<Comparator>>,
    pub position: i32,
    pub anchor: Option<Id>,
    pub anchor_offset: Option<i32>,
    pub limit: u32,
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
    #[serde(deserialize_with = "deserialize_bool")]
    pub collapse_threads: bool,
}
