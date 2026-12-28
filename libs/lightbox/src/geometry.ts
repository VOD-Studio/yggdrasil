export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

// 适配区域的对称边距（px）：图片绕视口中心适配，上下取顶栏与底栏中较高的一侧，
// 保证 fit 态不压住工具栏、图注与缩略条。缺省为视口的 4% / 6%。
export interface Inset {
  x: number;
  y: number;
}

// 计算图片在视口居中、contain 适配后的目标 rect。
// naturalW/H: 图片真实像素尺寸；vw/vh: 视口尺寸；inset: 适配区域边距。
export function fitCentered(
  naturalW: number,
  naturalH: number,
  vw: number,
  vh: number,
  inset?: Inset,
): Rect {
  var safeW = Number.isFinite(naturalW) && naturalW > 0 ? naturalW : 1;
  var safeH = Number.isFinite(naturalH) && naturalH > 0 ? naturalH : 1;
  var safeVw = Number.isFinite(vw) && vw > 0 ? vw : 1;
  var safeVh = Number.isFinite(vh) && vh > 0 ? vh : 1;
  var maxW = Math.max(1, safeVw - 2 * (inset ? inset.x : safeVw * 0.04));
  var maxH = Math.max(1, safeVh - 2 * (inset ? inset.y : safeVh * 0.06));
  var scale = Math.min(maxW / safeW, maxH / safeH, 1);
  var w = safeW * scale;
  var h = safeH * scale;
  return {
    x: (safeVw - w) / 2,
    y: (safeVh - h) / 2,
    w: w,
    h: h,
  };
}

// 把目标 rect 转成 transform 字符串。
// baseW/baseH 是 img 元素的布局尺寸（=居中目标尺寸），scale 相对它缩放。
// transform-origin 为 top left（见 CSS），translate 到 rect 左上角后 scale。
// - 居中态：scale=1（base 就是居中尺寸）
// - originRect 态：scale = originRect.w / base.w（缩小）
export function transformFor(rect: Rect, baseW: number, baseH: number): string {
  var sx = baseW > 0 ? rect.w / baseW : 1;
  var sy = baseH > 0 ? rect.h / baseH : 1;
  return 'translate(' + rect.x + 'px,' + rect.y + 'px) scale(' + sx + ',' + sy + ')';
}

// 缩略图布局盒与原图宽高比相差不超过 2% 时，transformFor 近似等比缩放，飞行全程不透明；
// 超出时（object-fit 裁切/留白的缩略图）非等比 scale 会把首帧压扁，改用透明度过渡遮住。
export const ASPECT_TOLERANCE = 0.02;
export function matchesAspect(rect: Rect, naturalW: number, naturalH: number): boolean {
  if (rect.w <= 0 || rect.h <= 0 || naturalW <= 0 || naturalH <= 0) return false;
  // 整数交叉相乘再相除：避免 (w/h)*(nh/nw) 的浮点误差把恰为 2% 的边界判成超出。
  return Math.abs(rect.w * naturalH - rect.h * naturalW) / (rect.h * naturalW) <= ASPECT_TOLERANCE;
}

// 原图 URL = data-src 去 query。data-src 形如 "/uploads/x.webp?w=800"。
// 外链 URL（如 https://... 或 http://...）完整保留 query 参数，防止剥离签名/Token 导致 403/404。
export function originalUrl(dataSrc: string | null): string {
  if (!dataSrc) return '';
  if (dataSrc.startsWith('/uploads/') || dataSrc.startsWith('uploads/')) {
    return dataSrc.split('?')[0];
  }
  return dataSrc;
}

// ============ 查看器操控：2D 矩阵与手势数学 ============
//
// 打开飞行用 transformFor（translate+scale，支持非均匀缩放）；
// 用户缩放/旋转/平移时，变换统一由 viewTransformCss 的定长同构函数列表表达：
//   translate(u.e,u.f) scale(u.s) translate(C) rotate(deg) scale(k) translate(−c)
// 其中 C=视口中心、c=布局盒中心（布局盒恒为未旋转 fit 尺寸，不随旋转交换），
// k=rotationFitScale（90°/270° 时把旋转后的视觉尺寸收回 fitCentered）。
// 关闭从实际绘制矩阵捕获姿态，另用同构列表将中心、缩放和最短归位角同时插值。
//
// 为什么不用 matrix()：CSS Transitions 对 matrix()↔matrix() 走「分解为
// translate/rotate/scale 各自线性插值再重组」，绕中心旋转所需的 pivot 补偿
// 混在 translate 槽里被线性化，过渡中点中心会甩出视口中心（曾偏离 ~124px）。
// 定长同构列表触发逐函数插值：translate 槽两端恒定，rotate 绕不动点
// 「布局盒中心→视口中心」进行，全程中心锁定。transform-origin 恒为 top left。
//
// M0（基态矩阵，仍用于 dragclose/clampPan 的几何计算）= T(C)·R·S(k)·T(−c)；
// M_user（用户矩阵）承载缩放锚点与平移，恒为无旋转相似（b=c=0, a=d）。
// 按钮/旋转/重置的动画用 transition，滚轮/拖拽直出（<200ms 响应）。

// 2D 仿射矩阵（等价 CSS matrix(a,b,c,d,e,f)）：x' = a·x + c·y + e，y' = b·x + d·y + f。
export interface Mat {
  a: number;
  b: number;
  c: number;
  d: number;
  e: number;
  f: number;
}

export function matIdentity(): Mat {
  return { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 };
}

export function matTranslate(x: number, y: number): Mat {
  return { a: 1, b: 0, c: 0, d: 1, e: x, f: y };
}

export function matScale(k: number): Mat {
  return { a: k, b: 0, c: 0, d: k, e: 0, f: 0 };
}

// 旋转（角度制，顺时针为正，与 CSS rotate 一致）。
// 90° 步进的 cos/sin 会产生 6e-17 级浮点噪声，吸附到 0，保证输出矩阵干净。
export function matRotateDeg(deg: number): Mat {
  const rad = (deg * Math.PI) / 180;
  const snap = (v: number): number => (Math.abs(v) < 1e-10 ? 0 : v);
  const cos = snap(Math.cos(rad));
  const sin = snap(Math.sin(rad));
  return { a: cos, b: sin, c: -sin, d: cos, e: 0, f: 0 };
}

// 矩阵复合 m ∘ n：点先被 n 变换，再被 m 变换（与 CSS transform 列表左→右一致）。
export function matMultiply(m: Mat, n: Mat): Mat {
  return {
    a: m.a * n.a + m.c * n.b,
    b: m.b * n.a + m.d * n.b,
    c: m.a * n.c + m.c * n.d,
    d: m.b * n.c + m.d * n.d,
    e: m.a * n.e + m.c * n.f + m.e,
    f: m.b * n.e + m.d * n.f + m.f,
  };
}

export function matApply(m: Mat, x: number, y: number): { x: number; y: number } {
  return { x: m.a * x + m.c * y + m.e, y: m.b * x + m.d * y + m.f };
}

const round4 = (v: number): number => Math.round(v * 1e4) / 1e4;

// 输出 CSS matrix()。坐标保留 4 位小数（约 0.0001px 精度），避免浮点尾数噪声。
export function matToCss(m: Mat): string {
  return `matrix(${round4(m.a)}, ${round4(m.b)}, ${round4(m.c)}, ${round4(m.d)}, ${round4(m.e)}, ${round4(m.f)})`;
}

// 以视口点 p 为锚点缩放：p 下的图像素在缩放前后保持不动。
export function zoomAround(user: Mat, k: number, px: number, py: number): Mat {
  return matMultiply(
    matTranslate(px, py),
    matMultiply(matScale(k), matMultiply(matTranslate(-px, -py), user)),
  );
}

// 平移（拖拽平移）：在视觉空间直接附加位移。
export function panBy(user: Mat, dx: number, dy: number): Mat {
  return matMultiply(matTranslate(dx, dy), user);
}

// ---- 缩放档位 ----

// 工具栏 ± 按钮与 +/- 键在这六档间步进；滚轮与捏合连续缩放，同样钳在两端之间。
export const ZOOM_LEVELS: readonly number[] = [0.5, 0.75, 1, 1.5, 2, 3];
export const SCALE_MIN = ZOOM_LEVELS[0]; // 相对 fit 的最小倍率
export const SCALE_MAX = ZOOM_LEVELS[ZOOM_LEVELS.length - 1]; // 相对 fit 的最大倍率
export const DOUBLE_CLICK_SCALE = 2.5; // 双击/双敲击放大的目标倍率
export const SCROLL_CLOSE_PX = 120; // 页面滚动缩回原图的行程
export const DRAG_CLOSE_PX = SCROLL_CLOSE_PX;
export const SCROLL_SETTLE_MS = 150; // 停止滚动多久后收尾
export const SCROLL_SETTLE_CLOSE = 0.35; // 停手时进度达到它则关闭，否则回弹
export const SCROLL_FLIGHT_MIN_MS = 120; // 滚动收尾飞行的最短时长
// 滚动收尾飞行的缓动：ease-out cubic，起步即有速度，接住滚动中的运动，不再慢起。
export function scrollFlightEase(t: number): number {
  return 1 - (1 - t) ** 3;
}

export function clampScale(s: number): number {
  return Math.min(SCALE_MAX, Math.max(SCALE_MIN, s));
}

// 从当前倍率走到相邻档位：dir=1 取第一个更大的档，dir=-1 取最后一个更小的档；
// 捏合停在两档之间时也只走一步。已在端点时返回原值。
export function stepZoomLevel(scale: number, dir: 1 | -1): number {
  const eps = 1e-3;
  if (dir > 0) return ZOOM_LEVELS.find((z) => z > scale + eps) ?? scale;
  return [...ZOOM_LEVELS].reverse().find((z) => z < scale - eps) ?? scale;
}

// 归一化到 [0, 360)。几何计算（fit/宽高互换）只看等效角。
export function normDeg(deg: number): number {
  return ((deg % 360) + 360) % 360;
}

// 累计旋转角步进（不取模，dir=-1 为逆时针）：CSS rotate() 按数值插值，270→360 才是顺时针 90°；
// 若取模成 270→0，过渡会反向空转 270°。
export function nextRotationDeg(deg: number, dir: 1 | -1 = 1): number {
  return deg + 90 * dir;
}

// 旋转后的适配缩放：布局盒恒为未旋转 fit 尺寸（不随旋转交换），
// 90°/270° 时视觉宽高互换，需缩小 k 使旋转后仍恰好 fitCentered。
// 布局盒与旋转后 fit 的宽高比互为倒数，两个比值相等，取 min 仅为浮点稳妥。
export function rotationFitScale(
  naturalW: number,
  naturalH: number,
  rot: number,
  vw: number,
  vh: number,
  inset?: Inset,
): number {
  if (normDeg(rot) % 180 === 0) return 1;
  const base = fitCentered(naturalW, naturalH, vw, vh, inset);
  const fit = fitCentered(naturalH, naturalW, vw, vh, inset);
  return Math.min(fit.w / base.h, fit.h / base.w);
}

export interface BaseViewGeometry {
  // 基态矩阵 M0 = T(视口中心)·R(rot)·S(k)·T(−布局盒中心)，origin top left。
  m0: Mat;
  // 旋转适配缩放（viewTransformCss 的第 5 槽）。
  k: number;
  // 布局盒尺寸 = 未旋转 fitCentered（旋转不变，消灭 width/height 瞬时跳变）。
  layoutW: number;
  layoutH: number;
  // 旋转后的视觉 fit rect（close/resize 的基准）。
  fit: Rect;
}

// 查看器基态几何：deg 可为累计角（≥360），内部归一。
export function baseViewGeometry(
  naturalW: number,
  naturalH: number,
  deg: number,
  vw: number,
  vh: number,
  inset?: Inset,
): BaseViewGeometry {
  const rot = normDeg(deg);
  const layout = fitCentered(naturalW, naturalH, vw, vh, inset);
  const rotated = rot % 180 !== 0;
  const fit = rotated ? fitCentered(naturalH, naturalW, vw, vh, inset) : layout;
  const k = rotated ? Math.min(fit.w / layout.h, fit.h / layout.w) : 1;
  const m0 = matMultiply(
    matTranslate(vw / 2, vh / 2),
    matMultiply(
      matRotateDeg(rot),
      matMultiply(matScale(k), matTranslate(-layout.w / 2, -layout.h / 2)),
    ),
  );
  return { m0, k, layoutW: layout.w, layoutH: layout.h, fit };
}

// 查看器变换的规范字符串：定长同构 6 函数列表（见模块头注释）。
// deg 用累计角（插值方向正确）；user 恒为无旋转相似（zoomAround/panBy/
// clampPanToViewport 保持 {a=s, b=0, c=0, d=s} 形）。坐标保留 4 位小数。
export function viewTransformCss(
  user: Mat,
  deg: number,
  k: number,
  layoutW: number,
  layoutH: number,
  vw: number,
  vh: number,
): string {
  return (
    `translate(${round4(user.e)}px, ${round4(user.f)}px) scale(${round4(user.a)}) ` +
    `translate(${round4(vw / 2)}px, ${round4(vh / 2)}px) rotate(${round4(deg)}deg) scale(${round4(k)}) ` +
    `translate(${round4(-layoutW / 2)}px, ${round4(-layoutH / 2)}px)`
  );
}

// 关闭飞行的实际绘制姿态：布局尺寸不受旋转影响，中心位于视口坐标系。
export interface FlightPose {
  layoutW: number;
  layoutH: number;
  centerX: number;
  centerY: number;
  scaleX: number;
  scaleY: number;
  deg: number;
}

// 现有绘制变换只有正向缩放、旋转和平移，没有斜切。
// 按累计角就近展开矩阵中的等效角，避免进行中的旋转关闭或回弹时绕整圈。
export function flightPoseFromMatrix(
  matrix: Mat,
  layoutW: number,
  layoutH: number,
  referenceDeg: number,
): FlightPose | null {
  if (
    !Number.isFinite(layoutW) ||
    layoutW <= 0 ||
    !Number.isFinite(layoutH) ||
    layoutH <= 0 ||
    !Number.isFinite(referenceDeg) ||
    !Number.isFinite(matrix.a) ||
    !Number.isFinite(matrix.b) ||
    !Number.isFinite(matrix.c) ||
    !Number.isFinite(matrix.d) ||
    !Number.isFinite(matrix.e) ||
    !Number.isFinite(matrix.f)
  )
    return null;

  const center = matApply(matrix, layoutW / 2, layoutH / 2);
  const scaleX = Math.hypot(matrix.a, matrix.b);
  const scaleY = (matrix.a * matrix.d - matrix.b * matrix.c) / scaleX;
  const angle = (Math.atan2(matrix.b, matrix.a) * 180) / Math.PI;
  const deg = angle + 360 * Math.round((referenceDeg - angle) / 360);
  if (
    !Number.isFinite(center.x) ||
    !Number.isFinite(center.y) ||
    !Number.isFinite(scaleX) ||
    scaleX <= 0 ||
    !Number.isFinite(scaleY) ||
    scaleY <= 0 ||
    !Number.isFinite(deg)
  )
    return null;

  return { layoutW, layoutH, centerX: center.x, centerY: center.y, scaleX, scaleY, deg };
}

// 普通关闭与滚动关闭共用六函数列表，起终点参数个数一致，保持 CSS 逐函数插值。
// 旋转回最近整圈（180° 平局遵循 Math.round），同时把中心和两个缩放值收回原图。
export function closeFlightTransform(from: FlightPose, to: Rect, progress: number): string {
  const t = Math.min(1, Math.max(0, progress));
  const cx = from.centerX + (to.x + to.w / 2 - from.centerX) * t;
  const cy = from.centerY + (to.y + to.h / 2 - from.centerY) * t;
  const sx = from.scaleX + (to.w / from.layoutW - from.scaleX) * t;
  const sy = from.scaleY + (to.h / from.layoutH - from.scaleY) * t;
  const deg = from.deg + (Math.round(from.deg / 360) * 360 - from.deg) * t;
  return (
    `translate(0px, 0px) scale(1) translate(${round4(cx)}px, ${round4(cy)}px) ` +
    `rotate(${round4(deg)}deg) scale(${round4(sx)}, ${round4(sy)}) ` +
    `translate(${round4(-from.layoutW / 2)}px, ${round4(-from.layoutH / 2)}px)`
  );
}

// 旋转后的有效视觉尺寸：90°/270° 时宽高互换（fit 计算用）。
export function effectiveDims(
  naturalW: number,
  naturalH: number,
  rot: number,
): { w: number; h: number } {
  return rot % 180 === 0 ? { w: naturalW, h: naturalH } : { w: naturalH, h: naturalW };
}

// 滚轮缩放缓冲：deltaMode 1 = 行滚动（×16 折算成像素），2 = 页滚动（×100）。
// 每 100px 滚轮行程对应 ×1.2 倍率；单次钳到 [0.6, 1.7] 防止触控板暴冲。
export function wheelZoomFactor(deltaY: number, deltaMode: number): number {
  const px = deltaMode === 1 ? deltaY * 16 : deltaMode === 2 ? deltaY * 100 : deltaY;
  const k = 1.2 ** (-px / 100);
  return Math.min(1.7, Math.max(0.6, k));
}

// 平移边界钳制：图大于视口的轴不允许露出黑边（图边贴视口边）；
// 图小于视口的轴可自由平移，但不允许移出视口（图边贴视口边为止）。
// 返回修正后的 user 矩阵。
export function clampPanToViewport(
  user: Mat,
  base: Mat,
  layoutW: number,
  layoutH: number,
  vw: number,
  vh: number,
): Mat {
  const total = matMultiply(user, base);
  const p1 = matApply(total, 0, 0);
  const p2 = matApply(total, layoutW, 0);
  const p3 = matApply(total, 0, layoutH);
  const p4 = matApply(total, layoutW, layoutH);
  const minX = Math.min(p1.x, p2.x, p3.x, p4.x);
  const maxX = Math.max(p1.x, p2.x, p3.x, p4.x);
  const minY = Math.min(p1.y, p2.y, p3.y, p4.y);
  const maxY = Math.max(p1.y, p2.y, p3.y, p4.y);

  const dx = clampAxis(minX, maxX, vw);
  const dy = clampAxis(minY, maxY, vh);
  if (dx === 0 && dy === 0) return user;
  return matMultiply(matTranslate(dx, dy), user);
}

// 单轴修正量：图比视口大时图边不得离开视口边（不露黑边）；图比视口小时
// 图边不得越过视口边（不移出视口）。两种情形都把 [min, max] 推回合法区间。
function clampAxis(min: number, max: number, size: number): number {
  const lo = Math.min(0, size - (max - min));
  const hi = Math.max(0, size - (max - min));
  return Math.min(hi, Math.max(lo, min)) - min;
}
