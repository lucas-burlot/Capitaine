//! Languages for syntax highlighting: which grammar a file gets, and the grammars the app adds to
//! those built into the component library (shared by the editor and the diff).

use gpui_kit::component::highlighter::{GrammarConfig, LanguageRegistry};

/// Adds the grammars the component library doesn't ship. Call once, before any file is shown.
pub fn register() {
    LanguageRegistry::singleton().register(
        "xml",
        &GrammarConfig::new(
            "xml",
            tree_sitter::Language::new(tree_sitter_xml::LANGUAGE_XML),
            vec![],
            tree_sitter_xml::XML_HIGHLIGHT_QUERY,
            "",
            "",
        ),
    );
}

/// Tree-sitter grammar for a file name (gpui-component's names, and the ones [`register`] adds).
pub fn language_for(path: &std::path::Path) -> &'static str {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    match name.as_str() {
        "makefile" | "gnumakefile" => return "make",
        "cmakelists.txt" => return "cmake",
        "dockerfile" => return "bash",
        _ if name.starts_with(".env") => return "bash",
        _ => {}
    }
    // The extension only: a file called `config` or `go` has none.
    match name.rsplit_once('.').map(|(_, extension)| extension).unwrap_or_default() {
        "rs" => "rust",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "json" | "jsonc" | "json5" => "json",
        "toml" => "toml",
        "md" | "markdown" | "mdx" => "markdown",
        "py" | "pyi" => "python",
        "go" => "go",
        "rb" | "rake" | "gemspec" => "ruby",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => "cpp",
        "cs" => "csharp",
        "css" | "scss" | "less" => "css",
        "html" | "htm" | "xhtml" | "vue" => "html",
        "svelte" => "svelte",
        "astro" => "astro",
        "sh" | "bash" | "zsh" | "fish" => "bash",
        "yml" | "yaml" => "yaml",
        "sql" => "sql",
        "php" => "php",
        "lua" => "lua",
        "swift" => "swift",
        "zig" => "zig",
        "scala" => "scala",
        "ex" | "exs" => "elixir",
        "graphql" | "gql" => "graphql",
        "proto" => "proto",
        "diff" | "patch" => "diff",
        "xml" | "svg" | "plist" | "xsd" | "xsl" | "xslt" | "xaml" | "axaml" | "csproj" | "vbproj" | "fsproj"
        | "props" | "targets" | "nuspec" | "resx" | "config" | "wsdl" | "rss" | "atom" | "kml" | "gpx"
        | "storyboard" | "xib" | "iml" => "xml",
        "erb" => "erb",
        "ejs" => "ejs",
        _ => "text",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn picks_xml_for_its_dialects_only() {
        assert_eq!(language_for(Path::new("pom.xml")), "xml");
        assert_eq!(language_for(Path::new("App.csproj")), "xml");
        assert_eq!(language_for(Path::new("Web.config")), "xml");
        assert_eq!(language_for(Path::new(".git/config")), "text");
    }

    #[test]
    fn registers_a_working_xml_grammar() {
        register();
        let config = LanguageRegistry::singleton().language("xml").expect("xml registered");
        let language = config.language.expect("xml grammar");
        // The highlight query must compile against this grammar, or nothing gets coloured.
        tree_sitter::Query::new(&language, &config.highlights).expect("xml highlight query");
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&language).expect("compatible grammar");
        let tree = parser.parse("<a href=\"x\">b</a>", None).expect("parsed");
        assert!(!tree.root_node().has_error());
    }
}
