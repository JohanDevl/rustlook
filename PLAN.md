# Plan de Rustlook

Suivi des jalons, des décisions et des problèmes ouverts. Mis à jour à chaque jalon.

## Statut

| Jalon | Contenu | Statut |
|---|---|---|
| **M0** | Dépôt, étude de rusty-teams, squelette du workspace, CI | En cours : squelette et CI écrits, validation de la CI sur les 3 OS en attente |
| **M1** | Bridge : moteur web, connexion, détection de session, `rustlook-dev whoami` | À faire |
| **M1.5** | Découverte et documentation des endpoints d'Outlook Web, fixtures anonymisées | À faire |
| **M2** | Sync des dossiers et des messages vers SQLite | À faire |
| **M3** | UI de lecture GPUI, au clavier | À faire |
| **M4** | Recherche locale (FTS5) et serveur | À faire |
| **M5** | Rédaction : nouveau message, réponses, transfert, brouillons, pièces jointes | À faire |
| M6 | Temps réel et notifications (bonus) | À faire |
| M7 | Calendrier en lecture seule (bonus) | À faire |
| M8 | Serveur MCP (bonus) | À faire |
| M9 | Packaging et finitions (bonus) | À faire |

## Ce qui existe

- Workspace Cargo de six crates : `rustlook-bridge`, `rustlook-store`, `rustlook-core`,
  `rustlook-ui` (binaire `rustlook`), `rustlook-mcp`, `rustlook-dev`.
  Sens des dépendances : `ui -> core -> (bridge, store)` et `mcp -> core`.
- `rustlook-bridge` : états de session, type d'erreur, filtre de redaction des secrets (testé).
- `rustlook-store` : ouverture SQLite en WAL, migrations versionnées par `user_version`
  (testées sur base vide, sur chaque version précédente et sur une base trop récente),
  vérification que le SQLite embarqué fournit FTS5 avec `unicode61 remove_diacritics 2`.
- `rustlook-core` : dossiers de l'application par OS, journalisation `tracing` qui passe
  chaque ligne dans le filtre de redaction (testé).
- `rustlook-ui` : fenêtre GPUI vide, pour prouver que la pile graphique compile et s'ouvre.
- `rustlook-dev` : sous-commande `paths` ; `whoami` et `discover` arrivent avec M1 et M1.5.
- CI GitHub Actions : format, clippy, build et tests. Matrice Linux, Windows et macOS sur
  `main` et sur les PR, Linux seul sur les autres branches. Build release sur les tags.

## Décisions

Une ligne par décision. Le détail (contexte, options, conséquences) est dans des notes de
travail locales, non versionnées.

1. **Aucun jeton côté Rust.** Tous les appels passent par un `fetch` exécuté dans la page
   Outlook Web. rusty-teams emprunte les jetons de la page pour appeler depuis Rust : Rustlook
   ne le fait pas.
2. **Pile UI : `gpui-kit` 1.x**, une seule dépendance qui apporte GPUI 0.3 (crate officielle),
   `gpui-base` et `gpui-component` (liste virtualisée, panneaux redimensionnables, champs de
   saisie). C'est aussi la pile de rusty-teams.
3. **Toolchain épinglée : Rust 1.100.1** dans `rust-toolchain.toml`, identique en local et en
   CI. La MSRV annoncée est 1.100, seule version testée.
4. **Redaction en deux étages** : `rustlook_bridge::redact` pour tout texte qui sort du bridge
   (erreurs, journal de découverte) et un writer `tracing` dans `rustlook-core` qui filtre
   chaque ligne de log.
5. **Stockage : `rusqlite` avec SQLite embarqué**, WAL, une migration SQL par version de
   schéma. Le schéma métier arrive avec M2, après la découverte des endpoints.
6. **Dossiers** : dossier de données local de l'OS, nommé `Rustlook` (cache, profil du
   navigateur, logs) ; `RUSTLOOK_HOME` regroupe tout sous une racine pour le développement.

## Problèmes ouverts

- **Tests réels sur Windows et Linux.** Le développement se fait sur macOS. La CI compile et
  teste les trois OS, mais les critères qui demandent une vraie session (`whoami` à partir de
  M1) devront être vérifiés à la main sur Windows et sur Linux.
- **Toolchains anciennes sur macOS récent.** Sur la machine de développement, Rust 1.96 et
  antérieur ne chargent plus les proc-macros (éditeur de liens du système trop récent).
  D'où la toolchain épinglée.

## Prochaine étape

1. Vérifier que la CI passe sur Linux, Windows et macOS, corriger si besoin, clore M0.
2. M1 : hôte Chromium (Linux, macOS) avec profil isolé et port de débogage aléatoire sur
   `127.0.0.1`, hôte WebView2 (Windows), client CDP, script injecté `rustlook.call`,
   détection de l'état de session, puis `rustlook-dev whoami`.
