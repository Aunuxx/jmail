INSERT OR REPLACE INTO accounts (id, hash, email, is_primary, can_read, can_write, can_delete)
VALUES ('a', 'ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb', 'test@example.com', 1, 1, 1, 1);

INSERT OR REPLACE INTO state (id, session, mailbox, email, thread, identity, email_submission, vacation_response)
VALUES ('ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb', 1, 1, 1, 1, 1, 1, 1);

INSERT OR REPLACE INTO mailboxes (
    id, accountId, name, parentId, roll, sortOrder, totalEmails, unreadEmails,
    totalThreads, unreadThreads, myRights, isSubscribed
) VALUES (
    'a1', 'a', 'Inbox', NULL, NULL, 1, 1, 1, 1, 1, 255, 1
);

INSERT OR REPLACE INTO email_body_parts (
    partId, blobId, size, headers, name, type, charset, disposition, cid, language, location
) VALUES (
    'part1', 'blob1', 12, '[]', NULL, 'text/plain', 'utf-8', NULL, NULL, NULL, NULL
);

INSERT OR REPLACE INTO emails (
    id, blobId, threadId, mailboxIds, keywords, size, receivedAt,
    messageId, inReplyTo, "references", sender, "from", "to", cc, bcc, replyTo,
    subject, sentAt, bodyStructure, bodyValues, textBody, htmlBody, attachments,
    hasAttachment, preview
) VALUES (
    'email1', 'blob1', 'thread1', '{"a1":true}', '{"$seen":false}', 12,
    '2026-01-01T00:00:00Z', '["message1@example.com"]', NULL, NULL, NULL,
    NULL, NULL, NULL, NULL, NULL,
    'Test message', '2026-01-01T00:00:00Z', 'part1', '{}',
    '[{"partId":"part1","blobId":"blob1","size":12,"headers":[],"name":null,"type":"text/plain","charset":"utf-8","disposition":null,"cid":null,"language":null,"location":null,"subParts":null}]',
    '[]', '[]', 0, 'Test preview'
);

INSERT OR REPLACE INTO email_mailbox (email_id, mailbox_id, isSeen, isFlagged)
VALUES ('email1', 'a1', 0, 0);
