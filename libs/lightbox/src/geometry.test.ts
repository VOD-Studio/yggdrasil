// @vitest-environment node
import { describe, expect, it } from 'vitest';
import {
  clampPanToViewport,
  clampScale,
  DOUBLE_CLICK_SCALE,
  effectiveDims,
  fitCentered,
  matApply,
  matchesAspect,
  matIdentity,
  matMultiply,
  matRotateDeg,
  matToCss,
  matTranslate,
  nextRotationDeg,
  normDeg,
  originalUrl,
  panBy,
  type Rect,
  SCALE_MAX,
  SCALE_MIN,
  stepZoomLevel,
  transformFor,
  wheelZoomFactor,
  zoomAround,
} from './geometry';

describe('fitCentered', () => {
  it('按顶栏与底栏的边距适配，不压住工具栏与缩略条', () => {
    // 1440×900 视口，上下边距 150、左右 80：可用区 1280×600
    const r = fitCentered(2000, 1000, 1440, 900, { x: 80, y: 150 });
    expect(r.w).toBe(1200);
    expect(r.h).toBe(600);
    expect(r.y).toBe(150);
    // 不放大小图
    expect(fitCentered(400, 300, 1440, 900, { x: 80, y: 150 }).w).toBe(400);
  });

  // 1000×800 视口的默认限宽与限高为 920×704。
  it.each([
    ['宽图受宽度限制', 2000, 1000, { w: 920, h: 460, x: 40, y: 170 }],
    ['高图受高度限制', 1000, 2000, { w: 352, h: 704, x: 324, y: 48 }],
    ['正方形图受较短边限制', 1000, 1000, { w: 704, h: 704, x: 148, y: 48 }],
  ])('%s', (_name, width, height, expected) => {
    expect(fitCentered(width, height, 1000, 800)).toEqual({
      w: expect.closeTo(expected.w, 5),
      h: expect.closeTo(expected.h, 5),
      x: expect.closeTo(expected.x, 5),
      y: expect.closeTo(expected.y, 5),
    });
  });

  it('小图保持原尺寸', () => {
    expect(fitCentered(300, 200, 1000, 800)).toEqual({ w: 300, h: 200, x: 350, y: 300 });
  });

  it('非正或非有限尺寸守卫为正尺寸，不产生 0/负数/NaN', () => {
    for (const [nw, nh] of [
      [0, 100],
      [-100, 100],
      [Number.NaN, 100],
      [100, 0],
    ]) {
      const r = fitCentered(nw, nh, 1000, 800);
      expect(Number.isFinite(r.x) && Number.isFinite(r.y)).toBe(true);
      expect(r.w).toBeGreaterThan(0);
      expect(r.h).toBeGreaterThan(0);
    }
  });
});

describe('transformFor', () => {
  it('居中态(base=target):scale=1,translate 到目标左上角', () => {
    const target: Rect = { x: 40, y: 170, w: 920, h: 460 };
    const t = transformFor(target, 920, 460);
    expect(t).toBe('translate(40px,170px) scale(1,1)');
  });

  it('缩小态(rect 比 base 小):scale<1', () => {
    // 原图位置小,base=居中尺寸 920x460
    const origin: Rect = { x: 100, y: 500, w: 400, h: 200 };
    const t = transformFor(origin, 920, 460);
    // 400/920 = 0.43478260869565216（JS 浮点完整精度）
    expect(t).toBe('translate(100px,500px) scale(0.43478260869565216,0.43478260869565216)');
  });

  it('baseW=0 守卫:scale 守卫为 1(不产生 NaN/Infinity)', () => {
    const rect: Rect = { x: 0, y: 0, w: 0, h: 0 };
    const t = transformFor(rect, 0, 0);
    expect(t).toBe('translate(0px,0px) scale(1,1)');
  });

  it('字符串格式为 translate(Xpx,Ypx) scale(SX,SY)', () => {
    const rect: Rect = { x: 10, y: 20, w: 100, h: 50 };
    const t = transformFor(rect, 200, 100);
    expect(t).toMatch(
      /^translate\(\d+(\.\d+)?px,\d+(\.\d+)?px\) scale\(\d+(\.\d+)?,\d+(\.\d+)?\)$/,
    );
  });
});

describe('matchesAspect', () => {
  it('布局盒与原图同比例：true', () => {
    expect(matchesAspect({ x: 0, y: 0, w: 400, h: 300 }, 800, 600)).toBe(true);
  });

  it('宽高比差恰为 2%：true；超出：false', () => {
    expect(matchesAspect({ x: 0, y: 0, w: 408, h: 300 }, 800, 600)).toBe(true);
    expect(matchesAspect({ x: 0, y: 0, w: 409, h: 300 }, 800, 600)).toBe(false);
  });

  it('正方形裁切的缩略图对 4:3 原图：false', () => {
    expect(matchesAspect({ x: 0, y: 0, w: 300, h: 300 }, 800, 600)).toBe(false);
  });

  it('布局盒或原图尺寸为 0：false', () => {
    expect(matchesAspect({ x: 0, y: 0, w: 400, h: 0 }, 800, 600)).toBe(false);
    expect(matchesAspect({ x: 0, y: 0, w: 400, h: 300 }, 0, 0)).toBe(false);
  });
});

describe('originalUrl', () => {
  it.each([
    ['/uploads/x.webp?w=800', '/uploads/x.webp'],
    ['uploads/x.webp?w=800', 'uploads/x.webp'],
    ['https://example.com/img.png?token=abc', 'https://example.com/img.png?token=abc'],
    ['http://example.com/img.png?w=800&sign=123', 'http://example.com/img.png?w=800&sign=123'],
    ['/uploads/x.webp', '/uploads/x.webp'],
    [null, ''],
    ['', ''],
  ] as const)('把 %j 解析为 %j', (url, expected) => {
    expect(originalUrl(url)).toBe(expected);
  });
});

describe('矩阵复合 matMultiply / matApply', () => {
  it('恒等矩阵不改变点', () => {
    const p = matApply(matIdentity(), 12, 34);
    expect(p.x).toBe(12);
    expect(p.y).toBe(34);
  });

  it('m∘n：先应用 n（T(10,0)·S(2) 把 (1,1) 映到 (12,2)）', () => {
    const m = matMultiply(matTranslate(10, 0), { a: 2, b: 0, c: 0, d: 2, e: 0, f: 0 });
    const p = matApply(m, 1, 1);
    expect(p.x).toBe(12);
    expect(p.y).toBe(2);
  });

  it('matRotateDeg(90) 吸附浮点噪声，x 轴正向顺时针转到 y 轴正向', () => {
    const r = matRotateDeg(90);
    expect(r.a).toBe(0);
    expect(r.b).toBe(1);
    expect(r.c).toBe(-1);
    expect(r.d).toBe(0);
    const p = matApply(r, 10, 0);
    expect(p.x).toBe(0);
    expect(p.y).toBe(10);
  });

  it('matToCss 输出 matrix() 且坐标保留 4 位小数', () => {
    expect(matToCss(matIdentity())).toBe('matrix(1, 0, 0, 1, 0, 0)');
    expect(matToCss(matTranslate(1.23456789, -2))).toBe('matrix(1, 0, 0, 1, 1.2346, -2)');
  });
});

describe('缩放/旋转/平移手势数学', () => {
  it('zoomAround 锚点不动：锚点下的像素缩放前后位置一致', () => {
    const m = zoomAround(matIdentity(), 2, 100, 50);
    const anchor = matApply(m, 100, 50);
    expect(anchor.x).toBeCloseTo(100, 6);
    expect(anchor.y).toBeCloseTo(50, 6);
    // 原点被拉远：相对锚点翻倍
    const origin = matApply(m, 0, 0);
    expect(origin.x).toBeCloseTo(-100, 6);
    expect(origin.y).toBeCloseTo(-50, 6);
  });

  it('panBy 在视觉空间附加位移', () => {
    const p = matApply(panBy(matIdentity(), 7, -3), 10, 10);
    expect(p.x).toBe(17);
    expect(p.y).toBe(7);
  });

  it('clampScale 钳到 [SCALE_MIN, SCALE_MAX]', () => {
    expect(clampScale(0.1)).toBe(SCALE_MIN);
    expect(clampScale(99)).toBe(SCALE_MAX);
    expect(clampScale(2)).toBe(2);
    expect(DOUBLE_CLICK_SCALE).toBeGreaterThan(SCALE_MIN);
    expect(DOUBLE_CLICK_SCALE).toBeLessThanOrEqual(SCALE_MAX);
  });

  it('缩放档位为 50%–300% 六档，按钮从任意倍率只走到相邻一档', () => {
    expect([SCALE_MIN, SCALE_MAX]).toEqual([0.5, 3]);
    expect(stepZoomLevel(1, 1)).toBe(1.5);
    expect(stepZoomLevel(1, -1)).toBe(0.75);
    // 捏合停在两档之间：放大到上一档、缩小到下一档
    expect(stepZoomLevel(1.2, 1)).toBe(1.5);
    expect(stepZoomLevel(1.2, -1)).toBe(1);
    // 端点不再走
    expect(stepZoomLevel(3, 1)).toBe(3);
    expect(stepZoomLevel(0.5, -1)).toBe(0.5);
  });

  it('逆时针旋转同样累计不取模', () => {
    expect(nextRotationDeg(0, -1)).toBe(-90);
    expect(normDeg(nextRotationDeg(0, -1))).toBe(270);
  });

  it('nextRotationDeg 累计步进不取模，normDeg 归一到 [0,360)', () => {
    expect(nextRotationDeg(0)).toBe(90);
    expect(nextRotationDeg(270)).toBe(360);
    expect(normDeg(360)).toBe(0);
    expect(normDeg(450)).toBe(90);
  });

  it('effectiveDims 仅在 90°/270° 交换宽高', () => {
    expect(effectiveDims(800, 600, 0)).toEqual({ w: 800, h: 600 });
    expect(effectiveDims(800, 600, 180)).toEqual({ w: 800, h: 600 });
    expect(effectiveDims(800, 600, 90)).toEqual({ w: 600, h: 800 });
    expect(effectiveDims(800, 600, 270)).toEqual({ w: 600, h: 800 });
  });

  it('wheelZoomFactor：每 100px 行程 ×1.2，行模式折算 ×16，暴冲钳制', () => {
    expect(wheelZoomFactor(-100, 0)).toBeCloseTo(1.2, 6);
    expect(wheelZoomFactor(100, 0)).toBeCloseTo(1 / 1.2, 6);
    expect(wheelZoomFactor(-10, 1)).toBeCloseTo(1.2 ** 1.6, 6);
    expect(wheelZoomFactor(-100000, 0)).toBe(1.7);
    expect(wheelZoomFactor(100000, 0)).toBe(0.6);
  });
});

describe('clampPanToViewport 平移边界', () => {
  // 视口 1000x1000，图 1000x500 → fit 920x460，居中于 (40,270)。
  // M0（rot=0）= translate(40,270)，布局盒 920x460。
  const vw = 1000;
  const vh = 1000;
  const fit = fitCentered(1000, 500, vw, vh);
  const m0 = matTranslate(fit.x, fit.y);

  it('fit 居中态无需修正（返回原矩阵）', () => {
    const user = matIdentity();
    expect(clampPanToViewport(user, m0, fit.w, fit.h, vw, vh)).toBe(user);
  });

  it('图小于视口的轴：视口内的平移原样保留', () => {
    // 竖直 460 < 1000：上移 15 后上缘 255，仍在视口内
    const user = matTranslate(0, -15);
    expect(clampPanToViewport(user, m0, fit.w, fit.h, vw, vh)).toBe(user);
  });

  it('图小于视口的轴：拖出视口会被钳回图边贴视口边', () => {
    // 竖直下拖 400 → 上缘 670、下缘 1130 > 1000，钳回下缘贴 1000；
    // 上拖 400 → 上缘 -130，钳回 0
    const down = matMultiply(
      clampPanToViewport(matTranslate(0, 400), m0, fit.w, fit.h, vw, vh),
      m0,
    );
    expect(matApply(down, 0, fit.h).y).toBeCloseTo(vh, 6);
    const up = matMultiply(clampPanToViewport(matTranslate(0, -400), m0, fit.w, fit.h, vw, vh), m0);
    expect(matApply(up, 0, 0).y).toBeCloseTo(0, 6);
  });

  it('放大后图宽超过视口：往右拖露出左黑边会被钳回图边贴视口边', () => {
    // 放大 2 倍后视觉宽 1840 > 1000，静止左缘 -420；往右拖 500 后左缘 +80 → 钳回 0
    const zoomed = zoomAround(matIdentity(), 2, vw / 2, vh / 2);
    const dragged = panBy(zoomed, 500, 0);
    const clamped = clampPanToViewport(dragged, m0, fit.w, fit.h, vw, vh);
    const total = matMultiply(clamped, m0);
    expect(matApply(total, 0, 0).x).toBeCloseTo(0, 6);
    expect(matApply(total, fit.w, 0).x).toBeGreaterThanOrEqual(vw - 0.0001);
  });
});
