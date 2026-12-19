-- Provisions a usable account: full permissions, standard mailboxes, and a state row.
--
-- Mailbox ids are deliberately not of the form M<number>: D1Store::new_id("M") draws from
-- jmap_id_sequence, which starts at 1, so M1 would collide with the first generated mailbox.
INSERT OR IGNORE INTO accounts (id, hash, email, is_primary, can_read, can_write, can_delete)
VALUES ('frin', '9fd34b5a663bc7e9bdf9af253d3eddc7f92b375fd1ab86588ed8c6c423d0d942', 'frin@kiwifrin.com', 1, 1, 1, 1);

INSERT OR IGNORE INTO mailboxes (id, accountId, name, roll, sortOrder, myRights, isSubscribed)
VALUES
    ('M-inbox',   'frin', 'Inbox',   'inbox',   0, 511, 1),
    ('M-archive', 'frin', 'Archive', 'archive', 1, 511, 1),
    ('M-drafts',  'frin', 'Drafts',  'drafts',  2, 511, 1),
    ('M-sent',    'frin', 'Sent',    'sent',    3, 511, 1),
    ('M-trash',   'frin', 'Trash',   'trash',   4, 511, 1),
    ('M-junk',    'frin', 'Junk',    'junk',    5, 511, 1);

INSERT OR IGNORE INTO state (id)
VALUES ('9fd34b5a663bc7e9bdf9af253d3eddc7f92b375fd1ab86588ed8c6c423d0d942');