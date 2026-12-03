#!/usr/bin/env bun
// Standalone browser regression: rebuild with make dev-assets before running.
// PLAYWRIGHT_MODULE=/path/to/playwright CHROMIUM_PATH=/path/to/chromium bun scripts/test-lightbox.ts
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import type { Browser, BrowserContextOptions, Page } from 'playwright';
import { launchBrowser, openPage, runCli, watchPage } from './lib/pw.ts';

type ScriptWindow = Window &
  typeof globalThis & {
    __initLightbox(selectors: string | string[]): void;
    __closeLightboxFor(owner: string): void;
  };
type CloseMode = 'escape' | 'scroll' | 'mid-rotation';
type Point = { x: number; y: number };
type Rect = { x: number; y: number; w: number; h: number };
interface CloseFlightFrame {
  time: number;
  transform: string;
  layoutW: number;
  layoutH: number;
  opacity: number;
  originHidden: boolean;
  origin: Rect;
  points: Point[];
  angle: number;
  scrollY: number;
}

const root = path.resolve(__dirname, '..');
const continuityArtifactDir = process.env.LIGHTBOX_ARTIFACT_DIR;
const script = fs.readFileSync(path.join(root, 'public/lightbox/lightbox.js'), 'utf8');
const css = fs.readFileSync(path.join(root, 'public/lightbox/lightbox.css'), 'utf8');
const articleCss = fs.readFileSync(path.join(root, 'public/style.css'), 'utf8');
const diagramSvg = (dark: boolean) =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="10 20 480 160" width="480" height="160" style="color:${dark ? '#e5e7eb' : '#172554'}" overflow="visible"><title>${dark ? '深色' : '浅色'}流程图</title><style>p{margin:0}foreignObject{font:16px sans-serif}</style><defs><marker id="fixture-arrow-${dark}" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="8" markerHeight="8" orient="auto"><path d="M0 0L10 5L0 10z" fill="currentColor"/></marker></defs><rect x="20" y="30" width="450" height="130" rx="8" fill="${dark ? '#1e293b' : '#dbeafe'}"/><foreignObject x="35" y="50" width="420" height="90"><div xmlns="http://www.w3.org/1999/xhtml" style="color:inherit"><p>开始 → 完成</p><p>LongEnglishLabelWithoutUnexpectedWrapping</p></div></foreignObject><path data-edge="" d="M35 145H440" stroke="currentColor" stroke-width="2" marker-end="url(#fixture-arrow-${dark})"/></svg>`;
const diagramFixture = `<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><style>${articleCss}\n${css}\nbody{min-height:2200px}.post-content{padding:80px 24px}.mermaid-diagram{padding:24px;border:2px solid gray}.mermaid-diagram svg{max-width:100%;height:auto}</style></head><body><main class="post-content md-content" data-showcase-lightbox-owner="diagram-browser"><figure class="mermaid-diagram"><div class="mermaid-light">${diagramSvg(false)}</div><div class="mermaid-dark">${diagramSvg(true)}</div></figure></main><script>${script}</script><script>window.__initLightbox('.post-content');</script></body></html>`;
const fixture = `<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><style>
  body { margin: 0; min-height: 2000px; background: #fafafa; color: #111; }
  html.dark body { background: #111; color: #fafafa; }
  .post-content { padding: 80px 24px; }
  .post-content img { width: 240px; height: 135px; object-fit: cover; cursor: zoom-in; }
  ${css}
</style></head><body>
<main class="post-content" data-showcase-lightbox-owner="browser-fixture">
<img src="/uploads/first.svg?w=240" alt="横图"><img src="/uploads/portrait.svg?w=240" alt="竖图">
</main><script>${script}</script><script>window.__initLightbox('.post-content');</script>
</body></html>`;
const svg = (w: number, h: number) =>
  `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}"><rect width="100%" height="100%" fill="#60a5fa"/><circle cx="50%" cy="50%" r="100" fill="#f59e0b"/></svg>`;

const PROFILES: [string, BrowserContextOptions][] = [
  ['desktop-light', { viewport: { width: 1000, height: 800 }, colorScheme: 'light' }],
  ['desktop-dark', { viewport: { width: 1000, height: 800 }, colorScheme: 'dark' }],
  [
    'mobile-dark',
    { viewport: { width: 390, height: 844 }, colorScheme: 'dark', hasTouch: true, isMobile: true },
  ],
  ['reduced-motion', { viewport: { width: 1000, height: 800 }, reducedMotion: 'reduce' }],
];

const near = (a: number, b: number, eps = 1) => Math.abs(a - b) < eps;
const angularDelta = (a: number, b: number) => ((b - a + 540) % 360) - 180;
const pointError = (a: Point[], b: Point[]) =>
  Math.max(...a.map((p, i) => Math.hypot(p.x - b[i].x, p.y - b[i].y)));
const rectCorners = (r: Rect): Point[] => [
  { x: r.x, y: r.y },
  { x: r.x + r.w, y: r.y },
  { x: r.x, y: r.y + r.h },
];

const overlayCount = (page: Page) => page.locator('.lightbox-overlay').count();
const rotateRight = (page: Page) => page.getByRole('button', { name: '向右旋转', exact: true });
const scrollTop = (page: Page, top: number) =>
  page.evaluate((y) => scrollTo({ top: y, behavior: 'instant' }), top);
const originVisibility = (page: Page) =>
  page
    .locator('.post-content img')
    .evaluateAll((els) => els.map((el) => getComputedStyle(el).visibility));

const waitForImage = (page: Page) =>
  page.waitForFunction(() => {
    const img = document.querySelector<HTMLImageElement>('.lightbox-img');
    return img?.complete && img.naturalWidth > 0 && Number(getComputedStyle(img).opacity) > 0.99;
  });

const waitClosed = (page: Page, timeout?: number) =>
  page.waitForFunction(
    () => !document.querySelector('.lightbox-overlay'),
    null,
    timeout ? { timeout } : undefined,
  );

async function open(page: Page, index = 0) {
  await page.locator('.post-content img').nth(index).click();
  await waitForImage(page);
  await page.waitForTimeout(320);
}

async function openDiagram(page: Page) {
  await page.locator('figure.mermaid-diagram').click();
  await page.waitForSelector('.lightbox-overlay svg.lightbox-diagram');
  await page.waitForTimeout(340);
}

async function close(page: Page) {
  await page.keyboard.press('Escape');
  await waitClosed(page);
}

async function saveShot(page: Page, dir: string, file: string) {
  fs.mkdirSync(dir, { recursive: true });
  await page.screenshot({ path: path.join(dir, file) });
}

// Fit state keeps the picture inside the stage between the top bar, the bottom
// caption/thumbnail strip and (on wide screens) the navigation arrows.
async function assertFitClearsChrome(page: Page) {
  const boxes = await page.evaluate(() => {
    const rect = (sel: string): DOMRect | null =>
      document.querySelector<HTMLElement>(sel)?.getBoundingClientRect().toJSON() ?? null;
    return {
      img: rect('.lightbox-img'),
      top: rect('.lightbox-topbar'),
      bottom: rect('.lightbox-bottom'),
      prev: rect('.lightbox-prev'),
      width: innerWidth,
    };
  });
  assert.ok(boxes.img!.top >= boxes.top!.bottom - 0.5, 'image overlaps the top bar');
  assert.ok(
    boxes.img!.bottom <= boxes.bottom!.top + 0.5,
    'image overlaps the caption and thumbnails',
  );
  if (boxes.prev && boxes.width >= 640) {
    assert.ok(boxes.img!.left >= boxes.prev.right - 0.5, 'image overlaps the navigation arrow');
  }
}

async function assertCenteredRotation(page: Page, reduced: boolean) {
  await assertFitClearsChrome(page);
  // Narrow screens hide the ± buttons (pinch replaces them); the + key steps the same levels.
  const zoomIn = page.getByRole('button', { name: '放大', exact: true });
  if (await zoomIn.isVisible()) await zoomIn.click();
  else await page.keyboard.press('+');
  assert.equal(await page.locator('.lightbox-zoom-level').textContent(), '150%');
  await page.waitForTimeout(200);
  const centers = await page.evaluate(async () => {
    document.querySelector<HTMLElement>('[aria-label="向右旋转"]')!.click();
    const samples = [];
    const started = performance.now();
    while (performance.now() - started < 220) {
      await new Promise(requestAnimationFrame);
      const r = document.querySelector<HTMLElement>('.lightbox-img')!.getBoundingClientRect();
      samples.push({ x: r.x + r.width / 2, y: r.y + r.height / 2 });
    }
    return { samples, width: innerWidth, height: innerHeight };
  });
  for (const c of centers.samples) {
    assert.ok(near(c.x, centers.width / 2), 'rotation center drifted horizontally');
    assert.ok(near(c.y, centers.height / 2), 'rotation center drifted vertically');
  }
  const readDims = () =>
    page
      .locator('.lightbox-img')
      .evaluate((img) => ({ width: img.style.width, height: img.style.height }));
  const dims = await readDims();
  for (let step = 0; step < 4; step += 1) {
    await rotateRight(page).click();
    await page.waitForTimeout(reduced ? 10 : 200);
  }
  assert.deepEqual(await readDims(), dims, 'rotation must preserve its layout box');
  assert.match(
    await page.locator('.lightbox-img').evaluate((img) => img.style.transform),
    /rotate\(450deg\)/,
  );
}

async function assertGallery(page: Page) {
  await page.keyboard.press('ArrowRight');
  await page.waitForFunction(
    () => document.querySelector('.lightbox-counter')?.textContent === '2 / 2',
  );
  await waitForImage(page);
  const img = await page.locator('.lightbox-img').evaluate((el: HTMLImageElement) => ({
    src: el.getAttribute('src'),
    alt: el.alt,
    width: Number.parseFloat(el.style.width),
    height: Number.parseFloat(el.style.height),
  }));
  assert.equal(img.src, '/uploads/portrait.svg');
  assert.equal(img.alt, '竖图');
  await assertFitClearsChrome(page);
  assert.equal(
    await page.locator('.lightbox-thumb[aria-current="true"]').getAttribute('aria-label'),
    '第 2 张',
  );
  assert.ok(near(img.width / img.height, 900 / 1600, 0.001));
  const dl = page.getByRole('link', { name: '下载原图' });
  assert.equal(await dl.getAttribute('href'), '/uploads/portrait.svg');
  assert.equal(await dl.getAttribute('download'), 'portrait.svg');
  assert.deepEqual(
    await originVisibility(page),
    ['visible', 'visible'],
    'switching reveals the previous origin; mismatched thumbnail stays visible',
  );
}

async function assertSpaRefresh(page: Page) {
  await page.evaluate(() => {
    const root = document.querySelector<HTMLElement>('.post-content')!;
    root.prepend(root.lastElementChild!);
    const third = document.createElement('img');
    third.src = '/uploads/third.svg';
    root.append(third);
    (window as ScriptWindow).__initLightbox(['.post-content', 'main']);
    (root.children[1] as HTMLElement).click();
  });
  await waitForImage(page);
  assert.equal(await overlayCount(page), 1);
  assert.equal(await page.locator('.lightbox-counter').textContent(), '2 / 3');
  await page.keyboard.press('ArrowRight');
  await page.waitForFunction(
    () => document.querySelector('.lightbox-img')?.getAttribute('src') === '/uploads/third.svg',
  );
  await waitForImage(page);
  await close(page);
}

async function assertPinchAndDrag(page: Page, openMedia = open) {
  await openMedia(page);
  const session = await page.context().newCDPSession(page);
  const { width, height } = page.viewportSize()!;
  const [x, y] = [width / 2, height / 2];
  const touch = (type: 'touchStart' | 'touchMove' | 'touchEnd', pts: [number, number, number][]) =>
    session.send('Input.dispatchTouchEvent', {
      type,
      touchPoints: pts.map(([px, py, id]) => ({ x: px, y: py, id })),
    });
  const pair = (dx: number): [number, number, number][] => [
    [x - dx, y, 1],
    [x + dx, y, 2],
  ];
  try {
    await touch('touchStart', pair(30));
    await touch('touchMove', pair(70));
    await touch('touchEnd', []);
    assert.equal(await page.locator('.lightbox-img.is-zoomed').count(), 1);
    await page.locator('.lightbox-zoom-level').click();
    await page.waitForTimeout(200);
    await touch('touchStart', [[x, y, 1]]);
    await touch('touchMove', [[x, y + 150, 1]]);
    await touch('touchEnd', []);
    await waitClosed(page);
  } finally {
    await session.detach();
  }
}

// Mouse drags pan at every scale, including axes where the image is still smaller than the
// viewport (fit, or 150% of a landscape image vertically); the image stays where it was dropped.
async function assertMousePan(page: Page, openMedia = open) {
  await openMedia(page);
  const imgBox = async () => (await page.locator('.lightbox-img').boundingBox())!;
  const drag = async (dx: number, dy: number) => {
    const b = await imgBox();
    const [x, y] = [b.x + b.width / 2, b.y + b.height / 2];
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + dx, y + dy, { steps: 8 });
    await page.mouse.up();
    await page.waitForTimeout(260);
  };
  const fit = await imgBox();
  await drag(-60, 40);
  const panned = await imgBox();
  assert.ok(near(panned.x, fit.x - 60) && near(panned.y, fit.y + 40), 'fit drag should pan');
  assert.equal(await overlayCount(page), 1, 'mouse drag must not close');
  await page.keyboard.press('+');
  await page.waitForTimeout(260);
  const zoomed = await imgBox();
  await drag(0, -12);
  assert.ok(
    near((await imgBox()).y, zoomed.y - 12),
    'zoomed drag should pan an axis smaller than the viewport',
  );
  await close(page);
}

// A short scroll that stops springs back; scrolling past the threshold and stopping closes.
async function assertScrollClose(page: Page, reduced: boolean) {
  if (reduced) {
    await scrollTop(page, 60);
    await waitClosed(page);
    return;
  }
  const backdropOpacity = () =>
    page.locator('.lightbox-backdrop').evaluate((el) => Number(getComputedStyle(el).opacity));
  const fit = await page.locator('.lightbox-img').boundingBox();
  assert.ok(fit, 'lightbox image should have a box');
  await scrollTop(page, 30);
  await page.waitForTimeout(50);
  const opacity = await backdropOpacity();
  assert.ok(opacity > 0 && opacity < 1, 'scroll should interpolate backdrop opacity');
  await page.waitForTimeout(450);
  const settled = await page.locator('.lightbox-img').boundingBox();
  assert.ok(
    (await overlayCount(page)) === 1 &&
      (await backdropOpacity()) === 1 &&
      settled &&
      near(settled.x, fit.x) &&
      near(settled.y, fit.y) &&
      near(settled.width, fit.width) &&
      near(settled.height, fit.height),
    'a short scroll that stops should spring back open',
  );
  await scrollTop(page, 90);
  await waitClosed(page, 1000);
}

// Scrolling at 6px/frame must keep the flight glued to the live thumbnail: on the last
// painted frame before removal the image rect equals the thumbnail rect.
async function assertScrollCloseTracksOrigin(page: Page) {
  await open(page);
  const last = await page.evaluate(
    () =>
      new Promise<{ dx: number; dy: number; dw: number }>((resolve) => {
        let frame = 0;
        let last = { dx: NaN, dy: NaN, dw: NaN };
        const tick = (): void => {
          requestAnimationFrame(() => {
            // After paint, before the next frame: reads the state just painted.
            setTimeout(() => {
              const img = document.querySelector('.lightbox-img')?.getBoundingClientRect();
              const origin = document.querySelector('.post-content img')?.getBoundingClientRect();
              if (img && origin)
                last = {
                  dx: img.left - origin.left,
                  dy: img.top - origin.top,
                  dw: img.width - origin.width,
                };
              if (!document.querySelector('.lightbox-overlay')) return resolve(last);
              if (frame++ < 50) scrollBy(0, 6);
              tick();
            }, 0);
          });
        };
        tick();
      }),
  );
  assert.ok(
    near(last.dx, 0, 2) && near(last.dy, 0, 2) && near(last.dw, 0, 2),
    `scroll-close must land on the live thumbnail: ${JSON.stringify(last)}`,
  );
  await scrollTop(page, 0);
}

function sampleCloseFlight(page: Page, originSelector: string, mode: CloseMode, reduced: boolean) {
  return page.evaluate(
    async ({ originSelector, mode, reduced }) => {
      const media = document.querySelector<HTMLElement>('.lightbox-img')!;
      const origin = document.querySelector<HTMLElement | SVGSVGElement>(originSelector)!;
      const nextFrame = () => new Promise<number>((r) => requestAnimationFrame(r));
      const pause = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
      const ch = new MessageChannel();
      const paintedFrame = async () => {
        await nextFrame();
        // 在整轮 rAF 写入并绘制后采样；MessageChannel 避免嵌套 timer 钳制造成漏帧。
        await new Promise<void>((resolve) => {
          ch.port1.onmessage = () => resolve();
          ch.port2.postMessage(null);
        });
      };
      const capture = (): CloseFlightFrame => {
        const style = getComputedStyle(media);
        const m = new DOMMatrixReadOnly(style.transform === 'none' ? undefined : style.transform);
        const [layoutW, layoutH] = [
          Number.parseFloat(media.style.width),
          Number.parseFloat(media.style.height),
        ];
        const points = [
          [0, 0],
          [layoutW, 0],
          [0, layoutH],
        ].map(([x, y]) => {
          const p = m.transformPoint(new DOMPoint(x, y));
          return { x: p.x, y: p.y };
        });
        const r = origin.getBoundingClientRect();
        let originHidden = false;
        for (let n: Element | null = origin; n; n = n.parentElement) {
          const cs = getComputedStyle(n);
          originHidden ||= cs.visibility === 'hidden' || Number(cs.opacity) === 0;
        }
        return {
          time: performance.now(),
          transform: style.transform,
          layoutW,
          layoutH,
          opacity: Number(style.opacity),
          originHidden,
          origin: { x: r.x, y: r.y, w: r.width, h: r.height },
          points,
          angle: (Math.atan2(m.b, m.a) * 180) / Math.PI,
          scrollY,
        };
      };

      const frames: CloseFlightFrame[] = [];
      const recovery: { phase: string; sample: CloseFlightFrame }[] = [];
      if (mode === 'scroll' && !reduced) {
        // 同一不可变快照应支持反向归零；短滚动停手回弹后还要再次收回。
        const startY = scrollY;
        const stepScroll = async (phase: string, top: number) => {
          scrollTo({ top, behavior: 'instant' });
          await paintedFrame();
          await paintedFrame();
          recovery.push({ phase, sample: capture() });
        };
        recovery.push({ phase: 'start', sample: capture() });
        await stepScroll('outward', startY + 24);
        await stepScroll('reversed', startY);
        await pause(400);
        await stepScroll('short-scroll', startY + 24);
        await pause(450);
        recovery.push({ phase: 'rebounded', sample: capture() });
      }
      if (mode === 'mid-rotation' && !reduced) {
        // 此模式只能从首次 0→90° 开始，不能用动画目标值冒充眼前姿态。
        document.querySelector<HTMLElement>('[aria-label="向右旋转"]')!.click();
        const deadline = performance.now() + 1000;
        while (true) {
          await nextFrame();
          const angle = capture().angle;
          if (angle >= 15 && angle <= 75) break;
          if (performance.now() > deadline) throw new Error('未捕获到首次旋转的 15°–75° 中间帧');
        }
      }

      const overlay = document.querySelector('.lightbox-overlay')!;
      const removeChild = Node.prototype.removeChild;
      let terminal: CloseFlightFrame | null = null;
      // 精确终点和删除同任务执行：只观察当前 overlay 的移除前同步状态，不读取脱离 DOM 的样式。
      Node.prototype.removeChild = function <T extends Node>(this: Node, child: T): T {
        if ((child as Node) === overlay) terminal = capture();
        return removeChild.call(this, child) as T;
      };
      try {
        const before = capture();
        if (mode === 'scroll') scrollBy({ top: 6, behavior: 'instant' });
        else {
          document.dispatchEvent(
            new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
          );
        }
        const immediate = document.querySelector('.lightbox-overlay') ? capture() : null;
        const started = performance.now();
        let ticks = 0;
        while (document.querySelector('.lightbox-overlay')) {
          // 普通过渡在 rAF 读取的计算姿态就是本帧绘制值；不能延后到 timer 清理之后漏掉末帧。
          await (mode === 'scroll' ? paintedFrame : nextFrame)();
          if (document.querySelector('.lightbox-overlay')) frames.push(capture());
          if (performance.now() - started > 2500) throw new Error('连续收回超过 2500ms 未清理');
          if (mode === 'scroll' && document.querySelector('.lightbox-overlay') && ticks++ < 50) {
            scrollBy({ top: 6, behavior: 'instant' });
          }
        }
        return {
          before,
          immediate,
          frames,
          recovery,
          terminal: terminal as CloseFlightFrame | null,
          originRestored:
            !origin.closest('.lightbox-origin-hidden') &&
            getComputedStyle(origin).visibility !== 'hidden',
          overlays: document.querySelectorAll('.lightbox-overlay').length,
          copies: document.querySelectorAll('.lightbox-img').length,
        };
      } finally {
        Node.prototype.removeChild = removeChild;
        ch.port1.close();
        ch.port2.close();
      }
    },
    { originSelector, mode, reduced },
  );
}

function verifyCloseFlight(
  result: Awaited<ReturnType<typeof sampleCloseFlight>>,
  opts: { artifactName: string; deg: number; mode: CloseMode; reduced: boolean },
) {
  const { artifactName, deg, mode, reduced } = opts;
  const visible = [
    result.before,
    ...(result.immediate ? [result.immediate] : []),
    ...result.frames,
  ];
  const samples = [...visible, ...(result.terminal ? [result.terminal] : [])];
  let angle = samples[0].angle;
  let totalAngle = 0;
  const unwrappedAngles = [angle];
  for (let i = 1; i < samples.length; i += 1) {
    const delta = angularDelta(samples[i - 1].angle, samples[i].angle);
    angle += delta;
    totalAngle += Math.abs(delta);
    unwrappedAngles.push(angle);
  }
  if (continuityArtifactDir) {
    fs.mkdirSync(continuityArtifactDir, { recursive: true });
    fs.writeFileSync(
      path.join(continuityArtifactDir, `${artifactName}.json`),
      JSON.stringify(
        { artifactName, deg, mode, reduced, ...result, unwrappedAngles, totalAngle },
        null,
        2,
      ),
    );
  }
  assert.equal(result.overlays, 0, `${artifactName}: 灯箱应已清理`);
  assert.equal(result.copies, 0, `${artifactName}: 关闭后只保留正文原图`);
  assert.ok(result.originRestored, `${artifactName}: 正文原图应恢复`);
  if (reduced) {
    if (mode !== 'scroll') assert.equal(result.immediate, null, '减少动态效果应同任务立即关闭');
    assert.equal(result.frames.length, 0, '减少动态效果不得播放收回动画');
    return;
  }

  assert.ok(result.immediate, `${artifactName}: 应保留收回副本`);
  if (mode !== 'scroll') {
    assert.ok(
      pointError(result.before.points, result.immediate.points) < 1,
      `${artifactName}: 关闭同任务首帧三个角点不可跳动`,
    );
  }
  if (mode === 'mid-rotation') {
    assert.ok(result.before.angle >= 15 && result.before.angle <= 75, '应从实际旋转中间帧关闭');
  }
  const byPhase = new Map(result.recovery.map((e) => [e.phase, e.sample]));
  const start = byPhase.get('start');
  if (start) {
    for (const phase of ['reversed', 'rebounded']) {
      const sample = byPhase.get(phase)!;
      assert.ok(
        pointError(start.points, sample.points) < 1,
        `${artifactName}: ${phase} 应恢复起始姿态`,
      );
      assert.ok(Math.abs(angularDelta(start.angle, sample.angle)) < 0.1, '回弹不可永久改写旋转角');
    }
    assert.ok(
      Math.abs(angularDelta(start.angle, byPhase.get('outward')!.angle)) > 1,
      '短滚动应真实开始转正',
    );
  }
  assert.ok(totalAngle <= 182, `${artifactName}: 总角程须 ≤180°+2°，实际 ${totalAngle}`);
  assert.ok(result.frames.length > 1, `${artifactName}: 应记录实际动画帧`);
  for (const s of [...visible, ...result.recovery.map((e) => e.sample)]) {
    assert.ok(s.layoutW > 0 && s.layoutH > 0, '布局尺寸必须真实有效');
    assert.equal(s.opacity, 1, `${artifactName}: 同宽高比副本不可用淡出掩盖旋转`);
    assert.ok(s.originHidden, `${artifactName}: 飞行结束前正文原图应隐藏`);
  }
  const last = result.frames.at(-1)!;
  const err = pointError(last.points, rectCorners(last.origin));
  assert.ok(err < 2, `${artifactName}: 最后可见帧三个角点须贴合实时原图，误差 ${err}px`);
  assert.ok(Math.abs(angularDelta(last.angle, 0)) < 1, `${artifactName}: 最后可见帧方向须转正`);
  assert.ok(result.terminal, `${artifactName}: 必须捕获删除前的同步终点`);
  assert.ok(
    pointError(result.terminal.points, rectCorners(result.terminal.origin)) < 0.1,
    '删除前必须提交精确角点终点',
  );
  assert.ok(Math.abs(angularDelta(result.terminal.angle, 0)) < 0.01, '删除前必须精确转正');
  if (mode === 'scroll') {
    assert.ok(
      Math.abs(last.origin.y - result.before.origin.y) > 30,
      '滚动收尾必须跟随移动中的原图',
    );
  }
}

// 用布局角点而非包围盒辨别方向：180° 的错误姿态也可能具有完全相同的包围盒。
async function assertCloseContinuity(
  page: Page,
  openMedia: (page: Page) => Promise<void>,
  originSelector: string,
  deg: number,
  mode: CloseMode,
  artifactName: string,
) {
  await scrollTop(page, 0);
  await openMedia(page);
  const reduced = await page.evaluate(() => matchMedia('(prefers-reduced-motion: reduce)').matches);
  if (mode !== 'mid-rotation') {
    for (let step = 0; step < deg / 90; step += 1) {
      await rotateRight(page).click();
      // 等实际 CSS 旋转结束，而不是只等目标 style 已经写入。
      await page.waitForFunction(
        () =>
          !document
            .querySelector('.lightbox-img')!
            .getAnimations()
            .some((a) => a.playState === 'running'),
      );
    }
  }
  verifyCloseFlight(await sampleCloseFlight(page, originSelector, mode, reduced), {
    artifactName,
    deg,
    mode,
    reduced,
  });
  await scrollTop(page, 0);
}

async function assertContinuitySuite(
  page: Page,
  openMedia: (page: Page) => Promise<void>,
  originSelector: string,
  prefix: string,
  full: boolean,
) {
  const cases: [number, CloseMode][] = [
    ...(full ? [90, 270, 450, 900] : [90]).map((deg): [number, CloseMode] => [deg, 'escape']),
    ...(full
      ? ([
          [90, 'mid-rotation'],
          [90, 'scroll'],
        ] as [number, CloseMode][])
      : []),
  ];
  for (const [deg, mode] of cases) {
    await assertCloseContinuity(
      page,
      openMedia,
      originSelector,
      deg,
      mode,
      `${prefix}-${deg}-${mode}`,
    );
  }
}

async function assertDiagramDownload(page: Page, name: string, dark: boolean, artifactDir: string) {
  const downloadEvent = page.waitForEvent('download');
  await page.getByRole('link', { name: '下载 SVG', exact: true }).click();
  const download = await downloadEvent;
  assert.equal(download.suggestedFilename(), 'diagram.svg');
  const downloadPath = path.join(artifactDir, `${name}-diagram.svg`);
  await download.saveAs(downloadPath);
  // 用独立 SVG 文档打开实际下载文件，避免正文 CSS 替导出文件补齐排版。
  const exported = await page.context().newPage();
  try {
    await exported.route('https://fixture.test/download.svg', (r) =>
      r.fulfill({ contentType: 'image/svg+xml', body: fs.readFileSync(downloadPath) }),
    );
    await exported.goto('https://fixture.test/download.svg');
    const content = await exported.evaluate(() => {
      const svgEl = document.documentElement as unknown as SVGSVGElement;
      const box = document.querySelector('foreignObject')!.getBoundingClientRect();
      return {
        ns: svgEl.namespaceURI,
        viewBox: svgEl.getAttribute('viewBox'),
        width: svgEl.getAttribute('width'),
        height: svgEl.getAttribute('height'),
        transform: svgEl.style.transform,
        color: getComputedStyle(svgEl).color,
        labels: [...document.querySelectorAll('foreignObject p')].map((p) => {
          const r = p.getBoundingClientRect();
          const range = document.createRange();
          range.selectNodeContents(p);
          const t = range.getBoundingClientRect();
          return {
            text: p.textContent,
            visible: r.width > 0 && r.height > 0,
            fits: t.left >= box.left - 1 && t.right <= box.right + 1 && t.bottom <= box.bottom + 1,
          };
        }),
      };
    });
    const { labels, ...meta } = content;
    assert.deepEqual(meta, {
      ns: 'http://www.w3.org/2000/svg',
      viewBox: '10 20 480 160',
      width: '480',
      height: '160',
      transform: '',
      color: dark ? 'rgb(229, 231, 235)' : 'rgb(23, 37, 84)',
    });
    assert.ok(labels.some((l) => l.text?.includes('开始')));
    assert.ok(labels.some((l) => l.text?.includes('LongEnglish')));
    assert.ok(
      labels.every((l) => l.visible && l.fits),
      '下载标签必须可见且不溢出',
    );
    await saveShot(exported, artifactDir, `${name}-download.png`);
  } finally {
    await exported.close();
  }
}

async function assertDiagram(page: Page, name: string, options: BrowserContextOptions) {
  await page.goto('https://fixture.test/diagrams');
  const dark = options.colorScheme === 'dark';
  await page.evaluate((d) => document.documentElement.classList.toggle('dark', d), dark);
  const source = await page.locator('figure').innerHTML();
  if (options.reducedMotion !== 'reduce') {
    const first = await page.evaluate(() => {
      const figure = document.querySelector<HTMLElement>('figure')!;
      const origin = [...figure.querySelectorAll('svg')]
        .find((el) => el.getBoundingClientRect().width > 0)!
        .getBoundingClientRect();
      figure.click();
      const media = document.querySelector<SVGSVGElement>('.lightbox-diagram')!;
      const r = media.getBoundingClientRect();
      return {
        dx: r.x - origin.x,
        dy: r.y - origin.y,
        dw: r.width - origin.width,
        opacity: getComputedStyle(media).opacity,
      };
    });
    assert.ok(
      near(first.dx, 0) && near(first.dy, 0) && near(first.dw, 0),
      '流程图首帧应覆盖内部 SVG',
    );
    assert.equal(first.opacity, '1');
    await page.waitForTimeout(340);
    await close(page);
  }
  await openDiagram(page);
  assert.equal(
    await page
      .locator('.lightbox-counter:visible, .lightbox-prev, .lightbox-next, .lightbox-thumb')
      .count(),
    0,
  );
  assert.match(
    (await page.locator('.lightbox-diagram').textContent()) ?? '',
    dark ? /深色/ : /浅色/,
  );
  // 同 ID 的原图 defs 仍在文档里：必须验证标记实际绘制，而不只检查引用属性。
  const rendered = await page.locator('.lightbox-diagram').screenshot();
  const edge = page.locator('.lightbox-diagram [data-edge]');
  await edge.evaluate((p) => (p.style.markerEnd = 'none'));
  const withoutMarker = await page.locator('.lightbox-diagram').screenshot();
  await edge.evaluate((p) => p.style.removeProperty('marker-end'));
  assert.notDeepEqual(rendered, withoutMarker, '隐藏原图后，SVG 箭头仍须实际绘制');
  const selectedTitle = await page.locator('.lightbox-diagram title').textContent();
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('ArrowLeft');
  assert.equal(await page.locator('.lightbox-diagram title').textContent(), selectedTitle);
  await assertCenteredRotation(page, options.reducedMotion === 'reduce');
  const artifactDir =
    continuityArtifactDir ?? path.join(root, 'target/regressions/mermaid-lightbox');
  await saveShot(page, artifactDir, `${name}-diagram.png`);
  await assertDiagramDownload(page, name, dark, artifactDir);
  await close(page);
  assert.equal(await page.locator('figure').innerHTML(), source);
  await (options.hasTouch ? assertPinchAndDrag : assertMousePan)(page, openDiagram);
  await assertContinuitySuite(
    page,
    openDiagram,
    dark ? '.mermaid-dark svg' : '.mermaid-light svg',
    `${name}-svg`,
    name === 'desktop-light',
  );
  await openDiagram(page);
  await scrollTop(page, 90);
  await waitClosed(page);
  await scrollTop(page, 0);
  await openDiagram(page);
  await page.evaluate(() => (window as ScriptWindow).__closeLightboxFor('diagram-browser'));
  assert.equal(await overlayCount(page), 0);
  assert.notEqual(
    await page.locator('figure').evaluate((el) => getComputedStyle(el).visibility),
    'hidden',
  );
  await saveShot(page, artifactDir, `${name}-diagram-owner-cleanup.png`);
}

async function runProfile(browser: Browser, name: string, options: BrowserContextOptions) {
  const { context, page } = await openPage(browser, {
    ...options,
    blockFonts: false,
    ...(continuityArtifactDir
      ? {
          recordVideo: {
            dir: path.join(continuityArtifactDir, name),
            size: options.viewport ?? undefined,
          },
        }
      : {}),
  });
  const watch = watchPage(page);
  let closed = false;
  try {
    await page.route('https://fixture.test/**', (route) => {
      const { pathname } = new URL(route.request().url());
      if (pathname === '/') return route.fulfill({ contentType: 'text/html', body: fixture });
      if (pathname === '/diagrams')
        return route.fulfill({ contentType: 'text/html', body: diagramFixture });
      const portrait = pathname.includes('portrait');
      return route.fulfill({
        contentType: 'image/svg+xml',
        body: svg(portrait ? 900 : 1600, portrait ? 1600 : 900),
      });
    });
    await page.goto('https://fixture.test/');
    if (options.colorScheme === 'dark')
      await page.evaluate(() => document.documentElement.classList.add('dark'));
    const reduced = options.reducedMotion === 'reduce';
    await open(page);
    assert.deepEqual(
      await originVisibility(page),
      reduced ? ['visible', 'visible'] : ['hidden', 'visible'],
      'matching thumbnail hides its origin while open',
    );
    await assertCenteredRotation(page, reduced);
    if (continuityArtifactDir) await saveShot(page, continuityArtifactDir, `${name}.png`);
    await assertGallery(page);
    await assertScrollClose(page, reduced);
    assert.deepEqual(await originVisibility(page), ['visible', 'visible']);
    await scrollTop(page, 0);
    if (!reduced) await assertScrollCloseTracksOrigin(page);
    if (name === 'desktop-light' || reduced) {
      await assertContinuitySuite(
        page,
        open,
        '.post-content img:first-child',
        `${name}-image`,
        !reduced,
      );
    }
    await assertSpaRefresh(page);
    await (options.hasTouch ? assertPinchAndDrag : assertMousePan)(page);
    // A fresh SPA opening immediately replaces a closing overlay.
    await open(page);
    await page.keyboard.press('Escape');
    await page.evaluate(() => document.querySelector<HTMLElement>('.post-content img')!.click());
    await waitForImage(page);
    await page.waitForTimeout(320);
    assert.equal(await overlayCount(page), 1);
    await page.evaluate(() => (window as ScriptWindow).__closeLightboxFor('browser-fixture'));
    await assertDiagram(page, name, options);
    assert.equal(await overlayCount(page), 0);
    assert.deepEqual(watch.errors, []);
    console.log(
      `${name}: rotation, gallery, scroll settle, scroll tracking, SPA lifecycle${options.hasTouch ? ', pinch and drag' : ', mouse pan'} passed`,
    );
    await context.close();
    closed = true;
    if (continuityArtifactDir)
      await page.video()!.saveAs(path.join(continuityArtifactDir, `${name}.webm`));
  } finally {
    if (!closed) await context.close();
  }
}

runCli(async () => {
  const browser = await launchBrowser();
  try {
    for (const [name, options] of PROFILES) await runProfile(browser, name, options);
  } finally {
    await browser.close();
  }
});
