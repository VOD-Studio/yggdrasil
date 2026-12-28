//! 后台代码运行器。与阅读页共用编辑器、终端和执行协议。

use askama::Template;
use axum::extract::OriginalUri;
use axum::response::Response;
use axum::Extension;

use crate::api::{admin_stats, settings};
use crate::components::admin_layout::AdminPage;
use crate::models::{settings::RunnerSettings, user::SessionUser};
use crate::static_assets;
use crate::web::{article::Runnable, render, Document};

use super::{auth_error, AdminShell};

const LANGUAGES: [(&str, &str, &str); 5] = [
    (
        "python",
        "Python",
        "print('Hello from author sandbox')\nfor i in range(3):\n    print(f'line {i}')\n",
    ),
    (
        "node",
        "Node.js",
        "console.log('Hello from author sandbox');\n[0,1,2].forEach(i => console.log(`line ${i}`));\n",
    ),
    (
        "go",
        "Go",
        "package main\n\nimport \"fmt\"\n\nfunc main() {\n\tfmt.Println(\"Hello from author sandbox\")\n\tfor i := 0; i < 3; i++ {\n\t\tfmt.Printf(\"line %d\\n\", i)\n\t}\n}\n",
    ),
    (
        "rust",
        "Rust",
        "fn main() {\n    println!(\"Hello from author sandbox\");\n    for i in 0..3 {\n        println!(\"line {}\", i);\n    }\n}\n",
    ),
    (
        "bun",
        "Bun · TS",
        "const greeting: string = 'Hello from author sandbox';\nconsole.log(greeting);\n[0, 1, 2].forEach((i: number) => console.log(`line ${i}`));\n",
    ),
];

pub(super) async fn page(uri: OriginalUri, user: Option<Extension<SessionUser>>) -> Response {
    let Some(Extension(user)) = user else {
        return auth_error(uri, AdminPage::Runner);
    };
    let route = uri
        .0
        .path_and_query()
        .map_or(uri.0.path(), |route| route.as_str());
    let (limits, counts) = tokio::join!(
        async {
            let client = crate::db::pool::get_conn().await.ok()?;
            settings::load_runner_settings(&client).await.ok()
        },
        admin_stats::load_admin_nav_counts(),
    );
    render(&RunnerPage {
        doc: Document::new("Yggdrasil Blog", route),
        shell: AdminShell::new(AdminPage::Runner, Some(&user), counts.ok()),
        languages: LANGUAGES,
        runner: Runnable::new(0, LANGUAGES[0].0, LANGUAGES[0].2, None, ""),
        runner_css: static_assets::url(static_assets::RUNNER_CSS),
        runner_script: static_assets::url(static_assets::ARTICLE_RUNNER_JS),
        script: static_assets::url(static_assets::ADMIN_RUNNER_JS),
        limits,
    })
}

#[derive(Template)]
#[template(path = "admin/runner/admin_runner.html")]
struct RunnerPage<'a> {
    doc: Document<'a>,
    shell: AdminShell<'a>,
    languages: [(&'static str, &'static str, &'static str); 5],
    runner: Runnable<'static>,
    runner_css: String,
    runner_script: String,
    script: String,
    limits: Option<RunnerSettings>,
}

impl RunnerPage<'_> {
    fn cpu(&self, limits: &RunnerSettings) -> String {
        format!("{:.1}", limits.max_cpu_cores)
    }
}
