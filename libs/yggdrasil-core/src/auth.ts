const form = document.querySelector<HTMLFormElement>('.auth-form');
if (form) bindAuthForm(form);

// 首屏脚本已经设好主题。停留在认证页面时，系统偏好仍可能变化。
const colorScheme = window.matchMedia('(prefers-color-scheme: dark)');
function syncSystemTheme() {
  const html = document.documentElement;
  if (html.dataset.themeMode === 'system') html.classList.toggle('dark', colorScheme.matches);
}
colorScheme.addEventListener('change', syncSystemTheme);
window.addEventListener('pageshow', syncSystemTheme);

type AuthReply = { success: boolean; message: string };
type ApiError = { code: string; message: unknown };

function template(id: string): DocumentFragment {
  return (document.getElementById(id) as HTMLTemplateElement).content.cloneNode(
    true,
  ) as DocumentFragment;
}

function bindAuthForm(form: HTMLFormElement): void {
  const registration = form.noValidate;
  const inputs = [...form.querySelectorAll('input')];
  const button = form.querySelector<HTMLButtonElement>('.auth-submit')!;
  const mascot = document.querySelector('.auth-mascot');
  const touched = new Set<HTMLInputElement>();
  const encoder = new TextEncoder();
  let alert: HTMLElement | undefined;

  function values() {
    const fieldValue = (name: string) =>
      (form.elements.namedItem(name) as HTMLInputElement | null)?.value ?? '';
    return {
      username: fieldValue('username'),
      email: fieldValue('email'),
      password: fieldValue('password'),
      confirm: fieldValue('confirm'),
    };
  }

  function validate() {
    const { username, email, password, confirm } = values();
    const usernameLength = encoder.encode(username).length;
    const passwordLength = encoder.encode(password).length;
    const errors = [
      usernameLength < 3 || usernameLength > 50
        ? '用户名长度需在 3–50 个字符之间'
        : !/^[\p{Alphabetic}\p{Number}_]+$/u.test(username)
          ? '只能包含字母、数字和下划线'
          : '',
      /^[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}$/i.test(email) ? '' : '邮箱格式不正确',
      passwordLength < 8 ? '密码至少 8 位' : passwordLength > 256 ? '密码不能超过 256 位' : '',
      password === confirm ? '' : '两次输入的密码不一致',
    ];
    for (const [i, input] of inputs.entries()) {
      const message = errors[i];
      if (!touched.has(input)) continue;
      const field = input.closest('.auth-field')!;
      let error = field.querySelector('.auth-error');
      if (!message) {
        error?.remove();
        input.removeAttribute('aria-invalid');
        input.removeAttribute('aria-describedby');
        continue;
      }
      if (!error) {
        error = document.createElement('p');
        error.className = 'auth-error';
        error.id = `${input.id}-error`;
        field.append(error);
        input.setAttribute('aria-invalid', 'true');
        input.setAttribute('aria-describedby', error.id);
      }
      error.textContent = message;
    }
    return errors.every((message) => !message);
  }

  function showAlert(message: string) {
    alert?.remove();
    alert = undefined;
    mascot?.classList.toggle('is-upset', Boolean(message));
    if (message) {
      const content = template('auth-error');
      alert = content.firstElementChild as HTMLElement;
      alert.querySelector('span')!.textContent = message;
      button.before(content);
    }
  }

  function loading(active: boolean) {
    for (const input of inputs) input.disabled = active;
    button.disabled = active;
    if (active) {
      button.setAttribute('aria-busy', 'true');
      button.append(template('auth-spinner'));
    } else {
      button.removeAttribute('aria-busy');
      button.querySelector('.btn-spinner')?.remove();
    }
  }

  if (registration) {
    form.addEventListener('input', validate);
    for (const input of inputs) {
      input.addEventListener('blur', () => {
        if (input.value) touched.add(input);
        validate();
      });
    }
  }

  for (const toggle of form.querySelectorAll<HTMLButtonElement>('.auth-eye')) {
    toggle.addEventListener('click', () => {
      const input = toggle.previousElementSibling as HTMLInputElement;
      const visible = input.type === 'password';
      input.type = visible ? 'text' : 'password';
      toggle.setAttribute('aria-pressed', String(visible));
      toggle.setAttribute('aria-label', visible ? '隐藏密码' : '显示密码');
      toggle.replaceChildren(template(visible ? 'auth-eye-closed' : 'auth-eye-open'));
    });
  }

  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    if (button.disabled) return;
    const { username, email, password } = values();
    if (registration) {
      for (const input of inputs) touched.add(input);
      showAlert('');
      if (!validate()) return;
    } else if (!username.trim() || !password) {
      showAlert('请填写用户名和密码。');
      return;
    }
    showAlert('');
    loading(true);
    const body = registration ? { username, email, password } : { username, password };
    const action = registration ? '注册失败' : '登录失败';
    try {
      const reply = await send(form.action, body, action);
      if (!reply.success) showAlert(reply.message);
      else if (registration) form.replaceWith(template('auth-success'));
      else location.assign('/admin');
    } finally {
      loading(false);
    }
  });
  document.documentElement.dataset.pageReady = 'true';
}

async function send(url: string, body: object, action: string): Promise<AuthReply> {
  let response: Response;
  try {
    response = await fetch(url, {
      method: 'POST',
      headers: { Accept: 'application/json', 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    });
  } catch {
    return { success: false, message: `${action}：网络连接中断，请检查网络后重试` };
  }

  const data: unknown = await response.json().catch(() => null);
  const reply = data && typeof data === 'object' ? (data as AuthReply | ApiError) : null;
  if (
    reply &&
    'success' in reply &&
    typeof reply.success === 'boolean' &&
    typeof reply.message === 'string'
  ) {
    return reply;
  }
  let reason = '';
  if (reply && 'code' in reply) {
    if (reply.code === 'unavailable') reason = '服务暂时不可用';
    else if (typeof reply.message === 'string') reason = reply.message.trim();
    else if (reply.code === 'framework') reason = responseFailure(response.status);
  } else {
    reason = responseFailure(response.status);
  }
  if (reason === '操作失败') reason = '';
  return { success: false, message: reason ? `${action}：${reason}` : `${action}，请稍后再试` };
}

function responseFailure(status: number): string {
  if (status === 413) return '内容超过服务器允许的大小';
  if (status === 429) return '请求过于频繁，请稍后再试';
  return '服务暂时不可用，请稍后再试';
}
