//! Which language server answers for which language, how it's started, and which folder it works
//! on. Capitaine installs none of them: it uses the one it finds, as a terminal would.

use std::path::{Path, PathBuf};

pub struct ServerSpec {
    /// What the header shows, and what to install.
    pub name: &'static str,
    /// The commands that start it, the first one installed wins.
    pub commands: &'static [(&'static str, &'static [&'static str])],
    /// The editor's languages it answers for (`ui::languages::language_for`).
    pub languages: &'static [&'static str],
    /// Files that mark a project's folder; `*.ext` matches any file with that extension.
    pub markers: &'static [&'static str],
    /// The outermost folder with a marker (a Cargo workspace), rather than the nearest one.
    pub outermost: bool,
    /// How to install it, for the header's tooltip.
    pub install: &'static str,
}

pub static SERVERS: &[ServerSpec] = &[
    ServerSpec {
        name: "rust-analyzer",
        commands: &[("rust-analyzer", &[])],
        languages: &["rust"],
        markers: &["Cargo.toml"],
        outermost: true,
        install: "rustup component add rust-analyzer",
    },
    ServerSpec {
        name: "typescript-language-server",
        commands: &[("typescript-language-server", &["--stdio"])],
        languages: &["typescript", "tsx", "javascript"],
        markers: &["tsconfig.json", "jsconfig.json", "package.json"],
        outermost: false,
        install: "npm i -g typescript typescript-language-server",
    },
    ServerSpec {
        name: "pyright",
        commands: &[("basedpyright-langserver", &["--stdio"]), ("pyright-langserver", &["--stdio"]), ("pylsp", &[])],
        languages: &["python"],
        markers: &["pyproject.toml", "pyrightconfig.json", "setup.py", "setup.cfg", "requirements.txt"],
        outermost: false,
        install: "npm i -g pyright",
    },
    ServerSpec {
        name: "gopls",
        commands: &[("gopls", &[])],
        languages: &["go"],
        markers: &["go.work", "go.mod"],
        outermost: true,
        install: "go install golang.org/x/tools/gopls@latest",
    },
    ServerSpec {
        name: "clangd",
        commands: &[("clangd", &[])],
        languages: &["c", "cpp"],
        markers: &["compile_commands.json", ".clangd", "CMakeLists.txt", "Makefile"],
        outermost: false,
        install: "installe le paquet clangd",
    },
    ServerSpec {
        name: "csharp-ls",
        commands: &[("csharp-ls", &[])],
        languages: &["csharp"],
        markers: &["*.sln", "*.slnx", "*.csproj"],
        outermost: false,
        install: "dotnet tool install -g csharp-ls",
    },
    ServerSpec {
        name: "bash-language-server",
        commands: &[("bash-language-server", &["start"])],
        languages: &["bash"],
        markers: &[],
        outermost: false,
        install: "npm i -g bash-language-server",
    },
    ServerSpec {
        name: "vscode-css-language-server",
        commands: &[("vscode-css-language-server", &["--stdio"])],
        languages: &["css"],
        markers: &["package.json"],
        outermost: false,
        install: "npm i -g vscode-langservers-extracted",
    },
    ServerSpec {
        name: "vscode-html-language-server",
        commands: &[("vscode-html-language-server", &["--stdio"])],
        languages: &["html"],
        markers: &["package.json"],
        outermost: false,
        install: "npm i -g vscode-langservers-extracted",
    },
    ServerSpec {
        name: "vscode-json-language-server",
        commands: &[("vscode-json-language-server", &["--stdio"])],
        languages: &["json"],
        markers: &["package.json"],
        outermost: false,
        install: "npm i -g vscode-langservers-extracted",
    },
    ServerSpec {
        name: "yaml-language-server",
        commands: &[("yaml-language-server", &["--stdio"])],
        languages: &["yaml"],
        markers: &[],
        outermost: false,
        install: "npm i -g yaml-language-server",
    },
    ServerSpec {
        name: "taplo",
        commands: &[("taplo", &["lsp", "stdio"])],
        languages: &["toml"],
        markers: &[],
        outermost: false,
        install: "cargo install taplo-cli --locked",
    },
    ServerSpec {
        name: "svelteserver",
        commands: &[("svelteserver", &["--stdio"])],
        languages: &["svelte"],
        markers: &["package.json"],
        outermost: false,
        install: "npm i -g svelte-language-server",
    },
    ServerSpec {
        name: "intelephense",
        commands: &[("intelephense", &["--stdio"])],
        languages: &["php"],
        markers: &["composer.json"],
        outermost: false,
        install: "npm i -g intelephense",
    },
    ServerSpec {
        name: "ruby-lsp",
        commands: &[("ruby-lsp", &[]), ("solargraph", &["stdio"])],
        languages: &["ruby"],
        markers: &["Gemfile"],
        outermost: false,
        install: "gem install ruby-lsp",
    },
    ServerSpec {
        name: "lua-language-server",
        commands: &[("lua-language-server", &[])],
        languages: &["lua"],
        markers: &[".luarc.json"],
        outermost: false,
        install: "installe le paquet lua-language-server",
    },
    ServerSpec {
        name: "zls",
        commands: &[("zls", &[])],
        languages: &["zig"],
        markers: &["build.zig"],
        outermost: false,
        install: "installe le paquet zls",
    },
    ServerSpec {
        name: "kotlin-language-server",
        commands: &[("kotlin-language-server", &[])],
        languages: &["kotlin"],
        markers: &["settings.gradle.kts", "settings.gradle", "build.gradle.kts", "build.gradle"],
        outermost: true,
        install: "installe le paquet kotlin-language-server",
    },
    ServerSpec {
        name: "sourcekit-lsp",
        commands: &[("sourcekit-lsp", &[])],
        languages: &["swift"],
        markers: &["Package.swift"],
        outermost: false,
        install: "fourni avec Xcode ou la toolchain Swift",
    },
];

/// The server for one of the editor's languages, if there's one.
pub fn server_for(language: &str) -> Option<&'static ServerSpec> {
    SERVERS.iter().find(|s| s.languages.contains(&language))
}

/// The `languageId` the server expects for a file.
pub fn language_id(path: &Path, language: &str) -> &'static str {
    let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match (language, extension.as_str()) {
        ("tsx", _) => "typescriptreact",
        ("javascript", "jsx") => "javascriptreact",
        ("css", "scss") => "scss",
        ("css", "less") => "less",
        ("bash", _) => "shellscript",
        ("rust", _) => "rust",
        ("typescript", _) => "typescript",
        ("javascript", _) => "javascript",
        ("python", _) => "python",
        ("go", _) => "go",
        ("c", _) => "c",
        ("cpp", _) => "cpp",
        ("csharp", _) => "csharp",
        ("css", _) => "css",
        ("html", _) => "html",
        ("json", "jsonc") => "jsonc",
        ("json", _) => "json",
        ("yaml", _) => "yaml",
        ("toml", _) => "toml",
        ("svelte", _) => "svelte",
        ("php", _) => "php",
        ("ruby", _) => "ruby",
        ("lua", _) => "lua",
        ("zig", _) => "zig",
        ("kotlin", _) => "kotlin",
        ("swift", _) => "swift",
        _ => "plaintext",
    }
}

/// The folder the server works on: the nearest (or outermost) one with a marker, without leaving
/// the git repository; else the repository; else the file's folder.
pub fn find_root(path: &Path, spec: &ServerSpec) -> PathBuf {
    let start = path.parent().unwrap_or(path);
    let mut found: Option<&Path> = None;
    let mut repository: Option<&Path> = None;
    for dir in start.ancestors() {
        if has_marker(dir, spec.markers) {
            found = Some(dir);
            if !spec.outermost {
                break;
            }
        }
        if dir.join(".git").exists() {
            repository = Some(dir);
            break;
        }
    }
    found.or(repository).unwrap_or(start).to_path_buf()
}

fn has_marker(dir: &Path, markers: &[&str]) -> bool {
    markers.iter().any(|marker| match marker.strip_prefix("*.") {
        Some(extension) => std::fs::read_dir(dir).is_ok_and(|entries| {
            entries.flatten().any(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case(extension)))
        }),
        None => dir.join(marker).exists(),
    })
}

/// The first of the server's commands that is installed, with its arguments.
pub fn resolve(spec: &ServerSpec) -> Option<(PathBuf, &'static [&'static str])> {
    spec.commands.iter().find_map(|(command, args)| {
        let names: Vec<String> = if cfg!(windows) {
            vec![format!("{command}.exe"), format!("{command}.cmd"), command.to_string()]
        } else {
            vec![command.to_string()]
        };
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        agents::cli::find_program(&names, agents::cli::user_path()).map(|program| (program, *args))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[&str]) -> PathBuf {
        let root = std::env::temp_dir()
            .join(format!("capitaine-lsp-{}", std::process::id()))
            .join(files.join("+").replace(['/', '.'], "_"));
        let _ = std::fs::remove_dir_all(&root);
        for file in files {
            let path = root.join(file);
            if file.ends_with('/') {
                std::fs::create_dir_all(&path).unwrap();
            } else {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, "").unwrap();
            }
        }
        root
    }

    #[test]
    fn finds_the_workspace_or_the_package() {
        let root = tree(&[
            ".git/",
            "Cargo.toml",
            "crates/a/Cargo.toml",
            "crates/a/src/lib.rs",
            "web/package.json",
            "web/src/app.ts",
        ]);
        let rust = server_for("rust").unwrap();
        assert_eq!(find_root(&root.join("crates/a/src/lib.rs"), rust), root);
        let ts = server_for("typescript").unwrap();
        assert_eq!(find_root(&root.join("web/src/app.ts"), ts), root.join("web"));
        // No marker: the repository.
        let bash = server_for("bash").unwrap();
        assert_eq!(find_root(&root.join("crates/a/src/lib.rs"), bash), root);
    }

    #[test]
    fn matches_markers_by_extension() {
        let root = tree(&[".git/", "src/App/App.csproj", "src/App/Program.cs"]);
        let cs = server_for("csharp").unwrap();
        assert_eq!(find_root(&root.join("src/App/Program.cs"), cs), root.join("src/App"));
    }

    #[test]
    fn names_languages_as_servers_expect() {
        assert_eq!(language_id(Path::new("App.tsx"), "tsx"), "typescriptreact");
        assert_eq!(language_id(Path::new("a.jsx"), "javascript"), "javascriptreact");
        assert_eq!(language_id(Path::new("a.scss"), "css"), "scss");
        assert!(server_for("markdown").is_none());
    }
}
