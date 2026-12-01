//! All Inboxes, rows that say which mailbox, and signatures chosen by From.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { openApp, calls, FIXTURE } from './harness.mjs';

const account = (id, email, display_name) => ({
  ...FIXTURE.accounts[0],
  id,
  email,
  display_name,
});

const TWO = {
  ...FIXTURE,
  accounts: [account(1, 'sales@usr.example', 'Sales'), account(2, 'procurement@usr.example', 'Procurement')],
  folders: [
    ...FIXTURE.folders,
    { id: 20, account_id: 2, kind: 'inbox', name: 'Inbox', unread: 3, total: 5 },
  ],
  messages: [
    { ...FIXTURE.messages[0], account_id: 2, folder_id: 20 },
    { ...FIXTURE.messages[1], has_attachments: false },
  ],
};

const SIGS = [
  { id: 1, name: 'Sales', body: 'Sales Team', html: '', is_default: true, sort_order: 0, account_id: 1 },
  {
    id: 2,
    name: 'Procurement',
    body: 'Murshida Mahamood\nProcurement Manager',
    html: '<p style="margin:0"><b>Murshida Mahamood</b></p><p style="margin:0">Procurement Manager</p><img src="data:image/png;base64,iVBORw0KGgo=">',
    is_default: false,
    sort_order: 0,
    account_id: 2,
  },
];

test('All Inboxes lists every mailbox inbox together and names the mailbox on each row', async () => {
  const { page, close, errors } = await openApp({ fixture: TWO });
  try {
    await page.click('.views .folder:has-text("All Inboxes")');
    await page.waitForTimeout(100);
    const q = (await calls(page, 'list_messages')).at(-1).args.query;
    assert.equal(q.folder_kind, 'inbox');
    assert.equal(q.account_id, null);
    assert.equal(q.folder_id, null);
    assert.deepEqual(await page.$$eval('.msg .mailbox-tag', (t) => t.map((x) => x.textContent)), [
      'Procurement',
      'Sales',
    ]);
    // Unread across both inboxes: 1 in Sales, 3 in Procurement.
    assert.equal(await page.textContent('[data-count="all"]'), '4');
    // Clean rows: no preview line, and the attachment mark only where there is one.
    assert.equal(await page.$$eval('.msg .preview', (p) => p.length), 0);
    assert.equal(await page.$$eval('.msg .badge-ic', (b) => b.length), 1);
    assert.deepEqual(errors, []);
  } finally {
    await close();
  }
});

test('one mailbox folder does not repeat its own name on every row', async () => {
  const { page, close } = await openApp({ fixture: TWO });
  try {
    await page.click('.account-group .folder:has-text("Inbox")');
    await page.waitForTimeout(100);
    assert.equal(await page.$$eval('.msg .mailbox-tag', (t) => t.length), 0);
  } finally {
    await close();
  }
});

async function compose(page) {
  await page.click('#btn-compose');
  await page.waitForSelector('#compose-body', { state: 'visible' });
  await page.waitForTimeout(100);
}

const sigText = (page) =>
  page.$eval('#compose-body .signet-signature', (s) => s.innerText).catch(() => '');

test('the signature follows the From mailbox, with its Outlook layout and logo', async () => {
  const { page, close } = await openApp({ fixture: TWO, answers: { list_signatures: SIGS } });
  try {
    await compose(page);
    assert.match(await sigText(page), /Sales Team/);

    await page.selectOption('#compose-from', '2');
    await page.waitForTimeout(50);
    const text = await sigText(page);
    assert.match(text, /Murshida Mahamood\s+Procurement Manager/);
    assert.doesNotMatch(text, /Sales Team/, 'the old signature stayed');
    assert.equal(await page.$$eval('#compose-body .signet-signature img', (i) => i.length), 1);
    assert.equal(await page.$$eval('#compose-body .signet-signature', (s) => s.length), 1);
  } finally {
    await close();
  }
});

test('a signature picked by hand stays when From changes', async () => {
  const { page, close } = await openApp({ fixture: TWO, answers: { list_signatures: SIGS } });
  try {
    await compose(page);
    await page.selectOption('#compose-signature', '2');
    await page.selectOption('#compose-from', '2');
    await page.selectOption('#compose-from', '1');
    await page.waitForTimeout(50);
    assert.match(await sigText(page), /Murshida Mahamood/);
  } finally {
    await close();
  }
});

test('a reply starts with the signature of the mailbox the message arrived at, above the quote', async () => {
  const fixture = { ...TWO, message: { ...TWO.message, account_id: 2 } };
  const { page, close } = await openApp({
    fixture,
    answers: {
      list_signatures: SIGS,
      reply_draft: { ...(await import('./harness.mjs')).bridge().reply_draft, account_id: 2 },
    },
  });
  try {
    await page.click('.msg');
    await page.waitForSelector('[data-act="reply"]');
    await page.click('[data-act="reply"]');
    await page.waitForSelector('#compose-body', { state: 'visible' });
    await page.waitForTimeout(100);
    assert.equal(await page.$eval('#compose-from', (s) => s.value), '2');
    assert.match(await sigText(page), /Procurement Manager/);
    const order = await page.$eval('#compose-body', (b) => {
      const sig = b.querySelector('.signet-signature');
      const quote = b.querySelector('.signet-quote');
      return sig.compareDocumentPosition(quote) & Node.DOCUMENT_POSITION_FOLLOWING;
    });
    assert.ok(order, 'the signature is not above the quoted history');
  } finally {
    await close();
  }
});
