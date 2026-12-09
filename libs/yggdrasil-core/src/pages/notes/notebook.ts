export {};

const notebook = document.querySelector<HTMLElement>('[data-notebook]')!;
const endpoint = `/api/notes/book/${notebook.dataset.notebook}`;
let pending: AbortController | undefined;

window.addEventListener('pagehide', () => pending?.abort());

notebook.addEventListener('click', async (event) => {
  if (!(event.target instanceof Element)) return;
  const button = event.target.closest<HTMLButtonElement>('button[data-notebook-action]');
  if (!button || pending || button.disabled) return;

  const action = button.dataset.notebookAction;
  const page = Number(button.dataset.page ?? 1);
  const error = button.parentElement?.querySelector<HTMLElement>('.notes-more-error');
  const loading = button.parentElement?.querySelector<HTMLElement>('[data-notebook-retrying]');
  const spinner = button.querySelector<HTMLTemplateElement>('[data-notebook-spinner]')!;
  if (error) error.hidden = true;
  if (loading) loading.hidden = false;
  button.disabled = true;
  button.setAttribute('aria-busy', 'true');
  button.append(spinner.content.cloneNode(true));

  pending = new AbortController();
  const { signal } = pending;
  try {
    const entriesFailed = notebook.querySelector<HTMLElement>('[data-notebook-entries-failed]')
      ?.dataset.notebookEntriesFailed;
    const path =
      action === 'catalog'
        ? `catalog-html?entries_failed=${entriesFailed ?? 'false'}`
        : `entries-html?page=${page}`;
    const response = await fetch(`${endpoint}/${path}`, { signal });
    if (!response.ok) throw new Error('笔记本加载失败');
    const fragment = document.createElement('template');
    fragment.innerHTML = await response.text();
    if (signal.aborted) return;

    if (action === 'catalog') {
      const catalog = fragment.content.querySelector<HTMLElement>('[data-notebook-catalog]');
      if (!catalog) throw new Error('笔记本响应无效');
      document.title = catalog.dataset.title!;
      notebook.replaceChildren(catalog);
    } else if (action === 'listing') {
      const listing = fragment.content.querySelector('[data-notebook-listing]');
      if (!listing) throw new Error('笔记本目录响应无效');
      const start = listing.querySelector<HTMLTemplateElement>('[data-notebook-start]');
      if (start) notebook.querySelector('.notebook-header')?.append(start.content.cloneNode(true));
      notebook.querySelector('[data-notebook-listing]')!.replaceWith(listing);
    } else {
      const rows = fragment.content.querySelector<HTMLTemplateElement>('[data-notebook-rows]');
      const list = notebook.querySelector('.notebook-entries')!;
      if (!rows) throw new Error('笔记本条目响应无效');
      const arrived = rows.content.childElementCount;
      list.append(rows.content);
      if (!arrived || list.children.length >= Number(rows.dataset.total))
        button.parentElement?.remove();
      else button.dataset.page = String(page + 1);
    }
  } catch {
    if (error && !signal.aborted) error.hidden = false;
  } finally {
    pending = undefined;
    if (loading) loading.hidden = true;
    button.querySelector('.btn-spinner')?.remove();
    button.removeAttribute('aria-busy');
    button.disabled = false;
  }
});
