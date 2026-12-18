use crate::types::filter_conditions::*;
use crate::types::internal::{Id, deserialize_bool};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub using: Vec<String>,
    pub method_calls: Vec<MethodCall>,
    pub created_ids: Option<HashMap<Id, Id>>,
}

pub type MethodCall = (Method, serde_json::Value, Id);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum MethodObjects {
    Mailbox,
    Email,
    Thread,
    SearchSnippet,
    Identity,
    EmailSubmission,
    VacationResponse,
    Core,
    Unknown,
}
impl TryFrom<&str> for MethodObjects {
    type Error = String;
    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "Mailbox" => Ok(MethodObjects::Mailbox),
            "Email" => Ok(MethodObjects::Email),
            "Thread" => Ok(MethodObjects::Thread),
            "SearchSnippet" => Ok(MethodObjects::SearchSnippet),
            "Identity" => Ok(MethodObjects::Identity),
            "EmailSubmission" => Ok(MethodObjects::EmailSubmission),
            "VacationResponse" => Ok(MethodObjects::VacationResponse),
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
    QueryChanges,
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
            "queryChanges" => Ok(MethodTypes::QueryChanges),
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
        let (object, type_) = s.split_once('/').unwrap_or(("", ""));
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
    pub fetch_all_body_values: Option<bool>,  // false
    pub max_body_value_bytes: Option<u32>,    // 0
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

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum Operator {
    AND,
    OR,
    NOT,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FilterOpCo {
    FilterOperator(FilterOperator),
    EmailFilterCondition(EmailFilterCondition),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub struct FilterOperator {
    pub operator: Operator,
    pub conditions: Vec<FilterOpCo>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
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
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub struct Comparator {
    pub property: ComparatorProperty,
    #[serde(default = "default_ascending", deserialize_with = "deserialize_bool")]
    pub is_ascending: bool,
    pub collation: Option<String>,
    /// Required for hasKeyword / allInThreadHaveKeyword /
    /// someInThreadHaveKeyword sorts (RFC 8621 §4.4.2).
    #[serde(default)]
    pub keyword: Option<String>,
}

fn default_ascending() -> bool {
    true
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmailQueryValidationError {
    InvalidArguments,
    UnsupportedFilter,
    UnsupportedSort,
}

impl EmailQueryRequest {
    pub fn validate(&self) -> Result<(), EmailQueryValidationError> {
        if let Some(filter) = &self.query_request.filter {
            validate_email_filter(filter)?;
        }
        if let Some(sort) = &self.query_request.sort {
            for comparator in sort {
                if comparator.collation.is_some() {
                    return Err(EmailQueryValidationError::UnsupportedSort);
                }
                match comparator.property {
                    ComparatorProperty::ReceivedAt
                    | ComparatorProperty::Size
                    | ComparatorProperty::From
                    | ComparatorProperty::To
                    | ComparatorProperty::Subject
                    | ComparatorProperty::SentAt => {}
                    ComparatorProperty::HasKeyword
                    | ComparatorProperty::AllInThreadHaveKeyword
                    | ComparatorProperty::SomeInThreadHaveKeyword => {
                        if comparator
                            .keyword
                            .as_deref()
                            .is_none_or(|keyword| keyword.is_empty())
                        {
                            return Err(EmailQueryValidationError::InvalidArguments);
                        }
                    }
                    ComparatorProperty::Unknown => {
                        return Err(EmailQueryValidationError::UnsupportedSort);
                    }
                }
            }
        }
        Ok(())
    }
}

pub fn email_filter_has_unknown_property(value: &serde_json::Value) -> bool {
    const FILTER_PROPERTIES: &[&str] = &[
        "inMailbox",
        "inMailboxOtherThan",
        "before",
        "after",
        "minSize",
        "maxSize",
        "allInThreadHaveKeyword",
        "someInThreadHaveKeyword",
        "noneInThreadHaveKeyword",
        "hasKeyword",
        "notKeyword",
        "hasAttachment",
        "text",
        "from",
        "to",
        "cc",
        "bcc",
        "subject",
        "body",
        "header",
    ];

    fn has_unknown_property(filter: &serde_json::Value) -> bool {
        let Some(object) = filter.as_object() else {
            return false;
        };
        if object.contains_key("operator") {
            object
                .keys()
                .any(|key| !matches!(key.as_str(), "operator" | "conditions"))
                || object
                    .get("conditions")
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|conditions| conditions.iter().any(has_unknown_property))
        } else {
            object
                .keys()
                .any(|key| !FILTER_PROPERTIES.contains(&key.as_str()))
        }
    }

    value.get("filter").is_some_and(has_unknown_property)
}

pub fn email_query_has_unknown_argument(value: &serde_json::Value) -> bool {
    const QUERY_ARGUMENTS: &[&str] = &[
        "accountId",
        "filter",
        "sort",
        "position",
        "anchor",
        "anchorOffset",
        "limit",
        "calculateTotal",
        "collapseThreads",
    ];
    const COMPARATOR_ARGUMENTS: &[&str] = &["property", "isAscending", "collation", "keyword"];

    let Some(object) = value.as_object() else {
        return false;
    };
    object
        .keys()
        .any(|key| !QUERY_ARGUMENTS.contains(&key.as_str()))
        || object
            .get("sort")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|comparators| {
                comparators.iter().any(|comparator| {
                    comparator.as_object().is_some_and(|comparator| {
                        comparator
                            .keys()
                            .any(|key| !COMPARATOR_ARGUMENTS.contains(&key.as_str()))
                    })
                })
            })
}

pub fn validate_email_filter(filter: &FilterOpCo) -> Result<(), EmailQueryValidationError> {
    match filter {
        FilterOpCo::EmailFilterCondition(condition) => {
            if let Some(header) = &condition.header
                // Header field names are printable ASCII without colons
                // (RFC 8621 §4.1.3).
                && (header.name.is_empty()
                    || !header.name.chars().all(|c| c.is_ascii_graphic() && c != ':'))
            {
                return Err(EmailQueryValidationError::InvalidArguments);
            }
        }
        FilterOpCo::FilterOperator(operator) => {
            for condition in &operator.conditions {
                validate_email_filter(condition)?;
            }
        }
    }
    Ok(())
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
    fn parses_rfc8621_mail_method_names() {
        let method: Method =
            serde_json::from_value(serde_json::json!("Email/queryChanges")).unwrap();
        assert!(matches!(method.object, MethodObjects::Email));
        assert!(matches!(method.type_, MethodTypes::QueryChanges));

        let thread: Method = serde_json::from_value(serde_json::json!("Thread/get")).unwrap();
        assert!(matches!(thread.object, MethodObjects::Thread));

        let snippets: Method =
            serde_json::from_value(serde_json::json!("SearchSnippet/get")).unwrap();
        assert!(matches!(snippets.object, MethodObjects::SearchSnippet));
    }

    #[test]
    fn deserializes_get_request_with_optional_fields() {
        let request: GetRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "ids": ["mb1", "mb2"],
            "properties": ["id", "name"]
        }))
        .unwrap();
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
        }))
        .unwrap();
        assert_eq!(request.query_request.account_id.as_str(), "a");
        assert_eq!(request.query_request.limit, Some(25));
        assert!(request.query_request.calculate_total);
        assert!(!request.collapse_threads);
    }

    #[test]
    fn validates_email_query_filters_and_sorts() {
        let header_filter: EmailQueryRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "filter": {"header": ["x-test", "value"]}
        }))
        .unwrap();
        assert_eq!(header_filter.validate(), Ok(()));

        let header_name_only: EmailQueryRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "filter": {"header": ["x-test"]}
        }))
        .unwrap();
        assert_eq!(header_name_only.validate(), Ok(()));

        let bad_header_name: EmailQueryRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "filter": {"header": ["bad header"]}
        }))
        .unwrap();
        assert_eq!(
            bad_header_name.validate(),
            Err(EmailQueryValidationError::InvalidArguments)
        );

        let empty_or: EmailQueryRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "filter": {"operator": "OR", "conditions": []}
        }))
        .unwrap();
        assert_eq!(empty_or.validate(), Ok(()));

        let multiple_not: EmailQueryRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "filter": {
                "operator": "NOT",
                "conditions": [{"inMailbox": "mb1"}, {"inMailbox": "mb2"}]
            }
        }))
        .unwrap();
        assert_eq!(multiple_not.validate(), Ok(()));

        let string_sort: EmailQueryRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "sort": [{"property": "from"}, {"property": "subject"}, {"property": "to"}]
        }))
        .unwrap();
        assert_eq!(string_sort.validate(), Ok(()));
        assert!(string_sort.query_request.sort.clone().unwrap()[0].is_ascending);

        let keyword_sort: EmailQueryRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "sort": [
                {"property": "hasKeyword", "keyword": "$flagged"},
                {"property": "someInThreadHaveKeyword", "keyword": "$seen"}
            ]
        }))
        .unwrap();
        assert_eq!(keyword_sort.validate(), Ok(()));

        let keyword_sort_missing: EmailQueryRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "sort": [{"property": "hasKeyword"}]
        }))
        .unwrap();
        assert_eq!(
            keyword_sort_missing.validate(),
            Err(EmailQueryValidationError::InvalidArguments)
        );

        let unknown_sort: EmailQueryRequest = serde_json::from_value(serde_json::json!({
            "accountId": "a",
            "sort": [{"property": "priority"}]
        }))
        .unwrap();
        assert_eq!(
            unknown_sort.validate(),
            Err(EmailQueryValidationError::UnsupportedSort)
        );

        assert!(
            serde_json::from_value::<EmailQueryRequest>(serde_json::json!({
                "accountId": "a",
                "filter": {"unknownFilter": true}
            }))
            .is_err()
        );
    }
}
