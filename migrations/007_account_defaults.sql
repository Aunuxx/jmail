INSERT OR IGNORE INTO identities (id, accountId, email, mayDelete)
SELECT 'default-' || id, id, email, FALSE FROM accounts;

INSERT OR IGNORE INTO vacation_responses (accountId)
SELECT id FROM accounts;

CREATE TRIGGER IF NOT EXISTS accounts_rfc8621_defaults
AFTER INSERT ON accounts
BEGIN
    INSERT OR IGNORE INTO identities (id, accountId, email, mayDelete)
    VALUES ('default-' || NEW.id, NEW.id, NEW.email, FALSE);
    INSERT OR IGNORE INTO vacation_responses (accountId)
    VALUES (NEW.id);
END;
