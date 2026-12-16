//! Which language server answers for which language, how it's started, which folder it works on,
//! and how Capitaine installs it when the machine has none (see `install`).

use std::path::{Path, PathBuf};

pub struct ServerSpec {
    /// What the header shows.
    pub name: &'static str,
    /// The commands that start it, the first one installed wins.
    pub commands: &'static [(&'static str, &'static [&'static str])],
    /// The editor's languages it answers for (`ui::languages::language_for`).
    pub languages: &'static [&'static str],
    /// Files that mark a project's folder; `*.ext` matches any file with that extension.
    pub markers: &'static [&'static str],
    /// The outermost folder with a marker (a Cargo workspace), rather than the nearest one.
    pub outermost: bool,
    /// How to install it by hand, for the header's tooltip.
    pub install: &'static str,
    /// How Capitaine installs it itself, when the machine has none.
    pub managed: Option<Managed>,
    /// Run `<command> --version` before trusting one found on the machine: a rustup proxy
    /// stands there for rust-analyzer even when the component isn't installed.
    pub probe: bool,
    /// The `initializationOptions` it's started with, from where its program is.
    pub initialization: Option<fn(&Path) -> serde_json::Value>,
}

/// A server Capitaine installs in its data folder (`<data>/lsp/<dir>`).
pub struct Managed {
    /// Its folder there; servers from the same package share it.
    pub dir: &'static str,
    /// Which of the spec's commands the installation provides.
    pub command: &'static str,
    pub method: Method,
}

pub enum Method {
    /// npm packages, installed with the machine's Node (or one Capitaine downloads).
    Npm(&'static [&'static str]),
    /// A release's archive on GitHub, the asset for this system.
    GitHub { repo: &'static str, assets: &'static [Asset] },
    /// `go install <package>`: Go is there when one writes Go.
    Go(&'static str),
    /// `dotnet tool install <tool>`: likewise .NET.
    Dotnet(&'static str),
}

/// A release asset: its name starts and ends so, for this system (`*`: any architecture).
pub struct Asset {
    pub os: &'static str,
    pub arch: &'static str,
    pub prefix: &'static str,
    pub suffix: &'static str,
}

const fn asset(os: &'static str, arch: &'static str, prefix: &'static str, suffix: &'static str) -> Asset {
    Asset { os, arch, prefix, suffix }
}

const fn npm(dir: &'static str, command: &'static str, packages: &'static [&'static str]) -> Option<Managed> {
    Some(Managed { dir, command, method: Method::Npm(packages) })
}

pub static SERVERS: &[ServerSpec] = &[
    ServerSpec {
        name: "rust-analyzer",
        commands: &[("rust-analyzer", &[])],
        languages: &["rust"],
        markers: &["Cargo.toml"],
        outermost: true,
        install: "rustup component add rust-analyzer",
        managed: Some(Managed {
            dir: "rust-analyzer",
            command: "rust-analyzer",
            method: Method::GitHub {
                repo: "rust-lang/rust-analyzer",
                assets: &[
                    asset("linux", "x86_64", "rust-analyzer-x86_64-unknown-linux-gnu.gz", ""),
                    asset("linux", "aarch64", "rust-analyzer-aarch64-unknown-linux-gnu.gz", ""),
                    asset("macos", "x86_64", "rust-analyzer-x86_64-apple-darwin.gz", ""),
                    asset("macos", "aarch64", "rust-analyzer-aarch64-apple-darwin.gz", ""),
                    asset("windows", "x86_64", "rust-analyzer-x86_64-pc-windows-msvc.zip", ""),
                    asset("windows", "aarch64", "rust-analyzer-aarch64-pc-windows-msvc.zip", ""),
                ],
            },
        }),
        probe: true,
        initialization: None,
    },
    ServerSpec {
        name: "typescript-language-server",
        commands: &[("typescript-language-server", &["--stdio"])],
        languages: &["typescript", "tsx", "javascript"],
        markers: &["tsconfig.json", "jsconfig.json", "package.json"],
        outermost: false,
        install: "npm i -g typescript typescript-language-server",
        managed: npm(
            "typescript-language-server",
            "typescript-language-server",
            // TypeScript 7 is native (Go) and has no `tsserver.js`: the server needs 6.
            &["typescript-language-server", "typescript@6"],
        ),
        probe: false,
        initialization: Some(typescript_options),
    },
    ServerSpec {
        name: "pyright",
        commands: &[("basedpyright-langserver", &["--stdio"]), ("pyright-langserver", &["--stdio"]), ("pylsp", &[])],
        languages: &["python"],
        markers: &["pyproject.toml", "pyrightconfig.json", "setup.py", "setup.cfg", "requirements.txt"],
        outermost: false,
        install: "npm i -g pyright",
        managed: npm("pyright", "pyright-langserver", &["pyright"]),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "gopls",
        commands: &[("gopls", &[])],
        languages: &["go"],
        markers: &["go.work", "go.mod"],
        outermost: true,
        install: "go install golang.org/x/tools/gopls@latest",
        managed: Some(Managed {
            dir: "gopls",
            command: "gopls",
            method: Method::Go("golang.org/x/tools/gopls@latest"),
        }),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "clangd",
        commands: &[("clangd", &[])],
        languages: &["c", "cpp"],
        markers: &["compile_commands.json", ".clangd", "CMakeLists.txt", "Makefile"],
        outermost: false,
        install: "installe le paquet clangd",
        managed: Some(Managed {
            dir: "clangd",
            command: "clangd",
            method: Method::GitHub {
                repo: "clangd/clangd",
                assets: &[
                    asset("linux", "x86_64", "clangd-linux-", ".zip"),
                    asset("macos", "*", "clangd-mac-", ".zip"),
                    asset("windows", "x86_64", "clangd-windows-", ".zip"),
                ],
            },
        }),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "csharp-ls",
        commands: &[("csharp-ls", &[])],
        languages: &["csharp"],
        markers: &["*.sln", "*.slnx", "*.csproj"],
        outermost: false,
        install: "dotnet tool install -g csharp-ls",
        managed: Some(Managed { dir: "csharp-ls", command: "csharp-ls", method: Method::Dotnet("csharp-ls") }),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "bash-language-server",
        commands: &[("bash-language-server", &["start"])],
        languages: &["bash"],
        markers: &[],
        outermost: false,
        install: "npm i -g bash-language-server",
        managed: npm("bash-language-server", "bash-language-server", &["bash-language-server"]),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "vscode-css-language-server",
        commands: &[("vscode-css-language-server", &["--stdio"])],
        languages: &["css"],
        markers: &["package.json"],
        outermost: false,
        install: "npm i -g vscode-langservers-extracted",
        managed: npm("vscode-langservers-extracted", "vscode-css-language-server", &["vscode-langservers-extracted"]),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "vscode-html-language-server",
        commands: &[("vscode-html-language-server", &["--stdio"])],
        languages: &["html"],
        markers: &["package.json"],
        outermost: false,
        install: "npm i -g vscode-langservers-extracted",
        managed: npm("vscode-langservers-extracted", "vscode-html-language-server", &["vscode-langservers-extracted"]),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "vscode-json-language-server",
        commands: &[("vscode-json-language-server", &["--stdio"])],
        languages: &["json"],
        markers: &["package.json"],
        outermost: false,
        install: "npm i -g vscode-langservers-extracted",
        managed: npm("vscode-langservers-extracted", "vscode-json-language-server", &["vscode-langservers-extracted"]),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "yaml-language-server",
        commands: &[("yaml-language-server", &["--stdio"])],
        languages: &["yaml"],
        markers: &[],
        outermost: false,
        install: "npm i -g yaml-language-server",
        managed: npm("yaml-language-server", "yaml-language-server", &["yaml-language-server"]),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "taplo",
        commands: &[("taplo", &["lsp", "stdio"])],
        languages: &["toml"],
        markers: &[],
        outermost: false,
        install: "cargo install taplo-cli --locked",
        managed: Some(Managed {
            dir: "taplo",
            command: "taplo",
            method: Method::GitHub {
                repo: "tamasfe/taplo",
                assets: &[
                    asset("linux", "x86_64", "taplo-linux-x86_64.gz", ""),
                    asset("linux", "aarch64", "taplo-linux-aarch64.gz", ""),
                    asset("macos", "x86_64", "taplo-darwin-x86_64.gz", ""),
                    asset("macos", "aarch64", "taplo-darwin-aarch64.gz", ""),
                    asset("windows", "x86_64", "taplo-windows-x86_64.zip", ""),
                    asset("windows", "aarch64", "taplo-windows-aarch64.zip", ""),
                ],
            },
        }),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "svelteserver",
        commands: &[("svelteserver", &["--stdio"])],
        languages: &["svelte"],
        markers: &["package.json"],
        outermost: false,
        install: "npm i -g svelte-language-server",
        managed: npm("svelte-language-server", "svelteserver", &["svelte-language-server"]),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "intelephense",
        commands: &[("intelephense", &["--stdio"])],
        languages: &["php"],
        markers: &["composer.json"],
        outermost: false,
        install: "npm i -g intelephense",
        managed: npm("intelephense", "intelephense", &["intelephense"]),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "ruby-lsp",
        commands: &[("ruby-lsp", &[]), ("solargraph", &["stdio"])],
        languages: &["ruby"],
        markers: &["Gemfile"],
        outermost: false,
        install: "gem install ruby-lsp",
        managed: None,
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "lua-language-server",
        commands: &[("lua-language-server", &[])],
        languages: &["lua"],
        markers: &[".luarc.json"],
        outermost: false,
        install: "installe le paquet lua-language-server",
        managed: Some(Managed {
            dir: "lua-language-server",
            command: "lua-language-server",
            method: Method::GitHub {
                repo: "LuaLS/lua-language-server",
                assets: &[
                    asset("linux", "x86_64", "lua-language-server-", "-linux-x64.tar.gz"),
                    asset("linux", "aarch64", "lua-language-server-", "-linux-arm64.tar.gz"),
                    asset("macos", "x86_64", "lua-language-server-", "-darwin-x64.tar.gz"),
                    asset("macos", "aarch64", "lua-language-server-", "-darwin-arm64.tar.gz"),
                    asset("windows", "x86_64", "lua-language-server-", "-win32-x64.zip"),
                ],
            },
        }),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "zls",
        commands: &[("zls", &[])],
        languages: &["zig"],
        markers: &["build.zig"],
        outermost: false,
        install: "installe le paquet zls",
        managed: Some(Managed {
            dir: "zls",
            command: "zls",
            method: Method::GitHub {
                repo: "zigtools/zls",
                assets: &[
                    asset("linux", "x86_64", "zls-x86_64-linux.tar.xz", ""),
                    asset("linux", "aarch64", "zls-aarch64-linux.tar.xz", ""),
                    asset("macos", "x86_64", "zls-x86_64-macos.tar.xz", ""),
                    asset("macos", "aarch64", "zls-aarch64-macos.tar.xz", ""),
                    asset("windows", "x86_64", "zls-x86_64-windows.zip", ""),
                    asset("windows", "aarch64", "zls-aarch64-windows.zip", ""),
                ],
            },
        }),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "kotlin-language-server",
        commands: &[("kotlin-language-server", &[])],
        languages: &["kotlin"],
        markers: &["settings.gradle.kts", "settings.gradle", "build.gradle.kts", "build.gradle"],
        outermost: true,
        install: "installe le paquet kotlin-language-server",
        managed: Some(Managed {
            dir: "kotlin-language-server",
            command: "kotlin-language-server",
            method: Method::GitHub {
                repo: "fwcd/kotlin-language-server",
                assets: &[asset("*", "*", "server.zip", "")],
            },
        }),
        probe: false,
        initialization: None,
    },
    ServerSpec {
        name: "sourcekit-lsp",
        commands: &[("sourcekit-lsp", &[])],
        languages: &["swift"],
        markers: &["Package.swift"],
        outermost: false,
        install: "fourni avec Xcode ou la toolchain Swift",
        managed: None,
        probe: false,
        initialization: None,
    },
];

/// typescript-language-server brings no TypeScript: the project's comes first, then the one
/// installed beside the server (`npm i -g` or Capitaine's own), as Zed does.
fn typescript_options(program: &Path) -> serde_json::Value {
    let real = std::fs::canonicalize(program).unwrap_or_else(|_| program.to_path_buf());
    let tsserver = real
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|n| n == "node_modules"))
        .map(|modules| modules.join("typescript").join("lib").join("tsserver.js"))
        .filter(|path| path.is_file());
    match tsserver {
        Some(path) => serde_json::json!({ "tsserver": { "fallbackPath": path.to_string_lossy() } }),
        None => serde_json::json!({}),
    }
}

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

/// The names a command has on this system.
pub(crate) fn executable_names(command: &str) -> Vec<String> {
    if cfg!(windows) {
        vec![format!("{command}.exe"), format!("{command}.cmd"), format!("{command}.bat"), command.to_string()]
    } else {
        vec![command.to_string()]
    }
}

/// The first of the server's commands installed on the machine, with its arguments.
pub fn resolve_system(spec: &ServerSpec) -> Option<(PathBuf, &'static [&'static str])> {
    spec.commands.iter().find_map(|(command, args)| {
        let names = executable_names(command);
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let program = agents::cli::find_program(&names, agents::cli::user_path())?;
        (!spec.probe || answers(&program)).then_some((program, *args))
    })
}

/// The program runs: `--version` succeeds within a few seconds.
fn answers(program: &Path) -> bool {
    let Ok(mut child) = std::process::Command::new(program)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return false;
    };
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if started.elapsed() < std::time::Duration::from_secs(5) => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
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
