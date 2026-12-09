(() => {
  const script = document.currentScript;
  const catalog = script?.parentNode;
  if (!catalog || !window.MutationObserver) return;
  let laid = 0;
  function layout() {
    const grid = script.nextElementSibling;
    if (!grid || !window.matchMedia('(min-width: 901px)').matches) return;
    grid.classList.add('is-masonry');
    const parsed = document.readyState !== 'loading';
    const row = parseFloat(getComputedStyle(grid).gridAutoRows);
    const cards = grid.children;
    for (; laid < cards.length; laid++) {
      const card = cards[laid];
      if (!parsed && !card.nextElementSibling) break;
      if (!card.classList.contains('showcase-card')) continue;
      const height =
        card.getBoundingClientRect().height + parseFloat(getComputedStyle(card).marginBottom);
      card.style.gridRowEnd = 'span ' + Math.ceil(height / row);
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
