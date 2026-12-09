//! 登录和注册表单，初始页面由服务器一次渲染。

use askama::Template;
use axum::extract::OriginalUri;
use axum::http::Uri;
use axum::response::Response;
use axum::{routing::get, Router};

use crate::components::mascot::Mascot;
use crate::components::ui::IconName;
use crate::static_assets;

use super::{render, Document};

pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/login", get(login))
        .route("/register", get(register))
}

async fn login(OriginalUri(uri): OriginalUri) -> Response {
    auth_page(&uri, false)
}

async fn register(OriginalUri(uri): OriginalUri) -> Response {
    auth_page(&uri, true)
}

fn auth_page(uri: &Uri, register: bool) -> Response {
    let route = uri
        .path_and_query()
        .map_or(uri.path(), |route| route.as_str());
    let title = if register { "注册" } else { "登录" };
    let document_title = if register {
        "注册 · Yggdrasil"
    } else {
        "登录 · Yggdrasil"
    };
    let fields = if register {
        &REGISTER_FIELDS[..]
    } else {
        &LOGIN_FIELDS[..]
    };
    render(&AuthPage {
        doc: Document::new(document_title, route),
        title,
        action: if register { "register" } else { "login" },
        register,
        script: static_assets::url(static_assets::AUTH_JS),
        fields,
        back_icon: IconName::ArrowLeft,
        show_icon: IconName::Eye,
        hide_icon: IconName::EyeOff,
        error_icon: IconName::CircleAlert,
        loading_icon: IconName::LoaderCircle,
        mascot: Mascot::Curious.src(),
        upset_mascot: Mascot::Pout.src(),
    })
}

struct Field {
    name: &'static str,
    label: &'static str,
    kind: &'static str,
    autocomplete: &'static str,
    hint: &'static str,
}

const LOGIN_FIELDS: [Field; 2] = [
    Field {
        name: "username",
        label: "用户名或邮箱",
        kind: "text",
        autocomplete: "username",
        hint: "",
    },
    Field {
        name: "password",
        label: "密码",
        kind: "password",
        autocomplete: "current-password",
        hint: "",
    },
];

const REGISTER_FIELDS: [Field; 4] = [
    Field {
        name: "username",
        label: "用户名",
        kind: "text",
        autocomplete: "username",
        hint: "3–50 个字符",
    },
    Field {
        name: "email",
        label: "邮箱",
        kind: "email",
        autocomplete: "email",
        hint: "",
    },
    Field {
        name: "password",
        label: "密码",
        kind: "password",
        autocomplete: "new-password",
        hint: "至少 8 位",
    },
    Field {
        name: "confirm",
        label: "确认密码",
        kind: "password",
        autocomplete: "new-password",
        hint: "",
    },
];

#[derive(Template)]
#[template(path = "pages/auth/auth.html")]
struct AuthPage<'a> {
    doc: Document<'a>,
    title: &'static str,
    action: &'static str,
    register: bool,
    script: String,
    fields: &'static [Field],
    back_icon: IconName,
    show_icon: IconName,
    hide_icon: IconName,
    error_icon: IconName,
    loading_icon: IconName,
    mascot: &'static str,
    upset_mascot: &'static str,
}
