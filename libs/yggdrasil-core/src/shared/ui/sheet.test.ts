/**
 * sheet 测试：钉住底部抽屉在 popover 之外补上的行为——打开时聚焦、把手点按与拖动、
 * 选中链接后收起。happy-dom 没有 popover，按元素打桩 :popover-open 与 hidePopover。
 */
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { dragOffset, initSheets } from './sheet';

let open = false;
let sheet: HTMLElement;
let handle: HTMLElement;
const hidePopover = vi.fn(() => {
  open = false;
});

function setup(body: string): void {
  document.body.innerHTML = `
    <button id="trigger" popovertarget="demo-sheet">打开</button>
    <div id="demo-sheet" class="sheet" popover="auto">
      <button class="sheet-handle" type="button"></button>
      <div class="sheet-body">${body}</div>
    </div>
    <a id="outside" href="/elsewhere">外面</a>`;
  sheet = document.getElementById('demo-sheet')!;
  handle = sheet.querySelector<HTMLElement>('.sheet-handle')!;
  const matches = sheet.matches.bind(sheet);
  Object.defineProperty(sheet, 'matches', {
    value: (selector: string) => (selector === ':popover-open' ? open : matches(selector)),
  });
  sheet.hidePopover = hidePopover;
  handle.setPointerCapture = vi.fn();
  handle.hasPointerCapture = () => true;
  handle.releasePointerCapture = vi.fn();
  open = true;
}

const toggle = (type: 'beforetoggle' | 'toggle', newState: 'open' | 'closed'): void => {
  sheet.dispatchEvent(Object.assign(new Event(type), { newState }));
};
const pointer = (target: Element, type: string, clientY = 100): void => {
  target.dispatchEvent(new PointerEvent(type, { bubbles: true, pointerId: 1, button: 0, clientY }));
};

beforeAll(() => initSheets());
beforeEach(() => {
  hidePopover.mockClear();
});

describe('dragOffset', () => {
  it('死区内与向上拖为 0，超出部分减去死区', () => {
    expect(dragOffset(100, 103)).toBe(0);
    expect(dragOffset(100, 90)).toBe(0);
    expect(dragOffset(100, 150)).toBe(46);
  });
});

describe('打开时聚焦', () => {
  it('当前项优先，没有时第一个链接或按钮', () => {
    setup('<a href="/a">甲</a><a href="/b" aria-current="page">乙</a>');
    toggle('toggle', 'open');
    expect(document.activeElement?.textContent).toBe('乙');

    setup('<p>说明</p><button type="button">第一项</button><a href="/c">丙</a>');
    toggle('toggle', 'open');
    expect(document.activeElement?.textContent).toBe('第一项');
  });

  it('打开前跳过进行中的视图过渡', () => {
    setup('<a href="/a">甲</a>');
    const skip = vi.fn();
    window.__skipViewTransition = skip;
    toggle('beforetoggle', 'open');
    expect(skip).toHaveBeenCalledTimes(1);
    toggle('beforetoggle', 'closed');
    expect(skip).toHaveBeenCalledTimes(1);
  });
});

describe('把手', () => {
  it('点按关闭，键盘激活同样关闭', () => {
    setup('<a href="/a">甲</a>');
    pointer(handle, 'pointerdown');
    pointer(handle, 'pointerup');
    handle.click();
    expect(hidePopover).toHaveBeenCalledTimes(1);

    open = true;
    handle.click();
    expect(hidePopover).toHaveBeenCalledTimes(2);
  });

  it('下拖跟手，超过 80px 松手关闭并吞掉随后的 click', () => {
    setup('<a href="/a">甲</a>');
    pointer(handle, 'pointerdown', 100);
    pointer(handle, 'pointermove', 150);
    expect(sheet.dataset.dragging).toBe('true');
    expect(sheet.style.transform).toBe('translateY(46px)');
    pointer(handle, 'pointermove', 200);
    pointer(handle, 'pointerup', 200);
    expect(hidePopover).toHaveBeenCalledTimes(1);
    expect(sheet.dataset.dragging).toBeUndefined();
    expect(sheet.style.transform).toBe('');

    open = true;
    handle.click();
    expect(hidePopover, '拖动后的 click 不再关一次').toHaveBeenCalledTimes(1);
  });

  it('没拖过阈值弹回，不关闭', () => {
    setup('<a href="/a">甲</a>');
    pointer(handle, 'pointerdown', 100);
    pointer(handle, 'pointermove', 140);
    pointer(handle, 'pointerup', 140);
    handle.click();
    expect(hidePopover).not.toHaveBeenCalled();
    expect(sheet.style.transform).toBe('');

    // 下一次按下重新计：这次是点按，照常关闭。
    pointer(handle, 'pointerdown');
    pointer(handle, 'pointerup');
    handle.click();
    expect(hidePopover).toHaveBeenCalledTimes(1);
  });
});

describe('选中链接后收起', () => {
  it('抽屉内容里的链接 click 收起，pointerup 不提前收起，其他位置与修饰键点击不收', () => {
    setup('<p id="note">说明</p><a id="inside" href="#s1"><span>第一节</span></a>');
    const span = sheet.querySelector<HTMLElement>('#inside span')!;
    const link = document.getElementById('inside')!;

    pointer(span, 'pointerup');
    expect(hidePopover, '触摸屏在 pointerup 后才合成 click，不能提前关抽屉').not.toHaveBeenCalled();

    document.getElementById('note')!.click();
    document.getElementById('outside')!.click();
    expect(hidePopover).not.toHaveBeenCalled();

    span.dispatchEvent(new MouseEvent('click', { bubbles: true, button: 0, ctrlKey: true }));
    expect(hidePopover).not.toHaveBeenCalled();

    // 即使同在 window 捕获阶段的 anchor-click 调用 stopPropagation，抽屉仍应收到 click 并收起。
    const stopAnchor = (event: MouseEvent) => {
      event.stopPropagation();
      event.preventDefault();
    };
    window.addEventListener('click', stopAnchor, true);
    try {
      span.click();
      expect(hidePopover).toHaveBeenCalledTimes(1);

      open = true;
      link.click();
      expect(hidePopover).toHaveBeenCalledTimes(2);
    } finally {
      window.removeEventListener('click', stopAnchor, true);
    }
  });

  it('点击叠在抽屉上的预览链接时保留抽屉', () => {
    setup('<dialog open><a href="#s1">第一节</a></dialog>');
    const link = sheet.querySelector<HTMLAnchorElement>('a')!;
    link.addEventListener('click', (event) => event.preventDefault());
    link.click();
    expect(hidePopover).not.toHaveBeenCalled();
  });
});
