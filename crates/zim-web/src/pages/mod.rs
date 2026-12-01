//! Pages — each a route target. Pages compose `components`, are wrapped by a
//! `layouts` shell (in `routes::switch`), and reach vaults only through
//! the host's [`Backend`](crate::backend::Backend).

pub mod markdown_editor;
pub mod not_found;
pub mod vault;
pub mod vault_autosave;
pub mod vault_details;
pub mod vault_editor;
pub mod vault_file;
pub mod vault_history;
pub mod vault_history_view;
pub mod vault_palette;
pub mod vault_tree;
pub mod vaults;
pub mod workspace;
