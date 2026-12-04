# Capitaine natif (Rust + GPUI)

Réécriture de Capitaine en Rust natif, sans Electron : l'interface est dessinée avec
[GPUI](https://gpui.rs) (le framework de Zed) et les composants de [gpui-kit](https://gpui-kit.com),
les terminaux sont émulés par `alacritty_terminal` sur un `portable-pty`.

La version Electron (`../src`) reste celle qui est publiée tant que celle-ci n'a pas rattrapé ses fonctionnalités.

## Lancer

Linux : `build-essential clang cmake pkg-config libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libfontconfig-dev libfreetype-dev libxcb1-dev libvulkan-dev libssl-dev libzstd-dev`, puis :

```bash
cargo run              # l'app
cargo run --release    # optimisée
cargo test             # tests unitaires
# Test de bout en bout, sans écran : échoue tout seul si une fonctionnalité casse (git et node requis) :
cargo run --bin e2e --features screenshots -- /tmp/e2e-shots
# Captures sans écran (rendu GPU hors fenêtre) :
CAPITAINE_DATA_DIR=/tmp/cap cargo run --bin screenshots --features screenshots -- /tmp/shots
```

`CAPITAINE_DATA_DIR` remplace le dossier de données (par défaut celui de la version Electron :
`~/.config/Capitaine`, `~/Library/Application Support/Capitaine`, `%APPDATA%\Capitaine`).

## Paquets et versions

```bash
cargo install cargo-packager --locked
cargo packager --release -p capitaine -f deb,appimage   # Linux ; -f dmg sur macOS, -f nsis sur Windows
```

Les installeurs arrivent dans `target/dist/` : `capitaine-native_X.Y.Z_amd64.deb`, `…_x86_64.AppImage`,
`…_aarch64.dmg`, `…_x64-setup.exe`. Tant que la version Electron existe, le paquet et la commande
s’appellent `capitaine-native` pour ne pas remplacer les siens (`capitaine`, `/usr/bin/capitaine`).

Si l’AppImage échoue sur « AppRun … cannot execute » : `chmod 755 ~/.cache/.cargo-packager/AppImage/*`
(cargo-packager télécharge ses outils en mode 0764).

**Publier une version** : change `version` dans `native/Cargo.toml`, commite, puis
`git tag native-vX.Y.Z && git push --tags`. Le workflow [Native](../.github/workflows/native.yml)
construit les installeurs des trois plateformes et les publie dans une release `native-vX.Y.Z`
(jamais marquée « latest » : celle-là reste à la version Electron, que son updater lit).
L’app native vérifie ces releases au démarrage puis toutes les 6 h et propose la mise à jour.

## Données partagées avec la version Electron

- `projects.json` : la même liste de projets, lue et écrite par les deux versions.
- `session-native.json` : les onglets et terminaux de la version native, séparés de `session.json`
  pour que les deux versions puissent tourner en même temps sans relancer les sessions Claude l'une de l'autre.
- `ui-native.json` (version native seulement) : la disposition (barre latérale, panneau de droite, largeurs,
  taille de la fenêtre), le blame de l'éditeur, la vue en arbre du panneau Git et le choix d'avance rapide des merges.

## Avancement

| Étape | Contenu | État |
| :--- | :--- | :--- |
| 0 | Fenêtre, thème, barre latérale des projets (branche git, renommer, retirer) | ✅ |
| 1 | Terminaux, onglets, divisions, statuts des agents (OSC 7501), sous-agents, notifications, restauration | ✅ |
| 2 | Claude en chat (`claude -p` stream-json), cartes de permission, questions et plans, `/` et `@`, bascule chat ↔ terminal | ✅ |
| 3 | Git : changements, diff, commit (message par Claude), pull / push, branches, merge, stash, conflits (résolution par Claude) | ✅ |
| 4 | Explorateur (couleurs git, icônes, créer / renommer / corbeille, glisser vers un terminal ou un chat), recherche de fichiers, éditeur Tree-sitter, aperçu Markdown, rechargement quand un agent modifie le fichier | ✅ |
| 5 | Docker (conteneurs du projet en premier, démarrer / arrêter, logs, shell, ports), Skills et agents, quota Claude | ✅ |
| 6 | Paquets (`.deb`, AppImage, `.dmg`, installeur Windows), mises à jour depuis les releases GitHub, CI | ✅ |
| 7 | Parité avec Electron : images et recherche (Ctrl+F) dans le chat, chemins cliquables vers l’éditeur, URL cliquables dans le terminal, blame, merge vers une autre branche (aperçu, avance rapide, suite), changements en arbre, menus des onglets et de l’explorateur, projets glissés, disposition mémorisée, clic sur les notifications, menu de l’app, test de bout en bout | ✅ |

## Code

| Fichier | Rôle |
| :--- | :--- |
| `src/workspace.rs` | La fenêtre : projets, onglets, divisions, sauvegarde de la session |
| `src/terminal/mod.rs` | Un shell dans un pty, émulé par alacritty ; lecture des statuts OSC 7501 |
| `src/terminal/view.rs` | Le rendu de la grille, le clavier, la sélection, le défilement |
| `src/agent_status.rs` | Le protocole OSC 7501 et le modèle session / sous-agents |
| `src/claude_sessions.rs` | Retrouver la session Claude de chaque terminal, pour la reprendre |
| `src/chat/` | Le chat : processus `claude -p`, modèle du fil (`fold.rs`), rendu et cartes (`view.rs`) |
| `src/git/` | Git en CLI (`mod.rs`), fonctions IA (`ai.rs`), panneau (`panel.rs`), onglets de diff (`diff_view.rs`) |
| `src/files/` | Fichiers du projet, explorateur, recherche, icônes Material |
| `src/editor.rs` | Les onglets d’éditeur |
| `src/pages.rs` | Pages Skills et agents, Docker, et la ligne du quota |
| `src/layout.rs` | L'arbre des divisions (même format JSON que la version Electron) |
