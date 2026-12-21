// 桌面侧栏和移动端抽屉各有一份当前栏目。
const badges = document.querySelectorAll('.admin-nav-item[aria-current="page"] .admin-nav-count');

export function updateNavCount(text: string, alert = false) {
  for (const badge of badges) {
    badge.textContent = text;
    badge.classList.toggle('admin-nav-count-alert', alert);
  }
}
