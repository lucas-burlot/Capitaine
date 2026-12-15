//! The editor's side of its language server: what it asks the server for (hover, definition),
//! and where a definition in another file opens.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::input::{DefinitionProvider, HoverProvider, Rope, RopeExt};
use gpui_kit::*;

/// Answers the editor's hover and definition requests from the file's language server.
pub(crate) struct Providers(pub Arc<lsp::Document>);

impl HoverProvider for Providers {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Option<lsp_types::Hover>>> {
        let position = text.offset_to_position(offset);
        // The server must see the text the mouse is on.
        self.0.sync(&text.to_string());
        let request = self.0.hover(position);
        cx.background_executor().spawn(async move { request.await.map_err(anyhow::Error::msg) })
    }
}

impl DefinitionProvider for Providers {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<anyhow::Result<Vec<lsp_types::LocationLink>>> {
        let position = text.offset_to_position(offset);
        self.0.sync(&text.to_string());
        let request = self.0.definition(position);
        cx.background_executor().spawn(async move { request.await.map_err(anyhow::Error::msg) })
    }
}

/// Where a definition is: another file, 1-based line and column.
pub(crate) fn elsewhere(params: &lsp_types::ShowDocumentParams) -> Option<(PathBuf, u32, u32)> {
    let path = lsp::text::uri_to_path(params.uri.as_str())?;
    let start = params.selection.map(|r| r.start).unwrap_or_default();
    Some((path, start.line + 1, start.character + 1))
}
