DROP TABLE IF EXISTS email_mailbox;
CREATE TABLE mailboxes_backup AS SELECT * FROM mailboxes;
DROP TABLE IF EXISTS mailboxes;

CREATE TABLE accounts_new (
    id TEXT PRIMARY KEY,
    hash TEXT,
    email TEXT NOT NULL UNIQUE,
    is_primary BOOLEAN NOT NULL DEFAULT FALSE,
    can_read BOOLEAN NOT NULL DEFAULT FALSE,
    can_write BOOLEAN NOT NULL DEFAULT FALSE,
    can_delete BOOLEAN NOT NULL DEFAULT FALSE
);

INSERT OR IGNORE INTO accounts_new (id, hash, email, is_primary, can_read, can_write, can_delete)
SELECT id, MIN(hash), email,
       MAX(CAST(is_primary AS INTEGER)),
       MAX(CAST(can_read AS INTEGER)),
       MAX(CAST(can_write AS INTEGER)),
       MAX(CAST(can_delete AS INTEGER))
FROM accounts
GROUP BY id, email;

DROP TABLE accounts;
ALTER TABLE accounts_new RENAME TO accounts;

CREATE TABLE mailboxes (
    id TEXT PRIMARY KEY,
    accountId TEXT NOT NULL,
    name TEXT NOT NULL,
    parentId TEXT,
    roll TEXT,
    sortOrder INTEGER NOT NULL DEFAULT 0,
    totalEmails INTEGER NOT NULL DEFAULT 0,
    unreadEmails INTEGER NOT NULL DEFAULT 0,
    totalThreads INTEGER NOT NULL DEFAULT 0,
    unreadThreads INTEGER NOT NULL DEFAULT 0,
    myRights INTEGER NOT NULL DEFAULT 0,
    isSubscribed BOOLEAN NOT NULL DEFAULT FALSE,
    FOREIGN KEY (accountId) REFERENCES accounts(id)
);

INSERT OR IGNORE INTO mailboxes (
    id, accountId, name, parentId, roll, sortOrder, totalEmails, unreadEmails,
    totalThreads, unreadThreads, myRights, isSubscribed
)
SELECT id, accountId, name, parentId, roll, sortOrder, totalEmails, unreadEmails,
       totalThreads, unreadThreads, myRights, isSubscribed
FROM mailboxes_backup;

DROP TABLE mailboxes_backup;

CREATE TABLE email_mailbox (
    email_id TEXT NOT NULL,
    mailbox_id TEXT NOT NULL,
    isSeen BOOLEAN NOT NULL DEFAULT FALSE,
    isFlagged BOOLEAN NOT NULL DEFAULT FALSE,
    PRIMARY KEY (email_id, mailbox_id),
    FOREIGN KEY (email_id) REFERENCES emails(id),
    FOREIGN KEY (mailbox_id) REFERENCES mailboxes(id)
);
