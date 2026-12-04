//! Settings › AI assistants: the config to paste into Claude, and the ChatGPT switch.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { openApp, calls } from './harness.mjs';

const OFF = { exe: 'C:\\Program Files\\Signet\\Signet.exe', http_on: false, port: 8765, path: null };
const ON = { ...OFF, http_on: true, path: '/mcp/abc123' };

test('Settings shows the MCP config for Claude and turns ChatGPT access on', async () => {
  const { page, close, errors } = await openApp({
    answers: {
      ai_access: OFF,
      set_ai_http: ON,
      account_settings: { display_name: 'Sales', signature: '', poll_minutes: 5, leave_on_server: true },
    },
  });
  try {
    await page.click('.rtab[data-tab="tools"]');
    await page.click('#btn-settings');
    await page.waitForSelector('#settings-dialog[open]');

    const config = JSON.parse(await page.textContent('#ai-config'));
    assert.deepEqual(config.mcpServers.signet, { command: OFF.exe, args: ['mcp'] });
    assert.equal(await page.isVisible('#ai-http-details'), false);

    await page.check('#ai-http');
    await page.waitForSelector('#ai-http-details', { state: 'visible' });
    assert.deepEqual((await calls(page, 'set_ai_http')).at(-1).args, { on: true });
    assert.equal(await page.textContent('#ai-path'), '/mcp/abc123');
    assert.match(await page.textContent('#ai-tunnel'), /127\.0\.0\.1:8765/);
    assert.deepEqual(errors, []);
  } finally {
    await close();
  }
});

test('if the server cannot start, the switch goes back off and says why', async () => {
  const { page, close } = await openApp({
    answers: {
      ai_access: OFF,
      set_ai_http: { __throw: 'Port 8765 is taken by another program.' },
      account_settings: { display_name: 'Sales', signature: '', poll_minutes: 5 },
    },
  });
  try {
    await page.click('.rtab[data-tab="tools"]');
    await page.click('#btn-settings');
    await page.waitForSelector('#settings-dialog[open]');
    await page.click('#ai-http');
    await page.waitForFunction(() => document.getElementById('ai-status').textContent.includes('8765'));
    assert.equal(await page.isChecked('#ai-http'), false);
  } finally {
    await close();
  }
});
