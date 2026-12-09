#![recursion_limit = "256"]
#![doc(html_favicon_url = "/favicon.svg")]
//! Yggdrasil 的业务服务、Axum 路由与 HTML 模板。程序入口调用 [`startup::run`]。

pub mod api;
pub mod auth;
pub mod build_info;
pub mod cache;
pub mod components;
pub mod compression;
pub mod config;
pub mod db;
pub mod highlight;
pub mod infra;
pub mod mcp;
pub mod middleware;
pub mod models;
pub mod notes;
pub mod og;
pub mod routes;
pub mod shutdown;
pub mod ssr_cache;
pub mod startup;
pub mod static_assets;
pub mod tasks;
pub mod theme;
pub mod utils;
pub(crate) mod web;
