#!/usr/bin/env bun
import assert from 'node:assert/strict';
import * as path from 'node:path';
import { createReporter, launchBrowser, navigateTo, openPage, runCli } from './lib/pw.ts';

type EditorWindow = Window & {
  TiptapEditor: { _instances: Map<HTMLElement, { getMarkdown(): string }> };
};
const base = process.env.ADMIN_BASE!;
const artifacts = process.env.REGRESSION_ARTIFACT_DIR!;

async function main() {
  const browser = await launchBrowser();
  const { report, pass, write } = createReporter(path.join(artifacts, 'slash-menu.json'));
  const { page } = await openPage(browser, {
    base,
    adminSession: process.env.ADMIN_SESSION!,
    defaultTimeout: 30000,
  });
  page.on('pageerror', (e) => report.errors.push(e.message));
  const modal = page.locator('.tiptap-runnable-modal');
  const getMd = () =>
    page.evaluate(() =>
      (window as unknown as EditorWindow).TiptapEditor._instances
        .get(document.getElementById('tiptap-editor')!)!
        .getMarkdown(),
    );

  try {
    await page.goto(`${base}/admin/write/1`);
    const editor = page.locator('#tiptap-editor .ProseMirror');
    await editor.waitFor();
    await editor.fill('');
    await editor.pressSequentially('/runnable');
    await page.locator('.slash-command-item').filter({ hasText: '可运行代码块' }).waitFor();
    await page.keyboard.press('Enter');
    await modal.waitFor();
    await page.waitForTimeout(100);
    assert(await modal.isVisible());
    pass('slash search and Enter open the actual modal without immediately submitting it');

    await page.locator('#runnable-timeout').fill('7');
    await modal.getByRole('button', { name: '插入', exact: true }).click();
    await modal.waitFor({ state: 'detached' });
    assert((await getMd()).includes('python runnable {"timeout_secs":7'));
    pass('inserting a runnable block serializes the configured timeout');

    const edit = page.getByTitle('点击修改语言与运行配置');
    await edit.click();
    await modal.waitFor();
    assert.equal(await page.locator('#runnable-timeout').inputValue(), '7');
    await page.locator('#runnable-timeout').fill('9');
    await modal.getByRole('button', { name: '保存', exact: true }).click();
    assert((await getMd()).includes('"timeout_secs":9'));
    pass('editing the block changes its existing runnable configuration');

    for (let i = 0; i < 4; i++) {
      await edit.click();
      await modal.waitFor();
      await page.evaluate(
        () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))),
      );
      assert(
        await modal.evaluate((el) => el.contains(document.activeElement)),
        'reopening retains keyboard focus inside the modal',
      );
      await page.keyboard.press('Escape');
      await modal.waitFor({ state: 'detached' });
    }
    pass('repeated opening and Escape leave no modal overlays');

    await edit.click();
    await modal.waitFor();
    await page.screenshot({
      path: path.join(artifacts, 'runnable-modal-light.png'),
      fullPage: true,
    });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' });
    await page.screenshot({
      path: path.join(artifacts, 'runnable-modal-mobile-dark.png'),
      fullPage: true,
    });

    const native = await page.locator('html[data-page-ready="true"]').count();
    if (native) {
      await page.evaluate(() => {
        sessionStorage.removeItem('slash-editor-cleanup');
        window.addEventListener(
          'pagehide',
          () => {
            const editor = (window as unknown as EditorWindow).TiptapEditor;
            sessionStorage.setItem('slash-editor-cleanup', String(editor._instances.size));
          },
          { once: true },
        );
      });
    }
    page.once('dialog', (d) => d.accept());
    await navigateTo(page, '/admin/posts');
    await page.waitForURL('**/admin/posts');
    await modal.waitFor({ state: 'detached' });
    if (native) {
      assert.equal(await page.evaluate(() => sessionStorage.getItem('slash-editor-cleanup')), '0');
    } else {
      await page.waitForFunction(
        () => (window as unknown as EditorWindow).TiptapEditor._instances.size === 0,
      );
    }
    await page.keyboard.press('Escape');
    assert.deepEqual(report.errors, []);
    pass('unmounting the editor closes its modal and leaves no late keyboard callback');
  } finally {
    write();
    await browser.close();
  }
}

runCli(main);
