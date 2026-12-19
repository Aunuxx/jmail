use crate::types::internal::{Id, UTCDate};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The `header` filter condition: `[name]` matches any instance of the
/// header field; `[name, value]` additionally requires the field value to
/// contain the value (case-insensitive substring).
#[derive(Debug, Clone)]
pub struct HeaderFilter {
    pub name: String,
    pub value: Option<String>,
}

impl<'de> Deserialize<'de> for HeaderFilter {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let items = Vec::<String>::deserialize(deserializer)?;
        match items.as_slice() {
            [name] if !name.is_empty() => Ok(HeaderFilter {
                name: name.clone(),
                value: None,
            }),
            [name, value] if !name.is_empty() => Ok(HeaderFilter {
                name: name.clone(),
                value: Some(value.clone()),
            }),
            _ => {
                return Err(serde::de::Error::custom(
                    "header filter must be a [name] or [name, value] array",
                ))
            }
        }
    }
}

impl Serialize for HeaderFilter {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut seq = serializer.serialize_seq(Some(2))?;
        seq.serialize_element(&self.name)?;
        if let Some(value) = &self.value {
            seq.serialize_element(value)?;
        }
        seq.end()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(deny_unknown_fields)]
pub struct EmailFilterCondition {
    pub in_mailbox: Option<Id>,
    pub in_mailbox_other_than: Option<Vec<Id>>,
    pub before: Option<UTCDate>,
    pub after: Option<UTCDate>,
    pub min_size: Option<u32>,
    pub max_size: Option<u32>,
    pub all_in_thread_have_keyword: Option<String>,
    pub some_in_thread_have_keyword: Option<String>,
    pub none_in_thread_have_keyword: Option<String>,
    pub has_keyword: Option<String>,
    pub not_keyword: Option<String>,
    pub has_attachment: Option<bool>,
    pub text: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub cc: Option<String>,
    pub bcc: Option<String>,
    pub subject: Option<String>,
    pub body: Option<String>,
    pub header: Option<HeaderFilter>,
}