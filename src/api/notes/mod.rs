//! 笔记的浏览器入口。认证适配后，统一调用 store 的版本与发布规则。
pub mod attachments;
pub(crate) mod owner;

/// 保留原有 Rust 模块路径。共享业务实现位于 [`crate::notes::store`]。
pub use crate::notes::store;
