-- Signatures with layout, links and logos (imported from Outlook), and a mailbox of their own.
--
-- `body` stays the plain-text form, used for the text part of a message and for anything that
-- cannot show HTML. `html` is empty for a plain signature.
ALTER TABLE signatures ADD COLUMN html TEXT NOT NULL DEFAULT '';

-- The mailbox this signature belongs to. Compose picks it whenever that mailbox is in From; NULL
-- means "any mailbox", where the default applies.
ALTER TABLE signatures ADD COLUMN account_id INTEGER REFERENCES accounts(id) ON DELETE SET NULL;
