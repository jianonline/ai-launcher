//! 界面子模块：按功能区拆分自原 main.rs。

mod helpers;
mod library;
mod logs;
mod panels;
mod settings;
mod tune;

pub(crate) use helpers::*;
pub(crate) use library::{DuplicateCompanionGroup, ScannedModel};
