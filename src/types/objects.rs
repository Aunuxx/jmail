use crate::types::internal::{Id, UTCDate, deserialize_bool};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub email: String,
    #[serde(deserialize_with = "deserialize_bool")]
    pub is_primary: bool,
    #[serde(deserialize_with = "deserialize_bool")]
    pub can_read: bool,
    #[serde(deserialize_with = "deserialize_bool")]
    pub can_write: bool,
    #[serde(deserialize_with = "deserialize_bool")]
    can_delete: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailboxRights {
    pub may_read_items: bool,
    pub may_add_items: bool,
    pub may_remove_items: bool,
    pub may_set_seen: bool,
    pub may_set_keywords: bool,
    pub may_create_child: bool,
    pub may_rename: bool,
    pub may_delete: bool,
    pub may_submit: bool,
}

impl From<u16> for MailboxRights {
    fn from(value: u16) -> Self {
        MailboxRights {
            may_read_items: (value & 0x01) != 0,
            may_add_items: (value & 0x02) != 0,
            may_remove_items: (value & 0x04) != 0,
            may_set_seen: (value & 0x08) != 0,
            may_set_keywords: (value & 0x10) != 0,
            may_create_child: (value & 0x20) != 0,
            may_rename: (value & 0x40) != 0,
            may_delete: (value & 0x80) != 0,
            may_submit: (value & 0x100) != 0,
        }
    }
}

impl From<MailboxRights> for u16 {
    fn from(m: MailboxRights) -> Self {
        let mut value: u16 = 0;
        value |= u16::from(m.may_read_items);
        value |= u16::from(m.may_add_items) << 1;
        value |= u16::from(m.may_remove_items) << 2;
        value |= u16::from(m.may_set_seen) << 3;
        value |= u16::from(m.may_set_keywords) << 4;
        value |= u16::from(m.may_create_child) << 5;
        value |= u16::from(m.may_rename) << 6;
        value |= u16::from(m.may_delete) << 7;
        value |= u16::from(m.may_submit) << 8;
        value
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mailbox {
    pub id: Id,
    pub name: String,
    pub parent_id: Option<Id>,
    #[serde(rename = "role")]
    pub roll: Option<String>,
    pub sort_order: u32,
    pub total_emails: u32,
    pub unread_emails: u32,
    pub total_threads: u32,
    pub unread_threads: u32,
    pub my_rights: MailboxRights,
    pub is_subscribed: bool,
}

impl From<D1Mailbox> for Mailbox {
    fn from(m: D1Mailbox) -> Self {
        Self {
            id: m.id,
            name: m.name,
            parent_id: m.parent_id,
            roll: m.roll,
            sort_order: m.sort_order,
            total_emails: m.total_emails,
            unread_emails: m.unread_emails,
            total_threads: m.total_threads,
            unread_threads: m.unread_threads,
            my_rights: MailboxRights::from(m.my_rights),
            is_subscribed: m.is_subscribed,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct D1Mailbox {
    pub id: Id,
    pub account_id: Id,
    pub name: String,
    pub parent_id: Option<Id>,
    pub roll: Option<String>,
    pub sort_order: u32,
    pub total_emails: u32,
    pub unread_emails: u32,
    pub total_threads: u32,
    pub unread_threads: u32,
    pub my_rights: u16,
    #[serde(deserialize_with = "deserialize_bool")]
    pub is_subscribed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailHeader {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailAddress {
    pub name: Option<String>,
    pub email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<HashMap<String, Option<String>>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailAddressGroup {
    pub name: Option<String>,
    pub addresses: Vec<EmailAddress>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    pub id: Id,
    pub name: String,
    pub email: String,
    pub reply_to: Option<Vec<EmailAddress>>,
    pub bcc: Option<Vec<EmailAddress>>,
    pub text_signature: String,
    pub html_signature: String,
    #[serde(deserialize_with = "deserialize_bool")]
    pub may_delete: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VacationResponse {
    pub id: Id,
    #[serde(deserialize_with = "deserialize_bool")]
    pub is_enabled: bool,
    pub from_date: Option<UTCDate>,
    pub to_date: Option<UTCDate>,
    pub subject: Option<String>,
    pub text_body: Option<String>,
    pub html_body: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailBodyPart {
    pub part_id: Option<String>,
    pub blob_id: Option<Id>,
    pub size: u32,
    pub headers: Vec<EmailHeader>,
    pub name: Option<String>,
    #[serde(rename = "type")]
    pub part_type: String,
    pub charset: Option<String>,
    pub disposition: Option<String>,
    pub cid: Option<String>,
    pub language: Option<Vec<String>>,
    pub location: Option<String>,
    pub sub_parts: Option<Vec<EmailBodyPart>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailBodyValue {
    pub value: String,
    pub is_encoding_problem: bool, // false
    pub is_truncated: bool,        // false, true if value has been truncated
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Email {
    // JMAP
    pub id: Id,
    pub blob_id: Id,
    pub thread_id: Id,
    pub mailbox_ids: HashMap<Id, bool>, // TODO: bool deserial issues?
    pub keywords: HashMap<String, bool>,
    pub size: u32,
    pub received_at: UTCDate,
    // MESSAGE
    pub message_id: Option<Vec<String>>,
    pub in_reply_to: Option<Vec<String>>,
    pub references: Option<Vec<String>>,
    pub sender: Option<Vec<EmailAddress>>,
    pub from: Option<Vec<EmailAddress>>,
    pub to: Option<Vec<EmailAddress>>,
    pub cc: Option<Vec<EmailAddress>>,
    pub bcc: Option<Vec<EmailAddress>>,
    pub reply_to: Option<Vec<EmailAddress>>,
    pub subject: Option<String>,
    pub sent_at: Option<UTCDate>,
    /// All header fields of the message, in message order, in raw form
    /// (RFC 8621 §4.1.3 "headers" property).
    pub headers: Vec<EmailHeader>,
    // STRUCTURE
    pub body_structure: EmailBodyPart,
    pub body_values: HashMap<String, EmailBodyValue>,
    pub text_body: Vec<EmailBodyPart>,
    pub html_body: Vec<EmailBodyPart>,
    pub attachments: Vec<EmailBodyPart>,
    #[serde(deserialize_with = "deserialize_bool")]
    pub has_attachment: bool,
    pub preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct D1Email {
    pub id: Id,
    pub blob_id: Id,
    pub thread_id: Id,
    pub mailbox_ids: String,
    pub keywords: String,
    pub size: u32,
    pub received_at: UTCDate,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub sender: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub cc: Option<String>,
    pub bcc: Option<String>,
    pub reply_to: Option<String>,
    pub subject: Option<String>,
    pub sent_at: Option<UTCDate>,
    pub headers: String,
    pub body_structure: String,
    pub body_values: String,
    pub text_body: String,
    pub html_body: String,
    pub attachments: String,
    #[serde(deserialize_with = "deserialize_bool")]
    pub has_attachment: bool,
    pub preview: Option<String>,
}

impl From<D1Email> for Email {
    fn from(email: D1Email) -> Self {
        let parse_map = |value: &str| -> HashMap<String, bool> {
            serde_json::from_str(value).unwrap_or_default()
        };
        let parse_id_map = |value: &str| -> HashMap<Id, bool> {
            serde_json::from_str::<HashMap<String, bool>>(value)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(id, value)| Id::try_from(id).ok().map(|id| (id, value)))
                .collect()
        };
        let parse_string_vec = |value: Option<String>| -> Option<Vec<String>> {
            value.and_then(|value| serde_json::from_str(&value).ok())
        };
        let parse_addresses = |value: Option<String>| -> Option<Vec<EmailAddress>> {
            value.and_then(|value| serde_json::from_str(&value).ok())
        };
        let parse_body_parts =
            |value: &str| -> Vec<EmailBodyPart> { serde_json::from_str(value).unwrap_or_default() };
        let body_values = serde_json::from_str(&email.body_values).unwrap_or_default();
        let headers = serde_json::from_str(&email.headers).unwrap_or_default();
        // bodyStructure holds the full EmailBodyPart JSON tree; rows written
        // before the headers/structure migration stored a bare part id, so
        // fall back to the legacy surrogate shape when parsing fails.
        let body_structure =
            serde_json::from_str::<EmailBodyPart>(&email.body_structure).unwrap_or_else(|_| {
                EmailBodyPart {
                    part_id: Some(email.body_structure.clone()),
                    blob_id: None,
                    size: email.size,
                    headers: Vec::new(),
                    name: None,
                    part_type: "application/octet-stream".to_owned(),
                    charset: None,
                    disposition: None,
                    cid: None,
                    language: None,
                    location: None,
                    sub_parts: None,
                }
            });

        Email {
            id: email.id,
            blob_id: email.blob_id,
            thread_id: email.thread_id,
            mailbox_ids: parse_id_map(&email.mailbox_ids),
            keywords: parse_map(&email.keywords),
            size: email.size,
            received_at: email.received_at,
            message_id: parse_string_vec(email.message_id),
            in_reply_to: parse_string_vec(email.in_reply_to),
            references: parse_string_vec(email.references),
            sender: parse_addresses(email.sender),
            from: parse_addresses(email.from),
            to: parse_addresses(email.to),
            cc: parse_addresses(email.cc),
            bcc: parse_addresses(email.bcc),
            reply_to: parse_addresses(email.reply_to),
            subject: email.subject,
            sent_at: email.sent_at,
            headers,
            body_structure,
            body_values,
            text_body: parse_body_parts(&email.text_body),
            html_body: parse_body_parts(&email.html_body),
            attachments: parse_body_parts(&email.attachments),
            has_attachment: email.has_attachment,
            preview: email.preview.unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mailbox_rights_round_trip_all_bits() {
        for value in 0_u16..=511 {
            let rights = MailboxRights::from(value);
            assert_eq!(u16::from(rights), value);
        }
    }

    #[test]
    fn d1_mailbox_converts_to_jmap_mailbox() {
        let row = D1Mailbox {
            id: Id("mb1".to_owned()),
            account_id: Id("a".to_owned()),
            name: "Inbox".to_owned(),
            parent_id: None,
            roll: None,
            sort_order: 1,
            total_emails: 2,
            unread_emails: 1,
            total_threads: 2,
            unread_threads: 1,
            my_rights: 511,
            is_subscribed: true,
        };
        let mailbox = Mailbox::from(row);
        assert_eq!(mailbox.id.as_str(), "mb1");
        assert_eq!(mailbox.total_emails, 2);
        assert!(mailbox.my_rights.may_submit);
    }

    #[test]
    fn d1_email_converts_json_fields() {
        let row = D1Email {
            id: Id("email1".to_owned()),
            blob_id: Id("blob1".to_owned()),
            thread_id: Id("thread1".to_owned()),
            mailbox_ids: r#"{"mb1":true}"#.to_owned(),
            keywords: r#"{"$seen":false}"#.to_owned(),
            size: 12,
            received_at: UTCDate("2026-01-01T00:00:00Z".to_owned()),
            message_id: Some(r#"["message@example.com"]"#.to_owned()),
            in_reply_to: None,
            references: None,
            sender: None,
            from: Some(r#"[{"name":"Sender","email":"sender@example.com"}]"#.to_owned()),
            to: None,
            cc: None,
            bcc: None,
            reply_to: None,
            subject: Some("Test".to_owned()),
            sent_at: None,
            headers: r#"[{"name":"From","value":"Sender <sender@example.com>"}]"#.to_owned(),
            body_structure: r#"{"partId":"part1","blobId":"blob1","size":12,"headers":[],"name":null,"type":"text/plain","charset":"utf-8","disposition":null,"cid":null,"language":null,"location":null,"subParts":null}"#
                .to_owned(),
            body_values: "{}".to_owned(),
            text_body: "[]".to_owned(),
            html_body: "[]".to_owned(),
            attachments: "[]".to_owned(),
            has_attachment: false,
            preview: Some("Preview".to_owned()),
        };
        let email = Email::from(row);
        assert_eq!(email.id.as_str(), "email1");
        assert_eq!(email.mailbox_ids.get(&Id("mb1".to_owned())), Some(&true));
        assert_eq!(email.subject.as_deref(), Some("Test"));
        assert_eq!(email.preview, "Preview");
        assert_eq!(email.from.as_ref().unwrap()[0].email, "sender@example.com");
        assert_eq!(email.headers[0].name, "From");
        assert_eq!(
            email.body_structure.part_id.as_deref(),
            Some("part1"),
            "bodyStructure should parse as the stored JSON tree"
        );
        assert_eq!(email.body_structure.part_type, "text/plain");
    }

    #[test]
    fn d1_email_falls_back_for_legacy_part_id_structure() {
        let row = D1Email {
            id: Id("email1".to_owned()),
            blob_id: Id("blob1".to_owned()),
            thread_id: Id("thread1".to_owned()),
            mailbox_ids: "{}".to_owned(),
            keywords: "{}".to_owned(),
            size: 12,
            received_at: UTCDate("2026-01-01T00:00:00Z".to_owned()),
            message_id: None,
            in_reply_to: None,
            references: None,
            sender: None,
            from: None,
            to: None,
            cc: None,
            bcc: None,
            reply_to: None,
            subject: None,
            sent_at: None,
            headers: "[]".to_owned(),
            body_structure: "part1".to_owned(),
            body_values: "{}".to_owned(),
            text_body: "[]".to_owned(),
            html_body: "[]".to_owned(),
            attachments: "[]".to_owned(),
            has_attachment: false,
            preview: None,
        };
        let email = Email::from(row);
        assert_eq!(email.body_structure.part_id.as_deref(), Some("part1"));
        assert!(email.headers.is_empty());
    }
}
