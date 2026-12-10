//! 生成页面脚本登记，并采集 Git、Rust 和编译时间供服务端读取。
//!
//! 设计取舍见 src/build_info.rs 顶部注释。要点:
//! - git 不可用(非仓库 / tarball 构建)时降级为 "unknown",不 fail the build。
//! - 声明 rerun-if-changed=.git/HEAD,否则 cargo 默认仅在 build.rs 自身变化时
//!   重跑,会导致打印的还是旧 hash。
//! - 三级取值:编译期环境变量(`YGG_BUILD_*`,CI / docker --build-arg 注入)
//!   → 本地 `git` 命令 → `"unknown"`。Docker 构建时 `.git/` 不进构建上下文
//!   (`.dockerignore` 排除),靠 Makefile 在宿主采集后用 `--build-arg` 透传。

use std::{collections::HashSet, env, fmt::Write, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // 切换提交 / 分支后重新采集(读取 .git/HEAD 指向的新 ref)。
    println!("cargo:rerun-if-changed=.git/HEAD");
    // 工作区脏状态变化时 describe 的 --dirty 后缀也会变,重跑一次。
    println!("cargo:rerun-if-changed=.git/index");

    generate_page_scripts();
    generate_early_navigation();

    set_env(
        "YGG_BUILD_GIT_DESCRIBE",
        env_or_git(
            "YGG_BUILD_GIT_DESCRIBE",
            &["describe", "--tags", "--always", "--dirty"],
        ),
    );
    set_env(
        "YGG_BUILD_GIT_HASH",
        env_or_git("YGG_BUILD_GIT_HASH", &["rev-parse", "HEAD"]),
    );
    set_env(
        "YGG_BUILD_GIT_COMMIT_DATE",
        env_or_git(
            "YGG_BUILD_GIT_COMMIT_DATE",
            &["log", "-1", "--format=%cd", "--date=iso-strict"],
        ),
    );
    set_env("YGG_BUILD_RUSTC_VERSION", rustc_version());
    // 编译时刻(Unix 秒)。std 无 ISO 8601 格式化,存秒数由运行时 chrono 解析。
    set_env("YGG_BUILD_TIME", build_time_unix());
}

#[derive(serde::Deserialize)]
struct PageScript {
    file: String,
    description: Option<String>,
}

fn generate_page_scripts() {
    const MANIFEST: &str = "libs/yggdrasil-core/entries.json";
    println!("cargo:rerun-if-changed={MANIFEST}");
    let contents = fs::read_to_string(MANIFEST).expect("读取页面脚本清单");
    let entries: Vec<PageScript> = serde_json::from_str(&contents).expect("解析页面脚本清单");
    let mut names = HashSet::with_capacity(entries.len());
    let mut result = String::from("page_scripts! {\n");
    for entry in entries {
        let file = &entry.file;
        assert!(
            file.split('-').all(|part| !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit()))
                && file.as_bytes()[0].is_ascii_lowercase()
                && names.insert(file.clone()),
            "页面脚本名称无效或重复：{file}"
        );
        if let Some(description) = entry.description {
            writeln!(result, "    #[doc = {description:?}]").unwrap();
        }
        let name = file.replace('-', "_").to_ascii_uppercase();
        let path = format!("/yggdrasil-core/yggdrasil-{file}.js");
        writeln!(result, "    {name}_JS => {path:?},").unwrap();
    }
    result.push_str("}\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo 输出目录"));
    fs::write(out.join("page_scripts.rs"), result).expect("写入页面脚本登记");
}

/// 编译期压缩内联在每页 `<head>` 中的跨文档过渡脚本；无 Bun 环境时回退原文件。
fn generate_early_navigation() {
    const SOURCE: &str = "libs/yggdrasil-core/src/shared/navigation/early-navigation.js";
    println!("cargo:rerun-if-changed={SOURCE}");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo 输出目录"));
    let target = out.join("early-navigation.min.js");
    let minified = Command::new("bun")
        .args(["build", SOURCE, "--target=browser", "--minify"])
        .output()
        .ok()
        .filter(|output| output.status.success() && !output.stdout.is_empty())
        .and_then(|output| String::from_utf8(output.stdout).ok());
    let contents = match minified {
        Some(text) => text,
        None => fs::read_to_string(SOURCE).expect("读取 early-navigation.js"),
    };
    fs::write(target, contents.trim()).expect("写入 early-navigation.min.js");
}

/// 注入一个编译期环境变量。
fn set_env(key: &str, value: String) {
    println!("cargo:rustc-env={key}={value}");
}

/// 三级取值:`YGG_BUILD_<KEY>` 环境变量 → 本地 git 命令 → `"unknown"`。
///
/// - 第一级优先 `std::env::var`(Docker 构建时由 `--build-arg` → `ARG` → `ENV`
///   注入到 build.rs 进程环境),非空即采用——这是 Docker 构建唯一能拿到 git
///   信息的通道(`.git/` 被 `.dockerignore` 排除,容器内没有仓库可查)。
/// - 第二级落回本地 `git` 命令(本地 `cargo build` / 非 Docker CI 走这条)。
/// - 兜底 `"unknown"`(tarball 构建、git 未安装等)。
fn env_or_git(env_key: &str, git_args: &[&str]) -> String {
    if let Ok(v) = std::env::var(env_key) {
        let v = v.trim();
        if !v.is_empty() {
            return v.to_string();
        }
    }
    git_output(git_args).unwrap_or_else(|| "unknown".into())
}

/// 执行一条 git 命令,返回 trim 后的 stdout。失败返回 None(降级路径)。
fn git_output(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout)
        .ok()?
        .trim()
        .to_string()
        .into()
}

/// `rustc --version`,采集编译工具链。
fn rustc_version() -> String {
    Command::new("rustc")
        .arg("--version")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "unknown".into())
}

/// 编译时刻(Unix 秒)。
fn build_time_unix() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".into())
}
