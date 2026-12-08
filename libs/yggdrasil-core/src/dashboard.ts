const day = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'];
const pad = (number: number) => String(number).padStart(2, '0');
const date = () => {
  const target = document.querySelector<HTMLElement>('[data-dash-greeting]');
  if (!target) return;
  const now = new Date();
  const hour = now.getHours();
  const greeting =
    hour < 5 || hour >= 18 ? '晚上好' : hour <= 10 ? '早上好' : hour <= 12 ? '中午好' : '下午好';
  target.textContent = `${greeting}，${target.dataset.dashGreeting}`;
  document.querySelector('[data-dash-date]')!.textContent =
    `${now.getMonth() + 1} 月 ${now.getDate()} 日 ${day[now.getDay()]}`;
  for (const element of document.querySelectorAll<HTMLTimeElement>('[data-dash-time]')) {
    const time = new Date(element.dateTime);
    const label = `${pad(time.getMonth() + 1)}-${pad(time.getDate())}`;
    element.textContent =
      element.dataset.dashTime === 'day'
        ? label
        : `${label} ${pad(time.getHours())}:${pad(time.getMinutes())}`;
  }
};

function hover(event: Event, active: boolean) {
  if (!(event.target instanceof Element)) return;
  const bar = event.target.closest<HTMLElement>('.dash-chart-col');
  if (!bar) return;
  const plot = bar.closest<HTMLElement>('.dash-chart-plot')!;
  if (active) {
    plot.dataset.hovering = 'true';
    bar.dataset.active = 'true';
  } else {
    delete plot.dataset.hovering;
    delete bar.dataset.active;
  }
  bar.querySelector<HTMLElement>('.dash-chart-tip')!.hidden = !active;
}
document.addEventListener('pointerover', (event) => hover(event, true));
document.addEventListener('pointerout', (event) => hover(event, false));
document.addEventListener('focusin', (event) => hover(event, true));
document.addEventListener('focusout', (event) => hover(event, false));

let busy = false;
document.addEventListener('click', async (event) => {
  if (!(event.target instanceof Element)) return;
  const button = event.target.closest<HTMLButtonElement>('[data-retry]');
  const dashboard = button?.closest('[data-dashboard]');
  if (!dashboard || !button || busy) return;
  busy = true;
  button.disabled = true;
  button.setAttribute('aria-busy', 'true');
  const spinner = button.querySelector<HTMLTemplateElement>('template');
  if (spinner) button.append(spinner.content.cloneNode(true));
  try {
    const response = await fetch('/admin/fragments/dashboard');
    if (!response.ok || response.redirected) throw new Error('仪表盘加载失败');
    const template = document.createElement('template');
    template.innerHTML = await response.text();
    const next = template.content.querySelector('[data-dashboard]');
    if (next) {
      const tiles = dashboard.querySelectorAll('.dash-tile');
      for (const [index, tile] of [...next.querySelectorAll('.dash-tile')].entries()) {
        if (tiles[index]?.querySelector('.skeleton')) tiles[index].replaceWith(tile);
      }
      const errors = dashboard.querySelector('.dash-tiles-error');
      const remaining = next.querySelector('.dash-tiles-error');
      if (errors && !remaining) errors.remove();
      for (const panel of dashboard.querySelectorAll('section[aria-labelledby]')) {
        if (panel.querySelector('[data-retry]')) {
          const source = next.querySelector(
            `section[aria-labelledby="${panel.getAttribute('aria-labelledby')}"]`,
          );
          if (source) panel.replaceWith(source);
        }
      }
      const currentSummary = dashboard.querySelector('.admin-page-head p');
      const newSummary = next.querySelector('.admin-page-head p');
      if (currentSummary?.childNodes.length === 1 && newSummary)
        currentSummary.replaceWith(newSummary);
      date();
    }
  } catch {
    // 保留当前各面板和重试入口。
  } finally {
    button.disabled = false;
    button.removeAttribute('aria-busy');
    button.querySelector('.btn-spinner')?.remove();
    busy = false;
  }
});

date();
