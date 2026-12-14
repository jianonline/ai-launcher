//! 界面子模块：按功能区拆分自原 main.rs。

pub(crate) mod helpers;
pub(crate) mod library;
mod logs;
pub(crate) mod panels;
mod settings;
mod tune;

pub(crate) use helpers::*;
pub(crate) use library::{DuplicateCompanionGroup, ScannedModel};
