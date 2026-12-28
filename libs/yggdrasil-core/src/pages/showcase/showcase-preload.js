(() => {
  const script = document.currentScript;
  const catalog = script?.parentNode;
  if (!catalog || !window.MutationObserver) return;
  let laid = 0;
  let cachedRow = 0;
  let cachedGap = -1;
  function layout() {
    const grid = script.nextElementSibling;
    if (!grid || !window.matchMedia('(min-width: 901px)').matches) return;
    grid.classList.add('is-masonry');
    const parsed = document.readyState !== 'loading';
    if (!cachedRow) cachedRow = parseFloat(getComputedStyle(grid).gridAutoRows) || 4;
    const cards = grid.children;
    const pending = [];
    for (; laid < cards.length; laid++) {
      const card = cards[laid];
      if (!parsed && !card.nextElementSibling) break;
      if (!card.classList.contains('showcase-card')) continue;
      if (cachedGap < 0) cachedGap = parseFloat(getComputedStyle(card).marginBottom) || 0;
      pending.push([
        card,
        Math.ceil((card.getBoundingClientRect().height + cachedGap) / cachedRow),
      ]);
    }
    for (let i = 0; i < pending.length; i++) {
      pending[i][0].style.gridRowEnd = 'span ' + pending[i][1];
    }
  }
  if (document.readyState !== 'loading') return layout();
  const observer = new MutationObserver(layout);
  observer.observe(catalog, { childList: true, subtree: true });
  document.addEventListener(
    'DOMContentLoaded',
    () => {
      observer.disconnect();
      layout();
    },
    { once: true },
  );
})();
