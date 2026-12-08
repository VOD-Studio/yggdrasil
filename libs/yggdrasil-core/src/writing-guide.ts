export {};

const track = document.querySelector<HTMLElement>('.writing-config-tabs .segmented')!;
const thumb = track.querySelector<HTMLElement>('.segmented-thumb')!;
const tabs = [...track.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
const code = document.querySelector<HTMLElement>('.writing-config-code > code')!;
const configPath = document.querySelector<HTMLElement>('.writing-config-meta > code')!;
const docs = document.querySelector<HTMLAnchorElement>('.writing-config-foot a')!;
const configs = tabs.map((tab) => tab.dataset.config ?? code.textContent ?? '');
const configCopy = document.querySelector<HTMLButtonElement>('[data-copy="config"]')!;
const copyIcon = configCopy.firstElementChild!.cloneNode(true);
const checkIcon = document.querySelector<HTMLTemplateElement>('#writing-copy-check')!.content;
let selected = 0;
let selectionVersion = 0;

function measure() {
  const active = tabs[selected];
  if (!active.offsetWidth) {
    delete track.dataset.ready;
    thumb.style.opacity = '0';
    return;
  }
  thumb.style.transform = `translate(${active.offsetLeft}px, ${active.offsetTop}px)`;
  thumb.style.width = `${active.offsetWidth}px`;
  thumb.style.height = `${active.offsetHeight}px`;
  thumb.style.opacity = '1';
  track.dataset.ready = 'true';
}

function copyFeedback(button: HTMLButtonElement, copied?: boolean) {
  button.firstElementChild!.replaceWith(
    copied ? checkIcon.cloneNode(true) : copyIcon.cloneNode(true),
  );
  button.nextElementSibling!.textContent =
    copied === undefined ? ' ' : copied ? '已复制' : '复制失败，请下载或手动复制';
}

function select(next: number) {
  if (next === selected) return;
  const previous = tabs[selected];
  previous.setAttribute('aria-selected', 'false');
  delete previous.dataset.active;
  previous.tabIndex = -1;
  selected = next;
  const active = tabs[next];
  active.setAttribute('aria-selected', 'true');
  active.dataset.active = 'true';
  active.tabIndex = 0;

  const name = active.textContent;
  configPath.textContent = active.dataset.path ?? '';
  code.textContent = configs[next];
  code.parentElement!.setAttribute('aria-label', `${name} MCP 配置`);
  docs.href = active.dataset.help ?? '';
  docs.firstChild!.textContent = `${name} 文档`;
  selectionVersion++;
  copyFeedback(configCopy);
  measure();
}

for (const [index, tab] of tabs.entries()) {
  tab.addEventListener('click', () => select(index));
}
track.addEventListener('keydown', (event) => {
  let next: number;
  switch (event.key) {
    case 'ArrowLeft':
      next = (selected + tabs.length - 1) % tabs.length;
      break;
    case 'ArrowRight':
      next = (selected + 1) % tabs.length;
      break;
    case 'Home':
      next = 0;
      break;
    case 'End':
      next = tabs.length - 1;
      break;
    default:
      return;
  }
  event.preventDefault();
  select(next);
  tabs[next].focus();
});
new ResizeObserver(measure).observe(track);
measure();

const installPrompt = document.querySelector('.writing-install-prompt')!.textContent ?? '';
const download = document.querySelector<HTMLAnchorElement>('.writing-install a[download]')!;
async function copySkill(clipboard: Clipboard) {
  const source = fetch(download.href).then((response) => {
    if (!response.ok) throw new Error('技能文件下载失败');
    return response.text();
  });
  if (typeof ClipboardItem === 'function' && typeof clipboard.write === 'function') {
    // 在点击事件中发起写入，文件下载完成后再交付内容。
    await clipboard.write([
      new ClipboardItem({
        'text/plain': source.then((text) => new Blob([text], { type: 'text/plain' })),
      }),
    ]);
  } else {
    await clipboard.writeText(await source);
  }
}

for (const button of document.querySelectorAll<HTMLButtonElement>('[data-copy]')) {
  button.addEventListener('click', async () => {
    const version = selectionVersion;
    let copied = false;
    try {
      const clipboard = navigator.clipboard;
      if (clipboard) {
        if (button.dataset.copy === 'skill') await copySkill(clipboard);
        else await clipboard.writeText(button === configCopy ? configs[selected] : installPrompt);
        copied = true;
      }
    } catch {
      // 沿用按钮旁的失败提示，原文始终可选中或下载。
    }
    if (button !== configCopy || version === selectionVersion) copyFeedback(button, copied);
  });
}

const skill = document.querySelector<HTMLElement>('#skill-content')!;
const expand = document.querySelector('.writing-expand')!;
const toc = document.querySelector('.writing-toc')!;
function expandSkill() {
  skill.dataset.expanded = 'true';
  expand.remove();
}
expand.addEventListener('click', expandSkill);
toc.addEventListener('pointerdown', expandSkill);
toc.addEventListener('keydown', (event) => {
  if ((event as KeyboardEvent).key === 'Enter') expandSkill();
});
