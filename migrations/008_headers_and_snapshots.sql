-- Store raw message headers on the Email row and let bodyStructure hold the
-- full MIME tree JSON instead of an email_body_parts reference.  The FK on
-- emails.bodyStructure required globally-unique part ids in email_body_parts,
-- which cannot express per-Email part ids ("1", "1.1", ...); the table is
-- recreated without that FK, following the pattern of migrations 004/005.
--
-- email_mailbox.email_id references emails(id) and D1 enforces FKs, so
-- DROP TABLE emails would fail on its implicit delete.  Stash the child rows,
-- swap the table, then restore them (same backup/restore pattern as 005).
CREATE TABLE email_mailbox_backup AS SELECT * FROM email_mailbox;
DELETE FROM email_mailbox;

CREATE TABLE emails_new (
    id TEXT PRIMARY KEY,
    blobId TEXT NOT NULL,
    threadId TEXT NOT NULL,
    mailboxIds TEXT NOT NULL,
    keywords TEXT NOT NULL,
    size INTEGER NOT NULL,
    receivedAt TEXT NOT NULL,
    -- MESSAGE
    messageId TEXT,
    inReplyTo TEXT,
    "references" TEXT,
    sender TEXT,
    "from" TEXT,
    "to" TEXT,
    cc TEXT,
    bcc TEXT,
    replyTo TEXT,
    subject TEXT,
    sentAt TEXT,
    headers TEXT NOT NULL DEFAULT '[]',
    -- STRUCTURE (bodyStructure holds the root EmailBodyPart JSON tree)
    bodyStructure TEXT NOT NULL,
    bodyValues TEXT NOT NULL,
    textBody TEXT NOT NULL,
    htmlBody TEXT NOT NULL,
    attachments TEXT NOT NULL,
    hasAttachment BOOLEAN NOT NULL,
    preview TEXT
);

INSERT INTO emails_new (
    id, blobId, threadId, mailboxIds, keywords, size, receivedAt,
    messageId, inReplyTo, "references", sender, "from", "to", cc, bcc, replyTo,
    subject, sentAt, bodyStructure, bodyValues, textBody, htmlBody, attachments,
    hasAttachment, preview
)
SELECT
    id, blobId, threadId, mailboxIds, keywords, size, receivedAt,
    messageId, inReplyTo, "references", sender, "from", "to", cc, bcc, replyTo,
    subject, sentAt, bodyStructure, bodyValues, textBody, htmlBody, attachments,
    hasAttachment, preview
FROM emails;

DROP TABLE emails;
ALTER TABLE emails_new RENAME TO emails;

INSERT INTO email_mailbox SELECT * FROM email_mailbox_backup;
DROP TABLE email_mailbox_backup;

-- Query snapshots remember the filter/sort arguments so Email/queryChanges,
-- Mailbox/queryChanges, and EmailSubmission/queryChanges can re-run the
-- remembered query and diff the result ids.
ALTER TABLE jmap_query_snapshots ADD COLUMN queryArgs TEXT;