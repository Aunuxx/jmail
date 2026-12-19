use crate::auth::api::API;
use crate::types::requests::FilterOpCo;
use crate::types::{internal, objects, requests};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use worker::*;

#[derive(Debug, Deserialize)]
struct ThreadEmailRow {
    thread_id: String,
    email_id: Id,
}

/// The slice of an account row needed to accept inbound mail: which account it
/// is, the API hash its state counters are keyed by, and the address itself.
#[derive(Debug, Deserialize)]
pub struct AccountKey {
    pub id: String,
    pub hash: String,
    pub email: String,
}

#[derive(Debug, Deserialize)]
pub struct EmailQueryRow {
    pub id: Id,
    pub thread_id: Id,
}

/// A Mailbox id returned by a roll-scoped lookup.
#[derive(Deserialize)]
struct MailboxIdRow {
    id: String,
}

/// An Email affected by removal from a Mailbox (Mailbox/set
/// onDestroyRemoveEmails).
#[derive(Debug, Clone)]
pub struct RemovedEmail {
    pub id: Id,
    pub thread_id: Id,
    /// True when the Email was in no other Mailbox and was destroyed.
    pub destroyed: bool,
}

#[derive(Debug, Deserialize)]
struct D1IdentityRow {
    id: Id,
    name: String,
    email: String,
    reply_to: Option<String>,
    bcc: Option<String>,
    text_signature: String,
    html_signature: String,
    #[serde(deserialize_with = "internal::deserialize_bool")]
    may_delete: bool,
}

#[derive(Debug, Deserialize)]
struct D1IdentityDelete {
    #[serde(deserialize_with = "internal::deserialize_bool")]
    may_delete: bool,
}

#[derive(Debug, Deserialize)]
struct D1VacationResponse {
    #[serde(deserialize_with = "internal::deserialize_bool")]
    is_enabled: bool,
    from_date: Option<internal::UTCDate>,
    to_date: Option<internal::UTCDate>,
    subject: Option<String>,
    text_body: Option<String>,
    html_body: Option<String>,
}

#[derive(Debug, Deserialize)]
struct D1StateRow {
    session: u64,
    mailbox: u64,
    email: u64,
    thread: u64,
    identity: u64,
    email_submission: u64,
    vacation_response: u64,
}

#[derive(Debug, Deserialize)]
pub struct ChangeRow {
    pub state: u64,
    pub object_id: Id,
    pub change_type: String,
    pub updated_properties: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionRow {
    pub id: Id,
    pub identity_id: Id,
    pub email_id: Id,
    pub thread_id: Id,
    pub envelope: Option<String>,
    pub send_at: String,
    pub undo_status: String,
    pub delivery_status: Option<String>,
    pub dsn_blob_ids: String,
    pub mdn_blob_ids: String,
}

impl SubmissionRow {
    pub fn into_value(self) -> Result<Value> {
        let mut value =
            serde_json::to_value(self).map_err(|error| Error::RustError(error.to_string()))?;
        let object = value
            .as_object_mut()
            .ok_or_else(|| Error::RustError("Invalid submission data".to_owned()))?;
        for field in ["dsnBlobIds", "mdnBlobIds"] {
            let raw = object
                .get(field)
                .and_then(Value::as_str)
                .ok_or_else(|| Error::RustError("Invalid blob ID list".to_owned()))?;
            let parsed = serde_json::from_str(raw)
                .map_err(|error: serde_json::Error| Error::RustError(error.to_string()))?;
            object.insert(field.to_owned(), parsed);
        }
        for field in ["envelope", "deliveryStatus"] {
            if let Some(Value::String(raw)) = object.get(field) {
                let parsed = serde_json::from_str(raw)
                    .map_err(|error: serde_json::Error| Error::RustError(error.to_string()))?;
                object.insert(field.to_owned(), parsed);
            }
        }
        Ok(value)
    }
}
use hex;
use internal::Id;
use worker::wasm_bindgen::JsValue;

fn state_column(state_type: &str) -> Option<&'static str> {
    match state_type {
        "session" => Some("session"),
        "mailbox" => Some("mailbox"),
        "email" => Some("email"),
        "thread" => Some("thread"),
        "identity" => Some("identity"),
        "email_submission" => Some("email_submission"),
        "vacation_response" => Some("vacation_response"),
        _ => None,
    }
}

fn optional_text(value: Option<String>) -> JsValue {
    value.map_or(JsValue::NULL, JsValue::from)
}

fn email_keyword_clause(column: &str, keyword: &str, bindings: &mut Vec<JsValue>) -> String {
    bindings.push(JsValue::from(keyword.to_owned()));
    format!(
        "EXISTS (SELECT 1 FROM json_each(\
            CASE WHEN json_valid(COALESCE({column}, '{{}}')) \
            THEN COALESCE({column}, '{{}}') ELSE '{{}}' END\
        ) AS query_keyword WHERE query_keyword.key = ? AND query_keyword.value = 1)"
    )
}

fn text_match_clause(columns: &[&str], value: &str, bindings: &mut Vec<JsValue>) -> String {
    let matches = columns
        .iter()
        .map(|column| {
            bindings.push(JsValue::from(value.to_owned()));
            format!("instr(lower(COALESCE({column}, '')), lower(?)) > 0")
        })
        .collect::<Vec<_>>();
    format!("({})", matches.join(" OR "))
}

fn json_text_match_clause(
    column: &str,
    value: &str,
    body_value_only: bool,
    bindings: &mut Vec<JsValue>,
) -> String {
    bindings.push(JsValue::from(value.to_owned()));
    let value_filter = if body_value_only {
        " AND query_text.key = 'value'"
    } else {
        ""
    };
    format!(
        "EXISTS (SELECT 1 FROM json_tree(\
            CASE WHEN json_valid(COALESCE({column}, '{{}}')) \
            THEN COALESCE({column}, '{{}}') ELSE '{{}}' END\
        ) AS query_text WHERE query_text.type = 'text'{value_filter} \
        AND instr(lower(query_text.value), lower(?)) > 0)"
    )
}

fn email_text_match_clause(value: &str, bindings: &mut Vec<JsValue>) -> String {
    let clauses = [
        json_text_match_clause("emails.sender", value, false, bindings),
        json_text_match_clause("emails.\"from\"", value, false, bindings),
        json_text_match_clause("emails.\"to\"", value, false, bindings),
        json_text_match_clause("emails.cc", value, false, bindings),
        json_text_match_clause("emails.bcc", value, false, bindings),
        text_match_clause(&["emails.subject", "emails.preview"], value, bindings),
        json_text_match_clause("emails.bodyValues", value, true, bindings),
    ];
    format!("({})", clauses.join(" OR "))
}

fn thread_keyword_clause(
    account_id: &Id,
    keyword: &str,
    mode: requests::Operator,
    bindings: &mut Vec<JsValue>,
) -> String {
    let mut mailbox_scope = || {
        bindings.push(JsValue::from(account_id.0.clone()));
        "EXISTS (SELECT 1 FROM email_mailbox thread_em \
         JOIN mailboxes thread_mb ON thread_mb.id = thread_em.mailbox_id \
         WHERE thread_em.email_id = related.id AND thread_mb.accountId = ?)"
    };
    let mailbox_scope = mailbox_scope();
    let keyword_clause = email_keyword_clause("related.keywords", keyword, bindings);
    match mode {
        requests::Operator::AND => format!(
            "NOT EXISTS (SELECT 1 FROM emails related WHERE related.threadId = emails.threadId \
             AND {mailbox_scope} AND NOT ({keyword_clause}))"
        ),
        requests::Operator::OR => format!(
            "EXISTS (SELECT 1 FROM emails related WHERE related.threadId = emails.threadId \
             AND {mailbox_scope} AND {keyword_clause})"
        ),
        requests::Operator::NOT => format!(
            "NOT EXISTS (SELECT 1 FROM emails related WHERE related.threadId = emails.threadId \
             AND {mailbox_scope} AND {keyword_clause})"
        ),
    }
}

/// Sort key for from/to: the first EmailAddress's name, else its email,
/// else the empty string (RFC 8621 §4.4.2).
fn first_address_sort_clause(column: &str) -> String {
    let guarded = format!(
        "CASE WHEN json_valid(COALESCE({column}, '[]')) THEN COALESCE({column}, '[]') \
         ELSE '[]' END"
    );
    format!(
        "lower(COALESCE(NULLIF(json_extract({guarded}, '$[0].name'), ''), \
         json_extract({guarded}, '$[0].email'), ''))"
    )
}

/// Sort key for hasKeyword / allInThreadHaveKeyword /
/// someInThreadHaveKeyword: 1 when the condition holds, else 0.
fn keyword_sort_clause(
    property: requests::ComparatorProperty,
    keyword: &str,
    account_id: &Id,
    bindings: &mut Vec<JsValue>,
) -> String {
    match property {
        requests::ComparatorProperty::HasKeyword => {
            let keyword_clause = email_keyword_clause("emails.keywords", keyword, bindings);
            format!("CASE WHEN {keyword_clause} THEN 1 ELSE 0 END")
        }
        requests::ComparatorProperty::SomeInThreadHaveKeyword => {
            bindings.push(JsValue::from(account_id.0.clone()));
            let scope = "EXISTS (SELECT 1 FROM email_mailbox sort_em \
                 JOIN mailboxes sort_mb ON sort_mb.id = sort_em.mailbox_id \
                 WHERE sort_em.email_id = related.id AND sort_mb.accountId = ?)";
            let keyword_clause = email_keyword_clause("related.keywords", keyword, bindings);
            format!(
                "CASE WHEN EXISTS (SELECT 1 FROM emails related \
                 WHERE related.threadId = emails.threadId AND {scope} AND {keyword_clause}) \
                 THEN 1 ELSE 0 END"
            )
        }
        requests::ComparatorProperty::AllInThreadHaveKeyword => {
            bindings.push(JsValue::from(account_id.0.clone()));
            let scope = "EXISTS (SELECT 1 FROM email_mailbox sort_em \
                 JOIN mailboxes sort_mb ON sort_mb.id = sort_em.mailbox_id \
                 WHERE sort_em.email_id = related.id AND sort_mb.accountId = ?)";
            let keyword_clause = email_keyword_clause("related.keywords", keyword, bindings);
            format!(
                "CASE WHEN NOT EXISTS (SELECT 1 FROM emails related \
                 WHERE related.threadId = emails.threadId AND {scope} AND NOT ({keyword_clause})) \
                 THEN 1 ELSE 0 END"
            )
        }
        _ => "0".to_owned(),
    }
}

/// Recursive CTE computing the RFC 5256 §2.1 "base subject" (leading thread
/// prefixes stripped repeatedly) for every email, plus a view selecting the
/// fully-stripped terminal row per email.
const BASE_SUBJECT_CTE: &str = "WITH RECURSIVE base_subjects(email_id, subject_key) AS ( \
     SELECT id, lower(COALESCE(subject, '')) FROM emails \
     UNION ALL \
     SELECT email_id, \
         CASE \
             WHEN subject_key LIKE 're:%' THEN substr(subject_key, 4) \
             WHEN subject_key LIKE 'fwd:%' THEN substr(subject_key, 5) \
             WHEN subject_key LIKE 'fw:%' THEN substr(subject_key, 4) \
             WHEN subject_key LIKE 'aw:%' THEN substr(subject_key, 4) \
             WHEN subject_key LIKE 'vs:%' THEN substr(subject_key, 4) \
             ELSE subject_key \
         END \
     FROM base_subjects \
     WHERE subject_key LIKE 're:%' OR subject_key LIKE 'fwd:%' \
        OR subject_key LIKE 'fw:%' OR subject_key LIKE 'aw:%' \
        OR subject_key LIKE 'vs:%' \
 ), base_subject_final AS ( \
     SELECT email_id, subject_key FROM base_subjects \
     WHERE subject_key NOT LIKE 're:%' AND subject_key NOT LIKE 'fwd:%' \
       AND subject_key NOT LIKE 'fw:%' AND subject_key NOT LIKE 'aw:%' \
       AND subject_key NOT LIKE 'vs:%' \
 )";

fn email_filter_clause(
    filter: &FilterOpCo,
    account_id: &Id,
    bindings: &mut Vec<JsValue>,
) -> String {
    match filter {
        FilterOpCo::EmailFilterCondition(condition) => {
            let mut clauses = Vec::new();
            if let Some(mailbox_id) = &condition.in_mailbox {
                bindings.push(JsValue::from(account_id.0.clone()));
                bindings.push(JsValue::from(mailbox_id.0.clone()));
                clauses.push(
                    "EXISTS (SELECT 1 FROM email_mailbox filter_em \
                     JOIN mailboxes filter_mb ON filter_mb.id = filter_em.mailbox_id \
                     WHERE filter_em.email_id = emails.id AND filter_mb.accountId = ? \
                     AND filter_em.mailbox_id = ?)"
                        .to_owned(),
                );
            }
            if let Some(mailbox_ids) = &condition.in_mailbox_other_than
                && !mailbox_ids.is_empty()
            {
                bindings.push(JsValue::from(account_id.0.clone()));
                let placeholders = std::iter::repeat_n("?", mailbox_ids.len())
                    .collect::<Vec<_>>()
                    .join(", ");
                clauses.push(format!(
                    "NOT EXISTS (SELECT 1 FROM email_mailbox filter_em \
                     JOIN mailboxes filter_mb ON filter_mb.id = filter_em.mailbox_id \
                     WHERE filter_em.email_id = emails.id AND filter_mb.accountId = ? \
                     AND filter_em.mailbox_id IN ({placeholders}))"
                ));
                bindings.extend(
                    mailbox_ids
                        .iter()
                        .map(|mailbox_id| JsValue::from(mailbox_id.0.clone())),
                );
            }
            if let Some(before) = &condition.before {
                clauses.push("julianday(emails.receivedAt) < julianday(?)".to_owned());
                bindings.push(JsValue::from(before.0.clone()));
            }
            if let Some(after) = &condition.after {
                clauses.push("julianday(emails.receivedAt) >= julianday(?)".to_owned());
                bindings.push(JsValue::from(after.0.clone()));
            }
            if let Some(min_size) = condition.min_size {
                clauses.push("emails.size >= ?".to_owned());
                bindings.push(JsValue::from(min_size));
            }
            if let Some(max_size) = condition.max_size {
                clauses.push("emails.size < ?".to_owned());
                bindings.push(JsValue::from(max_size));
            }
            if let Some(keyword) = &condition.has_keyword {
                clauses.push(email_keyword_clause("emails.keywords", keyword, bindings));
            }
            if let Some(keyword) = &condition.not_keyword {
                clauses.push(format!(
                    "NOT ({})",
                    email_keyword_clause("emails.keywords", keyword, bindings)
                ));
            }
            for (field, column) in [
                (
                    &condition.all_in_thread_have_keyword,
                    requests::Operator::AND,
                ),
                (
                    &condition.some_in_thread_have_keyword,
                    requests::Operator::OR,
                ),
                (
                    &condition.none_in_thread_have_keyword,
                    requests::Operator::NOT,
                ),
            ] {
                if let Some(keyword) = field {
                    clauses.push(thread_keyword_clause(account_id, keyword, column, bindings));
                }
            }
            if condition.has_attachment.is_some() {
                clauses.push("emails.hasAttachment = ?".to_owned());
                bindings.push(JsValue::from(condition.has_attachment.unwrap_or_default()));
            }
            if let Some(value) = &condition.text {
                clauses.push(email_text_match_clause(value, bindings));
            }
            for (value, column) in [
                (&condition.from, "emails.\"from\""),
                (&condition.to, "emails.\"to\""),
                (&condition.cc, "emails.cc"),
                (&condition.bcc, "emails.bcc"),
            ] {
                if let Some(value) = value {
                    clauses.push(json_text_match_clause(column, value, false, bindings));
                }
            }
            if let Some(subject) = &condition.subject {
                clauses.push(text_match_clause(&["emails.subject"], subject, bindings));
            }
            if let Some(body) = &condition.body {
                clauses.push(json_text_match_clause(
                    "emails.bodyValues",
                    body,
                    true,
                    bindings,
                ));
            }
            if let Some(header) = &condition.header {
                // Any header field with this name (case-insensitive); when a
                // value is given, the field value must contain it.
                bindings.push(JsValue::from(header.name.clone()));
                let mut clause = format!(
                    "EXISTS (SELECT 1 FROM json_each(\
                     CASE WHEN json_valid(COALESCE(emails.headers, '[]')) \
                     THEN COALESCE(emails.headers, '[]') ELSE '[]' END\
                     ) AS filter_header WHERE lower(json_extract(filter_header.value, \
                     '$.name')) = lower(?)"
                );
                if let Some(value) = &header.value {
                    clause.push_str(
                        " AND instr(lower(json_extract(filter_header.value, '$.value')), \
                         lower(?)) > 0",
                    );
                    bindings.push(JsValue::from(value.clone()));
                }
                clause.push(')');
                clauses.push(clause);
            }
            if clauses.is_empty() {
                "1".to_owned()
            } else {
                format!("({})", clauses.join(" AND "))
            }
        }
        FilterOpCo::FilterOperator(operator) => {
            let clauses = operator
                .conditions
                .iter()
                .map(|condition| email_filter_clause(condition, account_id, bindings))
                .collect::<Vec<_>>();
            match operator.operator {
                requests::Operator::AND if clauses.is_empty() => "1".to_owned(),
                requests::Operator::AND => format!("({})", clauses.join(" AND ")),
                requests::Operator::OR if clauses.is_empty() => "0".to_owned(),
                requests::Operator::OR => format!("({})", clauses.join(" OR ")),
                requests::Operator::NOT if clauses.is_empty() => "1".to_owned(),
                requests::Operator::NOT => {
                    format!("NOT ({})", clauses.join(" OR "))
                }
            }
        }
    }
}

pub struct D1Store {
    db: D1Database,
}

// TODO: ADD PERMISSIONS

impl D1Store {
    pub fn new(db: D1Database) -> D1Store {
        Self { db }
    }

    pub async fn new_id(&self, prefix: &str) -> Result<Id> {
        let row = self
            .db
            .prepare("INSERT INTO jmap_id_sequence DEFAULT VALUES RETURNING id")
            .first::<u64>(Some("id"))
            .await?
            .ok_or_else(|| Error::RustError("ID sequence did not return an ID".to_owned()))?;
        Id::try_from(format!("{prefix}{row}")).map_err(|error| Error::RustError(error.to_owned()))
    }

    pub async fn get_email_submissions(
        &self,
        account_id: &Id,
        ids: Option<&[Id]>,
    ) -> Result<(Vec<Value>, Vec<Id>)> {
        // Aliases match SubmissionRow's camelCase field names: the same type is
        // deserialized from these rows and serialized into JMAP responses.
        let mut sql = String::from(
            "SELECT s.id, s.identityId, s.emailId, s.threadId, s.envelope, s.sendAt,
                    s.undoStatus, s.deliveryStatus, s.dsnBlobIds, s.mdnBlobIds
             FROM email_submissions s
             WHERE s.accountId = ?1",
        );
        let mut bindings = vec![JsValue::from(account_id.0.clone())];
        if let Some(ids) = ids {
            if ids.is_empty() {
                return Ok((vec![], vec![]));
            }
            let placeholders = ids
                .iter()
                .enumerate()
                .map(|(index, _)| format!("?{}", index + 2))
                .collect::<Vec<_>>()
                .join(", ");
            sql.push_str(&format!(" AND s.id IN ({placeholders})"));
            bindings.extend(ids.iter().map(|id| JsValue::from(id.0.clone())));
        }
        sql.push_str(" ORDER BY s.sendAt DESC, s.id");
        let rows = self
            .db
            .prepare(&sql)
            .bind(&bindings)?
            .all()
            .await?
            .results::<SubmissionRow>()?;
        let found = rows
            .iter()
            .map(|row| row.id.clone())
            .collect::<std::collections::HashSet<_>>();
        let not_found = ids
            .unwrap_or_default()
            .iter()
            .filter(|id| !found.contains(*id))
            .cloned()
            .collect();
        let values = rows
            .into_iter()
            .map(SubmissionRow::into_value)
            .collect::<Result<Vec<_>>>()?;
        Ok((values, not_found))
    }

    pub async fn save_email_submission(
        &self,
        account_id: &Id,
        submission: &SubmissionRow,
    ) -> Result<()> {
        self.db
            .prepare(
                "INSERT INTO email_submissions
                    (id, accountId, identityId, emailId, threadId, envelope, sendAt,
                     undoStatus, deliveryStatus, dsnBlobIds, mdnBlobIds)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )
            .bind(&[
                JsValue::from(submission.id.0.clone()),
                JsValue::from(account_id.0.clone()),
                JsValue::from(submission.identity_id.0.clone()),
                JsValue::from(submission.email_id.0.clone()),
                JsValue::from(submission.thread_id.0.clone()),
                optional_text(submission.envelope.clone()),
                JsValue::from(submission.send_at.clone()),
                JsValue::from(submission.undo_status.clone()),
                optional_text(submission.delivery_status.clone()),
                JsValue::from(submission.dsn_blob_ids.clone()),
                JsValue::from(submission.mdn_blob_ids.clone()),
            ])?
            .run()
            .await?;
        Ok(())
    }

    pub async fn get_email_for_submission(
        &self,
        account_id: &Id,
        email_id: &Id,
    ) -> Result<Option<(Id, Id, String, String, String, String)>> {
        #[derive(Deserialize)]
        struct EmailSubmissionSource {
            id: Id,
            thread_id: Id,
            blob_id: String,
            to_json: Option<String>,
            cc_json: Option<String>,
            bcc_json: Option<String>,
        }
        let row = self
            .db
            .prepare(
                "SELECT e.id, e.threadId AS thread_id, e.blobId AS blob_id,
                        e.\"to\" AS to_json, e.cc AS cc_json, e.bcc AS bcc_json
                 FROM emails e
                 JOIN email_mailbox em ON em.email_id = e.id
                 JOIN mailboxes m ON m.id = em.mailbox_id
                 WHERE m.accountId = ?1 AND e.id = ?2
                 LIMIT 1",
            )
            .bind(&[
                JsValue::from(account_id.0.clone()),
                JsValue::from(email_id.0.clone()),
            ])?
            .first::<EmailSubmissionSource>(None)
            .await?;
        Ok(row.map(|row| {
            (
                row.id,
                row.thread_id,
                row.blob_id,
                row.to_json.unwrap_or_else(|| "[]".to_owned()),
                row.cc_json.unwrap_or_else(|| "[]".to_owned()),
                row.bcc_json.unwrap_or_else(|| "[]".to_owned()),
            )
        }))
    }

    pub async fn get_identities(
        &self,
        account_id: &Id,
        ids: Option<&[Id]>,
    ) -> Result<(Vec<objects::Identity>, Vec<Id>)> {
        let mut sql = String::from(
            "SELECT id, name, email, replyTo AS reply_to, bcc,
                    textSignature AS text_signature, htmlSignature AS html_signature,
                    mayDelete AS may_delete
             FROM identities WHERE accountId = ?1",
        );
        let mut bindings = vec![JsValue::from(account_id.0.clone())];
        if let Some(ids) = ids {
            if ids.is_empty() {
                return Ok((vec![], vec![]));
            }
            let placeholders = ids
                .iter()
                .enumerate()
                .map(|(index, _)| format!("?{}", index + 2))
                .collect::<Vec<_>>()
                .join(", ");
            sql.push_str(&format!(" AND id IN ({placeholders})"));
            bindings.extend(ids.iter().map(|id| JsValue::from(id.0.clone())));
        }
        sql.push_str(" ORDER BY id ASC");
        let rows = self
            .db
            .prepare(sql)
            .bind(&bindings)?
            .all()
            .await?
            .results::<D1IdentityRow>()?;
        let mut identities = Vec::with_capacity(rows.len());
        for row in rows {
            let parse_addresses =
                |json: Option<String>| -> Result<Option<Vec<objects::EmailAddress>>> {
                    json.map(|json| {
                        serde_json::from_str(&json)
                            .map_err(|error| Error::RustError(error.to_string()))
                    })
                    .transpose()
                };
            identities.push(objects::Identity {
                id: row.id,
                name: row.name,
                email: row.email,
                reply_to: parse_addresses(row.reply_to)?,
                bcc: parse_addresses(row.bcc)?,
                text_signature: row.text_signature,
                html_signature: row.html_signature,
                may_delete: row.may_delete,
            });
        }
        let found_ids: Vec<_> = identities.iter().map(|identity| &identity.id).collect();
        let not_found = ids
            .unwrap_or_default()
            .iter()
            .filter(|id| !found_ids.contains(&id))
            .cloned()
            .collect();
        Ok((identities, not_found))
    }

    pub async fn save_identity(&self, account_id: &Id, identity: &objects::Identity) -> Result<()> {
        let reply_to = identity
            .reply_to
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let bcc = identity
            .bcc
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        self.db
            .prepare(
                "INSERT INTO identities
                    (id, accountId, name, email, replyTo, bcc, textSignature, htmlSignature, mayDelete)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    replyTo = excluded.replyTo,
                    bcc = excluded.bcc,
                    textSignature = excluded.textSignature,
                    htmlSignature = excluded.htmlSignature
                 WHERE identities.accountId = excluded.accountId",
            )
            .bind(&[
                identity.id.0.clone().into(),
                account_id.0.clone().into(),
                identity.name.clone().into(),
                identity.email.clone().into(),
                optional_text(reply_to),
                optional_text(bcc),
                identity.text_signature.clone().into(),
                identity.html_signature.clone().into(),
                identity.may_delete.into(),
            ])?
            .run()
            .await?;
        Ok(())
    }

    pub async fn delete_identity(&self, account_id: &Id, identity_id: &Id) -> Result<bool> {
        let identity = self
            .db
            .prepare(
                "SELECT mayDelete AS may_delete FROM identities WHERE id = ?1 AND accountId = ?2",
            )
            .bind(&[identity_id.0.clone().into(), account_id.0.clone().into()])?
            .first::<D1IdentityDelete>(None)
            .await?;
        let Some(identity) = identity else {
            return Ok(false);
        };
        if !identity.may_delete {
            return Ok(false);
        }
        self.db
            .prepare("DELETE FROM identities WHERE id = ?1 AND accountId = ?2")
            .bind(&[identity_id.0.clone().into(), account_id.0.clone().into()])?
            .run()
            .await?;
        Ok(true)
    }

    pub async fn get_vacation_response(
        &self,
        account_id: &Id,
    ) -> Result<objects::VacationResponse> {
        self.db
            .prepare(
                "SELECT isEnabled AS is_enabled, fromDate AS from_date, toDate AS to_date,
                        subject, textBody AS text_body, htmlBody AS html_body
                 FROM vacation_responses WHERE accountId = ?1",
            )
            .bind(&[account_id.0.clone().into()])?
            .first::<D1VacationResponse>(None)
            .await?
            .map(|row| objects::VacationResponse {
                id: Id("singleton".to_owned()),
                is_enabled: row.is_enabled,
                from_date: row.from_date,
                to_date: row.to_date,
                subject: row.subject,
                text_body: row.text_body,
                html_body: row.html_body,
            })
            .ok_or_else(|| Error::RustError("Vacation response does not exist".to_owned()))
    }

    pub async fn save_vacation_response(
        &self,
        account_id: &Id,
        vacation: &objects::VacationResponse,
    ) -> Result<()> {
        self.db
            .prepare(
                "INSERT INTO vacation_responses
                    (accountId, isEnabled, fromDate, toDate, subject, textBody, htmlBody)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(accountId) DO UPDATE SET
                    isEnabled = excluded.isEnabled,
                    fromDate = excluded.fromDate,
                    toDate = excluded.toDate,
                    subject = excluded.subject,
                    textBody = excluded.textBody,
                    htmlBody = excluded.htmlBody",
            )
            .bind(&[
                account_id.0.clone().into(),
                vacation.is_enabled.into(),
                optional_text(vacation.from_date.as_ref().map(|date| date.0.clone())),
                optional_text(vacation.to_date.as_ref().map(|date| date.0.clone())),
                optional_text(vacation.subject.clone()),
                optional_text(vacation.text_body.clone()),
                optional_text(vacation.html_body.clone()),
            ])?
            .run()
            .await?;
        Ok(())
    }

    /// The account that owns `address`, matched case-insensitively against the
    /// UNIQUE `accounts.email` column.
    pub async fn account_for_address(&self, address: &str) -> Result<Option<AccountKey>> {
        let statement = self.db.prepare(
            "SELECT id, hash, email FROM accounts WHERE email = ?1 COLLATE NOCASE LIMIT 1",
        );
        let statement = statement.bind(&[JsValue::from(address.to_owned())])?;
        Ok(statement.first::<AccountKey>(None).await?)
    }

    /// The account unmatched inbound mail is delivered to. `is_primary` already
    /// marks the account a client defaults to, so it doubles as the catch-all.
    pub async fn catch_all_account(&self) -> Result<Option<AccountKey>> {
        let statement = self.db.prepare(
            "SELECT id, hash, email FROM accounts
             WHERE is_primary = TRUE ORDER BY id LIMIT 1",
        );
        Ok(statement.first::<AccountKey>(None).await?)
    }

    /// The Mailbox inbound mail is delivered to: the one with the requested
    /// roll when the account has it, otherwise its first mailbox by sortOrder.
    /// The fallback keeps delivery working for accounts whose mailboxes were
    /// seeded without a roll.
    pub async fn mailbox_id_for_roll(&self, account_id: &Id, roll: &str) -> Result<Option<Id>> {
        let statement = self.db.prepare(
            "SELECT id FROM mailboxes WHERE accountId = ?1
             ORDER BY CASE WHEN roll = ?2 THEN 0 ELSE 1 END, sortOrder ASC, id ASC
             LIMIT 1",
        );
        let statement = statement.bind(&[
            JsValue::from(account_id.0.clone()),
            JsValue::from(roll.to_owned()),
        ])?;
        let id: Option<String> = statement.first::<String>(Some("id")).await?;
        Ok(id.and_then(|id| Id::try_from(id).ok()))
    }

    /// The Thread an inbound message belongs to, found by matching the
    /// message's Message-ID / In-Reply-To / References values against the
    /// messageIds of mail already stored for the account. None means the
    /// message starts a new thread.
    pub async fn thread_id_for_message_ids(
        &self,
        account_id: &Id,
        message_ids: &[String],
    ) -> Result<Option<Id>> {
        if message_ids.is_empty() {
            return Ok(None);
        }
        let placeholders = std::iter::repeat_n("?", message_ids.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT emails.threadId AS thread_id FROM emails
             JOIN email_mailbox ON email_mailbox.email_id = emails.id
             JOIN mailboxes ON mailboxes.id = email_mailbox.mailbox_id
             WHERE mailboxes.accountId = ?1
               AND EXISTS (
                   SELECT 1 FROM json_each(COALESCE(emails.messageId, '[]'))
                   WHERE value IN ({placeholders})
               )
             LIMIT 1"
        );
        let mut bindings = vec![JsValue::from(account_id.0.clone())];
        bindings.extend(message_ids.iter().cloned().map(JsValue::from));
        let statement = self.db.prepare(sql).bind(&bindings)?;
        let thread_id: Option<String> = statement.first(Some("thread_id")).await?;
        Ok(thread_id.and_then(|id| Id::try_from(id).ok()))
    }

    pub async fn get_accounts(&self, api: &API) -> Result<Vec<objects::Account>> {
        let statement = self.db.prepare(
            "SELECT * FROM accounts
             WHERE hash = ?1",
        );
        let statement = statement.bind(&[hex::encode(api.hash).into()])?;
        let result = statement.all().await?;
        Ok(result.results::<objects::Account>()?)
    }

    pub async fn get_state(&self, api: &API, state_type: &str) -> Result<internal::State> {
        let Some(column) = state_column(state_type) else {
            return Err(Error::RustError("Unknown JMAP state type".to_owned()));
        };
        let statement = self
            .db
            .prepare(format!("SELECT {column} FROM state WHERE id = ?1"));
        let statement = statement.bind(&[hex::encode(api.hash).into()])?;
        match statement.first::<u64>(Some(column)).await? {
            Some(state) => Ok(internal::State(state.to_string())),
            None => Err("State not found".into()),
        }
    }

    /// Every state counter for one API key in a single query, keyed by the
    /// same state type names [`state_column`] accepts. The EventSource polls
    /// this once per tick rather than once per type.
    pub async fn get_states(&self, api: &API) -> Result<BTreeMap<String, u64>> {
        let statement = self.db.prepare(
            "SELECT session, mailbox, email, thread, identity, email_submission, \
             vacation_response FROM state WHERE id = ?1",
        );
        let statement = statement.bind(&[hex::encode(api.hash).into()])?;
        let row = statement
            .first::<D1StateRow>(None)
            .await?
            .ok_or_else(|| Error::RustError("State not found".to_owned()))?;
        let mut states = BTreeMap::new();
        states.insert("session".to_owned(), row.session);
        states.insert("mailbox".to_owned(), row.mailbox);
        states.insert("email".to_owned(), row.email);
        states.insert("thread".to_owned(), row.thread);
        states.insert("identity".to_owned(), row.identity);
        states.insert("email_submission".to_owned(), row.email_submission);
        states.insert("vacation_response".to_owned(), row.vacation_response);
        Ok(states)
    }

    pub async fn record_change(
        &self,
        api: &API,
        account_id: &Id,
        state_type: &str,
        object_id: &Id,
        change_type: &str,
        updated_properties: Option<&[String]>,
    ) -> Result<internal::State> {
        let Some(column) = state_column(state_type) else {
            return Err(Error::RustError("Unknown JMAP state type".to_owned()));
        };
        if !matches!(change_type, "created" | "updated" | "destroyed") {
            return Err(Error::RustError("Unknown JMAP change type".to_owned()));
        }

        let api_hash = hex::encode(api.hash);
        let update = self
            .db
            .prepare(format!(
                "UPDATE state SET {column} = {column} + 1 WHERE id = ?1"
            ))
            .bind(&[api_hash.clone().into()])?;
        update.run().await?;
        let state = self.get_state(api, state_type).await?;
        let properties = updated_properties.map(serde_json::to_string).transpose()?;
        let insert = self
            .db
            .prepare(
                "INSERT INTO jmap_changes
                 (apiHash, accountId, objectType, state, objectId, changeType, updatedProperties)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .bind(&[
                api_hash.into(),
                account_id.0.clone().into(),
                state_type.into(),
                state.0.clone().into(),
                object_id.0.clone().into(),
                change_type.into(),
                optional_text(properties),
            ])?;
        insert.run().await?;
        Ok(state)
    }

    pub async fn get_changes_since(
        &self,
        api: &API,
        account_id: &Id,
        object_type: &str,
        since_state: u64,
        max_changes: usize,
    ) -> Result<(Vec<ChangeRow>, bool, bool)> {
        if state_column(object_type).is_none() {
            return Err(Error::RustError("Unknown JMAP state type".to_owned()));
        }
        let current_state = self
            .get_state(api, object_type)
            .await?
            .0
            .parse::<u64>()
            .map_err(|error| Error::RustError(error.to_string()))?;
        if since_state > current_state {
            return Ok((vec![], false, true));
        }
        if since_state < current_state {
            let first = self
                .db
                .prepare(
                    "SELECT MIN(state) AS first_state
                     FROM jmap_changes
                     WHERE apiHash = ?1 AND accountId = ?2 AND objectType = ?3 AND state > ?4",
                )
                .bind(&[
                    hex::encode(api.hash).into(),
                    account_id.0.clone().into(),
                    object_type.into(),
                    since_state.to_string().into(),
                ])?
                .first::<u64>(Some("first_state"))
                .await?;
            if first != Some(since_state.saturating_add(1)) {
                return Ok((vec![], false, true));
            }
        }
        let query = self.db.prepare(
            "SELECT state, objectId AS object_id, changeType AS change_type,
                    updatedProperties AS updated_properties
             FROM jmap_changes
             WHERE apiHash = ?1 AND accountId = ?2 AND objectType = ?3 AND state > ?4
             ORDER BY state ASC
             LIMIT ?5",
        );
        let result = query
            .bind(&[
                hex::encode(api.hash).into(),
                account_id.0.clone().into(),
                object_type.into(),
                (since_state as f64).into(),
                (max_changes.saturating_add(1) as f64).into(),
            ])?
            .all()
            .await?;
        let mut rows = result.results::<ChangeRow>()?;
        let has_more = rows.len() > max_changes;
        rows.truncate(max_changes);
        Ok((rows, has_more, false))
    }

    pub async fn get_all_mailboxes(&self, account_id: &Id) -> Result<Vec<objects::Mailbox>> {
        let statement = self.db.prepare(
            "SELECT * FROM mailboxes
            WHERE accountId = ?1",
        );
        let statement = statement.bind(&[JsValue::from(account_id.0.clone())])?;
        let result = statement.all().await?;
        let rows = result.results::<objects::D1Mailbox>()?;
        Ok(rows.into_iter().map(objects::Mailbox::from).collect())
    }

    pub async fn save_mailbox(&self, account_id: &Id, mailbox: &objects::Mailbox) -> Result<()> {
        let rights: u16 = mailbox.my_rights.clone().into();
        self.db
            .prepare(
                "INSERT INTO mailboxes
                    (id, accountId, name, parentId, roll, sortOrder, totalEmails,
                     unreadEmails, totalThreads, unreadThreads, myRights, isSubscribed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    parentId = excluded.parentId,
                    roll = excluded.roll,
                    sortOrder = excluded.sortOrder,
                    isSubscribed = excluded.isSubscribed
                 WHERE mailboxes.accountId = excluded.accountId",
            )
            .bind(&[
                JsValue::from(mailbox.id.0.clone()),
                JsValue::from(account_id.0.clone()),
                JsValue::from(mailbox.name.clone()),
                optional_text(mailbox.parent_id.as_ref().map(|id| id.0.clone())),
                optional_text(mailbox.roll.clone()),
                JsValue::from(mailbox.sort_order),
                JsValue::from(mailbox.total_emails),
                JsValue::from(mailbox.unread_emails),
                JsValue::from(mailbox.total_threads),
                JsValue::from(mailbox.unread_threads),
                JsValue::from(rights),
                JsValue::from(mailbox.is_subscribed),
            ])?
            .run()
            .await?;
        Ok(())
    }

    pub async fn mailbox_destroy_blocker(
        &self,
        account_id: &Id,
        mailbox_id: &Id,
    ) -> Result<Option<&'static str>> {
        #[derive(Deserialize)]
        struct MailboxBlocker {
            role: Option<String>,
            children: u32,
            emails: u32,
        }
        let blocker = self
            .db
            .prepare(
                "SELECT m.roll AS role,
                        (SELECT COUNT(*) FROM mailboxes child
                         WHERE child.accountId = m.accountId AND child.parentId = m.id) AS children,
                        (SELECT COUNT(*) FROM email_mailbox em
                         WHERE em.mailbox_id = m.id) AS emails
                 FROM mailboxes m
                 WHERE m.accountId = ?1 AND m.id = ?2",
            )
            .bind(&[
                JsValue::from(account_id.0.clone()),
                JsValue::from(mailbox_id.0.clone()),
            ])?
            .first::<MailboxBlocker>(None)
            .await?;
        Ok(match blocker {
            None => Some("notFound"),
            Some(blocker) if blocker.role.is_some() => Some("cannotDelete"),
            Some(blocker) if blocker.children > 0 => Some("mailboxHasChild"),
            Some(blocker) if blocker.emails > 0 => Some("mailboxHasEmail"),
            Some(_) => None,
        })
    }

    pub async fn delete_mailbox(&self, account_id: &Id, mailbox_id: &Id) -> Result<bool> {
        let deleted = self
            .db
            .prepare(
                "DELETE FROM mailboxes
                 WHERE accountId = ?1 AND id = ?2 AND roll IS NULL
                   AND NOT EXISTS (
                       SELECT 1 FROM mailboxes child
                       WHERE child.accountId = mailboxes.accountId
                         AND child.parentId = mailboxes.id
                   )
                   AND NOT EXISTS (
                       SELECT 1 FROM email_mailbox
                       WHERE mailbox_id = mailboxes.id
                   )
                 RETURNING id",
            )
            .bind(&[
                JsValue::from(account_id.0.clone()),
                JsValue::from(mailbox_id.0.clone()),
            ])?
            .first::<String>(Some("id"))
            .await?;
        Ok(deleted.is_some())
    }

    pub async fn save_email_update(&self, account_id: &Id, email: &objects::Email) -> Result<bool> {
        let exists = self
            .db
            .prepare(
                "SELECT emails.id FROM emails
                 JOIN email_mailbox ON email_mailbox.email_id = emails.id
                 JOIN mailboxes ON mailboxes.id = email_mailbox.mailbox_id
                 WHERE mailboxes.accountId = ?1 AND emails.id = ?2
                 LIMIT 1",
            )
            .bind(&[
                JsValue::from(account_id.0.clone()),
                JsValue::from(email.id.0.clone()),
            ])?
            .first::<String>(Some("id"))
            .await?;
        if exists.is_none() {
            return Ok(false);
        }

        let keywords = serde_json::to_string(&email.keywords)
            .map_err(|error| Error::RustError(error.to_string()))?;
        let is_seen = email.keywords.get("$seen").copied().unwrap_or(false);
        let is_flagged = email.keywords.get("$flagged").copied().unwrap_or(false);
        let mut statements = vec![
            self.db
                .prepare(
                    "DELETE FROM email_mailbox
                     WHERE email_id = ?1
                       AND mailbox_id IN (
                           SELECT id FROM mailboxes WHERE accountId = ?2
                       )",
                )
                .bind(&[
                    JsValue::from(email.id.0.clone()),
                    JsValue::from(account_id.0.clone()),
                ])?,
        ];
        for (mailbox_id, present) in &email.mailbox_ids {
            if *present {
                statements.push(
                    self.db
                        .prepare(
                            "INSERT INTO email_mailbox (email_id, mailbox_id, isSeen, isFlagged)
                             VALUES (?1, ?2, ?3, ?4)",
                        )
                        .bind(&[
                            JsValue::from(email.id.0.clone()),
                            JsValue::from(mailbox_id.0.clone()),
                            JsValue::from(is_seen),
                            JsValue::from(is_flagged),
                        ])?,
                );
            }
        }
        statements.push(
            self.db
                .prepare(
                    "UPDATE emails
                     SET mailboxIds = COALESCE((
                             SELECT json_group_object(em.mailbox_id, json('true'))
                             FROM email_mailbox em
                             WHERE em.email_id = emails.id
                         ), '{}'),
                         keywords = ?1
                     WHERE id = ?2",
                )
                .bind(&[JsValue::from(keywords), JsValue::from(email.id.0.clone())])?,
        );
        statements.push(
            self.db
                .prepare(
                    "UPDATE mailboxes
                     SET totalEmails = (
                            SELECT COUNT(*) FROM email_mailbox em
                            WHERE em.mailbox_id = mailboxes.id
                        ),
                        unreadEmails = (
                            SELECT COUNT(*) FROM email_mailbox em
                            WHERE em.mailbox_id = mailboxes.id AND em.isSeen = FALSE
                        ),
                        totalThreads = (
                            SELECT COUNT(DISTINCT e.threadId) FROM email_mailbox em
                            JOIN emails e ON e.id = em.email_id
                            WHERE em.mailbox_id = mailboxes.id
                        ),
                        unreadThreads = (
                            SELECT COUNT(DISTINCT e.threadId) FROM email_mailbox em
                            JOIN emails e ON e.id = em.email_id
                            WHERE em.mailbox_id = mailboxes.id AND em.isSeen = FALSE
                        )
                     WHERE accountId = ?1",
                )
                .bind(&[JsValue::from(account_id.0.clone())])?,
        );
        self.db.batch(statements).await?;
        Ok(true)
    }

    /// Move an Email out of each Mailbox with `from_roll` and into the
    /// account's Mailbox with `to_roll`, keeping the `emails.mailboxIds`
    /// column and the Mailbox counters in step with `email_mailbox`.
    ///
    /// Returns the Mailboxes that gained or lost the Email, or `None` when
    /// nothing was written: the Email is not in the account, or the account
    /// has no Mailbox with `to_roll`. Unlike `mailbox_id_for_roll` this never
    /// falls back to an arbitrary Mailbox, so a submission the account cannot
    /// file in Sent leaves the Email where it is instead of filing it
    /// somewhere unrelated.
    pub async fn move_email_between_rolls(
        &self,
        account_id: &Id,
        email_id: &Id,
        from_roll: &str,
        to_roll: &str,
    ) -> Result<Option<Vec<Id>>> {
        let owned: Option<String> = self
            .db
            .prepare(
                "SELECT emails.id FROM emails
                 JOIN email_mailbox ON email_mailbox.email_id = emails.id
                 JOIN mailboxes ON mailboxes.id = email_mailbox.mailbox_id
                 WHERE mailboxes.accountId = ?1 AND emails.id = ?2
                 LIMIT 1",
            )
            .bind(&[
                JsValue::from(account_id.0.clone()),
                JsValue::from(email_id.0.clone()),
            ])?
            .first::<String>(Some("id"))
            .await?;
        if owned.is_none() {
            return Ok(None);
        }

        let destination: Option<String> = self
            .db
            .prepare(
                "SELECT id FROM mailboxes
                 WHERE accountId = ?1 AND roll = ?2
                 ORDER BY sortOrder ASC, id ASC
                 LIMIT 1",
            )
            .bind(&[
                JsValue::from(account_id.0.clone()),
                JsValue::from(to_roll.to_owned()),
            ])?
            .first::<String>(Some("id"))
            .await?;
        let Some(destination) = destination.and_then(|id| Id::try_from(id).ok()) else {
            return Ok(None);
        };

        let sources: Vec<Id> = self
            .db
            .prepare(
                "SELECT mb.id AS id FROM email_mailbox em
                 JOIN mailboxes mb ON mb.id = em.mailbox_id
                 WHERE em.email_id = ?1 AND mb.roll = ?2",
            )
            .bind(&[
                JsValue::from(email_id.0.clone()),
                JsValue::from(from_roll.to_owned()),
            ])?
            .all()
            .await?
            .results::<MailboxIdRow>()?
            .into_iter()
            .filter_map(|row| Id::try_from(row.id).ok())
            .collect();
        let already: Option<String> = self
            .db
            .prepare(
                "SELECT mailbox_id AS id FROM email_mailbox
                 WHERE email_id = ?1 AND mailbox_id = ?2",
            )
            .bind(&[
                JsValue::from(email_id.0.clone()),
                JsValue::from(destination.0.clone()),
            ])?
            .first::<String>(Some("id"))
            .await?;
        if sources.is_empty() && already.is_some() {
            return Ok(None);
        }

        #[derive(Deserialize)]
        struct KeywordRow {
            keywords: Option<String>,
        }
        let row: Option<KeywordRow> = self
            .db
            .prepare("SELECT keywords FROM emails WHERE id = ?1")
            .bind(&[JsValue::from(email_id.0.clone())])?
            .first::<KeywordRow>(None)
            .await?;
        let keywords: std::collections::HashMap<String, bool> = row
            .and_then(|row| row.keywords)
            .as_deref()
            .and_then(|value| serde_json::from_str(value).ok())
            .unwrap_or_default();
        // The new membership takes the Email's own $seen/$flagged, the same way
        // save_email_update derives per-Mailbox flags, so a sent message is not
        // reported as unread in Sent.
        let is_seen = keywords.get("$seen").copied().unwrap_or(false);
        let is_flagged = keywords.get("$flagged").copied().unwrap_or(false);

        let mut affected = sources;
        affected.push(destination.clone());
        self.db
            .batch(vec![
                self.db
                    .prepare(
                        "DELETE FROM email_mailbox
                         WHERE email_id = ?1
                           AND mailbox_id IN (
                               SELECT id FROM mailboxes
                               WHERE accountId = ?2 AND roll = ?3
                           )",
                    )
                    .bind(&[
                        JsValue::from(email_id.0.clone()),
                        JsValue::from(account_id.0.clone()),
                        JsValue::from(from_roll.to_owned()),
                    ])?,
                self.db
                    .prepare(
                        "INSERT OR IGNORE INTO email_mailbox
                             (email_id, mailbox_id, isSeen, isFlagged)
                         VALUES (?1, ?2, ?3, ?4)",
                    )
                    .bind(&[
                        JsValue::from(email_id.0.clone()),
                        JsValue::from(destination.0.clone()),
                        JsValue::from(is_seen),
                        JsValue::from(is_flagged),
                    ])?,
                self.db
                    .prepare(
                        "UPDATE emails
                         SET mailboxIds = COALESCE((
                                 SELECT json_group_object(em.mailbox_id, json('true'))
                                 FROM email_mailbox em
                                 WHERE em.email_id = emails.id
                             ), '{}')
                         WHERE id = ?1",
                    )
                    .bind(&[JsValue::from(email_id.0.clone())])?,
                self.db
                    .prepare(
                        "UPDATE mailboxes
                         SET totalEmails = (
                                SELECT COUNT(*) FROM email_mailbox em
                                WHERE em.mailbox_id = mailboxes.id
                            ),
                            unreadEmails = (
                                SELECT COUNT(*) FROM email_mailbox em
                                WHERE em.mailbox_id = mailboxes.id AND em.isSeen = FALSE
                            ),
                            totalThreads = (
                                SELECT COUNT(DISTINCT e.threadId) FROM email_mailbox em
                                JOIN emails e ON e.id = em.email_id
                                WHERE em.mailbox_id = mailboxes.id
                            ),
                            unreadThreads = (
                                SELECT COUNT(DISTINCT e.threadId) FROM email_mailbox em
                                JOIN emails e ON e.id = em.email_id
                                WHERE em.mailbox_id = mailboxes.id AND em.isSeen = FALSE
                            )
                         WHERE accountId = ?1",
                    )
                    .bind(&[JsValue::from(account_id.0.clone())])?,
            ])
            .await?;
        Ok(Some(affected))
    }

    pub async fn delete_email(&self, account_id: &Id, email_id: &Id) -> Result<bool> {
        let exists = self
            .db
            .prepare(
                "SELECT emails.id FROM emails
                 JOIN email_mailbox ON email_mailbox.email_id = emails.id
                 JOIN mailboxes ON mailboxes.id = email_mailbox.mailbox_id
                 WHERE mailboxes.accountId = ?1 AND emails.id = ?2
                 LIMIT 1",
            )
            .bind(&[
                JsValue::from(account_id.0.clone()),
                JsValue::from(email_id.0.clone()),
            ])?
            .first::<String>(Some("id"))
            .await?;
        if exists.is_none() {
            return Ok(false);
        }
        self.db
            .batch(vec![
                self.db
                    .prepare(
                        "DELETE FROM email_mailbox
                         WHERE email_id = ?1
                           AND mailbox_id IN (
                               SELECT id FROM mailboxes WHERE accountId = ?2
                           )",
                    )
                    .bind(&[
                        JsValue::from(email_id.0.clone()),
                        JsValue::from(account_id.0.clone()),
                    ])?,
                self.db
                    .prepare(
                        "UPDATE emails
                         SET mailboxIds = COALESCE((
                             SELECT json_group_object(em.mailbox_id, json('true'))
                             FROM email_mailbox em
                             WHERE em.email_id = emails.id
                         ), '{}')
                         WHERE id = ?1
                           AND EXISTS (SELECT 1 FROM email_mailbox WHERE email_id = ?1)",
                    )
                    .bind(&[JsValue::from(email_id.0.clone())])?,
                self.db
                    .prepare(
                        "DELETE FROM emails
                         WHERE id = ?1
                           AND NOT EXISTS (SELECT 1 FROM email_mailbox WHERE email_id = ?1)",
                    )
                    .bind(&[JsValue::from(email_id.0.clone())])?,
                self.db
                    .prepare(
                        "UPDATE mailboxes
                         SET totalEmails = (
                                SELECT COUNT(*) FROM email_mailbox em
                                WHERE em.mailbox_id = mailboxes.id
                            ),
                            unreadEmails = (
                                SELECT COUNT(*) FROM email_mailbox em
                                WHERE em.mailbox_id = mailboxes.id AND em.isSeen = FALSE
                            ),
                            totalThreads = (
                                SELECT COUNT(DISTINCT e.threadId) FROM email_mailbox em
                                JOIN emails e ON e.id = em.email_id
                                WHERE em.mailbox_id = mailboxes.id
                            ),
                            unreadThreads = (
                                SELECT COUNT(DISTINCT e.threadId) FROM email_mailbox em
                                JOIN emails e ON e.id = em.email_id
                                WHERE em.mailbox_id = mailboxes.id AND em.isSeen = FALSE
                            )
                         WHERE accountId = ?1",
                    )
                    .bind(&[JsValue::from(account_id.0.clone())])?,
            ])
            .await?;
        Ok(true)
    }

    pub async fn get_mailboxes(
        &self,
        account_id: &Id,
        ids: Option<&[Id]>,
    ) -> Result<(Vec<objects::Mailbox>, Vec<Id>)> {
        let all = self.get_all_mailboxes(account_id).await?;
        match ids {
            None => Ok((all, vec![])),
            Some(ids) => {
                let requested: Vec<Id> = ids.to_vec();
                let mut found = Vec::new();
                let mut not_found = Vec::new();
                for id in requested {
                    match all.iter().find(|mailbox| mailbox.id == id) {
                        Some(mailbox) => found.push(mailbox.clone()),
                        None => not_found.push(id),
                    }
                }
                Ok((found, not_found))
            }
        }
    }

    pub async fn get_emails(
        &self,
        request: &requests::EmailGetRequest,
    ) -> Result<(Vec<objects::Email>, Vec<Id>)> {
        let mut sql = String::from(
            "SELECT DISTINCT emails.* FROM emails
             JOIN email_mailbox ON emails.id = email_mailbox.email_id
             JOIN mailboxes ON email_mailbox.mailbox_id = mailboxes.id
             WHERE mailboxes.accountId = ?1",
        );
        let mut bindings = vec![JsValue::from(request.get_request.account_id.0.clone())];

        if let Some(ids) = &request.get_request.ids {
            if ids.is_empty() {
                return Ok((vec![], vec![]));
            }
            let placeholders = ids
                .iter()
                .enumerate()
                .map(|(index, _)| format!("?{}", index + 2))
                .collect::<Vec<_>>()
                .join(", ");
            sql.push_str(&format!(" AND emails.id IN ({placeholders})"));
            bindings.extend(ids.iter().cloned().map(|id| JsValue::from(id.0)));
        }

        let statement = self.db.prepare(sql).bind(&bindings)?;
        let result = statement.all().await?;
        let rows = result.results::<objects::D1Email>()?;
        let account_mailbox_ids: std::collections::HashSet<_> = self
            .get_all_mailboxes(&request.get_request.account_id)
            .await?
            .into_iter()
            .map(|mailbox| mailbox.id)
            .collect();
        let mut found = Vec::with_capacity(rows.len());
        let mut found_ids = Vec::with_capacity(rows.len());
        for row in rows {
            found_ids.push(row.id.clone());
            let mut email = objects::Email::from(row);
            email
                .mailbox_ids
                .retain(|mailbox_id, _| account_mailbox_ids.contains(mailbox_id));
            found.push(email);
        }

        let not_found = match &request.get_request.ids {
            Some(ids) => ids
                .iter()
                .filter(|id| !found_ids.contains(id))
                .cloned()
                .collect(),
            None => vec![],
        };
        Ok((found, not_found))
    }

    pub async fn get_threads(
        &self,
        account_id: &Id,
        ids: Option<&[Id]>,
    ) -> Result<(Vec<(Id, Vec<Id>)>, Vec<Id>)> {
        let mut sql = String::from(
            "SELECT emails.threadId AS thread_id, emails.id AS email_id
             FROM emails
             JOIN email_mailbox ON email_mailbox.email_id = emails.id
             JOIN mailboxes ON mailboxes.id = email_mailbox.mailbox_id
             WHERE mailboxes.accountId = ?",
        );
        let mut bindings = vec![JsValue::from(account_id.0.clone())];
        if let Some(ids) = ids {
            if ids.is_empty() {
                return Ok((vec![], vec![]));
            }
            let placeholders = std::iter::repeat_n("?", ids.len())
                .collect::<Vec<_>>()
                .join(", ");
            sql.push_str(&format!(" AND emails.threadId IN ({placeholders})"));
            bindings.extend(ids.iter().map(|id| JsValue::from(id.0.clone())));
        }
        sql.push_str(" ORDER BY emails.receivedAt ASC, emails.id ASC");
        let result = self.db.prepare(sql).bind(&bindings)?.all().await?;
        let rows = result.results::<ThreadEmailRow>()?;
        let mut threads: BTreeMap<String, Vec<Id>> = BTreeMap::new();
        for row in rows {
            threads.entry(row.thread_id).or_default().push(row.email_id);
        }
        let values: Vec<(Id, Vec<Id>)> = threads
            .into_iter()
            .map(|(thread_id, email_ids)| (Id(thread_id), email_ids))
            .collect();
        let not_found = ids
            .unwrap_or_default()
            .iter()
            .filter(|id| !values.iter().any(|(thread_id, _)| thread_id == *id))
            .cloned()
            .collect();
        Ok((values, not_found))
    }

    fn json_text<T: Serialize>(value: &T) -> Result<JsValue> {
        Ok(JsValue::from(
            serde_json::to_string(value).map_err(|error| Error::RustError(error.to_string()))?,
        ))
    }

    fn optional_json_text<T: Serialize>(value: &Option<T>) -> Result<JsValue> {
        match value {
            Some(value) => Self::json_text(value),
            None => Ok(JsValue::NULL),
        }
    }

    /// Insert a complete Email row (created by Email/set, Email/import, or
    /// Email/copy) together with its mailbox memberships, then refresh the
    /// affected mailbox counters.
    pub async fn save_email(&self, account_id: &Id, email: &objects::Email) -> Result<()> {
        let mailbox_ids: std::collections::HashMap<Id, bool> = email
            .mailbox_ids
            .iter()
            .filter(|(_, present)| **present)
            .map(|(mailbox_id, present)| (mailbox_id.clone(), *present))
            .collect();
        let is_seen = email.keywords.get("$seen").copied().unwrap_or(false);
        let is_flagged = email.keywords.get("$flagged").copied().unwrap_or(false);
        let mut statements = vec![
            self.db
                .prepare(
                    "INSERT INTO emails (
                         id, blobId, threadId, mailboxIds, keywords, size, receivedAt,
                         messageId, inReplyTo, \"references\", sender, \"from\", \"to\",
                         cc, bcc, replyTo, subject, sentAt, headers, bodyStructure,
                         bodyValues, textBody, htmlBody, attachments, hasAttachment, preview
                     )
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                             ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26)",
                )
                .bind(&[
                    JsValue::from(email.id.0.clone()),
                    JsValue::from(email.blob_id.0.clone()),
                    JsValue::from(email.thread_id.0.clone()),
                    Self::json_text(&mailbox_ids)?,
                    Self::json_text(&email.keywords)?,
                    JsValue::from(email.size),
                    JsValue::from(email.received_at.0.clone()),
                    Self::optional_json_text(&email.message_id)?,
                    Self::optional_json_text(&email.in_reply_to)?,
                    Self::optional_json_text(&email.references)?,
                    Self::optional_json_text(&email.sender)?,
                    Self::optional_json_text(&email.from)?,
                    Self::optional_json_text(&email.to)?,
                    Self::optional_json_text(&email.cc)?,
                    Self::optional_json_text(&email.bcc)?,
                    Self::optional_json_text(&email.reply_to)?,
                    optional_text(email.subject.clone()),
                    optional_text(email.sent_at.as_ref().map(|date| date.0.clone())),
                    Self::json_text(&email.headers)?,
                    Self::json_text(&email.body_structure)?,
                    Self::json_text(&email.body_values)?,
                    Self::json_text(&email.text_body)?,
                    Self::json_text(&email.html_body)?,
                    Self::json_text(&email.attachments)?,
                    JsValue::from(email.has_attachment),
                    JsValue::from(email.preview.clone()),
                ])?,
        ];
        for mailbox_id in mailbox_ids.keys() {
            statements.push(
                self.db
                    .prepare(
                        "INSERT INTO email_mailbox (email_id, mailbox_id, isSeen, isFlagged)
                         VALUES (?1, ?2, ?3, ?4)",
                    )
                    .bind(&[
                        JsValue::from(email.id.0.clone()),
                        JsValue::from(mailbox_id.0.clone()),
                        JsValue::from(is_seen),
                        JsValue::from(is_flagged),
                    ])?,
            );
        }
        statements.push(
            self.db
                .prepare(
                    "UPDATE mailboxes
                     SET totalEmails = (
                            SELECT COUNT(*) FROM email_mailbox em
                            WHERE em.mailbox_id = mailboxes.id
                        ),
                        unreadEmails = (
                            SELECT COUNT(*) FROM email_mailbox em
                            WHERE em.mailbox_id = mailboxes.id AND em.isSeen = FALSE
                        ),
                        totalThreads = (
                            SELECT COUNT(DISTINCT e.threadId) FROM email_mailbox em
                            JOIN emails e ON e.id = em.email_id
                            WHERE em.mailbox_id = mailboxes.id
                        ),
                        unreadThreads = (
                            SELECT COUNT(DISTINCT e.threadId) FROM email_mailbox em
                            JOIN emails e ON e.id = em.email_id
                            WHERE em.mailbox_id = mailboxes.id AND em.isSeen = FALSE
                        )
                     WHERE accountId = ?1",
                )
                .bind(&[JsValue::from(account_id.0.clone())])?,
        );
        self.db.batch(statements).await?;
        Ok(())
    }

    /// The id of an Email in this account already referencing the blob, used
    /// for the import/copy "alreadyExists" check.
    pub async fn email_id_by_blob(&self, account_id: &Id, blob_id: &str) -> Result<Option<Id>> {
        let id = self
            .db
            .prepare(
                "SELECT emails.id FROM emails
                 JOIN email_mailbox ON email_mailbox.email_id = emails.id
                 JOIN mailboxes ON mailboxes.id = email_mailbox.mailbox_id
                 WHERE mailboxes.accountId = ?1 AND emails.blobId = ?2
                 LIMIT 1",
            )
            .bind(&[
                JsValue::from(account_id.0.clone()),
                JsValue::from(blob_id.to_owned()),
            ])?
            .first::<String>(Some("id"))
            .await?;
        Ok(id.and_then(|id| Id::try_from(id).ok()))
    }

    /// Remove all Emails from a Mailbox (Mailbox/set with
    /// onDestroyRemoveEmails). Emails left without any other Mailbox are
    /// destroyed; the returned list reports each affected Email.
    pub async fn remove_emails_from_mailbox(
        &self,
        account_id: &Id,
        mailbox_id: &Id,
    ) -> Result<Vec<RemovedEmail>> {
        #[derive(Deserialize)]
        struct MailboxEmailRow {
            id: Id,
            thread_id: Id,
        }
        let rows = self
            .db
            .prepare(
                "SELECT emails.id, emails.threadId AS thread_id
                 FROM emails
                 JOIN email_mailbox ON email_mailbox.email_id = emails.id
                 WHERE email_mailbox.mailbox_id = ?1
                   AND EXISTS (SELECT 1 FROM mailboxes
                               WHERE mailboxes.id = ?1 AND mailboxes.accountId = ?2)",
            )
            .bind(&[
                JsValue::from(mailbox_id.0.clone()),
                JsValue::from(account_id.0.clone()),
            ])?
            .all()
            .await?
            .results::<MailboxEmailRow>()?;
        let mut statements = Vec::with_capacity(rows.len() * 2 + 1);
        let mut removed = Vec::with_capacity(rows.len());
        for row in rows {
            let remaining = self
                .db
                .prepare(
                    "SELECT COUNT(*) AS remaining FROM email_mailbox
                     WHERE email_id = ?1 AND mailbox_id != ?2",
                )
                .bind(&[
                    JsValue::from(row.id.0.clone()),
                    JsValue::from(mailbox_id.0.clone()),
                ])?
                .first::<u32>(Some("remaining"))
                .await?
                .unwrap_or(0);
            let destroyed = remaining == 0;
            statements.push(
                self.db
                    .prepare("DELETE FROM email_mailbox WHERE email_id = ?1 AND mailbox_id = ?2")
                    .bind(&[
                        JsValue::from(row.id.0.clone()),
                        JsValue::from(mailbox_id.0.clone()),
                    ])?,
            );
            if destroyed {
                statements.push(
                    self.db
                        .prepare("DELETE FROM emails WHERE id = ?1")
                        .bind(&[JsValue::from(row.id.0.clone())])?,
                );
            }
            removed.push(RemovedEmail {
                id: row.id,
                thread_id: row.thread_id,
                destroyed,
            });
        }
        statements.push(
            self.db
                .prepare(
                    "UPDATE mailboxes
                     SET totalEmails = (
                            SELECT COUNT(*) FROM email_mailbox em
                            WHERE em.mailbox_id = mailboxes.id
                        ),
                        unreadEmails = (
                            SELECT COUNT(*) FROM email_mailbox em
                            WHERE em.mailbox_id = mailboxes.id AND em.isSeen = FALSE
                        ),
                        totalThreads = (
                            SELECT COUNT(DISTINCT e.threadId) FROM email_mailbox em
                            JOIN emails e ON e.id = em.email_id
                            WHERE em.mailbox_id = mailboxes.id
                        ),
                        unreadThreads = (
                            SELECT COUNT(DISTINCT e.threadId) FROM email_mailbox em
                            JOIN emails e ON e.id = em.email_id
                            WHERE em.mailbox_id = mailboxes.id AND em.isSeen = FALSE
                        )
                     WHERE accountId = ?1",
                )
                .bind(&[JsValue::from(account_id.0.clone())])?,
        );
        self.db.batch(statements).await?;
        Ok(removed)
    }

    /// Remember the result of a query so /queryChanges can re-run it and
    /// diff the ids later (RFC 8620 §5.6).
    pub async fn save_query_snapshot(
        &self,
        api: &API,
        account_id: &Id,
        object_type: &str,
        query_hash: &str,
        state: u64,
        ids: &[Id],
        query_args: &str,
    ) -> Result<()> {
        let id = self.new_id("Q").await?;
        self.db
            .prepare(
                "INSERT INTO jmap_query_snapshots
                    (id, apiHash, accountId, objectType, queryHash, state, ids, queryArgs)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )
            .bind(&[
                JsValue::from(id.0.clone()),
                JsValue::from(hex::encode(api.hash)),
                JsValue::from(account_id.0.clone()),
                JsValue::from(object_type.to_owned()),
                JsValue::from(query_hash.to_owned()),
                JsValue::from(state as f64),
                JsValue::from(serde_json::to_string(ids).unwrap_or_else(|_| "[]".to_owned())),
                JsValue::from(query_args.to_owned()),
            ])?
            .run()
            .await?;
        Ok(())
    }

    /// Load the most recent snapshot for a query state, preferring an exact
    /// queryHash match. Returns the stored ids and query arguments.
    pub async fn get_query_snapshot(
        &self,
        api: &API,
        account_id: &Id,
        object_type: &str,
        state: u64,
        query_hash: Option<&str>,
    ) -> Result<Option<(Vec<Id>, String)>> {
        let mut sql = String::from(
            "SELECT ids, queryArgs AS query_args FROM jmap_query_snapshots
             WHERE apiHash = ?1 AND accountId = ?2 AND objectType = ?3 AND state = ?4",
        );
        let mut bindings = vec![
            JsValue::from(hex::encode(api.hash)),
            JsValue::from(account_id.0.clone()),
            JsValue::from(object_type.to_owned()),
            JsValue::from(state as f64),
        ];
        if let Some(query_hash) = query_hash {
            sql.push_str(" AND queryHash = ?5");
            bindings.push(JsValue::from(query_hash.to_owned()));
        }
        sql.push_str(" ORDER BY rowid DESC LIMIT 1");
        #[derive(Deserialize)]
        struct SnapshotRow {
            ids: String,
            query_args: String,
        }
        let row = self
            .db
            .prepare(sql)
            .bind(&bindings)?
            .first::<SnapshotRow>(None)
            .await?;
        Ok(row.map(|row| {
            let ids = serde_json::from_str::<Vec<Id>>(&row.ids).unwrap_or_default();
            (ids, row.query_args)
        }))
    }

    pub async fn query_emails(
        &self,
        request: &requests::EmailQueryRequest,
    ) -> Result<Vec<EmailQueryRow>> {
        let query = &request.query_request;
        let sort = query.sort.as_ref().filter(|sort| !sort.is_empty());
        let needs_subject_cte = sort.is_some_and(|sort| {
            sort.iter().any(|comparator| {
                matches!(comparator.property, requests::ComparatorProperty::Subject)
            })
        });
        let mut sql = String::new();
        if needs_subject_cte {
            sql.push_str(BASE_SUBJECT_CTE);
            sql.push(' ');
        }
        sql.push_str("SELECT emails.id, emails.threadId AS thread_id FROM emails");
        if needs_subject_cte {
            sql.push_str(
                " LEFT JOIN base_subject_final ON base_subject_final.email_id = emails.id",
            );
        }
        sql.push_str(
            " WHERE EXISTS (
                 SELECT 1 FROM email_mailbox account_em
                 JOIN mailboxes account_mb ON account_mb.id = account_em.mailbox_id
                 WHERE account_em.email_id = emails.id AND account_mb.accountId = ?
             )",
        );
        let mut bindings = vec![JsValue::from(query.account_id.0.clone())];
        if let Some(filter) = &query.filter {
            sql.push_str(" AND ");
            sql.push_str(&email_filter_clause(
                filter,
                &query.account_id,
                &mut bindings,
            ));
        }

        if let Some(sort) = sort {
            sql.push_str(" ORDER BY ");
            let comparators = sort
                .iter()
                .map(|comparator| {
                    let column: String = match comparator.property {
                        requests::ComparatorProperty::ReceivedAt => {
                            "julianday(emails.receivedAt)".to_owned()
                        }
                        requests::ComparatorProperty::Size => "emails.size".to_owned(),
                        requests::ComparatorProperty::SentAt => {
                            "julianday(emails.sentAt)".to_owned()
                        }
                        requests::ComparatorProperty::Subject => {
                            "COALESCE(base_subject_final.subject_key, '')".to_owned()
                        }
                        requests::ComparatorProperty::From => {
                            first_address_sort_clause("emails.\"from\"")
                        }
                        requests::ComparatorProperty::To => {
                            first_address_sort_clause("emails.\"to\"")
                        }
                        property @ (requests::ComparatorProperty::HasKeyword
                        | requests::ComparatorProperty::AllInThreadHaveKeyword
                        | requests::ComparatorProperty::SomeInThreadHaveKeyword) => {
                            keyword_sort_clause(
                                property,
                                comparator.keyword.as_deref().unwrap_or(""),
                                &query.account_id,
                                &mut bindings,
                            )
                        }
                        _ => "julianday(emails.receivedAt)".to_owned(),
                    };
                    format!(
                        "{column} {}",
                        if comparator.is_ascending {
                            "ASC"
                        } else {
                            "DESC"
                        }
                    )
                })
                .collect::<Vec<_>>();
            sql.push_str(&comparators.join(", "));
        } else {
            sql.push_str(" ORDER BY julianday(emails.receivedAt) DESC");
        }
        sql.push_str(", emails.id ASC");

        let statement = self.db.prepare(sql).bind(&bindings)?;
        let result = statement.all().await?;
        result.results::<EmailQueryRow>()
    }
}
