INSERT OR REPLACE INTO accounts (id, hash, email, is_primary, can_read, can_write, can_delete)
VALUES ('a', 'ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb', 'test@example.com', 1, 1, 1, 1);
INSERT OR REPLACE INTO accounts (id, hash, email, is_primary, can_read, can_write, can_delete)
VALUES ('b', 'ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb', 'alias@example.com', 0, 1, 1, 1);

INSERT OR REPLACE INTO state (id, session, mailbox, email, thread, identity, email_submission, vacation_response)
VALUES ('ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb', 1, 1, 1, 1, 1, 1, 1);

DELETE FROM identities WHERE accountId = 'a' AND id != 'default-a';
UPDATE vacation_responses
SET isEnabled = FALSE, fromDate = NULL, toDate = NULL, subject = NULL, textBody = NULL, htmlBody = NULL
WHERE accountId = 'a';
DELETE FROM jmap_changes
WHERE apiHash = 'ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb';
DELETE FROM jmap_query_snapshots
WHERE apiHash = 'ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb';

INSERT OR REPLACE INTO mailboxes (
    id, accountId, name, parentId, roll, sortOrder, totalEmails, unreadEmails,
    totalThreads, unreadThreads, myRights, isSubscribed
) VALUES (
    'a1', 'a', 'Inbox', NULL, NULL, 1, 1, 1, 1, 1, 255, 1
);
INSERT OR REPLACE INTO mailboxes (
    id, accountId, name, parentId, roll, sortOrder, totalEmails, unreadEmails,
    totalThreads, unreadThreads, myRights, isSubscribed
) VALUES
    ('a2', 'a', 'Archive', NULL, NULL, 2, 2, 2, 2, 2, 255, 1),
    ('b1', 'b', 'Other account', NULL, NULL, 1, 1, 1, 1, 1, 255, 1);

INSERT OR REPLACE INTO emails (
    id, blobId, threadId, mailboxIds, keywords, size, receivedAt,
    messageId, inReplyTo, "references", sender, "from", "to", cc, bcc, replyTo,
    subject, sentAt, headers, bodyStructure, bodyValues, textBody, htmlBody, attachments,
    hasAttachment, preview
) VALUES (
    'email1', 'blob1', 'thread1', '{"a1":true}', '{"$seen":false}', 252,
    '2026-01-01T00:00:00Z', '["message1@example.com"]', NULL, NULL, NULL,
    '[{"name":"Bob","email":"bob@example.com"}]', '[{"name":null,"email":"test@example.com"}]',
    NULL, NULL, NULL,
    'Test message', '2026-01-01T00:00:00Z',
    '[{"name":"From","value":"Bob <bob@example.com>"},{"name":"To","value":"test@example.com"},{"name":"Subject","value":"Test message"},{"name":"Message-ID","value":"<message1@example.com>"},{"name":"Date","value":"Thu, 01 Jan 2026 00:00:00 +0000"},{"name":"X-Custom-Header","value":"custom-value"},{"name":"List-Unsubscribe","value":"<https://example.com/unsub>"}]',
    '{"partId":"part1","blobId":"blob1","size":6,"headers":[{"name":"Content-Type","value":"text/plain; charset=utf-8"}],"name":null,"type":"text/plain","charset":"utf-8","disposition":null,"cid":null,"language":null,"location":null,"subParts":null}',
    '{}',
    '[{"partId":"part1","blobId":"blob1","size":6,"headers":[],"name":null,"type":"text/plain","charset":"utf-8","disposition":null,"cid":null,"language":null,"location":null,"subParts":null}]',
    '[]', '[]', 0, 'Test preview'
);

INSERT OR REPLACE INTO emails (
    id, blobId, threadId, mailboxIds, keywords, size, receivedAt,
    messageId, inReplyTo, "references", sender, "from", "to", cc, bcc, replyTo,
    subject, sentAt, headers, bodyStructure, bodyValues, textBody, htmlBody, attachments,
    hasAttachment, preview
) VALUES
    (
        'email2', 'blob2', 'thread1', '{"a2":true}', '{"$seen":true,"$flagged":true}', 297,
        '2026-01-03T00:00:00Z', '["message2@example.com"]', NULL, NULL, NULL,
        '[{"name":"Alice","email":"alice@example.com"}]', NULL, NULL, NULL, NULL,
        'Thread newer', '2026-01-03T00:00:00Z',
        '[{"name":"From","value":"Alice <alice@example.com>"},{"name":"To","value":"test@example.com"},{"name":"Subject","value":"Thread newer"},{"name":"Message-ID","value":"<message2@example.com>"},{"name":"Date","value":"Sat, 03 Jan 2026 00:00:00 +0000"},{"name":"X-Test","value":"header-value"}]',
        '{"partId":"part1","blobId":"blob2","size":47,"headers":[{"name":"Content-Type","value":"text/plain; charset=utf-8"}],"name":null,"type":"text/plain","charset":"utf-8","disposition":null,"cid":null,"language":null,"location":null,"subParts":null}',
        '{}', '[]', '[]', '[]', 0,
        'Newer thread message'
    ),
    (
        'email3', 'blob3', 'thread2', '{"a2":true}', '{"$flagged":true}', 320,
        '2026-01-01T00:00:00Z', '["message3@example.com"]', NULL, NULL, NULL,
        '[{"name":"Carol","email":"carol@example.com"}]', NULL, NULL, NULL, NULL,
        'Second thread', '2026-01-01T00:00:00Z',
        '[{"name":"From","value":"Carol <carol@example.com>"},{"name":"To","value":"test@example.com"},{"name":"Subject","value":"Second thread"},{"name":"Message-ID","value":"<message3@example.com>"},{"name":"Date","value":"Thu, 01 Jan 2026 00:00:00 +0000"},{"name":"X-Test","value":"other-value"}]',
        '{"partId":"part1","blobId":"blob3","size":69,"headers":[{"name":"Content-Type","value":"text/plain; charset=utf-8"}],"name":null,"type":"text/plain","charset":"utf-8","disposition":null,"cid":null,"language":null,"location":null,"subParts":null}',
        '{"part1":{"value":"needle body","isEncodingProblem":false,"isTruncated":false}}',
        '[{"partId":"part1","blobId":"blob3","size":69,"headers":[],"name":null,"type":"text/plain","charset":"utf-8","disposition":null,"cid":null,"language":null,"location":null,"subParts":null}]',
        '[]', '[]', 1, 'Second preview'
    ),
    (
        'email4', 'blob4', 'thread1', '{"b1":true}', '{"$seen":true}', 303,
        '2026-01-04T00:00:00Z', '["message4@example.com"]', NULL, NULL, NULL,
        NULL, NULL, NULL, NULL, NULL, 'Other account message',
        '2026-01-04T00:00:00Z',
        '[{"name":"From","value":"dave@example.com"},{"name":"Subject","value":"Other account message"},{"name":"Message-ID","value":"<message4@example.com>"}]',
        '{"partId":"part1","blobId":"blob4","size":45,"headers":[{"name":"Content-Type","value":"text/plain; charset=utf-8"}],"name":null,"type":"text/plain","charset":"utf-8","disposition":null,"cid":null,"language":null,"location":null,"subParts":null}',
        '{}', '[]', '[]', '[]', 0, 'Other account preview'
    );

DELETE FROM email_mailbox
WHERE email_id IN ('email1', 'email2', 'email3', 'email4');

INSERT OR REPLACE INTO email_mailbox (email_id, mailbox_id, isSeen, isFlagged)
VALUES ('email1', 'a1', 0, 0);
INSERT OR REPLACE INTO email_mailbox (email_id, mailbox_id, isSeen, isFlagged)
VALUES
    ('email2', 'a2', 1, 1),
    ('email3', 'a2', 0, 1),
    ('email4', 'b1', 1, 0);