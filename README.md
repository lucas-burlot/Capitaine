<div align="center">

<img src="docs/images/logo.png" width="112" alt="Logo de Capitaine" />

# Capitaine

**Garde le cap sur tes agents IA.**

L'espace de travail natif pour piloter plusieurs agents de code à la fois,<br />
**Claude Code, Gemini et Codex** : en chat ou en terminal, côte à côte, avec le statut de chaque agent en direct.

<br />

[![Télécharger pour macOS](https://img.shields.io/badge/macOS-Télécharger-e2b04f?style=for-the-badge&logo=apple&logoColor=white&labelColor=0b1220)](#-télécharger)
[![Télécharger pour Windows](https://img.shields.io/badge/Windows-Télécharger-e2b04f?style=for-the-badge&logo=windows&logoColor=white&labelColor=0b1220)](https://github.com/lucas-burlot/Capitaine/releases/latest/download/Capitaine-win-x64.exe)
[![Télécharger pour Linux](https://img.shields.io/badge/Linux-Télécharger-e2b04f?style=for-the-badge&logo=linux&logoColor=white&labelColor=0b1220)](#-télécharger)

[![Dernière version](https://img.shields.io/github/v/release/lucas-burlot/Capitaine?style=flat-square&color=e2b04f&labelColor=0b1220&label=version)](https://github.com/lucas-burlot/Capitaine/releases/latest)
[![Licence MIT](https://img.shields.io/badge/licence-MIT-e2b04f?style=flat-square&labelColor=0b1220)](LICENSE)
[![Rust + GPUI](https://img.shields.io/badge/Rust-GPUI-dea584?style=flat-square&logo=rust&logoColor=white&labelColor=0b1220)](#%EF%B8%8F-développement)
[![Claude Code](https://img.shields.io/badge/Claude%20Code-%E2%89%A5%202.1.295-d97757?style=flat-square&logo=claude&logoColor=white&labelColor=0b1220)](#-comment-capitaine-suit-tes-agents)
[![Gemini CLI](https://img.shields.io/badge/Gemini%20CLI-ACP-4e8cf7?style=flat-square&logo=googlegemini&logoColor=white&labelColor=0b1220)](#-claude-gemini-et-codex)
[![Codex](https://img.shields.io/badge/Codex-ACP-e6e6e6?style=flat-square&logo=openai&logoColor=white&labelColor=0b1220)](#-claude-gemini-et-codex)

<br />

<img src="docs/images/hero.png" alt="Capitaine sur le projet boussole : Gemini écrit un export GPX, un Claude en terminal fait travailler deux sous-agents, un chat Claude pose une question, et celui au premier plan demande l'autorisation de lancer cargo test ; à droite, les fichiers modifiés dans le panneau Git. Plus bas, Codex a corrigé le projet phare-web" width="100%" />

<sub>Claude demande à lancer les tests, un autre pose une question, Gemini écrit l'export pendant qu'un Claude en terminal délègue à deux sous-agents : tout se voit d'un coup d'œil, chaque agent avec son logo.</sub>

</div>

<br />

> [!TIP]
> **Trois agents qui travaillent, c'est trois fois plus d'onglets à surveiller.** Lequel a fini ? Lequel attend ta réponse depuis dix minutes ?
> Capitaine te le dit d'un coup d'œil, et te prévient quand on a besoin de toi.

<table>
<tr>
<td width="33%" valign="top">

### 🧭 Pilote

Tous tes agents, tous projets confondus, Claude, Gemini ou Codex, chacun avec son logo et son statut en direct : *Travaille*, *Attend ta réponse*, *Attend ta permission*, *Terminé*. Et leurs sous-agents en dessous.

</td>
<td width="33%" valign="top">

### 🛡️ Décide

Chaque commande, chaque diff passe sous tes yeux avant de s'exécuter. **Autoriser**, **Toujours autoriser** ou **Refuser**, sans quitter ce que tu fais.

</td>
<td width="33%" valign="top">

### 🔀 Relis

Ce que l'agent a changé, en revue Git plein écran. Commente une ligne, renvoie tes remarques à l'agent, commite et pousse.

</td>
</tr>
</table>

Capitaine est une application **native**, écrite en Rust et dessinée avec [GPUI](https://gpui.rs), le moteur d'interface de l'éditeur Zed : elle démarre vite, reste légère et n'embarque pas de navigateur.

<br />

## ✨ Fonctionnalités

### 🏠 L'accueil : ce que tes agents attendent de toi

<img src="docs/images/home.png" alt="L'accueil de Capitaine : deux agents Claude t'attendent (une question, une permission), le travail de Codex est à relire, Gemini et un Claude en terminal sont en cours, et un Gemini lancé à la main dans un terminal est au repos" width="100%" />

L'**Accueil** range tous tes agents selon ce qu'ils attendent :

- **T'attendent** : une permission s'accorde ou se refuse sans quitter l'écran, une question s'ouvre d'un clic ;
- **À relire** : les fichiers modifiés, les lignes ajoutées et supprimées, et **Relire** ouvre la revue Git ;
- **En cours** : l'étape de son plan, et depuis combien de temps ;
- puis ceux au repos.

En haut, **Que veux-tu confier à… ?** lance un agent sur une tâche : **lequel** (Claude, Gemini ou Codex), dans quel projet, en chat ou en terminal, avec quel mode d'autorisation pour Claude, et au besoin **dans une copie isolée du dépôt** (un worktree git sur sa propre branche, pour que plusieurs agents travaillent sans se marcher dessus).

### 💬 Tes agents en chat, ou dans leur terminal

Ouvre un agent **en chat** : ses réponses en Markdown, ses outils repliés (commandes, diffs, tâches, sous-agents), et une fois son tour fini, **tout son travail replié en une ligne** au-dessus de sa réponse (« Travail · 48 s · 8 actions »), à ouvrir d'un clic, les **images** collées ou glissées, les fichiers cités avec `@` et les commandes `/` en autocomplétion. Tu règles le modèle, l'effort et le mode depuis la zone de saisie, et <kbd>Ctrl</kbd> <kbd>F</kbd> cherche dans la conversation. Un chemin de fichier dans une réponse (`src/app.rs:42`) s'ouvre dans l'éditeur, à la bonne ligne.

Les **mentions enrichies** joignent du contexte au message, lu par Capitaine au moment de l'envoi : tape `@` pour les voir, <kbd>↑</kbd> <kbd>↓</kbd> pour te déplacer, <kbd>Tab</kbd> ou <kbd>Entrée</kbd> pour compléter, <kbd>Échap</kbd> pour fermer la liste. Elles marchent avec les trois agents.

| Mention | Ce que l'agent reçoit |
|---|---|
| `@diff` | tes modifications non commitées (et les fichiers nouveaux) |
| `@diff:main` | tout ce qui a changé depuis que ta branche a quitté `main` |
| `@commit`, `@commit:abc123` | le dernier commit, ou celui-là, avec son patch |
| `@terminal`, `@terminal:2` | les dernières lignes du terminal le plus proche du chat, ou du terminal n° 2 |
| `@issue:42` | l'issue GitHub n° 42, avec ses commentaires (via `gh`) |
| `@url:https://…` | le texte de la page web |

Le fil n'affiche que ton message, avec une ligne « Joint au message : @diff (12 ko) » ; une mention illisible (pas de `gh`, page injoignable) est signalée, et le message part quand même. Un contenu trop long est coupé à 60 000 caractères.

Tu préfères le terminal ? Lance l'agent **dans un terminal**, comme d'habitude. Pour Claude, le bouton **Chat | Terminal** en haut de l'agent fait passer une conversation de l'un à l'autre sans perdre le contexte : c'est la même session, reprise avec `--resume`.

<img src="docs/images/split.png" alt="Deux agents côte à côte : à gauche, Gemini en chat avec son plan, ses outils et son mode dans la zone de saisie ; à droite, Claude Code dans un terminal qui fait travailler deux sous-agents, listés dans la barre latérale" width="100%" />

<div align="center"><sub><b>Côte à côte.</b> Gemini en chat, avec son plan, et un Claude en terminal dont les deux sous-agents apparaissent dans la barre latérale.</sub></div>

<br />

Avec Claude, survole un de tes messages : **Revenir ici** ramène la conversation juste avant ce message, restaure les fichiers tels qu'ils étaient alors, et remet ton message dans la zone de saisie pour le renvoyer ou le réécrire.

### 🤝 Claude, Gemini et Codex

Trois agents, **un seul chat**. Choisis lequel part partout où tu en lances un : l'accueil, le menu à côté du bouton **Agent** (en haut à droite des onglets), <kbd>Ctrl</kbd> <kbd>K</kbd> (« Nouvel agent Gemini »…), les **Paramètres** (l'agent par défaut) et chaque tâche planifiée. Dans la barre latérale et sur l'accueil, chaque agent porte le logo du sien.

Capitaine parle à chacun dans sa langue : Claude par son flux `stream-json`, Gemini et Codex par l'[Agent Client Protocol](https://agentclientprotocol.com) (ACP), un protocole ouvert. Gemini CLI le parle lui-même (`gemini --acp`) ; Codex passe par [`codex-acp`](https://github.com/agentclientprotocol/codex-acp), l'adaptateur du projet ACP, qui pilote le serveur de Codex. Leurs choix à eux (mode, modèle, niveau de réflexion) s'affichent dans la zone de saisie, à la place de ceux de Claude.

| | Claude | Gemini | Codex |
| :--- | :---: | :---: | :---: |
| Chat : réponses, outils, diffs, plan, mentions `@`, images | ✅ | ✅ | ✅ |
| Permissions en cartes (**Autoriser**, **Toujours**, **Refuser**) | ✅ | ✅ | ✅ |
| Messages en file pendant qu'il travaille, **Arrêter** | ✅ | ✅ | ✅ |
| Reprise de la conversation au lancement suivant | ✅ | si l'agent sait la recharger | si l'agent sait la recharger |
| Questions et plans à approuver en cartes | ✅ | | |
| **Revenir ici**, passage chat ↔ terminal, coût | ✅ | | |
| Statut en direct dans un terminal | ✅ (OSC 7501) | repéré, sans statut | repéré, sans statut |

Lancé à la main dans un terminal, Gemini ou Codex apparaît quand même dans la barre latérale, avec son logo et « Ouvert dans le terminal » : Capitaine le repère parmi les processus du terminal, mais ne connaît pas son état (sur Linux et macOS).

<br />

**Paramètres › Comptes** fait le point sur tes agents : chacun, installé ou non (et pour Codex, son adaptateur), **connecté avec quel compte** (l'adresse, l'organisation Claude, le compte Google, la formule ChatGPT) ou avec une clé API. S'il manque quelque chose, un bouton lance l'installation ou la connexion dans un terminal du projet. Tout est lu dans les fichiers des agents, sur ta machine : rien n'est envoyé, aucun jeton n'est affiché.

<img src="docs/images/accounts.png" alt="Paramètres, onglet Comptes : Claude, Gemini et Codex, chacun connecté, avec son adresse, son organisation, son compte Google ou sa formule ChatGPT, et la commande installée" width="100%" />

### 🛡️ Les autorisations sous les yeux

Quand un agent veut lancer une commande ou modifier un fichier, le chat te montre la commande ou le diff : **Autoriser**, **Toujours autoriser** pour la conversation, ou **Refuser** en lui disant quoi faire à la place. Les mêmes boutons sont sur l'accueil, sans ouvrir le chat. Les questions et les plans de Claude s'affichent en cartes à remplir ou à approuver.

### ⏰ Des agents qui partent seuls

La page **Tâches planifiées** (sous l'Accueil, dans la barre latérale, ou <kbd>Ctrl</kbd> <kbd>K</kbd>) lance un agent les jours et à l'heure que tu choisis, à n'importe quel moment de la journée : un point sur le projet, la suite de tests, le tri des issues… Tu lui donnes un nom, une consigne, un projet, et comme sur l'accueil : quel agent (Claude, Gemini ou Codex), en chat ou en terminal, le mode d'autorisation de Claude, au besoin dans une copie isolée du dépôt. **Partir d'un exemple** en remplit une toute prête (un point sur le projet), en mode *Plan* pour qu'elle ne modifie rien.

À l'heure dite, l'agent s'ouvre dans un onglet de son projet sans quitter ce que tu fais, et une notification te prévient. Capitaine doit être ouvert : s'il ne l'était pas, la tâche part à l'ouverture, le jour même. Chaque tâche se met en pause, se modifie, ou se lance tout de suite ; l'accueil affiche la prochaine à partir.

### 🔔 Rien ne t'échappe, rien ne se perd

- Une **notification système** te prévient quand un agent t'attend ou a fini, sauf si tu le regardes déjà ; un clic dessus t'amène à lui.
- Double-clique un agent dans la barre latérale pour le **renommer**.
- Des onglets par projet, à **diviser** à droite ou en bas autant que tu veux. Les agents continuent de travailler quand tu changes d'onglet ou de projet.
- Ferme l'app : à la réouverture, tes onglets reviennent, chaque terminal dans son dossier avec son historique, chaque conversation là où elle en était.

### 🔀 Git, de la revue au push

<img src="docs/images/review.png" alt="La revue Git plein écran : les fichiers modifiés à gauche, le diff côte à côte à droite, et un commentaire sur la ligne 12 prêt à partir vers l'agent" width="100%" />

Ce que l'agent a changé, rangé par dossiers, avec le **diff en un clic**. La **revue Git** passe tout en plein écran : survole une ligne et clique **+** pour la commenter, puis envoie tes commentaires ensemble au chat du projet, quel que soit son agent, qui reprend le travail. Ou demande-lui une relecture complète. Sans chat ouvert, un nouveau part avec l'agent par défaut.

Change de branche, indexe, commite, pousse, récupère, **merge** dans la branche de ton choix, et range tes changements dans un stash, fichier par fichier ou dossier par dossier. Le ✨ fait **écrire le message de commit par Claude** (`claude -p`), et en cas de conflit, Claude propose une résolution que tu relis avant de l'accepter.

**Jusqu'à la pull request.** Sur un dépôt GitHub, le panneau Git ouvre la pull request de ta branche (titre et description écrits par Claude d'un ✨), puis la suit : ses vérifications de CI, sa relecture, ses commentaires. Une vérification échoue ? **Envoyer l'échec à l'agent** transmet le journal de la CI au chat du projet pour qu'il corrige. Un relecteur commente ? **Envoyer les commentaires à l'agent**. Et quand tout est vert, **Fusionner** (merge, squash ou rebase), en supprimant la branche au passage. Il faut [GitHub CLI](https://cli.github.com) (`gh`), connecté avec `gh auth login`.

### 🔎 Tout, à portée de <kbd>Ctrl</kbd> <kbd>K</kbd>

<p align="center">
  <img src="docs/images/palette.png" alt="La recherche Ctrl K : les agents avec leur logo et leur statut, puis les actions de l'app, dont Nouvel agent Gemini et Nouvel agent Codex" width="49%" />
  <img src="docs/images/editor.png" alt="L'éditeur intégré : le README de boussole en Markdown, avec son aperçu côte à côte et l'explorateur de fichiers" width="49%" />
</p>

**Rechercher partout** : les actions de l'app, tes agents avec leur statut, tes projets et les fichiers du projet, dans une seule liste. Et un **éditeur intégré** : coloration Tree-sitter, rechargement quand un agent modifie le fichier ouvert, aperçu Markdown côte à côte, les **images** et les **PDF** affichés tels quels, zoomables (<kbd>Ctrl</kbd> + molette, <kbd>Ctrl</kbd> <kbd>=</kbd> / <kbd>-</kbd>, <kbd>Ctrl</kbd> <kbd>0</kbd> pour ajuster) et rechargés quand un agent les régénère, les **CSV** en tableau triable (séparateur `,` `;` ou tabulation deviné), les **SVG** dessinés à côté de leur texte, le **blame** de la ligne du curseur, et les **serveurs de langue** (LSP) : erreurs soulignées et comptées dans l'en-tête (<kbd>F8</kbd> pour aller à la suivante), description du symbole sous la souris, définition en <kbd>F12</kbd> ou <kbd>Ctrl</kbd>+clic, même dans un autre fichier. rust-analyzer, typescript-language-server, pyright, gopls, clangd, csharp-ls… : celui de ta machine passe en premier, et sinon Capitaine l'installe lui-même dans son dossier, comme Zed (désactivable dans Paramètres → Éditeur).

### 🎨 Quatre thèmes

<img src="docs/images/themes.png" alt="La même fenêtre dans les quatre thèmes : Capitaine, Abysses, Graphite et Clair" width="100%" />

<div align="center"><sub><b>Capitaine</b>, <b>Abysses</b>, <b>Graphite</b> et <b>Clair</b>, appliqués aussi aux terminaux et à l'éditeur.</sub></div>

### Et aussi

| | |
| :--- | :--- |
| 🌳 **Explorateur de fichiers** | Coloré selon git, une icône par langage. Retrouve un fichier en quelques lettres, glisse-le dans un terminal ou un chat pour le donner à l'agent. |
| 🧩 **Skills et agents** | Les skills, agents, commands, rules et `CLAUDE.md` que Claude Code charge pour le projet, qu'ils viennent du projet, de `~/.claude` ou de tes plugins. |
| 🐳 **Docker** | Les conteneurs du projet en premier : démarrer, arrêter, ouvrir un port, un shell, et leurs logs en direct. |
| 📊 **Ton quota Claude** | La session de 5 h, la semaine et les quotas par modèle, avec l'heure de remise à zéro, en bas de la barre latérale. Au clic, ce que ça coûterait au tarif de l'API, modèle par modèle, et le quota entier à ce rythme. |
| 🔗 **Terminal** | Les URL et les liens que les programmes affichent sont cliquables. |
| ⚙️ **Paramètres** | **Général** : le thème, l'agent qui part par défaut et où il s'ouvre (chat ou terminal), l'éditeur et la liste des raccourcis clavier. **Comptes** : chaque agent installé ou non, et connecté avec quel compte. |
| 🔄 **Mises à jour** | Un clic sur la version cherche les mises à jour ; une carte annonce chaque nouvelle version et ses nouveautés. Tu choisis quand l'installer. |

<details>
<summary><b>🧩 Voir la page Skills et agents</b></summary>
<br />
<img src="docs/images/skills.png" alt="La page Skills et agents : un skill, un agent, une commande et le CLAUDE.md du projet boussole" width="100%" />
</details>

<br />

## 📥 Télécharger

| Plateforme | Fichier |
| :--- | :--- |
| 🍏 **macOS** · Apple Silicon (M1 et plus) | [**Capitaine-mac-arm64.dmg**](https://github.com/lucas-burlot/Capitaine/releases/latest/download/Capitaine-mac-arm64.dmg) |
| 🍏 **macOS** · Intel | [**Capitaine-mac-x64.dmg**](https://github.com/lucas-burlot/Capitaine/releases/latest/download/Capitaine-mac-x64.dmg) |
| 🪟 **Windows** 10 / 11 | [**Capitaine-win-x64.exe**](https://github.com/lucas-burlot/Capitaine/releases/latest/download/Capitaine-win-x64.exe) |
| 🐧 **Linux** | [**.deb**](https://github.com/lucas-burlot/Capitaine/releases/latest/download/capitaine-linux-amd64.deb) (Ubuntu, Debian) · [**AppImage**](https://github.com/lucas-burlot/Capitaine/releases/latest/download/Capitaine-linux-x86_64.AppImage) |

Il te faut au moins un agent, déjà connecté (l'onglet **Paramètres › Comptes** te dit où tu en es), et `git` pour le panneau Git :

| Agent | À installer | Pour se connecter |
| :--- | :--- | :--- |
| **Claude** | [Claude Code](https://claude.com/claude-code) **2.1.295 ou plus** | `claude` |
| **Gemini** | [Gemini CLI](https://github.com/google-gemini/gemini-cli), une version récente qui connaît `--acp` : `npm install -g @google/gemini-cli` | `gemini` |
| **Codex** | [Codex CLI](https://github.com/openai/codex) et, pour le chat, l'adaptateur [`codex-acp`](https://github.com/agentclientprotocol/codex-acp) : `npm install -g @openai/codex @agentclientprotocol/codex-acp` | `codex login` |

Les fonctions IA du panneau Git (messages de commit, pull requests, conflits) et le quota passent par Claude Code. Pour les pull requests, [GitHub CLI](https://cli.github.com) (`gh`). Toutes les versions et leurs notes sont dans les [**Releases**](https://github.com/lucas-burlot/Capitaine/releases).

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

La 1.0 et les suivantes s'installent par-dessus et reprennent ta liste de projets telle quelle. La version Electron ne se met pas à jour toute seule : télécharge Capitaine une fois ci-dessus, les versions suivantes arriveront par la carte de mise à jour.

</details>

## 🚀 Démarrage rapide

1. **Ajoute un projet** avec le bouton **+** de la barre latérale (<kbd>⌘</kbd> <kbd>O</kbd> / <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>O</kbd>).
2. **Décris ta tâche** dans *Que veux-tu confier à… ?* sur l'accueil, en choisissant l'agent (Claude, Gemini ou Codex), ou ouvre l'agent par défaut avec <kbd>⌘</kbd> <kbd>N</kbd> / <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>N</kbd>.
3. **Laisse-le travailler.** La session apparaît sous le projet, avec son logo et son statut, et Capitaine te prévient quand l'agent a besoin de toi. 🎉

Divise l'onglet pour lancer un deuxième agent à côté, et ouvre le panneau de droite (<kbd>⌘</kbd> <kbd>B</kbd> / <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>B</kbd>) pour suivre ses fichiers et ses changements git.

## 🧭 Comment Capitaine suit tes agents

Aucun hook, aucune configuration. **En chat**, Capitaine lit directement ce que l'agent envoie : le flux `stream-json` de Claude, les mises à jour ACP de Gemini et de Codex. **Dans un terminal**, Claude Code annonce son état au terminal qui l'héberge via le *Program Status Protocol* (OSC 7501), et Capitaine le lit ; Gemini et Codex, qui ne l'annoncent pas, sont repérés parmi les processus du terminal.

```mermaid
flowchart LR
    chat["💬 Claude en chat<br/>claude -p · stream-json"] --> cap
    acp["💬 Gemini, Codex en chat<br/>Agent Client Protocol"] --> cap
    term["⌨️ Claude dans un terminal<br/>OSC 7501"] --> cap
    proc["⌨️ Gemini, Codex dans un terminal<br/>processus du terminal"] --> cap
    cap(("⚓ Capitaine")) --> side["🧭 Barre latérale<br/>logo, statut et sous-agents"]
    cap --> home["🏠 Accueil<br/>T'attendent · À relire · En cours"]
    cap --> notif["🔔 Notifications"]
```

| Ce que fait l'agent | Ce que tu vois |
| :--- | :--- |
| Travaille sur ta demande | ⟳ **Travaille**, et depuis combien de temps |
| Lance des sous-agents (Claude) | ↳ un sous-agent par ligne, sous la session |
| Te pose une question | ❓ **Attend ta réponse**, avec la question |
| Demande une permission | 🛡️ **Attend ta permission**, avec la commande ou le fichier |
| A fini son tour | ✅ **Terminé** |
| Tourne dans un terminal sans annoncer son état (Gemini, Codex) | ○ **Ouvert dans le terminal** |

Les autres agents qui parlent le même protocole (OSC 7501) apparaissent aussi dans la liste.

## ⌨️ Raccourcis

Les essentiels : <kbd>⌘</kbd> <kbd>K</kbd> pour **tout chercher**, <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>H</kbd> pour l'**accueil**, <kbd>⌘</kbd> <kbd>N</kbd> pour un **nouvel agent**, <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>G</kbd> pour la **revue Git**. Sur Windows et Linux, remplace <kbd>⌘</kbd> par <kbd>Ctrl</kbd> <kbd>Shift</kbd>.

<details>
<summary><b>Tous les raccourcis</b></summary>

<br />

| Action | macOS | Windows / Linux |
| :--- | :---: | :---: |
| Rechercher partout (fichiers, agents, actions) | <kbd>⌘</kbd> <kbd>K</kbd> | <kbd>Ctrl</kbd> <kbd>K</kbd> (<kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>K</kbd> dans un terminal) |
| Accueil | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>H</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>H</kbd> |
| Revue Git | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>G</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>G</kbd> |
| Nouvel agent (celui par défaut) | <kbd>⌘</kbd> <kbd>N</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>N</kbd> |
| Basculer Claude entre chat et terminal | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>M</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>M</kbd> |
| Nouvel onglet | <kbd>⌘</kbd> <kbd>T</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>T</kbd> |
| Fermer le panneau ou l'onglet | <kbd>⌘</kbd> <kbd>W</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>W</kbd> |
| Diviser à droite / en bas | <kbd>⌘</kbd> <kbd>D</kbd> / <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>D</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>D</kbd> / <kbd>E</kbd> |
| Panneau suivant / précédent | <kbd>⌘</kbd> <kbd>⌥</kbd> <kbd>→</kbd> / <kbd>←</kbd> | <kbd>Ctrl</kbd> <kbd>Alt</kbd> <kbd>→</kbd> / <kbd>←</kbd> |
| Onglet suivant / précédent | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>]</kbd> / <kbd>[</kbd> | <kbd>Ctrl</kbd> <kbd>Tab</kbd> / <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>Tab</kbd> |
| Rechercher dans le chat | <kbd>⌘</kbd> <kbd>F</kbd> | <kbd>Ctrl</kbd> <kbd>F</kbd> |
| Retrouver un fichier | <kbd>⌘</kbd> <kbd>P</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>P</kbd> |
| Ajouter un projet | <kbd>⌘</kbd> <kbd>O</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>O</kbd> |
| Barre latérale | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>S</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>S</kbd> |
| Panneau de droite (git, fichiers) | <kbd>⌘</kbd> <kbd>B</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>B</kbd> |
| Aperçu Markdown, CSV, SVG | <kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>V</kbd> | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>V</kbd> |
| Paramètres | <kbd>⌘</kbd> <kbd>,</kbd> | <kbd>Ctrl</kbd> <kbd>,</kbd> |

Sur Windows et Linux, <kbd>Ctrl</kbd> + lettre reste au shell (<kbd>Ctrl</kbd> <kbd>C</kbd>, <kbd>Ctrl</kbd> <kbd>R</kbd>…), d'où les raccourcis en <kbd>Ctrl</kbd> <kbd>Shift</kbd>. Le menu de l'application est dans la barre de menus sur macOS, et derrière le bouton ⋯ en haut à droite ailleurs. La liste est aussi dans les **Paramètres**.

</details>

## 🔒 Confidentialité

> [!NOTE]
> **Pas de serveur Capitaine**, ni compte, ni télémétrie. Tout se passe entre ta machine et les CLI de tes agents.

- **Chaque agent passe par sa propre CLI**, en chat comme en terminal, avec ta connexion : ton code part chez Anthropic (Claude Code), Google (Gemini CLI) ou OpenAI (Codex) exactement comme dans une session lancée à la main. Pour Codex en chat, l'adaptateur `codex-acp` tourne sur ta machine.
- **L'onglet Comptes** lit les fichiers de connexion des agents (`~/.claude.json`, `~/.gemini`, `~/.codex/auth.json`) sur ta machine, pour dire qui est connecté : rien n'est envoyé, aucun jeton n'est affiché.
- **Les fonctions IA du panneau Git** (message de commit, description de pull request, résolution de conflit) ne partent que quand tu cliques, via `claude -p` sans outils.
- **Les pull requests** et les mentions `@issue` passent par ta CLI GitHub (`gh`) et sa connexion : Capitaine ne voit jamais ton jeton GitHub.
- **Une mention `@url`** fait télécharger la page par Capitaine, depuis ta machine, au moment où tu envoies le message.
- **Le quota** est lu avec la connexion de Claude Code. Le jeton ne quitte pas l'application et n'est envoyé qu'à `api.anthropic.com`. Son coût au tarif de l'API est calculé sur ta machine, à partir des transcripts de Claude Code (`~/.claude/projects`) : rien n'est envoyé.
- **Les mises à jour** n'interrogent que les releases GitHub de ce dépôt.

## ❓ FAQ

<details>
<summary><b>Faut-il configurer les agents ou installer des hooks ?</b></summary>
<br />
Non. Ouvre un agent, en chat ou en terminal : la session apparaît toute seule. Pour Claude, il faut Claude Code 2.1.295 ou plus récent ; pour Gemini et Codex, voir <a href="#-télécharger">Télécharger</a>.
</details>

<details>
<summary><b>Pourquoi certaines commandes <code>/</code> manquent dans le chat ?</b></summary>
<br />
Le chat propose les commandes que l'agent accepte sans terminal : pour Claude, celles qui ouvrent leurs propres menus (<code>/plugin</code>, <code>/login</code>…) n'en font pas partie ; bascule l'agent en terminal (<kbd>⌘</kbd> <kbd>⇧</kbd> <kbd>M</kbd>), lance-les, puis reviens au chat. Gemini et Codex annoncent eux-mêmes les commandes qu'ils acceptent en chat.
</details>

<details>
<summary><b>Pourquoi Codex passe-t-il par un adaptateur, et pas Gemini ?</b></summary>
<br />
Gemini CLI parle lui-même l'Agent Client Protocol (<code>gemini --acp</code>). Codex CLI, non : son protocole à lui, c'est <code>codex app-server</code>. L'adaptateur <a href="https://github.com/agentclientprotocol/codex-acp"><code>codex-acp</code></a>, maintenu par le projet ACP, lance ce serveur et le traduit en ACP ; Capitaine s'en sert pour le chat (son paquet npm apporte une version de Codex compatible). L'onglet <b>Paramètres › Comptes</b> te dit s'il est installé.
</details>

<details>
<summary><b>Et les autres agents (Aider, OpenCode…) ?</b></summary>
<br />
Ils fonctionnent comme dans n'importe quel terminal. Ceux qui annoncent leur état par le protocole OSC 7501 apparaissent aussi dans la liste.
</details>

<details>
<summary><b>Où sont enregistrés mes projets ?</b></summary>
<br />
Dans <code>~/.config/Capitaine</code> (Linux), <code>~/Library/Application Support/Capitaine</code> (macOS) ou <code>%APPDATA%\Capitaine</code> (Windows) : <code>projects.json</code> (les projets), <code>session.json</code> (les onglets et terminaux), <code>settings.json</code> (l'agent par défaut et ses options), <code>schedules.json</code> (les tâches planifiées) et <code>ui.json</code> (la disposition de la fenêtre).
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
# Captures de l'interface, sans écran :
cargo build -p capitaine --features headless --bins && cargo run -p capitaine --features headless --bin screenshots -- /tmp/shots
```

Les images du README se refont avec `cargo run -p capitaine --features headless --bin readme-shots -- docs/images` : une démo montée de zéro dans un dossier jetable (trois projets, leurs comptes, les agents joués par les faux suivant `tests/fixtures/demo/script.json`), chaque fenêtre encadrée.

Le test de bout en bout lance l'app sur un dépôt jetable et la fait passer par ses parcours critiques : agents en terminal, Claude en chat (y compris depuis l'accueil, dans une copie isolée), Gemini en chat (ses modes, une permission, une reprise de session) et dans un terminal, l'onglet Comptes, la recherche Ctrl K, fichiers, Git et sa revue, puis la session reprise au lancement suivant. Les agents y sont joués par trois faux, dans `crates/capitaine/tests/fixtures` : `fake-claude` (le chat de Claude), `fake-acp` (un agent ACP, pris pour Gemini ou Codex avec `CAPITAINE_GEMINI_BIN` / `CAPITAINE_CODEX_BIN`) et `fake-agent` (les statuts d'un Claude en terminal). Lancé dans un terminal de Capitaine, `target/debug/fake-agent` rejoue ces statuts sans consommer de tokens.

`CAPITAINE_DATA_DIR=<dossier>` remplace le dossier de données, pour essayer l'app sans toucher à tes projets. Le code qui sert aux tests (la feature `headless`) n'est jamais compilé dans l'app livrée.

<details>
<summary><b>🏗️ Architecture</b></summary>

<br />

Rust et [GPUI](https://gpui.rs) avec les composants de [gpui-kit](https://gpui-kit.com). Les terminaux sont émulés par `alacritty_terminal` sur un `portable-pty`, Claude en chat est un `claude -p` en stream-json par conversation, Gemini et Codex des agents ACP (JSON-RPC sur stdin / stdout), et git passe par sa CLI. Le chat décide selon ce que l'agent sait faire (ses `Capabilities`), jamais selon son nom.

Un workspace Cargo, un paquet par partie de l'app, à plat dans `crates/` (comme rust-analyzer et Zed). Les dépendances vont dans un seul sens : `store` → `agents` → `git` en bas, sans interface ; `ui` à côté ; les fonctionnalités au-dessus ; `capitaine` assemble le tout.

```
.
├── Cargo.toml              Le workspace : version, dépendances et lints communs, profils
├── crates/
│   ├── capitaine/          L'app : démarrage, la fenêtre (workspace/ : accueil, revue, palette,
│   │   │                   panneaux…), actions et menus, notifications, mises à jour, copies isolées
│   │   ├── src/bin/        Les outils de captures d'écran (screenshots, readme-shots pour les images du README)
│   │   └── tests/          Le test de bout en bout (e2e.rs) et les faux agents (fixtures/)
│   ├── chat/               Les agents en chat : Claude (process.rs, stream-json) et les agents ACP (acp.rs,
│   │                       acp_chat.rs), flux → messages (fold.rs, fold/acp.rs), rendu (view/), recherche,
│   │                       résumé pour l'accueil (digest.rs), retour en arrière (rewind.rs)
│   ├── terminal/           Shell dans un pty, grille alacritty, clavier, liens
│   ├── files/              Explorateur, recherche de fichiers, éditeur
│   ├── git_ui/             Panneau Git (panel/) et diffs, commentables dans la revue
│   ├── pages/              Pages Skills et agents, Docker, carte du quota
│   ├── ui/                 Palette, icônes (app, fichiers, logos des agents), boutons partagés (widgets.rs)
│   ├── git/                Git en CLI : statut, branches, merge, stash, conflits, blame, IA   (sans GPUI)
│   ├── lsp/                Serveurs de langue : client JSON-RPC, un serveur par langage et projet, installation (sans GPUI)
│   ├── agents/             Statut OSC 7501, sessions et agents des terminaux, configuration, quota et son coût,
│   │                       CLI claude, lancement des agents ACP (acp.rs), comptes (accounts.rs) (sans GPUI)
│   └── store/              Dossier de données : projets, session, disposition, préférences    (sans GPUI)
├── assets/                 Icônes de l'app (installeurs), icônes de fichiers (Material Icon Theme), police Geist
├── docs/images/            Images du README
└── .github/workflows/      CI (clippy et tests à chaque pull request) et Release (installeurs sur un tag)
```

| Fichier | Rôle |
| :--- | :--- |
| [`crates/capitaine/src/workspace.rs`](crates/capitaine/src/workspace.rs) | La fenêtre, et dans `workspace/` chacun de ses rôles (accueil, barre latérale, onglets, revue, palette, panneaux, session…) |
| [`crates/chat/src/fold.rs`](crates/chat/src/fold.rs) | Le flux de l'agent transformé en messages, outils et tours (`fold/acp.rs` pour ACP) |
| [`crates/chat/src/process.rs`](crates/chat/src/process.rs) | Un `claude -p` en stream-json par conversation |
| [`crates/chat/src/acp.rs`](crates/chat/src/acp.rs) | Un agent ACP (Gemini, Codex) en JSON-RPC sur stdin / stdout ; `acp_chat.rs` le branche dans le chat |
| [`crates/agents/src/accounts.rs`](crates/agents/src/accounts.rs) | Chaque agent installé ou non, et connecté avec quel compte (Paramètres › Comptes) |
| [`crates/agents/src/status.rs`](crates/agents/src/status.rs) | Le protocole OSC 7501 et le modèle session / sous-agents |
| [`crates/terminal/src/lib.rs`](crates/terminal/src/lib.rs) | Un shell dans un pty, émulé par alacritty |
| [`crates/git/src/lib.rs`](crates/git/src/lib.rs) | Git en CLI, un fichier par sujet (statut, merge, stash…) |

</details>

**Publier une version** : change `version` dans le `Cargo.toml` racine (`[workspace.package]`), commite, puis `git tag vX.Y.Z && git push --tags`. [GitHub Actions](.github/workflows/release.yml) construit alors les installeurs des trois plateformes et publie la release, que les apps installées proposent ensuite en mise à jour.

**Contribuer** : lance `cargo fmt --all`, vérifie que `cargo clippy --workspace` et `cargo test-all` passent, puis ouvre une pull request. La CI vérifie aussi les dépendances avec [cargo-deny](deny.toml) (failles connues, licences). Une idée ou un bug ? [Ouvre une issue](https://github.com/lucas-burlot/Capitaine/issues).

<br />

<div align="center">

<img src="docs/images/logo.png" width="56" alt="" />

**Si Capitaine t'aide à garder le cap, une ⭐ aide d'autres à le trouver.**

<sub>Licence MIT · Fait par <a href="https://github.com/lucas-burlot">Lucas Burlot</a> · Inspiré d'<a href="https://github.com/stablyai/orca">Orca</a></sub>

</div>
