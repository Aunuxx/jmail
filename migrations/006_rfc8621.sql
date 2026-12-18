ALTER TABLE email_body_parts ADD COLUMN parentPartId TEXT;
ALTER TABLE email_body_parts ADD COLUMN partOrder INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS email_body_parts_parent
    ON email_body_parts(parentPartId, partOrder);

CREATE TABLE IF NOT EXISTS identities (
    id TEXT PRIMARY KEY,
    accountId TEXT NOT NULL,
    name TEXT NOT NULL DEFAULT '',
    email TEXT NOT NULL,
    replyTo TEXT,
    bcc TEXT,
    textSignature TEXT NOT NULL DEFAULT '',
    htmlSignature TEXT NOT NULL DEFAULT '',
    mayDelete BOOLEAN NOT NULL DEFAULT TRUE,
    FOREIGN KEY (accountId) REFERENCES accounts(id)
);

CREATE INDEX IF NOT EXISTS identities_account ON identities(accountId);

CREATE TABLE IF NOT EXISTS vacation_responses (
    accountId TEXT PRIMARY KEY,
    isEnabled BOOLEAN NOT NULL DEFAULT FALSE,
    fromDate TEXT,
    toDate TEXT,
    subject TEXT,
    textBody TEXT,
    htmlBody TEXT,
    FOREIGN KEY (accountId) REFERENCES accounts(id)
);

CREATE TABLE IF NOT EXISTS email_submissions (
    id TEXT PRIMARY KEY,
    accountId TEXT NOT NULL,
    identityId TEXT NOT NULL,
    emailId TEXT NOT NULL,
    threadId TEXT NOT NULL,
    envelope TEXT,
    sendAt TEXT NOT NULL,
    undoStatus TEXT NOT NULL,
    deliveryStatus TEXT,
    dsnBlobIds TEXT NOT NULL DEFAULT '[]',
    mdnBlobIds TEXT NOT NULL DEFAULT '[]',
    FOREIGN KEY (accountId) REFERENCES accounts(id)
);

CREATE INDEX IF NOT EXISTS email_submissions_account ON email_submissions(accountId, sendAt);
CREATE INDEX IF NOT EXISTS email_submissions_email ON email_submissions(emailId);

CREATE TABLE IF NOT EXISTS jmap_changes (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT,
    apiHash TEXT NOT NULL,
    accountId TEXT NOT NULL,
    objectType TEXT NOT NULL,
    state INTEGER NOT NULL,
    objectId TEXT NOT NULL,
    changeType TEXT NOT NULL CHECK(changeType IN ('created', 'updated', 'destroyed')),
    updatedProperties TEXT,
    createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS jmap_changes_lookup
    ON jmap_changes(apiHash, accountId, objectType, state);

CREATE TABLE IF NOT EXISTS jmap_query_snapshots (
    id TEXT PRIMARY KEY,
    apiHash TEXT NOT NULL,
    accountId TEXT NOT NULL,
    objectType TEXT NOT NULL,
    queryHash TEXT NOT NULL,
    state INTEGER NOT NULL,
    ids TEXT NOT NULL,
    createdAt TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE INDEX IF NOT EXISTS jmap_query_snapshots_lookup
    ON jmap_query_snapshots(apiHash, accountId, objectType, queryHash, state);

CREATE TABLE IF NOT EXISTS jmap_id_sequence (
    id INTEGER PRIMARY KEY AUTOINCREMENT
);

