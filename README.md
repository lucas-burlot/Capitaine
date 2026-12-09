<div align="center">

<img src="docs/images/logo.png" width="128" alt="Logo de Capitaine" />

# Capitaine

### Garde le cap sur tes agents IA.

**L'espace de travail pour piloter tes sessions Claude Code, projet par projet.**<br />
En chat ou en terminal, côte à côte, avec le statut de chaque agent en direct, les fichiers, git et ton quota dans la même fenêtre.

[![Dernière version](https://img.shields.io/github/v/release/lucas-burlot/Capitaine?style=flat-square&color=e2b04f&label=version)](https://github.com/lucas-burlot/Capitaine/releases/latest)
[![Licence MIT](https://img.shields.io/badge/licence-MIT-e2b04f?style=flat-square)](LICENSE)
[![Plateformes](https://img.shields.io/badge/plateformes-macOS%20%7C%20Windows%20%7C%20Linux-38bdf8?style=flat-square)](#-télécharger)
[![Rust](https://img.shields.io/badge/Rust-GPUI-dea584?style=flat-square)](#%EF%B8%8F-développement)
[![Claude Code](https://img.shields.io/badge/Claude%20Code-%E2%89%A5%202.1.295-d97757?style=flat-square)](#-suivi-des-agents)

[**Télécharger**](#-télécharger) · [**Fonctionnalités**](#-fonctionnalités) · [**Raccourcis**](#%EF%B8%8F-raccourcis) · [**FAQ**](#-faq) · [**Développement**](#%EF%B8%8F-développement)

<br />

<img src="docs/images/hero.png" alt="Capitaine : Claude en chat qui demande l'autorisation de lancer les tests ; son statut dans la barre latérale et l'explorateur de fichiers à droite" width="100%" />

</div>

<br />

> **Trois agents qui travaillent, c'est trois fois plus d'onglets à surveiller.** Lequel a fini ? Lequel attend ta réponse depuis dix minutes ?
> Capitaine te le dit en un coup d'œil, et te prévient quand on a besoin de toi.

Capitaine est une application native, écrite en Rust et dessinée avec [GPUI](https://gpui.rs), le moteur d'interface de l'éditeur Zed : elle démarre vite, reste légère, et n'embarque pas de navigateur.

## ✨ Fonctionnalités

### 🏠 L'accueil : ce que tes agents attendent de toi

L'**Accueil** range tous tes agents, tous projets confondus, selon ce qu'ils attendent : **T'attendent** (une permission s'accorde ou se refuse sans quitter l'écran, une question s'ouvre d'un clic), **À relire** (les fichiers modifiés, les lignes ajoutées et supprimées, et **Relire** ouvre la revue Git), **En cours** (l'étape de son plan et depuis combien de temps), puis ceux au repos. En haut, **Que veux-tu confier à Claude ?** lance un agent sur une tâche : dans quel projet, en chat ou en terminal, avec quel mode d'autorisation, et au besoin **dans une copie isolée du dépôt** (un worktree git sur sa propre branche, pour que plusieurs agents travaillent sans se marcher dessus).

### 💬 Claude en chat ou dans un terminal

Ouvre Claude **en chat** : ses réponses en Markdown, ses outils repliés (commandes, diffs, todos, sous-agents), les **images** collées ou glissées, les fichiers cités avec `@` et les commandes `/` en autocomplétion. Tu choisis le modèle, l'effort et le mode d'autorisation depuis le composer, et <kbd>Ctrl</kbd> <kbd>F</kbd> cherche dans la conversation. Un chemin de fichier dans une réponse (`src/app.rs:42`) s'ouvre dans l'éditeur, à la bonne ligne.

Tu préfères le terminal ? Lance Claude **dans un terminal**, comme d'habitude. Le bouton **Chat | Terminal** en haut de l'agent (ou un raccourci) fait passer une conversation de l'un à l'autre sans perdre le contexte : c'est la même session Claude, reprise avec `--resume`.

À droite, l'onglet **Plan** suit le chat au premier plan : le plan de Claude et où il en est, les fichiers que cet agent a modifiés, et les **points de retour**. **Revenir ici** ramène la conversation juste avant un de tes messages, restaure les fichiers tels qu'ils étaient alors, et remet ton message dans la zone de saisie pour le renvoyer ou le réécrire.

### 🛡️ Les autorisations sous les yeux

Quand Claude veut lancer une commande ou modifier un fichier, le chat te montre la commande ou le diff : **Autoriser**, **Toujours autoriser** pour la conversation, ou **Refuser** en lui disant quoi faire à la place. Ses questions et ses plans s'affichent en cartes à remplir ou à approuver.

### 🧭 Tous tes agents en un coup d'œil

Sous chaque projet, tes sessions Claude (chats et terminaux) avec leur statut en direct : *Travaille*, *Attend ta réponse*, *Attend ta permission*, *Terminé*, *En attente d'une consigne*. Leurs **sous-agents** sont listés en dessous, et la question en attente est affichée. Une **notification système** te prévient quand un agent t'attend ou a fini, sauf si tu le regardes déjà ; un clic dessus t'amène à lui. Double-clique un agent pour le renommer.

### 🪟 Côte à côte, et rien ne se perd

Des onglets par projet, à diviser à droite ou en bas autant que tu veux. Les agents continuent de travailler quand tu changes d'onglet ou de projet. Ferme l'app : à la réouverture, tes onglets reviennent, chaque terminal dans son dossier avec son historique, chaque conversation Claude là où elle en était, et la fenêtre comme tu l'avais laissée.

### 🔀 Git, de la branche au push

Ce que l'agent a changé, rangé par dossiers, avec les lignes ajoutées et supprimées et le **diff en un clic**. La **revue Git** passe tout en plein écran, le panneau à gauche et le diff à droite : survole une ligne et clique **+** pour la commenter. Tes commentaires partent ensemble vers Claude, qui reprend le travail. Ou demande-lui une relecture complète des changements. Change de branche, indexe, commite, pousse, récupère, **merge** dans la branche de ton choix (avec le nombre de commits et l'avance rapide), et range tes changements dans un stash, fichier par fichier ou dossier par dossier. Le ✨ fait **écrire le message de commit par Claude**, et en cas de conflit, Claude propose une résolution que tu relis avant de l'accepter.

<div align="center">
<br />
<img src="docs/images/diff.png" alt="Un conflit de merge ouvert depuis le panneau Git, avec le bouton Résoudre avec l'IA" width="100%" />
<sub><b>Un conflit, côte à côte.</b> Garde une version, l'autre, ou laisse Claude proposer une résolution.</sub>
<br /><br />
</div>

### Et aussi

- **🔎 Rechercher partout** (<kbd>Ctrl</kbd> <kbd>K</kbd>) : les actions de l'app, tes agents avec leur statut, tes projets et les fichiers du projet, dans une seule liste.
- **📝 Éditeur intégré** : coloration Tree-sitter, rechargement quand un agent modifie le fichier ouvert, aperçu Markdown côte à côte, et le **blame** de la ligne du curseur (qui l'a modifiée, et quand).
- **🌳 Explorateur de fichiers** : coloré selon git, avec une icône par langage. Retrouve un fichier en tapant quelques lettres de son nom, duplique-le, et glisse-le dans un terminal ou un chat pour le donner à Claude.
- **🔗 Terminal** : les URL et les liens que les programmes affichent sont cliquables.
- **🧩 Skills et agents** : les skills, agents, commands, rules et `CLAUDE.md` que Claude Code charge pour le projet, qu'ils viennent du projet, de `~/.claude` ou de tes plugins, avec leur contenu et un clic pour les ouvrir.
- **🐳 Docker** : les conteneurs du projet en premier, avec démarrer, arrêter, ouvrir un port, un shell et leurs logs en direct.
- **📊 Ton quota Claude** : la session de 5 h, la semaine et les quotas par modèle, avec l'heure de remise à zéro, en bas de la barre latérale (le détail d'un clic).
- **🎨 Paramètres** : quatre thèmes (Capitaine, Abysses, Graphite et Clair), appliqués aussi aux terminaux et à l'éditeur, l'ouverture des nouveaux agents (chat ou terminal) et la liste des raccourcis clavier.
- **🔄 Mises à jour** : la version est en bas de la barre latérale ; un clic cherche les mises à jour, et une carte annonce chaque nouvelle version avec ses nouveautés. Tu choisis quand l'installer.

## 📥 Télécharger

| Plateforme | Fichier |
| :--- | :--- |
| 🍏 **macOS** · Apple Silicon (M1 et plus) | [**Capitaine-mac-arm64.dmg**](https://github.com/lucas-burlot/Capitaine/releases/latest/download/Capitaine-mac-arm64.dmg) |
| 🍏 **macOS** · Intel | [**Capitaine-mac-x64.dmg**](https://github.com/lucas-burlot/Capitaine/releases/latest/download/Capitaine-mac-x64.dmg) |
| 🪟 **Windows** 10 / 11 | [**Capitaine-win-x64.exe**](https://github.com/lucas-burlot/Capitaine/releases/latest/download/Capitaine-win-x64.exe) |
| 🐧 **Linux** | [**.deb**](https://github.com/lucas-burlot/Capitaine/releases/latest/download/capitaine-linux-amd64.deb) (Ubuntu, Debian) · [**AppImage**](https://github.com/lucas-burlot/Capitaine/releases/latest/download/Capitaine-linux-x86_64.AppImage) |

Il te faut [Claude Code](https://claude.com/claude-code) 2.1.295 ou plus, déjà connecté, et `git` pour le panneau Git. Toutes les versions et leurs notes sont dans les [**Releases**](https://github.com/lucas-burlot/Capitaine/releases).

<details>
<summary><b>⚠️ Premier lancement : les applications ne sont pas encore signées</b></summary>

<br />

Capitaine n'a pas (encore) de certificat Apple ou Microsoft, donc ton système te prévient la première fois :

- **macOS** : glisse Capitaine dans *Applications*. Au premier lancement, ouvre *Réglages Système → Confidentialité et sécurité* et clique sur **Ouvrir quand même** (ou lance une fois `xattr -dr com.apple.quarantine /Applications/Capitaine.app`).
- **Windows** : sur *« Windows a protégé votre ordinateur »*, clique sur **Informations complémentaires → Exécuter quand même**.
- **Linux** : `sudo apt install ./capitaine-linux-amd64.deb`, ou rends l'AppImage exécutable (`chmod +x`) et lance-la.

</details>

<details>
<summary><b>Tu utilisais la version 0.x (Electron) ?</b></summary>

<br />

La 1.0 s'installe par-dessus et reprend ta liste de projets telle quelle. La version Electron ne se met pas à jour toute seule vers la 1.0 : télécharge-la une fois ci-dessus, les suivantes arriveront par la carte de mise à jour.

</details>

## 🚀 Démarrage rapide

1. **Ajoute un projet** avec le bouton 📁+ de la barre latérale.
2. **Clique sur *Agent*** (<kbd>⌘</kbd> <kbd>N</kbd> / <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>N</kbd>). Claude s'ouvre en chat ou dans un terminal, selon ce que tu as choisi dans le menu du bouton.
3. **Écris ta demande.** La session apparaît sous le projet, avec son statut. 🎉

Divise l'onglet pour lancer un deuxième agent à côté, et ouvre le panneau de droite (le bouton au bout de la barre d'onglets) pour suivre les fichiers et les changements git.

## 🧭 Suivi des agents

Aucun hook ni aucune configuration. **En chat**, Capitaine lit directement le flux de Claude. **Dans un terminal**, Claude Code annonce son état au terminal qui l'héberge via le *Program Status Protocol* (OSC 7501), et Capitaine le lit.

| Ce que fait Claude | Ce que tu vois |
| :--- | :--- |
| Travaille sur ta demande | ⟳ **Travaille**, et depuis combien de temps |
| Lance des sous-agents | ↳ un sous-agent par ligne, sous la session |
| Te pose une question | ❓ **Attend ta réponse**, avec la question |
| Demande une permission | 🛡️ **Attend ta permission**, avec la commande ou le fichier |
| A fini son tour | ✅ **Terminé** |

Les autres agents qui parlent le même protocole (OSC 7501) apparaissent aussi dans la liste.

## ⌨️ Raccourcis

| Action | macOS | Windows / Linux |
| :--- | :---: | :---: |
| Rechercher partout (fichiers, agents, actions) | <kbd>⌘</kbd> <kbd>K</kbd> | <kbd>Ctrl</kbd> <kbd>K</kbd> (<kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>K</kbd> dans un terminal) |
| Accueil | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>H</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>H</kbd> |
| Revue Git | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>G</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>G</kbd> |
| Nouvel agent Claude | <kbd>⌘</kbd> <kbd>N</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>N</kbd> |
| Basculer l'agent entre chat et terminal | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>M</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>M</kbd> |
| Nouvel onglet | <kbd>⌘</kbd> <kbd>T</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>T</kbd> |
| Fermer le panneau ou l'onglet | <kbd>⌘</kbd> <kbd>W</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>W</kbd> |
| Diviser à droite / en bas | <kbd>⌘</kbd> <kbd>D</kbd> / <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>D</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>D</kbd> / <kbd>E</kbd> |
| Panneau suivant / précédent | <kbd>⌘</kbd> <kbd>⌥</kbd> <kbd>→</kbd> / <kbd>←</kbd> | <kbd>Ctrl</kbd> <kbd>Alt</kbd> <kbd>→</kbd> / <kbd>←</kbd> |
| Onglet suivant / précédent | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>]</kbd> / <kbd>[</kbd> | <kbd>Ctrl</kbd> <kbd>Tab</kbd> / <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>Tab</kbd> |
| Rechercher dans le chat | <kbd>⌘</kbd> <kbd>F</kbd> | <kbd>Ctrl</kbd> <kbd>F</kbd> |
| Retrouver un fichier | <kbd>⌘</kbd> <kbd>P</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>P</kbd> |
| Ajouter un projet | <kbd>⌘</kbd> <kbd>O</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>O</kbd> |
| Barre latérale | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>S</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>S</kbd> |
| Panneau de droite (plan, git, fichiers) | <kbd>⌘</kbd> <kbd>B</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>B</kbd> |
| Aperçu Markdown | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>V</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>V</kbd> |
| Paramètres | <kbd>⌘</kbd> <kbd>,</kbd> | <kbd>Ctrl</kbd> <kbd>,</kbd> |

Sur Windows et Linux, <kbd>Ctrl</kbd> + lettre reste au shell (<kbd>Ctrl</kbd> <kbd>C</kbd>, <kbd>Ctrl</kbd> <kbd>R</kbd>…), d'où les raccourcis en <kbd>Ctrl</kbd> <kbd>Shift</kbd>. Le menu de l'application est dans la barre de menus sur macOS, et derrière le bouton ⋯ en haut à droite ailleurs.

## 🔒 Confidentialité

- **Pas de serveur Capitaine**, ni compte ni télémétrie.
- **Claude passe par ta CLI Claude Code**, en chat comme en terminal : ton code part chez Anthropic exactement comme dans une session Claude Code, avec ta connexion.
- **Les fonctions IA du panneau Git** (message de commit, résolution de conflit) ne partent que quand tu cliques, via `claude -p` sans outils.
- **Le quota** est lu avec la connexion de Claude Code. Le jeton ne quitte pas l'application et n'est envoyé qu'à `api.anthropic.com`.
- **Les mises à jour** n'interrogent que les releases GitHub de ce dépôt.

## ❓ FAQ

<details>
<summary><b>Faut-il configurer Claude Code ou installer des hooks ?</b></summary>
<br />
Non. Ouvre un agent, en chat ou en terminal : la session apparaît toute seule. Il faut Claude Code 2.1.295 ou plus récent.
</details>

<details>
<summary><b>Pourquoi certaines commandes <code>/</code> manquent dans le chat ?</b></summary>
<br />
Le chat propose les commandes que Claude Code accepte sans terminal. Celles qui ouvrent leurs propres menus (<code>/plugin</code>, <code>/login</code>…) n'en font pas partie : bascule l'agent en terminal (<kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>M</kbd>), lance-les, puis reviens au chat.
</details>

<details>
<summary><b>Et les autres agents (Codex, Aider…) ?</b></summary>
<br />
Ils fonctionnent comme dans n'importe quel terminal. Ceux qui annoncent leur état par le protocole OSC 7501 apparaissent aussi dans la liste.
</details>

<details>
<summary><b>Où sont enregistrés mes projets ?</b></summary>
<br />
Dans <code>~/.config/Capitaine</code> (Linux), <code>~/Library/Application Support/Capitaine</code> (macOS) ou <code>%APPDATA%\Capitaine</code> (Windows) : <code>projects.json</code> (les projets), <code>session.json</code> (les onglets et terminaux), <code>settings.json</code> (les options des agents) et <code>ui.json</code> (la disposition de la fenêtre).
</details>

<details>
<summary><b>L'interface existe-t-elle en anglais ?</b></summary>
<br />
Pas encore : elle est en français pour l'instant.
</details>

## 🛠️ Développement

Il faut [Rust](https://rustup.rs) (stable) et `git`. Sur Linux, les bibliothèques de GPUI :

```bash
sudo apt install build-essential clang cmake pkg-config libxkbcommon-dev libxkbcommon-x11-dev \
  libwayland-dev libfontconfig-dev libfreetype-dev libxcb1-dev libvulkan-dev libssl-dev libzstd-dev
```

```bash
git clone https://github.com/lucas-burlot/Capitaine.git
cd Capitaine
cargo run                 # l'app
cargo run --release       # optimisée
cargo test --workspace    # tests unitaires de tous les paquets
cargo test-all            # + le test de bout en bout, sans écran (E2E_SHOTS=<dossier> pour des captures)
# Captures de l'interface, sans écran (pour les images du README) :
cargo build -p capitaine --features headless --bins && cargo run -p capitaine --features headless --bin screenshots -- /tmp/shots
```

Le test de bout en bout lance l'app sur un dépôt jetable et la fait passer par ses parcours critiques : agents en terminal, Claude en chat (y compris depuis l'accueil, dans une copie isolée), la recherche Ctrl K, fichiers, Git et sa revue, puis la session reprise au lancement suivant. Claude y est joué par deux faux, dans `crates/capitaine/tests/fixtures` : `fake-claude` (le chat) et `fake-agent` (les statuts d'un Claude en terminal). Lancé dans un terminal de Capitaine, `target/debug/fake-agent` rejoue ces statuts sans consommer de tokens.

`CAPITAINE_DATA_DIR=<dossier>` remplace le dossier de données, pour essayer l'app sans toucher à tes projets. Le code qui sert aux tests (la feature `headless`) n'est jamais compilé dans l'app livrée.

<details>
<summary><b>Architecture</b></summary>

<br />

Rust et [GPUI](https://gpui.rs) avec les composants de [gpui-kit](https://gpui-kit.com). Les terminaux sont émulés par `alacritty_terminal` sur un `portable-pty`, Claude en chat est un `claude -p` en stream-json par conversation, et git passe par sa CLI.

Un workspace Cargo, un paquet par partie de l'app, à plat dans `crates/` (comme rust-analyzer et Zed). Les dépendances vont dans un seul sens : `store` → `agents` → `git` en bas, sans interface ; `ui` à côté ; les fonctionnalités au-dessus ; `capitaine` assemble le tout.

```
.
├── Cargo.toml              Le workspace : version, dépendances et lints communs, profils
├── crates/
│   ├── capitaine/          L'app : démarrage, la fenêtre (workspace/ : accueil, revue, palette,
│   │   │                   plan…), actions et menus, notifications, mises à jour, copies isolées
│   │   ├── src/bin/        L'outil de captures d'écran
│   │   └── tests/          Le test de bout en bout (e2e.rs) et les faux Claude (fixtures/)
│   ├── chat/               Claude en chat : processus, flux → messages (fold.rs), rendu (view/), recherche,
│   │                       résumé pour l'accueil (digest.rs), retour en arrière (rewind.rs)
│   ├── terminal/           Shell dans un pty, grille alacritty, clavier, liens
│   ├── files/              Explorateur, recherche de fichiers, éditeur
│   ├── git_ui/             Panneau Git (panel/) et diffs, commentables dans la revue
│   ├── pages/              Pages Skills et agents, Docker, carte du quota
│   ├── ui/                 Palette, icônes (app et fichiers), boutons partagés (widgets.rs)
│   ├── git/                Git en CLI : statut, branches, merge, stash, conflits, blame, IA   (sans GPUI)
│   ├── agents/             Statut OSC 7501, sessions Claude, configuration, quota, CLI claude (sans GPUI)
│   └── store/              Dossier de données : projets, session, disposition, préférences    (sans GPUI)
├── assets/                 Icônes de l'app (installeurs), icônes de fichiers (Material Icon Theme), police Geist
├── docs/images/            Images du README
└── .github/workflows/      CI (clippy et tests à chaque pull request) et Release (installeurs sur un tag)
```

| Fichier | Rôle |
| :--- | :--- |
| [`crates/capitaine/src/workspace.rs`](crates/capitaine/src/workspace.rs) | La fenêtre, et dans `workspace/` chacun de ses rôles (accueil, barre latérale, onglets, revue, palette, panneaux, session…) |
| [`crates/chat/src/fold.rs`](crates/chat/src/fold.rs) | Le flux de Claude transformé en messages, outils et tours |
| [`crates/chat/src/process.rs`](crates/chat/src/process.rs) | Un `claude -p` en stream-json par conversation |
| [`crates/agents/src/status.rs`](crates/agents/src/status.rs) | Le protocole OSC 7501 et le modèle session / sous-agents |
| [`crates/terminal/src/lib.rs`](crates/terminal/src/lib.rs) | Un shell dans un pty, émulé par alacritty |
| [`crates/git/src/lib.rs`](crates/git/src/lib.rs) | Git en CLI, un fichier par sujet (statut, merge, stash…) |

</details>

**Publier une version** : change `version` dans le `Cargo.toml` racine (`[workspace.package]`), commite, puis `git tag vX.Y.Z && git push --tags`. [GitHub Actions](.github/workflows/release.yml) construit alors les installeurs des trois plateformes et publie la release, que les apps installées proposent ensuite en mise à jour.

Les contributions sont les bienvenues : lance `cargo fmt --all`, vérifie que `cargo clippy --workspace` et `cargo test-all` passent, puis ouvre une pull request. La CI vérifie aussi les dépendances avec [cargo-deny](deny.toml) (failles connues, licences). Une idée ou un bug ? [Ouvre une issue](https://github.com/lucas-burlot/Capitaine/issues).

<div align="center">

<br />

**Si Capitaine t'aide à garder le cap, une ⭐ aide d'autres à le trouver.**

<sub>Licence MIT · Fait par <a href="https://github.com/lucas-burlot">Lucas Burlot</a> · Inspiré d'<a href="https://github.com/stablyai/orca">Orca</a></sub>

</div>
