DROP TABLE IF EXISTS email_mailbox;

CREATE TABLE email_mailbox (
    email_id TEXT NOT NULL,
    mailbox_id TEXT NOT NULL,
    isSeen BOOLEAN NOT NULL DEFAULT FALSE,
    isFlagged BOOLEAN NOT NULL DEFAULT FALSE,
    PRIMARY KEY (email_id, mailbox_id),
    FOREIGN KEY (email_id) REFERENCES emails(id),
    FOREIGN KEY (mailbox_id) REFERENCES mailboxes(id)
);
