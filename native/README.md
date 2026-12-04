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
# Captures sans écran (rendu GPU hors fenêtre) :
CAPITAINE_DATA_DIR=/tmp/cap cargo run --bin screenshots --features screenshots -- /tmp/shots
```

`CAPITAINE_DATA_DIR` remplace le dossier de données (par défaut celui de la version Electron :
`~/.config/Capitaine`, `~/Library/Application Support/Capitaine`, `%APPDATA%\Capitaine`).

## Données partagées avec la version Electron

- `projects.json` : la même liste de projets, lue et écrite par les deux versions.
- `session-native.json` : les onglets et terminaux de la version native, séparés de `session.json`
  pour que les deux versions puissent tourner en même temps sans relancer les sessions Claude l'une de l'autre.

## Avancement

| Étape | Contenu | État |
| :--- | :--- | :--- |
| 0 | Fenêtre, thème, barre latérale des projets (branche git, renommer, retirer) | ✅ |
| 1 | Terminaux, onglets, divisions, statuts des agents (OSC 7501), sous-agents, notifications, restauration | ✅ |
| 2 | Claude en chat (`claude -p` stream-json), cartes de permission, questions et plans, `/` et `@`, bascule chat ↔ terminal | ✅ (sauf images collées) |
| 3 | Git : changements, diff, commit (message par Claude), pull / push, branches, merge, stash, conflits (résolution par Claude) | ✅ |
| 4 | Explorateur (couleurs git, icônes, créer / renommer / corbeille, glisser vers un terminal ou un chat), recherche de fichiers, éditeur Tree-sitter, aperçu Markdown, rechargement quand un agent modifie le fichier | ✅ (sauf blame) |
| 5 | Docker (conteneurs du projet en premier, démarrer / arrêter, logs, shell, ports), Skills et agents, quota Claude | ✅ |
| 6 | Paquets, mises à jour, CI | à faire |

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
