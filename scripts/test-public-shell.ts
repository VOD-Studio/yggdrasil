#!/usr/bin/env bun
import assert from 'node:assert/strict';
import { join } from 'node:path';
import type { Page } from 'playwright';
import { launchBrowser, waitHydrated, waitPageReady, waitSettled, withPage } from './lib/pw.ts';
import { runPsqlSync } from './lib/test-env.ts';

const base = process.env.ADMIN_BASE;
const artifacts = process.env.REGRESSION_ARTIFACT_DIR;
const native = process.env.REGRESSION_PUBLIC_NATIVE === '1';
assert(base && artifacts, '请通过 scripts/regression.ts public-shell 启动隔离站点');

const wakerRunnerSource = [
  'crystal = 14_318_180',
  'slots = 65',
  'refresh = [i for i in range(slots) if (95 + i) % 10 == 9 and ((95 + i) // 10) & 4]',
  'line_ticks = slots * 14',
  "print('refresh slots:', refresh)",
  "print('master ticks per line:', line_ticks)",
  "print('CPU accesses per line:', slots - len(refresh))",
  "print(f'effective CPU rate: {crystal / line_ticks * (slots - len(refresh)):.2f} Hz')",
  "print(f'normal frame rate: {crystal / line_ticks / 262:.5f} Hz')",
  'print("done")',
].join('\n');
const escHtml = (value: string) =>
  value
    .replaceAll('&', '&amp;')
    .replaceAll('"', '&quot;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll("'", '&#x27;');
const wakerHtml = `<p>正文段落用于校验移动端代码块对齐。</p>
<pre><code class="language-bash">work=$(mktemp -d)
nvim --headless -i NONE -n --startuptime "$work/lua.log" --cmd "$quit" "$work/sample.lua"</code></pre>
<ol><li><p>列表内嵌代码块：</p><pre><code class="language-kotlin">class LunarCache(private val maxSize: Int = 256, private val loadFactor: Float = 0.75f) {
    private val mutex = Mutex()
}</code></pre>
<ul><li>嵌套列表：<pre><code>let n = 1;</code></pre></li>
<li><input type="checkbox" disabled>任务列表：<pre><code>done()</code></pre></li>
<li><pre><code>print(1)</code></pre></li></ul></li></ol>
<pre data-runnable="true" data-lang="python" data-overrides="" data-source="${escHtml(wakerRunnerSource)}"><code class="language-python">${escHtml(wakerRunnerSource)}</code></pre>`;
const sqlLiteral = (value: string) => `'${value.replaceAll("'", "''")}'`;

runPsqlSync(
  'ygg_browser_test',
  `
  INSERT INTO posts(author_id,title,slug,summary,content_md,content_html,status,published_at)
  VALUES (1,'读懂 Rust Waker','shell-waker','怎么通知 Rust 执行器','正文中的 Rust 片段',${sqlLiteral(wakerHtml)},'published','2026-01-03'),
         (1,'阅读笔记','shell-older','旧文章',
          repeat('这里是文章开头。', 30) || E'\\n\\n    const scene = new THREE.Scene();\\n    const pattern = "%_.*";\\n',
          '<p>正文</p>','published','2024-01-03');
  INSERT INTO tags(name) VALUES ('Rust'),('读书');
  INSERT INTO post_tags(post_id,tag_id)
  SELECT p.id, t.id FROM posts p JOIN tags t ON t.name = 'Rust' WHERE p.slug = 'shell-waker'
  UNION ALL
  SELECT p.id, t.id FROM posts p JOIN tags t ON t.name = '读书' WHERE p.slug IN ('shell-waker','shell-older');
  INSERT INTO settings(key,value) VALUES ('site_github_url','https://github.com/yggdrasil-fixture')
  ON CONFLICT(key) DO UPDATE SET value = EXCLUDED.value;
  `,
);

async function ready(page: Page) {
  if (native) {
    await page.locator('html[data-page-ready="true"]').waitFor({ state: 'attached' });
  } else {
    await waitHydrated(page);
  }
}

async function waitForDocumentNavigation(page: Page, url: string) {
  await page.waitForURL(url);
  await ready(page);
  await waitSettled(page);
}

async function screenshot(page: Page, name: string) {
  await page.mouse.move(0, 0);
  return page.screenshot({
    path: join(artifacts!, `${name}.png`),
    animations: 'disabled',
    fullPage: true,
  });
}

async function checkThemeHandoff(page: Page) {
  // 等页面稳定后再看最终位置会漏掉首屏滑入，记录接管期间实际启动的过渡。
  const state = await page.locator('.site-header .theme-seg').evaluate((group) => {
    const active = group.querySelector('[aria-checked="true"]')!;
    const thumb = group.querySelector('.segmented-thumb')!;
    const target = active.getBoundingClientRect();
    const rect = thumb.getBoundingClientRect();
    return {
      mode: active.getAttribute('data-theme-choice'),
      aligned:
        rect.x === target.x &&
        rect.y === target.y &&
        rect.width === target.width &&
        rect.height === target.height,
      opacity: getComputedStyle(thumb).opacity,
      motion: performance
        .getEntriesByName('theme-motion')
        .map((entry) => (entry as PerformanceMark).detail),
    };
  });
  assert.deepEqual(state, { mode: 'system', aligned: true, opacity: '1', motion: [] }, page.url());
}

async function checkStickerPicker(browser: Awaited<ReturnType<typeof launchBrowser>>) {
  const url = `${base}/post/shell-older`;
  const prefix = '/images/stickers/';
  for (const mobile of [true, false]) {
    await withPage(
      browser,
      {
        viewport: mobile ? { width: 390, height: 844 } : { width: 1440, height: 1000 },
        colorScheme: mobile ? 'dark' : 'light',
        reducedMotion: mobile ? 'reduce' : 'no-preference',
        hasTouch: mobile,
        isMobile: mobile,
      },
      async ({ page }) => {
        const requests: string[] = [];
        const errors: Error[] = [];
        page.on('pageerror', (error) => errors.push(error));
        page.on('request', (request) => {
          const path = new URL(request.url()).pathname;
          if (path.startsWith(prefix)) requests.push(path);
        });
        if (mobile) {
          await page.route(
            '**/images/stickers/manifest.json*',
            (route) => route.fulfill({ status: 503 }),
            {
              times: 1,
            },
          );
        }
        await page.goto(url);
        await ready(page);
        const form = page.getByRole('form', { name: '发表评论' });
        const trigger = form.getByRole('button', { name: '插入表情' });
        const editor = form.getByRole('textbox', { name: '评论内容' });
        // 先点击聚焦并等 ProseMirror 同步 fill，再左移一格；直接程控聚焦后 200ms 内按 Home
        // 落到文档起点会命中 ProseMirror 的焦点选区保护，把光标重置回末尾。
        await editor.click();
        await editor.fill('前后');
        await editor.locator('.is-editor-empty').waitFor({ state: 'detached' });
        await editor.press('ArrowLeft');
        assert.equal(
          await editor.evaluate(
            () =>
              new Promise<number | undefined>((resolve) =>
                requestAnimationFrame(() => resolve(getSelection()?.anchorOffset)),
              ),
          ),
          1,
          '光标在前后之间',
        );
        assert.equal(requests.length, 0, '打开前不请求表情清单或素材');
        await trigger.click();
        const panel = form.locator('[data-comment-sticker-picker]:popover-open');
        if (mobile) await panel.getByRole('button', { name: '重新加载' }).click();
        const neko = panel.getByRole('tab', { name: 'Neko' });
        const moon = panel.getByRole('tab', { name: '月薪喵一' });
        await neko.waitFor();
        await panel.locator('.comment-sticker-cell[data-ready]').first().waitFor();
        assert.equal(await panel.evaluate((node) => node.classList.contains('sheet')), mobile);
        assert(requests.includes(`${prefix}manifest.json`));
        assert(requests.some((path) => path.startsWith(`${prefix}neko-emotes-hd/`)));
        assert(
          !requests.some((path) => path.includes('yuexinmiao-1/') || path.endsWith('/090.webp')),
        );
        assert(requests.filter((path) => path.includes('neko-emotes-hd/')).length <= 36);
        await panel.screenshot({
          path: join(artifacts!, `stickers-${mobile ? 'mobile' : 'desktop'}.png`),
          animations: 'disabled',
        });
        if (mobile) {
          assert((await trigger.boundingBox())!.height >= 44);
          await panel.getByRole('button', { name: '向下拖动或点按关闭' }).click();
          await panel.waitFor({ state: 'hidden' });
          await trigger.click();
        } else {
          await neko.press('Tab');
          await panel.getByRole('button', { name: 'Neko 001' }).press('End');
          await page.waitForFunction(
            () => !!document.querySelector('button[aria-label="Neko 090"][data-ready]'),
          );
          await page.keyboard.press('Escape');
          await panel.waitFor({ state: 'hidden' });
          assert.equal(await trigger.evaluate((node) => document.activeElement === node), true);
          await trigger.click();
        }
        await neko.press('ArrowRight');
        assert.equal(await moon.getAttribute('aria-selected'), 'true');
        await panel.getByRole('button', { name: '月薪喵一 001' }).click();
        const sticker = editor.locator('img[data-comment-sticker]');
        await sticker.waitFor();
        assert.equal(await editor.textContent(), '前后');
        assert.equal(
          await sticker.evaluate((img) => img.previousSibling?.textContent),
          '前',
          await editor.innerHTML(),
        );
        assert(!requests.some((path) => path.endsWith('.motion.webp')));
        assert.equal(
          requests.filter((path) => path.endsWith('manifest.json')).length,
          mobile ? 2 : 1,
        );
        if (mobile) {
          await editor.press('Control+z');
          await sticker.waitFor({ state: 'detached' });
          return;
        }

        await form.getByRole('textbox', { name: '昵称（必填）' }).fill('表情回归读者');
        await form
          .getByRole('textbox', { name: '邮箱（必填，不公开）' })
          .fill('stickers@example.invalid');
        const creating = page.waitForResponse((response) =>
          response.url().endsWith('/api/create_comment'),
        );
        await form.getByRole('button', { name: '发表', exact: true }).click();
        const created = await (await creating).json();
        assert.equal(created.success, true);
        const pending = page.locator('.comment.is-pending');
        await pending.locator('img[data-comment-sticker]').waitFor();
        const approval = await fetch(`${base}/api/batch_update_comment_status`, {
          method: 'POST',
          headers: {
            'Content-Type': 'application/json',
            Origin: base!,
            Cookie: 'session=regression-admin',
          },
          body: JSON.stringify({ ids: [created.comment_id], status: 'approved' }),
        });
        assert.equal((await approval.json()).success, true);
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.reload();
        await ready(page);
        await page.addStyleTag({ content: '[data-comment-list] { padding-top: 1600px; }' });
        await trigger.scrollIntoViewIfNeeded();
        const approved = page.locator('.comment:not(.is-pending) img[data-sticker-motion]');
        await approved.waitFor({ state: 'attached' });
        await page.emulateMedia({ reducedMotion: 'no-preference' });
        assert.equal(
          await approved.evaluate((image) => image.getBoundingClientRect().top > innerHeight),
          true,
        );
        assert.equal(await approved.getAttribute('src'), `${prefix}yuexinmiao-1/001.webp`);
        assert(!requests.some((path) => path.endsWith('.motion.webp')));
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await approved.scrollIntoViewIfNeeded();
        assert.equal(await approved.getAttribute('src'), `${prefix}yuexinmiao-1/001.webp`);
        assert(!requests.some((path) => path.endsWith('.motion.webp')));
        const motion = page.waitForResponse((response) =>
          response.url().endsWith('/001.motion.webp'),
        );
        await page.emulateMedia({ reducedMotion: 'no-preference' });
        assert.equal((await motion).status(), 200);
        await approved.click();
        assert.equal(await page.locator('.lightbox-overlay:visible').count(), 0);
        const replyButton = page.getByRole('button', { name: '回复 表情回归读者 的评论' });
        await replyButton.click();
        const reply = page.getByRole('form', { name: '回复评论' });
        const replyEditor = reply.getByRole('textbox', { name: '评论内容' });
        const replySticker = replyEditor.locator('img[data-comment-sticker]');
        await reply.getByRole('button', { name: '插入表情' }).click();
        await reply.getByRole('button', { name: 'Neko 001' }).click();
        await replySticker.waitFor();
        await reply.getByRole('button', { name: '取消' }).click();
        await replyButton.click();
        await replySticker.waitFor();
        await reply.getByRole('button', { name: '回复', exact: true }).click();
        await page.locator('.comment.is-child.is-pending img[data-comment-sticker]').waitFor();
        assert.deepEqual(errors, []);
      },
    );
  }
  console.log('PASS 评论表情桌面与手机布局、光标、懒加载、待审和公开动图');
}

async function checkMobileNavTap(browser: Awaited<ReturnType<typeof launchBrowser>>) {
  for (const [colorScheme, reducedMotion] of [
    ['light', 'no-preference'],
    ['dark', 'reduce'],
  ] as const) {
    await withPage(
      browser,
      {
        viewport: { width: 390, height: 844 },
        colorScheme,
        hasTouch: true,
        isMobile: true,
        reducedMotion,
      },
      async ({ page }) => {
        const errors: string[] = [];
        page.on('pageerror', (error) => errors.push(`${page.url()}: ${error.message}`));

        // 首页「最新一篇」整卡链接位于导航抽屉下方：触摸点按抽屉内链接必须正常跳转，不能点穿进文章。
        await page.goto(`${base}/`);
        await ready(page);
        await page.getByRole('button', { name: '打开导航' }).tap();
        const drawer = page.getByRole('dialog', { name: '导航' });
        await drawer.waitFor();
        await drawer.getByRole('link', { name: '归档' }).tap();
        await waitForDocumentNavigation(page, `${base}/archives`);

        // 前进后退后抽屉仍可继续触摸导航。
        await page.goBack();
        await waitForDocumentNavigation(page, `${base}/`);
        await page.goForward();
        await waitForDocumentNavigation(page, `${base}/archives`);

        await page.getByRole('button', { name: '打开导航' }).tap();
        await drawer.waitFor();
        await drawer.getByRole('link', { name: '关于' }).tap();
        await waitForDocumentNavigation(page, `${base}/about`);

        // 底部链接下方通常不是链接：同样不能在触摸合成 click 前退出命中测试。
        await page.getByRole('button', { name: '打开导航' }).tap();
        await drawer.waitFor();
        await drawer.getByRole('link', { name: '更新日志' }).tap();
        await waitForDocumentNavigation(page, `${base}/changelog`);

        // 键盘 Enter 激活抽屉链接同样收起抽屉并跳转。
        await page.getByRole('button', { name: '打开导航' }).tap();
        await drawer.waitFor();
        const homeLink = drawer.getByRole('link', { name: '首页' });
        await homeLink.focus();
        await homeLink.press('Enter');
        await waitForDocumentNavigation(page, `${base}/`);

        assert.deepEqual(errors, []);
      },
    );
  }
  console.log('PASS 移动端触摸点按与键盘导航抽屉链接跳转');
}

async function checkMobileArticleCodeBlocks(browser: Awaited<ReturnType<typeof launchBrowser>>) {
  const url = `${base}/post/shell-waker`;
  for (const [colorScheme, expectedGutterBg] of [
    ['light', 'rgb(250, 250, 248)'],
    ['dark', 'rgb(22, 22, 21)'],
  ] as const) {
    await withPage(
      browser,
      {
        viewport: { width: 390, height: 844 },
        colorScheme,
        hasTouch: true,
        isMobile: true,
        reducedMotion: colorScheme === 'dark' ? 'reduce' : 'no-preference',
      },
      async ({ page }) => {
        const errors: string[] = [];
        page.on('pageerror', (error) => errors.push(`${page.url()}: ${error.message}`));

        await page.route('**/codemirror/**', (route) => route.abort());
        await page.goto(url);
        await ready(page);
        const runner = page.locator('.post-content > .runner').first();
        await runner.scrollIntoViewIfNeeded();
        const placeholderGutterWidth = await runner
          .locator('.runner-placeholder-gutter')
          .evaluate((el) => el.getBoundingClientRect().width);
        await page.unroute('**/codemirror/**');

        await page.goto(url);
        await ready(page);
        await runner.scrollIntoViewIfNeeded();
        await runner.locator('.cm-editor').waitFor();
        const runnerMetrics = await runner.evaluate((el) => {
          const vw = document.documentElement.clientWidth;
          const rect = el.getBoundingClientRect();
          const head = el.querySelector<HTMLElement>('.runner-head')!;
          const lang = el.querySelector<HTMLElement>('.runner-lang')!.getBoundingClientRect();
          const runBtn = el
            .querySelector<HTMLElement>('[data-runner-action="run"]')!
            .getBoundingClientRect();
          const gutters = el.querySelector<HTMLElement>('.cm-gutters')!;
          const activeGutter = el
            .querySelector<HTMLElement>('.cm-activeLineGutter')!
            .getBoundingClientRect();
          const scroller = el.querySelector<HTMLElement>('.cm-scroller')!;
          scroller.scrollLeft = scroller.scrollWidth;
          let maxRight = 0;
          for (const line of el.querySelectorAll<HTMLElement>('.cm-line')) {
            const range = document.createRange();
            range.selectNodeContents(line);
            maxRight = Math.max(maxRight, range.getBoundingClientRect().right);
          }
          return {
            overflowX: document.documentElement.scrollWidth > vw,
            flush: rect.left === 0 && Math.abs(rect.right - vw) < 0.5,
            radius: Number.parseFloat(getComputedStyle(el).borderTopLeftRadius),
            headOverflow: head.scrollWidth > head.clientWidth + 1,
            langLeft: lang.left,
            runBtnRightGap: vw - runBtn.right,
            guttersWidth: gutters.getBoundingClientRect().width,
            guttersBg: getComputedStyle(gutters).backgroundColor,
            activeGutterLeft: activeGutter.left,
            scrolledEndGap: scroller.getBoundingClientRect().right - maxRight,
          };
        });
        assert.equal(runnerMetrics.overflowX, false, '文章页移动端不应横向溢出');
        assert(runnerMetrics.flush && runnerMetrics.radius === 0, '390px 可运行代码块应全宽贴边');
        assert.equal(runnerMetrics.headOverflow, false, '390px 可运行代码块顶栏不应溢出');
        assert(Math.abs(runnerMetrics.langLeft - 24) < 1, '顶栏语言应与正文 24px 左对齐');
        assert(Math.abs(runnerMetrics.runBtnRightGap - 24) < 1, '顶栏运行按钮应与正文 24px 右对齐');
        assert.equal(runnerMetrics.activeGutterLeft, 0, '当前行高亮应从视口左缘贯通');
        assert(
          Math.abs(placeholderGutterWidth - runnerMetrics.guttersWidth) <= 3,
          '占位行号栏与挂载后 CodeMirror 行号栏宽度应对齐',
        );
        assert.equal(runnerMetrics.guttersBg, expectedGutterBg, '吸顶行号列背景必须不透明');
        assert(runnerMetrics.scrolledEndGap >= 20, '可运行代码块右滚到底应留出与正文一致的右边距');

        for (const selector of [
          '.post-content > div > pre',
          '.post-content ol > li > pre',
          '.post-content ul > li:first-child > pre',
          '.post-content li:has(> input) > pre',
          '.post-content ul > li:last-child > pre',
        ]) {
          const block = page.locator(selector);
          await block.scrollIntoViewIfNeeded();
          await block.locator('.copy-code').waitFor();
          const clearance = await block.evaluate((pre) => {
            const rect = pre.getBoundingClientRect();
            const item = pre.closest('li');
            const code = pre.querySelector<HTMLElement>('code')!;
            const copy = pre.querySelector<HTMLElement>('.copy-code')!.getBoundingClientRect();
            const range = document.createRange();
            range.selectNodeContents(code);
            const textLeft = range.getBoundingClientRect().left;
            code.scrollLeft = code.scrollWidth;
            const codeRight = code.getBoundingClientRect().right;
            return {
              left: rect.left,
              rightGap: document.documentElement.clientWidth - rect.right,
              radius: Number.parseFloat(getComputedStyle(pre).borderTopLeftRadius),
              clearsMarker:
                !item ||
                rect.top - item.getBoundingClientRect().top >=
                  Number.parseFloat(getComputedStyle(item).lineHeight) - 1,
              textLeft,
              scrolledEndGap: codeRight - range.getBoundingClientRect().right,
              copyWidthFromRight: codeRight - copy.left,
            };
          });
          assert(
            Math.abs(clearance.left) < 0.5 &&
              Math.abs(clearance.rightGap) < 0.5 &&
              clearance.radius === 0,
            `${selector} 应无圆角并贴屏幕两边`,
          );
          assert(clearance.clearsMarker, `${selector} 代码底色不应遮住列表编号`);
          assert(Math.abs(clearance.textLeft - 24) < 1, `${selector} 代码应与正文左对齐`);
          assert(
            clearance.scrolledEndGap >= clearance.copyWidthFromRight + 8,
            `${selector} 触屏右滚到底时应避开常显复制按钮`,
          );
        }
        assert.deepEqual(errors, []);
      },
    );
  }

  for (const [width, expectBleed] of [
    [728, true],
    [729, false],
    [744, false],
    [767, false],
  ] as const) {
    await withPage(
      browser,
      { viewport: { width, height: 844 }, hasTouch: true, isMobile: true },
      async ({ page }) => {
        await page.goto(url);
        await ready(page);
        const state = await page.evaluate(() => {
          const vw = document.documentElement.clientWidth;
          const single = document
            .querySelector<HTMLElement>('.post-single')!
            .getBoundingClientRect();
          const blocks = document.querySelectorAll(
            '.post-content > div > pre, .post-content li > pre, .post-content > .runner',
          );
          return Array.from(blocks, (block) => {
            const rect = block.getBoundingClientRect();
            const item = block.closest('li')?.getBoundingClientRect();
            return {
              flush: Math.abs(rect.left) < 0.5 && Math.abs(rect.right - vw) < 0.5,
              inColumn: item
                ? rect.left >= item.left - 1 && rect.right <= item.right + 1
                : Math.abs(rect.left - single.left) < 1 && Math.abs(rect.right - single.right) < 1,
              radius: Number.parseFloat(getComputedStyle(block).borderTopLeftRadius),
            };
          });
        });
        assert.equal(state.length, 6, '应覆盖正文、有序、嵌套、任务、纯代码列表项及运行器');
        for (const block of state) {
          if (expectBleed) {
            assert(block.flush && block.radius === 0, `${width}px 代码块应全宽贴边`);
          } else {
            assert(block.inColumn && block.radius >= 10, `${width}px 代码块应在各自栏内保留圆角`);
          }
        }
      },
    );
  }
  console.log('PASS 移动端文章代码块贴边边距、行号遮挡、728px 断点与触屏复制按钮避让');
}

const browser = await launchBrowser();
try {
  if (native) {
    await checkStickerPicker(browser);
    await checkMobileNavTap(browser);
    await checkMobileArticleCodeBlocks(browser);
  }
  for (const mobile of [false, true]) {
    for (const colorScheme of ['light', 'dark'] as const) {
      const name = `${mobile ? 'mobile' : 'desktop'}-${colorScheme}`;
      await withPage(
        browser,
        {
          viewport: mobile ? { width: 390, height: 844 } : { width: 1440, height: 1000 },
          colorScheme,
          reducedMotion: mobile ? 'reduce' : 'no-preference',
        },
        async ({ page }) => {
          const requests: string[] = [];
          const errors: string[] = [];
          page.on('request', (request) => requests.push(new URL(request.url()).pathname));
          page.on('pageerror', (error) => errors.push(`${page.url()}: ${error.message}`));
          const response = await page.goto(`${base}/about`);
          assert.equal(response?.status(), 200);
          await ready(page);
          assert.equal(await page.title(), '关于 · Yggdrasil');
          assert.equal(await page.locator('.site-nav [aria-current="page"]').textContent(), '关于');
          assert.equal(
            await page.locator('.about-prose-muted').textContent(),
            '从 2024 年的第一篇写到现在，一共 2 篇。',
          );
          assert.deepEqual(await page.locator('.about-tag-name').allTextContents(), [
            '读书',
            'Rust',
          ]);
          assert.equal(
            await page.locator('.about-year-bars').getAttribute('aria-label'),
            '2024 年 1 篇，2025 年 0 篇，2026 年 1 篇',
          );
          assert.equal(
            await page.getByRole('link', { name: 'GitHub' }).getAttribute('href'),
            'https://github.com/yggdrasil-fixture',
          );
          assert.equal(
            await page.locator('meta[property="og:url"]').getAttribute('content'),
            `${base}/about`,
          );
          if (native) {
            assert(!(await response!.text()).includes('palette-input-row'));
            assert(!requests.some((path) => path.startsWith('/pkg/')));
            assert(!requests.some((path) => path.endsWith('yggdrasil-palette.js')));
            assert(!requests.some((path) => path.startsWith('/api/')));
          }
          await screenshot(page, name);

          if (mobile) {
            const menu = page.getByRole('button', { name: '打开导航' });
            await menu.click();
            const drawer = page.getByRole('dialog', { name: '导航' });
            await drawer.waitFor();
            assert.equal(await drawer.locator('a[aria-current="page"]').textContent(), '关于');
            await screenshot(page, `${name}-drawer`);
            await drawer.getByRole('button', { name: '向下拖动或点按关闭' }).click();
            await drawer.waitFor({ state: 'hidden' });
          }

          const trigger = mobile
            ? page.getByRole('button', { name: '搜索', exact: true })
            : page.getByRole('link', { name: '搜索', exact: true });
          await trigger.click();
          const dialog = page.getByRole('dialog', { name: '搜索' });
          const input = dialog.getByRole('combobox');
          await input.waitFor();
          assert.equal(await input.evaluate((node) => node === document.activeElement), true);
          if (native)
            assert.equal(
              requests.filter((path) => path.endsWith('yggdrasil-palette.js')).length,
              1,
            );
          await screenshot(page, `${name}-palette`);
          await input.fill('Rust');
          const post = dialog.getByRole('option', { name: /读懂 Rust Waker/ });
          const tag = dialog
            .getByRole('group', { name: '标签' })
            .getByRole('option', { name: /^Rust/ });
          await post.waitFor();
          await tag.waitFor();
          assert.equal(await post.locator('mark').first().textContent(), 'Rust');
          await screenshot(page, `${name}-results`);
          await input.press('Shift+Tab');
          assert.equal(
            await dialog
              .getByRole('button', { name: '全文搜索「Rust」' })
              .evaluate((node) => node === document.activeElement),
            true,
          );
          await page.keyboard.press('Tab');
          assert.equal(await input.evaluate((node) => node === document.activeElement), true);
          await dialog.getByRole('tab', { name: /^标签/ }).click();
          assert.equal(await post.count(), 0);
          await tag.waitFor();
          await dialog.getByRole('tab', { name: /^全部/ }).click();
          await post.waitFor();
          await input.press('ArrowDown');
          assert.equal(await input.getAttribute('aria-activedescendant'), 'palette-opt-1');
          await input.press('Enter');
          await waitForDocumentNavigation(page, `${base}/tags/Rust`);
          await dialog.waitFor({ state: 'detached' });
          assert.equal(
            await page.evaluate(() => localStorage.getItem('yggdrasil-search-recent')),
            '["Rust"]',
          );
          await page.goBack();
          await waitForDocumentNavigation(page, `${base}/about`);
          await page.keyboard.press('Control+k');
          await input.waitFor();
          assert.equal(await input.inputValue(), '');
          await dialog
            .getByRole('group', { name: '最近搜索' })
            .getByRole('option', { name: /^Rust/ })
            .waitFor();
          await input.press('Escape');
          await dialog.waitFor({ state: 'hidden' });

          if (native) {
            const searchUrl = new URL('/search?q=const', base).href;
            const articleUrl = new URL('/post/shell-older', base).href;
            const searchResponse = await page.goto(searchUrl);
            await ready(page);
            assert.match(await searchResponse!.text(), /<mark>const<\/mark>/);
            const card = page.locator('.search-result[href="/post/shell-older"]');
            const excerpt = card.locator('.search-result-summary');
            assert.match(await excerpt.innerText(), /const scene = new THREE\.Scene\(\);/);
            const mark = excerpt.locator('mark').first();
            assert.equal(await mark.textContent(), 'const');
            assert.equal(
              await mark.evaluate((node) => getComputedStyle(node).backgroundColor),
              colorScheme === 'dark' ? 'rgba(217, 119, 87, 0.28)' : 'rgba(217, 119, 87, 0.18)',
            );
            await screenshot(page, name + '-search-excerpt');

            const field = page.getByRole('searchbox', { name: '搜索文章' });
            const entries = await page.evaluate(() => history.length);
            await field.fill('rust');
            const summary = page.locator(
              '.search-result[href="/post/shell-waker"] .search-result-summary',
            );
            await summary.locator('mark').waitFor();
            assert.equal(await summary.innerText(), '怎么通知 Rust 执行器');
            await field.fill('%_.*');
            await excerpt.locator('mark').filter({ hasText: '%_.*' }).waitFor();
            assert.equal(await page.locator('.search-result').count(), 1);

            const changed = new URL('/search', base);
            changed.searchParams.set('q', '%_.*');
            assert.equal(page.url(), changed.href);
            assert.equal(await page.evaluate(() => history.length), entries);
            const latest = page.getByRole('tab', { name: '最新', exact: true });
            const relevance = page.getByRole('tab', { name: '相关度', exact: true });
            await latest.click();
            await card.click();
            await waitForDocumentNavigation(page, articleUrl);
            await page.goBack();
            await waitForDocumentNavigation(page, changed.href);
            assert.equal(await field.inputValue(), '%_.*');
            assert.equal(await mark.textContent(), '%_.*');
            assert.equal(await latest.getAttribute('aria-selected'), 'true');
            await relevance.click();
            assert.equal(await relevance.getAttribute('aria-selected'), 'true');
            await relevance.press('ArrowRight');
            assert.equal(await latest.getAttribute('aria-selected'), 'true');
            await page.goForward();
            await waitForDocumentNavigation(page, articleUrl);
            await page.goBack();
            await waitForDocumentNavigation(page, changed.href);
            await field.press('Escape');
            assert.equal(page.url(), new URL('/search', base).href);
            await page.goto(new URL('/about', base).href);
            await ready(page);
            await waitSettled(page);
          }

          if (mobile) await page.getByRole('button', { name: '打开导航' }).click();
          const opposite = colorScheme === 'light' ? 'dark' : 'light';
          const radio = page.getByRole('radio', {
            name: opposite === 'dark' ? '深色' : '浅色',
            exact: true,
          });
          await radio.click();
          const color = (scheme: string) =>
            `html[data-theme-mode="${scheme}"]${scheme === 'dark' ? '.dark' : ':not(.dark)'}`;
          await page.locator(color(opposite)).waitFor({ state: 'attached' });
          if (mobile) await page.keyboard.press('Escape');
          await page.locator('footer button').click();
          await page.waitForFunction(() => scrollY === 0);
          assert.deepEqual(errors, []);
          console.log(`PASS ${name} 关于页、公共导航、搜索和外观`);
        },
      );
    }
  }
  await withPage(browser, {}, async ({ page }) => {
    await page.addInitScript(() => {
      document.addEventListener('transitionrun', (event) => {
        if (event.target instanceof Element && event.target.closest('.site-header .theme-seg')) {
          performance.mark('theme-motion', { detail: event.propertyName });
        }
      });
      window.addEventListener('pagereveal', (event) => {
        requestAnimationFrame(() => {
          const root = document.documentElement;
          root.dataset.observedSection = root.dataset.vtSection ?? '';
        });
        void event.viewTransition?.ready.then(() => {
          const root = document.documentElement;
          if (root.hasAttribute('data-vt-document-section')) {
            const rootGroup = getComputedStyle(root, '::view-transition-group(root)');
            const rootOld = getComputedStyle(root, '::view-transition-old(root)');
            performance.mark('section-root', {
              detail: { width: parseFloat(rootGroup.width), oldDisplay: rootOld.display },
            });
          }
          if (location.pathname !== '/about/components') return;
          // 转场结束后只剩新文档，必须在首帧读取淡出正文的实际位置。
          const group = getComputedStyle(root, '::view-transition-group(vt-section-previous)');
          const old = getComputedStyle(root, '::view-transition-old(vt-section-previous)');
          const matrix = new DOMMatrixReadOnly(group.transform);
          performance.mark('outgoing-main', {
            detail: { x: matrix.e, y: matrix.f, width: parseFloat(old.width) },
          });
        });
      });
    });
    await page.goto(base);
    await waitPageReady(page);
    if (native) {
      await page.reload();
      await waitForDocumentNavigation(page, `${base}/`);
      await checkThemeHandoff(page);
      const expectAfterFooter = await page.evaluate(() => {
        const link = document.head.querySelector<HTMLLinkElement>('link[rel="expect"][blocking="render"]');
        const id = link?.getAttribute('href')?.replace(/^#/, '');
        const target = id ? document.getElementById(id) : null;
        const footer = document.querySelector('footer');
        return Boolean(
          target && footer && (footer.compareDocumentPosition(target) & Node.DOCUMENT_POSITION_FOLLOWING),
        );
      });
      assert(expectAfterFooter, 'render-blocking expect 目标必须位于正文与页脚之后');
    }
    await page.locator('.site-nav a[href="/about"]').click();
    await page.waitForURL(`${base}/about`);
    await ready(page);
    if (native) {
      await page.locator('html[data-observed-section="forward"]').waitFor({ state: 'attached' });
      await page.locator('html[data-vt-document-section]').waitFor({ state: 'detached' });
      const sectionRoot = await page.evaluate(
        () => (performance.getEntriesByName('section-root')[0] as PerformanceMark)?.detail,
      );
      assert(
        sectionRoot && sectionRoot.width > 0 && sectionRoot.oldDisplay === 'none',
        '栏目转场应保留 root 快照承载底色与页头',
      );
      await checkThemeHandoff(page);
    }
    const gallery = page.getByRole('link', { name: '组件图鉴', exact: false });
    await gallery.scrollIntoViewIfNeeded();
    const before = await page.locator('main').boundingBox();
    await gallery.click();
    await waitForDocumentNavigation(page, `${base}/about/components`);
    assert.equal(await page.locator('link#ygg-admin-css').count(), 1);
    if (native) {
      assert(before && before.y < 0, '从已滚动的关于页进入更宽的图鉴');
      const snapshot = await page.evaluate(
        () => (performance.getEntriesByName('outgoing-main')[0] as PerformanceMark)?.detail,
      );
      assert(snapshot, '转场首帧应包含旧正文');
      assert(Math.abs(snapshot.y - before.y) < 1, '旧正文不应闪回页首');
      assert(Math.abs(snapshot.x - before.x) < 1, '旧正文不应横跳到新栏左侧');
      assert.equal(snapshot.width, before.width);
    }
  });
} finally {
  await browser.close();
}
