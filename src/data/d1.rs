use worker::*;
use crate::auth::api::API;
use crate::types::{objects, internal, requests};
use crate::types::requests::FilterOpCo;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct IdRow {
    id: Id,
}
use internal::Id;
use hex;
use worker::wasm_bindgen::JsValue;

pub struct D1Store {
    db: D1Database,
}

// TODO: ADD PERMISSIONS

impl D1Store {
    pub fn new(db: D1Database) -> D1Store {
        Self { db }
    }

    pub async fn get_accounts(&self, api: &API) -> Result<Vec<objects::Account>> {
        let statement = self.db.prepare(
            "SELECT * FROM accounts
             WHERE hash = ?1"
        );
        let statement = statement.bind(&[
            hex::encode(api.hash).into()
        ])?;
        let result = statement.all().await?;
        Ok(result.results::<objects::Account>()?)
    }

    pub async fn get_state(&self, api: &API, state_type: &str) -> Result<internal::State> {
        let statement = self.db.prepare(
            format!("SELECT {} FROM state
            WHERE id = ?1", state_type)
        );
        let statement = statement.bind(&[
            hex::encode(api.hash).into()
        ])?;
        match statement.first::<u8>(Some(state_type)).await? { // TODO
            Some(state) => Ok(internal::State(state.to_string())),
            None => Err("State not found".into()),
        }
    }

    pub async fn get_all_mailboxes(&self, account_id: &Id) -> Result<Vec<objects::Mailbox>> {
        let statement = self.db.prepare(
            "SELECT * FROM mailboxes
            WHERE accountId = ?1"
        );
        let statement = statement.bind(&[
            JsValue::from(account_id.0.clone()),
        ])?;
        let result = statement.all().await?;
        let rows = result.results::<objects::D1Mailbox>()?;
        Ok(rows.into_iter().map(objects::Mailbox::from).collect())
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
        let mut found = Vec::with_capacity(rows.len());
        let mut found_ids = Vec::with_capacity(rows.len());
        for row in rows {
            found_ids.push(row.id.clone());
            found.push(objects::Email::from(row));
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
    pub async fn query_emails(&self, request: &requests::EmailQueryRequest) -> Result<Vec<Id>> {
        let query = &request.query_request;
        let mut sql = String::from(
            "SELECT DISTINCT emails.id FROM emails
             JOIN email_mailbox ON emails.id = email_mailbox.email_id
             JOIN mailboxes ON email_mailbox.mailbox_id = mailboxes.id
             WHERE mailboxes.accountId = ?",
        );
        let mut bindings = vec![JsValue::from(query.account_id.0.clone())];

        fn add_filter(
            filter: &FilterOpCo,
            bindings: &mut Vec<JsValue>,
            clauses: &mut Vec<String>,
        ) {
            match filter {
                FilterOpCo::EmailFilterCondition(condition) => {
                    if let Some(mailbox) = &condition.in_mailbox {
                        clauses.push("email_mailbox.mailbox_id = ?".to_owned());
                        bindings.push(JsValue::from(mailbox.0.clone()));
                    }
                    if let Some(before) = &condition.before {
                        clauses.push("emails.receivedAt < ?".to_owned());
                        bindings.push(JsValue::from(before.0.clone()));
                    }
                    if let Some(after) = &condition.after {
                        clauses.push("emails.receivedAt >= ?".to_owned());
                        bindings.push(JsValue::from(after.0.clone()));
                    }
                    if let Some(min) = condition.min_size {
                        clauses.push("emails.size >= ?".to_owned());
                        bindings.push(JsValue::from(min));
                    }
                    if let Some(max) = condition.max_size {
                        clauses.push("emails.size < ?".to_owned());
                        bindings.push(JsValue::from(max));
                    }
                    if let Some(keyword) = &condition.has_keyword {
                        clauses.push("emails.keywords LIKE ?".to_owned());
                        bindings.push(JsValue::from(format!("%{keyword}%")));
                    }
                    if let Some(keyword) = &condition.not_keyword {
                        clauses.push("emails.keywords NOT LIKE ?".to_owned());
                        bindings.push(JsValue::from(format!("%{keyword}%")));
                    }
                    if let Some(subject) = &condition.subject {
                        clauses.push("emails.subject LIKE ?".to_owned());
                        bindings.push(JsValue::from(format!("%{subject}%")));
                    }
                    if let Some(from) = &condition.from {
                        clauses.push("emails.from LIKE ?".to_owned());
                        bindings.push(JsValue::from(format!("%{from}%")));
                    }
                    if let Some(to) = &condition.to {
                        clauses.push("emails.to LIKE ?".to_owned());
                        bindings.push(JsValue::from(format!("%{to}%")));
                    }
                    if let Some(text) = &condition.text {
                        clauses.push(
                            "(emails.subject LIKE ? OR emails.preview LIKE ?)".to_owned(),
                        );
                        bindings.push(JsValue::from(format!("%{text}%")));
                        bindings.push(JsValue::from(format!("%{text}%")));
                    }
                }
                FilterOpCo::FilterOperator(operator) => {
                    let join = match operator.operator {
                        requests::Operator::AND => " AND ",
                        requests::Operator::OR => " OR ",
                        requests::Operator::NOT => " AND NOT ",
                    };
                    let mut parts = Vec::new();
                    for condition in &operator.conditions {
                        let start = clauses.len();
                        add_filter(condition, bindings, clauses);
                        let part = clauses[start..].join(" AND ");
                        clauses.truncate(start);
                        parts.push(format!("({part})"));
                    }
                    if !parts.is_empty() {
                        clauses.push(parts.join(join));
                    }
                }
            }
        }

        let mut clauses = Vec::new();
        if let Some(filter) = &query.filter {
            add_filter(filter, &mut bindings, &mut clauses);
        }
        if !clauses.is_empty() {
            sql.push_str(" AND ");
            sql.push_str(&clauses.join(" AND "));
        }

        if let Some(sort) = &query.sort {
            if !sort.is_empty() {
                let comparator = &sort[0];
                let column = match comparator.property {
                    requests::ComparatorProperty::ReceivedAt => "emails.receivedAt",
                    requests::ComparatorProperty::Size => "emails.size",
                    requests::ComparatorProperty::From => "emails.from",
                    requests::ComparatorProperty::To => "emails.to",
                    requests::ComparatorProperty::Subject => "emails.subject",
                    requests::ComparatorProperty::SentAt => "emails.sentAt",
                    _ => "emails.receivedAt",
                };
                sql.push_str(&format!(
                    " ORDER BY {column} {}",
                    if comparator.is_ascending { "ASC" } else { "DESC" },
                ));
            }
        } else {
            sql.push_str(" ORDER BY emails.receivedAt DESC");
        }

        if let Some(limit) = query.limit {
            sql.push_str(&format!(" LIMIT {}", limit.min(500)));
        }
        if query.position > 0 {
            sql.push_str(&format!(" OFFSET {}", query.position));
        }

        let statement = self.db.prepare(sql).bind(&bindings)?;
        let result = statement.all().await?;
        let rows = result.results::<IdRow>()?;
        Ok(rows.into_iter().map(|row| row.id).collect())
    }
}

